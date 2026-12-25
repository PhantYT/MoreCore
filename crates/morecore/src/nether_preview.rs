use std::{collections::BTreeMap, ffi::OsString, fmt::Write};

use morecore_types::ChunkPos;
use morecore_world::worldgen_density::{
    NetherDrySurfaceBiome, NetherForestSurface, SeededDryNether, stage_base_nether_chunk,
    stage_bedrock_nether_chunk,
};

pub(crate) const USAGE: &str = "Usage: morecore nether-preview [--bedrock | --coverage | --surface | --lit | --carved-lit | --carved-lit-tsv | --glowstone-tsv | --glowstone-lit-tsv | --fire-tsv | --soul-fire-tsv | --closed-spring-tsv | --magma-ore-tsv | --quartz-ore-tsv | --basalt-pillar-tsv] <seed> <chunk-x> <chunk-z>";

const SELECTED_BATCH_USAGE: &str = "Usage: morecore nether-preview --selected-batch-tsv <seed> <chunk-x> <chunk-z> [<chunk-x> <chunk-z> ...] (1–4 centers)";

pub(crate) fn run(mut args: impl Iterator<Item = OsString>) -> Result<String, String> {
    let first = args.next().ok_or(USAGE)?;
    if first == "--help" && args.next().is_none() {
        return Ok(format!(
            "{USAGE}\n{SELECTED_BATCH_USAGE}\nOffline diagnostic only; no world is read or written.\n"
        ));
    }
    if first == "--selected-batch-tsv" {
        return selected_batch_report(args);
    }
    let bedrock = first == "--bedrock";
    let coverage = first == "--coverage";
    let surface = first == "--surface";
    let lit = first == "--lit";
    let tsv = first == "--carved-lit-tsv";
    let soul_fire = first == "--soul-fire-tsv";
    let fire = first == "--fire-tsv" || soul_fire;
    let closed_spring = first == "--closed-spring-tsv";
    let magma_ore = first == "--magma-ore-tsv";
    let basalt_pillar = first == "--basalt-pillar-tsv";
    let quartz_ore = first == "--quartz-ore-tsv";
    let glowstone_lit = first == "--glowstone-lit-tsv";
    let glowstone = first == "--glowstone-tsv" || glowstone_lit;
    let carved_lit = first == "--carved-lit" || tsv;
    let has_mode = bedrock
        || coverage
        || surface
        || lit
        || carved_lit
        || glowstone
        || fire
        || closed_spring
        || magma_ore
        || quartz_ore
        || basalt_pillar;
    let seed: i64 = (if has_mode {
        args.next().ok_or(USAGE)?
    } else {
        first
    })
    .to_str()
    .and_then(|s| s.parse().ok())
    .ok_or(USAGE)?;
    let mut coord = || -> Result<i32, &str> {
        let v = args
            .next()
            .and_then(|s| s.to_str()?.parse::<i32>().ok())
            .ok_or(USAGE)?;
        if !(-1_874_998..=1_874_998).contains(&v) {
            return Err("Chunk coordinate is outside the diagnostic world bounds.");
        }
        Ok(v)
    };
    let pos = ChunkPos::new(coord()?, coord()?);
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    if basalt_pillar {
        return basalt_pillar_report(seed, pos);
    }
    if quartz_ore {
        return quartz_ore_report(seed, pos);
    }
    if magma_ore {
        return magma_ore_report(seed, pos);
    }
    if closed_spring {
        return closed_spring_report(seed, pos);
    }
    if fire {
        let trace = (if soul_fire {
            morecore_server::offline_nether_batch::stage_nether_fire_variant_preview(seed, pos, 2, true)
        } else {
            morecore_server::offline_nether_batch::stage_nether_fire_preview(seed, pos, 2)
        })
        .map_err(|error| format!("Fire preview unavailable for this 3x3 neighborhood: {error:?}"))?;
        let kind = if soul_fire { "soul_fire" } else { "fire" };
        let stage = if soul_fire { "soul_fire" } else { "normal_fire" };
        let mut report = format!(
            "schema\tmorecore.nether-fire-preview.v1\nstage\tcarved_then_{stage}_offline\nseed\t{seed}\nchunk_x\t{}\nchunk_z\t{}\n",
            pos.x, pos.z
        );
        for call in &trace {
            let [x, y, z] = call.origin;
            writeln!(report, "origin\t{x}\t{y}\t{z}\t{}", call.placements.len()).unwrap();
            for [x, y, z] in &call.placements {
                writeln!(report, "{kind}\t{x}\t{y}\t{z}").unwrap();
            }
        }
        let writes = trace.iter().map(|call| call.placements.len()).sum::<usize>();
        writeln!(report, "summary\t{}\t{writes}", trace.len()).unwrap();
        return Ok(report);
    }
    if glowstone {
        return glowstone_report(seed, pos, glowstone_lit);
    }
    if coverage {
        let c = SeededDryNether::from_seed(seed)
            .and_then(|preview| preview.coverage(pos))
            .ok_or("Coverage unavailable for the selected coordinates.")?;
        return Ok(format!(
            "Offline Nether surface coverage ({}, {})\nAir columns: {}\nSupported dry: {}\nSupported lava platform: {}\nSupported fully solid: {}\nSupported lava floor: {}\nSupported natural Wastes: {}\nUnsupported: {}\n  Lava: {}\n  Boundary: {}\n  Biome: {}\n  Other dry shapes: {}\nNo world was read or written; not playable terrain.\n",
            pos.x,
            pos.z,
            c.air,
            c.dry,
            c.lava_platform,
            c.fully_solid,
            c.lava_floor,
            c.natural_wastes,
            c.unsupported,
            c.unsupported_lava,
            c.unsupported_edge,
            c.unsupported_biome,
            c.unsupported_dry_shape,
        ));
    }
    let stage = if bedrock {
        stage_bedrock_nether_chunk
    } else {
        stage_base_nether_chunk
    };
    let (chunk, description) = if carved_lit {
        let chunk = morecore_server::offline_nether_batch::stage_lit_carved_nether_center(seed, pos, 2)
            .map_err(|error| {
                format!("Carved and lit preview unavailable for this 3x3 neighborhood: {error:?}")
            })?;
        (
            chunk,
            "seeded Nether surface after default caves with block light",
        )
    } else if lit {
        let chunk = morecore_server::offline_nether_batch::stage_lit_nether_center(seed, pos, 2)
            .map_err(|error| format!("Lit preview unavailable for this 3x3 neighborhood: {error:?}"))?;
        (chunk, "seeded Nether surface with block light")
    } else if surface {
        let preview = SeededDryNether::from_seed(seed).ok_or("Surface seed unavailable.")?;
        if let Some((kind, chunk)) = preview.stage_supported_uniform_surface(pos) {
            let description = match kind {
                NetherDrySurfaceBiome::Wastes => "uniform Nether Wastes surface",
                NetherDrySurfaceBiome::Forest(NetherForestSurface::Crimson) => {
                    "uniform Crimson Forest surface"
                }
                NetherDrySurfaceBiome::Forest(NetherForestSurface::Warped) => "uniform Warped Forest surface",
                _ => return Err("unsupported surface biome".into()),
            };
            (chunk, description)
        } else {
            (
                preview.stage_mixed_supported_surface(pos).ok_or(
                    "Surface preview unavailable: ambiguous biome selection or unsupported terrain.",
                )?,
                "seeded Nether surface",
            )
        }
    } else {
        (
            stage(seed, pos).ok_or("Preview unavailable: ambiguous climate or unsupported coordinates.")?,
            if bedrock {
                "base + bedrock mask"
            } else {
                "base only"
            },
        )
    };
    let mut blocks = BTreeMap::new();
    for y in 0..128 {
        for z in 0..16 {
            for x in 0..16 {
                *blocks.entry(chunk.block(x, y, z).block().name).or_insert(0_u32) += 1;
            }
        }
    }
    let palettes = chunk.sections().len() * 64;
    if tsv {
        let mut levels = [0usize; 16];
        for layer in chunk.block_light() {
            for index in 0..4096 {
                levels[usize::from(layer.get(index))] += 1;
            }
        }
        let mut report = format!(
            "schema\tmorecore.nether-preview.v1\nstage\tcarved_lit\nseed\t{seed}\nchunk_x\t{}\nchunk_z\t{}\nlogical_height\t128\nsection_height\t{}\nbiome_quart_cells\t{palettes}\nlight_layer_count\t{}\n",
            pos.x,
            pos.z,
            chunk.height(),
            chunk.block_light().len(),
        );
        for (level, count) in levels.into_iter().enumerate() {
            writeln!(report, "light\t{level}\t{count}").expect("String formatting never fails");
        }
        for (name, count) in blocks {
            writeln!(report, "block\t{name}\t{count}").expect("String formatting never fails");
        }
        return Ok(report);
    }
    let mut report = format!(
        "Offline Nether chunk ({}, {})\nStage: {}\nNo world was read or written; not playable terrain.\nBiome quart cells: {palettes}\n",
        pos.x, pos.z, description,
    );
    if lit || carved_lit {
        let mut count = 0;
        let mut maximum = 0;
        for y in 0..chunk.height() as i32 {
            for z in 0..16 {
                for x in 0..16 {
                    let level = chunk.block_light_at(x, y, z);
                    count += usize::from(level != 0);
                    maximum = maximum.max(level);
                }
            }
        }
        writeln!(
            report,
            "Cells with block light: {count}\nMaximum block light: {maximum}"
        )
        .expect("String formatting never fails");
    }
    for (name, count) in blocks {
        writeln!(report, "{name}: {count}").expect("String formatting never fails");
    }
    Ok(report)
}

