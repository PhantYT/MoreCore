//! Read-only proof for an official Java 1.21.11 Overworld chunk containing:
//! - chest at (4, 80, 5), stone x5 in slot 0 and oak planks x7 in slot 26;
//! - an empty chest at (4, 80, 9).
//!
//! In the console of an official Java 1.21.11 flat Overworld, use:
//!
//! ```text
//! forceload add 0 0
//! fill 1 79 1 14 79 14 minecraft:stone
//! setworldspawn 8 80 2
//! setblock 4 80 5 minecraft:chest[facing=north,type=single,waterlogged=false]
//! item replace block 4 80 5 container.0 with minecraft:stone 5
//! item replace block 4 80 5 container.26 with minecraft:oak_planks 7
//! setblock 4 80 9 minecraft:chest[facing=north,type=single,waterlogged=false]
//! save-all flush
//! stop
//! ```
//!
//! From the MoreCore root, replace `/path/to/world` with that saved world:
//!
//! ```sh
//! python3 crates/morecore-world/examples/extract_anvil_zlib.py /path/to/world/region/r.0.0.mca 0 0 > /tmp/chunk-0-0.nbt
//! cargo run -p morecore-world --example read_plain_chest -- /tmp/chunk-0-0.nbt
//! ```

use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;

use morecore_data::{biome_by_name, item_by_name};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;
use morecore_world::chunk_nbt::ChunkNbt;

const MAX_NBT: u64 = 16 * 1024 * 1024;
const USAGE: &str = "usage: read_plain_chest CHUNK.nbt [x y z [empty-x empty-y empty-z]]";

fn position(values: &[String]) -> Result<BlockPos, Box<dyn Error>> {
    let [x, y, z] = values else {
        return Err(USAGE.into());
    };
    Ok(BlockPos::new(x.parse()?, y.parse()?, z.parse()?))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().ok_or(USAGE)?);
    let coordinates = args
        .map(|s| s.into_string().map_err(|_| "coordinate is not Unicode"))
        .collect::<Result<Vec<_>, _>>()?;
    let (source, empty) = match coordinates.len() {
        0 => (BlockPos::new(4, 80, 5), Some(BlockPos::new(4, 80, 9))),
        3 => (position(&coordinates)?, None),
        6 => (position(&coordinates[..3])?, Some(position(&coordinates[3..])?)),
        _ => return Err(USAGE.into()),
    };
    if empty.is_some_and(|p| p.chunk() != source.chunk() || p == source) {
        return Err("the two chests must be distinct and in the same chunk".into());
    }
    let mut raw = Vec::new();
    File::open(path)?.take(MAX_NBT + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_NBT {
        return Err("chunk NBT exceeds 16 MiB".into());
    }

    let biome = biome_by_name("plains").ok_or("missing plains biome")?;
    let chunk = ChunkNbt::decode(&raw, source.chunk(), -64, 384, biome)?;
    let expected_stone = ItemStack::new(item_by_name("stone").ok_or("missing stone item")?, 5);
    let expected_planks = ItemStack::new(item_by_name("oak_planks").ok_or("missing oak plank item")?, 7);
    let mut expected = [None; 27];
    expected[0] = Some(expected_stone);
    expected[26] = Some(expected_planks);
    match chunk.retained_plain_chest(source) {
        Some(slots) if slots == expected => {}
        Some(slots) => {
            return Err(format!("chest at {source:?} returned unexpected slots: {slots:?}").into());
        }
        None => return Err(format!("no exact retained plain chest at {source:?}").into()),
    }
    if let Some(empty) = empty {
        if chunk.retained_plain_chest(empty) != Some([None; 27]) {
            return Err(format!("no exact empty retained plain chest at {empty:?}").into());
        }
        println!("Verified retained empty 27-slot chest at {empty:?}");
    }
    if chunk.permits_terrain_edit() {
        return Err("retained chest metadata unexpectedly authorizes terrain edits".into());
    }
    println!("Verified read-only original chest at {source:?}: slot 0 stone x5, slot 26 oak_planks x7");
    Ok(())
}
