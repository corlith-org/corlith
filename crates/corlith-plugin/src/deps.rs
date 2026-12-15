//! Package dependencies: pure resolution over the installed set.
//!
//! A manifest declares `dependencies = { other = "^1.2" }`. The rules, enforced by the
//! [`PluginManager`](crate::PluginManager) through the checks here:
//!
//! * a package **enables** only if every dependency is installed, enabled and its active
//!   version is in range ([`check_enable`]);
//! * a package cannot be **disabled or uninstalled** while enabled packages depend on it;
//!   the error lists them ([`check_stop`]);
//! * a new active version (upgrade or rollback) is refused if it would leave an enabled
//!   dependent unsatisfied, or if the new version itself would run with unmet
//!   dependencies ([`check_replace`]);
//! * **cycles** are rejected wherever they would be created ([`find_cycle`]).
//!
//! Dependencies grant nothing: a dependent reaches its dependency only through hooks, the
//! same way it reaches core, so the sandbox boundary is unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use corlith_core::{Error, MachineName};
use semver::{Version, VersionReq};

/// What the resolver needs to know about one installed package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// The active version.
    pub version: Version,
    /// Whether it is (or, for a candidate, will be) enabled.
    pub enabled: bool,
    pub dependencies: BTreeMap<MachineName, VersionReq>,
}

/// The installed packages by id.
pub type Graph = BTreeMap<MachineName, Node>;

/// One reason a lifecycle change is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The package itself is not installed.
    NotInstalled { id: MachineName },
    /// A dependency is not installed.
    Missing {
        dependency: MachineName,
        requirement: VersionReq,
    },
    /// A dependency is installed but not enabled.
    Disabled { dependency: MachineName },
    /// A dependency's active version is outside the required range.
    OutOfRange {
        dependency: MachineName,
        requirement: VersionReq,
        installed: Version,
    },
    /// The dependency edges form a cycle (listed in order, first repeated at the end).
    Cycle(Vec<MachineName>),
    /// An enabled package depends on the one being stopped.
    EnabledDependent { dependent: MachineName },
    /// An enabled package would no longer be satisfied by the new active version.
    BreaksDependent {
        dependent: MachineName,
        requirement: VersionReq,
    },
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled { id } => write!(f, "`{id}` is not installed"),
            Self::Missing {
                dependency,
                requirement,
            } => write!(
                f,
                "requires `{dependency}` {requirement}, which is not installed"
            ),
            Self::Disabled { dependency } => {
                write!(f, "requires `{dependency}`, which is not enabled")
            }
            Self::OutOfRange {
                dependency,
                requirement,
                installed,
            } => write!(
                f,
                "requires `{dependency}` {requirement}, but {installed} is active"
            ),
            Self::Cycle(path) => write!(
                f,
                "dependency cycle: {}",
                path.iter()
                    .map(|id| format!("`{id}`"))
                    .collect::<Vec<_>>()
                    .join(" -> ")
            ),
            Self::EnabledDependent { dependent } => {
                write!(f, "`{dependent}` depends on it and is enabled")
            }
            Self::BreaksDependent {
                dependent,
                requirement,
            } => write!(
                f,
                "enabled `{dependent}` requires it {requirement} and enabled"
            ),
        }
    }
}

/// Turn a non-empty problem list into the framework error (409 Conflict) listing them.
pub fn to_error(id: &MachineName, action: &str, problems: &[Problem]) -> Error {
    Error::conflict(format!(
        "cannot {action} `{id}`: {}",
        problems
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    ))
}

/// The dependencies in `requirements` that `graph` does not satisfy.
pub fn unmet(graph: &Graph, requirements: &BTreeMap<MachineName, VersionReq>) -> Vec<Problem> {
    requirements
        .iter()
        .filter_map(|(dependency, requirement)| match graph.get(dependency) {
            None => Some(Problem::Missing {
                dependency: dependency.clone(),
                requirement: requirement.clone(),
            }),
            Some(node) if !node.enabled => Some(Problem::Disabled {
                dependency: dependency.clone(),
            }),
            Some(node) if !requirement.matches(&node.version) => Some(Problem::OutOfRange {
                dependency: dependency.clone(),
                requirement: requirement.clone(),
                installed: node.version.clone(),
            }),
            Some(_) => None,
        })
        .collect()
}

