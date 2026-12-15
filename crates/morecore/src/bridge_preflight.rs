//! Combines strict local JDK layout validation and descriptor-only planning.
//! The caller supplies both inputs. No JAVA_HOME, network, JVM or plugin load.
use std::{ffi::OsString, path::Path};

const USAGE: &str = "Usage: morecore bridge-preflight [--paper | --paper-checked | --paper-lifecycle | --bukkit-checked] <trusted-jdk-25> <descriptor-export> [<descriptor-export> ...]";

pub(crate) fn run(mut args: impl Iterator<Item = OsString>) -> Result<String, String> {
    let home = args.next().ok_or(USAGE)?;
    if home == "--help" && args.next().is_none() {
        return Ok(format!(
            "{USAGE}\nOffline diagnostics only; live Java support is not enabled.\n"
        ));
    }
    let paper = home == "--paper";
    let checked = home == "--paper-checked";
    let bukkit_checked = home == "--bukkit-checked";
    let lifecycle = home == "--paper-lifecycle";
    let home = if paper || checked || bukkit_checked || lifecycle {
        args.next().ok_or(USAGE)?
    } else {
        home
    };
    if home.as_encoded_bytes().starts_with(b"--") {
        return Err(USAGE.into());
    }
    let inputs: Vec<_> = args.take(crate::plugin_plan::MAX_INPUTS + 1).collect();
    if inputs.is_empty()
        || inputs.len() > crate::plugin_plan::MAX_INPUTS
        || inputs.iter().any(|a| a.as_encoded_bytes().starts_with(b"--"))
    {
        return Err(USAGE.into());
    }
    inspect(
        Path::new(&home),
        inputs,
        paper,
        checked,
        bukkit_checked,
        lifecycle,
    )
}

fn inspect(
    home: &Path,
    exports: Vec<OsString>,
    paper: bool,
    checked: bool,
    bukkit_checked: bool,
    lifecycle: bool,
) -> Result<String, String> {
    let jdk = crate::bridge_doctor::inspect(home).map_err(|why| format!("JDK layout refused: {why}"))?;
    let args = ["--target-api", "1.21.11"]
        .into_iter()
        .map(OsString::from)
        .chain(exports);
    let order = if bukkit_checked {
        crate::plugin_plan::run_checked(args)?
    } else if lifecycle {
        crate::paper_plan::run_lifecycle(args)?
    } else if checked {
        crate::paper_plan::run_checked(args)?
    } else if paper {
        crate::paper_plan::run(args)?
    } else {
        crate::plugin_plan::run(args)?
    };
    Ok(format!(
        "Bridge preparation only: runtime not enabled.\n{jdk}{order}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preflight_requires_explicit_jdk_and_bounded_plain_export_paths() {
        let run = |values: &[&str]| run(values.iter().copied().map(OsString::from));
        assert!(run(&[]).unwrap_err().contains("Usage:"));
        for args in [
            &["--paper"][..],
            &["--paper", "--paper", "report.txt"],
            &["jdk", "--paper", "report.txt"],
        ] {
            assert!(run(args).unwrap_err().contains("Usage:"));
        }

        assert!(
            run(&["--help"])
                .unwrap()
                .contains("live Java support is not enabled")
        );
        assert!(
            run(&["/not-a-trusted-jdk", "ordinary.txt"])
                .unwrap_err()
                .contains("JDK layout refused")
        );
        assert!(
            run(&["/not-a-trusted-jdk", "--dot"])
                .unwrap_err()
                .contains("Usage:")
        );
    }
}