fn basalt_pillar_report(seed: i64, pos: ChunkPos) -> Result<String, String> {
    let (attempts, mut rng) = morecore_server::offline_nether_batch::stage_nether_basalt_pillar_preview(
        seed, pos, 2,
    )
    .map_err(|error| format!("Basalt pillar preview unavailable for this 3x3 neighborhood: {error:?}"))?;
    let mut report = format!(
        "schema\tmorecore.nether-basalt-pillar-preview.v1\nseed\t{seed}\t{}\t{}\n",
        pos.x, pos.z
    );
    let (mut accepted, mut writes) = (0, 0);
    for call in &attempts {
        let [x, y, z] = call.origin;
        writeln!(report, "candidate\t{x}\t{y}\t{z}").unwrap();
        if call.biome_accepted {
            accepted += 1;
            writeln!(report, "accepted\t{x}\t{y}\t{z}").unwrap();
        }
        for [x, y, z] in &call.writes {
            writes += 1;
            writeln!(report, "write\t{x}\t{y}\t{z}").unwrap();
        }
    }
    writeln!(
        report,
        "end\t{}\t{}\t{accepted}\t{writes}\t{:016x}",
        writes != 0,
        attempts.len(),
        rng.next_u64()
    )
    .unwrap();
    Ok(report)
}

