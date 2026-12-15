//! Offline command adapter for the separate Paper descriptor inspector's report.

use std::ffi::OsString;
use std::path::Path;

use morecore_server::paper_preflight::{
    PaperDependency, PaperOrder, PaperPhase, PaperPlugin, PaperPreflight, plan_paper_plugins,
};

use crate::plugin_plan::{MAX_EXPORT, MAX_INPUTS, class_ok, name_ok, numeric_api, read_export, versions_ok};

const HEADER: [&str; 8] = [
    "format",
    "legacy-descriptor-present",
    "name",
    "main",
    "version",
    "api-version",
    "bootstrapper",
    "loader",
];
pub const USAGE: &str = "Usage: morecore paper-plan [--dot | --explain] [--target-api <major.minor[.patch]>] <paper-report> [<paper-report> ...]";

struct CheckedEntry<'a> {
    role: &'static str,
    class: &'a str,
    major: u16,
    minor: u16,
    variant: Option<u16>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EnablePhase {
    Startup,
    Postworld,
}

struct PaperExport<'a> {
    identity: &'a str,
    enable_phase: Option<EnablePhase>,
    checked_entries: Vec<CheckedEntry<'a>>,
    api: &'a str,
    bootstrapper: bool,
    bootstrap: Vec<PaperDependency<'a>>,
    server: Vec<PaperDependency<'a>>,
}

