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

pub(super) fn touched_columns(center: f64) -> [Option<i32>; 2] {
    let own = center.floor() as i32;
    let low = (center - 0.3).floor() as i32;
    let high = (center + 0.3).ceil() as i32 - 1;
    let neighbor = if low != own {
        Some(low)
    } else {
        (high != own).then_some(high)
    };
    [Some(own), neighbor]
}

/// Read only loaded cells overlapped by the standing or crouched player box (up to twelve).
/// Prefer the center column when several portal blocks overlap. End gateways remain separate.
pub(super) fn detect(
    pos: [f64; 3],
    sneaking: bool,
    block: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<PortalKind> {
    sample_contact(pos, sneaking, block).flatten()
}

/// Outer None is uncertain terrain, not proof the player left a portal.
pub(super) fn sample_contact(
    pos: [f64; 3],
    sneaking: bool,
    mut block: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<Option<PortalKind>> {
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
    let feet = y.floor() as i32;
    let height = if sneaking { 1.5 } else { 1.8 };
    // Landing exactly at a block boundary does not overlap the next cell.
    let top_exclusive = (y + height).ceil() as i32;
    let mut unknown = false;
    for bx in touched_columns(x).into_iter().flatten() {
        for bz in touched_columns(z).into_iter().flatten() {
            for by in feet..top_exclusive {
                let Some(state) = block(BlockPos::new(bx, by, bz)).filter(|s| s.is_valid()) else {
                    unknown = true;
                    continue;
                };
                match state.block().name {
                    "nether_portal" => return Some(Some(PortalKind::Nether)),
                    "end_portal" => return Some(Some(PortalKind::End)),
                    _ => {}
                }
            }
        }
    }
    (!unknown).then_some(None)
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

    pub(super) fn observe_uncertain(&mut self) {
        self.dwell = None;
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
    fn unavailable_contact_does_not_clear_restored_portal_exit_guard() {
        let position = [0.5, 65.0, 0.5];
        let portal = BlockState::default_of("nether_portal").unwrap();
        let kind = Some(PortalKind::Nether);
        let mut timer = PortalTimer::default();
        timer.guard_restored_position();
        for unknown in [None, Some(BlockState(u16::MAX))] {
            assert_eq!(
                sample_contact(position, false, |p| if p.y == 65 {
                    unknown
                } else {
                    Some(BlockState::AIR)
                }),
                None
            );
            timer.observe_uncertain();
            assert_eq!(timer.observe(kind, GameMode::Creative, 4), None);
        }
        assert_eq!(sample_contact(position, false, |_| Some(portal)), Some(kind));
        assert_eq!(
            sample_contact(position, false, |_| Some(BlockState::AIR)),
            Some(None)
        );
        timer.observe(None, GameMode::Creative, 8);
        assert_eq!(timer.observe(kind, GameMode::Creative, 12), kind);
    }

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
    fn samples_center_column_first_in_the_player_body() {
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
    fn loaded_portal_edge_contact_crosses_a_column_without_probing_beyond_the_body() {
        let portal = BlockState::parse("nether_portal[axis=x]").unwrap();
        // X=15 and X=16 are in different chunks. The player remains in the first
        // center column but overlaps the edge of a known portal in the second.
        let adjacent = BlockPos::new(16, 64, 0);
        let mut probes = Vec::new();
        let kind = detect([15.8, 64.0, 0.5], false, |p| {
            probes.push(p);
            (p == adjacent).then_some(portal)
        });
        assert_eq!(kind, Some(PortalKind::Nether));
        assert_eq!(
            probes,
            [BlockPos::new(15, 64, 0), BlockPos::new(15, 65, 0), adjacent]
        );
        assert_eq!(
            detect([15.7, 64.0, 0.5], false, |p| (p == adjacent).then_some(portal)),
            None
        );

        let mut corner = Vec::new();
        assert_eq!(
            detect([15.8, 64.3, -0.1], false, |p| {
                corner.push(p);
                None
            }),
            None
        );
        assert_eq!(corner.len(), 12);
        assert!(
            corner
                .iter()
                .all(|p| [15, 16].contains(&p.x) && [-1, 0].contains(&p.z) && (64..=66).contains(&p.y))
        );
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