fn quartz_ore_report(seed: i64, pos: ChunkPos) -> Result<String, String> {
    use morecore_world::worldgen_features::NetherQuartzOrePlacement;

    let runs = morecore_server::offline_nether_batch::stage_nether_quartz_ore_preview(seed, pos, 2)
        .map_err(|error| format!("Quartz ore preview unavailable for this 3x3 neighborhood: {error:?}"))?;
    let mut report = format!(
        "schema\tmorecore.nether-quartz-ore-preview.v1\nseed\t{seed}\t{}\t{}\n",
        pos.x, pos.z
    );
    for mut run in runs {
        let name = match run.variant {
            NetherQuartzOrePlacement::Deltas => "ore_quartz_deltas",
            NetherQuartzOrePlacement::Nether => "ore_quartz_nether",
        };
        writeln!(report, "variant\t{name}").unwrap();
        let mut writes = Vec::new();
        for call in run.attempts {
            let [x, y, z] = call.origin;
            writeln!(report, "candidate\t{x}\t{y}\t{z}").unwrap();
            if call.biome_accepted {
                writeln!(report, "accepted\t{x}\t{y}\t{z}").unwrap();
            }
            writes.extend(call.writes);
        }
        let count = writes.len();
        for [x, y, z] in writes {
            writeln!(report, "write\t{x}\t{y}\t{z}").unwrap();
        }
        writeln!(report, "end\t{count}\t{:016x}", run.random.next_u64()).unwrap();
    }
    Ok(report)
}

fn magma_ore_report(seed: i64, pos: ChunkPos) -> Result<String, String> {
    let (trace, mut random) =
        morecore_server::offline_nether_batch::stage_nether_magma_ore_preview(seed, pos, 2)
            .map_err(|error| format!("Magma ore preview unavailable for this 3x3 neighborhood: {error:?}"))?;
    let mut report = format!(
        "schema\tmorecore.nether-magma-ore-preview.v1\nseed\t{seed}\t{}\t{}\n",
        pos.x, pos.z
    );
    let mut writes = Vec::new();
    for call in &trace {
        let [x, y, z] = call.origin;
        writeln!(report, "candidate\t{x}\t{y}\t{z}").unwrap();
        for [x, y, z] in &call.writes {
            writes.push(format!("write\t{x}\t{y}\t{z}"));
        }
    }
    // Candidate order is native; emit the final changed cells in stable lexical order.
    writes.sort_unstable();
    for write in &writes {
        writeln!(report, "{write}").unwrap();
    }
    writeln!(
        report,
        "end\t{}\t{}\t{:016x}",
        trace.len(),
        writes.len(),
        random.next_u64()
    )
    .unwrap();
    Ok(report)
}

