use std::{ffi::OsString, fmt::Write};

use morecore_types::ChunkPos;
use morecore_world::worldgen_fortress_start_blocks::{
    FortressBiomeOverlayRefusal, FortressClipEffectKind, StartBlock,
    fortress_biome_checked_candidate_chunk_overlay_intents, fortress_candidate_chunk_overlay_intents,
    fortress_dry_typed_fence_shape_changes,
};
use morecore_world::worldgen_structure_candidates::{
    FortressCastlePieceKind, FortressFacing, FortressFirstExpansionPiece, NetherComplexStructure,
    nether_complex_attempt_order, nether_fortress_height_plan,
};

const USAGE: &str = "Usage: morecore nether-fortress-plan <seed> <candidate-chunk-x> <candidate-chunk-z>";
const SCOPE: &str = "Java 1.21.11 geometry only. Requires Fortress first in the weighted candidate order. No biome, world-border or start admission check; no world read or write.";
const MAX_CHUNK: u32 = 1_874_998;

const CANDIDATE_OVERLAY_USAGE: &str = "Usage: morecore nether-fortress-plan --candidate-overlay <seed> <start-chunk-x> <start-chunk-z> <clip-chunk-x> <clip-chunk-z> --synthetic-ground <solid-at-or-below-y|unknown>";
const CANDIDATE_OVERLAY_SCOPE: &str = "Geometry and intent preview only; no biome/start admission or world reads/writes. The synthetic ground plane applies only to the clip at Y 0..127.";

const BIOME_OVERLAY_USAGE: &str = "Usage: morecore nether-fortress-plan --biome-checked-candidate-overlay <seed> <start-chunk-x> <start-chunk-z> <clip-chunk-x> <clip-chunk-z> --synthetic-ground <solid-at-or-below-y|unknown>";

const BIOME_FENCE_SHAPES_USAGE: &str = "Usage: morecore nether-fortress-plan --biome-checked-fence-shapes <seed> <start-chunk-x> <start-chunk-z> <clip-chunk-x> <clip-chunk-z> --synthetic-ground <solid-at-or-below-y>";

#[derive(Clone, Copy, Eq, PartialEq)]
enum CandidateOutput {
    Intents,
    BiomeIntents,
    BiomeFenceShapes,
}

