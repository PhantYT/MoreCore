//! Read-only view for the future plugin coordinator. A caller supplies an
//! already-owned, immutable chunk; this never performs lookup or I/O.
use crate::plugin_host_scope::HostLease;
use morecore_data::BlockState;
use morecore_types::{BlockPos, ChunkPos, Dimension};
use morecore_world::Chunk;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewStamp {
    pub dimension: Dimension,
    pub chunk: ChunkPos,
    /// Host-assigned identity of this loaded chunk instance, not its position.
    pub incarnation: u64,
    pub revision: u64,
}

pub struct BlockView<'a> {
    chunk: &'a Chunk,
    stamp: ViewStamp,
}

#[derive(Debug, Eq, PartialEq)]
pub struct BlockViewValue {
    pub position: BlockPos,
    pub block_data: String,
}

impl<'a> BlockView<'a> {
    /// The coordinator owns revision assignment and the immutable lease.
    pub fn from_snapshot(chunk: &'a Chunk, stamp: ViewStamp) -> Option<Self> {
        (stamp.dimension == chunk.dimension() && stamp.chunk == chunk.pos()).then_some(Self { chunk, stamp })
    }

    /// Reject mismatched identity before reading. Block coordinates cannot
    /// wrap into a neighboring chunk, and an unavailable Y is never air.
    pub fn read(&self, stamp: ViewStamp, position: BlockPos) -> Option<BlockViewValue> {
        let state = self.read_state(stamp, position)?;
        Some(BlockViewValue {
            position,
            block_data: crate::plugin_block_data::encode(state)?,
        })
    }

    pub(crate) fn read_state(&self, stamp: ViewStamp, position: BlockPos) -> Option<BlockState> {
        if stamp != self.stamp || position.chunk() != stamp.chunk {
            return None;
        }
        let one_past_y = self
            .chunk
            .min_y()
            .checked_add(i32::try_from(self.chunk.height()).ok()?)?;
        if !(self.chunk.min_y()..one_past_y).contains(&position.y) {
            return None;
        }
        let state = self
            .chunk
            .block(position.x.rem_euclid(16), position.y, position.z.rem_euclid(16));
        state.is_valid().then_some(state)
    }
}

/// A coordinator-tagged immutable snapshot. The owner must supply the actual
/// region ID associated with the source, not a value from a plugin request.
pub struct RegionBlockLease<'a> {
    region: crate::plugin_parking::RegionId,
    view: BlockView<'a>,
}

/// A scoped callback can read only this host-supplied snapshot and only while
/// its borrowed host lease has budget. It cannot fetch another chunk.
pub struct ScopedBlockReader<'a, 'scope> {
    snapshot: &'a RegionBlockLease<'a>,
    lease: &'a mut HostLease<'scope>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopedBlockReadError {
    Unavailable,
    BudgetExhausted,
}

impl ScopedBlockReader<'_, '_> {
    pub fn read(&mut self, stamp: ViewStamp, position: BlockPos) -> Option<BlockViewValue> {
        self.read_result(stamp, position).ok()
    }

    /// Distinguish successful air from unavailable data. Invalid requests do
    /// not spend the budget; no failure triggers world lookup or loading.
    pub fn read_result(
        &mut self,
        stamp: ViewStamp,
        position: BlockPos,
    ) -> Result<BlockViewValue, ScopedBlockReadError> {
        let state = self
            .snapshot
            .view
            .read_state(stamp, position)
            .ok_or(ScopedBlockReadError::Unavailable)?;
        if !self.lease.consume() {
            return Err(ScopedBlockReadError::BudgetExhausted);
        }
        Ok(BlockViewValue {
            position,
            block_data: crate::plugin_block_data::encode(state).ok_or(ScopedBlockReadError::Unavailable)?,
        })
    }
}

impl<'a> RegionBlockLease<'a> {
    pub(crate) fn region(&self) -> crate::plugin_parking::RegionId {
        self.region
    }

    pub(crate) fn scoped<'borrow, 'scope>(
        &'borrow self,
        lease: &'borrow mut HostLease<'scope>,
    ) -> ScopedBlockReader<'borrow, 'scope> {
        ScopedBlockReader {
            snapshot: self,
            lease,
        }
    }

    pub fn from_snapshot(
        region: crate::plugin_parking::RegionId,
        chunk: &'a Chunk,
        stamp: ViewStamp,
    ) -> Option<Self> {
        Some(Self {
            region,
            view: BlockView::from_snapshot(chunk, stamp)?,
        })
    }

