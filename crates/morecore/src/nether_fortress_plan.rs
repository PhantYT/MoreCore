use std::{ffi::OsString, fmt::Write};

use morecore_types::ChunkPos;
use morecore_world::worldgen_structure_candidates::{
    FortressCastlePieceKind, FortressFacing, FortressFirstExpansionPiece, NetherComplexStructure,
    nether_complex_attempt_order, nether_fortress_height_plan,
};

const USAGE: &str = "Usage: morecore nether-fortress-plan <seed> <candidate-chunk-x> <candidate-chunk-z>";
const SCOPE: &str = "Java 1.21.11 geometry only. Requires Fortress first in the weighted candidate order. No biome, world-border or start admission check; no world read or write.";
const MAX_CHUNK: u32 = 1_874_998;

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> Result<String, String> {
    let args: Vec<_> = args.take(4).collect();
    if args.len() == 1 && args[0] == "--help" {
        return Ok(format!("{USAGE}\n{SCOPE}\n"));
    }
    let [seed, x, z] = args.as_slice() else {
        return Err(USAGE.to_owned());
    };
    let seed: i64 = seed
        .to_str()
        .and_then(|s| s.parse().ok())
        .ok_or("invalid signed 64-bit seed")?;
    let coordinate = |value: &OsString| -> Result<i32, String> {
        let parsed: i32 = value
            .to_str()
            .and_then(|s| s.parse().ok())
            .ok_or("invalid signed chunk coordinate")?;
        if parsed.unsigned_abs() > MAX_CHUNK {
            return Err("candidate coordinate outside diagnostic range".to_owned());
        }
        Ok(parsed)
    };
    let pos = ChunkPos::new(coordinate(x)?, coordinate(z)?);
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
