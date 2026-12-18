//! Budgeted block and sky light work. Terrain snapshots are taken between region ticks; propagation,
//! snapshot construction and light packet encoding run on a small dedicated pool.

use std::{collections::VecDeque, sync::Arc};

use crossbeam_channel::{Receiver, Sender};
use morecore_protocol::{Write, frame::FrameEncoder};
use morecore_types::{ChunkPos, ProtocolVersion};
use morecore_world::{Chunk, block_light, net::light_update, sky_light};
use rustc_hash::FxHashSet;

use super::{
    region::Region,
    regions::{Regionizer, SectionPos},
    world::{Chunks, TerrainStamp},
};

const MAX_WORK: usize = 16;
const JOBS_PER_TICK: usize = 4;
const PICKS_PER_TICK: usize = 48;
type Stamps = [Option<TerrainStamp>; 9];
type FrameSet = [Option<Arc<[u8]>>; ProtocolVersion::COUNT];

struct Applied {
    chunk: Arc<Chunk>,
    frames: FrameSet,
}

struct Result {
    pos: ChunkPos,
    stamps: Stamps,
    update: Option<Applied>,
}

pub(super) struct LightEngine {
    pool: rayon::ThreadPool,
    tx: Sender<Result>,
    rx: Receiver<Result>,
    ready: VecDeque<ChunkPos>,
    queued: FxHashSet<ChunkPos>,
    in_flight: FxHashSet<ChunkPos>,
}

impl LightEngine {
    pub fn new() -> std::result::Result<Self, rayon::ThreadPoolBuildError> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .thread_name(|i| format!("light-{i}"))
            .build()?;
        Ok(Self {
            pool,
            tx,
            rx,
            ready: VecDeque::new(),
            queued: FxHashSet::default(),
            in_flight: FxHashSet::default(),
        })
    }

    pub(super) fn worker_count(&self) -> usize {
        self.pool.current_num_threads()
    }

    /// Distinct queued chunk positions and submitted jobs awaiting adoption.
    /// The same position can be present in both after a new invalidation.
    pub(super) fn queue_depth(&self) -> (usize, usize) {
        (self.queued.len(), self.in_flight.len())
    }

    fn enqueue(&mut self, pos: ChunkPos) {
        if self.queued.insert(pos) {
            self.ready.push_back(pos);
        }
    }

    pub fn step(&mut self, regions: &mut Regionizer<Region>, encoder: FrameEncoder) {
        for _ in 0..JOBS_PER_TICK {
            let Ok(result) = self.rx.try_recv() else {
                break;
            };
            self.in_flight.remove(&result.pos);
            let current = neighborhood(result.pos).map(|pos| {
                chunks_at(regions, pos).and_then(|c| c.light_status(pos).map(|status| status.stamp))
            });
            if current != result.stamps {
                if current[4].is_some() {
                    self.enqueue(result.pos);
                }
                continue;
            }
            if let Some(update) = result.update {
                let Some(region) = regions
                    .owner_of(SectionPos::of(result.pos))
                    .and_then(|id| regions.get_mut(id))
                else {
                    continue;
                };
                if region.chunks.apply_light(update.chunk) {
                    for player in &mut region.players {
                        if !player.removed && player.view.sent.contains(&result.pos) {
                            if let Some(frame) = &update.frames[player.version.index()] {
                                player.conn.send_frame(frame);
                            }
                        }
                    }
                }
            }
        }

        // Invalidations are unique per source position in a tick. The pristine flat-world case
        // does not launch any light work, no matter how many stationary clients watch it.
        let changes: Vec<_> = regions
            .iter_mut()
            .flat_map(|(_, region)| region.chunks.take_light_changes())
            .collect();
        for (pos, changed) in changes {
            let neighbors = neighborhood(pos);
            if !changed
                && !neighbors.iter().any(|&p| {
                    chunks_at(regions, p)
                        .and_then(|c| c.light_status(p))
                        .is_some_and(|s| s.emits || s.sky_nonflat)
                })
            {
                continue;
            }
            for target in neighbors {
                if chunks_at(regions, target).is_some_and(|c| c.is_loaded(target)) {
                    self.enqueue(target);
                }
            }
        }

        let mut budget = JOBS_PER_TICK.min(MAX_WORK.saturating_sub(self.in_flight.len()));
        // Rotate a still-running target without repeatedly looking at it in the same tick.
        for _ in 0..PICKS_PER_TICK.min(self.ready.len()) {
            if budget == 0 {
                break;
            }
            let pos = self.ready.pop_front().expect("bounded queue length");
            if self.in_flight.contains(&pos) {
                self.ready.push_back(pos);
                continue;
            }
            self.queued.remove(&pos);
            let cells = neighborhood(pos);
            let status = cells.map(|p| chunks_at(regions, p).and_then(|c| c.light_status(p)));
            let Some(target) = status[4] else {
                continue;
            };
            let needs_block = target.block_lit || status.iter().flatten().any(|s| s.emits);
            let needs_sky =
                target.has_skylight && (target.sky_relit || status.iter().flatten().any(|s| s.sky_nonflat));
            if !needs_block && !needs_sky {
                continue;
            }
            let samples = cells.map(|p| chunks_at(regions, p).and_then(|c| c.light_snapshot(p)));
            if samples[4].is_none() {
                continue;
            }
            let stamps = status.map(|value| value.map(|s| s.stamp));
            let out = self.tx.clone();
            self.in_flight.insert(pos);
            budget -= 1;
            self.pool.spawn(move || {
                let center = samples[4].as_ref().expect("target validated on dispatch");
                let blocks = needs_block
                    .then(|| block_light::calculate(center, &samples))
                    .filter(|layers| layers != center.block_light());
                let sky = needs_sky
                    .then(|| sky_light::calculate(center, &samples))
                    .filter(|layers| layers != center.sky_light());
                let update = (blocks.is_some() || sky.is_some()).then(|| {
                    let mut chunk = (**center).clone();
                    if let Some(layers) = blocks {
                        chunk.replace_block_light(layers);
                    }
                    if let Some(layers) = sky {
                        chunk.replace_sky_light(layers);
                    }
                    let frames = ProtocolVersion::ALL.map(|version| {
                        let (kind, body) = light_update(&chunk, version);
                        let mut packet = Vec::with_capacity(body.len() + 3);
                        packet.write_varint(kind.id(version)?);
                        packet.extend_from_slice(&body);
                        let mut frame = Vec::new();
                        encoder.frame(&packet, &mut frame);
                        Some(Arc::from(frame))
                    });
                    Applied {
                        chunk: Arc::new(chunk),
                        frames,
                    }
                });
                let _ = out.send(Result { pos, stamps, update });
            });
        }
    }
}

