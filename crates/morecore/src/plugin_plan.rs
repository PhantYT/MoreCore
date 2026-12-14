//! Offline command adapter for the strict descriptor inspector's versioned seven-line text export and optional trailing metadata.
//! Files contain only metadata, grant no permissions and are never interpreted as plugin code.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::Path;

use morecore_server::plugin_preflight::{
    PluginMetadata, PluginPhase, PluginPreflight, fixed_library_coordinate, plan_plugins,
};

pub(super) const MAX_EXPORT: u64 = 16384;
pub(super) const MAX_INPUTS: usize = 256;
const KEYS: [&str; 7] = [
    "name",
    "main",
    "version",
    "api-version",
    "depend",
    "softdepend",
    "loadbefore",
];
pub const USAGE: &str = "Usage: morecore plugin-plan [--dot | [--explain] [--library-versions]] [--target-api <major.minor[.patch]>] <descriptor-export> [<descriptor-export> ...]";

struct Export<'a> {
    identity: &'a str,
    api: &'a str,
    hard: Vec<&'a str>,
    soft: Vec<&'a str>,
    before: Vec<&'a str>,
    aliases: Vec<&'a str>,
    phase: PluginPhase,
    libraries: Vec<&'a str>,
}

impl<'a> Export<'a> {
    fn metadata(&'a self) -> PluginMetadata<'a> {
        PluginMetadata {
            name: self.identity,
            depend: &self.hard,
            softdepend: &self.soft,
            loadbefore: &self.before,
            provides: &self.aliases,
            phase: self.phase,
            libraries: &self.libraries,
            ..PluginMetadata::default()
        }
    }
}

pub(super) fn name_ok(s: &str) -> bool {
    let Some(first) = s.as_bytes().first() else {
        return false;
    };
    s.len() <= 64
        && (first.is_ascii_alphanumeric() || *first == b'_')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub(super) fn class_ok(s: &str) -> bool {
    s.len() <= 256
        && s.contains('.')
        && s.split('.').all(|segment| {
            segment
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'$'))
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
        })
}

pub(super) fn numeric_api(value: &str) -> Option<[u16; 3]> {
    fn number(part: &str) -> Option<u16> {
        if (1..=3).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    }
    let mut parts = value.split('.');
    let major = number(parts.next()?)?;
    let minor = number(parts.next()?)?;
    let patch = match parts.next() {
        Some(part) => number(part)?,
        None => 0,
    };
    parts.next().is_none().then_some([major, minor, patch])
}

pub(super) fn versions_ok(version: &str, api: &str) -> bool {
    version.len() <= 64
        && version.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+'))
        && (api == "LEGACY" || numeric_api(api).is_some())
}

fn dependencies(value: &str) -> Result<Vec<&str>, &'static str> {
    if value.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen = BTreeSet::new();
    let mut names = Vec::new();
    for n in value.split(',') {
        if names.len() == 32 || !name_ok(n) || !seen.insert(n.to_ascii_lowercase()) {
            return Err("invalid or duplicate dependency");
        }
        names.push(n);
    }
    Ok(names)
}

