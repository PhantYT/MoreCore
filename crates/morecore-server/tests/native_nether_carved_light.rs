//! Exact offline Java 1.21.11 block-light comparison for a seeded Nether surface neighborhood.
use morecore_server::offline_nether_batch::{
    BatchError, finish_lit_seeded_nether_neighborhood, stage_lit_carved_nether_center,
    stage_lit_nether_center,
};
use morecore_types::ChunkPos;
use morecore_world::worldgen_carver::stage_carved_nether_chunk;
use morecore_world::{section::SECTION_BLOCKS, state::StateInfo};

#[test]
fn seeded_post_carver_nether_light_matches_every_native_java_cell() {
    let pos = ChunkPos::new(-4, -18);
    let positions = std::array::from_fn::<_, 9, _>(|i| {
        ChunkPos::new(pos.x + (i % 3) as i32 - 1, pos.z + (i / 3) as i32 - 1)
    });
    let chunks = positions.map(|target| stage_carved_nether_chunk(0, target).unwrap().chunk);
    let mut reference =
        include_str!("../../../tools/datagen/worldgen-nether-carved-light-1.21.11.txt").lines();
    for chunk in &chunks {
        // Check that neighboring native and Rust terrain agree on the number of emitters,
        // rather than comparing two accidentally empty block-light snapshots.
        let count = chunk
            .sections()
            .iter()
            .flat_map(|section| (0..SECTION_BLOCKS).map(|index| section.blocks().get(index)))
            .filter(|&state| StateInfo::of(state).emission() > 0)
            .count();
        let pos = chunk.pos();
        assert_eq!(
            reference.next().unwrap(),
            format!("sources {} {} {count}", pos.x, pos.z)
        );
        assert!(count > 0);
    }

    let mut wrong_slot = chunks.clone();
    wrong_slot.swap(0, 1);
    assert_eq!(
        finish_lit_seeded_nether_neighborhood(0, pos, wrong_slot).unwrap_err(),
        BatchError::EnvelopeUnavailable(positions[0]),
    );
    let mut wrong_biome = chunks.clone();
    let biome = ["basalt_deltas", "nether_wastes"]
        .map(|name| morecore_data::biome_by_name(name).unwrap())
        .into_iter()
        .find(|&id| id != wrong_biome[8].biome(0, 0, 0))
        .unwrap();
    // An internally uniform quart column still fails seed admission.
    for y in (0..128).step_by(4) {
        wrong_biome[8].set_biome(0, y, 0, biome);
    }
    assert_eq!(
        finish_lit_seeded_nether_neighborhood(0, pos, wrong_biome).unwrap_err(),
        BatchError::EnvelopeUnavailable(positions[8]),
    );
    let lighted = finish_lit_seeded_nether_neighborhood(0, pos, chunks).unwrap();
    let direct = stage_lit_carved_nether_center(0, pos, 2).unwrap();
    assert_eq!(lighted.block_light(), direct.block_light());
    let uncarved = stage_lit_nether_center(0, pos, 2).unwrap();
    assert_ne!(lighted.block_light(), uncarved.block_light());
    assert_eq!(lighted.height(), 256);
    assert_eq!(lighted.block_light().len(), 18);
    let mut all_lit_cells = 0;
    for (section, layer) in (-1..=16).zip(lighted.block_light()) {
        let mut fields = reference.next().unwrap().split_ascii_whitespace();
        assert_eq!(fields.next(), Some("section"));
        assert_eq!(fields.next().unwrap().parse::<i32>().unwrap(), section);
        let expected_lit_cells = fields.next().unwrap().parse::<usize>().unwrap();
        let expected_total = fields.next().unwrap().parse::<usize>().unwrap();
        let mut offset = 0usize;
        let mut lit_cells = 0;
        let mut total = 0;
        for run in fields.next().unwrap().split(',') {
            let (length, expected) = run.split_once(':').unwrap();
            let length = length.parse::<usize>().unwrap();
            let expected = u8::from_str_radix(expected, 16).unwrap();
            assert!((1..=SECTION_BLOCKS - offset).contains(&length) && expected <= 15);
            for index in offset..offset + length {
                assert_eq!(
                    layer.get(index),
                    expected,
                    "section {section}, block index {index}"
                );
            }
            offset += length;
            lit_cells += usize::from(expected != 0) * length;
            total += usize::from(expected) * length;
        }
        assert_eq!(offset, SECTION_BLOCKS);
        assert_eq!(lit_cells, expected_lit_cells);
        assert_eq!(total, expected_total);
        assert!(fields.next().is_none());
        all_lit_cells += lit_cells;
    }
    assert_eq!(all_lit_cells, 6_631);
    assert!(reference.next().is_none());
}
