//! One short-lived passive mob in the volatile Overworld. Manually requested steps and
//! explicitly enabled wandering use the same validated, bounded movement; ownership is global
//! so it cannot be duplicated by region changes. Interactions are bounded; no pathfinding or breeding.

use morecore_protocol::codec::angle_byte;
use morecore_protocol::packets::play::{
    EntityEvent, HurtAnimation, MetaValue, MoveEntity, RotateHead, SetEntityData, SpawnEntity, SpawnKind,
    TeleportEntity, entity_data,
};
use morecore_types::{BlockPos, ProtocolVersion};
use rustc_hash::FxHashSet;

use super::{PlayerId, player::Player};

const VIEWERS: usize = 256;
const VIEW_RADIUS_SQUARED: f64 = 32.0 * 32.0;
const TIME_TO_LIVE: u64 = 2_400;
const STEP_COOLDOWN: u64 = 10;
const MAX_STEP_DISTANCE: u32 = 8;
// The adult fixture's eye anchor; vertical facing is bounded independently of yaw.
const EYE_HEIGHT: f64 = 0.644;
const MAX_LOOK_PITCH: f32 = 40.0;
const PECK_INTERVAL: u64 = 40;
const PECK_HOLD: u64 = 4;
const PECK_PITCH: f32 = 45.0;
const WANDER_INTERVAL: u64 = 20;
const WANDER_ROUTE: [Step; 4] = [Step::East, Step::South, Step::West, Step::North];
pub(super) const STEP_NAMES: &[&str] = &["north", "south", "west", "east"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    North,
    South,
    West,
    East,
}

impl Step {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "north" => Some(Self::North),
            "south" => Some(Self::South),
            "west" => Some(Self::West),
            "east" => Some(Self::East),
            _ => None,
        }
    }

    pub(super) fn destination(self, from: BlockPos) -> BlockPos {
        let (x, z) = match self {
            Self::North => (0, -1),
            Self::South => (0, 1),
            Self::West => (-1, 0),
            Self::East => (1, 0),
        };
        BlockPos::new(from.x + x, from.y, from.z + z)
    }

    fn yaw(self) -> f32 {
        match self {
            Self::North => 180.0,
            Self::South => 0.0,
            Self::West => 90.0,
            Self::East => -90.0,
        }
    }
}

fn center(feet: BlockPos) -> [f64; 3] {
    [
        f64::from(feet.x) + 0.5,
        f64::from(feet.y),
        f64::from(feet.z) + 0.5,
    ]
}

/// Search two fixed three-cell paths around a blocked forward cell. No queue,
/// world mutation or region loading.
fn select_shallow_detour(
    from: BlockPos,
    forward: Step,
    owner: [f64; 3],
    bounded: impl Fn(BlockPos) -> Option<BlockPos>,
    mut permitted: impl FnMut(BlockPos) -> bool,
) -> Option<[Step; 3]> {
    let sides = match forward {
        Step::North | Step::South => [Step::East, Step::West],
        Step::East | Step::West => [Step::South, Step::North],
    };
    let distance = |pos: BlockPos| {
        let [x, _, z] = center(pos);
        (owner[0] - x).powi(2) + (owner[2] - z).powi(2)
    };
    let mut paths = sides.map(|side| {
        let lateral = side.destination(from);
        let corner = forward.destination(lateral);
        let end = forward.destination(corner);
        (side, [lateral, corner, end], distance(end))
    });
    // Prefer the endpoint closer to the live owner; keep the existing
    // direction order for ties. Only probe the other path if needed.
    if paths[1].2 < paths[0].2 {
        paths.swap(0, 1);
    }
    paths.into_iter().find_map(|(side, cells, distance_after)| {
        (distance_after < distance(from)
            && cells
                .into_iter()
                .all(|cell| bounded(cell).is_some_and(&mut permitted)))
        .then_some([side, forward, forward])
    })
}

/// A short navigation goal may only use cells in its one currently observed
/// region. Construct anew each scheduled attempt; never cache across ticks.
#[derive(Clone, Copy)]
pub(super) struct NavigationScope<R>(R);

impl<R: Copy + Eq> NavigationScope<R> {
    pub fn admit(fixture: Option<R>, target: Option<R>, target_visible: bool) -> Option<Self> {
        fixture
            .filter(|&region| target_visible && Some(region) == target)
            .map(Self)
    }

    pub fn permits(self, cell: Option<R>, visible: bool) -> bool {
        visible && cell == Some(self.0)
    }
}

/// Bounded retry delay for an admitted goal whose current path is exhausted.
#[derive(Default)]
struct GoalRetry {
    blocked: u8,
}

impl GoalRetry {
    fn observe(&mut self, now: u64, base: u64, blocked: bool) -> u64 {
        // Establish a fresh deadline from the observation, not the old deadline.
        // No catch-up probes and never more than eight ordinary intervals.
        self.blocked = if blocked {
            self.blocked.saturating_add(1).min(3)
        } else {
            0
        };
        now.saturating_add(base.saturating_mul(1 << self.blocked))
    }
}

/// A return is armed only by a committed owner-follow step. A lost
/// target then selects home, never a stale owner position.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TetherState {
    Dormant,
    Tracking,
    Returning,
}

impl TetherState {
    fn on_followed(&mut self) {
        *self = Self::Tracking;
    }

    fn on_lost(&mut self, home: bool) -> bool {
        *self = match (*self, home) {
            (_, true) | (Self::Dormant, false) => Self::Dormant,
            (Self::Tracking | Self::Returning, false) => Self::Returning,
        };
        *self == Self::Returning
    }
}

struct Detour {
    owner_pos: [f64; 3],
    feet: BlockPos,
    due: u64,
    forward: Step,
    remaining: u8,
}

