//! J0 metadata-only dependency preflight. There is no JAR scan, YAML parser, JVM or plugin launch.
//!
//! The three legacy edge directions follow Paper's documented plugin.yml fields. Stable
//! alphabetical tie breaking and the choice to reject an unresolved optional ordering cycle
//! are MoreCore preflight policy, not claims about Paper's runtime ordering.

use std::collections::{BTreeMap, BTreeSet};

pub(crate) const MAX_PLUGINS: usize = 256;
const MAX_REFERENCES: usize = 128;
const MAX_NAME: usize = 64;
const MAX_LIBRARIES: usize = 32;

/// The optional legacy descriptor load stage, for offline planning only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum PluginPhase {
    Startup,
    #[default]
    PostWorld,
}

/// Facts already extracted by a caller from a single descriptor.
#[derive(Clone, Copy, Debug, Default)]
pub struct PluginMetadata<'a> {
    pub name: &'a str,
    pub depend: &'a [&'a str],
    pub softdepend: &'a [&'a str],
    pub loadbefore: &'a [&'a str],
    pub paper_descriptor: bool,
    pub libraries: &'a [&'a str],
    pub provides: &'a [&'a str],
    pub phase: PluginPhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PluginOrderingKind {
    Required,
    Optional,
    LoadBefore,
}

impl PluginOrderingKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Required => "depend",
            Self::Optional => "softdepend",
            Self::LoadBefore => "loadbefore",
        }
    }
}