fn parse(text: &str) -> Result<Export<'_>, &'static str> {
    if !text.ends_with('\n') || text.len() as u64 > MAX_EXPORT {
        return Err("incomplete or oversized export");
    }
    let windows = text.ends_with("\r\n");
    if text
        .split_inclusive('\n')
        .any(|line| line.ends_with("\r\n") != windows)
    {
        return Err("mixed line endings");
    }
    let mut lines = text.lines();
    let mut values = [""; 7];
    for (out, expected) in values.iter_mut().zip(KEYS) {
        let (key, value) = lines
            .next()
            .and_then(|l| l.split_once('='))
            .ok_or("missing field")?;
        if key != expected {
            return Err("unexpected field or order");
        }
        *out = value;
    }
    let mut next = lines.next();
    let aliases = match next.and_then(|line| line.strip_prefix("provides=")) {
        Some(value) => {
            next = lines.next();
            dependencies(value)?
        }
        None => Vec::new(),
    };
    let phase = match next {
        None => PluginPhase::PostWorld,
        Some("load=POSTWORLD") | Some("load=STARTUP") => {
            let phase = if next == Some("load=STARTUP") {
                PluginPhase::Startup
            } else {
                PluginPhase::PostWorld
            };
            next = lines.next();
            phase
        }
        Some(value) if value.starts_with("libraries=") => PluginPhase::PostWorld,
        _ => return Err("unsupported load phase or trailing field"),
    };
    let libraries = match next {
        None => Vec::new(),
        Some(value) => {
            let csv = value
                .strip_prefix("libraries=")
                .ok_or("unsupported trailing field")?;
            if csv.is_empty() {
                Vec::new()
            } else {
                let libraries: Vec<_> = csv.split(',').take(33).collect();
                if libraries.len() > 32 || libraries.iter().any(|v| fixed_library_coordinate(v).is_none()) {
                    return Err("invalid or oversized fixed library list");
                }
                libraries
            }
        }
    };
    if lines.next().is_some() {
        return Err("unexpected trailing data");
    }
    let [identity, main, version, api, hard, soft, before] = values;
    if !name_ok(identity) || !class_ok(main) || !versions_ok(version, api) {
        return Err("invalid identity, class or version");
    }
    Ok(Export {
        identity,
        api,
        hard: dependencies(hard)?,
        soft: dependencies(soft)?,
        before: dependencies(before)?,
        aliases,
        phase,
        libraries,
    })
}

fn parse_checked(text: &str) -> Result<Export<'_>, &'static str> {
    let line_ending = if text.ends_with("\r\n") { "\r\n" } else { "\n" };
    let mut parts = text.splitn(4, line_ending);
    if parts.next() != Some("format=bukkit-checked-report") || parts.next() != Some("checked-target-java=25")
    {
        return Err("expected a Java 25 checked Bukkit report");
    }
    let mut entry = parts
        .next()
        .and_then(|line| line.strip_prefix("checked.main="))
        .ok_or("missing checked Bukkit main")?
        .split(',');
    let body = parts.next().ok_or("missing Bukkit descriptor")?;
    let main = body.lines().nth(1).and_then(|line| line.strip_prefix("main="));
    let cls = entry.next();
    if cls.is_none() || cls != main {
        return Err("checked Bukkit main does not match descriptor");
    }
    let number = |field: Option<&str>, prefix| -> Option<u16> {
        let n = field?.strip_prefix(prefix)?;
        (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .then(|| n.parse().ok())
            .flatten()
    };
    let major = number(entry.next(), "major:")
        .filter(|n| (45..=69).contains(n))
        .ok_or("invalid checked Java major")?;
    let minor_ok = number(entry.next(), "minor:").is_some_and(|n| n != u16::MAX && (major < 56 || n == 0));
    let variant_ok = match entry.next() {
        Some("entry-version:base") => true,
        field => number(field, "entry-version:").is_some_and(|n| (9..=25).contains(&n)),
    };
    if !minor_ok || !variant_ok || entry.next().is_some() {
        return Err("invalid checked Bukkit minor or entry version");
    }
    parse(body)
}

pub(super) fn read_export(path: &Path) -> Result<String, &'static str> {
    let meta = fs::symlink_metadata(path).map_err(|_| "cannot inspect the supplied file")?;
    if !meta.is_file() || meta.len() > MAX_EXPORT {
        return Err("expected a bounded ordinary file, not a symlink");
    }
    let file = fs::File::open(path).map_err(|_| "cannot open the supplied file")?;
    let actual = file.metadata().map_err(|_| "cannot inspect the opened file")?;
    if !actual.is_file() || actual.len() > MAX_EXPORT {
        return Err("expected a bounded ordinary file");
    }
    let mut text = String::new();
    file.take(MAX_EXPORT + 1)
        .read_to_string(&mut text)
        .map_err(|_| "unreadable UTF-8 export")?;
    if text.len() as u64 > MAX_EXPORT {
        return Err("oversized export");
    }
    Ok(text)
}

