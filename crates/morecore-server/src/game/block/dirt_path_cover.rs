//! A small scheduled path-to-dirt update under exact solid stone.

use morecore_data::BlockState;

pub const CONVERSION_TICKS: u64 = 1;

pub fn replacement(path: Option<BlockState>, cover: Option<BlockState>) -> Option<BlockState> {
    let path = path.filter(|s| s.is_valid())?;
    let cover = cover.filter(|s| s.is_valid())?;
    (path.block().name == "dirt_path" && cover.block().name == "stone")
        .then(|| BlockState::default_of("dirt"))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::button_queue::{ButtonQueue, ButtonRelease, ReleaseKind};
    use morecore_types::BlockPos;

    #[test]
    fn exact_cover_and_lifecycle_refuse_unknown_gate_or_replaced_path() {
        let path = BlockState::default_of("dirt_path");
        let stone = BlockState::default_of("stone");
        let gate = BlockState::default_of("oak_fence_gate");
        let dirt = BlockState::default_of("dirt");
        assert_eq!(replacement(path, stone), dirt);
        assert_eq!(replacement(path, gate), None);
        assert_eq!(replacement(path, Some(BlockState::AIR)), None);
        assert_eq!(replacement(path, None), None);
        assert_eq!(replacement(dirt, stone), None);

        let pos = BlockPos::new(4, 8, 5);
        let mut queue = ButtonQueue::default();
        let entry = ButtonRelease {
            pos,
            expected: path.unwrap(),
            released: dirt.unwrap(),
            kind: ReleaseKind::DirtPathCover,
            due: 10 + CONVERSION_TICKS,
        };
        assert!(queue.schedule(entry));
        assert!(queue.take_due(10).is_empty());
        assert_eq!(queue.take_due(11), vec![entry]);
        assert!(queue.schedule(entry));
        assert!(queue.cancel(pos));
        assert!(queue.take_due(11).is_empty());
    }
}