impl<'a> PaperExport<'a> {
    fn metadata(&'a self) -> PaperPlugin<'a> {
        PaperPlugin {
            name: self.identity,
            declares_bootstrapper: self.bootstrapper,
            bootstrap: &self.bootstrap,
            server: &self.server,
        }
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn parse_dependency(line: &str) -> Result<(PaperPhase, PaperDependency<'_>), &'static str> {
    let (key, value) = line.split_once('=').ok_or("missing dependency field")?;
    let phase = match key {
        "dependency.bootstrap" => PaperPhase::Bootstrap,
        "dependency.server" => PaperPhase::Server,
        _ => return Err("unsupported dependency phase"),
    };
    let mut fields = value.split(',');
    let name = fields
        .next()
        .filter(|s| name_ok(s))
        .ok_or("invalid dependency identity")?;
    let order = match fields.next() {
        Some("load:BEFORE") => PaperOrder::Before,
        Some("load:AFTER") => PaperOrder::After,
        Some("load:OMIT") => PaperOrder::Omit,
        Some("load:UNSPECIFIED") => PaperOrder::Unspecified,
        _ => return Err("invalid Paper order"),
    };
    let literal =
        |field: Option<&str>, prefix| field.and_then(|s| s.strip_prefix(prefix)).and_then(parse_bool);
    let required = literal(fields.next(), "required:").ok_or("invalid required flag")?;
    let join_classpath = literal(fields.next(), "join-classpath:").ok_or("invalid join-classpath flag")?;
    if fields.next().is_some() {
        return Err("unexpected dependency suffix");
    }
    Ok((
        phase,
        PaperDependency {
            name,
            order,
            required,
            join_classpath,
        },
    ))
}

fn parse_for(text: &str, checked: bool, lifecycle: bool) -> Result<PaperExport<'_>, &'static str> {
    if !text.ends_with('\n') || text.len() as u64 > MAX_EXPORT {
        return Err("incomplete or oversized report");
    }
    let windows = text.ends_with("\r\n");
    if text
        .split_inclusive('\n')
        .any(|line| line.ends_with("\r\n") != windows)
    {
        return Err("mixed line endings");
    }
    let mut lines = text.lines();
    let mut values = [""; 8];
    for (out, expected) in values.iter_mut().zip(HEADER) {
        let (key, value) = lines
            .next()
            .and_then(|l| l.split_once('='))
            .ok_or("missing report field")?;
        if key != expected {
            return Err("unexpected header field or order");
        }
        *out = value;
    }
    let [format, dual, identity, main, version, api, bootstrapper, loader] = values;
    let expected_format = if lifecycle {
        "paper-lifecycle-report-v1"
    } else if checked {
        "paper-checked-report"
    } else {
        "paper-report"
    };
    if format != expected_format || dual != "false" {
        return Err("expected a pure Paper report without a legacy descriptor");
    }
    if !name_ok(identity)
        || !class_ok(main)
        || !versions_ok(version, api)
        || api == "LEGACY"
        || ![bootstrapper, loader]
            .into_iter()
            .all(|c| c.is_empty() || class_ok(c))
    {
        return Err("invalid Paper identity, class or version");
    }
    let enable_phase = if lifecycle {
        Some(match lines.next() {
            Some("enable-phase=STARTUP") => EnablePhase::Startup,
            Some("enable-phase=POSTWORLD") => EnablePhase::Postworld,
            _ => return Err("invalid or missing Paper enable phase"),
        })
    } else {
        None
    };
    let mut checked_entries = Vec::new();
    if checked {
        if lines.next() != Some("checked-target-java=25") {
            return Err("expected a Java 25 checked report");
        }
        for (role, class) in [("main", main), ("bootstrapper", bootstrapper), ("loader", loader)] {
            if class.is_empty() {
                continue;
            }
            let (key, value) = lines
                .next()
                .and_then(|line| line.split_once('='))
                .ok_or("missing checked role")?;
            let mut fields = value.split(',');
            let class_ok = fields.next() == Some(class);
            let number = |field: Option<&str>, prefix| -> Option<u16> {
                let n = field?.strip_prefix(prefix)?;
                if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                n.parse().ok()
            };
            let major = number(fields.next(), "major:")
                .filter(|n| (45..=69).contains(n))
                .ok_or("invalid checked Java major")?;
            let minor = number(fields.next(), "minor:")
                .filter(|n| *n != u16::MAX && (major < 56 || *n == 0))
                .ok_or("invalid checked Java minor")?;
            // Initial checked exports are base-only and omitted this field.
            let variant = match fields.next() {
                None | Some("entry-version:base") => None,
                field => Some(
                    number(field, "entry-version:")
                        .filter(|n| (9..=25).contains(n))
                        .ok_or("invalid checked entry version")?,
                ),
            };
            if key.strip_prefix("checked.") != Some(role) || !class_ok || fields.next().is_some() {
                return Err("invalid checked role or class");
            }
            checked_entries.push(CheckedEntry {
                role,
                class,
                major,
                minor,
                variant,
            });
        }
    }
    let mut report = PaperExport {
        identity,
        enable_phase,
        checked_entries,
        api,
        bootstrapper: !bootstrapper.is_empty(),
        bootstrap: Vec::new(),
        server: Vec::new(),
    };
    for line in lines {
        let (phase, dependency) = parse_dependency(line)?;
        let phase = match phase {
            PaperPhase::Bootstrap => &mut report.bootstrap,
            PaperPhase::Server => &mut report.server,
        };
        if phase.len() == 32 {
            return Err("too many dependencies in one phase");
        }
        phase.push(dependency);
    }
    Ok(report)
}

fn graphviz(plan: &PaperPreflight<'_>) -> String {
    let mut out = String::from("digraph paper_order {\n  rankdir=LR;\n");
    for (phase, names) in [
        (PaperPhase::Bootstrap, &plan.bootstrap),
        (PaperPhase::Server, &plan.server),
    ] {
        out.push_str(&format!(
            "  subgraph cluster_{phase:?} {{\n    label=\"{phase:?}\";\n"
        ));
        for name in names {
            // Phase-qualified IDs keep two independent instances of the same plugin apart.
            out.push_str(&format!("    \"{phase:?}:{name}\" [label=\"{name}\"];\n"));
        }
        out.push_str("  }\n");
    }
    for edge in &plan.ordering {
        let (phase, before, after, owner) = (edge.phase, edge.before, edge.after, edge.owner);
        let kind = if edge.required { "required" } else { "optional" };
        out.push_str(&format!(
            "  \"{phase:?}:{before}\" -> \"{phase:?}:{after}\" [label=\"{kind}: {owner}\"];\n"
        ));
    }
    out.push_str("}\n");
    out
}

pub fn run(args: impl Iterator<Item = OsString>) -> Result<String, String> {
    run_for(args, false, false)
}

pub(crate) fn run_checked(args: impl Iterator<Item = OsString>) -> Result<String, String> {
    run_for(args, true, false)
}

pub(crate) fn run_lifecycle(args: impl Iterator<Item = OsString>) -> Result<String, String> {
    run_for(args, true, true)
}

fn run_for(args: impl Iterator<Item = OsString>, checked: bool, lifecycle: bool) -> Result<String, String> {
    let mut args = args.peekable();
    let mut explain = false;
    let mut dot = false;
    let mut target_api = None;
    loop {
        if args.next_if(|arg| arg == "--explain").is_some() {
            if explain {
                return Err(USAGE.to_owned());
            }
            explain = true;
        } else if args.next_if(|arg| arg == "--dot").is_some() {
            if dot {
                return Err(USAGE.to_owned());
            }
            dot = true;
        } else if args.next_if(|arg| arg == "--target-api").is_some() {
            if target_api.is_some() {
                return Err(USAGE.to_owned());
            }
            let target = args
                .next()
                .and_then(|s| s.into_string().ok())
                .ok_or_else(|| USAGE.to_owned())?;
            let number =
                numeric_api(&target).ok_or("Target API must be a numeric major.minor[.patch] version")?;
            target_api = Some((number, target));
        } else {
            break;
        }
    }
    let paths: Vec<_> = args.take(MAX_INPUTS + 1).collect();
    if paths.is_empty() || paths.len() > MAX_INPUTS || dot && explain {
        return Err(USAGE.to_owned());
    }
    let mut pages = Vec::with_capacity(paths.len());
    for (i, path) in paths.iter().enumerate() {
        pages.push(read_export(Path::new(path)).map_err(|e| format!("Paper report {}: {e}", i + 1))?);
    }
    let reports = pages
        .iter()
        .enumerate()
        .map(|(i, s)| parse_for(s, checked, lifecycle).map_err(|e| format!("Paper report {}: {e}", i + 1)))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some((number, target)) = target_api {
        if let Some(plugin) = reports
            .iter()
            .find(|p| numeric_api(p.api).is_some_and(|api| api > number))
        {
            return Err(format!(
                "Paper plugin {} declares API {}, newer than target API {target}",
                plugin.identity, plugin.api
            ));
        }
    }
    let metadata: Vec<_> = reports.iter().map(PaperExport::metadata).collect();
    let plan = plan_paper_plugins(&metadata).map_err(|e| format!("Paper plan refused: {e:?}"))?;
    if dot {
        return Ok(graphviz(&plan));
    }
    let mut out = String::new();
    if checked {
        out.push_str("Checked Paper entrypoints (reported headers; Java 25):\n");
        let mut plugins: Vec<_> = reports.iter().collect();
        plugins.sort_unstable_by_key(|p| p.identity);
        for plugin in plugins {
            for entry in &plugin.checked_entries {
                let member = format!("{}.class", entry.class.replace('.', "/"));
                let member = if let Some(v) = entry.variant {
                    format!("META-INF/versions/{v}/{member}")
                } else {
                    member
                };
                out.push_str(&format!(
                    "{} {} {} -> {} (major {}, minor {})\n",
                    plugin.identity, entry.role, entry.class, member, entry.major, entry.minor
                ));
            }
        }
    }
    out.push_str("Offline Paper order (metadata only; no plugins loaded):\nBootstrap:\n");
    for name in plan.bootstrap {
        out.push_str(&format!("{name}\n"));
    }
    out.push_str("Server:\n");
    for name in &plan.server {
        out.push_str(&format!("{name}\n"));
    }
    if lifecycle {
        let phase_of = |name| {
            reports
                .iter()
                .find(|p| p.identity == name)
                .and_then(|p| p.enable_phase)
        };
        out.push_str("Enable phases (offline prediction only):\n");
        for (phase, title) in [
            (EnablePhase::Startup, "STARTUP"),
            (EnablePhase::Postworld, "POSTWORLD"),
        ] {
            out.push_str(&format!("{title}:\n"));
            for &name in &plan.server {
                if phase_of(name) == Some(phase) {
                    out.push_str(&format!("{name}\n"));
                }
            }
        }
        for edge in plan
            .ordering
            .iter()
            .filter(|edge| edge.phase == PaperPhase::Server)
        {
            if phase_of(edge.before) == Some(EnablePhase::Postworld)
                && phase_of(edge.after) == Some(EnablePhase::Startup)
            {
                out.push_str(&format!(
                    "Construction edge is not an enable guarantee: {} (POSTWORLD) -> {} (STARTUP)\n",
                    edge.before, edge.after
                ));
            }
        }
    }
    for (phase, owner, target) in plan.absent_optional {
        out.push_str(&format!(
            "Optional dependency absent ({phase:?}): {owner} -> {target}\n"
        ));
    }
    // Preserve each declared join flag without claiming a classloader was configured.
    let mut declared: Vec<_> = reports
        .iter()
        .flat_map(|p| {
            p.bootstrap
                .iter()
                .map(|d| (PaperPhase::Bootstrap, p.identity, d.name, d.join_classpath))
                .chain(
                    p.server
                        .iter()
                        .map(|d| (PaperPhase::Server, p.identity, d.name, d.join_classpath)),
                )
        })
        .collect();
    declared.sort_unstable();
    for (phase, owner, target, join) in declared {
        out.push_str(&format!(
            "Declared classpath ({phase:?}): {owner} -> {target} = {join}\n"
        ));
    }
    if explain {
        for edge in plan.ordering {
            out.push_str(&format!(
                "Ordering constraint ({:?}): {} -> {} (declared by {} for {}, required: {})\n",
                edge.phase, edge.before, edge.after, edge.owner, edge.dependency, edge.required
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const PAPER: &str = "format=paper-report\nlegacy-descriptor-present=false\nname=Test\nmain=org.example.Main\nversion=1.00\napi-version=1.21\nbootstrapper=org.example.Init\nloader=\ndependency.bootstrap=Other,load:BEFORE,required:true,join-classpath:false\n";

    #[test]
    fn report_accepts_exact_phase_fields_and_crlf() {
        let parsed = parse_for(PAPER, false, false).unwrap();
        assert!(parsed.bootstrapper);
        assert!(parsed.server.is_empty());
        assert_eq!(parsed.bootstrap[0].name, "Other");
        assert_eq!(parsed.bootstrap[0].order, PaperOrder::Before);
        assert!(parsed.bootstrap[0].required && !parsed.bootstrap[0].join_classpath);
        assert!(parse_for(&PAPER.replace('\n', "\r\n"), false, false).is_ok());
    }

    #[test]
    fn refuses_legacy_mixed_or_malformed_receipts() {
        for raw in [
            PAPER.trim_end().to_owned(),
            format!("{PAPER}\n"),
            PAPER.replace("present=false", "present=true"),
            PAPER.replace("format=paper-report", "name=Legacy"),
            PAPER.replace("load:BEFORE", "load:STARTUP"),
            PAPER.replace("required:true", "required:yes"),
            PAPER.replace("join-classpath:false", "join-classpath:FALSE"),
            PAPER.replace("api-version=1.21", "api-version=LEGACY"),
            PAPER.replace("org.example.Init", "Unqualified"),
            PAPER.replace("dependency.bootstrap", "dependency.startup"),
            PAPER.replacen('\n', "\r\n", 1),
        ] {
            assert!(parse_for(&raw, false, false).is_err(), "{raw:?}");
        }
    }
}