struct Wander {
    due: u64,
    heading: usize,
    avoid: bool,
    climb: bool,
    follow: bool,
    navigate: bool,
    detour: Option<Detour>,
    lure: bool,
    tether: Option<TetherState>,
    retry: GoalRetry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ViewUpdate {
    Unchanged,
    Step,
    Look,
    Glow,
    Hurt,
    Fed { turned: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Species {
    Chicken,
    Cow,
}

impl Species {
    pub fn name(self) -> &'static str {
        match self {
            Self::Chicken => "chicken",
            Self::Cow => "cow",
        }
    }

    pub fn accepts_lure(self, item: Option<&str>) -> bool {
        matches!(
            (self, item),
            (
                Self::Chicken,
                Some("wheat_seeds" | "beetroot_seeds" | "melon_seeds" | "pumpkin_seeds")
            ) | (Self::Cow, Some("wheat"))
        )
    }

    pub fn supports_chicken_interactions(self) -> bool {
        self == Self::Chicken
    }
}

struct CardinalIntent {
    from: BlockPos,
    step: Step,
    due: u64,
}

pub(super) struct PassiveMob {
    pub id: i32,
    creator: PlayerId,
    cardinal_intent: Option<CardinalIntent>,
    fed: bool,
    egg_due: Option<u64>,
    glowing: bool,
    sparring: bool,
    spar_health: u8,
    flee_when_hurt: bool,
    panic: Option<(u64, [f64; 3])>,
    origin: BlockPos,
    feet: BlockPos,
    pos: [f64; 3],
    yaw: f32,
    pitch: f32,
    next_step: u64,
    next_contact: u64,
    last_contact_attempt: Option<u64>,
    wander: Option<Wander>,
    peck_enabled: bool,
    peck_due: u64,
    peck_restore: Option<(u64, f32)>,
    uuid: u128,
    canonical: u16,
    pub species: Species,
    end_tick: u64,
    viewers: FxHashSet<PlayerId>,
}

impl super::actor_bindings::OwnedActor for PassiveMob {
    fn wire_id(&self) -> i32 {
        self.id
    }

    fn owner_session(&self) -> u64 {
        self.creator()
    }
}

/// One-shot audience handoff used when a region retires a resident actor.
#[allow(dead_code)] // Not wired to the global diagnostic actor.
pub(super) struct PassiveRetirement {
    pub(super) wire_id: i32,
    pub(super) creator: PlayerId,
    audience: FxHashSet<PlayerId>,
}

impl PassiveRetirement {
    /// Consume only this exact viewer connection and return its removal target.
    #[allow(dead_code)] // Not wired to the global diagnostic actor.
    pub(super) fn take_for(&mut self, viewer: PlayerId) -> Option<i32> {
        self.audience.remove(&viewer).then_some(self.wire_id)
    }
}

impl PassiveMob {
    pub fn new(
        id: i32,
        creator: PlayerId,
        feet: BlockPos,
        start: u64,
        species: Species,
        canonical: u16,
    ) -> Self {
        Self {
            id,
            creator,
            cardinal_intent: None,
            fed: false,
            egg_due: None,
            glowing: false,
            sparring: false,
            spar_health: 4,
            flee_when_hurt: false,
            panic: None,
            origin: feet,
            feet,
            pos: center(feet),
            yaw: 0.0,
            pitch: 0.0,
            next_step: start,
            next_contact: start,
            last_contact_attempt: None,
            wander: None,
            peck_enabled: false,
            peck_due: start,
            peck_restore: None,
            uuid: rand::random::<u128>().max(1),
            canonical,
            species,
            end_tick: start.saturating_add(TIME_TO_LIVE),
            viewers: FxHashSet::default(),
        }
    }

    pub(super) fn try_arm_cardinal_step(&mut self, from: BlockPos, step: Step, due: u64) -> bool {
        if self.cardinal_intent.is_some() || self.feet != from {
            return false;
        }
        self.cardinal_intent = Some(CardinalIntent { from, step, due });
        true
    }

    pub(super) fn take_cardinal_step(&mut self, tick: u64) -> Option<(Step, BlockPos, BlockPos)> {
        if tick < self.cardinal_intent.as_ref()?.due {
            return None;
        }
        let intent = self.cardinal_intent.take()?;
        if tick != intent.due || self.feet != intent.from {
            return None;
        }
        let (from, to) = self.plan_step(intent.step, tick).ok()?;
        Some((intent.step, from, to))
    }

    pub fn set_sparring(&mut self, enabled: bool) {
        self.sparring = enabled;
    }

    pub fn set_flee_when_hurt(&mut self, flee: bool) {
        self.flee_when_hurt = flee;
        if !flee {
            self.panic = None;
        }
    }

    pub fn schedule_spar_panic(&mut self, source: [f64; 3], now: u64) {
        if self.flee_when_hurt && self.spar_health > 0 && source.iter().all(|value| value.is_finite()) {
            self.panic = Some((now.saturating_add(2).max(self.next_step), source));
        }
    }

    /// One delayed attempt, up to two cardinal choices strictly away from
    /// the accepted hit's position. Never retries or loads terrain.
    pub fn due_panic_candidates(&mut self, now: u64) -> [Option<Step>; 2] {
        let Some((due, source)) = self.panic else {
            return [None, None];
        };
        if now < due || now < self.next_step {
            return [None, None];
        }
        self.panic = None;
        let dx = self.pos[0] - source[0];
        let dz = self.pos[2] - source[2];
        let x = (dx != 0.0).then_some(if dx > 0.0 { Step::East } else { Step::West });
        let z = (dz != 0.0).then_some(if dz > 0.0 { Step::South } else { Step::North });
        if dx.abs() >= dz.abs() { [x, z] } else { [z, x] }
    }

    pub fn has_panic(&self) -> bool {
        self.panic.is_some()
    }

    pub fn may_take_spar_hit(&self, actor: PlayerId, now: u64) -> bool {
        self.sparring
            && self.creator == actor
            && self.spar_health > 0
            && !self.expired(now)
            && now >= self.next_contact
    }

    /// The caller has validated the actor, terrain ray and empty main hand.
    pub fn commit_spar_hit(&mut self, actor: PlayerId, now: u64) -> Option<bool> {
        if !self.may_take_spar_hit(actor, now) {
            return None;
        }
        self.spar_health -= 1;
        self.next_contact = now.saturating_add(10);
        Some(self.spar_health == 0)
    }

    pub(super) fn is_sparring(&self) -> bool {
        self.sparring
    }

    pub(super) fn may_heal_spar_chicken(&self, actor: PlayerId, now: u64) -> bool {
        self.species == Species::Chicken
            && self.sparring
            && self.creator == actor
            && (1..4).contains(&self.spar_health)
            && !self.expired(now)
            && now >= self.next_contact
    }

    /// The caller has synchronously committed the attested seed. Healing is
    /// separate from ordinary feeding, and cannot arm another egg.
    pub(super) fn heal_spar_chicken(&mut self, eyes: [f64; 3], now: u64) -> ViewUpdate {
        debug_assert!(self.may_heal_spar_chicken(self.creator, now));
        self.spar_health += 1;
        ViewUpdate::Fed {
            turned: self.face_actor(eyes, now),
        }
    }

    pub fn set_glowing(&mut self, glowing: bool) -> bool {
        std::mem::replace(&mut self.glowing, glowing) != glowing
    }

    fn glow_metadata(&self) -> SetEntityData {
        let flags = if self.glowing {
            entity_data::FLAG_GLOWING
        } else {
            0
        };
        SetEntityData {
            entity_id: self.id,
            entries: vec![(entity_data::SHARED_FLAGS, MetaValue::Byte(flags))],
        }
    }

    pub fn creator(&self) -> PlayerId {
        self.creator
    }

    pub fn expired(&self, now: u64) -> bool {
        now >= self.end_tick
    }

    pub fn set_pecking(&mut self, enabled: bool, now: u64) {
        if enabled && !self.peck_enabled {
            self.peck_due = now.saturating_add(PECK_INTERVAL);
        }
        self.peck_enabled = enabled;
    }

    /// Cosmetic idle behavior: no move, item, block write or catch-up burst.
    pub fn poll_peck(&mut self, now: u64) -> bool {
        if self.expired(now) {
            return false;
        }
        if let Some((due, pitch)) = self.peck_restore {
            if now >= due || !self.peck_enabled || self.wander.is_some() {
                self.peck_restore = None;
                self.pitch = pitch;
                return true;
            }
            return false;
        }
        if !self.peck_enabled || self.wander.is_some() || now < self.next_contact || now < self.peck_due {
            return false;
        }
        self.peck_due = now.saturating_add(PECK_INTERVAL);
        self.peck_restore = Some((now.saturating_add(PECK_HOLD), self.pitch));
        self.pitch = PECK_PITCH;
        true
    }

    pub fn set_wandering(&mut self, enabled: bool, now: u64) {
        if enabled {
            // Repeated enable commands do not change cadence or regenerate the route.
            self.wander.get_or_insert(Wander {
                due: now.saturating_add(WANDER_INTERVAL),
                heading: 0,
                avoid: false,
                climb: false,
                follow: false,
                navigate: false,
                detour: None,
                lure: false,
                tether: None,
                retry: GoalRetry::default(),
            });
        } else {
            self.wander = None;
        }
    }

    pub fn set_wander_avoidance(&mut self, avoid: bool) {
        if let Some(wander) = &mut self.wander {
            if wander.avoid != avoid {
                wander.detour = None;
            }
            wander.avoid = avoid;
        }
    }

    pub fn set_wander_climbing(&mut self, climb: bool) {
        if let Some(wander) = &mut self.wander {
            if wander.climb != climb {
                wander.detour = None;
            }
            wander.climb = climb;
        }
    }

    pub fn local_follow_target(&self, owner: [f64; 3]) -> bool {
        let dx = owner[0] - self.pos[0];
        let dz = owner[2] - self.pos[2];
        owner.iter().all(|coordinate| coordinate.is_finite())
            && (owner[1] - self.pos[1]).abs() <= 0.5
            && dx * dx + dz * dz <= 36.0
    }

    pub fn follow_candidates(&self, owner: [f64; 3]) -> [Option<Step>; 2] {
        let dx = owner[0] - self.pos[0];
        let dz = owner[2] - self.pos[2];
        if !self.local_follow_target(owner) || dx * dx + dz * dz <= 4.0 {
            return [None, None];
        }
        let x = (dx.abs() > 0.5).then_some(if dx > 0.0 { Step::East } else { Step::West });
        let z = (dz.abs() > 0.5).then_some(if dz > 0.0 { Step::South } else { Step::North });
        if dx.abs() >= dz.abs() { [x, z] } else { [z, x] }
    }

    pub fn set_wander_following(&mut self, follow: bool) {
        if let Some(wander) = &mut self.wander {
            if wander.follow != follow {
                wander.detour = None;
            }
            wander.follow = follow;
        }
    }

    pub fn follows_owner(&self) -> bool {
        self.wander.as_ref().is_some_and(|wander| wander.follow)
    }

    pub fn set_wander_navigating(&mut self, navigate: bool, now: u64) {
        if let Some(wander) = &mut self.wander
            && wander.navigate != navigate
        {
            wander.navigate = navigate;
            wander.detour = None;
            wander.due = wander.retry.observe(now, WANDER_INTERVAL, false);
        }
    }

    pub fn observe_navigation_attempt(&mut self, now: u64, blocked: bool) {
        if let Some(wander) = &mut self.wander
            && wander.navigate
        {
            wander.due = wander.retry.observe(now, WANDER_INTERVAL, blocked);
        }
    }

    pub fn set_wander_lure(&mut self, lure: bool) {
        if let Some(wander) = &mut self.wander {
            if wander.lure != lure {
                wander.detour = None;
            }
            wander.lure = lure;
        }
    }

    pub fn permits_follow_item<'a>(&self, item: impl FnOnce() -> Option<&'a str>) -> bool {
        !self.wander.as_ref().is_some_and(|wander| wander.lure) || self.species.accepts_lure(item())
    }

    pub fn set_tether(&mut self, enabled: bool) {
        if let Some(wander) = &mut self.wander {
            if enabled != wander.tether.is_some() {
                wander.detour = None;
            }
            if enabled {
                wander.tether.get_or_insert(TetherState::Dormant);
            } else {
                wander.tether = None;
            }
        }
    }

    pub fn mark_owner_step(&mut self) {
        if let Some(tether) = self.wander.as_mut().and_then(|wander| wander.tether.as_mut()) {
            tether.on_followed();
        }
    }

    pub fn lost_owner_return(&mut self) -> [Option<Step>; 2] {
        let Some(tether) = self.wander.as_mut().and_then(|wander| wander.tether.as_mut()) else {
            return [None, None];
        };
        if !tether.on_lost(self.feet == self.origin) || self.feet.y != self.origin.y {
            return [None, None];
        }
        let dx = self.origin.x - self.feet.x;
        let dz = self.origin.z - self.feet.z;
        let x = (dx != 0).then_some(if dx > 0 { Step::East } else { Step::West });
        let z = (dz != 0).then_some(if dz > 0 { Step::South } else { Step::North });
        if dx.unsigned_abs() >= dz.unsigned_abs() {
            [x, z]
        } else {
            [z, x]
        }
    }

    pub fn is_navigating(&self) -> bool {
        self.wander.as_ref().is_some_and(|wander| wander.navigate)
    }

    pub fn has_detour(&self) -> bool {
        self.wander.as_ref().is_some_and(|wander| wander.detour.is_some())
    }

    pub fn clear_detour(&mut self) {
        if let Some(wander) = &mut self.wander {
            wander.detour = None;
        }
    }

    /// Revoke a retained path as soon as its observed owner leaves the goal,
    /// even between scheduled steps. Reacquiring that position is a new goal.
    pub fn observe_detour_owner(&mut self, live_position: Option<[f64; 3]>) {
        let changed = self
            .wander
            .as_ref()
            .and_then(|wander| wander.detour.as_ref())
            .is_some_and(|path| Some(path.owner_pos) != live_position);
        if changed {
            self.clear_detour();
        }
    }

    pub fn continue_detour(
        &mut self,
        owner: [f64; 3],
        now: u64,
        mut permitted: impl FnMut(BlockPos) -> bool,
    ) -> Option<Step> {
        let eligible = !self.expired(now) && self.local_follow_target(owner);
        let wander = self.wander.as_mut()?;
        let mut path = wander.detour.take()?;
        if !eligible
            || !wander.navigate
            || !wander.follow
            || path.owner_pos != owner
            || path.feet != self.feet
            || path.due != now
        {
            return None;
        }
        let next = path.forward.destination(self.feet);
        if !permitted(next) {
            return None;
        }
        path.remaining -= 1;
        path.feet = next;
        path.due = now.saturating_add(WANDER_INTERVAL);
        let forward = path.forward;
        if path.remaining != 0 {
            wander.detour = Some(path);
        }
        Some(forward)
    }

    pub fn follow_detour(
        &mut self,
        owner: [f64; 3],
        now: u64,
        permitted: impl FnMut(BlockPos) -> bool,
    ) -> Option<Step> {
        if !self.is_navigating() {
            return None;
        }
        let forward = self.follow_candidates(owner)[0]?;
        let [side, forward, _] = select_shallow_detour(
            self.feet,
            forward,
            owner,
            |pos| {
                (pos.x.abs_diff(self.origin.x) + pos.z.abs_diff(self.origin.z) <= MAX_STEP_DISTANCE)
                    .then_some(pos)
            },
            permitted,
        )?;
        self.wander.as_mut()?.detour = Some(Detour {
            owner_pos: owner,
            feet: side.destination(self.feet),
            due: now.saturating_add(WANDER_INTERVAL),
            forward,
            remaining: 2,
        });
        Some(side)
    }

    /// The caller checks source overhead and the full elevated landing column.
    pub fn wander_step_up(&self, flat_destination: BlockPos) -> Option<BlockPos> {
        (self.feet.y == self.origin.y && self.wander.as_ref().is_some_and(|wander| wander.climb))
            .then(|| BlockPos::new(flat_destination.x, flat_destination.y + 1, flat_destination.z))
    }

    /// One ledge descent to the original ground layer, never below spawn.
    /// The caller checks the lower landing's floor, feet and head cells.
    pub fn wander_step_down(&self, flat_destination: BlockPos) -> Option<BlockPos> {
        (self.feet.y == self.origin.y + 1 && self.wander.as_ref().is_some_and(|wander| wander.climb))
            .then(|| BlockPos::new(flat_destination.x, self.origin.y, flat_destination.z))
    }

    /// Take at most one scheduled heading per tick. Missed intervals are never replayed.
    /// The caller can probe the bounded alternatives in avoidance mode.
    pub fn due_wander_step(&mut self, now: u64) -> Option<Step> {
        if self.expired(now) {
            return None;
        }
        let wander = self.wander.as_mut()?;
        // Accepted player contact takes priority over autonomous movement.
        // Leave the heading pending; after the hold, resume with one attempt.
        if now < wander.due || now < self.next_contact {
            return None;
        }
        wander.due = now.saturating_add(WANDER_INTERVAL);
        let step = WANDER_ROUTE[wander.heading];
        wander.heading = (wander.heading + 1) % WANDER_ROUTE.len();
        Some(step)
    }

    pub fn wander_candidates(&self, preferred: Step) -> impl Iterator<Item = Step> + use<> {
        let start = WANDER_ROUTE
            .iter()
            .position(|&step| step == preferred)
            .unwrap_or(0);
        let limit = if self.wander.as_ref().is_some_and(|wander| wander.avoid) {
            4
        } else {
            1
        };
        (start..start + limit).map(|heading| WANDER_ROUTE[heading % WANDER_ROUTE.len()])
    }

    /// Select only steps the actor could execute on the intended tick.
    pub(super) fn planned_follow_step(
        &self,
        owner: [f64; 3],
        due: u64,
        mut eligible: impl FnMut(BlockPos, BlockPos) -> bool,
    ) -> Option<Step> {
        self.follow_candidates(owner).into_iter().flatten().find(|&step| {
            self.plan_step(step, due)
                .is_ok_and(|(from, to)| eligible(from, to))
        })
    }

    /// The caller checks both floor/air columns without loading either chunk.
    pub fn plan_step(&self, step: Step, now: u64) -> Result<(BlockPos, BlockPos), &'static str> {
        if self.expired(now) {
            return Err("The passive chicken has expired.");
        }
        if now < self.next_step {
            return Err("Wait for the passive chicken's step cooldown.");
        }
        let to = step.destination(self.feet);
        if to.x.abs_diff(self.origin.x) + to.z.abs_diff(self.origin.z) > MAX_STEP_DISTANCE {
            return Err("The passive chicken cannot step farther from its spawn.");
        }
        Ok((self.feet, to))
    }