    pub fn read(
        &self,
        coordinator: &crate::plugin_coordination::PluginCoordination,
        actor: crate::plugin_gate::Actor,
        ticket: crate::plugin_parking::Ticket,
        stamp: ViewStamp,
        position: BlockPos,
    ) -> Option<BlockViewValue> {
        if !coordinator.may_read_region(actor, ticket, self.region) {
            return None;
        }
        self.view.read(stamp, position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::{BlockState, biome_by_name};

    #[test]
    fn block_view_refuses_stale_foreign_or_unavailable_coordinates_before_read() {
        let cp = ChunkPos::new(-2, -1);
        let mut chunk = Chunk::new_in_dimension(
            cp,
            0,
            128,
            biome_by_name("minecraft:nether_wastes").unwrap(),
            Dimension::Nether,
        );
        let stamp = ViewStamp {
            dimension: Dimension::Nether,
            chunk: cp,
            incarnation: 1,
            revision: 12,
        };
        let pos = BlockPos::new(-17, 127, -16);
        chunk
            .set_block_deferred_light(15, 127, 0, BlockState::parse("oak_log[axis=x]").unwrap())
            .unwrap();
        let view = BlockView::from_snapshot(&chunk, stamp).unwrap();
        assert_eq!(
            view.read(stamp, pos).unwrap().block_data,
            "minecraft:oak_log[axis=x]"
        );
        assert_eq!(
            view.read(stamp, BlockPos::new(-17, 1, -16)).unwrap().block_data,
            "minecraft:air"
        );
        assert!(
            view.read(
                ViewStamp {
                    revision: 11,
                    ..stamp
                },
                pos
            )
            .is_none()
        );
        assert!(
            view.read(
                ViewStamp {
                    dimension: Dimension::End,
                    ..stamp
                },
                pos
            )
            .is_none()
        );
        assert!(
            view.read(
                ViewStamp {
                    incarnation: 2,
                    ..stamp
                },
                pos
            )
            .is_none()
        );
        assert!(
            BlockView::from_snapshot(
                &chunk,
                ViewStamp {
                    dimension: Dimension::End,
                    ..stamp
                }
            )
            .is_none()
        );
        for miss in [
            BlockPos::new(-16, 127, -16),
            BlockPos::new(-17, 128, -16),
            BlockPos::new(-17, -1, -16),
        ] {
            assert!(view.read(stamp, miss).is_none());
        }
    }

    #[test]
    fn leased_block_read_requires_ready_ticket_region_revision_and_lifetime() {
        use crate::{
            plugin_coordination::PluginCoordination,
            plugin_gate::{Actor, Admission},
            plugin_parking::RegionId,
        };

        let cp = ChunkPos::new(0, -1);
        let chunk = Chunk::new_in_dimension(
            cp,
            0,
            128,
            biome_by_name("minecraft:nether_wastes").unwrap(),
            Dimension::Nether,
        );
        let stamp = ViewStamp {
            dimension: Dimension::Nether,
            chunk: cp,
            incarnation: 1,
            revision: 1,
        };
        let pos = BlockPos::new(0, 10, -1);
        let [own, remote, unrelated] = [RegionId(1), RegionId(2), RegionId(3)];
        let lease = RegionBlockLease::from_snapshot(remote, &chunk, stamp).unwrap();
        let other = RegionBlockLease::from_snapshot(unrelated, &chunk, stamp).unwrap();
        let mut coordinator = PluginCoordination::default();
        let owner = Actor(1);
        assert_eq!(coordinator.enter(owner), Some(Admission::Acquired));
        let ticket = coordinator.park(owner, own, &[(remote, false)]).unwrap();
        assert!(lease.read(&coordinator, owner, ticket, stamp, pos).is_none());
        assert!(coordinator.parked(ticket, remote));
        assert_eq!(
            lease
                .read(&coordinator, owner, ticket, stamp, pos)
                .unwrap()
                .block_data,
            "minecraft:air"
        );
        assert!(
            lease
                .read(
                    &coordinator,
                    owner,
                    ticket,
                    ViewStamp { revision: 2, ..stamp },
                    pos
                )
                .is_none()
        );
        assert!(other.read(&coordinator, owner, ticket, stamp, pos).is_none());
        assert_eq!(coordinator.release(owner, ticket), Some(vec![remote]));
        assert!(lease.read(&coordinator, owner, ticket, stamp, pos).is_none());
    }
}
