//! Isolated synchronous M2 storage microbenchmark, not a server or chunk-delivery benchmark.
//!
//! cargo run --release -p morecore-server --example terrain_read_bench -- [workers] [records] [passes] [mixed|flat] [compare]
//!
//! Use TMPDIR to choose the fixture filesystem. Results are warm: the fixture is just written,
//! and every measured record is verified before timing. The in-memory phase is a separate
//! decomposition (cached compressed bytes, reusable output buffer, no Anvil or revision hash).
//! Neither phase models cold media, disk contention, queues, network encoding, or live ticks.

use std::{
    collections::BTreeMap,
    env, fs,
    hint::black_box,
    io,
    path::{Path, PathBuf},
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

use libdeflater::Decompressor;
use morecore_data::{BlockState, biome_by_name};
use morecore_server::game::world_disk::{StoredChunk, WorldDisk};
use morecore_types::{ChunkPos, Dimension};
use morecore_world::{
    Chunk, FlatGenerator, FlatSettings,
    anvil::{ChunkPayload, Compression, RegionFile, RegionPos},
    chunk_nbt::ChunkNbt,
};

type Error = Box<dyn std::error::Error + Send + Sync>;
type Result<T> = std::result::Result<T, Error>;

const DIM: Dimension = Dimension::Overworld;
const MIN: i32 = DIM.min_y();
const HEIGHT: u32 = DIM.height();
const RAW_CAPACITY: usize = 512 * 1024;

#[derive(Clone, Copy)]
enum Mode {
    WorldDisk,
    CompressedMemory,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::WorldDisk => "anvil+revision+zlib+nbt+derived",
            Self::CompressedMemory => "memory-zlib+nbt+derived",
        }
    }
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> io::Result<Self> {
        let base = env::temp_dir();
        for _ in 0..8 {
            let path = base.join(format!("morecore-read-bench-{:016x}", rand::random::<u64>()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other("could not create isolated benchmark fixture"))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bounded(arg: Option<&String>, default: usize, min: usize, max: usize) -> Result<usize> {
    let n: usize = match arg {
        Some(s) => s.parse()?,
        None => default,
    };
    (min..=max)
        .contains(&n)
        .then_some(n)
        .ok_or_else(|| format!("{n}: expected {min}..={max}").into())
}

fn noise(x: i32, y: i32, z: i32) -> u32 {
    let mut n = (x as u32).wrapping_mul(0x9e37_79b1)
        ^ (y as u32).wrapping_mul(0x85eb_ca77)
        ^ (z as u32).wrapping_mul(0xc2b2_ae3d);
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb_352d);
    n ^ (n >> 15)
}

/// Deterministic varied palettes with a sloped surface, pockets and sparse ore. This is
/// synthetic terrain designed to be less trivial than flat, not vanilla noise or a real map.
fn mixed_chunk(pos: ChunkPos, plains: u16, palette: &[BlockState; 7]) -> Chunk {
    let mut chunk = Chunk::new_in_dimension(pos, MIN, HEIGHT, plains, DIM);
    for z in 0..16 {
        for x in 0..16 {
            let (gx, gz) = (pos.x * 16 + x, pos.z * 16 + z);
            let surface =
                49 + (gx.wrapping_mul(3) + gz.wrapping_mul(5)).rem_euclid(23) + (noise(gx, 0, gz) % 4) as i32;
            for y in MIN..=surface {
                let r = noise(gx, y, gz);
                let kind = match y {
                    MIN => 0,                                         // bedrock
                    y if y == surface => 1,                           // grass
                    y if y > surface - 4 => 2,                        // dirt
                    y if y < surface - 10 && r % 37 == 0 => continue, // pocket
                    y if y < 16 && r % 29 == 0 => 3,                  // ore
                    _ if r % 7 == 0 => 4,                             // tuff
                    y if y < 0 => 5,                                  // deepslate
                    _ => 6,                                           // stone
                };
                chunk.set_block_deferred_light(x, y, z, palette[kind]);
            }
        }
    }
    chunk
}

struct Record {
    pos: ChunkPos,
    bytes: Vec<u8>,
}

fn verify_position(pos: ChunkPos, chunk: &Chunk) -> Result<()> {
    if chunk.pos() != pos || chunk.dimension() != DIM {
        return Err(io::Error::other(format!("unexpected chunk identity for {pos:?}")).into());
    }
    black_box(chunk);
    Ok(())
}

fn prepare(root: &Path, records: usize, mixed: bool, biome: u16) -> Result<Vec<Record>> {
    let flat = FlatGenerator::new(FlatSettings::default(), MIN, HEIGHT);
    let palette = [
        "bedrock",
        "grass_block",
        "dirt",
        "deepslate_coal_ore",
        "tuff",
        "deepslate",
        "stone",
    ]
    .map(|name| BlockState::default_of(name).expect("fixture block exists"));
    let mut disk = WorldDisk::open(root)?;
    // A row of records spans several Anvil regions even with small inputs. Every position
    // is unique and actual persisted disk bytes are verified before measurements.
    let positions: Vec<_> = (0..records)
        .map(|i| ChunkPos::new(i as i32, (i % 7) as i32))
        .collect();
    for &pos in &positions {
        let chunk = if mixed {
            mixed_chunk(pos, biome, &palette)
        } else {
            flat.generate(pos)
        };
        disk.save_chunk(&mut StoredChunk::new(chunk))?;
    }
    let mut cached = Vec::with_capacity(records);
    let mut decompressor = Decompressor::new();
    let mut raw = vec![0; RAW_CAPACITY];
    for pos in positions {
        let loaded = disk
            .load_chunk(pos, MIN, HEIGHT, biome)?
            .ok_or("prepared chunk missing")?;
        verify_position(pos, loaded.chunk())?;
        let region = RegionPos::from_chunk(pos);
        let mut file = RegionFile::open(root.join("region").join(region.file_name()), region)?;
        let record = file.read_chunk(pos)?.ok_or("prepared record missing")?;
        let (Compression::Zlib, ChunkPayload::Inline(bytes)) = (record.compression, record.payload) else {
            return Err("fixture must use inline zlib Anvil records".into());
        };
        let len = decompressor.zlib_decompress(&bytes, &mut raw)?;
        let decoded = ChunkNbt::decode(&raw[..len], pos, MIN, HEIGHT, biome)?;
        verify_position(pos, decoded.chunk())?;
        cached.push(Record { pos, bytes });
    }
    Ok(cached)
}

/// Compare identical bytes via different small index schedules, with no extra chunk encoding.
fn interleave_regions(positions: impl IntoIterator<Item = ChunkPos>) -> (Vec<usize>, usize) {
    let mut regions = BTreeMap::<(i32, i32), Vec<usize>>::new();
    for (index, pos) in positions.into_iter().enumerate() {
        let region = RegionPos::from_chunk(pos);
        regions.entry((region.x, region.z)).or_default().push(index);
    }
    let width = regions.values().map(Vec::len).max().unwrap_or_default();
    let order = (0..width)
        .flat_map(|slot| {
            regions
                .values()
                .filter_map(move |indices| indices.get(slot).copied())
        })
        .collect();
    (order, regions.len())
}

#[derive(Clone, Copy)]
struct Order<'a> {
    indices: &'a [usize],
    contiguous: bool,
}

fn run(
    root: &Path,
    data: &[Record],
    order: Order<'_>,
    mode: Mode,
    workers: usize,
    passes: usize,
    biome: u16,
) -> Result<Duration> {
    let ready = Barrier::new(workers + 1);
    let starts = Barrier::new(workers + 1);
    // Acquire every reader before spawning; a failed setup must not strand workers at the barrier.
    let disks: Vec<_> = (0..workers)
        .map(|_| WorldDisk::open(root))
        .collect::<std::result::Result<_, _>>()?;
    thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for (worker, mut disk) in disks.into_iter().enumerate() {
            let ready = &ready;
            let starts = &starts;
            handles.push(scope.spawn(move || -> Result<usize> {
                let mut decompressor = Decompressor::new();
                let mut raw = vec![0; RAW_CAPACITY];
                ready.wait();
                starts.wait();
                let mut count = 0;
                let total = data.len() * passes;
                let (range, step) = if order.contiguous {
                    (worker * total / workers..(worker + 1) * total / workers, 1)
                } else {
                    (worker..total, workers)
                };
                for i in range.step_by(step) {
                    let record = &data[order.indices[i % order.indices.len()]];
                    match mode {
                        Mode::WorldDisk => {
                            let loaded = disk
                                .load_chunk(record.pos, MIN, HEIGHT, biome)?
                                .ok_or("record disappeared")?;
                            verify_position(record.pos, loaded.chunk())?;
                        }
                        Mode::CompressedMemory => {
                            let len = decompressor.zlib_decompress(&record.bytes, &mut raw)?;
                            let decoded = ChunkNbt::decode(&raw[..len], record.pos, MIN, HEIGHT, biome)?;
                            verify_position(record.pos, decoded.chunk())?;
                        }
                    }
                    count += 1;
                }
                Ok(count)
            }));
        }
        ready.wait();
        let start = Instant::now();
        starts.wait();
        let mut completed = 0;
        for handle in handles {
            completed += handle.join().map_err(|_| "worker panicked")??;
        }
        let elapsed = start.elapsed();
        if completed != data.len() * passes {
            return Err("unexpected count of completed reads".into());
        }
        Ok(elapsed)
    })
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() > 5 || args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "usage: terrain_read_bench [workers:1..32] [records:16..512] [passes:1..64] [mixed|flat] [compare]"
        );
        return if args.len() > 5 {
            Err("too many arguments".into())
        } else {
            Ok(())
        };
    }
    let workers = bounded(args.first(), 8, 1, 32)?;
    let records = bounded(args.get(1), 256, 16, 512)?;
    let passes = bounded(args.get(2), 8, 1, 64)?;
    let mixed = match args.get(3).map(String::as_str).unwrap_or("mixed") {
        "mixed" => true,
        "flat" => false,
        _ => return Err("workload must be mixed or flat".into()),
    };
    let compare = match args.get(4).map(String::as_str) {
        None => false,
        Some("compare") => true,
        Some(_) => return Err("optional layout argument must be compare".into()),
    };
    if compare && records < 64 {
        return Err("compare requires at least 64 records across two regions".into());
    }
    let available = thread::available_parallelism()?.get();
    let temp = Temp::new()?;
    println!(
        "host={} arch={} reported_parallelism={available} fixture={} workers={workers} records={records} passes={passes} workload={} bounds={MIN}..{} profile={}",
        env::consts::OS,
        env::consts::ARCH,
        temp.0.display(),
        if mixed {
            "synthetic-mixed"
        } else {
            "synthetic-flat"
        },
        MIN + HEIGHT as i32,
        if cfg!(debug_assertions) {
            "debug-assertions"
        } else {
            "optimized"
        },
    );
    println!(
        "warm cache only; synchronous reads, no network/queues/ticks, no cold-media or production claim"
    );
    if workers > available {
        println!("warning: requested workers exceed reported available parallelism");
    }
    let biome = biome_by_name("plains").expect("fixture biome exists");
    let started = Instant::now();
    let data = prepare(&temp.0, records, mixed, biome)?;
    let total_bytes: usize = data.iter().map(|record| record.bytes.len()).sum();
    println!(
        "fixture_seconds={:.3} compressed_payload_bytes={} mean_record_bytes={}",
        started.elapsed().as_secs_f64(),
        total_bytes,
        total_bytes / records,
    );
    let counts = if workers == 1 { vec![1] } else { vec![1, workers] };
    let local: Vec<_> = (0..data.len()).collect();
    let (interleaved, regions) = interleave_regions(data.iter().map(|record| record.pos));
    let mut orders = vec![("region-local", local.as_slice())];
    if compare {
        orders.push(("region-interleaved", interleaved.as_slice()));
    }
    for count in counts {
        for (layout, order) in &orders {
            for mode in [Mode::WorldDisk, Mode::CompressedMemory] {
                let elapsed = run(
                    &temp.0,
                    &data,
                    Order {
                        indices: order,
                        contiguous: compare,
                    },
                    mode,
                    count,
                    passes,
                    biome,
                )?;
                let seconds = elapsed.as_secs_f64();
                let reads = order.len() * passes;
                println!(
                    "mode={} workers={count} reads={reads} wall_seconds={seconds:.4} chunks_per_second={:.0} layout={layout} regions={regions} partition={}",
                    mode.label(),
                    reads as f64 / seconds,
                    if compare { "contiguous" } else { "strided" },
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleave_keeps_every_record_once_with_unequal_regions_and_negative_coordinates() {
        let positions = [
            ChunkPos::new(-32, 0),
            ChunkPos::new(-31, 1),
            ChunkPos::new(0, 0),
            ChunkPos::new(32, 0),
            ChunkPos::new(33, 1),
            ChunkPos::new(34, 1),
        ];
        let (order, regions) = interleave_regions(positions);
        assert_eq!(regions, 3);
        assert_eq!(order, [0, 2, 3, 1, 4, 5]);
    }
}