fn run_candidate_overlay(args: &[OsString], mode: CandidateOutput) -> Result<String, String> {
    let usage = match mode {
        CandidateOutput::Intents => CANDIDATE_OVERLAY_USAGE,
        CandidateOutput::BiomeIntents => BIOME_OVERLAY_USAGE,
        CandidateOutput::BiomeFenceShapes => BIOME_FENCE_SHAPES_USAGE,
    };
    let [seed, start_x, start_z, clip_x, clip_z, ground, terrain] = args else {
        return Err(usage.to_owned());
    };
    if ground != "--synthetic-ground" {
        return Err(usage.to_owned());
    }
    let seed: i64 = seed
        .to_str()
        .and_then(|s| s.parse().ok())
        .ok_or("invalid signed 64-bit seed")?;
    let candidate = ChunkPos::new(diagnostic_coordinate(start_x)?, diagnostic_coordinate(start_z)?);
    let clip = ChunkPos::new(diagnostic_coordinate(clip_x)?, diagnostic_coordinate(clip_z)?);
    let solid_y = synthetic_overlay::parse_terrain(terrain, usage)?;
    let shapes_only = mode == CandidateOutput::BiomeFenceShapes;
    if shapes_only && solid_y.is_none() {
        return Err("typed fence shapes require known synthetic ground".to_owned());
    }
    let ground = |pos: [i32; 3]| solid_y.map(|level| pos[1] > level);
    let (mut out, result) = if mode != CandidateOutput::Intents {
        let (evidence, overlay) =
            fortress_biome_checked_candidate_chunk_overlay_intents(seed, candidate, clip, 0, 127, ground)
                .map_err(|why| match why {
                    FortressBiomeOverlayRefusal::UnresolvedBiomeRoute => {
                        "Fortress candidate overlay refused: no resolved default Nether biome route".to_owned()
                    }
                    FortressBiomeOverlayRefusal::BastionBiomeEligible => {
                        "Fortress candidate overlay refused: first-choice Bastion passed its biome gate".to_owned()
                    }
                    FortressBiomeOverlayRefusal::UnsupportedClip => {
                        "Fortress candidate overlay refused: no complete supported clip".to_owned()
                    }
                    FortressBiomeOverlayRefusal::UnknownTerrain { position: [x, y, z] } => {
                        format!("Fortress candidate overlay refused: unknown terrain; position={x},{y},{z}")
                    }
                    FortressBiomeOverlayRefusal::InClipEffect { piece_index, kind, position: [x, y, z] } => {
                        let effect = match kind {
                            FortressClipEffectKind::PendingChest => "pending-chest",
                            FortressClipEffectKind::EntranceLava => "entrance-lava",
                            FortressClipEffectKind::ThroneSpawner => "throne-spawner",
                        };
                        format!("Fortress candidate overlay refused: no complete supported clip; effect={effect}; piece-index={piece_index}; position={x},{y},{z}")
                    }
                })?;
        let mut header = String::from(if shapes_only {
            "scope\tsynthetic-dry-fence-shape-changes-only; default-nether-biome-checked; world-admission-not-checked\n"
        } else {
            "scope\tcandidate-geometry-and-synthetic-intents-only; default-nether-biome-checked; world-admission-not-checked\n"
        });
        if let Some(bastion) = evidence.rejected_bastion {
            writeln!(header, "biome-route\tfortress-after-bastion-biome-rejection").unwrap();
            writeln!(header, "rejected-bastion-biome\t{}", bastion.biome).unwrap();
        } else {
            writeln!(header, "biome-route\tfortress-first").unwrap();
        }
        writeln!(header, "fortress-biome\t{}", evidence.fortress.biome).unwrap();
        (header, overlay)
    } else {
        let overlay = fortress_candidate_chunk_overlay_intents(seed, candidate, clip, 0, 127, ground)
            .ok_or("Fortress candidate overlay refused: no complete supported clip")?;
        (
            String::from("scope\tcandidate-geometry-and-synthetic-intents-only; admission-not-checked\n"),
            overlay,
        )
    };
    write!(
        out,
        "seed\t{seed}\ncandidate\t{}\t{}\nchunk\t{}\t{}\npiece-count\t{}\nselected-indices",
        candidate.x, candidate.z, clip.x, clip.z, result.piece_count,
    )
    .unwrap();
    for index in result.selected_indices {
        write!(out, "\t{index}").unwrap();
    }
    out.push('\n');
    if shapes_only {
        let changes = fortress_dry_typed_fence_shape_changes(
            &result.intents,
            [clip.x * 16, clip.z * 16],
            0,
            127,
            |pos| {
                ground(pos).map(|air| {
                    if air {
                        StartBlock::Air
                    } else {
                        StartBlock::NetherBricks
                    }
                })
            },
        )
        .ok_or("Fortress fence shape preview refused: unsupported marked block or neighbor")?;
        writeln!(out, "shape-change-count\t{}", changes.len()).unwrap();
        out.push_str("index\tx\ty\tz\tbefore-nesw-bits\tafter-nesw-bits\n");
        for (index, change) in changes.into_iter().enumerate() {
            let [x, y, z] = change.pos;
            writeln!(
                out,
                "{index}\t{x}\t{y}\t{z}\t{}\t{}",
                change.before_nesw, change.after_nesw
            )
            .unwrap();
        }
    } else {
        synthetic_overlay::append_intents(&mut out, result.intents)?;
    }
    Ok(out)
}