fn closed_spring_report(seed: i64, pos: ChunkPos) -> Result<String, String> {
    let (trace, mut random) = morecore_server::offline_nether_batch::stage_nether_closed_spring_preview(
        seed, pos, 2,
    )
    .map_err(|error| format!("Closed spring preview unavailable for this 3x3 neighborhood: {error:?}"))?;
    let mut report = format!(
        "schema\tmorecore.nether-closed-spring-preview.v1\nseed\t{seed}\t{}\t{}\n",
        pos.x, pos.z
    );
    let (mut accepted, mut writes) = (0, 0);
    for call in &trace {
        let [x, y, z] = call.origin;
        writeln!(report, "candidate\t{x}\t{y}\t{z}").unwrap();
        if call.biome_accepted {
            accepted += 1;
            writeln!(report, "accepted\t{x}\t{y}\t{z}").unwrap();
        }
        if let Some(intent) = call.intent {
            writes += 1;
            let [x, y, z] = intent.origin;
            writeln!(report, "lava\t{x}\t{y}\t{z}").unwrap();
            writeln!(report, "tick\t{x}\t{y}\t{z}\t{}", intent.lava_tick_delay).unwrap();
        }
    }
    writeln!(
        report,
        "end\t{}\t{accepted}\t{writes}\t{:016x}",
        trace.len(),
        random.next_u64()
    )
    .unwrap();
    Ok(report)
}

fn glowstone_report(seed: i64, center: ChunkPos, lit: bool) -> Result<String, String> {
    use morecore_world::worldgen_features::NetherGlowstonePlacement;
    let unavailable = |error| format!("Glowstone preview unavailable for this 3x3 neighborhood: {error:?}");
    let (snapshot, variants) = if lit {
        let result =
            morecore_server::offline_nether_batch::stage_lit_nether_glowstone_preview(seed, center, 2)
                .map_err(unavailable)?;
        (Some(result.center), result.variants)
    } else {
        (
            None,
            morecore_server::offline_nether_batch::stage_nether_glowstone_preview(seed, center, 2)
                .map_err(unavailable)?,
        )
    };
    let stage = if lit {
        "carved_then_glowstone_pair_lit_offline"
    } else {
        "carved_then_glowstone_pair_offline"
    };
    let mut report = format!(
        "schema\tmorecore.nether-glowstone-preview.v1\nstage\t{stage}\nseed\t{seed}\nchunk_x\t{}\nchunk_z\t{}\n",
        center.x, center.z,
    );
    if let Some(snapshot) = snapshot {
        let mut histogram = [0usize; 16];
        for layer in snapshot.block_light() {
            for index in 0..4096 {
                histogram[usize::from(layer.get(index))] += 1;
            }
        }
        writeln!(report, "light_layer_count\t{}", snapshot.block_light().len()).unwrap();
        for (level, count) in histogram.into_iter().enumerate() {
            writeln!(report, "light\t{level}\t{count}").unwrap();
        }
    }
    report.push_str("columns\tvariant\tattempts\tbiome_passes\tgrowth_origins\twrites\tcross_chunk_writes\tmin_xyz\tmax_xyz\n");
    for variant in variants {
        let name = match variant.kind {
            NetherGlowstonePlacement::Glowstone => "glowstone",
            NetherGlowstonePlacement::GlowstoneExtra => "glowstone_extra",
        };
        let calls = &variant.invocations;
        let passes = calls.iter().filter(|call| call.accepted_biome).count();
        let grew = calls.iter().filter(|call| !call.placements.is_empty()).count();
        let mut writes = 0;
        let mut cross_chunk = 0;
        let mut min = [i32::MAX; 3];
        let mut max = [i32::MIN; 3];
        for point in calls.iter().flat_map(|call| &call.placements) {
            writes += 1;
            cross_chunk +=
                usize::from(point[0].div_euclid(16) != center.x || point[2].div_euclid(16) != center.z);
            for i in 0..3 {
                min[i] = min[i].min(point[i]);
                max[i] = max[i].max(point[i]);
            }
        }
        let xyz = |p: [i32; 3]| {
            if writes == 0 {
                "-".into()
            } else {
                format!("{},{},{}", p[0], p[1], p[2])
            }
        };
        writeln!(
            report,
            "variant\t{name}\t{}\t{passes}\t{grew}\t{writes}\t{cross_chunk}\t{}\t{}",
            calls.len(),
            xyz(min),
            xyz(max)
        )
        .expect("String formatting never fails");
    }
    Ok(report)
}

