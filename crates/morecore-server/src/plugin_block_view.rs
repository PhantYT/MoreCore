//! Read-only view for the future plugin coordinator. A caller supplies an
//! already-owned, immutable chunk; this never performs lookup or I/O.
use morecore_types::{BlockPos, ChunkPos, Dimension};
use morecore_world::Chunk;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewStamp {
    pub dimension: Dimension,
    pub chunk: ChunkPos,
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
        Some(BlockViewValue {
            position,
            block_data: crate::plugin_block_data::encode(state)?,
        })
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
}
