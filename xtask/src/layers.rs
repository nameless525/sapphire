//! `cargo xtask check-layers`: enforces `xtask/layers.toml` (spec §4.1, rules R1 and R8)
//! against Cargo metadata and the resolved app trees, so it never compiles the crates it checks.
//!
//! The checked crates are the *local* packages: workspace members plus every path dependency
//! outside the workspace (vendored crates, code in this repository). Git dependencies are
//! third-party code fetched like registry crates: `deny.toml`'s `[sources]` admits each one,
//! and the tool-only and dev-only lists below police their reach as they do any registry
//! crate's. Checked:
//!
//! - Every local package is placed, and every placement names a local package.
//! - Dependencies between local packages follow the placements: runtime crates depend
//!   only on lower layers, or on the same layer through an `[allow]` edge; apps and
//!   dev-only crates depend on runtime crates; only apps reach dev-only crates, and only
//!   through a direct optional dependency, as does a runtime crate through an `[allow]` edge
//!   (the stage, whose `dev` an app's own turns on); nothing depends on a tool or an app. An
//!   edge counts even when it runs through registry crates or unplaced local packages.
//! - No `tool_only_dependencies` crate is reachable from a shipping (runtime, app or
//!   dev-only) package through normal dependencies, including through tools. Build-
//!   dependency subtrees (cmake, bindgen, ...) run on the build host and never ship, so
//!   they are not followed.
//! - No `dev_only_dependencies` crate (the overlay's egui, hot reload's file watching) is
//!   reachable from a runtime or app package except through a dev-only crate, so a build
//!   without the app's `dev` feature never links one. Nor does such a build turn on one of its `features`.
//! - No crate `[distribution_without]` names for an app is in the tree of its store build or its playtest
//!   build, on any platform we ship (M7 ED13). `cargo xtask check-shipped` holds what was built to the same.
//! - Every feature a local package declares is listed in its placement, and every listed
//!   feature exists (R8: runtime features select platform or backend; dev tooling enters
//!   through apps and dev-only crates).
//! - No crate in `[simulation]` reaches a `forbidden` crate through normal dependencies, so a
//!   replay job builds quickly and runs with no window or GPU (M2 D1). Each has a `clippy.toml`
//!   banning what breaks determinism: the same file in all of them, and holding every ban in
//!   the workspace's, since clippy reads the nearest file instead of adding them up. A crate
//!   outside `[simulation]` that has one, as `sapphire_contact_solver` does, holds the same.
//! - No crate in `[cooker]` reaches a `forbidden` crate through normal dependencies: the renderer
//!   and the world would cost a cook after every shader edit (M1 A8's follow-up), and a collision
//!   library has no business there (M2 D3). Each has a `clippy.toml` banning std's
//!   transcendentals, so its bytes don't depend on the OS, and holding every ban in the
//!   workspace's (M4 C3).
//! - Only the crates `[private]` names for a crate may declare a dependency on it, of any kind: the raw
//!   bindings to a C++ library belong to the one crate that wraps them (ADR 0005), and a test that called
//!   past the wrapper would pin what the wrapper is free to change.
//! - No crate in `[solvers]` reaches another through normal or build dependencies, by any path, an `[allow]` edge
//!   or not.
//!   A solver takes plain data and gives plain data, and what needs two of them sits above both (ADR 0006).
//!   Nor does one reach a crate that `[solvers]` forbids: the ground, which is asked by whoever runs a solver.
//! - A crate that names 12 or more local crates (normal dependencies, not optional ones) has them all listed in
//!   `[names]`. Any crate may have a list, and then it names every one that's on it.
//! - Each type in `[types]` is defined by the crate it names and by no other: what two crates must agree on has one
//!   home, and a copy is no dependency that a layer could show (ADR 0006).
//! - Each file in `[lines]` is no longer than its ceiling, without its tests, and not far under it.
//!
//! Dev-dependencies are exempt from every other rule: tests never ship, and test-support tool
//! crates (`en_testkit` in the spec) exist to be dev-depended on. The resolve graph is
//! taken with `--all-features` for every platform, so optional and target-specific
//! dependencies are covered too.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use serde::Deserialize;

use crate::workspace;

mod lines;
mod types;

/// From how many local crates named a crate needs them listed in `[names]`.
const MANY: usize = 12;

/// Where a crate sits, from `layers.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Ships in the engine; may depend only on lower layers.
    Runtime { layer: u8 },
    /// A shipping binary; may depend on runtime crates, and on dev-only crates through
    /// optional dependencies.
    App,
    /// Ships only in development builds (debug overlay, live link): an app enables it
    /// through an optional dependency. May depend on runtime and other dev-only crates.
    DevOnly,
    /// Never shipped; may depend on anything, but nothing may depend on it.
    Tool,
}

/// One `[crates]` entry: a placement and the features the crate may declare.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawEntry")]
pub struct Entry {
    pub placement: Placement,
    pub features: BTreeSet<String>,
}

/// `{ kind = "...", layer = N, features = [...] }` as written; validated into an [`Entry`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    kind: Kind,
    layer: Option<u8>,
    #[serde(default)]
    features: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Runtime,
    App,
    DevOnly,
    Tool,
}

impl TryFrom<RawEntry> for Entry {
    type Error = &'static str;

    fn try_from(raw: RawEntry) -> Result<Self, Self::Error> {
        let placement = match (raw.kind, raw.layer) {
            (Kind::Runtime, Some(layer)) => Placement::Runtime { layer },
            (Kind::Runtime, None) => return Err("runtime crates need a `layer`"),
            (Kind::App | Kind::DevOnly | Kind::Tool, Some(_)) => {
                return Err("only runtime crates have a `layer`");
            }
            (Kind::App, None) => Placement::App,
            (Kind::DevOnly, None) => Placement::DevOnly,
            (Kind::Tool, None) => Placement::Tool,
        };
        Ok(Self { placement, features: raw.features })
    }
}

impl Placement {
    /// Whether the crate ends up in a binary we hand to players or testers.
    fn ships(self) -> bool {
        self != Self::Tool
    }
}

impl fmt::Display for Placement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime { layer } => write!(f, "L{layer}"),
            Self::App => f.write_str("app"),
            Self::DevOnly => f.write_str("dev-only"),
            Self::Tool => f.write_str("tool"),
        }
    }
}

/// The parsed `xtask/layers.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    crates: BTreeMap<String, Entry>,
    #[serde(default)]
    allow: Allow,
    #[serde(default)]
    tool_only_dependencies: ToolOnlyDependencies,
    #[serde(default)]
    dev_only_dependencies: DevOnlyDependencies,
    /// By app, the crates its distribution builds must not link.
    #[serde(default)]
    distribution_without: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    simulation: Simulation,
    #[serde(default)]
    cooker: Cooker,
    /// `[private]`: a crate, and the only crates that may depend on it.
    #[serde(default)]
    private: BTreeMap<String, Vec<String>>,
    /// Required, though it may be empty: a merge that loses the table would lose the rule with it.
    solvers: Solvers,
    /// `[names]`: which local crates each crate with many names.
    #[serde(default)]
    names: BTreeMap<String, BTreeSet<String>>,
    /// `[lines]`: how long a source file may be, by its path from the root.
    #[serde(default)]
    lines: BTreeMap<String, usize>,
    /// `[types]`: the only crate that may define a type of that name.
    #[serde(default)]
    types: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Allow {
    /// Same-layer dependencies, as `[from, to]` pairs.
    #[serde(default)]
    edges: Vec<(String, String)>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolOnlyDependencies {
    #[serde(default)]
    crates: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct DevOnlyDependencies {
    #[serde(default)]
    crates: Vec<String>,
    /// `crate/feature`s that no app turns on in a distribution build.
    #[serde(default)]
    features: Vec<String>,
}

/// `[simulation]`: the crates a replay job links, and what they must never reach.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Simulation {
    #[serde(default)]
    crates: Vec<String>,
    /// Tools that run the simulation headless: held to `forbidden`, with no clippy.toml of their own.
    #[serde(default)]
    runners: Vec<String>,
    #[serde(default)]
    forbidden: Vec<String>,
}

/// `[cooker]`: the content tool, and what it must never link.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cooker {
    #[serde(default)]
    crates: Vec<String>,
    #[serde(default)]
    forbidden: Vec<String>,
}

/// `[solvers]`: the crates that solve one thing each and never see each other, and the crates none of them may see.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Solvers {
    crates: Vec<String>,
    forbidden: Vec<String>,
}

impl Config {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        Ok(toml::from_str(text)?)
    }

    fn placement(&self, name: &str) -> Option<Placement> {
        self.crates.get(name).map(|entry| entry.placement)
    }
}

/// The workspace's crates, by what `layers.toml` says of them.
pub struct Crates {
    pub ours: BTreeSet<String>,
    /// `[simulation]`'s.
    pub steps: BTreeSet<String>,
    /// Those, and every other crate of ours that one of them links.
    pub simulation: BTreeSet<String>,
    /// What runs the simulation with nothing that draws.
    pub runners: BTreeSet<String>,
}

pub fn crates() -> anyhow::Result<Crates> {
    let path = workspace::root().join("xtask/layers.toml");
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let config = Config::parse(&text).with_context(|| format!("invalid {}", path.display()))?;
    let simulation = simulation_links(&config, &metadata()?)?;
    Ok(Crates {
        ours: config.crates.into_keys().collect(),
        steps: config.simulation.crates.into_iter().collect(),
        simulation,
        runners: config.simulation.runners.into_iter().collect(),
    })
}

/// `[simulation]`'s crates and all of ours they link through normal dependencies: what those work out, `sapphire_math`
/// say, may reach a checksum too.
fn simulation_links(config: &Config, metadata: &Metadata) -> anyhow::Result<BTreeSet<String>> {
    let graph = Graph::of(metadata)?;
    let mut links = BTreeSet::new();
    for name in &config.simulation.crates {
        links.insert(name.clone());
        let package = metadata.packages.iter().find(|package| package.is_local() && package.name == *name);
        let package = package.with_context(|| format!("[simulation] lists `{name}`, which isn't here"))?;
        graph.search(
            &package.id,
            |dep| !dep.is_normal(),
            |id, _| {
                links.extend(
                    graph.packages.get(id).filter(|package| package.is_local()).map(|p| p.name.clone()),
                );
                true
            },
        );
    }
    Ok(links)
}

fn metadata() -> anyhow::Result<Metadata> {
    let json =
        workspace::output(workspace::cargo("metadata").args(["--format-version", "1", "--all-features"]))?;
    serde_json::from_str(&json).context("unexpected `cargo metadata` output")
}

/// The subset of `cargo metadata --format-version 1` output the check reads.
#[derive(Debug, Deserialize)]
pub struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
    resolve: Option<Resolve>,
}

#[derive(Debug, Deserialize)]
struct Package {
    id: String,
    name: String,
    /// `None` for path packages; `registry+…`, `sparse+…` or `git+…` otherwise.
    source: Option<String>,
    #[serde(default)]
    manifest_path: PathBuf,
    #[serde(default)]
    features: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    dependencies: Vec<Declaration>,
}

impl Package {
    /// Path packages: ours, or vendored into the repository. Git packages are third-party.
    fn is_local(&self) -> bool {
        self.source.is_none()
    }

    /// Whether every normal dependency on package `name` is declared optional.
    fn depends_optionally_on(&self, name: &str) -> bool {
        let mut normal = self.dependencies.iter().filter(|d| d.name == name && d.kind.is_none());
        normal.next().is_some_and(|first| first.optional && normal.all(|d| d.optional))
    }
}

/// A dependency as the manifest declares it.
#[derive(Debug, Deserialize)]
struct Declaration {
    /// The package name, even when the dependency is renamed.
    name: String,
    /// `null` for normal dependencies, else `"dev"` or `"build"`.
    kind: Option<String>,
    #[serde(default)]
    optional: bool,
}

#[derive(Debug, Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Debug, Deserialize)]
struct Node {
    id: String,
    #[serde(default)]
    deps: Vec<NodeDep>,
}

#[derive(Debug, Deserialize)]
struct NodeDep {
    pkg: String,
    #[serde(default)]
    dep_kinds: Vec<DepKindInfo>,
}

#[derive(Debug, Deserialize)]
struct DepKindInfo {
    /// `null` for normal dependencies, else `"dev"` or `"build"`.
    kind: Option<String>,
}

impl NodeDep {
    fn is_normal(&self) -> bool {
        // Cargo older than 1.41 omitted `dep_kinds`; treat that as normal.
        self.dep_kinds.is_empty() || self.dep_kinds.iter().any(|k| k.kind.is_none())
    }

    fn is_dev_only(&self) -> bool {
        !self.dep_kinds.is_empty() && self.dep_kinds.iter().all(|k| k.kind.as_deref() == Some("dev"))
    }
}

