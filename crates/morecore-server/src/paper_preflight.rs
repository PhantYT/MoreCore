//! Two independent offline plans for metadata-only Paper provider sets. This does not load
//! Java classes, bootstrap anything, apply classpath sharing, or claim runtime equivalence.

use std::collections::{BTreeMap, BTreeSet};

use super::plugin_preflight::{Edges, MAX_PLUGINS, dependency_cycle, topological_order, valid_name};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PaperPhase {
    Bootstrap,
    Server,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaperOrder {
    Before,
    After,
    Omit,
    Unspecified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaperDependency<'a> {
    pub name: &'a str,
    pub order: PaperOrder,
    pub required: bool,
    /// Retained as metadata only; never used to change ordering or class visibility.
    pub join_classpath: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PaperPlugin<'a> {
    pub name: &'a str,
    pub declares_bootstrapper: bool,
    pub bootstrap: &'a [PaperDependency<'a>],
    pub server: &'a [PaperDependency<'a>],
}

/// A declaration that contributed a real ordering edge in one phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PaperOrdering<'a> {
    pub phase: PaperPhase,
    pub before: &'a str,
    pub after: &'a str,
    pub owner: &'a str,
    pub dependency: &'a str,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaperPreflight<'a> {
    pub bootstrap: Vec<&'a str>,
    pub server: Vec<&'a str>,
    pub absent_optional: Vec<(PaperPhase, &'a str, &'a str)>,
    pub ordering: Vec<PaperOrdering<'a>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaperPreflightError<'a> {
    TooManyPlugins,
    TooManyDependencies(&'a str),
    InvalidName(&'a str),
    AmbiguousIdentity(&'a str),
    AmbiguousDependency {
        owner: &'a str,
        target: &'a str,
        phase: PaperPhase,
    },
    SelfDependency {
        owner: &'a str,
        phase: PaperPhase,
    },
    UndeclaredBootstrapper(&'a str),
    MissingRequired {
        owner: &'a str,
        target: &'a str,
        phase: PaperPhase,
    },
    OrderingCycle {
        phase: PaperPhase,
        path: Vec<&'a str>,
    },
}

/// Accepts a pure, explicitly provided Paper metadata set. Required presence is checked even
/// when no order is supplied. Optional misses are diagnostics, while real cycles fail closed.
pub fn plan_paper_plugins<'a>(
    plugins: &[PaperPlugin<'a>],
) -> Result<PaperPreflight<'a>, PaperPreflightError<'a>> {
    use PaperPreflightError::*;

    if plugins.len() > MAX_PLUGINS {
        return Err(TooManyPlugins);
    }
    let mut all = BTreeMap::new();
    let mut names = BTreeSet::new();
    for p in plugins {
        if !valid_name(p.name) {
            return Err(InvalidName(p.name));
        }
        if !names.insert(p.name.to_ascii_lowercase()) {
            return Err(AmbiguousIdentity(p.name));
        }
        if p.bootstrap.len() > 32 || p.server.len() > 32 {
            return Err(TooManyDependencies(p.name));
        }
        if !p.declares_bootstrapper && !p.bootstrap.is_empty() {
            return Err(UndeclaredBootstrapper(p.name));
        }
        all.insert(p.name, p);
    }
    let mut missing = BTreeSet::new();
    let mut ordering = BTreeSet::new();
    let mut phase_order = |phase| {
        let eligible = |p: &&PaperPlugin<'_>| phase == PaperPhase::Server || p.declares_bootstrapper;
        let mut edges = Edges::new();
        for p in all.values().filter(|p| eligible(p)) {
            edges.insert(p.name, BTreeSet::new());
        }
        for p in all.values().filter(|p| eligible(p)) {
            let deps = match phase {
                PaperPhase::Bootstrap => p.bootstrap,
                PaperPhase::Server => p.server,
            };
            let mut seen = BTreeSet::new();
            for d in deps {
                if !valid_name(d.name) {
                    return Err(InvalidName(d.name));
                }
                if !seen.insert(d.name.to_ascii_lowercase()) {
                    return Err(AmbiguousDependency {
                        owner: p.name,
                        target: d.name,
                        phase,
                    });
                }
                if p.name.eq_ignore_ascii_case(d.name) {
                    return Err(SelfDependency { owner: p.name, phase });
                }
                if !edges.contains_key(d.name) {
                    if d.required {
                        return Err(MissingRequired {
                            owner: p.name,
                            target: d.name,
                            phase,
                        });
                    }
                    missing.insert((phase, p.name, d.name));
                    continue;
                }
                let (before, after) = match d.order {
                    PaperOrder::Before => (d.name, p.name),
                    PaperOrder::After => (p.name, d.name),
                    PaperOrder::Omit | PaperOrder::Unspecified => continue,
                };
                ordering.insert(PaperOrdering {
                    phase,
                    before,
                    after,
                    owner: p.name,
                    dependency: d.name,
                    required: d.required,
                });
                edges.get_mut(before).expect("known nodes").insert(after);
            }
        }
        topological_order(&edges, |_| ()).ok_or_else(|| OrderingCycle {
            phase,
            path: dependency_cycle(&edges),
        })
    };
    let bootstrap = phase_order(PaperPhase::Bootstrap)?;
    let server = phase_order(PaperPhase::Server)?;
    Ok(PaperPreflight {
        bootstrap,
        server,
        absent_optional: missing.into_iter().collect(),
        ordering: ordering.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use PaperOrder::*;

    fn plugin(name: &str, boot: bool) -> PaperPlugin<'_> {
        PaperPlugin {
            name,
            declares_bootstrapper: boot,
            ..PaperPlugin::default()
        }
    }

    fn dep(name: &str, order: PaperOrder, required: bool, join_classpath: bool) -> PaperDependency<'_> {
        PaperDependency {
            name,
            order,
            required,
            join_classpath,
        }
    }

    #[test]
    fn opposite_edges_in_the_two_graphs_do_not_make_a_cycle() {
        let a = PaperPlugin {
            bootstrap: &[dep("B", Before, true, false)],
            server: &[dep("B", After, true, true)],
            ..plugin("A", true)
        };
        let b = plugin("B", true);
        let plan = plan_paper_plugins(&[b, a]).unwrap();
        assert_eq!(plan.bootstrap, ["B", "A"]);
        assert_eq!(plan.server, ["A", "B"]);
        assert!(plan.absent_optional.is_empty());
    }

    #[test]
    fn bootstrap_presence_requires_actual_bootstrap_declaration() {
        use PaperPreflightError::*;
        let a = PaperPlugin {
            bootstrap: &[dep("B", Omit, true, false)],
            ..plugin("A", true)
        };
        let b = plugin("B", false);
        assert_eq!(
            plan_paper_plugins(&[a, b]),
            Err(MissingRequired {
                owner: "A",
                target: "B",
                phase: PaperPhase::Bootstrap
            })
        );
        let a = PaperPlugin {
            bootstrap: &[dep("B", Before, false, false)],
            ..a
        };
        let plan = plan_paper_plugins(&[a, b]).unwrap();
        assert_eq!(plan.bootstrap, ["A"]);
        assert_eq!(plan.server, ["A", "B"]);
        assert_eq!(plan.absent_optional, [(PaperPhase::Bootstrap, "A", "B")]);
        assert_eq!(
            plan_paper_plugins(&[
                PaperPlugin {
                    declares_bootstrapper: false,
                    ..a
                },
                b
            ]),
            Err(UndeclaredBootstrapper("A"))
        );
    }

    #[test]
    fn omitted_order_still_checks_required_presence_and_actual_cycles_fail() {
        use PaperPreflightError::*;
        let a = PaperPlugin {
            server: &[dep("B", Unspecified, true, false)],
            ..plugin("A", false)
        };
        let b = plugin("B", false);
        assert_eq!(plan_paper_plugins(&[a, b]).unwrap().server, ["A", "B"]);
        assert_eq!(
            plan_paper_plugins(&[a]),
            Err(MissingRequired {
                owner: "A",
                target: "B",
                phase: PaperPhase::Server
            })
        );
        let a = PaperPlugin {
            server: &[dep("B", Before, true, false)],
            ..a
        };
        let b = PaperPlugin {
            server: &[dep("A", Before, false, true)],
            ..b
        };
        assert_eq!(
            plan_paper_plugins(&[a, b]),
            Err(OrderingCycle {
                phase: PaperPhase::Server,
                path: vec!["A", "B", "A"]
            })
        );
        let a = PaperPlugin {
            bootstrap: &[dep("B", Before, true, false)],
            ..plugin("A", true)
        };
        let b = PaperPlugin {
            bootstrap: &[dep("A", Before, true, true)],
            ..plugin("B", true)
        };
        assert_eq!(
            plan_paper_plugins(&[a, b]),
            Err(OrderingCycle {
                phase: PaperPhase::Bootstrap,
                path: vec!["A", "B", "A"]
            })
        );
    }

    #[test]
    fn exact_case_dependencies_and_collisions_are_checked_per_phase() {
        use PaperPreflightError::*;
        let a = PaperPlugin {
            server: &[dep("b", Before, true, false)],
            ..plugin("A", false)
        };
        assert_eq!(
            plan_paper_plugins(&[a, plugin("B", false)]),
            Err(MissingRequired {
                owner: "A",
                target: "b",
                phase: PaperPhase::Server,
            })
        );
        let a = PaperPlugin {
            server: &[dep("B", Before, false, false), dep("b", Omit, false, false)],
            ..a
        };
        assert_eq!(
            plan_paper_plugins(&[a, plugin("B", false)]),
            Err(AmbiguousDependency {
                owner: "A",
                target: "b",
                phase: PaperPhase::Server,
            })
        );
        let a = PaperPlugin {
            server: &[dep("a", Omit, false, false)],
            ..a
        };
        assert_eq!(
            plan_paper_plugins(&[a]),
            Err(SelfDependency {
                owner: "A",
                phase: PaperPhase::Server
            })
        );
        assert_eq!(
            plan_paper_plugins(&[plugin("A", true), plugin("a", false)]),
            Err(AmbiguousIdentity("a"))
        );
    }
}