    pub fn commit_step(&mut self, to: BlockPos, step: Step, now: u64) {
        self.feet = to;
        self.pos = center(to);
        if to == self.origin
            && let Some(tether) = self.wander.as_mut().and_then(|wander| wander.tether.as_mut())
        {
            *tether = TetherState::Dormant;
        }
        self.yaw = step.yaw();
        self.pitch = 0.0;
        self.peck_restore = None;
        self.next_step = now.saturating_add(STEP_COOLDOWN);
    }

    pub fn feet(&self) -> BlockPos {
        self.feet
    }

    pub fn position(&self) -> [f64; 3] {
        self.pos
    }

    /// Cheap view/proximity checks before allowing at most one terrain ray per tick.
    pub fn begin_contact(&mut self, actor: PlayerId, eyes: [f64; 3], now: u64) -> bool {
        if self.expired(now)
            || now < self.next_contact
            || self.last_contact_attempt == Some(now)
            || !self.viewers.contains(&actor)
            || !eyes.iter().all(|coordinate| coordinate.is_finite())
            || (0..3).map(|i| (eyes[i] - self.pos[i]).powi(2)).sum::<f64>() > 16.0
        {
            return false;
        }
        self.last_contact_attempt = Some(now);
        true
    }

    pub(super) fn mark_milked(&mut self, now: u64) {
        self.next_contact = now.saturating_add(10);
    }