fn neighborhood(pos: ChunkPos) -> [ChunkPos; 9] {
    std::array::from_fn(|i| ChunkPos::new(pos.x + i as i32 % 3 - 1, pos.z + i as i32 / 3 - 1))
}

fn chunks_at(regions: &Regionizer<Region>, pos: ChunkPos) -> Option<&Chunks> {
    let owner = regions.owner_of(SectionPos::of(pos))?;
    regions.get(owner).map(|r| &r.chunks)
}

#[cfg(test)]
const NATIVE_FIXTURE_LIGHT_LAYERS: usize = 18;

#[cfg(test)]
const NATIVE_FIXTURE_LIGHT_CELLS: usize = 4096;

/// Decode the complete modern Nether light tail from either MapChunk or
/// UpdateLight. Entirely dark sections are explicit and sky light is absent.
#[cfg(test)]
pub(super) fn decode_native_fixture_light(
    mut r: morecore_protocol::Reader<'_>,
) -> std::result::Result<Vec<u8>, morecore_protocol::error::DecodeError> {
    use morecore_protocol::error::DecodeError::InvalidValue;
    let layers = NATIVE_FIXTURE_LIGHT_LAYERS;
    let cells = NATIVE_FIXTURE_LIGHT_CELLS;
    let mask = |r: &mut morecore_protocol::Reader<'_>| match r.len_prefix(1)? {
        0 => Ok(0),
        _ => r.u64(),
    };
    let sky = mask(&mut r)?;
    let lit = mask(&mut r)?;
    let empty_sky = mask(&mut r)?;
    let dark = mask(&mut r)?;
    if sky != 0
        || empty_sky != 0
        || lit & dark != 0
        || lit | dark != (1 << layers) - 1
        || r.len_prefix(layers)? != 0
        || r.len_prefix(layers)? != lit.count_ones() as usize
    {
        return Err(InvalidValue("Nether fixture light masks"));
    }
    let mut actual = Vec::with_capacity(layers * cells);
    for layer in 0..layers {
        if lit & (1 << layer) == 0 {
            actual.resize(actual.len() + cells, 0);
        } else {
            let bytes = r.byte_array(cells / 2)?;
            if bytes.len() != cells / 2 {
                return Err(InvalidValue("Nether fixture block light layer"));
            }
            for byte in bytes {
                actual.extend([byte & 15, byte >> 4]);
            }
        }
    }
    r.finish()?;
    Ok(actual)
}

