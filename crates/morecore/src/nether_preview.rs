use std::{collections::BTreeMap, ffi::OsString, fmt::Write};

use morecore_types::ChunkPos;
use morecore_world::worldgen_density::{stage_base_nether_chunk, stage_bedrock_nether_chunk};

pub(crate) const USAGE: &str = "Usage: morecore nether-preview [--bedrock] <seed> <chunk-x> <chunk-z>";

pub(crate) fn run(mut args: impl Iterator<Item = OsString>) -> Result<String, String> {
    let first = args.next().ok_or(USAGE)?;
    if first == "--help" && args.next().is_none() {
        return Ok(format!(
            "{USAGE}\nOffline diagnostic only; no world is read or written.\n"
        ));
    }
    let bedrock = first == "--bedrock";
    let seed: i64 = (if bedrock { args.next().ok_or(USAGE)? } else { first })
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
    let stage = if bedrock {
        stage_bedrock_nether_chunk
    } else {
        stage_base_nether_chunk
    };
    let chunk =
        stage(seed, pos).ok_or("Preview unavailable: ambiguous climate or unsupported coordinates.")?;
    let mut blocks = BTreeMap::new();
    for y in 0..128 {
        for z in 0..16 {
            for x in 0..16 {
                *blocks.entry(chunk.block(x, y, z).block().name).or_insert(0_u32) += 1;
            }
        }
    }
    let palettes = chunk.sections().len() * 64;
    let mut report = format!(
        "Offline Nether chunk ({}, {})\nStage: {}\nNo world was read or written; not playable terrain.\nBiome quart cells: {palettes}\n",
        pos.x,
        pos.z,
        if bedrock {
            "base + bedrock mask"
        } else {
            "base only"
        },
    );
    for (name, count) in blocks {
        writeln!(report, "{name}: {count}").expect("String formatting never fails");
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