/// A resolved declaration that actually contributed an ordering constraint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PluginOrdering<'a> {
    pub before: &'a str,
    pub after: &'a str,
    pub kind: PluginOrderingKind,
    pub declared: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginPreflight<'a> {
    /// An offline order, not a loaded or loadable plugin list.
    pub order: Vec<&'a str>,
    pub startup_count: usize,
    pub ordering: Vec<PluginOrdering<'a>>,
    pub absent_soft: Vec<(&'a str, &'a str)>,
    pub unresolved_libraries: Vec<(&'a str, &'a str)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginPreflightError<'a> {
    TooManyPlugins,
    TooManyReferences(&'a str),
    InvalidName(&'a str),
    AmbiguousIdentity(&'a str),
    UnsupportedDescriptor(&'a str),
    AmbiguousAlias(&'a str),
    InvalidLibrary(&'a str),
    DuplicateLibrary(&'a str),
    UnsupportedAliasOrdering { plugin: &'a str, alias: &'a str },
    MissingRequired { plugin: &'a str, dependency: &'a str },
    SelfReference(&'a str),
    ReversePhaseEdge { before: &'a str, after: &'a str },
    RequiredCycle(Vec<&'a str>),
    OrderingCycle(Vec<&'a str>),
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && matches!(name.as_bytes()[0], b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

fn valid_coordinate_part(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 64
        && part
            .split(['.', '_', '-'])
            .all(|word| !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Inspect one deliberately narrow fixed Maven coordinate, not a path or fetch instruction.
pub fn fixed_library_coordinate(value: &str) -> Option<(&str, &str, &str)> {
    let mut parts = value.split(':');
    let (group, artifact, version) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || ![group, artifact, version].into_iter().all(valid_coordinate_part)
        || !version.as_bytes().first().is_some_and(u8::is_ascii_digit)
        || version.to_ascii_lowercase().contains("snapshot")
    {
        return None;
    }
    let timestamp_revision = version.rsplit_once('-').is_some_and(|(head, rev)| {
        head.rsplit_once('-').is_some_and(|(_, ts)| {
            ts.split_once('.').is_some_and(|(date, time)| {
                date.len() == 8
                    && time.len() == 6
                    && [date, time, rev]
                        .into_iter()
                        .all(|p| p.bytes().all(|b| b.is_ascii_digit()))
            })
        })
    });
    (!timestamp_revision).then_some((group, artifact, version))
}

pub(crate) type Edges<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

pub(crate) fn topological_order<'a, K: Copy + Ord>(
    edges: &Edges<'a>,
    rank: impl Fn(&str) -> K,
) -> Option<Vec<&'a str>> {
    let mut incoming: BTreeMap<_, usize> = edges.keys().map(|&name| (name, 0)).collect();
    for target in edges.values().flatten() {
        *incoming.get_mut(target)? += 1;
    }
    let mut ready: BTreeSet<_> = incoming
        .iter()
        .filter_map(|(&name, &n)| (n == 0).then_some((rank(name), name)))
        .collect();
    let mut ordered = Vec::with_capacity(edges.len());
    while let Some((_, name)) = ready.pop_first() {
        ordered.push(name);
        for &target in edges.get(name)? {
            let count = incoming.get_mut(target)?;
            *count -= 1;
            if *count == 0 {
                ready.insert((rank(target), target));
            }
        }
    }
    (ordered.len() == edges.len()).then_some(ordered)
}

/// Extract one real closed cycle, with determinism provided by the ordered graph.
pub(crate) fn dependency_cycle<'a>(edges: &Edges<'a>) -> Vec<&'a str> {
    fn visit<'a>(
        edges: &Edges<'a>,
        node: &'a str,
        completed: &mut BTreeSet<&'a str>,
        active: &mut BTreeMap<&'a str, usize>,
        stack: &mut Vec<&'a str>,
    ) -> Option<Vec<&'a str>> {
        if completed.contains(node) {
            return None;
        }
        if let Some(&start) = active.get(node) {
            let mut cycle = stack[start..].to_vec();
            cycle.push(node);
            return Some(cycle);
        }
        active.insert(node, stack.len());
        stack.push(node);
        for &next in edges.get(node).into_iter().flatten() {
            if let Some(cycle) = visit(edges, next, completed, active, stack) {
                return Some(cycle);
            }
        }
        stack.pop();
        active.remove(node);
        completed.insert(node);
        None
    }
    let mut completed = BTreeSet::new();
    let mut active = BTreeMap::new();
    let mut stack = Vec::new();
    for &node in edges.keys() {
        if let Some(cycle) = visit(edges, node, &mut completed, &mut active, &mut stack) {
            return cycle;
        }
    }
    Vec::new()
}

/// Validate and order exact identities without executing anything. Phase-specific Paper
/// descriptors, loadbefore-to-alias and library downloads are outside this contract.
pub fn plan_plugins<'a>(
    metadata: &[PluginMetadata<'a>],
) -> Result<PluginPreflight<'a>, PluginPreflightError<'a>> {
    use PluginPreflightError::*;

    if metadata.len() > MAX_PLUGINS {
        return Err(TooManyPlugins);
    }
    let mut folded = BTreeSet::new();
    let mut graph = Edges::new();
    let mut phases = BTreeMap::new();
    let mut unresolved = BTreeSet::new();
    for p in metadata {
        if !valid_name(p.name) {
            return Err(InvalidName(p.name));
        }
        if !folded.insert(p.name.to_ascii_lowercase()) {
            return Err(AmbiguousIdentity(p.name));
        }
        if p.paper_descriptor {
            return Err(UnsupportedDescriptor(p.name));
        }
        if [p.depend, p.softdepend, p.loadbefore, p.provides]
            .iter()
            .any(|r| r.len() > MAX_REFERENCES)
            || p.depend.len() + p.softdepend.len() + p.loadbefore.len() + p.provides.len() > MAX_REFERENCES
        {
            return Err(TooManyReferences(p.name));
        }
        if p.libraries.len() > MAX_LIBRARIES {
            return Err(TooManyReferences(p.name));
        }
        let mut group_artifact = BTreeSet::new();
        for &coordinate in p.libraries {
            let (group, artifact, _) = fixed_library_coordinate(coordinate).ok_or(InvalidLibrary(p.name))?;
            if !group_artifact.insert((group.to_ascii_lowercase(), artifact.to_ascii_lowercase())) {
                return Err(DuplicateLibrary(p.name));
            }
            unresolved.insert((p.name, coordinate));
        }
        graph.insert(p.name, BTreeSet::new());
        phases.insert(p.name, p.phase);
    }
    let mut aliases = BTreeMap::new();
    for p in metadata {
        for &alias in p.provides {
            if !valid_name(alias) {
                return Err(InvalidName(alias));
            }
            if !folded.insert(alias.to_ascii_lowercase()) {
                return Err(AmbiguousAlias(alias));
            }
            aliases.insert(alias, p.name);
        }
    }
    let mut extra = BTreeSet::new();
    let mut ordering = BTreeSet::new();
    let mut absent = BTreeSet::new();
    for p in metadata {
        for (refs, required, reversed) in [
            (p.depend, true, false),
            (p.softdepend, false, false),
            (p.loadbefore, false, true),
        ] {
            for &target in refs {
                if !valid_name(target) {
                    return Err(InvalidName(target));
                }
                if target.eq_ignore_ascii_case(p.name) {
                    return Err(SelfReference(p.name));
                }
                let alias = aliases.get(target).copied();
                let dependency = alias.unwrap_or(target);
                if dependency == p.name {
                    return Err(SelfReference(p.name));
                }
                if reversed && alias.is_some() {
                    return Err(UnsupportedAliasOrdering {
                        plugin: p.name,
                        alias: target,
                    });
                }
                if !graph.contains_key(dependency) {
                    if required {
                        return Err(MissingRequired {
                            plugin: p.name,
                            dependency: target,
                        });
                    }
                    if !reversed {
                        absent.insert((p.name, target));
                    }
                } else {
                    let (before, after) = if reversed {
                        (p.name, dependency)
                    } else {
                        (dependency, p.name)
                    };
                    if phases[before] > phases[after] {
                        return Err(ReversePhaseEdge { before, after });
                    }
                    let kind = if required {
                        PluginOrderingKind::Required
                    } else if reversed {
                        PluginOrderingKind::LoadBefore
                    } else {
                        PluginOrderingKind::Optional
                    };
                    ordering.insert(PluginOrdering {
                        before,
                        after,
                        kind,
                        declared: target,
                    });
                    if required {
                        graph.get_mut(before).expect("checked node").insert(after);
                    } else {
                        extra.insert((before, after));
                    }
                }
            }
        }
    }
    let hard_order = topological_order(&graph, |name| phases[name])
        .ok_or_else(|| RequiredCycle(dependency_cycle(&graph)))?;
    let order = if extra.is_empty() {
        hard_order
    } else {
        for (source, target) in extra {
            graph.get_mut(source).expect("checked node").insert(target);
        }
        topological_order(&graph, |name| phases[name])
            .ok_or_else(|| OrderingCycle(dependency_cycle(&graph)))?
    };
    Ok(PluginPreflight {
        order,
        startup_count: phases
            .values()
            .filter(|&&phase| phase == PluginPhase::Startup)
            .count(),
        ordering: ordering.into_iter().collect(),
        absent_soft: absent.into_iter().collect(),
        unresolved_libraries: unresolved.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(name: &str) -> PluginMetadata<'_> {
        PluginMetadata {
            name,
            ..PluginMetadata::default()
        }
    }

    #[test]
    fn resolves_required_soft_and_before_edges_with_stable_disconnected_ties() {
        let p = PluginMetadata {
            depend: &["Vocabulary", "Vocabulary"],
            softdepend: &["Reports", "AbsentSoft", "Vocabulary"],
            loadbefore: &["After", "AbsentBefore"],
            ..plugin("LogicNet")
        };
        let expected = PluginPreflight {
            order: vec!["Reports", "Vocabulary", "LogicNet", "After"],
            startup_count: 0,
            ordering: vec![
                PluginOrdering {
                    before: "LogicNet",
                    after: "After",
                    kind: PluginOrderingKind::LoadBefore,
                    declared: "After",
                },
                PluginOrdering {
                    before: "Reports",
                    after: "LogicNet",
                    kind: PluginOrderingKind::Optional,
                    declared: "Reports",
                },
                PluginOrdering {
                    before: "Vocabulary",
                    after: "LogicNet",
                    kind: PluginOrderingKind::Required,
                    declared: "Vocabulary",
                },
                PluginOrdering {
                    before: "Vocabulary",
                    after: "LogicNet",
                    kind: PluginOrderingKind::Optional,
                    declared: "Vocabulary",
                },
            ],
            absent_soft: vec![("LogicNet", "AbsentSoft")],
            unresolved_libraries: vec![],
        };
        assert_eq!(
            plan_plugins(&[plugin("Vocabulary"), p, plugin("After"), plugin("Reports")]),
            Ok(expected.clone())
        );
        assert_eq!(
            plan_plugins(&[plugin("After"), plugin("Reports"), p, plugin("Vocabulary")]),
            Ok(expected)
        );
        assert!(plan_plugins(&[]).unwrap().order.is_empty());
    }

    #[test]
    fn treats_ambiguous_names_and_unavailable_required_nodes_as_errors() {
        use PluginPreflightError::*;
        assert_eq!(
            plan_plugins(&[plugin("Alpha"), plugin("aLPHA")]),
            Err(AmbiguousIdentity("aLPHA"))
        );
        assert_eq!(plan_plugins(&[plugin("../Alpha")]), Err(InvalidName("../Alpha")));
        let bad = PluginMetadata {
            depend: &["Absent"],
            ..plugin("Alpha")
        };
        assert_eq!(
            plan_plugins(&[bad]),
            Err(MissingRequired {
                plugin: "Alpha",
                dependency: "Absent"
            })
        );
        let with_self = PluginMetadata {
            loadbefore: &["ALPHA"],
            ..plugin("Alpha")
        };
        assert_eq!(plan_plugins(&[with_self]), Err(SelfReference("Alpha")));
    }

    #[test]
    fn cycle_witness_excludes_noncyclic_prefix_and_blocked_nodes() {
        let edges = BTreeMap::from([
            ("A", BTreeSet::from(["B"])),
            ("B", BTreeSet::from(["C"])),
            ("C", BTreeSet::from(["B", "D"])),
            ("D", BTreeSet::new()),
        ]);
        assert_eq!(dependency_cycle(&edges), ["B", "C", "B"]);
    }

    #[test]
    fn distinguishes_required_and_optional_ordering_cycles() {
        use PluginPreflightError::*;
        let a = PluginMetadata {
            depend: &["B"],
            ..plugin("A")
        };
        let b = PluginMetadata {
            depend: &["A"],
            ..plugin("B")
        };
        assert_eq!(plan_plugins(&[a, b]), Err(RequiredCycle(vec!["A", "B", "A"])));
        let b = PluginMetadata {
            softdepend: &["A"],
            ..plugin("B")
        };
        assert_eq!(plan_plugins(&[a, b]), Err(OrderingCycle(vec!["A", "B", "A"])));
        let lp = PluginMetadata {
            loadbefore: &["B"],
            ..plugin("A")
        };
        let lb = PluginMetadata {
            loadbefore: &["A"],
            ..plugin("B")
        };
        assert_eq!(plan_plugins(&[lp, lb]), Err(OrderingCycle(vec!["A", "B", "A"])));
    }

    #[test]
    fn exact_aliases_resolve_to_one_canonical_node() {
        use PluginPreflightError::*;
        let provider = PluginMetadata {
            provides: &["Compat", "Other"],
            ..plugin("Provider")
        };
        let hard = PluginMetadata {
            depend: &["Compat", "Other"],
            ..plugin("Hard")
        };
        let soft = PluginMetadata {
            softdepend: &["Other", "compat"],
            ..plugin("Soft")
        };
        let plan = plan_plugins(&[soft, hard, provider]).unwrap();
        assert_eq!(plan.order, ["Provider", "Hard", "Soft"]);
        assert_eq!(plan.absent_soft, [("Soft", "compat")]);
        assert_eq!(
            plan_plugins(&[
                PluginMetadata {
                    depend: &["compat"],
                    ..hard
                },
                provider
            ]),
            Err(MissingRequired {
                plugin: "Hard",
                dependency: "compat"
            })
        );
        assert_eq!(
            plan_plugins(&[provider, plugin("Compat")]),
            Err(AmbiguousAlias("Compat"))
        );
        assert_eq!(
            plan_plugins(&[
                provider,
                PluginMetadata {
                    provides: &["cOmPaT"],
                    ..plugin("Second")
                }
            ]),
            Err(AmbiguousAlias("cOmPaT"))
        );
        assert_eq!(
            plan_plugins(&[PluginMetadata {
                depend: &["Compat"],
                ..provider
            }]),
            Err(SelfReference("Provider"))
        );
        assert_eq!(
            plan_plugins(&[
                PluginMetadata {
                    loadbefore: &["Compat"],
                    ..hard
                },
                provider
            ]),
            Err(UnsupportedAliasOrdering {
                plugin: "Hard",
                alias: "Compat"
            })
        );
    }

    #[test]
    fn phases_order_startup_before_late_names_and_refuse_reverse_edges() {
        use PluginPreflightError::*;
        let early = PluginMetadata {
            phase: PluginPhase::Startup,
            provides: &["BootAlias"],
            ..plugin("ZEarly")
        };
        let late = PluginMetadata {
            depend: &["BootAlias"],
            ..plugin("BLate")
        };
        let plan = plan_plugins(&[late, plugin("AIndependent"), early]).unwrap();
        assert_eq!(plan.order, ["ZEarly", "AIndependent", "BLate"]);
        assert_eq!(plan.startup_count, 1);
        let early_reversed = PluginMetadata {
            softdepend: &["BLate"],
            ..early
        };
        let late_plain = plugin("BLate");
        assert_eq!(
            plan_plugins(&[early_reversed, late_plain]),
            Err(ReversePhaseEdge {
                before: "BLate",
                after: "ZEarly"
            })
        );
        let late_reversed = PluginMetadata {
            loadbefore: &["ZEarly"],
            ..late
        };
        assert_eq!(
            plan_plugins(&[late_reversed, early]),
            Err(ReversePhaseEdge {
                before: "BLate",
                after: "ZEarly"
            })
        );
        let late_provider = PluginMetadata {
            provides: &["LateAlias"],
            ..late_plain
        };
        assert_eq!(
            plan_plugins(&[
                PluginMetadata {
                    depend: &["LateAlias"],
                    ..early
                },
                late_provider
            ]),
            Err(ReversePhaseEdge {
                before: "BLate",
                after: "ZEarly"
            })
        );
    }

    #[test]
    fn fixed_library_declarations_are_sorted_pending_and_never_resolved() {
        use PluginPreflightError::*;
        let a = PluginMetadata {
            libraries: &["com.google.guava:guava:30.1.1-jre"],
            ..plugin("A")
        };
        let b = PluginMetadata {
            libraries: &[
                "com.google.guava:guava:31.1-jre",
                "io.netty:netty-all:4.1.110.Final",
            ],
            ..plugin("B")
        };
        let plan = plan_plugins(&[b, a]).unwrap();
        assert_eq!(plan.order, ["A", "B"]);
        assert_eq!(
            plan.unresolved_libraries,
            [
                ("A", "com.google.guava:guava:30.1.1-jre"),
                ("B", "com.google.guava:guava:31.1-jre"),
                ("B", "io.netty:netty-all:4.1.110.Final"),
            ]
        );
        assert_eq!(
            plan_plugins(&[PluginMetadata {
                libraries: &["a:b:1", "A:B:2"],
                ..a
            }]),
            Err(DuplicateLibrary("A"))
        );
        for bad in [
            "http://host:a:1",
            "a:../x:1",
            "a:b:LATEST",
            "a:b:[1,2)",
            "a:b:1-SNAPSHOT",
            "a:b:1.0-20260101.123456-3",
            "a:b:jar:1",
            "a:b:1.+",
        ] {
            assert!(fixed_library_coordinate(bad).is_none());
        }
    }

    #[test]
    fn keeps_unsupported_descriptors_and_large_inputs_out_of_the_plan() {
        use PluginPreflightError::*;
        let descriptor = PluginMetadata {
            paper_descriptor: true,
            ..plugin("A")
        };
        assert_eq!(plan_plugins(&[descriptor]), Err(UnsupportedDescriptor("A")));
        let too_many = ["Dependency"; MAX_REFERENCES + 1];
        let p = PluginMetadata {
            depend: &too_many,
            ..plugin("A")
        };
        assert_eq!(plan_plugins(&[p]), Err(TooManyReferences("A")));
        assert_eq!(plan_plugins(&[plugin("A"); MAX_PLUGINS + 1]), Err(TooManyPlugins));
    }
}