fn diagnostic_coordinate(value: &OsString) -> Result<i32, String> {
    let parsed: i32 = value
        .to_str()
        .and_then(|s| s.parse().ok())
        .ok_or("invalid signed chunk coordinate")?;
    if parsed.unsigned_abs() > MAX_CHUNK {
        return Err("candidate coordinate outside diagnostic range".to_owned());
    }
    Ok(parsed)
}

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> Result<String, String> {
    let args: Vec<_> = args.take(9).collect();
    if args.len() == 1 && args[0] == "--help" {
        return Ok(format!(
            "{USAGE}\n{SCOPE}\n{}\n{}\n{}\n{CANDIDATE_OVERLAY_USAGE}\n{CANDIDATE_OVERLAY_SCOPE}\n{BIOME_OVERLAY_USAGE}\nUses vanilla 1.21.11 biome gates, including proven Bastion biome rejection. No saved-world, border, or custom-data admission.\n{BIOME_FENCE_SHAPES_USAGE}\nFence shapes only; known synthetic air/brick samples including across the clip seam. No updates are applied.\n",
            synthetic_overlay::OVERLAY_USAGE,
            synthetic_overlay::FENCED_USAGE,
            synthetic_overlay::OVERLAY_SCOPE
        ));
    }
    if args.first().is_some_and(|arg| arg == "--synthetic-overlay") {
        return synthetic_overlay::run(&args[1..], false);
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--synthetic-fenced-overlay")
    {
        return synthetic_overlay::run(&args[1..], true);
    }
    if args.first().is_some_and(|arg| arg == "--candidate-overlay") {
        return run_candidate_overlay(&args[1..], CandidateOutput::Intents);
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--biome-checked-candidate-overlay")
    {
        return run_candidate_overlay(&args[1..], CandidateOutput::BiomeIntents);
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--biome-checked-fence-shapes")
    {
        return run_candidate_overlay(&args[1..], CandidateOutput::BiomeFenceShapes);
    }
    let [seed, x, z] = args.as_slice() else {
        return Err(USAGE.to_owned());
    };
    let seed: i64 = seed
        .to_str()
        .and_then(|s| s.parse().ok())
        .ok_or("invalid signed 64-bit seed")?;
    let pos = ChunkPos::new(diagnostic_coordinate(x)?, diagnostic_coordinate(z)?);
    let order = nether_complex_attempt_order(seed, pos).ok_or("not a Nether-complex spacing candidate")?;
    if order.first != NetherComplexStructure::Fortress {
        return Err(
            "weighted candidate starts with Bastion; Fortress fallback requires a separate admission check"
                .to_owned(),
        );
    }
    let plan = nether_fortress_height_plan(seed, pos).ok_or("Fortress geometry plan refused")?;
    if [plan.min[0], plan.min[2], plan.max[0], plan.max[2]]
        .iter()
        .any(|v| v.unsigned_abs() >= 30_000_000)
    {
        return Err("Fortress geometry outside diagnostic range".to_owned());
    }
    let mut report = format!(
        "scope\tgeometry-only; admission-not-checked\nseed\t{seed}\ncandidate\t{}\t{}\nfirst-roll\t{}\nvertical-offset\t{}\npiece-count\t{}\n",
        pos.x,
        pos.z,
        order.first_roll,
        plan.offset_y,
        plan.queue.pieces.len() + 1
    );
    let [x0, y0, z0] = plan.min;
    let [x1, y1, z1] = plan.max;
    writeln!(report, "bounds\t{x0}\t{y0}\t{z0}\t{x1}\t{y1}\t{z1}").unwrap();
    report.push_str("index\tdepth\ttype\tfacing\tx-min\ty-min\tz-min\tx-max\ty-max\tz-max\n");

    let mut row = |index, depth, kind: &str, facing, min: [i32; 3], max: [i32; 3]| {
        let direction = match facing {
            FortressFacing::North => "north",
            FortressFacing::South => "south",
            FortressFacing::West => "west",
            FortressFacing::East => "east",
        };
        let [x0, y0, z0] = min;
        let [x1, y1, z1] = max;
        writeln!(
            report,
            "{index}\t{depth}\t{kind}\t{direction}\t{x0}\t{y0}\t{z0}\t{x1}\t{y1}\t{z1}"
        )
        .unwrap();
    };
    row(
        0,
        0,
        "fortress-start",
        plan.center.facing,
        plan.center.min,
        plan.center.max,
    );
    for (index, entry) in plan.queue.pieces.into_iter().enumerate() {
        let (kind, facing, min, max) = match entry.piece {
            FortressFirstExpansionPiece::Bridge { piece, .. } => {
                (piece.kind.name(), piece.facing, piece.min, piece.max)
            }
            FortressFirstExpansionPiece::Castle { piece, facing } => (
                piece
                    .kind
                    .map_or("minecraft:nebef", FortressCastlePieceKind::name),
                facing,
                piece.min,
                piece.max,
            ),
        };
        row(index + 1, entry.depth, kind, facing, min, max);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fortress_plan_reports_geometry_and_rejects_non_candidates() {
        let invoke = |line: &str| run(line.split(' ').map(OsString::from));
        let report = invoke("0 15 2").unwrap();
        assert!(report.contains("scope\tgeometry-only; admission-not-checked\n"));
        assert!(report.contains("piece-count\t129\n"));
        assert!(report.contains("bounds\t157\t48\t26\t356\t81\t154\n"));
        assert_eq!(report.lines().count(), 8 + 129);
        assert!(invoke("0 -27 -10").unwrap_err().contains("starts with Bastion"));
        assert!(invoke("--help").unwrap().contains("No biome"));
        assert!(invoke("0 0 0").unwrap_err().contains("spacing candidate"));
        assert!(invoke("0 2147483647 0").unwrap_err().contains("diagnostic range"));
        assert!(invoke("bad 0 0").unwrap_err().contains("seed"));
        assert!(invoke("0 15 2 extra").is_err());
    }
}

mod synthetic_overlay {
    use super::{OsString, Write};
    use morecore_world::worldgen_fortress_start_blocks::{
        FortressChunkIntent, StartBlock, fortress_simple_start_chunk_overlay,
        fortress_start_chunk_overlay_intents,
    };
    use morecore_world::worldgen_structure_candidates::{
        FortressBridgePiece,
        FortressBridgePieceKind::{Crossing, EndFiller, Room, Straight},
        FortressFacing::{self, East, North, South, West},
    };
    pub(super) const OVERLAY_USAGE: &str = "Usage: morecore nether-fortress-plan --synthetic-overlay <north|south|west|east> <forward|reverse> <solid-at-or-below-y|unknown>";
    pub(super) const FENCED_USAGE: &str = "Usage: morecore nether-fortress-plan --synthetic-fenced-overlay <north|south|west|east> <forward|reverse> <solid-at-or-below-y|unknown>";
    pub(super) const OVERLAY_SCOPE: &str = "Owned synthetic fixture, chunk 0,0 and Y 0..127. Ordered placement intents only; no world reads or writes.";

    pub(super) fn parse_terrain(terrain: &OsString, usage: &str) -> Result<Option<i32>, String> {
        Ok(match terrain.to_str() {
            Some("unknown") => None,
            Some(text) => Some(
                text.parse::<i32>()
                    .ok()
                    .filter(|y| (0..=127).contains(y))
                    .ok_or("synthetic solid Y must be in 0..127, or unknown")?,
            ),
            None => return Err(usage.to_owned()),
        })
    }

    pub(super) fn run(args: &[OsString], fenced: bool) -> Result<String, String> {
        let usage = if fenced { FENCED_USAGE } else { OVERLAY_USAGE };
        let [facing, order, terrain] = args else {
            return Err(usage.to_owned());
        };
        let (facing, opposite) = match facing.to_str() {
            Some("north") => (North, South),
            Some("south") => (South, North),
            Some("west") => (West, East),
            Some("east") => (East, West),
            _ => return Err(usage.to_owned()),
        };
        let reverse = match order.to_str() {
            Some("forward") => false,
            Some("reverse") => true,
            _ => return Err(usage.to_owned()),
        };
        let solid_y = parse_terrain(terrain, usage)?;

        if fenced {
            return fenced_report(facing, opposite, reverse, solid_y);
        }

        let piece = |kind, facing, min, max| FortressBridgePiece {
            kind,
            facing,
            min,
            max,
        };
        let mut pieces = [
            (piece(Crossing, South, [0, 128, 0], [18, 137, 18]), None),
            (piece(Crossing, facing, [0, 38, 0], [18, 47, 18]), None),
            (piece(EndFiller, South, [16, 46, 0], [20, 55, 7]), None),
            (
                piece(EndFiller, South, [7, 46, 0], [11, 55, 7]),
                Some(-1_155_099_828),
            ),
            (piece(Crossing, opposite, [0, 59, 0], [18, 68, 18]), None),
        ];
        if reverse {
            pieces.reverse();
        }
        let intents = fortress_simple_start_chunk_overlay(&pieces, [0, 0], 0, 127, |p| {
            solid_y.map(|level| p[1] > level)
        })
        .ok_or("synthetic Fortress overlay refused; no complete plan")?;
        let mut out = format!(
            "scope\tsynthetic-intents-only\nchunk\t0\t0\nwrite-count\t{}\nindex\tx\ty\tz\tblock\n",
            intents.len()
        );
        for (index, ([x, y, z], block)) in intents.into_iter().enumerate() {
            let block = match block {
                StartBlock::Air => "minecraft:air",
                StartBlock::NetherBricks => "minecraft:nether_bricks",
                _ => return Err("unsupported synthetic overlay block".to_owned()),
            };
            writeln!(out, "{index}\t{x}\t{y}\t{z}\t{block}").unwrap();
        }
        Ok(out)
    }

    fn fenced_report(
        facing: FortressFacing,
        opposite: FortressFacing,
        reverse: bool,
        solid_y: Option<i32>,
    ) -> Result<String, String> {
        let (x, z) = if matches!(facing, East | West) {
            (18, 4)
        } else {
            (4, 18)
        };
        let piece = |kind, facing, min, max| FortressBridgePiece {
            kind,
            facing,
            min,
            max,
        };
        let mut pieces = [
            (piece(Straight, facing, [0, 38, 0], [x, 47, z]), None),
            (piece(Straight, facing, [0, 43, 0], [x, 52, z]), None),
            (piece(Room, facing, [16, 54, 0], [22, 62, 6]), None),
            (piece(Room, opposite, [0, 59, 0], [6, 67, 6]), None),
        ];
        if reverse {
            pieces.reverse();
        }
        let intents = fortress_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |p| {
            solid_y.map(|level| p[1] > level)
        })
        .ok_or("synthetic Fortress overlay refused; no complete plan")?;
        let mut out = String::from("scope\tsynthetic-intents-only\nchunk\t0\t0\n");
        append_intents(&mut out, intents)?;
        Ok(out)
    }

    pub(super) fn append_intents(out: &mut String, intents: Vec<FortressChunkIntent>) -> Result<(), String> {
        writeln!(out, "event-count\t{}", intents.len()).unwrap();
        out.push_str("index\tx\ty\tz\tevent\tblock\tfence-nesw-bits\n");
        for (index, intent) in intents.into_iter().enumerate() {
            match intent {
                FortressChunkIntent::SetBlock {
                    pos: [x, y, z],
                    block,
                } => {
                    let (name, bits) = match block {
                        StartBlock::Air => ("minecraft:air", None),
                        StartBlock::NetherBricks => ("minecraft:nether_bricks", None),
                        StartBlock::DryFence(bits) => ("minecraft:nether_brick_fence", Some(bits)),
                        StartBlock::SoulSand => ("minecraft:soul_sand", None),
                        StartBlock::NetherWartAgeZero => ("minecraft:nether_wart[age=0]", None),
                        StartBlock::DryStraightStair(facing) => (
                            match facing {
                                North => {
                                    "minecraft:nether_brick_stairs[facing=north,half=bottom,shape=straight,waterlogged=false]"
                                }
                                East => {
                                    "minecraft:nether_brick_stairs[facing=east,half=bottom,shape=straight,waterlogged=false]"
                                }
                                South => {
                                    "minecraft:nether_brick_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]"
                                }
                                West => {
                                    "minecraft:nether_brick_stairs[facing=west,half=bottom,shape=straight,waterlogged=false]"
                                }
                            },
                            None,
                        ),
                        _ => return Err("unsupported synthetic overlay block".to_owned()),
                    };
                    if let Some(bits) = bits {
                        writeln!(out, "{index}\t{x}\t{y}\t{z}\tset-block\t{name}\t{bits}").unwrap();
                    } else {
                        writeln!(out, "{index}\t{x}\t{y}\t{z}\tset-block\t{name}\t-").unwrap();
                    }
                }
                FortressChunkIntent::MarkFenceShape { pos: [x, y, z] } => {
                    writeln!(out, "{index}\t{x}\t{y}\t{z}\tmark-fence-shape\t-\t-").unwrap();
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn typed_intent_tsv_preserves_stalk_room_soil_and_age_zero() {
            let mut out = String::new();
            append_intents(
                &mut out,
                vec![
                    FortressChunkIntent::SetBlock {
                        pos: [1, 2, 3],
                        block: StartBlock::SoulSand,
                    },
                    FortressChunkIntent::SetBlock {
                        pos: [1, 3, 3],
                        block: StartBlock::NetherWartAgeZero,
                    },
                ],
            )
            .unwrap();
            assert!(out.contains("0\t1\t2\t3\tset-block\tminecraft:soul_sand\t-\n"));
            assert!(out.contains("1\t1\t3\t3\tset-block\tminecraft:nether_wart[age=0]\t-\n"));
            assert!(!out.contains("shape") && !out.contains("tick"));
        }

        #[test]
        fn typed_intent_tsv_preserves_dry_straight_stair_state_without_shape_mark() {
            let mut out = String::new();
            append_intents(
                &mut out,
                vec![FortressChunkIntent::SetBlock {
                    pos: [1, 2, 3],
                    block: StartBlock::DryStraightStair(West),
                }],
            )
            .unwrap();
            assert!(out.contains("0\t1\t2\t3\tset-block\tminecraft:nether_brick_stairs[facing=west,half=bottom,shape=straight,waterlogged=false]\t-\n"));
            assert!(!out.contains("mark-fence-shape"));
        }

        #[test]
        fn synthetic_cli_matches_native_fixture_and_refuses_unknown() {
            let native = include_str!("../../../tools/datagen/nether-fortress-start-overlay-1.21.11.txt");
            assert_eq!(native.lines().count(), 16);
            let invoke = |line: &str| super::super::run(line.split_ascii_whitespace().map(OsString::from));
            for line in native.lines() {
                let f = line.split_whitespace().collect::<Vec<_>>();
                let order = if f[1] == "0" { "forward" } else { "reverse" };
                let args = format!("--synthetic-overlay {} {order}", f[0]);
                if f[3] == "unknown" {
                    assert!(invoke(&format!("{args} unknown")).is_err());
                    continue;
                }

                let result = invoke(&format!("{args} 32")).unwrap();
                let rows = result.lines().skip(4).collect::<Vec<_>>();
                assert_eq!(rows.len(), f[3].parse::<usize>().unwrap(), "{line}");
                assert!(result.contains(&format!("write-count\t{}\n", rows.len())));
                let mut hash = 0xcbf29ce484222325_u64;
                for (index, row) in rows.into_iter().enumerate() {
                    let col = row.split('\t').collect::<Vec<_>>();
                    assert_eq!(col[0].parse::<usize>().unwrap(), index);
                    let kind = match col[4] {
                        "minecraft:air" => 0,
                        "minecraft:nether_bricks" => 1,
                        _ => panic!("{row}"),
                    };
                    for word in [
                        col[1].parse::<i32>().unwrap(),
                        col[2].parse().unwrap(),
                        col[3].parse().unwrap(),
                        kind,
                    ] {
                        hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                    }
                }
                assert_eq!(hash, u64::from_str_radix(f[4], 16).unwrap(), "{line}");
            }

            for args in [
                "--synthetic-overlay",
                "--synthetic-overlay up forward 32",
                "--synthetic-overlay north sorted 32",
                "--synthetic-overlay north forward -1",
                "--synthetic-overlay north forward 128",
                "--synthetic-overlay north forward 32 extra",
            ] {
                assert!(invoke(args).is_err(), "{args}");
            }
            assert!(invoke("--help").unwrap().contains(OVERLAY_SCOPE));
        }
    }
}