/// One broken rule.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Violation {
    Unplaced {
        krate: String,
        member: bool,
    },
    NotLocal {
        krate: String,
    },
    BadAllowEdge {
        from: String,
        to: String,
    },
    /// `via` lists the packages between `from` and `to`; empty for a direct dependency.
    Dependency {
        from: String,
        from_placement: Placement,
        to: String,
        to_placement: Placement,
        via: Vec<String>,
    },
    ToolOnlyReachable {
        krate: String,
        dependency: String,
        path: Vec<String>,
    },
    DevOnlyReachable {
        krate: String,
        dependency: String,
        path: Vec<String>,
    },
    UnlistedFeature {
        krate: String,
        feature: String,
    },
    MissingFeature {
        krate: String,
        feature: String,
    },
    SimulationCrateUnplaced {
        krate: String,
    },
    SimulationReachable {
        krate: String,
        dependency: String,
        path: Vec<String>,
    },
    SimulationClippy {
        krate: String,
        problem: String,
    },
    CookerReachable {
        krate: String,
        dependency: String,
        path: Vec<String>,
    },
    CookerClippy {
        krate: String,
        problem: String,
    },
    PrivateUnplaced {
        krate: String,
    },
    PrivateDependency {
        krate: String,
        dependency: String,
        owners: Vec<String>,
    },
    SolverUnplaced {
        krate: String,
    },
    SolverReachable {
        krate: String,
        dependency: String,
        path: Vec<String>,
    },
    SolverForbidden {
        krate: String,
        dependency: String,
        path: Vec<String>,
    },
    NamesUnplaced {
        krate: String,
    },
    NamesMissing {
        krate: String,
        names: Vec<String>,
    },
    NamesNew {
        krate: String,
        dependency: String,
    },
    NamesGone {
        krate: String,
        dependency: String,
    },
    LinesFileMissing {
        file: String,
    },
    LinesOffStep {
        file: String,
        ceiling: usize,
        step: usize,
    },
    LinesOver {
        file: String,
        lines: usize,
        ceiling: usize,
    },
    LinesUnder {
        file: String,
        lines: usize,
        ceiling: usize,
        lower: usize,
    },
    TypeElsewhere {
        name: String,
        krate: String,
        home: String,
    },
    TypeGone {
        name: String,
        home: String,
    },
}

// Sorting violations groups them by kind, then by crate.
impl PartialOrd for Placement {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Placement {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let key = |p: &Self| match *p {
            Self::Runtime { layer } => (0, layer),
            Self::App => (1, 0),
            Self::DevOnly => (2, 0),
            Self::Tool => (3, 0),
        };
        key(self).cmp(&key(other))
    }
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unplaced { krate, member: true } => {
                write!(
                    f,
                    "`{krate}` is a workspace member but has no placement in [crates]. If it solves one thing from \
                     plain data, list it in [solvers] too"
                )
            }
            Self::Unplaced { krate, member: false } => write!(
                f,
                "`{krate}` is a path dependency (a vendored crate) but has no placement in [crates]"
            ),
            Self::NotLocal { krate } => write!(
                f,
                "[crates] places `{krate}`, which is neither a workspace member nor a path or git dependency"
            ),
            Self::BadAllowEdge { from, to } => {
                write!(
                    f,
                    "[allow] edge `{from}` -> `{to}` must join two runtime crates in the same layer, or a \
                     runtime crate to a dev-only one"
                )
            }
            Self::Dependency { from, from_placement, to, to_placement, via } => {
                write!(f, "`{from}` ({from_placement}) depends on `{to}` ({to_placement})")?;
                if !via.is_empty() {
                    write!(f, " through {}", via.join(" -> "))?;
                }
                write!(f, ": {}", rule(*from_placement, *to_placement))
            }
            Self::ToolOnlyReachable { krate, dependency, path } => write!(
                f,
                "tool-only crate `{dependency}` is in the dependency tree of `{krate}`: {}",
                path.join(" -> ")
            ),
            Self::DevOnlyReachable { krate, dependency, path } => write!(
                f,
                "dev-only crate `{dependency}` is in the dependency tree of `{krate}` outside any dev-only \
                 crate, so builds without `dev` would link it (R8): {}",
                path.join(" -> ")
            ),
            Self::UnlistedFeature { krate, feature } => write!(
                f,
                "`{krate}` declares feature `{feature}`, which its [crates] entry doesn't list: runtime \
                 features select platform or backend only; dev tooling enters through apps and \
                 dev-only crates (R8)"
            ),
            Self::MissingFeature { krate, feature } => {
                write!(f, "[crates] lists feature `{feature}` for `{krate}`, which doesn't declare it")
            }
            Self::SimulationCrateUnplaced { krate } => {
                write!(f, "[simulation] lists `{krate}`, which [crates] doesn't place")
            }
            Self::SimulationReachable { krate, dependency, path } => write!(
                f,
                "`{dependency}` is in the dependency tree of the simulation's `{krate}`, so a replay job \
                 would build it: {}",
                path.join(" -> ")
            ),
            Self::SimulationClippy { krate, problem } => {
                write!(f, "`{krate}`'s clippy.toml {problem}")
            }
            Self::CookerClippy { krate, problem } => {
                write!(f, "the content tool `{krate}`'s clippy.toml {problem}")
            }
            Self::CookerReachable { krate, dependency, path } => write!(
                f,
                "`{dependency}` is in the dependency tree of the content tool `{krate}`: {}",
                path.join(" -> ")
            ),
            Self::PrivateUnplaced { krate } => {
                write!(f, "[private] lists `{krate}`, which [crates] doesn't place")
            }
            Self::PrivateDependency { krate, dependency, owners } => write!(
                f,
                "`{krate}` depends on `{dependency}`, which [private] keeps to `{}`",
                owners.join("`, `")
            ),
            Self::SolverUnplaced { krate } => {
                write!(f, "[solvers] lists `{krate}`, which [crates] doesn't place")
            }
            Self::SolverReachable { krate, dependency, path } => write!(
                f,
                "the solver `{krate}` reaches the solver `{dependency}`: {}. Solvers never see each other: move \
                 what both need into a data crate below them, or join them in the crate above",
                path.join(" -> ")
            ),
            Self::SolverForbidden { krate, dependency, path } => write!(
                f,
                "the solver `{krate}` reaches `{dependency}`, which [solvers] forbids: {}. A solver takes plain data: \
                 let whoever runs it hand it what it needs from there",
                path.join(" -> ")
            ),
            Self::NamesUnplaced { krate } => {
                write!(f, "[names] has a list for `{krate}`, which [crates] doesn't place")
            }
            Self::NamesMissing { krate, names } => write!(
                f,
                "`{krate}` now names {} workspace crates, and from {MANY} on they're listed in [names]. Does the \
                 newest belong behind one that's already there? If not, list them: {}",
                names.len(),
                names.join(", ")
            ),
            Self::NamesNew { krate, dependency } => write!(
                f,
                "`{krate}` names `{dependency}`, which isn't in its list in [names]. Does it belong behind a crate \
                 that's already there? If not, add it and say why in the change"
            ),
            Self::NamesGone { krate, dependency } => write!(
                f,
                "[names] lists `{dependency}` for `{krate}`, which doesn't name it: take it out, so that it can't \
                 come back unseen"
            ),
            Self::LinesFileMissing { file } => write!(
                f,
                "[lines] lists `{file}`, which can't be read. If it moved, give its new place. If it was split, give each \
                 part an entry"
            ),
            Self::LinesOffStep { file, ceiling, step } => {
                write!(f, "[lines] gives `{file}` {ceiling}, which isn't a multiple of {step}")
            }
            Self::LinesOver { file, lines, ceiling } => write!(
                f,
                "`{file}` has {lines} lines without its tests, over its {ceiling} in [lines]. Put what the new \
                 lines do in a module of its own, and leave the call here"
            ),
            Self::LinesUnder { file, lines, ceiling, lower } => write!(
                f,
                "`{file}` has {lines} lines without its tests, well under its {ceiling} in [lines]: lower it to \
                 {lower}"
            ),
            Self::TypeElsewhere { name, krate, home } => write!(
                f,
                "`{krate}` defines a `{name}` of its own, and [types] keeps that to `{home}`: use that one, or give yours \
                 the name of what it is"
            ),
            Self::TypeGone { name, home } => write!(
                f,
                "[types] gives `{name}` to `{home}`, which doesn't define it. If it moved, give its new home"
            ),
        }
    }
}

/// The rule a dependency from `from` to `to` breaks.
fn rule(from: Placement, to: Placement) -> &'static str {
    match (from, to) {
        (_, Placement::Tool) => "nothing may depend on a tool (R1)",
        (_, Placement::App) => "nothing may depend on an app",
        (Placement::App, Placement::DevOnly) => {
            "apps may reach a dev-only crate only through a direct optional dependency (R8)"
        }
        (_, Placement::DevOnly) => {
            "only apps may depend on dev-only crates, or a runtime crate named by an [allow] edge, through a \
             direct optional dependency (R8)"
        }
        (Placement::Runtime { layer: a }, Placement::Runtime { layer: b }) if a == b => {
            "same-layer dependencies need an [allow] edge"
        }
        _ => "runtime crates may depend only on lower layers (R1)",
    }
}

/// Runs `cargo metadata` on the workspace and checks it, printing every violation.
pub fn run() -> anyhow::Result<()> {
    let config_path = workspace::root().join("xtask/layers.toml");
    let config = std::fs::read_to_string(&config_path)
        .with_context(|| format!("failed to read {}", config_path.display()))?;
    let config = Config::parse(&config).with_context(|| format!("invalid {}", config_path.display()))?;

    let metadata = metadata()?;

    let mut violations = check(&config, &metadata)?;
    violations.extend(check_simulation_clippy_files(&config, &workspace::root())?);
    violations.extend(check_cooker_clippy_files(&config, &workspace::root())?);
    violations.extend(lines::check_files(&config, &workspace::root())?);
    violations.extend(types::check_files(&config, &metadata)?);
    if violations.is_empty() {
        check_app_trees(&config)?;
        eprintln!("check-layers: {} crates placed, no violations", config.crates.len());
        return Ok(());
    }
    for violation in &violations {
        eprintln!("error: {violation}");
    }
    bail!(
        "{} layering violation(s); see xtask/layers.toml, docs/adr/0001-crate-layering.md and \
         docs/adr/0006-how-subsystems-join.md",
        violations.len()
    )
}

/// The all-features resolve tells which edges exist, but only Cargo's scoped resolve
/// tells whether an app's normal dependencies enable them in a distribution build.
fn check_app_trees(config: &Config) -> anyhow::Result<()> {
    for app in config.distribution_without.keys() {
        if config.placement(app) != Some(Placement::App) {
            bail!("[distribution_without] names `{app}`, which isn't an app");
        }
    }
    for (app, entry) in &config.crates {
        if entry.placement != Placement::App {
            continue;
        }
        for target in [
            "aarch64-apple-darwin",
            "aarch64-apple-ios",
            "aarch64-apple-ios-sim",
            "aarch64-linux-android",
            "x86_64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
        ] {
            for playtest in [false, true] {
                if playtest && !entry.features.contains("playtest") {
                    continue;
                }
                let mut tree = workspace::cargo("tree");
                tree.args([
                    "-p",
                    app,
                    "--target",
                    target,
                    "-e",
                    "normal,no-proc-macro",
                    "--prefix",
                    "depth",
                    "--format",
                    "|{p}|{f}",
                ]);
                if playtest {
                    tree.args(["--features", "playtest"]);
                }
                let output = workspace::output(&mut tree)?;
                check_app_tree(config, app, &output, playtest)
                    .with_context(|| format!("{app} on {target}, playtest={playtest}"))?;
            }
        }
    }
    Ok(())
}

/// Each line is depth, package and enabled features. A repeated subtree may end in (*).
fn check_app_tree(config: &Config, app: &str, tree: &str, playtest: bool) -> anyhow::Result<()> {
    let mut path = Vec::new();
    for line in tree.lines().filter(|line| !line.is_empty()) {
        let (depth, package) = line.split_once('|').context("missing cargo tree depth")?;
        let depth: usize = depth.trim().parse()?;
        let (package, features) = package.rsplit_once('|').context("missing cargo tree features")?;
        let name = package.split_whitespace().next().context("missing package name")?;
        if depth > path.len() || (depth == 0 && name != app) {
            bail!("unexpected cargo tree row {line}");
        }
        path.truncate(depth);
        path.push(format!("{name}[{}]", features.trim_end_matches(" (*)")));
        if (config.placement(name) == Some(Placement::DevOnly) && !(playtest && name == "sapphire_playtest"))
            || config.dev_only_dependencies.crates.iter().any(|excluded| excluded == name)
        {
            bail!("development dependency in a distribution build (R8): {}", path.join(" -> "));
        }
        for held in &config.dev_only_dependencies.features {
            let (krate, feature) = held.split_once('/').context("a dev-only feature is `crate/feature`")?;
            if krate == name && features.trim_end_matches(" (*)").split(',').any(|on| on == feature) {
                bail!("development feature {held} in a distribution build (R8): {}", path.join(" -> "));
            }
        }
        if config
            .distribution_without
            .get(app)
            .is_some_and(|refused| refused.iter().any(|other| other == name))
        {
            bail!("a distribution build of {app} goes without {name}: {}", path.join(" -> "));
        }
    }
    if path.is_empty() {
        bail!("no cargo tree for {app}");
    }
    Ok(())
}

