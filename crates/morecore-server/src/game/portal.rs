//! Candidate detection and timing for existing portal blocks. This module has no world mutation,
//! generation, packet handling or permission checks. Its caller supplies loaded server terrain.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Dimension, GameMode};

const NETHER_DELAY: u64 = 80;
const PORTAL_COOLDOWN: u64 = 300;
const MAX_SAMPLE_GAP: u64 = 8;
const BORDER: f64 = 29_999_984.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PortalKind {
    Nether,
    End,
}

impl PortalKind {
    pub(super) fn destination(self, source: Dimension) -> Option<Dimension> {
        match (self, source) {
            (Self::Nether, Dimension::Overworld) => Some(Dimension::Nether),
            (Self::Nether, Dimension::Nether) => Some(Dimension::Overworld),
            (Self::End, Dimension::Overworld) => Some(Dimension::End),
            (Self::End, Dimension::End) => Some(Dimension::Overworld),
            _ => None,
        }
    }
}

/// Sample only the loaded center column, covering the vertical cells overlapped by a
/// standing or crouched player. End gateways remain separate from End portals.
pub(super) fn detect(
    pos: [f64; 3],
    sneaking: bool,
    mut block: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<PortalKind> {
    let [x, y, z] = pos;
    if !x.is_finite()
        || !y.is_finite()
        || !z.is_finite()
        || x.abs() >= 30_000_000.0
        || z.abs() >= 30_000_000.0
        || y.abs() >= 2.0e7
    {
        return None;
    }
    let (x, z) = (x.floor() as i32, z.floor() as i32);
    let feet = y.floor() as i32;
    let height = if sneaking { 1.5 } else { 1.8 };
    // Landing exactly at a block boundary does not overlap the next cell.
    let top_exclusive = (y + height).ceil() as i32;
    (feet..top_exclusive).find_map(|y| {
        let state = block(BlockPos::new(x, y, z))?;
        match state.block().name {
            "nether_portal" => Some(PortalKind::Nether),
            "end_portal" => Some(PortalKind::End),
            _ => None,
        }
    })
}

#[derive(Default)]
pub(super) struct PortalTimer {
    dwell: Option<(PortalKind, u64, u64)>,
    cooldown_until: u64,
    needs_exit: bool,
}

impl PortalTimer {
    /// Returns a transition candidate only. Call reset_at after successful teleport; if the
    /// destination was unavailable, another valid observation can offer it again later.
    pub(super) fn observe(
        &mut self,
        kind: Option<PortalKind>,
        mode: GameMode,
        tick: u64,
    ) -> Option<PortalKind> {
        let Some(kind) = kind else {
            self.dwell = None;
            self.needs_exit = false;
            return None;
        };
        if mode == GameMode::Spectator || self.needs_exit || tick < self.cooldown_until {
            self.dwell = None;
            return None;
        }
        // Do not count unsampled time when disconnected from the normal polling cadence.
        let began = match self.dwell {
            Some((prior, start, last)) if prior == kind && tick >= last && tick - last <= MAX_SAMPLE_GAP => {
                start
            }
            _ => tick,
        };
        self.dwell = Some((kind, began, tick));
        (kind == PortalKind::End || mode == GameMode::Creative || tick - began >= NETHER_DELAY)
            .then_some(kind)
    }

    /// On reconnect, a saved exit position can already be inside a portal. Require a real exit
    /// after the surrounding chunk arrives, rather than immediately bouncing back after login.
    pub(super) fn guard_restored_position(&mut self) {
        self.needs_exit = true;
    }

    pub(super) fn reset_at(&mut self, tick: u64) {
        self.dwell = None;
        self.cooldown_until = tick.saturating_add(PORTAL_COOLDOWN);
        self.needs_exit = true;
    }
}

/// Coordinates for exit search only; this does not choose a safe arrival block.
pub(super) fn scaled_target(source: Dimension, target: Dimension, pos: [f64; 3]) -> [f64; 3] {
    let scale = match (source, target) {
        (Dimension::Overworld, Dimension::Nether) => 0.125,
        (Dimension::Nether, Dimension::Overworld) => 8.0,
        _ => 1.0,
    };
    let axis = |value: f64| {
        if value.is_nan() {
            0.0
        } else {
            (value * scale).clamp(-BORDER, BORDER)
        }
    };
    [axis(pos[0]), pos[1], axis(pos[2])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_position_inside_portal_must_exit_before_reentry() {
        let mut timer = PortalTimer::default();
        timer.guard_restored_position();
        assert_eq!(
            timer.observe(Some(PortalKind::Nether), GameMode::Creative, 4),
            None
        );
        assert_eq!(timer.observe(None, GameMode::Creative, 8), None);
        assert_eq!(
            timer.observe(Some(PortalKind::Nether), GameMode::Creative, 12),
            Some(PortalKind::Nether)
        );
    }

    #[test]
    fn dimension_routes_are_deliberate_and_scale_is_bounded() {
        use Dimension::{End, Nether, Overworld};
        assert_eq!(PortalKind::Nether.destination(Overworld), Some(Nether));
        assert_eq!(PortalKind::Nether.destination(Nether), Some(Overworld));
        assert_eq!(PortalKind::Nether.destination(End), None);
        assert_eq!(PortalKind::End.destination(Overworld), Some(End));
        assert_eq!(PortalKind::End.destination(End), Some(Overworld));
        assert_eq!(PortalKind::End.destination(Nether), None);
        assert_eq!(
            scaled_target(Overworld, Nether, [-80.0, 64.0, 8.0]),
            [-10.0, 64.0, 1.0]
        );
        assert_eq!(
            scaled_target(Nether, Overworld, [5.0e6, 70.0, -5.0e6]),
            [BORDER, 70.0, -BORDER]
        );
    }

    #[test]
    fn samples_only_loaded_center_blocks_in_the_player_body() {
        let portal = BlockState::parse("nether_portal[axis=x]").unwrap();
        let mut probes = Vec::new();
        let got = detect([-0.01, 63.25, 16.9], false, |pos| {
            probes.push(pos);
            (pos.y == 64).then_some(portal)
        });
        assert_eq!(probes, [BlockPos::new(-1, 63, 16), BlockPos::new(-1, 64, 16)]);
        assert_eq!(got, Some(PortalKind::Nether));
        assert_eq!(
            detect([f64::NAN, 1.0, 2.0], false, |_| panic!(
                "invalid coordinate probed"
            )),
            None
        );
        let gateway = BlockState::parse("end_gateway").unwrap();
        assert_eq!(detect([0.0; 3], false, |_| Some(gateway)), None);
        let end = BlockState::parse("end_portal").unwrap();
        assert_eq!(detect([0.0; 3], false, |_| Some(end)), Some(PortalKind::End));
    }

    #[test]
    fn upper_portal_contact_is_observed_standing_not_crouched() {
        let upper = BlockPos::new(-1, 65, 16);
        let pos = [-0.01, 63.25, 16.9];
        let portal = BlockState::parse("nether_portal[axis=x]").unwrap();
        let mut probes = Vec::new();
        let standing = detect(pos, false, |p| {
            probes.push(p);
            (p == upper).then_some(portal)
        });
        assert_eq!(standing, Some(PortalKind::Nether));
        assert_eq!(
            probes,
            [BlockPos::new(-1, 63, 16), BlockPos::new(-1, 64, 16), upper]
        );
        assert_eq!(detect(pos, true, |p| (p == upper).then_some(portal)), None);
        let boundary = [-0.01, 63.5, 16.9];
        assert_eq!(detect(boundary, true, |p| (p == upper).then_some(portal)), None);
    }

    #[test]
    fn survival_requires_observed_dwell_and_restarts_after_a_gap() {
        let mut timer = PortalTimer::default();
        let portal = Some(PortalKind::Nether);
        for tick in (0..80).step_by(4) {
            assert_eq!(timer.observe(portal, GameMode::Survival, tick), None);
        }
        assert_eq!(timer.observe(portal, GameMode::Survival, 80), portal);
        assert_eq!(timer.observe(portal, GameMode::Survival, 120), None);
        for tick in (124..200).step_by(4) {
            assert_eq!(timer.observe(portal, GameMode::Survival, tick), None);
        }
        assert_eq!(timer.observe(portal, GameMode::Survival, 200), portal);
        assert_eq!(timer.observe(None, GameMode::Survival, 204), None);
        assert_eq!(timer.observe(portal, GameMode::Survival, 208), None);
    }

    #[test]
    fn instantaneous_modes_still_need_cooldown_and_exit_after_teleport() {
        let mut timer = PortalTimer::default();
        let nether = Some(PortalKind::Nether);
        let end = Some(PortalKind::End);
        assert_eq!(timer.observe(end, GameMode::Spectator, 1), None);
        assert_eq!(timer.observe(end, GameMode::Survival, 2), end);
        assert_eq!(timer.observe(nether, GameMode::Creative, 4), nether);
        timer.reset_at(4);
        assert_eq!(timer.observe(nether, GameMode::Creative, 304), None);
        assert_eq!(timer.observe(None, GameMode::Creative, 308), None);
        assert_eq!(timer.observe(nether, GameMode::Creative, 312), nether);
        timer.reset_at(312);
        assert_eq!(timer.observe(None, GameMode::Creative, 316), None);
        assert_eq!(timer.observe(nether, GameMode::Creative, 608), None);
        assert_eq!(timer.observe(nether, GameMode::Creative, 612), nether);
    }
}