fn selected_batch_report(mut args: impl Iterator<Item = OsString>) -> Result<String, String> {
    use morecore_server::offline_nether_batch::stage_selected_nether_stages_batch;
    const MAX_CENTERS: usize = 4;
    let seed: i64 = args
        .next()
        .and_then(|value| value.to_str()?.parse().ok())
        .ok_or(SELECTED_BATCH_USAGE)?;
    let positions = args.take(MAX_CENTERS * 2 + 1).collect::<Vec<_>>();
    let pairs = positions.chunks_exact(2);
    if positions.is_empty() || !pairs.remainder().is_empty() {
        return Err(SELECTED_BATCH_USAGE.into());
    }
    let coord = |value: &OsString| value.to_str().and_then(|s| s.parse::<i32>().ok());
    let centers = pairs
        .map(|pair| Some(ChunkPos::new(coord(&pair[0])?, coord(&pair[1])?)))
        .collect::<Option<Vec<_>>>()
        .ok_or(SELECTED_BATCH_USAGE)?;
    let batch = stage_selected_nether_stages_batch(seed, &centers, 2)
        .map_err(|error| format!("Selected Nether batch preview unavailable: {error:?}"))?;

    let mut report = format!(
        "schema\tmorecore.nether-selected-batch.v1\nstage\tselected_stages_lit_offline\nseed\t{seed}\ncenters\t{}\n",
        batch.len()
    );
    report.push_str("columns\trow\tchunk_x\tchunk_z\tmagma_blocks\tnether_gold_ore\tnether_quartz_ore");
    for level in 0..16 {
        write!(report, "\tlight_{level}").unwrap();
    }
    report.push('\n');
    for preview in batch {
        let chunk = preview.center;
        let mut blocks = [0usize; 3];
        let mut levels = [0usize; 16];
        for y in 0..128 {
            for z in 0..16 {
                for x in 0..16 {
                    match chunk.block(x, y, z).block().name {
                        "magma_block" => blocks[0] += 1,
                        "nether_gold_ore" => blocks[1] += 1,
                        "nether_quartz_ore" => blocks[2] += 1,
                        _ => {}
                    }
                }
            }
        }
        for layer in chunk.block_light() {
            for i in 0..4096 {
                levels[usize::from(layer.get(i))] += 1;
            }
        }
        let pos = chunk.pos();
        write!(report, "center\t{}\t{}", pos.x, pos.z).unwrap();
        for count in blocks.into_iter().chain(levels) {
            write!(report, "\t{count}").unwrap();
        }
        report.push('\n');
    }
    Ok(report)
}

pub(crate) const NBT_USAGE: &str =
    "Usage: morecore nether-preview-nbt [--glowstone-lit | --selected-stages-lit] <seed> <chunk-x> <chunk-z>";