/// A cycle through `start` along dependency edges between installed packages, if any.
pub fn find_cycle(graph: &Graph, start: &MachineName) -> Option<Vec<MachineName>> {
    // Iterative depth-first search; `path` is the current chain from `start`.
    let mut path: Vec<MachineName> = vec![start.clone()];
    let mut iterators: Vec<std::vec::IntoIter<MachineName>> = vec![children(graph, start)];
    let mut done: BTreeSet<MachineName> = BTreeSet::new();
    while let Some(next) = iterators.last_mut().map(Iterator::next) {
        match next {
            Some(child) if child == *start => {
                path.push(child);
                return Some(path);
            }
            Some(child) if done.contains(&child) || path.contains(&child) => {}
            Some(child) => {
                iterators.push(children(graph, &child));
                path.push(child);
            }
            None => {
                iterators.pop();
                if let Some(finished) = path.pop() {
                    done.insert(finished);
                }
            }
        }
    }
    None
}

fn children(graph: &Graph, id: &MachineName) -> std::vec::IntoIter<MachineName> {
    graph
        .get(id)
        .map(|node| {
            node.dependencies
                .keys()
                .filter(|dependency| graph.contains_key(*dependency))
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
        .into_iter()
}

/// Enabled packages that declare a dependency on `id`.
pub fn enabled_dependents(graph: &Graph, id: &MachineName) -> Vec<MachineName> {
    graph
        .iter()
        .filter(|(other, node)| *other != id && node.enabled && node.dependencies.contains_key(id))
        .map(|(other, _)| other.clone())
        .collect()
}

/// Whether `id` may be enabled: installed, not in a cycle, every dependency satisfied.
pub fn check_enable(graph: &Graph, id: &MachineName) -> Result<(), Vec<Problem>> {
    let Some(node) = graph.get(id) else {
        return Err(vec![Problem::NotInstalled { id: id.clone() }]);
    };
    let mut problems: Vec<Problem> = find_cycle(graph, id)
        .map(Problem::Cycle)
        .into_iter()
        .collect();
    problems.extend(unmet(graph, &node.dependencies));
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Whether `id` may be disabled or uninstalled: no enabled package depends on it.
pub fn check_stop(graph: &Graph, id: &MachineName) -> Result<(), Vec<Problem>> {
    let problems: Vec<Problem> = enabled_dependents(graph, id)
        .into_iter()
        .map(|dependent| Problem::EnabledDependent { dependent })
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Whether `candidate` may become the active version of `id` (install, upgrade, rollback):
/// it must not close a cycle, must keep every enabled dependent satisfied, and, if it is to
/// run, must have its own dependencies satisfied.
pub fn check_replace(graph: &Graph, id: &MachineName, candidate: Node) -> Result<(), Vec<Problem>> {
    let mut next = graph.clone();
    next.insert(id.clone(), candidate.clone());
    let mut problems: Vec<Problem> = find_cycle(&next, id)
        .map(Problem::Cycle)
        .into_iter()
        .collect();
    for dependent in enabled_dependents(&next, id) {
        let Some(requirement) = next
            .get(&dependent)
            .and_then(|node| node.dependencies.get(id))
        else {
            continue;
        };
        if !candidate.enabled || !requirement.matches(&candidate.version) {
            problems.push(Problem::BreaksDependent {
                dependent,
                requirement: requirement.clone(),
            });
        }
    }
    if candidate.enabled {
        problems.extend(unmet(&next, &candidate.dependencies));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Enabled packages in an order where every dependency comes before its dependents
/// (a package whose enabled dependencies lead into a cycle of enabled packages is left
/// out: it can never start; cycles are refused on install and enable, so this only guards
/// against state written by hand).
pub fn start_order(graph: &Graph) -> Vec<MachineName> {
    let mut order = Vec::new();
    let mut placed: BTreeSet<&MachineName> = BTreeSet::new();
    let enabled: Vec<(&MachineName, &Node)> =
        graph.iter().filter(|(_, node)| node.enabled).collect();
    loop {
        let before = placed.len();
        for (id, node) in &enabled {
            if placed.contains(id) {
                continue;
            }
            let ready = node.dependencies.keys().all(|dependency| {
                placed.contains(dependency)
                    || !graph.get(dependency).is_some_and(|node| node.enabled)
            });
            if ready {
                placed.insert(id);
                order.push((*id).clone());
            }
        }
        if placed.len() == before {
            return order;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> MachineName {
        MachineName::new(name).expect("machine name")
    }

    fn node(version: &str, enabled: bool, deps: &[(&str, &str)]) -> Node {
        Node {
            version: Version::parse(version).expect("version"),
            enabled,
            dependencies: deps
                .iter()
                .map(|(name, req)| (id(name), VersionReq::parse(req).expect("req")))
                .collect(),
        }
    }

    fn graph(nodes: &[(&str, Node)]) -> Graph {
        nodes
            .iter()
            .map(|(name, node)| (id(name), node.clone()))
            .collect()
    }

    #[test]
    fn enable_requires_installed_enabled_in_range_dependencies() {
        let g = graph(&[
            ("base", node("1.4.0", true, &[])),
            ("off", node("1.0.0", false, &[])),
            ("app", node("1.0.0", false, &[("base", "^1.2")])),
            ("old", node("1.0.0", false, &[("base", "^2")])),
            ("lonely", node("1.0.0", false, &[("ghost", ">=0.1")])),
            ("needs_off", node("1.0.0", false, &[("off", "*")])),
        ]);
        assert_eq!(check_enable(&g, &id("app")), Ok(()));
        assert_eq!(check_enable(&g, &id("base")), Ok(()));
        assert_eq!(
            check_enable(&g, &id("old")),
            Err(vec![Problem::OutOfRange {
                dependency: id("base"),
                requirement: VersionReq::parse("^2").expect("req"),
                installed: Version::new(1, 4, 0),
            }])
        );
        assert!(matches!(
            check_enable(&g, &id("lonely")).expect_err("missing").as_slice(),
            [Problem::Missing { dependency, .. }] if dependency.as_str() == "ghost"
        ));
        assert_eq!(
            check_enable(&g, &id("needs_off")),
            Err(vec![Problem::Disabled {
                dependency: id("off")
            }])
        );
        assert_eq!(
            check_enable(&g, &id("nobody")),
            Err(vec![Problem::NotInstalled { id: id("nobody") }])
        );
    }

    #[test]
    fn ranges_follow_semver_rules() {
        let cases = [
            ("^1.2", "1.2.0", true),
            ("^1.2", "1.9.9", true),
            ("^1.2", "2.0.0", false),
            ("^1.2", "1.1.9", false),
            ("~1.2", "1.2.9", true),
            ("~1.2", "1.3.0", false),
            ("^0.2", "0.2.5", true),
            ("^0.2", "0.3.0", false),
            ("=1.0.0", "1.0.1", false),
            (">=1, <3", "2.5.0", true),
            (">=1, <3", "3.0.0", false),
            ("*", "7.0.0", true),
            // Pre-releases only match a requirement naming the same version's pre-release.
            ("^1.2", "1.3.0-beta.1", false),
            (">=1.3.0-beta.1", "1.3.0-beta.2", true),
        ];
        for (req, version, ok) in cases {
            let g = graph(&[
                ("dep", node(version, true, &[])),
                ("app", node("1.0.0", false, &[("dep", req)])),
            ]);
            assert_eq!(
                check_enable(&g, &id("app")).is_ok(),
                ok,
                "{req} vs {version}"
            );
        }
    }

    #[test]
    fn cycles_are_found_and_rejected() {
        let g = graph(&[
            ("a", node("1.0.0", false, &[("b", "*")])),
            ("b", node("1.0.0", false, &[("c", "*")])),
            ("c", node("1.0.0", false, &[("a", "*")])),
            ("d", node("1.0.0", false, &[("a", "*")])),
            ("e", node("1.0.0", false, &[])),
        ]);
        assert_eq!(
            find_cycle(&g, &id("a")),
            Some(vec![id("a"), id("b"), id("c"), id("a")])
        );
        // `d` leads into the cycle but is not on it.
        assert_eq!(find_cycle(&g, &id("d")), None);
        assert_eq!(find_cycle(&g, &id("e")), None);
        assert!(matches!(
            check_enable(&g, &id("b")).expect_err("cycle").first(),
            Some(Problem::Cycle(path)) if path.first() == Some(&id("b"))
        ));
        // A diamond is not a cycle.
        let diamond = graph(&[
            ("top", node("1.0.0", true, &[("left", "*"), ("right", "*")])),
            ("left", node("1.0.0", true, &[("bottom", "*")])),
            ("right", node("1.0.0", true, &[("bottom", "*")])),
            ("bottom", node("1.0.0", true, &[])),
        ]);
        for name in ["top", "left", "right", "bottom"] {
            assert_eq!(find_cycle(&diamond, &id(name)), None, "{name}");
        }
        assert_eq!(
            start_order(&diamond),
            [id("bottom"), id("left"), id("right"), id("top")]
        );
        // A self-loop (only constructible by hand: manifests refuse it).
        let selfish = graph(&[("s", node("1.0.0", true, &[("s", "*")]))]);
        assert_eq!(find_cycle(&selfish, &id("s")), Some(vec![id("s"), id("s")]));
        assert!(start_order(&selfish).is_empty());
    }

    #[test]
    fn stopping_is_refused_while_enabled_dependents_exist() {
        let g = graph(&[
            ("base", node("1.0.0", true, &[])),
            ("on1", node("1.0.0", true, &[("base", "*")])),
            ("on2", node("1.0.0", true, &[("base", "^1")])),
            ("off", node("1.0.0", false, &[("base", "*")])),
        ]);
        assert_eq!(
            check_stop(&g, &id("base")),
            Err(vec![
                Problem::EnabledDependent {
                    dependent: id("on1")
                },
                Problem::EnabledDependent {
                    dependent: id("on2")
                },
            ])
        );
        assert_eq!(check_stop(&g, &id("on1")), Ok(()));
        let error = to_error(
            &id("base"),
            "disable",
            &check_stop(&g, &id("base")).expect_err("dependents"),
        );
        let text = error.to_string();
        assert!(
            text.contains("on1") && text.contains("on2") && !text.contains("off"),
            "{text}"
        );
        assert_eq!(error.status(), 409);
    }

    #[test]
    fn replacing_a_version_keeps_dependents_satisfied() {
        let g = graph(&[
            ("base", node("1.4.0", true, &[])),
            ("app", node("1.0.0", true, &[("base", "^1.2")])),
            ("idle", node("1.0.0", false, &[("base", "^1.4")])),
            ("util", node("1.0.0", true, &[])),
        ]);
        // A compatible upgrade is fine.
        assert_eq!(
            check_replace(&g, &id("base"), node("1.9.0", true, &[])),
            Ok(())
        );
        // A breaking upgrade (or a rollback below the range) breaks `app`, not `idle`.
        for version in ["2.0.0", "1.1.0"] {
            assert_eq!(
                check_replace(&g, &id("base"), node(version, true, &[])),
                Err(vec![Problem::BreaksDependent {
                    dependent: id("app"),
                    requirement: VersionReq::parse("^1.2").expect("req"),
                }]),
                "{version}"
            );
        }
        // An upgrade that will not run (needs review) breaks every enabled dependent.
        assert!(check_replace(&g, &id("base"), node("1.5.0", false, &[])).is_err());
        // The new version's own dependencies must be met if it is to run…
        assert!(matches!(
            check_replace(&g, &id("util"), node("1.1.0", true, &[("ghost", "*")]))
                .expect_err("missing")
                .as_slice(),
            [Problem::Missing { .. }]
        ));
        // …but not if it is installed disabled.
        assert_eq!(
            check_replace(&g, &id("util"), node("1.1.0", false, &[("ghost", "*")])),
            Ok(())
        );
        // A new version may not close a cycle.
        assert!(matches!(
            check_replace(&g, &id("base"), node("1.5.0", true, &[("app", "*")]))
                .expect_err("cycle")
                .first(),
            Some(Problem::Cycle(_))
        ));
        // A fresh install is a replacement of nothing.
        assert_eq!(
            check_replace(&g, &id("fresh"), node("0.1.0", false, &[("base", "^1")])),
            Ok(())
        );
    }

    #[test]
    fn start_order_puts_dependencies_first_and_skips_the_unstartable() {
        let g = graph(&[
            ("a", node("1.0.0", true, &[("b", "*")])),
            ("b", node("1.0.0", true, &[("c", "*")])),
            ("c", node("1.0.0", true, &[])),
            ("x", node("1.0.0", true, &[("y", "*")])),
            ("y", node("1.0.0", true, &[("x", "*")])),
            ("z", node("1.0.0", false, &[])),
            ("w", node("1.0.0", true, &[("z", "*"), ("ghost", "*")])),
        ]);
        let order = start_order(&g);
        assert_eq!(order, [id("c"), id("w"), id("b"), id("a")]);
    }

    #[test]
    fn problems_read_well() {
        let text = [
            Problem::NotInstalled { id: id("a") },
            Problem::Missing {
                dependency: id("b"),
                requirement: VersionReq::parse("^1").expect("req"),
            },
            Problem::Disabled {
                dependency: id("c"),
            },
            Problem::OutOfRange {
                dependency: id("d"),
                requirement: VersionReq::parse("^2").expect("req"),
                installed: Version::new(1, 0, 0),
            },
            Problem::Cycle(vec![id("e"), id("f"), id("e")]),
            Problem::EnabledDependent { dependent: id("g") },
            Problem::BreaksDependent {
                dependent: id("h"),
                requirement: VersionReq::parse("^3").expect("req"),
            },
        ]
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
        for needle in [
            "`a` is not installed",
            "requires `b` ^1",
            "`c`, which is not enabled",
            "but 1.0.0 is active",
            "`e` -> `f` -> `e`",
            "`g` depends on it",
            "enabled `h` requires it ^3",
        ] {
            assert!(text.contains(needle), "{text} lacks {needle}");
        }
    }
}