fn append_library_version_differences(out: &mut String, declarations: &[(&str, &str)]) {
    // All coordinates were already validated by the metadata planner. Do not
    // resolve them or infer classpath sharing between the declaring plugins.
    let mut artifacts: BTreeMap<_, BTreeMap<_, BTreeSet<_>>> = BTreeMap::new();
    for &(plugin, coordinate) in declarations {
        if let Some((group, artifact, version)) = fixed_library_coordinate(coordinate) {
            artifacts
                .entry((group, artifact))
                .or_default()
                .entry(version)
                .or_default()
                .insert(plugin);
        }
    }
    for ((group, artifact), versions) in artifacts {
        if versions.len() < 2 {
            continue;
        }
        let versions = versions
            .into_iter()
            .map(|(version, plugins)| {
                format!(
                    "{version} ({})",
                    plugins.into_iter().collect::<Vec<_>>().join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        out.push_str(&format!(
            "Different declared library versions: {group}:{artifact} -> {versions}\n"
        ));
    }
}

fn graphviz(plan: &PluginPreflight<'_>) -> String {
    let mut out = String::from("digraph plugin_order {\n  rankdir=LR;\n");
    let (startup, postworld) = plan.order.split_at(plan.startup_count);
    for (phase, names) in [("STARTUP", startup), ("POSTWORLD", postworld)] {
        if names.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "  subgraph cluster_{phase} {{\n    label=\"{phase}\";\n"
        ));
        for name in names {
            // The typed planner has already validated names as restricted ASCII identifiers.
            out.push_str(&format!("    \"{name}\";\n"));
        }
        out.push_str("  }\n");
    }
    for edge in &plan.ordering {
        let (before, after, kind, declared) = (edge.before, edge.after, edge.kind.label(), edge.declared);
        out.push_str(&format!(
            "  \"{before}\" -> \"{after}\" [label=\"{kind}: {declared}\"];\n"
        ));
    }
    out.push_str("}\n");
    out
}

pub fn run(args: impl Iterator<Item = OsString>) -> Result<String, String> {
    run_for(args, false)
}

pub(crate) fn run_checked(args: impl Iterator<Item = OsString>) -> Result<String, String> {
    run_for(args, true)
}

fn run_for(args: impl Iterator<Item = OsString>, checked: bool) -> Result<String, String> {
    let mut args = args.peekable();
    let mut library_versions = false;
    let mut explain = false;
    let mut dot = false;
    let mut target_api = None;
    loop {
        if args.next_if(|arg| arg == "--library-versions").is_some() {
            if library_versions {
                return Err(USAGE.to_owned());
            }
            library_versions = true;
        } else if args.next_if(|arg| arg == "--explain").is_some() {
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
    if paths.is_empty() || paths.len() > MAX_INPUTS || dot && (explain || library_versions) {
        return Err(USAGE.to_owned());
    }
    let mut pages = Vec::with_capacity(paths.len());
    for (i, path) in paths.iter().enumerate() {
        pages.push(read_export(Path::new(path)).map_err(|e| format!("Export {}: {e}", i + 1))?);
    }
    let parsed = pages
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let result = if checked { parse_checked(s) } else { parse(s) };
            result.map_err(|e| format!("Export {}: {e}", i + 1))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some((number, target)) = target_api {
        if let Some(plugin) = parsed
            .iter()
            .find(|p| numeric_api(p.api).is_some_and(|api| api > number))
        {
            return Err(format!(
                "Plugin {} declares API {}, newer than target API {target}",
                plugin.identity, plugin.api
            ));
        }
    }
    let metadata: Vec<_> = parsed.iter().map(Export::metadata).collect();
    let plan = plan_plugins(&metadata).map_err(|e| format!("Dependency plan refused: {e:?}"))?;
    if dot {
        return Ok(graphviz(&plan));
    }
    let mut out = String::from("Offline order (metadata only; no plugins loaded):\n");
    if checked {
        out.push_str("Bukkit main headers checked in supplied Java 25 reports.\n");
    }

    if plan.startup_count > 0 {
        out.push_str("STARTUP:\n");
    }
    for (i, name) in plan.order.into_iter().enumerate() {
        if i == plan.startup_count && i != 0 {
            out.push_str("POSTWORLD:\n");
        }
        out.push_str(&format!("{name}\n"));
    }
    for (name, optional) in plan.absent_soft {
        out.push_str(&format!("Optional dependency absent: {name} -> {optional}\n"));
    }
    for name in parsed
        .iter()
        .filter(|item| item.api == "LEGACY")
        .map(|item| item.identity)
        .collect::<BTreeSet<_>>()
    {
        out.push_str(&format!("Legacy descriptor (API not declared): {name}\n"));
    }
    for &(name, coordinate) in &plan.unresolved_libraries {
        out.push_str(&format!("Unresolved library: {name} -> {coordinate}\n"));
    }
    if explain {
        for edge in plan.ordering {
            let (before, after, kind, declared) = (edge.before, edge.after, edge.kind.label(), edge.declared);
            out.push_str(&format!(
                "Ordering constraint: {before} -> {after} ({kind}: {declared})\n"
            ));
        }
    }
    if library_versions {
        append_library_version_differences(&mut out, &plan.unresolved_libraries);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const VALID: &str = "name=LogicNet\nmain=net.acme.LogicNet\nversion=1.00\napi-version=1.21\ndepend=Vocabulary\nsoftdepend=Reports\nloadbefore=After\n";

    #[test]
    fn exact_java_text_and_crlf_have_identical_typed_metadata() {
        let data = parse(VALID).unwrap();
        let crlf = VALID.replace('\n', "\r\n");
        let from_windows = parse(&crlf).unwrap();
        assert_eq!(data.identity, from_windows.identity);
        assert_eq!(data.hard, from_windows.hard);
        assert_eq!(data.soft, vec!["Reports"]);
        assert_eq!(data.before, vec!["After"]);
        assert!(data.aliases.is_empty());
        assert_eq!(data.api, "1.21");
        assert_eq!(
            parse(&VALID.replace("api-version=1.21", "api-version=LEGACY"))
                .unwrap()
                .api,
            "LEGACY"
        );
        assert!(parse(&VALID.replace("api-version=1.21", "api-version=legacy")).is_err());
        assert_eq!(data.phase, PluginPhase::PostWorld);
        assert_eq!(
            parse(&format!("{VALID}load=STARTUP\n")).unwrap().phase,
            PluginPhase::Startup
        );
        assert_eq!(
            parse(&format!("{VALID}provides=Alias\nload=POSTWORLD\n"))
                .unwrap()
                .phase,
            PluginPhase::PostWorld
        );
        assert!(parse(&format!("{VALID}load=startup\n")).is_err());
        assert!(parse(&format!("{VALID}load=STARTUP\nprovides=Alias\n")).is_err());
        assert_eq!(
            parse(&format!("{VALID}provides=Alias,Second\n")).unwrap().aliases,
            ["Alias", "Second"]
        );
        assert!(parse(&format!("{VALID}provides=Alias,alias\n")).is_err());
        assert!(parse(&format!("{VALID}provides=Alias\nprovides=Second\n")).is_err());
    }

    #[test]
    fn refuses_ambiguous_malformed_and_truncated_exports() {
        for input in [
            VALID.trim_end().to_owned(),
            format!("{VALID}\n"),
            VALID.replacen('\n', "\r\n", 1),
            format!("# note\n{VALID}"),
            VALID.replace("depend=Vocabulary", "depend=Vocabulary,vocabulary"),
            VALID.replace("depend=Vocabulary", "depend=Vocabulary,"),
            VALID.replace("version=1.00", "version=1.00=tail"),
            VALID.replace("net.acme.LogicNet", "Unqualified"),
            VALID.replace("api-version=1.21", "api-version=1"),
            VALID.replace("name=LogicNet", "name=LogicNet\rInjected"),
            VALID.replace("name=LogicNet", "name=LogicNet\u{200B}"),
        ] {
            assert!(parse(&input).is_err(), "{input:?}");
        }
    }
}
