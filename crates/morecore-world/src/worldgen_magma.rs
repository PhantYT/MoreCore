//! Bounded offline Java 1.21.11 configured magma and quartz ore planning.

use std::collections::HashSet;

use morecore_data::BlockState;

use crate::{
    worldgen_features::{
        NETHER_QUARTZ_ORE_ORDER, NetherQuartzOrePlacement, default_nether_quartz_ore_biome,
        seeded_nether_banded_ore_origins, seeded_nether_magma_ore_origins,
    },
    worldgen_random::{DecorationRandom, LegacyRandom},
};

/// Plan one default Java 1.21.11 configured magma ore vein (size 33).
/// The provided heightmap is OCEAN_FLOOR_WG. No output is committed; unavailable
/// input returns None without advancing the caller's RNG. The simulated world has
/// build bounds [0,128); this adapter does not schedule placement or run decoration.
pub fn plan_nether_magma_ore(
    origin: [i32; 3],
    random: &mut LegacyRandom,
    ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    writable: impl FnMut([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Vec<[i32; 3]>> {
    plan_ore::<33, _>(
        origin,
        random,
        ocean_floor,
        writable,
        read,
        (
            LegacyRandom::next_f32,
            LegacyRandom::next_bounded,
            LegacyRandom::next_f64,
        ),
    )
}

/// Plan the default configured Nether quartz ore vein (size 14). Each
/// returned position replaces netherrack with nether_quartz_ore; no write occurs.
pub fn plan_nether_quartz_ore(
    origin: [i32; 3],
    random: &mut LegacyRandom,
    ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    writable: impl FnMut([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Vec<[i32; 3]>> {
    plan_ore::<14, _>(
        origin,
        random,
        ocean_floor,
        writable,
        read,
        (
            LegacyRandom::next_f32,
            LegacyRandom::next_bounded,
            LegacyRandom::next_f64,
        ),
    )
}

type OreDraws<R> = (
    fn(&mut R) -> f32,
    fn(&mut R, i32) -> Option<i32>,
    fn(&mut R) -> f64,
);

fn plan_ore<const SIZE: usize, R: Clone>(
    origin: [i32; 3],
    random: &mut R,
    mut ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    mut writable: impl FnMut([i32; 3]) -> Option<bool>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
    draws: OreDraws<R>,
) -> Option<Vec<[i32; 3]>> {
    let spread = SIZE as f32 / 8.0;
    let padding = (SIZE as f32 / 16.0 + 0.5).ceil() as i32;
    let reach = spread.ceil() as i32 + padding;
    let width = 2 * reach;
    let height = 2 * (2 + padding);
    let [x, y, z] = origin;
    if !(0..128).contains(&y) {
        return None;
    }
    let base_x = x.checked_sub(reach)?;
    let base_y = y - 2 - padding;
    let base_z = z.checked_sub(reach)?;
    // Include a guard for the upper end of both the gate and ellipsoid iteration.
    x.checked_add(reach + 1)?;
    z.checked_add(reach + 1)?;
    if !writable(origin)? {
        return Some(Vec::new());
    }
    let mut rng = random.clone();
    let angle = f64::from((draws.0)(&mut rng) * std::f32::consts::PI);
    let dx = angle.sin() * f64::from(spread);
    let dz = angle.cos() * f64::from(spread);
    let a = [
        f64::from(x) + dx,
        f64::from(y + (draws.1)(&mut rng, 3)? - 2),
        f64::from(z) + dz,
    ];
    let b = [
        f64::from(x) - dx,
        f64::from(y + (draws.1)(&mut rng, 3)? - 2),
        f64::from(z) - dz,
    ];

    let mut available = false;
    'floor: for x in base_x..=base_x + width {
        for z in base_z..=base_z + width {
            if base_y <= ocean_floor(x, z)? {
                available = true;
                break 'floor;
            }
        }
    }
    if !available {
        *random = rng;
        return Some(Vec::new());
    }

    let mut spheres: [([f64; 3], f64); SIZE] = std::array::from_fn(|i| {
        let factor = i as f32 / SIZE as f32;
        let t = f64::from(factor);
        let center = std::array::from_fn(|axis| a[axis] + t * (b[axis] - a[axis]));
        let amplitude = (draws.2)(&mut rng) * SIZE as f64 / 16.0;
        let sine = crate::worldgen_carver::mth_trig(std::f32::consts::PI * factor, 0.0);
        (center, (f64::from(sine + 1.0) * amplitude + 1.0) / 2.0)
    });
    for i in 0..SIZE - 1 {
        if spheres[i].1 <= 0.0 {
            continue;
        }
        for j in i + 1..SIZE {
            if spheres[j].1 <= 0.0 {
                continue;
            }
            let (a, ar) = spheres[i];
            let (b, br) = spheres[j];
            let [dx, dy, dz] = std::array::from_fn(|axis| a[axis] - b[axis]);
            let dr = ar - br;
            if dr * dr > dx * dx + dy * dy + dz * dz {
                spheres[if dr > 0.0 { j } else { i }].1 = -1.0;
            }
        }
    }

    let mut visited = HashSet::new();
    let mut writes = Vec::new();
    for ([cx, cy, cz], radius) in spheres {
        if radius < 0.0 {
            continue;
        }
        let x0 = base_x.max((cx - radius).floor() as i32);
        let y0 = base_y.max((cy - radius).floor() as i32);
        let z0 = base_z.max((cz - radius).floor() as i32);
        let x1 = x0.max((cx + radius).floor() as i32);
        let y1 = y0.max((cy + radius).floor() as i32);
        let z1 = z0.max((cz + radius).floor() as i32);
        for x in x0..=x1 {
            let dx = (f64::from(x) + 0.5 - cx) / radius;
            if dx * dx >= 1.0 {
                continue;
            }
            for y in y0..=y1 {
                let dy = (f64::from(y) + 0.5 - cy) / radius;
                let horizontal = dx * dx + dy * dy;
                if horizontal >= 1.0 {
                    continue;
                }
                for z in z0..=z1 {
                    let dz = (f64::from(z) + 0.5 - cz) / radius;
                    if horizontal + dz * dz >= 1.0 || !(0..128).contains(&y) {
                        continue;
                    }
                    // Match Java's exact bit-set flattening and mark before the write guard.
                    let index = x - base_x + (y - base_y) * width + (z - base_z) * width * height;
                    let at = [x, y, z];
                    if visited.insert(index) && writable(at)? && read(at)?.block().name == "netherrack" {
                        // This configuration has zero air-exposure discard chance;
                        // native does not check neighbors or draw a random value.
                        writes.push(at);
                    }
                }
            }
        }
    }
    *random = rng;
    Some(writes)
}

/// Default Java 1.21.11 magma ore belongs to all five canonical Nether biomes.
pub fn default_nether_magma_ore_biome(biome: &str) -> Option<bool> {
    match biome.strip_prefix("minecraft:").unwrap_or(biome) {
        "nether_wastes" | "warped_forest" | "soul_sand_valley" | "basalt_deltas" | "crimson_forest" => {
            Some(true)
        }
        _ => None,
    }
}

/// One accepted magma invocation (even if no blocks were replaced).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetherMagmaOreInvocation {
    pub origin: [i32; 3],
    pub writes: Vec<[i32; 3]>,
}

/// Compose the bounded magma feature on an offline snapshot. Earlier veins
/// overlay the block reader, while replacing solid rock leaves its heightmap
/// unchanged. No writes are committed, and unknown biomes return no plan.
pub fn plan_seeded_offline_nether_magma_ore<'a>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    mut biome: impl FnMut([i32; 3]) -> Option<&'a str>,
    mut ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    mut writable: impl FnMut([i32; 3]) -> Option<bool>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<(Vec<NetherMagmaOreInvocation>, DecorationRandom)> {
    let magma = BlockState::default_of("magma_block")?;
    let mut previous = HashSet::new();
    let mut trace = Some(Vec::new());
    let (_, random) = seeded_nether_magma_ore_origins(seed, chunk, |origin, rng| {
        let Some(mut visits) = trace.take() else {
            return;
        };
        let mut attempt = || {
            if !default_nether_magma_ore_biome(biome(origin)?)? {
                return Some(None);
            }
            let writes = plan_ore::<33, _>(
                origin,
                rng,
                &mut ocean_floor,
                &mut writable,
                |at| {
                    if previous.contains(&at) {
                        Some(magma)
                    } else {
                        read(at)
                    }
                },
                (
                    DecorationRandom::next_f32,
                    DecorationRandom::next_bounded,
                    DecorationRandom::next_f64,
                ),
            )?;
            Some(Some(NetherMagmaOreInvocation { origin, writes }))
        };
        if let Some(result) = attempt() {
            if let Some(vein) = result {
                previous.extend(vein.writes.iter().copied());
                visits.push(vein);
            }
            trace = Some(visits);
        }
    })?;
    Some((trace?, random))
}

/// One attempted ore origin; rejected biomes consume no configured RNG.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetherPairedOreInvocation {
    pub origin: [i32; 3],
    pub biome_accepted: bool,
    pub writes: Vec<[i32; 3]>,
}

/// A single ore variant's trace and its final feature stream.
#[derive(Clone, Debug)]
pub struct NetherPairedOreRun<V> {
    pub variant: V,
    pub attempts: Vec<NetherPairedOreInvocation>,
    pub random: DecorationRandom,
}

pub type NetherQuartzOreInvocation = NetherPairedOreInvocation;
pub type NetherQuartzOreRun = NetherPairedOreRun<NetherQuartzOrePlacement>;

/// Preview the two quartz variants in native relative order, with independent
/// seeded streams and a shared in-memory overlay. Other step 7 features are
/// out of scope. No blocks are committed; any unsupported input yields no plan.
pub fn plan_seeded_offline_nether_quartz_pair<'a>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    biome: impl FnMut([i32; 3]) -> Option<&'a str>,
    ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    writable: impl FnMut([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<[NetherQuartzOreRun; 2]> {
    let bands = NETHER_QUARTZ_ORE_ORDER.map(|variant| {
        let (index, count) = variant.placement();
        OreBand(variant, index, count)
    });
    plan_nether_ore_pair::<14, _>(
        seed,
        chunk,
        bands,
        "nether_quartz_ore",
        (biome, ocean_floor, writable, read),
    )
}

/// The native gold variants share the size-10 configured ore.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherGoldOrePlacement {
    Deltas,
    Nether,
}

pub type NetherGoldOreRun = NetherPairedOreRun<NetherGoldOrePlacement>;

/// Plan the two default gold variants in relative native order (13 then 19).
/// No edits to the caller's snapshot, intervening features, or live writes.
pub fn plan_seeded_offline_nether_gold_pair<'a>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    biome: impl FnMut([i32; 3]) -> Option<&'a str>,
    ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    writable: impl FnMut([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<[NetherGoldOreRun; 2]> {
    plan_nether_ore_pair::<10, _>(
        seed,
        chunk,
        [
            OreBand(NetherGoldOrePlacement::Deltas, 13, 20),
            OreBand(NetherGoldOrePlacement::Nether, 19, 10),
        ],
        "nether_gold_ore",
        (biome, ocean_floor, writable, read),
    )
}

#[derive(Clone, Copy)]
struct OreBand<V>(V, i32, i32);

fn plan_nether_ore_pair<'a, const SIZE: usize, V: Copy>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    [first, second]: [OreBand<V>; 2],
    block: &str,
    readers: (
        impl FnMut([i32; 3]) -> Option<&'a str>,
        impl FnMut(i32, i32) -> Option<i32>,
        impl FnMut([i32; 3]) -> Option<bool>,
        impl FnMut([i32; 3]) -> Option<BlockState>,
    ),
) -> Option<[NetherPairedOreRun<V>; 2]> {
    let (mut biome, mut ocean_floor, mut writable, mut read) = readers;
    let ore = BlockState::default_of(block)?;
    let mut previous = std::collections::HashMap::new();
    let mut run = |band, membership| {
        plan_nether_ore_band::<SIZE, _>(
            (seed, chunk, band, OreBandFilter::GoldOrQuartz(membership)),
            ore,
            (&mut biome, &mut ocean_floor, &mut writable, &mut read),
            &mut previous,
        )
    };
    Some([
        run(first, NetherQuartzOrePlacement::Deltas)?,
        run(second, NetherQuartzOrePlacement::Nether)?,
    ])
}

#[derive(Clone, Copy)]
enum OreBandFilter {
    GoldOrQuartz(NetherQuartzOrePlacement),
    SoulSandValley,
    Blackstone,
    Gravel,
}

impl OreBandFilter {
    fn includes(self, biome: &str) -> Option<bool> {
        match self {
            Self::GoldOrQuartz(variant) => default_nether_quartz_ore_biome(variant, biome),
            Self::Blackstone | Self::Gravel => {
                default_nether_quartz_ore_biome(NetherQuartzOrePlacement::Nether, biome)
            }
            Self::SoulSandValley => {
                let name = biome.strip_prefix("minecraft:").unwrap_or(biome);
                match name {
                    "soul_sand_valley" => Some(true),
                    "basalt_deltas" | "crimson_forest" | "nether_wastes" | "warped_forest" => Some(false),
                    _ => None,
                }
            }
        }
    }
}

pub type NetherSoulSandOreRun = NetherPairedOreRun<()>;

/// Plan the default soul-sand ore feature, relative step-7 index 16:
/// 12 candidates, uniform Y0..31, only the canonical Soul Sand Valley biome.
/// The actual configured feature is size-12 ore with netherrack-only targets
/// and zero air-exposure discard. Nothing is written; this isn't a live path.
pub fn plan_seeded_offline_nether_soul_sand_ore<'a>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    biome: impl FnMut([i32; 3]) -> Option<&'a str>,
    ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    writable: impl FnMut([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<NetherSoulSandOreRun> {
    plan_nether_ore_band::<12, _>(
        (seed, chunk, OreBand((), 16, 12), OreBandFilter::SoulSandValley),
        BlockState::default_of("soul_sand")?,
        (biome, ocean_floor, writable, read),
        &mut std::collections::HashMap::new(),
    )
}

pub type NetherBlackstoneOreRun = NetherPairedOreRun<()>;

/// Plan the default blackstone ore feature, relative step-7 index 18:
/// 2 candidates, uniform Y5..31, all default Nether biomes except Basalt Deltas.
/// The actual configured feature is size-33 ore with netherrack-only targets
/// and zero air-exposure discard. Nothing is written; this isn't a live path.
pub fn plan_seeded_offline_nether_blackstone_ore<'a>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    biome: impl FnMut([i32; 3]) -> Option<&'a str>,
    ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    writable: impl FnMut([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<NetherBlackstoneOreRun> {
    plan_nether_ore_band::<33, _>(
        (seed, chunk, OreBand((), 18, 2), OreBandFilter::Blackstone),
        BlockState::default_of("blackstone")?,
        (biome, ocean_floor, writable, read),
        &mut std::collections::HashMap::new(),
    )
}

/// The two default size-33 Nether terrain replacement variants.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherGravelBlackstoneOre {
    Gravel,
    Blackstone,
}

/// Preview gravel (index 17) before blackstone (index 18), with independent
/// RNG streams and one private overlay. This does not run other features.
pub fn plan_seeded_offline_nether_gravel_blackstone<'a>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    mut biome: impl FnMut([i32; 3]) -> Option<&'a str>,
    mut ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    mut writable: impl FnMut([i32; 3]) -> Option<bool>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<[NetherPairedOreRun<NetherGravelBlackstoneOre>; 2]> {
    let mut previous = std::collections::HashMap::new();
    let mut run = |variant, index, filter, block| {
        plan_nether_ore_band::<33, _>(
            (seed, chunk, OreBand(variant, index, 2), filter),
            BlockState::default_of(block)?,
            (&mut biome, &mut ocean_floor, &mut writable, &mut read),
            &mut previous,
        )
    };
    Some([
        run(
            NetherGravelBlackstoneOre::Gravel,
            17,
            OreBandFilter::Gravel,
            "gravel",
        )?,
        run(
            NetherGravelBlackstoneOre::Blackstone,
            18,
            OreBandFilter::Blackstone,
            "blackstone",
        )?,
    ])
}

fn plan_nether_ore_band<'a, const SIZE: usize, V: Copy>(
    (seed, chunk, OreBand(variant, index, count), membership): (
        i64,
        morecore_types::ChunkPos,
        OreBand<V>,
        OreBandFilter,
    ),
    ore: BlockState,
    (mut biome, mut ocean_floor, mut writable, mut read): (
        impl FnMut([i32; 3]) -> Option<&'a str>,
        impl FnMut(i32, i32) -> Option<i32>,
        impl FnMut([i32; 3]) -> Option<bool>,
        impl FnMut([i32; 3]) -> Option<BlockState>,
    ),
    previous: &mut std::collections::HashMap<[i32; 3], BlockState>,
) -> Option<NetherPairedOreRun<V>> {
    let mut trace = Some(Vec::new());
    let height = match membership {
        OreBandFilter::GoldOrQuartz(_) => (10, 108),
        OreBandFilter::SoulSandValley => (0, 32),
        OreBandFilter::Blackstone => (5, 27),
        OreBandFilter::Gravel => (5, 37),
    };
    let (_, random) = seeded_nether_banded_ore_origins(seed, chunk, index, count, height, |origin, rng| {
        let Some(mut visits) = trace.take() else {
            return;
        };
        let mut attempt = || {
            let biome_accepted = membership.includes(biome(origin)?)?;
            let writes = if biome_accepted {
                plan_ore::<SIZE, _>(
                    origin,
                    rng,
                    &mut ocean_floor,
                    &mut writable,
                    |at| previous.get(&at).copied().or_else(|| read(at)),
                    (
                        DecorationRandom::next_f32,
                        DecorationRandom::next_bounded,
                        DecorationRandom::next_f64,
                    ),
                )?
            } else {
                Vec::new()
            };
            Some(NetherPairedOreInvocation {
                origin,
                biome_accepted,
                writes,
            })
        };
        if let Some(result) = attempt() {
            previous.extend(result.writes.iter().copied().map(|pos| (pos, ore)));
            visits.push(result);
            trace = Some(visits);
        }
    })?;
    Some(NetherPairedOreRun {
        variant,
        attempts: trace?,
        random,
    })
}

/// The selected banded ore features in Java's relative step-7 order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherSelectedBandedOre {
    Gold(NetherGoldOrePlacement),
    Quartz(NetherQuartzOrePlacement),
}

/// Runs gold and quartz in relative native order over a private overlay.
/// The reader can include earlier magma intents; no cells are committed.
pub(crate) fn plan_seeded_offline_nether_selected_banded_ores<'a>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    mut biome: impl FnMut([i32; 3]) -> Option<&'a str>,
    mut ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    mut writable: impl FnMut([i32; 3]) -> Option<bool>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<[NetherPairedOreRun<NetherSelectedBandedOre>; 4]> {
    use NetherGoldOrePlacement::{Deltas as GoldDeltas, Nether as GoldNether};
    use NetherQuartzOrePlacement::{Deltas, Nether};
    use NetherSelectedBandedOre::{Gold, Quartz};
    let gold = BlockState::default_of("nether_gold_ore")?;
    let quartz = BlockState::default_of("nether_quartz_ore")?;
    let mut previous = std::collections::HashMap::new();
    macro_rules! plan {
        ($size:literal, $variant:expr, $index:literal, $count:literal, $membership:expr, $ore:expr) => {
            plan_nether_ore_band::<$size, _>(
                (
                    seed,
                    chunk,
                    OreBand($variant, $index, $count),
                    OreBandFilter::GoldOrQuartz($membership),
                ),
                $ore,
                (&mut biome, &mut ocean_floor, &mut writable, &mut read),
                &mut previous,
            )?
        };
    }
    Some([
        plan!(10, Gold(GoldDeltas), 13, 20, Deltas, gold),
        plan!(14, Quartz(Deltas), 14, 32, Deltas, quartz),
        plan!(10, Gold(GoldNether), 19, 10, Nether, gold),
        plan!(14, Quartz(Nether), 20, 16, Nether, quartz),
    ])
}

#[cfg(test)]
mod quartz_compose_tests {
    use super::*;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn seeded_nether_quartz_pair_matches_native_order_writes_and_rng() {
        let names = [
            "nether_wastes",
            "warped_forest",
            "soul_sand_valley",
            "basalt_deltas",
            "crimson_forest",
        ];
        let rock = BlockState::default_of("netherrack").unwrap();
        let basalt = BlockState::default_of("basalt").unwrap();
        let chunk = ChunkPos::new(-1, 1);
        let mut actual = String::new();
        let mut total = 0;
        for seed in [0, -1, 42] {
            writeln!(actual, "seed {seed}").unwrap();
            let biome = |[x, y, z]: [i32; 3]| Some(names[(x + y + z).rem_euclid(5) as usize]);
            let runs = plan_seeded_offline_nether_quartz_pair(
                seed,
                chunk,
                biome,
                |_, _| Some(128),
                |_| Some(true),
                |[x, y, z]| {
                    Some(match (x * 17 + y * 71 + z * 29).rem_euclid(7) {
                        0 => BlockState::AIR,
                        1 => basalt,
                        _ => rock,
                    })
                },
            )
            .unwrap();
            let mut previous = HashSet::new();
            for (mut run, origin_count) in runs.into_iter().zip([32, 16]) {
                let name = match run.variant {
                    NetherQuartzOrePlacement::Deltas => "ore_quartz_deltas",
                    NetherQuartzOrePlacement::Nether => "ore_quartz_nether",
                };
                writeln!(actual, "variant {name}").unwrap();
                assert_eq!(run.attempts.len(), origin_count);
                let mut writes = Vec::new();
                for call in run.attempts {
                    let [x, y, z] = call.origin;
                    writeln!(actual, "candidate {x} {y} {z} {}", biome(call.origin).unwrap()).unwrap();
                    if call.biome_accepted {
                        writeln!(actual, "accepted {x} {y} {z}").unwrap();
                    }
                    for at in call.writes {
                        assert!(previous.insert(at));
                        writes.push(at);
                    }
                }
                assert!(!writes.is_empty());
                for [x, y, z] in &writes {
                    writeln!(actual, "write {x} {y} {z}").unwrap();
                }
                total += writes.len();
                writeln!(actual, "end {} {:016x}", writes.len(), run.random.next_u64()).unwrap();
            }
        }
        assert_eq!(total, 732);
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-quartz-ore-compose-1.21.11.txt")
        );
        assert!(
            plan_seeded_offline_nether_quartz_pair(
                0,
                chunk,
                |_| Some("unknown"),
                |_, _| panic!("unknown biome must not access the world"),
                |_| None,
                |_| None
            )
            .is_none()
        );
    }
}

#[cfg(test)]
mod compose_tests {
    use super::*;
    use morecore_types::ChunkPos;
    use std::{collections::BTreeSet, fmt::Write};

    #[test]
    fn seeded_nether_magma_ore_composition_matches_native_java() {
        let names = [
            "nether_wastes",
            "warped_forest",
            "soul_sand_valley",
            "basalt_deltas",
            "crimson_forest",
        ];
        let rock = BlockState::default_of("netherrack").unwrap();
        let basalt = BlockState::default_of("basalt").unwrap();
        let chunk = ChunkPos::new(-1, 1);
        let mut actual = String::new();
        for biome in names {
            writeln!(
                actual,
                "biome {biome} {}",
                default_nether_magma_ore_biome(biome).unwrap()
            )
            .unwrap();
        }
        let mut total = 0;
        for seed in [0, -1, 42] {
            writeln!(actual, "seed {seed}").unwrap();
            let biome = |[x, y, z]: [i32; 3]| Some(names[(x + y + z).rem_euclid(5) as usize]);
            let (trace, mut rng) = plan_seeded_offline_nether_magma_ore(
                seed,
                chunk,
                biome,
                |_, _| Some(128),
                |_| Some(true),
                |[x, y, z]| {
                    Some(match (x * 17 + y * 71 + z * 29).rem_euclid(7) {
                        0 => BlockState::AIR,
                        1 => basalt,
                        _ => rock,
                    })
                },
            )
            .unwrap();
            assert_eq!(trace.len(), 4);
            let mut placed = BTreeSet::new();
            for entry in trace {
                let [x, y, z] = entry.origin;
                writeln!(actual, "candidate {x} {y} {z} {}", biome(entry.origin).unwrap()).unwrap();
                writeln!(actual, "accepted {x} {y} {z}").unwrap();
                for [x, y, z] in entry.writes {
                    assert!(placed.insert(format!("write {x} {y} {z}")));
                }
            }
            total += placed.len();
            let size = placed.len();
            for line in placed {
                writeln!(actual, "{line}").unwrap();
            }
            writeln!(actual, "end {size} {:016x}", rng.next_u64()).unwrap();
        }
        assert_eq!(total, 932);
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-magma-ore-compose-1.21.11.txt")
        );
        assert!(
            plan_seeded_offline_nether_magma_ore(
                0,
                chunk,
                |_| Some("unknown"),
                |_, _| panic!("unknown biome must not access the world"),
                |_| None,
                |_| None
            )
            .is_none()
        );
    }
}

#[cfg(test)]
mod magma_tests {
    use super::*;
    use std::fmt::Write;

    #[test]
    fn configured_nether_magma_ore_matches_native_visit_order_and_rng() {
        assert_ore(
            |p, r, h, w, b| plan_nether_magma_ore(p, r, h, w, b),
            include_str!("../../../tools/datagen/worldgen-nether-magma-ore-1.21.11.txt"),
            409,
        );
    }

    #[test]
    fn configured_nether_quartz_ore_matches_native_visit_order_and_rng() {
        assert_ore(
            |p, r, h, w, b| plan_nether_quartz_ore(p, r, h, w, b),
            include_str!("../../../tools/datagen/worldgen-nether-quartz-ore-1.21.11.txt"),
            52,
        );
    }

    type HeightReader<'a> = &'a mut dyn FnMut(i32, i32) -> Option<i32>;
    type WriteGuard<'a> = &'a mut dyn FnMut([i32; 3]) -> Option<bool>;
    type BlockReader<'a> = &'a mut dyn FnMut([i32; 3]) -> Option<BlockState>;

    fn assert_ore(
        plan: impl Fn(
            [i32; 3],
            &mut LegacyRandom,
            HeightReader<'_>,
            WriteGuard<'_>,
            BlockReader<'_>,
        ) -> Option<Vec<[i32; 3]>>,
        vectors: &str,
        expected_writes: usize,
    ) {
        let rock = BlockState::default_of("netherrack").unwrap();
        let basalt = BlockState::default_of("basalt").unwrap();
        let mut actual = String::new();
        let mut total = 0;
        let mut cases = 0;
        for line in vectors.lines().filter(|line| line.starts_with("case ")) {
            let mut fields = line.split_ascii_whitespace().skip(1);
            let seed = fields.next().unwrap().parse::<i64>().unwrap();
            let [x, y, z] = std::array::from_fn(|_| fields.next().unwrap().parse::<i32>().unwrap());
            let mode = fields.next().unwrap().parse::<i32>().unwrap();
            let origin = [x, y, z];
            let mut rng = LegacyRandom::from_seed(seed);
            let mut heights = Vec::new();
            let mut visits = Vec::new();
            let writes = plan(
                origin,
                &mut rng,
                &mut |x, z| {
                    heights.push(format!("{x},{z}"));
                    Some(if mode == 2 || (mode == 1 && heights.len() < 4) {
                        0
                    } else {
                        128
                    })
                },
                &mut |[x, y, z]| {
                    let allowed = if visits.is_empty() {
                        mode != 4
                    } else {
                        mode != 1 || (x + y + z).rem_euclid(7) != 0
                    };
                    visits.push(([x, y, z], allowed));
                    Some(allowed)
                },
                &mut |[x, y, z]| {
                    Some(if mode != 1 {
                        rock
                    } else {
                        match (x * 17 + y * 71 + z * 29).rem_euclid(7) {
                            0 => BlockState::AIR,
                            1 => basalt,
                            _ => rock,
                        }
                    })
                },
            )
            .unwrap();
            total += writes.len();
            cases += 1;
            writeln!(
                actual,
                "case {seed} {x} {y} {z} {mode} {} {:016x}",
                !writes.is_empty(),
                rng.next_u64()
            )
            .unwrap();
            assert_eq!(visits[0].0, origin);
            writeln!(actual, "entry {}", visits[0].1).unwrap();
            let first = heights.first().map_or("-", String::as_str);
            let last = heights.last().map_or("-", String::as_str);
            writeln!(actual, "height {} {first} {last}", heights.len()).unwrap();
            let mut written = writes.iter().peekable();
            for ([x, y, z], allowed) in visits.into_iter().skip(1) {
                let changed = written.peek().is_some_and(|at| **at == [x, y, z]);
                if changed {
                    written.next();
                }
                writeln!(actual, "cell {x} {y} {z} {allowed} {changed}").unwrap();
            }
            assert!(written.next().is_none());
            writeln!(actual, "writes {}", writes.len()).unwrap();
        }
        assert_eq!((cases, total), (7, expected_writes));
        assert_eq!(actual, vectors);
        let mut rng = LegacyRandom::from_seed(1);
        let mut expected = rng.clone();
        assert!(
            plan(
                [0, 64, 0],
                &mut rng,
                &mut |_, _| None,
                &mut |_| Some(true),
                &mut |_| Some(rock)
            )
            .is_none()
        );
        assert_eq!(rng.next_u64(), expected.next_u64());
    }
}