/// Arithmetic reviewed for both deterministic simulation and reproducible cooks.
const VECTOR_BANS: [&str; 13] = [
    "glam::Vec2::rotate_angle",
    "glam::Vec3::rotate_axis",
    "glam::Vec3A::rotate_axis",
    "glam::Quat::is_normalized",
    "glam::Quat::mul_quat",
    "glam::Vec4::dot_into_vec",
    "glam::Vec4::is_normalized",
    "glam::Vec4::distance",
    "glam::Vec4::distance_squared",
    "glam::Vec4::mul_add",
    "glam::Vec3A::distance",
    "glam::Vec3A::distance_squared",
    "glam::Vec3A::mul_add",
];

const SIMULATION_TYPES: [&str; 4] = [
    "std::collections::HashMap",
    "std::collections::HashSet",
    "std::hash::RandomState",
    "std::hash::DefaultHasher",
];

struct Bans {
    methods: BTreeSet<String>,
    types: BTreeSet<String>,
}

fn bans(text: &str) -> anyhow::Result<Bans> {
    #[derive(Deserialize)]
    struct ClippyFile {
        #[serde(default, rename = "disallowed-methods")]
        methods: Vec<Ban>,
        #[serde(default, rename = "disallowed-types")]
        types: Vec<Ban>,
    }
    #[derive(Deserialize)]
    struct Ban {
        path: String,
    }
    let file: ClippyFile = toml::from_str(text)?;
    Ok(Bans {
        methods: file.methods.into_iter().map(|ban| ban.path).collect(),
        types: file.types.into_iter().map(|ban| ban.path).collect(),
    })
}

/// Reads the workspace's clippy.toml, each simulation crate's and solver's and that of any other crate that has one, and
/// checks them. A solver holds the simulation's bans whether or not the simulation links it: what it gives has to be the
/// same bits for the same calls.
fn check_simulation_clippy_files(config: &Config, root: &Path) -> anyhow::Result<Vec<Violation>> {
    let workspace_path = root.join("clippy.toml");
    let workspace = std::fs::read_to_string(&workspace_path)
        .with_context(|| format!("failed to read {}", workspace_path.display()))?;
    let solvers = config.solvers.crates.iter().filter(|name| !config.simulation.crates.contains(name));
    let listed: Vec<&String> = config.simulation.crates.iter().chain(solvers).collect();
    let folder = root.join("crates");
    let mut others = Vec::new();
    for entry in std::fs::read_dir(&folder).with_context(|| format!("failed to read {}", folder.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !listed.contains(&&name) && entry.path().join("clippy.toml").is_file() {
            others.push(name);
        }
    }
    others.sort();
    let crates: Vec<(&str, Option<String>)> = listed
        .into_iter()
        .chain(&others)
        .map(|name| (name.as_str(), std::fs::read_to_string(folder.join(name).join("clippy.toml")).ok()))
        .collect();
    check_simulation_clippy(&workspace, &crates)
}

/// Each crate must have a clippy.toml (`None` if not), holding every ban in the workspace's, and
/// the same bytes as the first crate's, so a ban can't quietly go missing from one. `crates` are those of
/// `[simulation]` and `[solvers]`, which need one, and any other that has one: it replaces the workspace's.
fn check_simulation_clippy(
    workspace: &str,
    crates: &[(&str, Option<String>)],
) -> anyhow::Result<Vec<Violation>> {
    let mut required = bans(workspace).context("the workspace's clippy.toml")?;
    required.types.extend(SIMULATION_TYPES.map(str::to_owned));
    required.methods.extend(VECTOR_BANS.map(str::to_owned));
    let mut first: Option<(&str, &str)> = None;
    let mut violations = Vec::new();
    for (krate, text) in crates {
        let mut problem = |problem: String| {
            violations.push(Violation::SimulationClippy { krate: (*krate).to_owned(), problem });
        };
        let Some(text) = text else {
            problem(
                "is missing: a crate in [simulation] or [solvers] bans what breaks determinism".to_owned(),
            );
            continue;
        };
        let found = bans(text).with_context(|| format!("`{krate}`'s clippy.toml"))?;
        for missing in
            required.methods.difference(&found.methods).chain(required.types.difference(&found.types))
        {
            problem(format!("doesn't ban `{missing}`"));
        }
        match first {
            None => first = Some((krate, text)),
            Some((other, its_text)) if its_text != text => {
                problem(format!("differs from `{other}`'s: every crate that has one holds the same file"));
            }
            Some(_) => {}
        }
    }
    Ok(violations)
}

/// Reads the workspace's clippy.toml and each content tool's, and checks them.
fn check_cooker_clippy_files(config: &Config, root: &Path) -> anyhow::Result<Vec<Violation>> {
    let workspace_path = root.join("clippy.toml");
    let workspace = std::fs::read_to_string(&workspace_path)
        .with_context(|| format!("failed to read {}", workspace_path.display()))?;
    let crates: Vec<(&str, Option<String>)> = config
        .cooker
        .crates
        .iter()
        .map(|name| {
            (name.as_str(), std::fs::read_to_string(root.join("tools").join(name).join("clippy.toml")).ok())
        })
        .collect();
    check_cooker_clippy(&workspace, &crates)
}

/// What a content tool's clippy.toml must ban besides the workspace's bans: std's transcendentals,
/// which round by each platform's C library, so a cook's bytes would depend on the OS, and glam's SIMD
/// arithmetic that rounds differently on NEON and SSE2, so they'd depend on the architecture (spec
/// §5.27, "Reproducible cooks"; M4 C6).
const COOKER_BANS: [&str; 15] = [
    "f32::sin",
    "f32::cos",
    "f32::sin_cos",
    "f32::tan",
    "f32::atan2",
    "f32::exp",
    "f32::powf",
    "f32::powi",
    "f32::hypot",
    "f32::cbrt",
    "glam::Mat4::inverse",
    "glam::Quat::mul_vec3",
    "glam::Quat::normalize",
    "glam::Vec3A::cross",
    "glam::Vec4::dot",
];

/// Each content tool must have a clippy.toml (`None` if not), holding every ban in the workspace's
/// and [`COOKER_BANS`].
fn check_cooker_clippy(workspace: &str, crates: &[(&str, Option<String>)]) -> anyhow::Result<Vec<Violation>> {
    let mut required = bans(workspace).context("the workspace's clippy.toml")?.methods;
    required.extend(VECTOR_BANS.map(str::to_owned));
    required.extend(COOKER_BANS.map(str::to_owned));
    let mut violations = Vec::new();
    for (krate, text) in crates {
        let mut problem = |problem: String| {
            violations.push(Violation::CookerClippy { krate: (*krate).to_owned(), problem });
        };
        let Some(text) = text else {
            problem("is missing: the cooker bans what rounds by platform".to_owned());
            continue;
        };
        let bans = bans(text).with_context(|| format!("`{krate}`'s clippy.toml"))?.methods;
        for missing in required.difference(&bans) {
            problem(format!("doesn't ban `{missing}`"));
        }
    }
    Ok(violations)
}

/// Checks `metadata` against `config`, returning violations sorted and deduplicated.
pub fn check(config: &Config, metadata: &Metadata) -> anyhow::Result<Vec<Violation>> {
    let resolve = metadata.resolve.as_ref().context("`cargo metadata` output has no resolve graph")?;
    let graph = Graph::of(metadata)?;

    let members: BTreeSet<&str> = metadata.workspace_members.iter().map(String::as_str).collect();
    // Only packages in the resolve graph count; `packages` may list more.
    let local: Vec<&Package> = resolve
        .nodes
        .iter()
        .map(|node| graph.package(&node.id))
        .collect::<anyhow::Result<Vec<_>>>()?
        .into_iter()
        .filter(|package| members.contains(package.id.as_str()) || package.is_local())
        .collect();
    let local_names: BTreeSet<&str> = local.iter().map(|p| p.name.as_str()).collect();

    let mut violations = Vec::new();
    for package in &local {
        if !config.crates.contains_key(&package.name) {
            let member = members.contains(package.id.as_str());
            violations.push(Violation::Unplaced { krate: package.name.clone(), member });
        }
    }
    for name in config.crates.keys() {
        if !local_names.contains(name.as_str()) {
            violations.push(Violation::NotLocal { krate: name.clone() });
        }
    }
    for (from, to) in &config.allow.edges {
        let allowed = match (config.placement(from), config.placement(to)) {
            (Some(Placement::Runtime { layer: a }), Some(Placement::Runtime { layer: b })) => a == b,
            (Some(Placement::Runtime { .. }), Some(Placement::DevOnly)) => true,
            _ => false,
        };
        if !allowed {
            violations.push(Violation::BadAllowEdge { from: from.clone(), to: to.clone() });
        }
    }

    for krate in config.simulation.crates.iter().chain(&config.simulation.runners) {
        if !config.crates.contains_key(krate) {
            violations.push(Violation::SimulationCrateUnplaced { krate: krate.clone() });
        }
    }

    for krate in config.private.iter().flat_map(|(krate, owners)| std::iter::once(krate).chain(owners)) {
        if !config.crates.contains_key(krate) {
            violations.push(Violation::PrivateUnplaced { krate: krate.clone() });
        }
    }

    let listed = config.solvers.crates.iter().chain(&config.solvers.forbidden);
    for krate in listed.filter(|krate| !config.crates.contains_key(*krate)) {
        violations.push(Violation::SolverUnplaced { krate: krate.clone() });
    }
    for krate in config.names.keys().filter(|krate| !config.crates.contains_key(*krate)) {
        violations.push(Violation::NamesUnplaced { krate: krate.clone() });
    }

    let solvers: BTreeSet<&str> = config.solvers.crates.iter().map(String::as_str).collect();
    let solvers_forbidden: BTreeSet<&str> = config.solvers.forbidden.iter().map(String::as_str).collect();
    let simulation_forbidden: BTreeSet<&str> =
        config.simulation.forbidden.iter().map(String::as_str).collect();
    let cooker_forbidden: BTreeSet<&str> = config.cooker.forbidden.iter().map(String::as_str).collect();
    let tool_only: BTreeSet<&str> = config.tool_only_dependencies.crates.iter().map(String::as_str).collect();
    let dev_only: BTreeSet<&str> = config.dev_only_dependencies.crates.iter().map(String::as_str).collect();
    for package in &local {
        let Some(entry) = config.crates.get(&package.name) else { continue };
        let from_placement = entry.placement;

        for (to, via) in graph.placed_dependencies(&package.id, config) {
            let to_package = graph.package(to)?;
            let to_placement =
                config.placement(&to_package.name).expect("placed_dependencies stops at placed crates");
            let allowed_edge =
                config.allow.edges.iter().any(|(f, t)| *f == package.name && *t == to_package.name);
            let direct_optional = via.is_empty() && package.depends_optionally_on(&to_package.name);
            if !dependency_allowed(from_placement, to_placement, allowed_edge, direct_optional) {
                violations.push(Violation::Dependency {
                    from: package.name.clone(),
                    from_placement,
                    to: to_package.name.clone(),
                    to_placement,
                    via,
                });
            }
        }

        // As declared, so a dependency for one platform or behind a feature counts too.
        for dependency in &package.dependencies {
            if let Some(owners) = config.private.get(&dependency.name)
                && !owners.contains(&package.name)
            {
                violations.push(Violation::PrivateDependency {
                    krate: package.name.clone(),
                    dependency: dependency.name.clone(),
                    owners: owners.clone(),
                });
            }
        }

        if config.simulation.crates.contains(&package.name)
            || config.simulation.runners.contains(&package.name)
        {
            for (dependency, path) in graph.reachable_named(&package.id, &simulation_forbidden) {
                violations.push(Violation::SimulationReachable {
                    krate: package.name.clone(),
                    dependency,
                    path,
                });
            }
        }
        if config.cooker.crates.contains(&package.name) {
            for (dependency, path) in graph.reachable_named(&package.id, &cooker_forbidden) {
                violations.push(Violation::CookerReachable { krate: package.name.clone(), dependency, path });
            }
        }
        if solvers.contains(package.name.as_str()) {
            for (dependency, path) in graph.reachable_past(&package.id, &solvers, NodeDep::is_dev_only) {
                violations.push(Violation::SolverReachable { krate: package.name.clone(), dependency, path });
            }
            for (dependency, path) in
                graph.reachable_past(&package.id, &solvers_forbidden, NodeDep::is_dev_only)
            {
                violations.push(Violation::SolverForbidden { krate: package.name.clone(), dependency, path });
            }
        }
        violations.extend(check_names(config, package, &local_names));
        if from_placement.ships() {
            for (dependency, path) in graph.reachable_named(&package.id, &tool_only) {
                violations.push(Violation::ToolOnlyReachable {
                    krate: package.name.clone(),
                    dependency,
                    path,
                });
            }
        }
        if matches!(from_placement, Placement::Runtime { .. } | Placement::App) {
            for (dependency, path) in graph.reachable_dev_only(&package.id, &dev_only, config) {
                violations.push(Violation::DevOnlyReachable {
                    krate: package.name.clone(),
                    dependency,
                    path,
                });
            }
        }

        for feature in package.features.keys().filter(|f| !entry.features.contains(*f)) {
            violations
                .push(Violation::UnlistedFeature { krate: package.name.clone(), feature: feature.clone() });
        }
        for feature in entry.features.iter().filter(|f| !package.features.contains_key(*f)) {
            violations
                .push(Violation::MissingFeature { krate: package.name.clone(), feature: feature.clone() });
        }
    }

    // A dev-only feature that's gone, or renamed, would hold nothing.
    for held in &config.dev_only_dependencies.features {
        let (krate, feature) = held.split_once('/').context("a dev-only feature is `crate/feature`")?;
        if !local.iter().any(|package| package.name == krate && package.features.contains_key(feature)) {
            violations
                .push(Violation::MissingFeature { krate: krate.to_owned(), feature: feature.to_owned() });
        }
    }

    violations.sort();
    violations.dedup();
    Ok(violations)
}

/// Holds the local crates `package` names, if they're many, to its list in `[names]`.
fn check_names(config: &Config, package: &Package, local: &BTreeSet<&str>) -> Vec<Violation> {
    let names: BTreeSet<&str> = package
        .dependencies
        .iter()
        .filter(|d| d.kind.is_none() && !d.optional && local.contains(d.name.as_str()))
        .map(|d| d.name.as_str())
        .collect();
    let krate = || package.name.clone();
    let owned = |names: &BTreeSet<&str>| names.iter().map(|name| (*name).to_owned()).collect();
    match config.names.get(&package.name) {
        None if names.len() >= MANY => vec![Violation::NamesMissing { krate: krate(), names: owned(&names) }],
        None => Vec::new(),
        // A short list is held too, and never refused for being short: two changes that each take a name away would
        // pass alone and fail once merged.
        Some(listed) => {
            let listed: BTreeSet<&str> = listed.iter().map(String::as_str).collect();
            let new = names
                .difference(&listed)
                .map(|name| Violation::NamesNew { krate: krate(), dependency: (*name).to_owned() });
            let gone = listed
                .difference(&names)
                .map(|name| Violation::NamesGone { krate: krate(), dependency: (*name).to_owned() });
            new.chain(gone).collect()
        }
    }
}

fn dependency_allowed(from: Placement, to: Placement, allowed_edge: bool, direct_optional: bool) -> bool {
    match (from, to) {
        (_, Placement::Tool) => false,
        (Placement::Tool, _) => true,
        (_, Placement::App) => false,
        (Placement::App, Placement::DevOnly) => direct_optional,
        (Placement::DevOnly, Placement::DevOnly) => true,
        (Placement::Runtime { .. }, Placement::DevOnly) => allowed_edge && direct_optional,
        (Placement::App | Placement::DevOnly, Placement::Runtime { .. }) => true,
        (Placement::Runtime { layer: from }, Placement::Runtime { layer: to }) => {
            to < from || (to == from && allowed_edge)
        }
    }
}

/// The resolve graph with its packages.
struct Graph<'a> {
    packages: HashMap<&'a str, &'a Package>,
    nodes: HashMap<&'a str, &'a Node>,
}

