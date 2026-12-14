//! Explicit offline inspection or replay of the selected managed world's one pending marker.

use std::{ffi::OsString, path::PathBuf};

use morecore_server::game::{
    chest_disk_replay::replay_pending_chest_transfer,
    chest_journal_file::{pending_digest, read_pending},
    chest_journal_record::JournalRecord,
    chest_replay::ReplayError,
    persistent_level::OfflineWorldLease,
    world_disk::WorldDisk,
};
use morecore_types::Dimension;

pub(super) const HELP: &str = "Usage: morecore chest-recover --world <managed-dimension-root> --dimension <overworld|nether|end> [--apply]
Inspect the pending chest journal for a stopped, managed MoreCore world.
Without --apply, the participants and journal are not changed.
";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Help,
    Recover {
        root: PathBuf,
        dimension: Dimension,
        apply: bool,
    },
}

pub(super) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, &'static str> {
    let mut args = args.into_iter().peekable();
    if args.peek().is_some_and(|arg| arg == "--help" || arg == "-h") {
        args.next();
        return if args.next().is_none() {
            Ok(Command::Help)
        } else {
            Err("--help must be used alone.")
        };
    }

    let mut root = None;
    let mut dimension = None;
    let mut apply = false;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--world") if root.is_none() => {
                let value = args.next().ok_or("Missing --world value.")?;
                if value.is_empty() || value.as_encoded_bytes().first() == Some(&b'-') {
                    return Err("Missing or invalid --world value.");
                }
                root = Some(PathBuf::from(value));
            }
            Some("--dimension") if dimension.is_none() => {
                dimension = Some(match args.next().as_deref().and_then(std::ffi::OsStr::to_str) {
                    Some("overworld") => Dimension::Overworld,
                    Some("nether") => Dimension::Nether,
                    Some("end") => Dimension::End,
                    _ => return Err("--dimension must be overworld, nether, or end."),
                });
            }
            Some("--apply") if !apply => apply = true,
            Some("--world" | "--dimension" | "--apply") => return Err("Duplicate option."),
            _ => return Err("Unknown chest-recover option."),
        }
    }
    Ok(Command::Recover {
        root: root.ok_or("Missing required --world option.")?,
        dimension: dimension.ok_or("Missing required --dimension option.")?,
        apply,
    })
}

pub(super) fn run(command: Command) -> Result<String, String> {
    let Command::Recover {
        root,
        dimension,
        apply,
    } = command
    else {
        return Ok(HELP.to_owned());
    };

    let lease = OfflineWorldLease::acquire(&root, dimension)
        .map_err(|error| format!("cannot acquire the offline world lease: {error}"))?;
    let Some(bytes) = read_pending(lease.root())
        .map_err(|error| format!("cannot read the pending chest journal: {error}"))?
    else {
        return Ok("No pending chest transfer.\n".to_owned());
    };
    let record =
        JournalRecord::decode(&bytes).map_err(|error| format!("invalid pending chest journal: {error}"))?;
    if record.dimension != lease.dimension() {
        return Err("the pending chest journal targets another dimension".to_owned());
    }
    if !apply {
        let dim = match record.dimension {
            Dimension::Overworld => "overworld",
            Dimension::Nether => "nether",
            Dimension::End => "end",
        };
        let pos = record.pos;
        return Ok(format!(
            "Pending chest transfer: {dim} at {} {} {}.\nParticipant files were not checked.\n",
            pos.x, pos.y, pos.z
        ));
    }

    let expected_marker = pending_digest(&bytes);
    drop(record);
    drop(bytes);
    // Plains is a decoder fallback only; saved biome palettes retain their
    // canonical data and the participant reconstructs the exact proposed bytes.
    let default_biome =
        morecore_data::biome_by_name("plains").ok_or("the canonical plains biome is missing")?;
    let mut world = WorldDisk::open_in_dimension(lease.root(), lease.dimension())
        .map_err(|error| format!("cannot open the managed dimension: {error}"))?;
    under_verified_offline_lease(&lease, || {
        replay_pending_chest_transfer(&mut world, expected_marker, default_biome).map_err(|error| match error
        {
            ReplayError::Backend(error) => error.to_string(),
            ReplayError::Conflict => "participant revisions conflict; recovery refused".to_owned(),
            ReplayError::UnexpectedProgress(_) => {
                "participant update did not match the journal; recovery stopped".to_owned()
            }
        })
    })?;
    Ok("Chest transfer recovery completed.\n".to_owned())
}

/// Keep the final offline lease check adjacent to the call entering replay.
fn under_verified_offline_lease<T>(
    lease: &OfflineWorldLease,
    action: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    lease
        .verify()
        .map_err(|error| format!("offline world lease lost before chest recovery: {error}"))?;
    action()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(args: &[&str]) -> Result<Command, &'static str> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn inspect_is_default_and_apply_requires_explicit_flag() {
        assert_eq!(
            parse_str(&["--world", "world", "--dimension", "overworld"]),
            Ok(Command::Recover {
                root: PathBuf::from("world"),
                dimension: Dimension::Overworld,
                apply: false,
            })
        );
        assert_eq!(
            parse_str(&[
                "--apply",
                "--dimension",
                "nether",
                "--world",
                "/tmp/managed Nether"
            ]),
            Ok(Command::Recover {
                root: PathBuf::from("/tmp/managed Nether"),
                dimension: Dimension::Nether,
                apply: true,
            })
        );
        assert!(parse_str(&["--world", "world", "--dimension", "end"]).is_ok());
        assert_eq!(parse_str(&["--help"]), Ok(Command::Help));
        assert_eq!(parse_str(&["-h"]), Ok(Command::Help));
    }

    #[test]
    fn rejects_missing_duplicate_unknown_or_override_flags() {
        let valid = ["--world", "world", "--dimension", "end"];
        for extra in [
            ["--world", "other"],
            ["--dimension", "overworld"],
            ["--record", "file"],
        ] {
            assert!(parse_str(&[valid.as_slice(), &extra].concat()).is_err());
        }
        for extra in [
            &["--apply", "--apply"][..],
            &["--force"][..],
            &["--unlock"][..],
            &["--help"][..],
            &["--"][..],
            &["stray"][..],
        ] {
            assert!(parse_str(&[valid.as_slice(), extra].concat()).is_err());
        }
        for args in [
            &[][..],
            &["--world"][..],
            &["--world", "", "--dimension", "end"][..],
            &["--world", "--apply", "--dimension", "end"][..],
            &["--world", "world"][..],
            &["--world", "world", "--dimension", "minecraft:the_end"][..],
            &["--help", "--apply"][..],
        ] {
            assert!(parse_str(args).is_err());
        }
    }
}