/// An uncompressed Java NBT diagnostic envelope, deliberately not an Anvil record.
pub(crate) fn run_nbt(args: impl Iterator<Item = OsString>) -> Result<Vec<u8>, String> {
    use morecore_nbt::{Compound, Tag, write_named};
    use morecore_world::chunk_nbt::ChunkNbt;
    let args: Vec<_> = args.take(5).collect();
    enum Stage {
        Carved,
        Glowstone,
        Selected,
    }
    let (stage, seed, x, z) = match args.as_slice() {
        [seed, x, z] => (Stage::Carved, seed, x, z),
        [flag, seed, x, z] if flag == "--glowstone-lit" => (Stage::Glowstone, seed, x, z),
        [flag, seed, x, z] if flag == "--selected-stages-lit" => (Stage::Selected, seed, x, z),
        _ => return Err(NBT_USAGE.into()),
    };
    let seed = seed
        .to_str()
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or(NBT_USAGE)?;
    let coord = |s: &OsString| s.to_str().and_then(|s| s.parse::<i32>().ok()).ok_or(NBT_USAGE);
    let pos = ChunkPos::new(coord(x)?, coord(z)?);
    let (chunk, format, writes) = match stage {
        Stage::Glowstone => {
            let preview =
                morecore_server::offline_nether_batch::stage_lit_nether_glowstone_preview(seed, pos, 2)
                    .map_err(|error| format!("Glowstone and lit NBT preview unavailable: {error:?}"))?;
            let writes = preview.variants.map(|variant| {
                variant
                    .invocations
                    .iter()
                    .map(|call| call.placements.len())
                    .sum::<usize>() as i32
            });
            (
                preview.center,
                "morecore:nether_glowstone_preview_v1",
                Some(writes),
            )
        }
        Stage::Selected => {
            let preview =
                morecore_server::offline_nether_batch::stage_selected_nether_stages_preview(seed, pos, 2)
                    .map_err(|error| format!("Selected stages and lit NBT preview unavailable: {error:?}"))?;
            (preview.center, "morecore:nether_selected_stages_preview_v1", None)
        }
        Stage::Carved => {
            let chunk = morecore_server::offline_nether_batch::stage_lit_carved_nether_center(seed, pos, 2)
                .map_err(|error| format!("Carved and lit NBT preview unavailable: {error:?}"))?;
            (chunk, "morecore:nether_preview_v1", None)
        }
    };
    let mut light = Vec::with_capacity(18 * 2048);
    for layer in chunk.block_light() {
        layer.write_bytes(&mut light);
    }
    let terrain = ChunkNbt::from_chunk(chunk)
        .encode()
        .map_err(|error| error.to_string())?;
    let mut output = Vec::new();
    let mut root = Compound::new()
        .with("Format", format)
        .with("Seed", seed)
        .with("ChunkX", pos.x)
        .with("ChunkZ", pos.z)
        .with("LogicalHeight", 128_i32)
        .with("FirstLightSection", -1_i32)
        .with(
            "BlockLightBytes",
            Tag::ByteArray(light.into_iter().map(|byte| byte as i8).collect()),
        )
        .with(
            "TerrainNbt",
            Tag::ByteArray(terrain.into_iter().map(|byte| byte as i8).collect()),
        );
    if let Some([extra, ordinary]) = writes {
        root.insert("GlowstoneExtraWrites", extra);
        root.insert("GlowstoneWrites", ordinary);
    }
    write_named(&mut output, "", &root).map_err(|error| error.to_string())?;
    if output.len() > 1024 * 1024 {
        return Err("Offline NBT preview exceeds diagnostic size limit.".into());
    }
    Ok(output)
}

/// Inspect nine explicit diagnostic files in row order. No world directory is
/// opened and the report is assembled only after all inputs pass admission.
pub(crate) fn run_diagnostic_relight(args: impl Iterator<Item = OsString>) -> Result<String, String> {
    const USAGE: &str = "Usage: morecore nether-diagnostic-relight [--require-match] <seed> <center-x> <center-z> <nw> <n> <ne> <w> <center> <e> <sw> <s> <se>";
    let args: Vec<_> = args.take(14).collect();
    let require_match = args.first().is_some_and(|flag| flag == "--require-match");
    let args = &args[usize::from(require_match)..];
    let [seed, x, z, paths @ ..] = args else {
        return Err(USAGE.into());
    };
    if paths.len() != 9 {
        return Err(USAGE.into());
    }
    let seed = seed.to_str().and_then(|s| s.parse::<i64>().ok()).ok_or(USAGE)?;
    let coord = |s: &OsString| s.to_str().and_then(|s| s.parse::<i32>().ok()).ok_or(USAGE);
    let center = ChunkPos::new(coord(x)?, coord(z)?);
    morecore_server::offline_nether_batch::selected_nether_diagnostic_window(center).map_err(|error| {
        format!("Diagnostic relight refused: {error:?}; all nine positions must be exportable.")
    })?;
    let mut inputs: [Vec<u8>; 9] = std::array::from_fn(|_| Vec::new());
    for (index, (path, out)) in paths.iter().zip(&mut inputs).enumerate() {
        // Do not echo arbitrary path text into command diagnostics.
        *out = read_bounded_fixture(std::path::Path::new(path))
            .map_err(|error| format!("Cannot read diagnostic slot {index}: {error}"))?;
    }
    let outcome = morecore_server::offline_nether_batch::relight_selected_nether_diagnostics(
        seed,
        center,
        std::array::from_fn(|i| inputs[i].as_slice()),
    )
    .map_err(|error| format!("Diagnostic relight refused: {error:?}"))?;
    let mut report = format!(
        "center {} {}\nlight layers {}\nrecorded center {}\n",
        center.x,
        center.z,
        outcome.center.block_light().len(),
        if outcome.recorded_center_matches {
            "matches"
        } else {
            "differs"
        },
    );
    use std::fmt::Write as _;
    let first_section = morecore_types::Dimension::Nether.min_y().div_euclid(16) - 1;
    for (index, count) in outcome.differing_center_light.into_iter().enumerate() {
        if count != 0 {
            writeln!(
                report,
                "section {} differing light values {count}",
                first_section + index as i32
            )
            .expect("writing to a String cannot fail");
        }
    }
    if require_match && !outcome.recorded_center_matches {
        return Err(format!("Recorded center light mismatch:\n{}", report.trim_end()));
    }
    Ok(report)
}