impl<'a> Graph<'a> {
    fn of(metadata: &'a Metadata) -> anyhow::Result<Self> {
        let resolve = metadata.resolve.as_ref().context("`cargo metadata` output has no resolve graph")?;
        Ok(Self {
            packages: metadata.packages.iter().map(|p| (p.id.as_str(), p)).collect(),
            nodes: resolve.nodes.iter().map(|n| (n.id.as_str(), n)).collect(),
        })
    }

    fn package(&self, id: &str) -> anyhow::Result<&'a Package> {
        self.packages.get(id).copied().with_context(|| format!("unknown package id {id}"))
    }

    fn name(&self, id: &str) -> String {
        self.packages.get(id).map_or_else(|| id.to_owned(), |p| p.name.clone())
    }

    /// The placed local packages `root` depends on. A direct dependency comes with an empty
    /// chain. Every placed package reached through unplaced ones (registry crates, unplaced
    /// local crates) comes once more with the shortest chain in between, even if `root` also
    /// depends on it directly: an app's optional dependency on a dev-only crate doesn't
    /// excuse an indirect one. Dev-only edges are skipped, and the search stops at placed
    /// packages, whose own edges are checked separately.
    fn placed_dependencies(&self, root: &'a str, config: &Config) -> Vec<(&'a str, Vec<String>)> {
        let placed = |id: &str| {
            self.packages.get(id).is_some_and(|p| p.is_local() && config.crates.contains_key(&p.name))
        };
        let Some(node) = self.nodes.get(root) else { return Vec::new() };
        let mut direct = Vec::new();
        let mut indirect: BTreeMap<&'a str, Vec<String>> = BTreeMap::new();
        for dep in node.deps.iter().filter(|d| !d.is_dev_only()) {
            let first = dep.pkg.as_str();
            if placed(first) {
                direct.push((first, Vec::new()));
                continue;
            }
            self.search(first, NodeDep::is_dev_only, |id, path| {
                if !placed(id) {
                    return true;
                }
                let via: Vec<String> = path[..path.len() - 1].iter().map(|id| self.name(id)).collect();
                if indirect.get(id).is_none_or(|known| via.len() < known.len()) {
                    indirect.insert(id, via);
                }
                false
            });
        }
        direct.into_iter().chain(indirect).collect()
    }

    /// Each crate of `names` reachable from `root` through normal dependencies, with the
    /// shortest path to it (as package names, `root` first). The search passes through
    /// everything, tools included, but not into a named crate's own subtree.
    fn reachable_named(&self, root: &'a str, names: &BTreeSet<&str>) -> Vec<(String, Vec<String>)> {
        self.reachable_past(root, names, |dep| !dep.is_normal())
    }

    /// [`Self::reachable_named`] through every dependency that `skip` doesn't reject.
    fn reachable_past(
        &self,
        root: &'a str,
        names: &BTreeSet<&str>,
        skip: impl Fn(&NodeDep) -> bool,
    ) -> Vec<(String, Vec<String>)> {
        let mut found = Vec::new();
        self.search(root, skip, |id, path| {
            let name = self.name(id);
            if names.contains(name.as_str()) {
                found.push((name, path.iter().map(|id| self.name(id)).collect()));
                return false;
            }
            true
        });
        found
    }

    /// Each dev-only third-party crate reachable from `root` through normal dependencies without
    /// passing through a dev-only local crate, which apps reach only through their `dev`
    /// feature, with the shortest path to it.
    fn reachable_dev_only(
        &self,
        root: &'a str,
        dev_only: &BTreeSet<&str>,
        config: &Config,
    ) -> Vec<(String, Vec<String>)> {
        let mut found = Vec::new();
        self.search(
            root,
            |dep| !dep.is_normal(),
            |id, path| {
                let name = self.name(id);
                let local = self.packages.get(id).is_some_and(|package| package.is_local());
                if local && config.placement(&name) == Some(Placement::DevOnly) {
                    return false;
                }
                if dev_only.contains(name.as_str()) {
                    found.push((name, path.iter().map(|id| self.name(id)).collect()));
                    return false;
                }
                true
            },
        );
        found
    }

    /// Breadth-first search from `root`, skipping edges `skip` rejects. `visit` sees each
    /// newly reached package with its path from `root` (both ends included) and returns
    /// whether to search past it.
    fn search(
        &self,
        root: &'a str,
        skip: impl Fn(&NodeDep) -> bool,
        mut visit: impl FnMut(&'a str, &[&'a str]) -> bool,
    ) {
        let mut parent: HashMap<&'a str, &'a str> = HashMap::new();
        let mut queue = VecDeque::from([root]);
        while let Some(id) = queue.pop_front() {
            let Some(node) = self.nodes.get(id) else { continue };
            for dep in node.deps.iter().filter(|d| !skip(d)) {
                let dep_id = dep.pkg.as_str();
                if dep_id == root || parent.contains_key(dep_id) {
                    continue;
                }
                parent.insert(dep_id, id);
                let mut path = vec![dep_id];
                let mut cursor = dep_id;
                while let Some(&up) = parent.get(cursor) {
                    path.push(up);
                    cursor = up;
                }
                path.reverse();
                if visit(dep_id, &path) {
                    queue.push_back(dep_id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[derive(Clone, Copy, PartialEq)]
    enum Dep {
        Normal,
        Optional,
        Build,
        Dev,
    }
    use Dep::*;

    /// This is a build-iteration contract: a tool used to push shader edits must not
    /// reach the renderer through the workspace's declared normal dependency graph.
    #[test]
    fn live_link_and_its_watcher_do_not_link_the_renderer() {
        let json = workspace::output(workspace::cargo("metadata").args([
            "--format-version",
            "1",
            "--no-deps",
            "--locked",
            "--offline",
        ]))
        .expect("workspace declarations are available without fetching optional dependencies");
        let metadata: Metadata = serde_json::from_str(&json).expect("Cargo metadata");
        for name in ["sapphire_livelink_cli", "sapphire_livelink", "sapphire_watch"] {
            let path = declared_path(&metadata, name, &["sapphire_render", "sapphire_rhi", "wgpu"]);
            assert!(path.is_none(), "{name} must stay renderer-independent: {path:?}");
        }
        // The editor and development stage need the library alone.
        let path = declared_path(&metadata, "sapphire_livelink", &["sapphire_watch", "notify"]);
        assert!(path.is_none(), "only the live-link command should bring the watcher: {path:?}");
        assert!(declared_path(&metadata, "sapphire_livelink_cli", &["sapphire_watch"]).is_some());
    }

    /// Follow workspace declarations, including inactive optional and target-specific edges.
    /// Registry dependency internals are outside this check; the layer checker separately
    /// resolves the full all-features graph. External forbidden names are checked at each edge.
    fn declared_path(metadata: &Metadata, root: &str, targets: &[&str]) -> Option<Vec<String>> {
        let packages: HashMap<_, _> = metadata.packages.iter().map(|p| (p.name.as_str(), p)).collect();
        assert!(packages.contains_key(root), "missing workspace crate {root}");
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::from([vec![root.to_owned()]]);
        while let Some(path) = queue.pop_front() {
            let name = path.last().expect("a dependency path starts at its root");
            if !seen.insert(name.clone()) {
                continue;
            }
            let Some(package) = packages.get(name.as_str()) else {
                continue;
            };
            for dep in package.dependencies.iter().filter(|dep| dep.kind.is_none()) {
                let mut next = path.clone();
                next.push(dep.name.clone());
                if targets.contains(&dep.name.as_str()) {
                    return Some(next);
                }
                queue.push_back(next);
            }
        }
        None
    }

    #[test]
    fn live_link_dependency_contract_covers_optional_target_and_renamed_edges() {
        for forbidden in ["sapphire_render", "sapphire_rhi", "wgpu"] {
            for kind in [Value::Null, json!("dev"), json!("build")] {
                // Cargo's name is the real package, not the alias. --no-deps retains these
                // declarations even when the optional Windows edge is inactive on this host.
                let metadata: Metadata = serde_json::from_value(json!({
                    "packages": [
                        {"id": "link", "name": "sapphire_livelink", "source": null,
                         "dependencies": [{"name": "sapphire_watch", "rename": "file_events",
                            "kind": null, "optional": true, "target": "cfg(windows)"}]},
                        {"id": "watch", "name": "sapphire_watch", "source": null,
                         "dependencies": [{"name": forbidden, "rename": "graphics",
                            "kind": kind, "optional": true, "target": "cfg(windows)"}]}
                    ],
                    "workspace_members": ["link", "watch"], "resolve": null
                }))
                .unwrap();
                let expected = kind
                    .is_null()
                    .then(|| ["sapphire_livelink", "sapphire_watch", forbidden].map(str::to_owned).to_vec());
                assert_eq!(declared_path(&metadata, "sapphire_livelink", &[forbidden]), expected);
            }
        }
    }

    /// Vendored crates in the fixtures: local, but not workspace members.
    const VENDORED: &[&str] = &["shim", "shim2", "editor_hooks", "ozz-animation-rs"];
    /// Git dependencies in the fixtures: third-party, like registry crates.
    const GIT: &[&str] = &["ctt", "ctt-astcenc"];

    fn id(name: &str) -> String {
        if name.starts_with("sapphire_") || name == "xtask" || VENDORED.contains(&name) {
            format!("path+file:///ws/{name}#0.1.0")
        } else if GIT.contains(&name) {
            format!("git+https://github.com/upstream/{name}?rev=abc#{name}@1.0.0")
        } else {
            format!("registry+https://github.com/rust-lang/crates.io-index#{name}@1.0.0")
        }
    }

    /// Builds `cargo metadata`-shaped JSON. `members` are workspace crates with their
    /// declared features; names in [`VENDORED`] are local non-members, names in [`GIT`] git
    /// dependencies; every other name is a registry crate.
    fn metadata(members: &[(&str, &[&str])], deps: &[(&str, &str, Dep)]) -> Metadata {
        let mut names: BTreeSet<&str> = members.iter().map(|(name, _)| *name).collect();
        names.extend(deps.iter().flat_map(|(from, to, _)| [*from, *to]));
        let features: HashMap<&str, &[&str]> = members.iter().copied().collect();
        let packages: Vec<Value> = names
            .iter()
            .map(|name| {
                let features: BTreeMap<&str, Vec<&str>> =
                    features.get(name).map_or(&[][..], |f| f).iter().map(|f| (*f, vec![])).collect();
                let declared: Vec<Value> = deps
                    .iter()
                    .filter(|(from, _, _)| from == name)
                    .map(|(_, to, kind)| json!({ "name": to, "kind": kind_json(*kind), "optional": *kind == Optional }))
                    .collect();
                let source = match id(name) {
                    id if id.starts_with("path+") => Value::Null,
                    id if id.starts_with("git+") => json!(id.split('#').next().unwrap()),
                    _ => json!("registry+x"),
                };
                json!({ "id": id(name), "name": name, "source": source, "features": features,
                        "dependencies": declared })
            })
            .collect();
        let nodes: Vec<Value> = names
            .iter()
            .map(|name| {
                let deps: Vec<Value> = deps
                    .iter()
                    .filter(|(from, _, _)| from == name)
                    .map(|(_, to, kind)| {
                        json!({ "name": to, "pkg": id(to), "dep_kinds": [{ "kind": kind_json(*kind), "target": null }] })
                    })
                    .collect();
                json!({ "id": id(name), "deps": deps, "features": [] })
            })
            .collect();
        let members: Vec<String> = members.iter().map(|(name, _)| id(name)).collect();
        serde_json::from_value(json!({
            "packages": packages,
            "workspace_members": members,
            "resolve": { "nodes": nodes, "root": null },
            "version": 1,
        }))
        .expect("fixture matches the cargo metadata schema")
    }

    fn kind_json(kind: Dep) -> Value {
        match kind {
            Build => json!("build"),
            Dev => json!("dev"),
            Normal | Optional => Value::Null,
        }
    }

    fn config() -> Config {
        Config::parse(
            r#"
            [crates]
            sapphire_core = { kind = "runtime", layer = 0, features = ["mimalloc"] }
            sapphire_math = { kind = "runtime", layer = 0 }
            sapphire_platform = { kind = "runtime", layer = 1, features = ["vulkan"] }
            sapphire_render = { kind = "runtime", layer = 3 }
            sapphire_debug = { kind = "dev_only" }
            sapphire_sandbox = { kind = "app", features = ["dev"] }
            sapphire_pipeline = { kind = "tool" }
            xtask = { kind = "tool" }

            [allow]
            edges = [["sapphire_math", "sapphire_core"]]

            [tool_only_dependencies]
            crates = ["gltf", "toml"]

            [dev_only_dependencies]
            crates = ["egui", "notify"]

            [simulation]
            crates = ["sapphire_math"]
            forbidden = ["sapphire_render", "wgpu"]

            [cooker]
            crates = ["sapphire_pipeline"]
            forbidden = ["parry3d", "sapphire_render"]
            [solvers]
            crates = []
            forbidden = []
            "#,
        )
        .unwrap()
    }

    const MEMBERS: &[(&str, &[&str])] = &[
        ("sapphire_core", &["mimalloc"]),
        ("sapphire_math", &[]),
        ("sapphire_platform", &["vulkan"]),
        ("sapphire_render", &[]),
        ("sapphire_debug", &[]),
        ("sapphire_sandbox", &["dev"]),
        ("sapphire_pipeline", &[]),
        ("xtask", &[]),
    ];

    /// A dependency graph that follows every rule.
    const CLEAN: &[(&str, &str, Dep)] = &[
        ("sapphire_math", "sapphire_core", Normal),
        ("sapphire_platform", "sapphire_core", Normal),
        ("sapphire_platform", "sdl3-sys", Normal),
        ("sdl3-sys", "cmake", Build),
        ("cmake", "toml", Normal), // Only reachable through a build-dependency.
        ("sapphire_render", "sapphire_platform", Normal),
        ("sapphire_render", "sapphire_pipeline", Dev), // Test support may be a tool.
        ("sapphire_core", "gltf", Dev),
        ("sapphire_debug", "sapphire_render", Normal),
        ("sapphire_debug", "egui", Normal),
        ("sapphire_sandbox", "sapphire_render", Normal),
        ("sapphire_sandbox", "sapphire_debug", Optional),
        ("sapphire_pipeline", "sapphire_core", Normal),
        ("sapphire_pipeline", "gltf", Normal),
        ("xtask", "toml", Normal),
    ];

    fn check_with(extra: &[(&str, &str, Dep)]) -> Vec<Violation> {
        let deps: Vec<_> = CLEAN.iter().chain(extra).copied().collect();
        check(&config(), &metadata(MEMBERS, &deps)).unwrap()
    }

    /// The dependency violations as `(from, to, via)` triples.
    fn edges(violations: &[Violation]) -> Vec<(&str, &str, Vec<&str>)> {
        violations
            .iter()
            .filter_map(|v| match v {
                Violation::Dependency { from, to, via, .. } => {
                    Some((from.as_str(), to.as_str(), via.iter().map(String::as_str).collect()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn only_the_playtest_build_may_reach_the_session_recorder() {
        let config = Config::parse(include_str!("../layers.toml")).unwrap();
        let clean = "0|game_app v1|\n1|game_combat v1|\n2|sapphire_core v1|mimalloc\n";
        check_app_tree(&config, "game_app", clean, false).unwrap();
        let sessions = format!("{clean}1|sapphire_playtest v1|");
        check_app_tree(&config, "game_app", &sessions, true).unwrap();
        assert!(check_app_tree(&config, "game_app", &sessions, false).is_err());
        for dependency in ["sapphire_livelink", "notify"] {
            let leaked = format!("{clean}1|game_ui v1|dev\n2|game_combat v1|dev\n3|{dependency} v1|");
            let error = check_app_tree(&config, "game_app", &leaked, false).unwrap_err();
            assert!(error.to_string().contains("game_ui[dev] -> game_combat[dev]"));
            assert!(check_app_tree(&config, "game_app", &leaked, true).is_err());
        }
    }

    /// A game's build holds no script compiler, whoever asks for it: a `dev` build's tree is refused as a store's.
    #[test]
    fn no_distribution_build_compiles_scripts() {
        let config = Config::parse(include_str!("../layers.toml")).unwrap();
        for (bytecode, script) in [("", "compile"), ("compile", ""), ("other,compile", "compile (*)")] {
            let tree = |bytecode: &str, script: &str| {
                format!("0|game_app v1|\n1|sapphire_script v1|{script}\n2|sapphire_bytecode v1|{bytecode}\n")
            };
            check_app_tree(&config, "game_app", &tree("", ""), false).unwrap();
            for playtest in [false, true] {
                let refused = check_app_tree(&config, "game_app", &tree(bytecode, script), playtest);
                assert!(refused.unwrap_err().to_string().contains("/compile in a distribution build"));
            }
        }
    }

    #[test]
    fn a_dev_only_feature_that_is_gone_is_a_violation() {
        let mut config = config();
        config.dev_only_dependencies.features =
            ["sapphire_core/mimalloc", "sapphire_core/gone", "nobody/x"].map(str::to_owned).to_vec();
        let members = [("sapphire_core", &["mimalloc"][..])];
        let missing: Vec<String> = check(&config, &metadata(&members, &[]))
            .unwrap()
            .into_iter()
            .filter_map(|violation| match violation {
                Violation::MissingFeature { krate, feature } => Some(format!("{krate}/{feature}")),
                _ => None,
            })
            .collect();
        assert_eq!(missing, ["nobody/x", "sapphire_core/gone"]);
    }

    #[test]
    fn the_games_distribution_builds_reach_no_crash_capture() {
        let config = Config::parse(include_str!("../layers.toml")).unwrap();
        for dependency in ["sapphire_crash", "crash-handler", "minidumper", "minidump-writer"] {
            for playtest in [false, true] {
                let tree = |app: &str| format!("0|{app} v1|\n1|sapphire_stage v1|\n2|{dependency} v1|\n");
                let error = check_app_tree(&config, "game_app", &tree("game_app"), playtest).unwrap_err();
                assert!(
                    error.to_string().contains(&format!("sapphire_stage[] -> {dependency}[]")),
                    "{error}"
                );
                // The sandbox is a development app and keeps its own.
                check_app_tree(&config, "sapphire_sandbox", &tree("sapphire_sandbox"), false).unwrap();
            }
        }
        let mistaken = Config::parse(
            "[crates]\n[solvers]\ncrates = []\nforbidden = []\n[distribution_without]\ngame = []",
        )
        .unwrap();
        assert!(check_app_trees(&mistaken).unwrap_err().to_string().contains("`game`"));
    }

    #[test]
    fn shipped_config_parses() {
        let config = Config::parse(include_str!("../layers.toml")).unwrap();
        assert_eq!(config.placement("sapphire_core"), Some(Placement::Runtime { layer: 0 }));
        assert_eq!(config.placement("sapphire_pipeline"), Some(Placement::Tool));
        assert!(config.crates["sapphire_core"].features.contains("mimalloc"));
        // The two pages that count them leave out xtask and the vendored ones.
        let ours = |name: &&String| name.starts_with("sapphire_") || name.starts_with("game_");
        let count = format!(" {} crates", config.crates.keys().filter(ours).count());
        for page in ["AGENTS.md", "README.md"] {
            let text = std::fs::read_to_string(workspace::root().join(page)).unwrap();
            assert!(text.contains(&count), "{page} doesn't say{count}");
        }
    }

    #[test]
    fn config_rejects_malformed_placements() {
        // With the one table every file needs, so that each is refused for its own fault.
        let parse = |text: &str| Config::parse(&format!("{text}\n[solvers]\ncrates = []\nforbidden = []\n"));
        assert!(parse("[crates]\na = { kind = \"tool\" }").is_ok());
        let err = parse("[crates]\na = { kind = \"runtime\" }").unwrap_err();
        assert!(err.to_string().contains("runtime crates need a `layer`"), "{err}");
        assert!(parse("[crates]\na = { kind = \"plugin\" }").is_err());
        assert!(parse("[crates]\na = { kind = \"tool\", layer = 2 }").is_err());
        assert!(parse("[crates]\na = { kind = \"dev_only\", layer = 2 }").is_err());
        assert!(parse("[crates]\na = { kind = \"app\", feature = [] }").is_err());
        assert!(parse("[crates]\n[extra]").is_err());
    }

    #[test]
    fn clean_workspace_passes() {
        assert_eq!(check_with(&[]), []);
    }

    #[test]
    fn every_local_package_must_be_placed_and_every_placement_local() {
        let mut config = config();
        config.crates.insert("sapphire_gone".into(), config.crates["sapphire_math"].clone());
        let members = [MEMBERS, &[("sapphire_new", &[][..])]].concat();
        let deps = [CLEAN, &[("sapphire_render", "ozz-animation-rs", Normal)]].concat();
        let violations = check(&config, &metadata(&members, &deps)).unwrap();
        assert_eq!(
            violations,
            [
                Violation::Unplaced { krate: "ozz-animation-rs".into(), member: false },
                Violation::Unplaced { krate: "sapphire_new".into(), member: true },
                Violation::NotLocal { krate: "sapphire_gone".into() },
            ]
        );
        assert!(violations[0].to_string().contains("(a vendored crate)"));
    }

    #[test]
    fn runtime_crates_depend_only_downward() {
        let violations = check_with(&[
            ("sapphire_core", "sapphire_platform", Normal),
            ("sapphire_core", "sapphire_math", Build),
            ("sapphire_core", "sapphire_render", Dev),
        ]);
        assert_eq!(
            violations,
            [
                Violation::Dependency {
                    from: "sapphire_core".into(),
                    from_placement: Placement::Runtime { layer: 0 },
                    to: "sapphire_math".into(),
                    to_placement: Placement::Runtime { layer: 0 },
                    via: vec![],
                },
                Violation::Dependency {
                    from: "sapphire_core".into(),
                    from_placement: Placement::Runtime { layer: 0 },
                    to: "sapphire_platform".into(),
                    to_placement: Placement::Runtime { layer: 1 },
                    via: vec![],
                },
            ]
        );
        assert_eq!(
            violations[1].to_string(),
            "`sapphire_core` (L0) depends on `sapphire_platform` (L1): runtime crates may depend only \
             on lower layers (R1)"
        );
        assert!(violations[0].to_string().ends_with("same-layer dependencies need an [allow] edge"));
    }

    #[test]
    fn nothing_depends_on_tools_or_apps() {
        let violations = check_with(&[
            ("sapphire_sandbox", "sapphire_pipeline", Normal),
            ("sapphire_render", "sapphire_pipeline", Build),
            ("xtask", "sapphire_pipeline", Normal),
            ("sapphire_render", "sapphire_sandbox", Normal),
            ("sapphire_pipeline", "sapphire_sandbox", Normal), // Tools may use apps.
        ]);
        assert_eq!(
            edges(&violations),
            [
                ("sapphire_render", "sapphire_pipeline", vec![]),
                ("sapphire_render", "sapphire_sandbox", vec![]),
                ("sapphire_sandbox", "sapphire_pipeline", vec![]),
                ("xtask", "sapphire_pipeline", vec![]),
            ]
        );
        assert!(violations[0].to_string().ends_with("nothing may depend on a tool (R1)"));
    }

    #[test]
    fn dev_only_crates_are_reached_only_through_optional_app_dependencies() {
        let violations = check_with(&[
            ("sapphire_render", "sapphire_debug", Optional),
            ("sapphire_sandbox", "debug-shim", Normal),
            ("debug-shim", "sapphire_debug", Normal),
        ]);
        assert_eq!(
            edges(&violations),
            [
                ("sapphire_render", "sapphire_debug", vec![]),
                ("sapphire_sandbox", "sapphire_debug", vec!["debug-shim"]),
            ]
        );
        assert!(violations[0].to_string().contains("only apps may depend on dev-only crates"));
        assert!(violations[1].to_string().ends_with("through a direct optional dependency (R8)"));

        let mut deps: Vec<_> = CLEAN.iter().copied().filter(|d| d.1 != "sapphire_debug").collect();
        deps.push(("sapphire_sandbox", "sapphire_debug", Normal));
        let violations = check(&config(), &metadata(MEMBERS, &deps)).unwrap();
        assert_eq!(edges(&violations), [("sapphire_sandbox", "sapphire_debug", vec![])]);
    }

    /// The stage's `dev`: an edge named in `[allow]`, and still only through a direct optional dependency.
    #[test]
    fn a_runtime_crate_reaches_a_dev_only_one_only_by_an_allowed_optional_edge() {
        let mut config = config();
        config.allow.edges.push(("sapphire_render".into(), "sapphire_debug".into()));
        let deps = |kind| {
            let mut deps = CLEAN.to_vec();
            deps.push(("sapphire_render", "sapphire_debug", kind));
            deps
        };
        assert_eq!(check(&config, &metadata(MEMBERS, &deps(Optional))).unwrap(), []);
        let normal = check(&config, &metadata(MEMBERS, &deps(Normal))).unwrap();
        assert_eq!(edges(&normal), [("sapphire_render", "sapphire_debug", vec![])]);
    }

    /// The reviewer's chains: a runtime crate reaching a tool and a higher layer through
    /// vendored path crates outside the workspace.
    #[test]
    fn edges_through_unplaced_crates_count() {
        let violations = check_with(&[
            ("sapphire_core", "shim", Normal),
            ("shim", "sapphire_pipeline", Normal),
            ("shim", "shim2", Normal),
            ("shim2", "sapphire_render", Normal),
            ("sapphire_math", "libfoo", Normal),
            ("libfoo", "sapphire_platform", Normal),
        ]);
        assert_eq!(
            edges(&violations),
            [
                ("sapphire_core", "sapphire_pipeline", vec!["shim"]),
                ("sapphire_core", "sapphire_render", vec!["shim", "shim2"]),
                ("sapphire_math", "sapphire_platform", vec!["libfoo"]),
            ]
        );
        assert!(violations.contains(&Violation::Unplaced { krate: "shim".into(), member: false }));
        assert!(violations.contains(&Violation::Unplaced { krate: "shim2".into(), member: false }));
        let render = violations
            .iter()
            .find(|v| matches!(v, Violation::Dependency { to, .. } if to == "sapphire_render"))
            .unwrap();
        assert_eq!(
            render.to_string(),
            "`sapphire_core` (L0) depends on `sapphire_render` (L3) through shim -> shim2: runtime \
             crates may depend only on lower layers (R1)"
        );
    }

    /// A git dependency is third-party: it needs no placement, and a tool-only crate is still
    /// kept out of shipping crates when the path to it runs through one.
    #[test]
    fn git_dependencies_are_third_party() {
        let violations = check_with(&[("sapphire_pipeline", "ctt", Normal), ("ctt", "ctt-astcenc", Normal)]);
        assert_eq!(violations, []);
        let violations = check_with(&[("sapphire_platform", "ctt", Normal), ("ctt", "gltf", Normal)]);
        assert!(violations.contains(&Violation::ToolOnlyReachable {
            krate: "sapphire_platform".into(),
            dependency: "gltf".into(),
            path: vec!["sapphire_platform".into(), "ctt".into(), "gltf".into()],
        }));
        assert!(
            violations.iter().all(
                |v| matches!(v, Violation::ToolOnlyReachable { dependency, .. } if dependency == "gltf")
            )
        );
    }

    /// `wgpu-hal` is our copy, changed for one version (third_party/wgpu-hal/SOURCE.md). Cargo only warns that a
    /// patch goes unused, so a `wgpu` moved without it would build crates.io's again.
    #[test]
    fn the_wgpu_hal_a_build_links_is_our_copy() {
        let lock = std::fs::read_to_string(workspace::root().join("Cargo.lock")).unwrap();
        let lock: toml::Table = lock.parse().unwrap();
        let held: Vec<_> = lock["package"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|package| package["name"].as_str() == Some("wgpu-hal"))
            .map(|package| (package["version"].as_str().unwrap(), package.get("source")))
            .collect();
        assert_eq!(held, [("30.0.2", None)], "third_party/wgpu-hal/SOURCE.md says how to take another");
    }

    /// Two threads that build pipelines share what Direct3D 12's shader cache holds, and FXC's own blob, which it held
    /// before, loses references there. Only Windows compiles that code, so this reads it.
    #[test]
    fn direct3d_12s_shader_cache_holds_bytes_of_its_own() {
        let source = workspace::root().join("third_party/wgpu-hal/src/dx12/mod.rs");
        let source = std::fs::read_to_string(source).unwrap();
        assert!(
            source.contains("pub(super) struct CompiledShader(Arc<[u8]>);"),
            "this copy lacks the change that third_party/wgpu-hal/SOURCE.md names: make it again"
        );
    }

    #[test]
    fn comparison_and_symbol_readers_are_tool_only() {
        let mut policy = config();
        policy.tool_only_dependencies =
            Config::parse(include_str!("../layers.toml")).unwrap().tool_only_dependencies;
        for name in ["nv-flip", "pdb"] {
            for deps in [
                vec![("sapphire_platform", name, Normal)],
                vec![("sapphire_platform", "helper", Normal), ("helper", name, Normal)],
            ] {
                let graph = metadata(MEMBERS, &deps);
                let mut expected = vec!["sapphire_platform".to_owned()];
                expected.extend(deps.iter().map(|edge| edge.1.to_owned()));
                assert!(check(&policy, &graph).unwrap().contains(&Violation::ToolOnlyReachable {
                    krate: "sapphire_platform".to_owned(),
                    dependency: name.to_owned(),
                    path: expected,
                }));
            }
            let graph =
                metadata(MEMBERS, &[("sapphire_pipeline", name, Normal), ("sapphire_platform", name, Dev)]);
            assert!(
                !check(&policy, &graph)
                    .unwrap()
                    .iter()
                    .any(|v| matches!(v, Violation::ToolOnlyReachable { .. }))
            );
        }
    }

    #[test]
    fn tool_only_crates_never_reach_shipping_crates() {
        let violations = check_with(&[
            ("sapphire_platform", "png-helper", Normal),
            ("png-helper", "gltf", Normal),
            ("sapphire_sandbox", "toml", Normal),
        ]);
        let reached: Vec<(&str, &str, Vec<&str>)> = violations
            .iter()
            .filter_map(|v| match v {
                Violation::ToolOnlyReachable { krate, dependency, path } => {
                    Some((krate.as_str(), dependency.as_str(), path.iter().map(String::as_str).collect()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            reached,
            [
                (
                    "sapphire_debug",
                    "gltf",
                    vec!["sapphire_debug", "sapphire_render", "sapphire_platform", "png-helper", "gltf"]
                ),
                ("sapphire_platform", "gltf", vec!["sapphire_platform", "png-helper", "gltf"]),
                (
                    "sapphire_render",
                    "gltf",
                    vec!["sapphire_render", "sapphire_platform", "png-helper", "gltf"]
                ),
                (
                    "sapphire_sandbox",
                    "gltf",
                    vec!["sapphire_sandbox", "sapphire_render", "sapphire_platform", "png-helper", "gltf"]
                ),
                ("sapphire_sandbox", "toml", vec!["sapphire_sandbox", "toml"]),
            ]
        );
        assert_eq!(
            violations.iter().find(|v| matches!(v, Violation::ToolOnlyReachable { .. })).unwrap().to_string(),
            "tool-only crate `gltf` is in the dependency tree of `sapphire_debug`: \
             sapphire_debug -> sapphire_render -> sapphire_platform -> png-helper -> gltf"
        );
    }

    #[test]
    fn tool_only_search_continues_through_tools() {
        // The direct dependency on a tool is reported, and so is what the tool drags in.
        let violations = check_with(&[("sapphire_platform", "sapphire_pipeline", Normal)]);
        assert!(violations.contains(&Violation::ToolOnlyReachable {
            krate: "sapphire_platform".into(),
            dependency: "gltf".into(),
            path: vec!["sapphire_platform".into(), "sapphire_pipeline".into(), "gltf".into()],
        }));
        assert_eq!(edges(&violations)[0], ("sapphire_platform", "sapphire_pipeline", vec![]));
    }

    #[test]
    fn dev_only_crates_are_reached_only_through_dev_only_crates() {
        // A runtime crate taking one in, and an app reaching one besides its dev-only crate.
        let violations = check_with(&[
            ("sapphire_render", "file-watch", Normal),
            ("file-watch", "notify", Normal),
            ("sapphire_sandbox", "egui", Optional),
            ("sapphire_core", "notify", Dev),
        ]);
        let reached: Vec<(&str, &str, Vec<&str>)> = violations
            .iter()
            .filter_map(|v| match v {
                Violation::DevOnlyReachable { krate, dependency, path } => {
                    Some((krate.as_str(), dependency.as_str(), path.iter().map(String::as_str).collect()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            reached,
            [
                ("sapphire_render", "notify", vec!["sapphire_render", "file-watch", "notify"]),
                ("sapphire_sandbox", "egui", vec!["sapphire_sandbox", "egui"]),
                (
                    "sapphire_sandbox",
                    "notify",
                    vec!["sapphire_sandbox", "sapphire_render", "file-watch", "notify"]
                ),
            ]
        );
        // Through `sapphire_debug` the app reaches egui, which is fine.
        assert!(!check_with(&[]).iter().any(|v| matches!(v, Violation::DevOnlyReachable { .. })));
    }

    #[test]
    fn allow_edges_must_join_one_layer() {
        let mut config = config();
        config.allow.edges.push(("sapphire_render".into(), "sapphire_core".into()));
        config.allow.edges.push(("sapphire_sandbox".into(), "sapphire_render".into()));
        let violations = check(&config, &metadata(MEMBERS, CLEAN)).unwrap();
        assert_eq!(
            violations,
            [
                Violation::BadAllowEdge { from: "sapphire_render".into(), to: "sapphire_core".into() },
                Violation::BadAllowEdge { from: "sapphire_sandbox".into(), to: "sapphire_render".into() },
            ]
        );
    }

    #[test]
    fn the_simulation_reaches_nothing_forbidden() {
        // `sapphire_platform` is allowed here by layer rules, so only this rule can catch `wgpu`
        // below it, however far down. A build or dev dependency isn't in what a replay links.
        assert_eq!(check_with(&[]), []);
        assert_eq!(check_with(&[("sapphire_math", "wgpu", Build), ("sapphire_math", "wgpu", Dev)]), []);
        let violations = check_with(&[("sapphire_math", "tiny", Normal), ("tiny", "wgpu", Normal)]);
        assert_eq!(
            violations,
            [Violation::SimulationReachable {
                krate: "sapphire_math".into(),
                dependency: "wgpu".into(),
                path: vec!["sapphire_math".into(), "tiny".into(), "wgpu".into()],
            }]
        );
        // Another crate may reach it.
        assert_eq!(check_with(&[("sapphire_render", "wgpu", Normal)]), []);
    }

    #[test]
    fn the_cooker_links_nothing_forbidden() {
        // Tools may depend on anything by layer rules, so only this rule can catch these. A dev
        // dependency isn't in what a cook links.
        assert_eq!(check_with(&[("sapphire_pipeline", "parry3d", Dev)]), []);
        let violations = check_with(&[("sapphire_pipeline", "tiny", Normal), ("tiny", "parry3d", Normal)]);
        assert_eq!(
            violations,
            [Violation::CookerReachable {
                krate: "sapphire_pipeline".into(),
                dependency: "parry3d".into(),
                path: vec!["sapphire_pipeline".into(), "tiny".into(), "parry3d".into()],
            }]
        );
        let violations = check_with(&[("sapphire_pipeline", "sapphire_render", Normal)]);
        assert_eq!(
            violations,
            [Violation::CookerReachable {
                krate: "sapphire_pipeline".into(),
                dependency: "sapphire_render".into(),
                path: vec!["sapphire_pipeline".into(), "sapphire_render".into()],
            }]
        );
        // Another crate may reach it.
        assert_eq!(check_with(&[("sapphire_render", "parry3d", Normal)]), []);
    }

    /// What the simulation links of ours is held as its own, however far down; what links it isn't, nor what only its
    /// build or its tests use.
    #[test]
    fn the_simulation_is_all_it_links() {
        let deps: Vec<_> = CLEAN
            .iter()
            .copied()
            .chain([
                ("sapphire_core", "bridge", Normal),
                ("bridge", "shim", Normal),
                ("sapphire_math", "sapphire_platform", Dev),
                ("sapphire_math", "sapphire_pipeline", Build),
            ])
            .collect();
        let links = simulation_links(&config(), &metadata(MEMBERS, &deps)).unwrap();
        assert_eq!(links.into_iter().collect::<Vec<_>>(), ["sapphire_core", "sapphire_math", "shim"]);
        // The shipped ones.
        let crates = crates().unwrap();
        for name in ["sapphire_physics", "sapphire_jolt_sys", "sapphire_math", "sapphire_core"] {
            assert!(crates.simulation.contains(name), "{name}");
        }
        for name in ["sapphire_stage", "sapphire_render", "sapphire_replay"] {
            assert!(crates.ours.contains(name) && !crates.simulation.contains(name), "{name}");
        }
    }

    #[test]
    fn a_private_crate_is_its_owners_alone() {
        let mut config = config();
        let jolt = Entry { placement: Placement::Runtime { layer: 0 }, features: BTreeSet::new() };
        config.crates.insert("sapphire_jolt_sys".into(), jolt);
        config.private.insert("sapphire_jolt_sys".into(), vec!["sapphire_render".into()]);
        let members = [MEMBERS, &[("sapphire_jolt_sys", &[][..])]].concat();
        let check_with = |config: &Config, extra: &[(&str, &str, Dep)]| {
            check(config, &metadata(&members, &[CLEAN, extra].concat())).unwrap()
        };
        assert_eq!(check_with(&config, &[]), [], "nobody has to depend on it");
        assert_eq!(check_with(&config, &[("sapphire_render", "sapphire_jolt_sys", Normal)]), []);
        // Every kind counts, from a crate the layers let through: a tool may depend on anything by those.
        for kind in [Normal, Optional, Build, Dev] {
            for krate in ["sapphire_platform", "sapphire_sandbox", "sapphire_pipeline", "xtask"] {
                let violations = check_with(&config, &[(krate, "sapphire_jolt_sys", kind)]);
                assert_eq!(
                    violations,
                    [Violation::PrivateDependency {
                        krate: krate.into(),
                        dependency: "sapphire_jolt_sys".into(),
                        owners: vec!["sapphire_render".into()],
                    }]
                );
                assert!(violations[0].to_string().contains("keeps to `sapphire_render`"));
            }
        }
        config.private.insert("sapphire_gone".into(), vec!["sapphire_core".into()]);
        assert_eq!(check_with(&config, &[]), [Violation::PrivateUnplaced { krate: "sapphire_gone".into() }]);
    }

    /// Jolt's raw bindings stay behind `sapphire_physics`, and out of a cook.
    #[test]
    fn the_shipped_config_keeps_jolt_to_the_physics_crate() {
        let config = Config::parse(include_str!("../layers.toml")).unwrap();
        assert_eq!(config.placement("sapphire_jolt_sys"), Some(Placement::Runtime { layer: 2 }));
        assert_eq!(config.private["sapphire_jolt_sys"], ["sapphire_physics"]);
        assert!(config.cooker.forbidden.iter().any(|krate| krate == "sapphire_jolt_sys"));
    }

    #[test]
    fn the_simulations_crates_must_be_placed() {
        let config = Config::parse(
            r#"
            [crates]
            a = { kind = "runtime", layer = 0 }
            [simulation]
            crates = ["a", "gone"]
            [solvers]
            crates = []
            forbidden = []
            "#,
        )
        .unwrap();
        let violations = check(&config, &metadata(&[("a", &[])], &[])).unwrap();
        assert_eq!(violations, [Violation::SimulationCrateUnplaced { krate: "gone".into() }]);
    }

    /// A replay runner is held to the same tree, so its job stays free of a GPU, and needs no
    /// clippy.toml of its own.
    #[test]
    fn a_replay_runner_reaches_nothing_forbidden() {
        let config = Config::parse(
            r#"
            [crates]
            sapphire_render = { kind = "runtime", layer = 3 }
            runner = { kind = "tool" }
            [simulation]
            runners = ["runner", "gone"]
            forbidden = ["wgpu"]
            [solvers]
            crates = []
            forbidden = []
            "#,
        )
        .unwrap();
        let members = [("runner", &[][..]), ("sapphire_render", &[][..])];
        let clean = metadata(&members, &[("sapphire_render", "wgpu", Normal)]);
        assert_eq!(
            check(&config, &clean).unwrap(),
            [Violation::SimulationCrateUnplaced { krate: "gone".into() }]
        );
        let dirty = metadata(&members, &[("runner", "tiny", Normal), ("tiny", "wgpu", Normal)]);
        assert!(check(&config, &dirty).unwrap().contains(&Violation::SimulationReachable {
            krate: "runner".into(),
            dependency: "wgpu".into(),
            path: vec!["runner".into(), "tiny".into(), "wgpu".into()],
        }));
        assert_eq!(check_simulation_clippy_files(&config, &workspace::root()).unwrap(), []);
        let shipped = Config::parse(include_str!("../layers.toml")).unwrap();
        assert!(shipped.simulation.runners.iter().any(|runner| runner == "sapphire_replay"));
    }

    #[test]
    fn the_simulations_clippy_files_hold_every_ban_and_agree() {
        let workspace = r#"disallowed-methods = [{ path = "std::time::Instant::now" }]"#;
        let good = include_str!("../../crates/sapphire_gameplay/clippy.toml");
        let dropped = good.replace("std::time::Instant::now", "other");
        let check = |crates: &[(&str, Option<String>)]| {
            let violations = check_simulation_clippy(workspace, crates).unwrap();
            violations.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        let file = |text: &str| Some(text.to_owned());

        assert_eq!(check(&[("a", file(good)), ("b", file(good))]), [] as [&str; 0]);
        let missing = check(&[("a", None)]);
        assert!(missing[0].contains("`a`'s clippy.toml is missing"), "{missing:?}");
        for ban in SIMULATION_TYPES.into_iter().chain(VECTOR_BANS) {
            let lost = good.replace(ban, "other");
            let missing = check(&[("a", file(&lost)), ("b", file(&lost))]);
            assert_eq!(
                missing.iter().filter(|problem| problem.contains(&format!("`{ban}`"))).count(),
                2,
                "{missing:?}"
            );
        }
        let no_r2 = check(&[("a", file(&dropped))]);
        assert!(no_r2[0].contains("doesn't ban `std::time::Instant::now`"), "{no_r2:?}");
        let differs = check(&[("a", file(good)), ("b", file(&format!("# another\n{good}")))]);
        assert_eq!(differs.len(), 1);
        assert!(differs[0].contains("`b`'s clippy.toml differs from `a`'s"), "{differs:?}");
        assert!(check_simulation_clippy("not toml [", &[]).is_err());
        assert!(check_simulation_clippy(workspace, &[("a", file("not toml ["))]).is_err());
    }

    /// A crate outside `[simulation]` may do without the file. If it has one, it's the same.
    #[test]
    fn a_crate_that_copies_the_simulations_clippy_file_is_held_to_it() {
        let config = Config::parse(
            r#"
            [crates]
            [solvers]
            crates = []
            forbidden = []
            [simulation]
            crates = ["listed"]
            runners = []
            forbidden = []
            "#,
        )
        .unwrap();
        let root = std::env::temp_dir().join(format!("sapphire_layers_clippy_{}", std::process::id()));
        let good = include_str!("../../crates/sapphire_gameplay/clippy.toml");
        for (path, text) in [
            ("clippy.toml", include_str!("../../clippy.toml")),
            ("crates/listed/clippy.toml", good),
            ("crates/copies/clippy.toml", good),
            ("crates/plain/Cargo.toml", ""),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let sound = check_simulation_clippy_files(&config, &root).unwrap();
        std::fs::write(root.join("crates/copies/clippy.toml"), good.replace("f32::sin\"", "f32::sun\""))
            .unwrap();
        let drifted = check_simulation_clippy_files(&config, &root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(sound, []);
        assert_eq!(drifted.len(), 1);
        assert!(
            drifted[0].to_string().contains("`copies`'s clippy.toml differs from `listed`'s"),
            "{drifted:?}"
        );
    }

    /// The shipped files: every simulation crate holds them, and what they must hold is there.
    #[test]
    fn the_shipped_simulation_crates_ban_std_and_glams_math() {
        let config = Config::parse(include_str!("../layers.toml")).unwrap();
        assert!(config.simulation.crates.iter().any(|krate| krate == "sapphire_gameplay"));
        let root = workspace::root();
        assert_eq!(check_simulation_clippy_files(&config, &root).unwrap(), []);
        let text = std::fs::read_to_string(root.join("crates/sapphire_gameplay/clippy.toml")).unwrap();
        let bans = bans(&text).unwrap().methods;
        for ban in [
            "f32::sin",
            "f32::cos",
            "f32::atan2",
            "f32::acos",
            "f32::exp",
            "f32::powf",
            "f64::sin",
            "f32::mul_add",
            "f32::algebraic_add",
            "glam::Quat::from_axis_angle",
            "glam::Quat::slerp",
            "glam::Quat::mul_vec3",
            "glam::Vec3A::cross",
            "glam::Vec4::reflect",
            "glam::Mat4::inverse",
            "glam::Mat4::mul_transpose_vec4",
            "glam::Mat4::to_scale_rotation_translation",
            "glam::Affine3A::inverse",
            "glam::Affine3A::to_scale_rotation_translation",
            "glam::Vec3::slerp",
            "glam::Vec3::angle_between",
            "glam::Vec3::mul_add",
            "sapphire_math::spring::damp",
        ] {
            assert!(bans.contains(ban), "{ban}");
        }
        for name in [
            "sdl3-sys",
            "wgpu",
            "sapphire_render",
            "sapphire_vfx",
            "sapphire_world",
            "sapphire_platform",
            "sapphire_input",
        ] {
            assert!(config.simulation.forbidden.iter().any(|forbidden| forbidden == name), "{name}");
        }
    }

    #[test]
    fn the_cookers_clippy_file_holds_the_workspaces_bans_and_std_maths() {
        let workspace = r#"disallowed-methods = [{ path = "std::time::Instant::now" }]"#;
        let all: String = std::iter::once("std::time::Instant::now")
            .chain(COOKER_BANS)
            .chain(VECTOR_BANS)
            .map(|path| format!("{{ path = \"{path}\" }},"))
            .collect();
        let good = format!("disallowed-methods = [{all}]");
        let check = |crates: &[(&str, Option<String>)]| {
            let violations = check_cooker_clippy(workspace, crates).unwrap();
            violations.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        assert_eq!(check(&[("a", Some(good.clone()))]), [] as [&str; 0]);
        let missing = check(&[("a", None)]);
        assert!(missing[0].contains("`a`'s clippy.toml is missing"), "{missing:?}");
        let no_powf = check(&[("a", Some(good.replace(r#"{ path = "f32::powf" },"#, "")))]);
        assert_eq!(no_powf.len(), 1);
        assert!(no_powf[0].contains("doesn't ban `f32::powf`"), "{no_powf:?}");
        let config = Config::parse(include_str!("../layers.toml")).unwrap();
        assert!(config.cooker.crates.iter().any(|krate| krate == "sapphire_pipeline"));
        assert_eq!(check_cooker_clippy_files(&config, &workspace::root()).unwrap(), []);
    }

    /// Two solvers never meet, whichever way the one reaches the other. What sits above may use both.
    #[test]
    fn a_solver_reaches_no_other_solver() {
        let config = Config::parse(
            r#"
            [crates]
            sapphire_data = { kind = "runtime", layer = 2 }
            sapphire_posing = { kind = "runtime", layer = 3 }
            sapphire_between = { kind = "runtime", layer = 4 }
            sapphire_falling = { kind = "runtime", layer = 4 }
            sapphire_group = { kind = "runtime", layer = 5 }
            [allow]
            edges = [["sapphire_falling", "sapphire_between"]]
            [solvers]
            crates = ["sapphire_posing", "sapphire_falling", "sapphire_gone"]
            forbidden = []
            "#,
        )
        .unwrap();
        let members = ["data", "posing", "between", "falling", "group"]
            .map(|name| (format!("sapphire_{name}"), &[][..]));
        let members = members.each_ref().map(|(name, features)| (name.as_str(), *features));
        let gone = Violation::SolverUnplaced { krate: "sapphire_gone".into() };
        let clean = [
            ("sapphire_posing", "sapphire_data", Normal),
            ("sapphire_falling", "sapphire_data", Normal),
            ("sapphire_falling", "sapphire_between", Normal),
            ("sapphire_group", "sapphire_posing", Normal),
            ("sapphire_group", "sapphire_falling", Normal),
            ("sapphire_falling", "sapphire_posing", Dev), // Tests may join two.
        ];
        assert_eq!(check(&config, &metadata(&members, &clean)).unwrap(), std::slice::from_ref(&gone));

        for (extra, path) in [
            (("sapphire_falling", "sapphire_posing", Normal), &["sapphire_falling", "sapphire_posing"][..]),
            (("sapphire_falling", "sapphire_posing", Optional), &["sapphire_falling", "sapphire_posing"]),
            (("sapphire_falling", "sapphire_posing", Build), &["sapphire_falling", "sapphire_posing"]),
            (
                ("sapphire_between", "sapphire_posing", Normal),
                &["sapphire_falling", "sapphire_between", "sapphire_posing"],
            ),
            (
                ("sapphire_between", "sapphire_posing", Build),
                &["sapphire_falling", "sapphire_between", "sapphire_posing"],
            ),
        ] {
            let violations = check(&config, &metadata(&members, &[&clean[..5], &[extra]].concat())).unwrap();
            let reached = Violation::SolverReachable {
                krate: "sapphire_falling".into(),
                dependency: "sapphire_posing".into(),
                path: path.iter().map(|name| (*name).to_owned()).collect(),
            };
            assert_eq!(violations, [gone.clone(), reached.clone()]);
            assert!(reached.to_string().contains(&path.join(" -> ")), "{reached}");
        }
    }

    /// A solver that no replay links still carries the simulation's bans, and one that's in both lists is read once.
    #[test]
    fn a_solver_without_the_simulations_clippy_file_is_named() {
        let mut config = Config::parse(include_str!("../layers.toml")).unwrap();
        assert_eq!(check_simulation_clippy_files(&config, &workspace::root()).unwrap(), []);
        let twice = config.simulation.crates[0].clone();
        config.solvers.crates.extend([twice, "sapphire_anim".to_owned()]);
        let violations = check_simulation_clippy_files(&config, &workspace::root()).unwrap();
        let said: Vec<_> = violations.iter().map(ToString::to_string).collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("`sapphire_anim`'s clippy.toml is missing"), "{said:?}");
    }

    /// What no solver may see is refused by any path too, and nobody else is kept from it.
    #[test]
    fn a_solver_reaches_nothing_forbidden() {
        let config = Config::parse(
            r#"
            [crates]
            sapphire_place = { kind = "runtime", layer = 1 }
            sapphire_between = { kind = "runtime", layer = 2 }
            sapphire_falling = { kind = "runtime", layer = 3 }
            sapphire_group = { kind = "runtime", layer = 4 }
            [solvers]
            crates = ["sapphire_falling"]
            forbidden = ["sapphire_place", "sapphire_gone"]
            "#,
        )
        .unwrap();
        let members =
            ["place", "between", "falling", "group"].map(|name| (format!("sapphire_{name}"), &[][..]));
        let members = members.each_ref().map(|(name, features)| (name.as_str(), *features));
        let gone = Violation::SolverUnplaced { krate: "sapphire_gone".into() };
        let clean = [
            ("sapphire_falling", "sapphire_between", Normal),
            ("sapphire_group", "sapphire_falling", Normal),
            ("sapphire_group", "sapphire_place", Normal),
            ("sapphire_falling", "sapphire_place", Dev),
        ];
        assert_eq!(check(&config, &metadata(&members, &clean)).unwrap(), std::slice::from_ref(&gone));
        for (extra, path) in [
            (("sapphire_falling", "sapphire_place", Normal), &["sapphire_falling", "sapphire_place"][..]),
            (
                ("sapphire_between", "sapphire_place", Normal),
                &["sapphire_falling", "sapphire_between", "sapphire_place"],
            ),
        ] {
            let violations = check(&config, &metadata(&members, &[&clean[..3], &[extra]].concat())).unwrap();
            let reached = Violation::SolverForbidden {
                krate: "sapphire_falling".into(),
                dependency: "sapphire_place".into(),
                path: path.iter().map(|name| (*name).to_owned()).collect(),
            };
            assert_eq!(violations, [gone.clone(), reached.clone()]);
            assert!(reached.to_string().contains(&path.join(" -> ")), "{reached}");
        }
    }

    /// A merge resolved without the table would drop the rule and say nothing.
    #[test]
    fn the_solvers_table_is_required() {
        let text = include_str!("../layers.toml");
        let config = Config::parse(text).unwrap();
        assert!(config.solvers.crates.iter().any(|krate| krate == "sapphire_ragdoll"));
        assert!(config.solvers.forbidden.iter().any(|krate| krate == "sapphire_ground"));
        let (before, rest) = text.split_once("\n[solvers]\n").unwrap();
        let (_, after) = rest.split_once("\n[names]\n").unwrap();
        let said = Config::parse(&format!("{before}\n[names]\n{after}")).unwrap_err().to_string();
        assert!(said.contains("missing field `solvers`"), "{said}");
        let said = Config::parse(&format!("{before}\n[solvers]\n[names]\n{after}")).unwrap_err().to_string();
        assert!(said.contains("missing field `crates`"), "{said}");
        let listed = format!("{before}\n[solvers]\ncrates = []\n[names]\n{after}");
        let said = Config::parse(&listed).unwrap_err().to_string();
        assert!(said.contains("missing field `forbidden`"), "{said}");
    }

    /// Thirteen crates to name, `sapphire_n10` to `n22`, and what's wrong when a crate names the first `count`
    /// of them under `lists`.
    fn with_names(count: usize, lists: &str) -> Vec<Violation> {
        naming(&(10..10 + count as u32).collect::<Vec<_>>(), lists)
    }

    /// As [`with_names`], for a crate that names `numbers`.
    fn naming(numbers: &[u32], lists: &str) -> Vec<Violation> {
        let mut text = String::from("[crates]\nsapphire_top = { kind = \"runtime\", layer = 1 }\n");
        let names: Vec<String> = (10..23).map(|i| format!("sapphire_n{i}")).collect();
        for name in &names {
            text += &format!("{name} = {{ kind = \"runtime\", layer = 0 }}\n");
        }
        let config =
            Config::parse(&format!("{text}[solvers]\ncrates = []\nforbidden = []\n[names]\n{lists}"))
                .unwrap();
        let members: Vec<(&str, &[&str])> =
            names.iter().map(String::as_str).chain(["sapphire_top"]).map(|name| (name, &[][..])).collect();
        let mut deps: Vec<_> =
            numbers.iter().map(|&i| ("sapphire_top", names[i as usize - 10].as_str(), Normal)).collect();
        // None of these counts.
        deps.extend([("sapphire_top", "serde", Normal), ("sapphire_top", "sapphire_n22", Dev)]);
        if !numbers.contains(&21) {
            deps.push(("sapphire_top", "sapphire_n21", Optional));
        }
        check(&config, &metadata(&members, &deps)).unwrap()
    }

    fn list(numbers: &[u32]) -> String {
        let names: Vec<String> = numbers.iter().map(|i| format!("\"sapphire_n{i}\"")).collect();
        format!("sapphire_top = [{}]", names.join(", "))
    }

    #[test]
    fn a_crate_that_names_many_has_each_one_listed() {
        let first: Vec<u32> = (10..22).collect();
        let twelve = list(&first);
        assert_eq!(with_names(11, ""), []);
        assert_eq!(with_names(12, &twelve), []);

        let said = |count, lists: &str| {
            let violations = with_names(count, lists);
            assert_eq!(violations.len(), 1, "{violations:?}");
            violations[0].to_string()
        };
        let missing = said(12, "");
        assert!(missing.contains("now names 12 workspace crates"), "{missing}");
        assert!(missing.contains("sapphire_n10, sapphire_n11"), "{missing}");
        let new = said(13, &twelve);
        assert!(new.contains("names `sapphire_n22`, which isn't in its list"), "{new}");
        let gone = said(12, &list(&(10..23).collect::<Vec<_>>()));
        assert!(gone.contains("lists `sapphire_n22` for `sapphire_top`"), "{gone}");
        // A crate may have its list before it needs one, and is held to it.
        assert_eq!(with_names(3, &list(&first[..3])), []);
        let new = said(4, &list(&first[..3]));
        assert!(new.contains("names `sapphire_n13`, which isn't in its list"), "{new}");
        // One in and one out leaves the count alone, and both are named.
        let swapped = with_names(12, &list(&[&first[1..], &[22]].concat()));
        let (krate, dependency) = ("sapphire_top".to_owned(), |name: &str| name.to_owned());
        assert_eq!(
            swapped,
            [
                Violation::NamesNew { krate: krate.clone(), dependency: dependency("sapphire_n10") },
                Violation::NamesGone { krate, dependency: dependency("sapphire_n22") },
            ]
        );
        assert_eq!(
            with_names(1, "sapphire_gone = []"),
            [Violation::NamesUnplaced { krate: "sapphire_gone".into() }]
        );
    }

    /// Two changes that each pass and merge without a conflict pass together, also where a crate crosses the
    /// count that asks for a list. Each takes out or puts in one name, in the code and on the list.
    #[test]
    fn two_changes_to_a_crates_names_pass_once_merged() {
        let passes = |numbers: &[u32]| assert_eq!(naming(numbers, &list(numbers)), [], "{numbers:?}");
        let without = |gone: &[u32]| (10..23).filter(|i| !gone.contains(i)).collect::<Vec<_>>();
        // From 13 names to 11.
        for gone in [&[][..], &[12], &[20], &[12, 20]] {
            passes(&without(gone));
        }
        // From 11 to 9.
        for gone in [&[11, 22][..], &[11, 14, 22], &[11, 18, 22], &[11, 14, 18, 22]] {
            passes(&without(gone));
        }
        // From 10 to 12.
        for gone in [&[11, 14, 22][..], &[14, 22], &[11, 22], &[22]] {
            passes(&without(gone));
        }
        // Without its list at 10 the last pair would fail: 11 may do without one, and 12 may not.
        assert_eq!(naming(&without(&[14, 22]), ""), []);
        assert_eq!(naming(&without(&[11, 22]), ""), []);
        assert!(matches!(naming(&without(&[22]), "")[..], [Violation::NamesMissing { .. }]));
    }

    #[test]
    fn features_must_be_listed() {
        // The reviewer's case: dev features on a runtime crate under other names, and an
        // optional dependency's implicit feature.
        let members = [
            ("sapphire_core", &["mimalloc"][..]),
            ("sapphire_math", &["devtools", "inspector", "cheats", "Dev", "editor_hooks"][..]),
            ("sapphire_platform", &[][..]),
        ];
        let violations = check(&config(), &metadata(&members, &[])).unwrap();
        let features: Vec<(&str, &str)> = violations
            .iter()
            .filter_map(|v| match v {
                Violation::UnlistedFeature { krate, feature } => {
                    (krate == "sapphire_math").then_some(("unlisted", feature.as_str()))
                }
                Violation::MissingFeature { krate, feature } => {
                    (krate == "sapphire_platform").then_some(("missing", feature.as_str()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            features,
            [
                ("unlisted", "Dev"),
                ("unlisted", "cheats"),
                ("unlisted", "devtools"),
                ("unlisted", "editor_hooks"),
                ("unlisted", "inspector"),
                ("missing", "vulkan"),
            ]
        );
    }
}