#[cfg(test)]
pub(super) fn native_fixture_java_light() -> Vec<u8> {
    let layers = NATIVE_FIXTURE_LIGHT_LAYERS;
    let cells = NATIVE_FIXTURE_LIGHT_CELLS;
    let fixture = include_str!("../../../../tools/datagen/worldgen-nether-selected-stages-1.21.11.txt");
    assert_eq!(fixture.lines().next(), Some("seed 0 -1 -16"));
    let mut expected = Vec::with_capacity(layers * cells);
    for (index, line) in fixture
        .lines()
        .filter_map(|row| row.strip_prefix("light "))
        .enumerate()
    {
        let (section, runs) = line.split_once(' ').unwrap();
        assert_eq!(section.parse::<i32>().unwrap(), index as i32 - 1);
        let start = expected.len();
        for run in runs.split(',') {
            let (count, value) = run.split_once(':').unwrap();
            expected.extend(std::iter::repeat_n(
                u8::from_str_radix(value, 16).unwrap(),
                count.parse().unwrap(),
            ));
        }
        assert_eq!(expected.len() - start, cells);
    }
    assert_eq!(expected.len(), layers * cells);
    assert_eq!(expected.iter().filter(|&&light| light != 0).count(), 9910);
    expected
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::BlockState;
    use morecore_types::BlockPos;

    #[test]
    fn native_nether_disk_restart_relights_complete_window_and_matches_java_wire() {
        use crate::game::{
            tracker,
            world_disk::{StoredChunk, WorldDisk},
        };
        use crate::net::outbound::{ConnState, Outbound, PlayerConn};
        use morecore_data::packets::PlayS2C;
        use morecore_protocol::{Reader, frame::FrameDecoder};
        use morecore_types::Dimension;
        use std::{
            fs,
            path::PathBuf,
            time::{Duration, Instant},
        };
        use tokio::sync::mpsc;

        const SEED: i64 = 0;
        let center = ChunkPos::new(-1, -16);
        let dim = Dimension::Nether;
        let biome = morecore_data::biome_by_name("nether_wastes").unwrap();
        let root = std::env::temp_dir().join(format!(
            "morecore-native-nether-relight-{:032x}",
            rand::random::<u128>()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = Cleanup(root);
        let snapshots =
            crate::offline_nether_batch::stage_selected_nether_relight_fixture(SEED, center).unwrap();
        let mut disk = WorldDisk::open_in_dimension(&root.0, dim).unwrap();
        for chunk in snapshots {
            assert!(chunk.block_light().iter().all(|layer| layer.is_dark()));
            disk.save_chunk(&mut StoredChunk::new(chunk)).unwrap();
        }
        drop(disk);

        // A new disk owner, empty region and empty light engine cannot inherit
        // lighting from generation. All nine complete donors are loaded anew.
        let mut disk = WorldDisk::open_in_dimension(&root.0, dim).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        let region = regions.get_mut(id).unwrap();
        let version = ProtocolVersion::V1_21_11;
        let mut viewer = tracker::tests::player(1, [-11.5, 39.0, -244.5], 2);
        let (tx, mut rx) = mpsc::unbounded_channel();
        viewer.conn = PlayerConn::new(tx, Arc::new(ConnState::new()), version, 1 << 20);
        viewer.view.sent.insert(center);
        region.add_player(viewer);
        for pos in neighborhood(center) {
            let saved = disk
                .load_chunk(pos, dim.min_y(), dim.height(), biome)
                .unwrap()
                .unwrap();
            assert!(saved.chunk().block_light().iter().all(|layer| layer.is_dark()));
            assert!(region.chunks.insert_stored(saved, 0));
            region.sections.add_ref(SectionPos::of(pos));
        }
        drop(disk);
        regions.resolve(1);

        let mut engine = LightEngine::new().unwrap();
        let encoder = FrameEncoder::new(None, 4);
        let start = Instant::now();
        let frame = loop {
            engine.step(&mut regions, encoder);
            if let Ok(Outbound::Frame(frame)) = rx.try_recv() {
                break frame;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "no restored light frame"
            );
            std::thread::sleep(Duration::from_millis(1));
        };

        // Decode the actual post-restart LightEngine frame, not a separately
        // encoded offline preview. Verify every native block-light nibble.
        let mut decoder = FrameDecoder::new();
        decoder.feed(&frame);
        let packet = decoder.next_packet().unwrap().unwrap();
        assert!(decoder.next_packet().unwrap().is_none());
        let mut r = Reader::new(&packet);
        assert_eq!(r.varint().ok(), PlayS2C::UpdateLight.id(version));
        assert_eq!(ChunkPos::new(r.varint().unwrap(), r.varint().unwrap()), center);
        let actual = decode_native_fixture_light(r).unwrap();
        assert_eq!(actual, native_fixture_java_light());
    }

    #[test]
    fn in_flight_old_light_cannot_replace_newer_terrain() {
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        let pos = ChunkPos::new(0, 0);
        let world = super::super::world::WorldInfo::flat_overworld(Default::default());
        let r = regions.get_mut(id).unwrap();
        r.sections.add_ref(SectionPos::of(pos));
        r.chunks.load(pos, 0, &world);
        let lamp = BlockPos::new(3, 5, 3);
        r.chunks
            .set_block(lamp, BlockState::default_of("glowstone").unwrap());
        regions.resolve(1);
        let mut engine = LightEngine::new().unwrap();
        let encoder = FrameEncoder::new(None, 4);
        engine.step(&mut regions, encoder);
        let r = regions
            .get_mut(regions.owner_of(SectionPos::of(pos)).unwrap())
            .unwrap();
        r.chunks.set_block(lamp, BlockState::AIR);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            engine.step(&mut regions, encoder);
            let chunks = chunks_at(&regions, pos).unwrap();
            let snapshot = chunks.light_snapshot(pos).unwrap();
            assert_eq!(snapshot.block(3, 5, 3), BlockState::AIR);
            assert_eq!(snapshot.block_light_at(4, 5, 3), 0);
            if engine.in_flight.is_empty() && engine.ready.is_empty() {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