    /// Only the creating connection may feed this fixture, once during its lifetime.
    /// The caller still checks current OP level, inventory provenance and eye ray.
    pub fn may_feed(&self, actor: PlayerId) -> bool {
        self.creator == actor && !self.fed
    }

    /// Only call after committing the attested seed. Facing never moves the fixture.
    pub fn mark_fed(&mut self, eyes: [f64; 3], now: u64) -> ViewUpdate {
        self.fed = true;
        self.next_contact = now.saturating_add(10);
        ViewUpdate::Fed {
            turned: self.face_actor(eyes, now),
        }
    }

    pub(super) const EGG_DELAY: u64 = 20;

    // Arm only at the exact successful feed commit, on this actor instance.
    pub(super) fn schedule_feed_egg(&mut self, now: u64) {
        debug_assert!(self.fed && self.species == Species::Chicken);
        self.egg_due = now.checked_add(Self::EGG_DELAY);
    }

    pub(super) fn take_due_egg(&mut self, now: u64) -> bool {
        let Some(due) = self.egg_due.filter(|&due| now >= due) else {
            return false;
        };
        self.egg_due = None;
        now == due && !self.expired(now)
    }

    pub fn face_actor(&mut self, [x, y, z]: [f64; 3], now: u64) -> bool {
        let (dx, dy, dz) = (x - self.pos[0], y - (self.pos[1] + EYE_HEIGHT), z - self.pos[2]);
        if ![dx, dy, dz].into_iter().all(f64::is_finite) {
            return false;
        }
        self.next_contact = now.saturating_add(10);
        if dx == 0.0 && dy == 0.0 && dz == 0.0 {
            return false;
        }
        let yaw = if dx == 0.0 && dz == 0.0 {
            self.yaw
        } else {
            (-dx).atan2(dz).to_degrees() as f32
        };
        let pitch = ((-dy).atan2(dx.hypot(dz)).to_degrees() as f32).clamp(-MAX_LOOK_PITCH, MAX_LOOK_PITCH);
        let changed = angle_byte(self.yaw) != angle_byte(yaw) || angle_byte(self.pitch) != angle_byte(pitch);
        self.yaw = yaw;
        self.pitch = pitch;
        self.peck_restore = None;
        changed
    }

    pub(super) fn take_retirement(&mut self) -> PassiveRetirement {
        PassiveRetirement {
            wire_id: self.id,
            creator: self.creator(),
            audience: std::mem::take(&mut self.viewers),
        }
    }

    #[cfg(test)]
    pub(super) fn remember_test_viewer(&mut self, viewer: PlayerId) {
        self.viewers.insert(viewer);
    }

    pub(super) fn prune_fixture_viewers(
        &mut self,
        mut retain: impl FnMut(PlayerId) -> bool,
        revoked: &mut Vec<(PlayerId, i32)>,
    ) {
        self.viewers.retain(|&id| {
            let keep = retain(id);
            if !keep {
                revoked.push((id, self.id));
            }
            keep
        });
    }

    pub fn forget(&mut self, player: PlayerId) -> bool {
        self.viewers.remove(&player)
    }

    pub fn leave(&mut self, player: &mut Player) {
        if self.forget(player.id) && !player.conn.is_closed() {
            player.conn.send_remove_entity(self.id);
        }
    }

    fn in_range(&self, viewer: [f64; 3]) -> bool {
        (0..3).map(|i| (viewer[i] - self.pos[i]).powi(2)).sum::<f64>() <= VIEW_RADIUS_SQUARED
    }