/// Only a freshly created directory can receive the artifact. The explicit
/// switch limits the supplied status attestations to owned offline fixtures,
/// and none of them are used to admit or write an existing world.
pub(crate) fn run_coast_scratch_export(args: impl Iterator<Item = OsString>) -> Result<String, String> {
    use morecore_world::{
        anvil::RegionPos,
        worldgen_status::{GenerationStage, export_owned_overworld_coast_region},
    };
    use std::path::Path;

    const USAGE: &str = "Usage: morecore coast-scratch-export --owned-fixture <new-absolute-directory> <center-x> <center-z> <nw> <n> <ne> <w> <center> <e> <sw> <s> <se>";
    let args: Vec<_> = args.take(14).collect();
    let [flag, out, x, z, paths @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let out = Path::new(out);
    if flag != "--owned-fixture" || paths.len() != 9 || !out.is_absolute() || out.file_name().is_none() {
        return Err(USAGE.into());
    }
    let coord = |value: &OsString| value.to_str().and_then(|s| s.parse::<i32>().ok()).ok_or(USAGE);
    let center = ChunkPos::new(coord(x)?, coord(z)?);
    let mut records: [Vec<u8>; 9] = std::array::from_fn(|_| Vec::new());
    for (index, (path, record)) in paths.iter().zip(&mut records).enumerate() {
        *record = read_bounded_fixture(Path::new(path))
            .map_err(|error| format!("Cannot read terrain slot {index}: {error}"))?;
    }
    std::fs::create_dir(out).map_err(|error| format!("Cannot create new scratch directory: {error}"))?;
    let filename = RegionPos::from_chunk(center).file_name();
    let written = export_owned_overworld_coast_region(
        &out.join(&filename),
        center,
        std::array::from_fn(|i| records[i].as_slice()),
        |_| Some(GenerationStage::Biomes),
        |_| Some(GenerationStage::Noise),
        |_| Some(GenerationStage::InitializeLight),
    );
    if let Err(error) = written {
        // Remove a just-created empty directory on validation refusal; do not
        // remove any files after a partial I/O failure.
        let _ = std::fs::remove_dir(out);
        return Err(format!("Scratch coast export refused: {error:?}"));
    }
    Ok(format!(
        "Scratch region: {filename}\nLight must be rebuilt by the receiver.\n"
    ))
}

const MAX_FIXTURE_BYTES: usize = 1024 * 1024;

fn read_bounded_fixture(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::{self, Read};

    let file = crate::world_inspect::open_file(path)?;
    if file.metadata()?.len() > MAX_FIXTURE_BYTES as u64 {
        return Err(io::Error::other("expected bounded regular fixture file"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FIXTURE_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FIXTURE_BYTES {
        return Err(io::Error::other("fixture size limit exceeded"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_offline_fixture_accepts_exact_limit_and_refuses_nonfiles() {
        let path = std::env::temp_dir().join(format!(
            "morecore-preview-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&path).unwrap();
        let file_path = path.join("fixture");
        let file = std::fs::File::create(&file_path).unwrap();
        file.set_len(MAX_FIXTURE_BYTES as u64).unwrap();
        assert_eq!(read_bounded_fixture(&file_path).unwrap().len(), MAX_FIXTURE_BYTES);
        file.set_len(MAX_FIXTURE_BYTES as u64 + 1).unwrap();
        assert!(read_bounded_fixture(&file_path).is_err());
        assert!(read_bounded_fixture(&path).is_err());
        #[cfg(unix)]
        {
            file.set_len(1).unwrap();
            let link = path.join("alias");
            std::os::unix::fs::symlink(&file_path, &link).unwrap();
            assert!(read_bounded_fixture(&link).is_err());
        }
        drop(file);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn native_basalt_pillar_cli_preserves_order_and_biome_refusal() {
        for fixture in [
            include_str!("../../../tools/datagen/worldgen-nether-placed-basalt-pillar-1.21.11.txt"),
            include_str!("../../../tools/datagen/worldgen-nether-placed-basalt-pillar-rejected-1.21.11.txt"),
            include_str!("../../../tools/datagen/worldgen-nether-placed-basalt-pillar-blocked-1.21.11.txt"),
        ] {
            let args = fixture.lines().next().unwrap().split_ascii_whitespace().skip(1);
            let report = run(std::iter::once("--basalt-pillar-tsv")
                .chain(args)
                .map(OsString::from))
            .unwrap();
            let (schema, payload) = report.split_once('\n').unwrap();
            assert_eq!(schema, "schema\tmorecore.nether-basalt-pillar-preview.v1");
            assert_eq!(payload.replace('\t', " "), fixture);
        }
    }

    #[test]
    fn native_nether_preview_reports_only_the_selected_stage() {
        let run = |s: &str| run(s.split_ascii_whitespace().map(OsString::from));
        let base = run("0 0 -16").unwrap();
        assert!(base.contains("Stage: base only"));
        assert!(!base.contains("\nbedrock:"));
        let mask = run("--bedrock 0 0 -16").unwrap();
        assert!(mask.contains("\nbedrock: 1522\n"));
        assert!(mask.contains("\nBiome quart cells: 512\n"));
        assert!(run("0 1874999 0").is_err());
        assert!(run("0 0 -16 extra").is_err());
    }

    #[test]
    fn coverage_mode_reports_failures_without_claiming_generated_terrain() {
        let run = |s: &str| run(s.split_ascii_whitespace().map(OsString::from));
        let report = run("--coverage 0 0 -16").unwrap();
        assert!(report.contains("Offline Nether surface coverage (0, -16)"));
        assert!(report.contains("No world was read or written; not playable terrain."));
        let counts: Vec<u16> = report
            .lines()
            .filter_map(|line| line.split_once(": ")?.1.parse().ok())
            .collect();
        assert_eq!(counts.len(), 11);
        assert_eq!(counts[..7].iter().sum::<u16>(), 256);
        assert_eq!(counts[6], counts[7..].iter().sum::<u16>());
        assert!(run("--coverage --bedrock 0 0 -16").is_err());
    }

    #[test]
    fn surface_mode_reports_supported_wastes_without_falling_back_on_mixed_biomes() {
        let run = |s: &str| run(s.split_ascii_whitespace().map(OsString::from));
        let output = run("--surface 0 -32 -32").unwrap();
        assert!(output.contains("Stage: uniform Nether Wastes surface"));
        assert!(output.contains("\nbedrock: 1549\n"));
        assert!(output.contains("\nsoul_sand: 8\n"));
        let refusal = run("--surface 0 -12 4").unwrap_err();
        assert!(refusal.contains("ambiguous biome selection"));
        assert!(run("--surface --coverage 0 -32 -32").is_err());
    }

    #[test]
    fn surface_mode_reports_natural_crimson_and_warped_forests() {
        let run = |s: &str| run(s.split_ascii_whitespace().map(OsString::from));
        let crimson = run("--surface 0 -32 -12").unwrap();
        assert!(crimson.contains("Stage: uniform Crimson Forest surface"));
        assert!(crimson.contains("\ncrimson_nylium: 58\n"));
        let warped = run("--surface 0 31 7").unwrap();
        assert!(warped.contains("Stage: uniform Warped Forest surface"));
        assert!(warped.contains("\nwarped_nylium: 258\n"));
    }

    #[test]
    fn surface_mode_reports_native_mixed_biomes_without_world_write() {
        let report = run(["--surface", "0", "0", "-16"].into_iter().map(OsString::from)).unwrap();
        assert!(report.contains("Stage: seeded Nether surface"));
        assert!(report.contains("\nbasalt: 1808\n"));
        assert!(report.contains("\nblackstone: 436\n"));
        assert!(report.contains("No world was read or written; not playable terrain."));
    }

    #[test]
    fn lit_mode_builds_a_real_seeded_neighborhood_without_world_io() {
        let run = |s: &str| run(s.split_ascii_whitespace().map(OsString::from));
        let report = run("--lit 0 0 -16").unwrap();
        assert!(report.contains("Stage: seeded Nether surface with block light"));
        assert!(report.contains("Maximum block light: 15"));
        let lit: usize = report
            .lines()
            .find_map(|line| line.strip_prefix("Cells with block light: "))
            .unwrap()
            .parse()
            .unwrap();
        assert!((1..=65536).contains(&lit));
        assert!(run("--lit 0 -12 4").is_err());
    }
}