    fn spawn_packet(&self, version: ProtocolVersion) -> Option<SpawnEntity> {
        Some(SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid,
            entity_type: i32::from(morecore_data::remap::entity_type(version, self.canonical)?),
            kind: SpawnKind::Living,
            pos: self.pos,
            pitch: self.pitch,
            yaw: self.yaw,
            head_yaw: self.yaw,
            data: 0,
            velocity: [0.0; 3],
        })
    }

    /// The caller passes only players currently belonging to the Overworld.
    pub fn sync(&mut self, player: &mut Player, active: bool, update: ViewUpdate) {
        if !active
            || player.removed
            || player.conn.is_closed()
            || player.awaiting_teleport.is_some()
            || player.dimension_switch_pending
            || !player.view.sent.contains(&self.feet.chunk())
            || !self.in_range(player.pos)
        {
            self.leave(player);
        } else if self.viewers.contains(&player.id) {
            match update {
                ViewUpdate::Unchanged => return,
                ViewUpdate::Hurt => {
                    if player.version == ProtocolVersion::V1_16_5 {
                        player.conn.send(&EntityEvent {
                            entity_id: self.id,
                            event: 2,
                        });
                    } else {
                        player.conn.send(&HurtAnimation {
                            entity_id: self.id,
                            yaw: 0.0,
                        });
                    }
                    return;
                }
                ViewUpdate::Glow => {
                    player.conn.send(&self.glow_metadata());
                    return;
                }
                ViewUpdate::Fed { turned } => {
                    if turned {
                        self.send_look(player);
                        self.send_head(player);
                    }
                    // Present feedback once; no love timer or reproduction exists.
                    player.conn.send(&EntityEvent {
                        entity_id: self.id,
                        event: 18,
                    });
                    return;
                }
                ViewUpdate::Step => player.conn.send(&TeleportEntity {
                    entity_id: self.id,
                    pos: self.pos,
                    velocity: [0.0; 3],
                    yaw: self.yaw,
                    pitch: self.pitch,
                    on_ground: true,
                }),
                ViewUpdate::Look => self.send_look(player),
            }
            self.send_head(player);
        } else {
            if self.viewers.len() >= VIEWERS {
                return;
            }
            if let Some(spawn) = self.spawn_packet(player.version) {
                self.viewers.insert(player.id);
                player.conn.send(&spawn);
                if self.glowing {
                    player.conn.send(&self.glow_metadata());
                }
            }
        }
    }
    fn send_look(&self, player: &mut Player) {
        player.conn.send(&MoveEntity {
            entity_id: self.id,
            delta: None,
            rotation: Some((self.yaw, self.pitch)),
            on_ground: true,
        });
    }

    fn send_head(&self, player: &mut Player) {
        player.conn.send(&RotateHead {
            entity_id: self.id,
            head_yaw: self.yaw,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_chicken_egg_receipt_is_due_once_and_drops_late_attempt() {
        let feet = BlockPos::new(0, 4, 0);
        let mut chicken = chicken_fixture(10, 7, feet, 0, 1);
        assert!(!chicken.take_due_egg(20));
        chicken.mark_fed([0.5, 5.62, 0.5], 30);
        chicken.schedule_feed_egg(30);
        assert!(!chicken.take_due_egg(49));
        assert!(chicken.take_due_egg(50));
        assert!(!chicken.take_due_egg(50));
        let mut late = chicken_fixture(11, 7, feet, 0, 1);
        late.mark_fed([0.5, 5.62, 0.5], 30);
        late.schedule_feed_egg(30);
        assert!(!late.take_due_egg(51));
        assert!(!late.take_due_egg(50));
    }

    #[test]
    fn spar_chicken_heal_restores_one_missing_hit_without_consuming_feed_lifecycle() {
        let feet = BlockPos::new(0, 4, 0);
        let mut chicken = chicken_fixture(10, 7, feet, 0, 1);
        chicken.set_sparring(true);
        assert!(!chicken.may_heal_spar_chicken(7, 10));
        assert_eq!(chicken.commit_spar_hit(7, 10), Some(false));
        assert!(!chicken.may_heal_spar_chicken(8, 20));
        assert!(!chicken.may_heal_spar_chicken(7, 19));
        assert!(chicken.may_heal_spar_chicken(7, 20));
        chicken.heal_spar_chicken([1.5, 5.62, 0.5], 20);
        assert!(!chicken.may_heal_spar_chicken(7, 30));
        assert!(chicken.may_feed(7));
        assert!(!chicken.take_due_egg(40));
        for tick in [30, 40, 50] {
            assert_eq!(chicken.commit_spar_hit(7, tick), Some(false));
        }
        assert_eq!(chicken.commit_spar_hit(7, 60), Some(true));
        assert!(!chicken.may_heal_spar_chicken(7, 70));
    }

    fn chicken_fixture(id: i32, creator: PlayerId, feet: BlockPos, start: u64, canonical: u16) -> PassiveMob {
        PassiveMob::new(id, creator, feet, start, Species::Chicken, canonical)
    }

    #[test]
    fn passive_lure_accepts_only_the_species_item_and_only_when_opted_in() {
        for (species, right, wrong) in [
            (Species::Chicken, "wheat_seeds", "wheat"),
            (Species::Cow, "wheat", "wheat_seeds"),
        ] {
            let item = morecore_data::entity_type_by_name(species.name()).unwrap();
            let mut mob = PassiveMob::new(1, 21, BlockPos::new(0, 4, 0), 0, species, item);
            assert!(mob.permits_follow_item(|| None));
            mob.set_wandering(true, 0);
            mob.set_wander_lure(true);
            assert!(mob.permits_follow_item(|| Some(right)));
            assert!(!mob.permits_follow_item(|| Some(wrong)));
            assert!(!mob.permits_follow_item(|| None));
            mob.set_wander_lure(false);
            assert!(mob.permits_follow_item(|| Some(wrong)));
        }
    }

    #[test]
    fn classic_crop_seeds_lure_chickens_but_not_cows() {
        let feet = BlockPos::new(0, 4, 0);
        let mut chicken = PassiveMob::new(1, 21, feet, 0, Species::Chicken, 1);
        let mut cow = PassiveMob::new(2, 21, feet, 0, Species::Cow, 2);
        for mob in [&mut chicken, &mut cow] {
            mob.set_wandering(true, 0);
            mob.set_wander_lure(true);
        }
        // These four items are available on every supported protocol. This
        // changes held-item attraction, not the separate feeding transaction.
        for seed in ["wheat_seeds", "beetroot_seeds", "melon_seeds", "pumpkin_seeds"] {
            assert!(chicken.permits_follow_item(|| Some(seed)));
            assert!(!cow.permits_follow_item(|| Some(seed)));
        }
        for item in ["wheat", "beetroot", "melon_slice", "pumpkin"] {
            assert!(!chicken.permits_follow_item(|| Some(item)));
        }
        assert!(cow.permits_follow_item(|| Some("wheat")));
    }

    #[test]
    fn cow_fixture_uses_versioned_living_type_without_chicken_interactions() {
        let cow_id = morecore_data::entity_type_by_name("cow").unwrap();
        let chicken_id = morecore_data::entity_type_by_name("chicken").unwrap();
        let start = BlockPos::new(0, 4, 0);
        let cow = PassiveMob::new(1, 21, start, 0, Species::Cow, cow_id);
        assert!(!cow.species.supports_chicken_interactions());
        assert!(Species::Chicken.supports_chicken_interactions());
        for version in [
            ProtocolVersion::V1_16_5,
            ProtocolVersion::V1_21_4,
            ProtocolVersion::V1_21_11,
        ] {
            let packet = cow.spawn_packet(version).unwrap();
            assert_eq!(
                packet.entity_type,
                i32::from(morecore_data::remap::entity_type(version, cow_id).unwrap())
            );
            assert_ne!(
                Some(packet.entity_type),
                morecore_data::remap::entity_type(version, chicken_id).map(i32::from)
            );
            assert_eq!(packet.pos, center(start));
        }
    }

    #[test]
    fn only_creator_connection_can_feed_once() {
        let chicken = morecore_data::entity_type_by_name("chicken").unwrap();
        let mut entity = chicken_fixture(1, 21, BlockPos::new(0, 4, 0), 0, chicken);
        assert!(entity.may_feed(21));
        assert!(!entity.may_feed(22));
        assert!(matches!(
            entity.mark_fed([0.5, 4.0 + EYE_HEIGHT, 0.5], 20),
            ViewUpdate::Fed { turned: false }
        ));
        assert!(!entity.may_feed(21));
        assert!(!entity.may_feed(22));
        assert_eq!(entity.next_contact, 30);
    }

    #[test]
    fn committed_feed_rotates_to_feeder_without_moving_and_keeps_lifetime_cap() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let start = BlockPos::new(2, 4, 0);
        let mut entity = chicken_fixture(41, 5, start, 0, canonical);
        assert!(entity.may_feed(5));
        assert!(matches!(
            entity.mark_fed([0.5, 5.62, 0.5], 20),
            ViewUpdate::Fed { turned: true }
        ));
        assert_eq!(entity.position(), center(start));
        assert_eq!(entity.feet(), start);
        assert_eq!((angle_byte(entity.yaw), angle_byte(entity.pitch)), (64, 237));
        assert!(!entity.may_feed(5));
        assert!(!entity.may_feed(99));
        assert_eq!(entity.next_contact, 30);
    }

    #[test]
    fn spar_panic_is_opt_in_and_consumes_one_delayed_away_attempt() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let mut chicken = chicken_fixture(1, 21, BlockPos::new(0, 4, 0), 0, canonical);
        chicken.set_sparring(true);
        assert_eq!(chicken.commit_spar_hit(21, 0), Some(false));
        chicken.schedule_spar_panic([-1.0, 4.0, 1.0], 0);
        assert!(!chicken.has_panic());
        chicken.set_flee_when_hurt(true);
        assert_eq!(chicken.commit_spar_hit(21, 10), Some(false));
        chicken.schedule_spar_panic([-1.0, 4.0, 1.0], 10);
        assert_eq!(chicken.due_panic_candidates(11), [None, None]);
        assert_eq!(
            chicken.due_panic_candidates(12),
            [Some(Step::East), Some(Step::North)]
        );
        assert_eq!(chicken.due_panic_candidates(12), [None, None]);
        assert!(!chicken.has_panic());
        chicken.schedule_spar_panic([-1.0, 4.0, 1.0], 20);
        chicken.set_flee_when_hurt(false);
        assert!(!chicken.has_panic());
    }

    #[test]
    fn passive_spar_is_owner_only_bounded_and_never_resets_on_toggle() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let mut chicken = chicken_fixture(1, 21, BlockPos::new(0, 4, 0), 0, canonical);
        assert_eq!(chicken.commit_spar_hit(21, 0), None);
        chicken.set_sparring(true);
        assert_eq!(chicken.commit_spar_hit(22, 0), None);
        assert_eq!(chicken.commit_spar_hit(21, 0), Some(false));
        assert_eq!(chicken.commit_spar_hit(21, 9), None);
        chicken.set_sparring(false);
        assert_eq!(chicken.commit_spar_hit(21, 10), None);
        chicken.set_sparring(true);
        assert_eq!(chicken.commit_spar_hit(21, 10), Some(false));
        assert_eq!(chicken.commit_spar_hit(21, 20), Some(false));
        assert_eq!(chicken.commit_spar_hit(21, 30), Some(true));
        assert_eq!(chicken.commit_spar_hit(21, 40), None);
    }

    #[test]
    fn passive_glow_toggles_only_the_shared_glow_flag() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let start = BlockPos::new(0, 4, 0);
        let mut chicken = chicken_fixture(1, 21, start, 0, canonical);
        assert!(!chicken.set_glowing(false));
        assert!(chicken.set_glowing(true));
        assert!(!chicken.set_glowing(true));
        assert_eq!(
            chicken.glow_metadata().entries,
            [(entity_data::SHARED_FLAGS, MetaValue::Byte(0x40))]
        );
        assert!(chicken.set_glowing(false));
        assert_eq!(
            chicken.glow_metadata().entries,
            [(entity_data::SHARED_FLAGS, MetaValue::Byte(0))]
        );
        assert_eq!(chicken.position(), center(start));
    }

    #[test]
    fn idle_peck_is_opt_in_restores_view_and_yields_to_contact() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let start = BlockPos::new(0, 4, 0);
        let mut chicken = chicken_fixture(1, 21, start, 0, canonical);
        assert!(chicken.face_actor([1.5, 5.0, 0.5], 0));
        let initial_pitch = chicken.pitch;
        assert!(!chicken.poll_peck(40));
        chicken.set_pecking(true, 40);
        assert!(!chicken.poll_peck(79));
        assert!(chicken.poll_peck(80));
        assert_eq!(chicken.pitch, PECK_PITCH);
        assert!(!chicken.poll_peck(83));
        assert!(chicken.poll_peck(84));
        assert_eq!(chicken.pitch, initial_pitch);
        assert!(chicken.poll_peck(120));
        assert!(chicken.face_actor([0.5, 4.0, 2.5], 121));
        let contact_pitch = chicken.pitch;
        assert!(!chicken.poll_peck(124));
        assert_eq!(chicken.pitch, contact_pitch);
        assert!(chicken.poll_peck(160));
        chicken.set_pecking(false, 161);
        assert!(chicken.poll_peck(161));
        assert_eq!(chicken.pitch, contact_pitch);
        assert!(!chicken.poll_peck(250));
        assert_eq!(chicken.position(), center(start));
    }

    #[test]
    fn short_navigation_refuses_stale_region_and_hidden_path_cells() {
        let home = Some(3);
        let other = Some(4);
        for (fixture, target, visible) in [
            (None, None, true),
            (home, None, true),
            (None, home, true),
            (home, other, true),
            (home, home, false),
        ] {
            assert!(NavigationScope::admit(fixture, target, visible).is_none());
        }
        let scope = NavigationScope::admit(home, home, true).unwrap();
        assert!(scope.permits(home, true));
        assert!(!scope.permits(home, false));
        assert!(!scope.permits(other, true));
        assert!(!scope.permits(None, true));
        let next = NavigationScope::admit(other, other, true).unwrap();
        assert!(!next.permits(home, true));
        assert!(next.permits(other, true));
    }

    #[test]
    fn lost_tether_returns_only_after_a_real_approach_and_disarms_at_home() {
        let mut goal = TetherState::Dormant;
        assert!(!goal.on_lost(false));
        goal.on_followed();
        assert_eq!(goal, TetherState::Tracking);
        assert!(goal.on_lost(false));
        assert_eq!(goal, TetherState::Returning);
        assert!(goal.on_lost(false));
        goal.on_followed();
        assert_eq!(goal, TetherState::Tracking);
        assert!(goal.on_lost(false));
        assert!(!goal.on_lost(true));
        assert!(!goal.on_lost(false));
    }

    #[test]
    fn blocked_goal_retry_caps_resets_and_never_replays_missed_deadlines() {
        let mut retry = GoalRetry::default();
        for (now, due) in [(0, 40), (40, 120), (120, 280), (2_000, 2_160)] {
            assert_eq!(retry.observe(now, 20, true), due);
        }
        assert_eq!(retry.observe(2_161, 20, false), 2_181);
        assert_eq!(retry.observe(2_190, 20, true), 2_230);
        assert_eq!(retry.observe(u64::MAX - 1, 20, true), u64::MAX);
    }

    #[test]
    fn bounded_goal_detour_checks_all_cells_and_requires_net_progress() {
        let start = BlockPos::new(0, 4, 0);
        let mut probes = Vec::new();
        let owner = [4.5, 4.0, 0.5];
        let bounded = Some;
        let selected = select_shallow_detour(start, Step::East, owner, bounded, |cell| {
            probes.push(cell);
            cell != BlockPos::new(1, 4, 1)
        });
        assert_eq!(selected, Some([Step::North, Step::East, Step::East]));
        assert_eq!(
            probes,
            [
                BlockPos::new(0, 4, 1),
                BlockPos::new(1, 4, 1),
                BlockPos::new(0, 4, -1),
                BlockPos::new(1, 4, -1),
                BlockPos::new(2, 4, -1),
            ]
        );
        assert_eq!(
            select_shallow_detour(
                start,
                Step::East,
                owner,
                |pos| (pos.x < 2).then_some(pos),
                |_| true
            ),
            None
        );
        assert_eq!(
            select_shallow_detour(start, Step::East, [0.6, 4.0, 0.5], bounded, |_| panic!(
                "no progress"
            )),
            None
        );
    }

    #[test]
    fn bounded_goal_detour_prefers_nearer_endpoint_and_falls_back() {
        let from = BlockPos::new(0, 4, 0);
        let owner = [4.5, 4.0, -0.5];
        let north = BlockPos::new(0, 4, -1);
        let mut probes = Vec::new();
        let best = select_shallow_detour(from, Step::East, owner, Some, |cell| {
            probes.push(cell);
            true
        });
        assert_eq!(best, Some([Step::North, Step::East, Step::East]));
        assert_eq!(probes, [north, BlockPos::new(1, 4, -1), BlockPos::new(2, 4, -1)]);
        assert_eq!(
            select_shallow_detour(from, Step::East, owner, Some, |cell| cell != north),
            Some([Step::South, Step::East, Step::East])
        );
    }

    #[test]
    fn bounded_detour_continues_around_corner_without_reversing() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let start = BlockPos::new(0, 4, 0);
        let owner = [3.1, 4.0, -2.0];
        let south = BlockPos::new(0, 4, 1);
        let corner = BlockPos::new(1, 4, 1);
        let end = BlockPos::new(2, 4, 1);
        let configured = || {
            let mut chicken = chicken_fixture(1, 21, start, 0, canonical);
            chicken.set_wandering(true, 0);
            chicken.set_wander_following(true);
            chicken.set_wander_navigating(true, 0);
            chicken
        };
        let prepare = || {
            let mut chicken = configured();
            assert_eq!(
                chicken.follow_detour(owner, 20, |p| [south, corner, end].contains(&p)),
                Some(Step::South)
            );
            chicken.commit_step(south, Step::South, 20);
            assert_eq!(chicken.follow_candidates(owner)[0], Some(Step::North));
            chicken
        };
        let mut chicken = prepare();
        assert_eq!(
            chicken.continue_detour(owner, 40, |p| p == corner),
            Some(Step::East)
        );
        chicken.commit_step(corner, Step::East, 40);
        assert_eq!(chicken.continue_detour(owner, 60, |p| p == end), Some(Step::East));
        chicken.commit_step(end, Step::East, 60);
        assert_eq!(
            chicken.continue_detour(owner, 80, |_| panic!("already exhausted")),
            None
        );

        let mut blocked = prepare();
        assert_eq!(blocked.continue_detour(owner, 40, |_| false), None);
        assert_eq!(
            blocked.continue_detour(owner, 60, |_| panic!("must not retry")),
            None
        );
        assert_eq!(
            prepare().continue_detour([3.2, 4.0, -2.0], 40, |_| panic!("owner moved")),
            None
        );
        assert_eq!(
            prepare().continue_detour(owner, 41, |_| panic!("missed due tick")),
            None
        );
        for interrupted in [None, Some([3.2, 4.0, -2.0])] {
            let mut observed = prepare();
            observed.observe_detour_owner(Some(owner));
            assert!(observed.has_detour());
            observed.observe_detour_owner(interrupted);
            observed.observe_detour_owner(Some(owner));
            assert_eq!(
                observed.continue_detour(owner, 40, |_| panic!("interrupted path must not revive")),
                None
            );
        }
        let mut mode = prepare();
        mode.set_wander_following(false);
        mode.set_wander_following(true);
        assert_eq!(mode.continue_detour(owner, 40, |_| panic!("mode changed")), None);
    }

    #[test]
    fn bounded_follow_approaches_only_a_local_same_level_target() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let mut chicken = chicken_fixture(1, 21, BlockPos::new(0, 4, 0), 0, canonical);
        chicken.set_wandering(true, 0);
        assert!(!chicken.follows_owner());
        chicken.set_wander_following(true);
        assert!(chicken.follows_owner());
        assert_eq!(
            chicken.follow_candidates([3.5, 4.0, -3.5]),
            [Some(Step::North), Some(Step::East)]
        );
        assert_eq!(
            chicken.follow_candidates([-2.5, 4.0, 0.5]),
            [Some(Step::West), None]
        );
        for owner in [
            [2.5, 4.0, 0.5],
            [7.0, 4.0, 0.5],
            [3.5, 5.0, 0.5],
            [f64::NAN, 4.0, 0.5],
        ] {
            assert_eq!(chicken.follow_candidates(owner), [None, None]);
        }
    }

    #[test]
    fn wander_climbing_is_opt_in_and_cannot_stack_height_steps() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let start = BlockPos::new(0, 4, 0);
        let mut chicken = chicken_fixture(1, 21, start, 0, canonical);
        chicken.set_wandering(true, 0);
        let east = Step::East.destination(start);
        assert_eq!(chicken.wander_step_up(east), None);
        chicken.set_wander_climbing(true);
        assert_eq!(chicken.wander_step_up(east), Some(BlockPos::new(1, 5, 0)));
        chicken.commit_step(BlockPos::new(1, 5, 0), Step::East, 20);
        assert_eq!(chicken.wander_step_up(BlockPos::new(2, 5, 0)), None);
        assert_eq!(chicken.feet(), BlockPos::new(1, 5, 0));
    }

    #[test]
    fn wander_descent_requires_climb_and_returns_only_to_origin_height() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let start = BlockPos::new(0, 4, 0);
        let mut chicken = chicken_fixture(1, 21, start, 0, canonical);
        chicken.set_wandering(true, 0);
        chicken.set_wander_climbing(true);
        assert_eq!(chicken.wander_step_down(Step::East.destination(start)), None);
        let elevated = BlockPos::new(1, 5, 0);
        chicken.commit_step(elevated, Step::East, 20);
        let flat = Step::South.destination(elevated);
        let lower = BlockPos::new(1, 4, 1);
        assert_eq!(chicken.wander_step_down(flat), Some(lower));
        chicken.set_wander_climbing(false);
        assert_eq!(chicken.wander_step_down(flat), None);
        chicken.set_wander_climbing(true);
        chicken.commit_step(lower, Step::South, 40);
        assert_eq!(chicken.wander_step_down(Step::South.destination(lower)), None);
    }

    #[test]
    fn wander_avoidance_candidates_rotate_once_without_repetition() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let mut chicken = chicken_fixture(1, 21, BlockPos::new(0, 4, 0), 0, canonical);
        chicken.set_wandering(true, 0);
        assert!(chicken.wander_candidates(Step::West).eq([Step::West]));
        chicken.set_wander_avoidance(true);
        assert!(
            chicken
                .wander_candidates(Step::West)
                .eq([Step::West, Step::North, Step::East, Step::South])
        );
        assert_eq!(chicken.due_wander_step(20), Some(Step::East));
        assert_eq!(chicken.due_wander_step(20), None);
        chicken.set_wandering(false, 20);
        chicken.set_wandering(true, 21);
        assert!(chicken.wander_candidates(Step::East).eq([Step::East]));
    }

    #[test]
    fn accepted_contact_holds_wander_then_resumes_same_heading_once() {
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let start = BlockPos::new(0, 4, 0);
        let mut chicken = chicken_fixture(1, 21, start, 0, canonical);
        chicken.set_wandering(true, 0);
        assert!(chicken.face_actor([2.5, 5.62, 0.5], 19));
        assert_eq!(chicken.position(), center(start));
        assert_eq!(chicken.due_wander_step(20), None);
        assert_eq!(chicken.due_wander_step(28), None);
        assert_eq!(chicken.due_wander_step(29), Some(Step::East));
        assert_eq!(chicken.due_wander_step(29), None);

        // A non-finite target does not delay a scheduled attempt.
        assert!(!chicken.face_actor([f64::NAN, 5.62, 0.5], 48));
        assert_eq!(chicken.due_wander_step(49), Some(Step::South));
        assert_eq!(chicken.due_wander_step(49), None);
    }

    #[test]
    fn wander_is_opt_in_spaced_and_does_not_replay_missed_attempts() {
        let feet = BlockPos::new(0, 4, 0);
        let mut chicken = chicken_fixture(
            1,
            21,
            feet,
            0,
            morecore_data::entity_type_by_name("chicken").unwrap(),
        );
        assert_eq!(chicken.due_wander_step(100), None);
        chicken.set_wandering(true, 100);
        chicken.set_wandering(true, 110);
        assert_eq!(chicken.due_wander_step(119), None);
        assert_eq!(chicken.due_wander_step(120), Some(Step::East));
        assert_eq!(chicken.due_wander_step(120), None);
        // If East is blocked, the scheduler changes heading but not the entity.
        assert_eq!(chicken.feet, feet);
        assert_eq!(chicken.due_wander_step(200), Some(Step::South));
        assert_eq!(chicken.due_wander_step(201), None);
        chicken.set_wandering(false, 201);
        assert_eq!(chicken.due_wander_step(500), None);
        chicken.set_wandering(true, 500);
        assert_eq!(chicken.due_wander_step(520), Some(Step::East));
        assert_eq!(chicken.due_wander_step(2_400), None);
    }

    #[test]
    fn regional_follow_plan_skips_tether_refusal_and_checks_due_tick_cooldown() {
        let start = BlockPos::new(0, 4, 0);
        let mut chicken = PassiveMob::new(42, 7, start, 100, Species::Chicken, 1);
        let from = BlockPos::new(4, 4, 4);
        chicken.commit_step(from, Step::South, 200);
        let owner = [7.5, 4.0, 2.5];
        let due = 200 + STEP_COOLDOWN;
        assert_eq!(
            chicken.follow_candidates(owner),
            [Some(Step::East), Some(Step::North)]
        );
        assert_eq!(
            chicken.planned_follow_step(owner, due - 1, |_, _| panic!("cooldown")),
            None
        );
        let mut candidates = Vec::new();
        assert_eq!(
            chicken.planned_follow_step(owner, due, |from, to| {
                candidates.push((from, to));
                true
            }),
            Some(Step::North)
        );
        assert_eq!(candidates, [(from, BlockPos::new(4, 4, 3))]);
        assert_eq!(chicken.feet(), from);
    }

    #[test]
    fn steps_respect_cooldown_anchor_and_angle_without_mutating_when_planned() {
        let feet = BlockPos::new(-1, 4, 2);
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let mut chicken = chicken_fixture(72, 1, feet, 20, canonical);
        assert!(Step::parse("up").is_none());
        let (from, to) = chicken.plan_step(Step::West, 20).unwrap();
        assert_eq!((from, to), (feet, BlockPos::new(-2, 4, 2)));
        assert_eq!(chicken.pos, [-0.5, 4.0, 2.5]);
        chicken.commit_step(to, Step::West, 20);
        assert!(
            chicken
                .plan_step(Step::South, 29)
                .unwrap_err()
                .contains("cooldown")
        );
        let packet = chicken.spawn_packet(ProtocolVersion::V1_21_11).unwrap();
        assert_eq!(packet.pos, [-1.5, 4.0, 2.5]);
        assert_eq!((packet.yaw, packet.head_yaw), (90.0, 90.0));

        for i in 1..MAX_STEP_DISTANCE {
            let time = 20 + STEP_COOLDOWN * u64::from(i);
            let (_, to) = chicken.plan_step(Step::West, time).unwrap();
            chicken.commit_step(to, Step::West, time);
        }
        let time = 20 + STEP_COOLDOWN * u64::from(MAX_STEP_DISTANCE);
        assert!(
            chicken
                .plan_step(Step::South, time)
                .unwrap_err()
                .contains("farther")
        );
        assert!(chicken.plan_step(Step::East, time).is_ok());
        assert!(
            chicken
                .plan_step(Step::East, 2420)
                .unwrap_err()
                .contains("expired")
        );
    }

    #[test]
    fn chicken_contact_updates_bounded_eye_pitch_and_step_resets_it() {
        let feet = BlockPos::new(0, 4, 0);
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let mut chicken = chicken_fixture(72, 1, feet, 0, canonical);
        let level = 4.0 + EYE_HEIGHT;
        assert!(!chicken.face_actor([0.5, level, 0.5], 0));
        assert!(!chicken.face_actor([f64::NAN, level, 0.5], 0));
        assert!(chicken.face_actor([0.5, level + 1.0, 2.5], 10));
        assert_eq!(chicken.yaw, 0.0);
        assert_eq!(angle_byte(chicken.pitch), 237);
        assert!(!chicken.face_actor([0.5, level + 1.0, 2.5], 20));
        assert!(chicken.face_actor([0.5, level - 1.0, 0.5], 30));
        for v in [
            ProtocolVersion::V1_16_5,
            ProtocolVersion::V1_21_4,
            ProtocolVersion::V1_21_11,
        ] {
            let packet = chicken.spawn_packet(v).unwrap();
            assert_eq!((packet.yaw, packet.pitch), (0.0, 40.0));
            assert_eq!(packet.pos, center(feet));
        }
        let (_, to) = chicken.plan_step(Step::West, 40).unwrap();
        chicken.commit_step(to, Step::West, 40);
        assert_eq!((chicken.yaw, chicken.pitch), (90.0, 0.0));
    }

    #[test]
    fn one_fixed_chicken_has_versioned_type_range_and_bounded_lifetime() {
        let feet = BlockPos::new(-1, 4, 2);
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let chicken = chicken_fixture(72, 1, feet, 20, canonical);
        assert!(chicken.in_range([31.5, 4.0, 2.5]));
        assert!(!chicken.in_range([31.501, 4.0, 2.5]));
        assert!(!chicken.in_range([-0.5, f64::NAN, 2.5]));
        assert!(!chicken.expired(2419));
        assert!(chicken.expired(2420));
        for (version, ty) in [
            (ProtocolVersion::V1_16_5, 9),
            (ProtocolVersion::V1_21_4, 25),
            (ProtocolVersion::V1_21_11, 26),
        ] {
            let packet = chicken.spawn_packet(version).unwrap();
            assert_eq!(packet.entity_type, ty);
            assert_eq!(packet.entity_id, 72);
            assert_eq!(packet.kind, SpawnKind::Living);
            assert_eq!(packet.pos, [-0.5, 4.0, 2.5]);
        }
    }
}
