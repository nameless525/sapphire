//! The shipped notices (M6 X6): [`FILE`], in every bundle and store package beside the cooked content, the
//! licences of the code the app links, which most of them ask every distribution to carry.
//!
//! **What it names.** The packages `cargo tree` builds into the app for its target with its features: normal
//! dependencies only, no build or dev ones, and no proc-macros, whose code runs while compiling and ships
//! nothing. The workspace's own crates are the project's and aren't named, but for the third-party source one
//! builds from this repository (Jolt Physics, in `sapphire_jolt_sys`), which cargo can't tell from ours:
//! [`CONFIG`]'s `in-workspace` names it, and it's in the notices of a build that links that crate. The set comes from `cargo tree`,
//! not from `cargo metadata`'s resolve, because the resolve unifies features across the whole workspace and so
//! names crates only another member turns on (18 for the game on macOS at M6 X6, wgpu's Vulkan backend among
//! them). `cargo metadata` for the target gives each package's licence expression and source folder. Two
//! things it can't see are in [`CONFIG`]: build dependencies whose sources a build script compiles into the
//! app (`compiled-in`: Luau, SDL), and licence files below a crate's root for code vendored in it
//! (`vendored`: each shipped or set aside, with why). Cargo may fetch a package the lockfile pins that this
//! machine lacks, as the build before it would, checksummed and under `--locked` on CI; set
//! `CARGO_NET_OFFLINE=true` to refuse.
//!
//! **Which licence.** Under a choice (`MIT OR Apache-2.0`), the first in [`CONFIG`]'s `prefer` list that the
//! expression offers, `deny.toml` allows and whose text the crate ships: the licences that ask nothing of a
//! binary first ([`OWES_NOTHING`]: `objc2-metal-fx` is taken under Zlib, and listed as such). A crate's own
//! exceptions in `deny.toml` (MPL-2.0 for two) come after the list.
//!
//! **Its text** is the crate's own, from its source folder in the local registry, never a download: the files
//! at its root named `LICENSE*`, `LICENCE*`, `COPYING*`, `COPYRIGHT*`, `NOTICE*` or `UNLICENSE*` (and its
//! manifest's `license-file`). A file whose name names a licence (`LICENSE-APACHE`) goes only with that
//! licence; one that names none (`LICENSE`, `NOTICE`) goes with whichever is taken, and covers a licence on
//! its own only in a crate that doesn't split its texts by name, and only if it is a licence (`LICENSE*`,
//! `LICENCE*`, `COPYING*`, `UNLICENSE*`): a `NOTICE` or `COPYRIGHT` only goes with one. A licence whose text
//! sits below the root is covered by what `vendored` ships (`covers`). A crate that ships no licence file at
//! all takes its licence's standard text from `platform/notices/`, where [`CONFIG`]'s `unfiled` says which,
//! whose copyright and where those holders come from, so each such crate was looked at once by a person.
//!
//! **The Rust standard library** links into every build and `cargo tree` never names it: [`RUST_STD`] does,
//! derived once by hand from the pinned toolchain's own copyright file, as its header says.
//!
//! **Refusals.** Writing fails, naming every crate at fault, on a licence `deny.toml` doesn't allow, a licence
//! whose text the crate doesn't ship and `unfiled` doesn't give, a licence file below a crate's root that
//! `vendored` doesn't list, and an entry in [`CONFIG`] the crate no longer matches.
//!
//! **The file** opens by pointing at the fonts' notices (`content/NOTICES.txt`, the cook's, which the release
//! manifest holds), then gives FSR 1's ([`FSR1`]), the standard library's, the crates under licences that ask
//! for nothing, and each licence text once, with every crate that ships that text and what each vendors. It
//! holds no date and no path, and its order is sorted, so the same build writes the same bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail, ensure};
use serde::Deserialize;

use super::App;
use crate::workspace;

/// The notices' file name, beside the bundle's `content/` folder.
pub const FILE: &str = "NOTICES.txt";

/// What a crate's own package can't tell the notices (see the [module docs](self)).
pub const CONFIG: &str = "platform/notices/notices.toml";

/// The standard texts an `unfiled` crate takes, one `<SPDX id>.txt` each.
const STANDARD_TEXTS: &str = "platform/notices";

/// FSR 1's notice: the phones' upscaler (`post_upscale.wgsl`) follows its method.
pub const FSR1: &str = "content/third_party/amd_fsr1/LICENSE";

/// The Rust standard library's notices, for the toolchain `rust-toolchain.toml` pins. Its leading `#` lines
/// say how it was derived, and don't ship.
pub const RUST_STD: &str = "platform/notices/rust-std.txt";

/// The licence policy: which licences may ship, and for which crates.
pub const DENY: &str = "deny.toml";

/// Licences that ask nothing of a build that ships only a binary, so a crate taken under one needs no text
/// in the notices: Zlib's and the Boost licence's conditions bind source distributions alone, and the rest are
/// public-domain dedications or have no conditions at all.
pub const OWES_NOTHING: [&str; 6] = ["0BSD", "BSL-1.0", "CC0-1.0", "MIT-0", "Unlicense", "Zlib"];

/// Licences that ask a binary to say where its source is (MPL-2.0 §3.2): the notices name its crates.io page.
const NAMES_ITS_SOURCE: [&str; 1] = ["MPL-2.0"];

/// The notices of one build, and what they name.
#[derive(Debug)]
pub struct Notices {
    pub text: String,
    /// The crates named.
    pub crates: usize,
    /// The distinct licence texts given.
    pub groups: usize,
}

impl Notices {
    /// Writes [`FILE`] into `dir`.
    pub fn write_into(&self, dir: &Path) -> anyhow::Result<()> {
        fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
        let path = dir.join(FILE);
        fs::write(&path, &self.text).with_context(|| format!("failed to write {}", path.display()))
    }
}

/// The notices of `app` built for `target` (the host when `None`) with `features`. The build comes first: it
/// unpacks the sources these read. (Cargo itself fetches a crate the workspace's resolve needs and a fresh
/// machine lacks, such as another member's dev-dependency, as any cargo command would; the notices read only
/// what's unpacked.)
pub fn for_build(app: &App, target: Option<&str>, features: &[String]) -> anyhow::Result<Notices> {
    let target = match target {
        Some(target) => target.to_owned(),
        None => host_triple()?,
    };
    let mut tree = workspace::cargo("tree");
    tree.args(["-p", &app.package, "--target", &target, "-e", "normal,no-proc-macro"])
        .args(["--prefix", "none", "--format", "{p}"]);
    if !features.is_empty() {
        tree.args(["--features", &features.join(",")]);
    }
    let tree = workspace::output(&mut tree)?;
    // The lookup table of the tree's packages, with the build's own features scoped to the app: without
    // them it lacks a package only a feature links (`tracy`'s), and `--all-features` would widen the resolve
    // the compiled-in build dependencies are found in beyond this build.
    let mut metadata = workspace::cargo("metadata");
    metadata.args(["--format-version", "1", "--filter-platform", &target]);
    if !features.is_empty() {
        let scoped: Vec<String> =
            features
                .iter()
                .map(|feature| {
                    if feature.contains('/') { feature.clone() } else { format!("{}/{feature}", app.package) }
                })
                .collect();
        metadata.args(["--features", &scoped.join(",")]);
    }
    let metadata = workspace::output(&mut metadata)?;
    let root = workspace::root();
    let read =
        |file: &str| fs::read_to_string(root.join(file)).with_context(|| format!("failed to read {file}"));
    let config = Config::parse(&read(CONFIG)?)?;
    let in_workspace = config
        .in_workspace
        .iter()
        .map(|entry| Ok((entry.file.clone(), read(&entry.file)?)))
        .collect::<anyhow::Result<_>>()?;
    let inputs = Inputs {
        app: &app.package,
        version: &app.version,
        target: &target,
        tree: &tree,
        metadata: &metadata,
        policy: Policy::parse(&read(DENY)?).with_context(|| format!("in {DENY}"))?,
        config,
        standard: standard_texts(&root.join(STANDARD_TEXTS))?,
        fsr1: &read(FSR1)?,
        rust_std: &read(RUST_STD)?,
        in_workspace,
    };
    let notices = notices(&inputs)?;
    eprintln!(
        "notices: {} crates linked into {} for {target}, {} licence texts",
        notices.crates, app.package, notices.groups
    );
    Ok(notices)
}

/// The host's target triple, as `rustc` names it: what a build with no `--target` builds for.
pub(super) fn host_triple() -> anyhow::Result<String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let info = workspace::output(Command::new(rustc).arg("-vV"))?;
    info.lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .context("`rustc -vV` named no host")
}

/// Every standard text in `dir`, by SPDX id (its file stem): every `.txt` there but [`RUST_STD`].
fn standard_texts(dir: &Path) -> anyhow::Result<BTreeMap<String, String>> {
    let rust_std = Path::new(RUST_STD).file_name();
    let mut texts = BTreeMap::new();
    for entry in fs::read_dir(dir).with_context(|| format!("failed to read {}", dir.display()))? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "txt")
            && path.file_name() != rust_std
            && let Some(id) = path.file_stem().and_then(|stem| stem.to_str())
        {
            let text =
                fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
            texts.insert(id.to_owned(), text);
        }
    }
    Ok(texts)
}

/// Everything the notices are made from, read beforehand, so [`notices`] reads nothing but the crates' own
/// folders.
struct Inputs<'a> {
    app: &'a str,
    version: &'a str,
    target: &'a str,
    /// `cargo tree --prefix none --format {p}`'s output: what's linked.
    tree: &'a str,
    /// `cargo metadata --format-version 1`'s output: each package's licence and folder.
    metadata: &'a str,
    policy: Policy,
    config: Config,
    standard: BTreeMap<String, String>,
    fsr1: &'a str,
    /// [`RUST_STD`], as written.
    rust_std: &'a str,
    /// The text of each `in-workspace` entry's `file`, by that path. Read for every build, linked or not, so a
    /// file that moved fails at once.
    in_workspace: BTreeMap<String, String>,
}

impl Inputs<'_> {
    /// Where `licence` stands in the order the notices take one in for crate `krate` ([`CONFIG`]'s `prefer`,
    /// then the crate's own exceptions), or `None` if `deny.toml` doesn't allow it there.
    fn rank(&self, krate: &str, licence: &str) -> Option<usize> {
        self.policy.allows(krate, licence).then(|| {
            let prefer = &self.config.prefer;
            prefer.iter().position(|preferred| preferred == licence).unwrap_or(prefer.len())
        })
    }
}

/// `deny.toml`'s `[licenses]`: the allow list, and each crate's own exceptions.
#[derive(Debug)]
struct Policy {
    allow: Vec<String>,
    exceptions: BTreeMap<String, Vec<String>>,
}

impl Policy {
    fn parse(text: &str) -> anyhow::Result<Self> {
        #[derive(Deserialize)]
        struct Deny {
            licenses: Licenses,
        }
        #[derive(Deserialize)]
        struct Licenses {
            allow: Vec<String>,
            #[serde(default)]
            exceptions: Vec<Exception>,
        }
        #[derive(Deserialize)]
        struct Exception {
            #[serde(rename = "crate")]
            krate: String,
            allow: Vec<String>,
        }
        let deny: Deny = toml::from_str(text)?;
        let mut exceptions = BTreeMap::<String, Vec<String>>::new();
        for exception in deny.licenses.exceptions {
            exceptions.entry(exception.krate).or_default().extend(exception.allow);
        }
        Ok(Self { allow: deny.licenses.allow, exceptions })
    }

    /// Whether `deny.toml` allows `licence` for crate `krate`.
    fn allows(&self, krate: &str, licence: &str) -> bool {
        let own = self.exceptions.get(krate).map(Vec::as_slice).unwrap_or_default();
        self.allow.iter().chain(own).any(|allowed| allowed == licence)
    }
}

/// [`CONFIG`], as written.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Config {
    /// The order a licence is taken in under a choice; see the [module docs](self).
    #[serde(default)]
    prefer: Vec<String>,
    /// Build dependencies whose sources a build script compiles into the crate that depends on them, by name,
    /// each with why.
    #[serde(default)]
    compiled_in: BTreeMap<String, String>,
    #[serde(default)]
    vendored: Vec<Vendored>,
    #[serde(default)]
    unfiled: Vec<Unfiled>,
    #[serde(default)]
    source_header: Vec<SourceHeader>,
    #[serde(default)]
    in_workspace: Vec<InWorkspace>,
}

/// Third-party source kept in this repository and built by one of the workspace's own crates.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InWorkspace {
    #[serde(rename = "crate")]
    krate: String,
    name: String,
    version: String,
    license: String,
    /// Its licence's text, from the repository's root.
    file: String,
    #[expect(dead_code, reason = "for the person reading the file")]
    why: String,
}

/// A notice in compiled sources, checked against the package before printing one copy.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceHeader {
    #[serde(rename = "crate")]
    krate: String,
    version: String,
    files: Vec<String>,
    text: String,
}

/// A crate's licence files below its root, for code vendored in it: each is shipped or set aside.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Vendored {
    #[serde(rename = "crate")]
    krate: String,
    #[serde(default)]
    ship: Vec<String>,
    #[serde(default)]
    skip: Vec<String>,
    /// The crate's own licences whose text is among what `ship` ships, though it sits below the root.
    #[serde(default)]
    covers: BTreeMap<String, String>,
    #[expect(dead_code, reason = "for the person reading the file")]
    why: String,
}

/// A crate that ships no licence file: the licence it's taken under, the holders its standard text names
/// (one copyright line each) and where they come from, which the notices print above the text.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Unfiled {
    #[serde(rename = "crate")]
    krate: String,
    license: String,
    version: Option<String>,
    #[serde(default)]
    copyright: Vec<String>,
    holders: Option<String>,
    #[expect(dead_code, reason = "for the person reading the file")]
    why: String,
}

impl Config {
    fn parse(text: &str) -> anyhow::Result<Self> {
        let config: Self = toml::from_str(text).with_context(|| format!("invalid {CONFIG}"))?;
        let mut seen = BTreeSet::new();
        for entry in &config.vendored {
            let name = &entry.krate;
            ensure!(seen.insert(("vendored", name)), "{CONFIG} lists `{name}` twice in [[vendored]]");
            for (licence, path) in &entry.covers {
                ensure!(
                    entry.ship.contains(path),
                    "{CONFIG}'s [[vendored]] `{name}` must ship {path} for {licence}"
                );
            }
        }
        for entry in &config.in_workspace {
            let name = &entry.name;
            ensure!(seen.insert(("in-workspace", name)), "{CONFIG} lists `{name}` twice in [[in-workspace]]");
        }
        for entry in &config.unfiled {
            let name = &entry.krate;
            ensure!(
                parse_expression(&entry.license)?.len() == 1,
                "{CONFIG}'s [[unfiled]] `{name}` must choose one licence option, found {}",
                entry.license
            );
            ensure!(seen.insert(("unfiled", name)), "{CONFIG} lists `{name}` twice in [[unfiled]]");
            ensure!(
                entry.copyright.is_empty() || entry.version.is_some(),
                "{CONFIG}'s [[unfiled]] `{name}` must pin the version for its copyright holders"
            );
            ensure!(
                entry.copyright.is_empty() == entry.holders.is_none(),
                "{CONFIG}'s [[unfiled]] `{name}` must say where its `copyright` holders come from in \
                 `holders`, and give `holders` only with them"
            );
        }
        Ok(config)
    }
}

/// `cargo metadata`'s output, as far as the notices read it.
#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
    resolve: Resolve,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    version: String,
    license: Option<String>,
    license_file: Option<String>,
    manifest_path: PathBuf,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<NodeDep>,
}

#[derive(Deserialize)]
struct NodeDep {
    pkg: String,
    dep_kinds: Vec<DepKind>,
}

#[derive(Deserialize)]
struct DepKind {
    kind: Option<String>,
}

/// A crate as the notices give it: what it is, the licence taken and the texts that go with it (none for a
/// licence that asks for nothing).
#[derive(Debug)]
struct Entry {
    line: String,
    taken: String,
    texts: Vec<String>,
}

/// The notices of `inputs`' build.
fn notices(inputs: &Inputs<'_>) -> anyhow::Result<Notices> {
    let metadata: Metadata =
        serde_json::from_str(inputs.metadata).context("unexpected `cargo metadata` output")?;
    let packages = linked(inputs, &metadata)?;
    let mut problems = Vec::new();
    let mut entries = Vec::new();
    for package in packages {
        match entry(inputs, package) {
            Ok(entry) => entries.push(entry),
            Err(error) => problems.push(format!("{} {}: {error:#}", package.name, package.version)),
        }
    }
    let linked_names: BTreeSet<&str> =
        inputs.tree.lines().filter_map(|line| line.split_whitespace().next()).collect();
    for vendored in inputs.config.in_workspace.iter().filter(|v| linked_names.contains(v.krate.as_str())) {
        match in_workspace_entry(inputs, vendored) {
            Ok(entry) => entries.push(entry),
            Err(error) => problems.push(format!("{} {}: {error:#}", vendored.name, vendored.version)),
        }
    }
    if !problems.is_empty() {
        problems.sort();
        bail!(
            "the shipped notices can't be written for these crates ({DENY} says which licences may ship, and \
             {CONFIG} settles the rest):\n  {}",
            problems.join("\n  ")
        );
    }

    // Each licence text once, with every crate that ships it; the crates owing nothing by licence.
    let mut groups = BTreeMap::<(String, String), Vec<String>>::new();
    let mut owing_nothing = BTreeMap::<String, Vec<String>>::new();
    let crates = entries.len();
    for Entry { line, taken, texts } in entries {
        if texts.is_empty() {
            owing_nothing.entry(taken).or_default().push(line);
        } else {
            groups.entry((taken, texts.join("\n\n"))).or_default().push(line);
        }
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    for (_, lines) in &mut groups {
        lines.sort();
    }
    groups.sort_by(|((taken, _), lines), ((other_taken, _), other_lines)| {
        (taken, &lines[0]).cmp(&(other_taken, &other_lines[0]))
    });

    let rule = "=".repeat(80);
    let mut text = format!(
        "{app} {version}, built for {target}: the notices of the code it ships.\n\n\
         The fonts' licences are in content/NOTICES.txt beside this file. Below are AMD FSR 1's, then the\n\
         Rust standard library's, then each crate the build links with its licence (under a choice of\n\
         licences, the one taken), and each licence's text once, with every crate that ships that text.\n",
        app = inputs.app,
        version = inputs.version,
        target = inputs.target,
    );
    text.push_str(&format!(
        "\n{rule}\nAMD FidelityFX Super Resolution 1 (FSR 1)\n\nThe upscaler follows its method.\n\n{}\n",
        normalized(inputs.fsr1)
    ));
    text.push_str(&format!("\n{rule}\n{}\n", rust_std(inputs.rust_std)));
    if !owing_nothing.is_empty() {
        text.push_str(&format!("\n{rule}\nCrates under licences that ask for no notice in a binary\n"));
        for (taken, mut lines) in owing_nothing {
            lines.sort();
            text.push_str(&format!("\n{taken}\n"));
            for line in lines {
                text.push_str(&format!("  {line}\n"));
            }
        }
    }
    let group_count = groups.len();
    for ((taken, licence), lines) in groups {
        text.push_str(&format!("\n{rule}\n{taken}\n"));
        for line in lines {
            text.push_str(&format!("  {line}\n"));
        }
        text.push_str(&format!("\n{licence}\n"));
    }
    Ok(Notices { text, crates, groups: group_count })
}

/// [`RUST_STD`]'s text as it ships: without the note in its leading `#` lines.
fn rust_std(text: &str) -> String {
    let shipped: Vec<&str> = text.lines().skip_while(|line| line.starts_with('#')).collect();
    normalized(&shipped.join("\n"))
}

/// The third-party packages `inputs`' build links, from its tree, and the build dependencies [`CONFIG`]
/// says are compiled into them; sorted by name and version.
fn linked<'m>(inputs: &Inputs<'_>, metadata: &'m Metadata) -> anyhow::Result<Vec<&'m Package>> {
    let mut by_name = BTreeMap::<(&str, &str), Vec<&Package>>::new();
    for package in &metadata.packages {
        by_name.entry((&package.name, &package.version)).or_default().push(package);
    }
    let mut linked = BTreeMap::<&str, &Package>::new();
    for line in inputs.tree.lines() {
        let mut words = line.split_whitespace();
        let (Some(name), Some(version)) = (words.next(), words.next()) else { continue };
        let version =
            version.strip_prefix('v').with_context(|| format!("unexpected `cargo tree` line {line:?}"))?;
        let package = match by_name.get(&(name, version)).map(Vec::as_slice) {
            Some([package]) => *package,
            Some(_) => bail!("`cargo metadata` has several packages {name} {version}"),
            None => bail!("`cargo tree` names {name} {version}, which `cargo metadata` doesn't have"),
        };
        linked.insert(&package.id, package);
    }
    let by_id: BTreeMap<&str, &Package> = metadata.packages.iter().map(|p| (p.id.as_str(), p)).collect();
    let mut compiled_in = Vec::new();
    for node in metadata.resolve.nodes.iter().filter(|node| linked.contains_key(node.id.as_str())) {
        for dep in &node.deps {
            let is_build = dep.dep_kinds.iter().any(|kind| kind.kind.as_deref() == Some("build"));
            let package =
                by_id.get(dep.pkg.as_str()).context("`cargo metadata` resolves a package it lacks")?;
            if is_build && inputs.config.compiled_in.contains_key(&package.name) {
                compiled_in.push(*package);
            }
        }
    }
    linked.extend(compiled_in.into_iter().map(|package| (package.id.as_str(), package)));
    let members: BTreeSet<&str> = metadata.workspace_members.iter().map(String::as_str).collect();
    let mut packages: Vec<&Package> =
        linked.into_values().filter(|package| !members.contains(package.id.as_str())).collect();
    packages.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(packages)
}

/// `package`'s entry: its licence chosen, and its texts read, or why it can't be given.
fn entry(inputs: &Inputs<'_>, package: &Package) -> anyhow::Result<Entry> {
    let expression = package.license.as_deref().context("its manifest names no licence expression")?;
    let options = parse_expression(expression)?;
    let dir = package.manifest_path.parent().context("a manifest path has a folder")?;
    let files = LicenceFiles::find(dir, package.license_file.as_deref())?;
    let vendored = vendored_texts(inputs, package, dir, &files.below)?;
    let config = &inputs.config;
    let covered: BTreeSet<&str> = config
        .vendored
        .iter()
        .filter(|entry| entry.krate == package.name)
        .flat_map(|entry| entry.covers.keys().map(String::as_str))
        .collect();

    let mut allowed: Vec<(Vec<usize>, &Vec<String>)> = options
        .iter()
        .filter_map(|option| {
            let ranks: Option<Vec<usize>> =
                option.iter().map(|licence| inputs.rank(&package.name, licence)).collect();
            ranks.map(|mut ranks| {
                ranks.sort_unstable_by(|a, b| b.cmp(a));
                (ranks, option)
            })
        })
        .collect();
    ensure!(!allowed.is_empty(), "it's under `{expression}`, which offers no licence {DENY} allows");
    let strangers: Vec<&str> = covered
        .iter()
        .copied()
        .filter(|licence| !options.iter().flatten().any(|offered| offered == licence))
        .collect();
    ensure!(
        strangers.is_empty(),
        "its [[vendored]] entry covers what `{expression}` doesn't offer: {}",
        strangers.join(", ")
    );
    // The option whose least preferred licence is most preferred.
    allowed.sort();

    let unfiled = config.unfiled.iter().find(|entry| entry.krate == package.name);
    let (taken, texts) = match unfiled {
        Some(unfiled) => {
            if let Some(version) = &unfiled.version {
                ensure!(
                    version == &package.version,
                    "review copyright holders pinned to {version} in {CONFIG}"
                );
            }
            ensure!(
                !files.holds_a_licence(),
                "it ships licence files now ({}): remove its [[unfiled]] entry",
                files.names().join(", ")
            );
            let option = parse_expression(&unfiled.license)
                .ok()
                .and_then(|options| options.into_iter().next())
                .filter(|option| allowed.iter().any(|(_, allowed)| same_licences(allowed, option)))
                .with_context(|| {
                    format!(
                        "its [[unfiled]] entry takes `{}`, which isn't one of `{expression}`'s that {DENY} allows",
                        unfiled.license
                    )
                })?;
            // A NOTICE or COPYRIGHT it ships goes with the standard text.
            let mut texts = standard(inputs, &option, unfiled, &covered)?;
            texts.extend(files.root.values().cloned());
            (option, texts)
        }
        None => {
            let chosen = allowed
                .iter()
                .find_map(|(_, option)| files.texts_for(option, &covered).map(|texts| (option, texts)));
            let Some((option, texts)) = chosen else {
                let owed: BTreeSet<&str> = allowed
                    .iter()
                    .flat_map(|(_, option)| option.iter().map(String::as_str))
                    .filter(|licence| !OWES_NOTHING.contains(licence))
                    .collect();
                bail!(
                    "it's under `{expression}` and ships no licence text for {}{}: give the licence it takes and \
                     the copyright in an [[unfiled]] entry",
                    owed.into_iter().collect::<Vec<_>>().join(" or "),
                    if files.root.is_empty() {
                        String::new()
                    } else {
                        format!(" (it has {})", files.names().join(", "))
                    }
                )
            };
            (option.to_vec(), texts)
        }
    };
    let taken_line = taken.join(" AND ");
    let mut line = format!("{} {}", package.name, package.version);
    if expression != taken_line {
        line.push_str(&format!(", under {expression}"));
    }
    if taken.iter().any(|licence| NAMES_ITS_SOURCE.contains(&licence.as_str())) {
        line.push_str(&format!(
            "; its source: https://crates.io/crates/{}/{}",
            package.name, package.version
        ));
    }
    let mut texts = texts;
    texts.extend(vendored);
    for header in config.source_header.iter().filter(|header| header.krate == package.name) {
        ensure!(
            header.version == package.version,
            "review source headers pinned to {} in {CONFIG}",
            header.version
        );
        let text = normalized(&header.text);
        ensure!(!text.is_empty() && !header.files.is_empty(), "empty source header in {CONFIG}");
        for path in &header.files {
            ensure!(read_text(&dir.join(path))?.contains(&text), "review changed source header in {path}");
        }
        if !texts.contains(&text) {
            texts.push(text);
        }
    }
    Ok(Entry { line, taken: taken_line, texts })
}

/// The entry of third-party source one of the workspace's crates builds.
fn in_workspace_entry(inputs: &Inputs<'_>, vendored: &InWorkspace) -> anyhow::Result<Entry> {
    let InWorkspace { krate, name, version, license, file, .. } = vendored;
    ensure!(inputs.policy.allows(krate, license), "it's under `{license}`, which {DENY} doesn't allow");
    let text = normalized(inputs.in_workspace.get(file).with_context(|| format!("{file} wasn't read"))?);
    ensure!(!text.is_empty(), "{file} is empty");
    Ok(Entry { line: format!("{name} {version}"), taken: license.clone(), texts: vec![text] })
}

/// Whether two options take the same licences.
fn same_licences(one: &[String], other: &[String]) -> bool {
    one.iter().collect::<BTreeSet<_>>() == other.iter().collect::<BTreeSet<_>>()
}

/// The standard texts of `option`'s licences that ask for one, for a crate that ships none at its root, with
/// its copyright filled in. A licence with no standard text must be among what its `vendored` entry ships
/// (`covered`), as a font's own licence is.
fn standard(
    inputs: &Inputs<'_>,
    option: &[String],
    unfiled: &Unfiled,
    covered: &BTreeSet<&str>,
) -> anyhow::Result<Vec<String>> {
    let mut texts = Vec::new();
    for licence in option.iter().filter(|licence| !OWES_NOTHING.contains(&licence.as_str())) {
        let Some(template) = inputs.standard.get(licence) else {
            ensure!(
                covered.contains(licence.as_str()),
                "{STANDARD_TEXTS}/ has no standard text for {licence}, and its [[vendored]] entry ships none"
            );
            continue;
        };
        let text = if template.contains("{copyright}") {
            ensure!(
                !unfiled.copyright.is_empty(),
                "{licence}'s text names a copyright holder: give `copyright` in its [[unfiled]] entry"
            );
            // The template's copyright line once for each holder, below where they come from.
            let holders = unfiled.holders.as_deref().unwrap_or_default();
            let lines: Vec<String> = template
                .lines()
                .map(|line| {
                    if !line.contains("{copyright}") {
                        return line.to_owned();
                    }
                    let each = unfiled.copyright.iter().map(|holder| line.replace("{copyright}", holder));
                    each.collect::<Vec<_>>().join("\n")
                })
                .collect();
            format!(
                "No licence file ships in these crates' packages: the holders below are {holders}.\n\n{}",
                lines.join("\n")
            )
        } else {
            template.clone()
        };
        texts.push(normalized(&text));
    }
    Ok(texts)
}

/// The texts [`CONFIG`]'s `vendored` ships for `package`, checking every licence file `below` its root is
/// listed, and every file listed is there. What it ships may be any file below the root: a font's licence is
/// named for the font. Each text is labelled with the file it comes from, under its crate's group.
fn vendored_texts(
    inputs: &Inputs<'_>,
    package: &Package,
    dir: &Path,
    below: &BTreeSet<String>,
) -> anyhow::Result<Vec<String>> {
    let entry = inputs.config.vendored.iter().find(|entry| entry.krate == package.name);
    let listed: BTreeSet<&str> =
        entry.iter().flat_map(|entry| entry.ship.iter().chain(&entry.skip)).map(String::as_str).collect();
    let unlisted: Vec<&str> =
        below.iter().map(String::as_str).filter(|file| !listed.contains(file)).collect();
    ensure!(
        unlisted.is_empty(),
        "it holds licence files below its root that [[vendored]] doesn't ship or skip: {}",
        unlisted.join(", ")
    );
    let missing: Vec<&str> = listed.iter().copied().filter(|file| !dir.join(file).is_file()).collect();
    ensure!(missing.is_empty(), "its [[vendored]] entry lists what it doesn't hold: {}", missing.join(", "));
    let mut texts = Vec::new();
    for file in entry.iter().flat_map(|entry| &entry.ship) {
        let text = read_text(&dir.join(file))?;
        texts.push(format!("Vendored in {}, its {file}:\n\n{text}", package.name));
    }
    Ok(texts)
}

/// A crate's licence files: at its root, by name, and below it, by path relative to it with `/`.
struct LicenceFiles {
    root: BTreeMap<String, String>,
    below: BTreeSet<String>,
}

impl LicenceFiles {
    fn find(dir: &Path, license_file: Option<&str>) -> anyhow::Result<Self> {
        let mut root = BTreeMap::new();
        let mut below = BTreeSet::new();
        let mut folders = vec![(dir.to_owned(), String::new())];
        while let Some((folder, prefix)) = folders.pop() {
            let entries =
                fs::read_dir(&folder).with_context(|| format!("failed to read {}", folder.display()))?;
            for entry in entries {
                let entry = entry?;
                let Ok(name) = entry.file_name().into_string() else { continue };
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    folders.push((entry.path(), format!("{prefix}{name}/")));
                } else if kind.is_file() && is_licence_file(&name) {
                    if prefix.is_empty() {
                        root.insert(name.clone(), read_text(&entry.path())?);
                    } else {
                        below.insert(format!("{prefix}{name}"));
                    }
                }
            }
        }
        if let Some(file) = license_file
            && !root.contains_key(file)
        {
            let path = dir.join(file);
            let text = read_text(&path).context("its manifest's license-file")?;
            below.remove(file);
            root.insert(file.to_owned(), text);
        }
        Ok(Self { root, below })
    }

    fn names(&self) -> Vec<&str> {
        self.root.keys().map(String::as_str).collect()
    }

    /// Whether a file at its root is a licence (`LICENSE*`, `LICENCE*`, `COPYING*`, `UNLICENSE*`), and not only
    /// a `NOTICE` or `COPYRIGHT`, which goes with one.
    fn holds_a_licence(&self) -> bool {
        self.root.keys().any(|name| is_licence_proper(name))
    }

    /// The texts that go with taking `option`, or `None` if the crate lacks one a licence in it asks for. A
    /// licence in `covered` has its text among what `vendored` ships.
    fn texts_for(&self, option: &[String], covered: &BTreeSet<&str>) -> Option<Vec<String>> {
        let owed: Vec<&str> =
            option.iter().map(String::as_str).filter(|licence| !OWES_NOTHING.contains(licence)).collect();
        if owed.is_empty() {
            return Some(Vec::new());
        }
        let named: Vec<(&String, BTreeSet<&str>)> =
            self.root.iter().map(|(name, text)| (text, file_families(name))).collect();
        let split = named.iter().any(|(_, families)| !families.is_empty());
        let mut texts = Vec::new();
        for licence in owed.iter().filter(|licence| !covered.contains(*licence)) {
            let family = licence_family(licence);
            let own: Vec<&String> = named
                .iter()
                .filter(|(_, families)| families.contains(family))
                .map(|(text, _)| *text)
                .collect();
            if own.is_empty() && (split || !self.holds_a_licence()) {
                return None;
            }
            texts.extend(own);
        }
        // What names no licence (a plain LICENSE, a NOTICE, a COPYRIGHT) goes with any.
        texts.extend(named.iter().filter(|(_, families)| families.is_empty()).map(|(text, _)| *text));
        texts.sort();
        texts.dedup();
        Some(texts.into_iter().cloned().collect())
    }
}

/// Whether a licence file named `name` is a licence's own text, by name, rather than a `NOTICE` or
/// `COPYRIGHT` that accompanies one.
fn is_licence_proper(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["license", "licence", "copying", "unlicense"].iter().any(|start| lower.starts_with(start))
}

/// Whether a file named `name` holds a licence: its name starts as licence files' do, and it isn't source.
fn is_licence_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let licence_name = ["license", "licence", "copying", "copyright", "notice", "unlicense"]
        .iter()
        .any(|start| lower.starts_with(start));
    let source =
        Path::new(&lower).extension().and_then(|extension| extension.to_str()).is_some_and(|extension| {
            ["rs", "c", "h", "cc", "cpp", "hpp", "py", "toml", "json"].contains(&extension)
        });
    licence_name && !source
}

/// The licence families a licence file's name names (`LICENSE-APACHE` names `apache`), none for a plain one.
fn file_families(name: &str) -> BTreeSet<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("unlicense") {
        return BTreeSet::from(["unlicense"]);
    }
    let rest = ["license", "licence", "copying", "copyright", "notice"]
        .iter()
        .find_map(|start| lower.strip_prefix(start))
        .unwrap_or(&lower);
    rest.split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(|word| match word {
            word if word.starts_with("apache") => Some("apache"),
            word if word.starts_with("bsd") => Some("bsd"),
            word if word.starts_with("gpl") || word.starts_with("lgpl") || word.starts_with("agpl") => {
                Some("gpl")
            }
            "boost" | "bsl" => Some("bsl"),
            "mit" => Some("mit"),
            "zlib" => Some("zlib"),
            "unicode" => Some("unicode"),
            "isc" => Some("isc"),
            "cdla" => Some("cdla"),
            "mpl" => Some("mpl"),
            "cc0" => Some("cc0"),
            "ofl" => Some("ofl"),
            "0bsd" => Some("0bsd"),
            _ => None,
        })
        .collect()
}

/// The family a licence's files are named for: `Apache-2.0 WITH LLVM-exception` and `Apache-2.0` are both
/// `apache`, `BSD-3-Clause` is `bsd`.
fn licence_family(licence: &str) -> &'static str {
    let lower = licence.to_ascii_lowercase();
    let stem = lower.split(['-', ' ']).next().unwrap_or_default();
    match stem {
        "apache" => "apache",
        "bsd" => "bsd",
        "mit" => "mit",
        "zlib" => "zlib",
        "unicode" => "unicode",
        "isc" => "isc",
        "cdla" => "cdla",
        "mpl" => "mpl",
        "cc0" => "cc0",
        "bsl" => "bsl",
        "ofl" => "ofl",
        "0bsd" => "0bsd",
        "unlicense" => "unlicense",
        _ => "other",
    }
}

/// A licence text as the notices give it: UTF-8 (anything else replaced), with no byte-order mark, its lines
/// ending in `\n` with no trailing spaces, and no blank lines around it.
fn normalized(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.join("\n").trim_matches('\n').to_owned()
}

fn read_text(path: &Path) -> anyhow::Result<String> {
    let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
    Ok(normalized(&String::from_utf8_lossy(&bytes)))
}

/// An SPDX licence expression as the choices it offers: each a set of licences taken together, in the order
/// written. `/` is the old spelling of `OR`, and `WITH` binds an exception to its licence.
fn parse_expression(expression: &str) -> anyhow::Result<Vec<Vec<String>>> {
    let spaced = expression.replace('(', " ( ").replace(')', " ) ").replace('/', " OR ");
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let mut parser = Parser { words: &words, at: 0 };
    let options = parser.or().with_context(|| format!("can't read the licence expression `{expression}`"))?;
    ensure!(parser.at == words.len(), "can't read the licence expression `{expression}`");
    Ok(options)
}

struct Parser<'a> {
    words: &'a [&'a str],
    at: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.words.get(self.at).copied()
    }

    fn or(&mut self) -> anyhow::Result<Vec<Vec<String>>> {
        let mut options = self.and()?;
        while self.peek().is_some_and(|word| word.eq_ignore_ascii_case("OR")) {
            self.at += 1;
            options.extend(self.and()?);
        }
        Ok(options)
    }

    fn and(&mut self) -> anyhow::Result<Vec<Vec<String>>> {
        let mut options = self.atom()?;
        while self.peek().is_some_and(|word| word.eq_ignore_ascii_case("AND")) {
            self.at += 1;
            let right = self.atom()?;
            options = options
                .iter()
                .flat_map(|left| {
                    right.iter().map(move |right| {
                        let mut both = left.clone();
                        both.extend(right.iter().filter(|licence| !left.contains(licence)).cloned());
                        both
                    })
                })
                .collect();
        }
        Ok(options)
    }

    fn atom(&mut self) -> anyhow::Result<Vec<Vec<String>>> {
        let word = self.peek().context("the expression ends early")?;
        self.at += 1;
        if word == "(" {
            let options = self.or()?;
            ensure!(self.peek() == Some(")"), "a `(` isn't closed");
            self.at += 1;
            return Ok(options);
        }
        ensure!(
            !["AND", "OR", "WITH", ")"].iter().any(|operator| word.eq_ignore_ascii_case(operator)),
            "`{word}` where a licence should be"
        );
        let mut licence = word.to_owned();
        if self.peek().is_some_and(|word| word.eq_ignore_ascii_case("WITH")) {
            let exception = self.words.get(self.at + 1).context("a `WITH` names no exception")?;
            licence = format!("{licence} WITH {exception}");
            self.at += 2;
        }
        Ok(vec![vec![licence]])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    #[test]
    fn reads_licence_expressions_as_their_choices() {
        let read = |expression| parse_expression(expression).unwrap();
        assert_eq!(read("MIT"), [["MIT"]]);
        assert_eq!(read("MIT OR Apache-2.0"), [["MIT"], ["Apache-2.0"]]);
        assert_eq!(read("MIT/Apache-2.0"), [["MIT"], ["Apache-2.0"]]);
        assert_eq!(
            read("(MIT OR Apache-2.0) AND Unicode-3.0"),
            [["MIT", "Unicode-3.0"], ["Apache-2.0", "Unicode-3.0"]]
        );
        assert_eq!(read("Apache-2.0 AND ISC"), [["Apache-2.0", "ISC"]]);
        assert_eq!(
            read("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"),
            [vec!["Apache-2.0 WITH LLVM-exception"], vec!["Apache-2.0"], vec!["MIT"]]
        );
        for broken in ["", "MIT OR", "(MIT", "MIT Apache-2.0", "AND MIT", "MIT WITH"] {
            assert!(parse_expression(broken).is_err(), "{broken:?}");
        }
    }

    #[test]
    fn file_names_say_which_licence_they_hold() {
        assert_eq!(licence_family("CDLA-Permissive-2.0"), "cdla");
        assert_eq!(file_families("LICENSE-CDLA-Permissive-2.0"), BTreeSet::from(["cdla"]));
        assert_eq!(file_families("LICENSE-APACHE"), BTreeSet::from(["apache"]));
        assert_eq!(file_families("LICENSE-MIT.md"), BTreeSet::from(["mit"]));
        assert_eq!(file_families("LICENSE.BSD-3-Clause"), BTreeSet::from(["bsd"]));
        assert_eq!(file_families("LICENSE-GPLv2"), BTreeSet::from(["gpl"]));
        assert_eq!(file_families("UNLICENSE"), BTreeSet::from(["unlicense"]));
        for plain in [
            "LICENSE",
            "LICENSE.txt",
            "COPYING",
            "NOTICE",
            "COPYRIGHT",
            "LICENSE-THIRD-PARTY",
            "LICENSE-BoringSSL",
        ] {
            assert!(file_families(plain).is_empty(), "{plain}");
        }
        assert!(
            is_licence_file("LICENSE-MIT") && is_licence_file("copying.txt") && is_licence_file("NOTICE")
        );
        assert!(!is_licence_file("copying.rs") && !is_licence_file("README.md") && !is_licence_file("src"));
        assert_eq!(licence_family("Apache-2.0 WITH LLVM-exception"), "apache");
        assert_eq!(licence_family("BSD-2-Clause"), "bsd");
    }

    const DENY_FIXTURE: &str = r#"
        [licenses]
        allow = ["Zlib", "MIT", "BSD-3-Clause", "Apache-2.0"]
        exceptions = [{ crate = "buffer", allow = ["MPL-2.0"] }]
    "#;

    const MIT_A: &str = "MIT License\n\nCopyright (c) Ada\n\nPermission is hereby granted.\n";
    const MIT_B: &str = "MIT License\r\n\r\nCopyright (c) Bo   \r\n\r\nPermission is hereby granted.\r\n";
    const APACHE: &str = "Apache License\nVersion 2.0, January 2004\n";

    /// A registry folder of crates and a workspace's `cargo metadata` and `cargo tree` over them.
    struct Fixture {
        dir: PathBuf,
        members: Vec<String>,
        in_workspace: BTreeMap<String, String>,
        packages: Vec<serde_json::Value>,
        nodes: Vec<serde_json::Value>,
        tree: Vec<String>,
        config: String,
        deny: String,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            // Tests run at once, each with fixtures of its own.
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let next = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("xtask-notices-{name}-{}-{next}", std::process::id()));
            workspace::remove_dir_if_exists(&dir).unwrap();
            let mut fixture = Self {
                dir,
                members: vec!["game 0.2.0".into()],
                in_workspace: BTreeMap::new(),
                packages: Vec::new(),
                nodes: Vec::new(),
                tree: Vec::new(),
                config: String::new(),
                deny: DENY_FIXTURE.to_owned(),
            };
            // The app, a workspace member, whose own crate isn't named.
            fixture.package("game", "0.2.0", Some("MIT"), &[], true);
            fixture
        }

        /// A package `name` 1.0.0 under `license` holding `files`; linked when `linked`.
        fn package(
            &mut self,
            name: &str,
            version: &str,
            license: Option<&str>,
            files: &[(&str, &str)],
            linked: bool,
        ) -> &mut Self {
            let folder = self.dir.join(format!("{name}-{version}"));
            fs::create_dir_all(folder.join("src")).unwrap();
            fs::write(folder.join("Cargo.toml"), "").unwrap();
            fs::write(folder.join("src/lib.rs"), "").unwrap();
            for (file, text) in files {
                let path = folder.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            self.packages.push(json!({
                "id": format!("{name} {version}"),
                "name": name,
                "version": version,
                "license": license,
                "license_file": null,
                "manifest_path": folder.join("Cargo.toml"),
            }));
            self.nodes.push(json!({ "id": format!("{name} {version}"), "deps": [] }));
            if linked {
                self.tree.push(format!("{name} v{version}"));
            }
            self
        }

        /// Makes `name` a build dependency of `of`.
        fn builds(&mut self, of: &str, name: &str) -> &mut Self {
            let node = self
                .nodes
                .iter_mut()
                .find(|node| node["id"].as_str().unwrap().starts_with(&format!("{of} ")))
                .unwrap();
            let dep = self.packages.iter().find(|p| p["name"] == name).unwrap()["id"].clone();
            node["deps"]
                .as_array_mut()
                .unwrap()
                .push(json!({ "pkg": dep, "dep_kinds": [{ "kind": "build" }] }));
            self
        }

        fn metadata(&self) -> String {
            json!({
                "packages": self.packages,
                "workspace_members": self.members,
                "resolve": { "nodes": self.nodes },
            })
            .to_string()
        }

        fn notices(&self) -> anyhow::Result<Notices> {
            let metadata = self.metadata();
            let tree = self.tree.join("\n");
            let standard = BTreeMap::from([
                ("MIT".to_owned(), "Copyright (c) {copyright}\n\nPermission is hereby granted.\n".to_owned()),
                ("Apache-2.0".to_owned(), APACHE.to_owned()),
            ]);
            notices(&Inputs {
                app: "game",
                version: "0.2.0",
                target: "aarch64-apple-darwin",
                tree: &tree,
                metadata: &metadata,
                policy: Policy::parse(&self.deny).unwrap(),
                config: Config::parse(&self.config).unwrap(),
                standard,
                fsr1: "Copyright (c) 2021 Advanced Micro Devices, Inc.\n\nPermission is hereby granted.\n",
                rust_std: "# How it was derived.\n# More.\nThe Rust standard library (Rust 1.0.0)\n\nstd's notice.\n",
                in_workspace: self.in_workspace.clone(),
            })
        }

        fn error(&self) -> String {
            format!("{:#}", self.notices().unwrap_err())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = workspace::remove_dir_if_exists(&self.dir);
        }
    }

    /// The crates the game links, a little of each kind the real tree has.
    fn linked_crates() -> Fixture {
        let mut fixture = Fixture::new("crates");
        fixture
            .package("alpha", "1.0.0", Some("MIT"), &[("LICENSE", MIT_A)], true)
            .package(
                "beta",
                "2.1.0",
                Some("MIT OR Apache-2.0"),
                &[("LICENSE-MIT", MIT_A), ("LICENSE-APACHE", APACHE)],
                true,
            )
            .package("gamma", "0.3.0", Some("MIT"), &[("LICENSE.txt", MIT_B)], true)
            .package("metal-fx", "0.3.2", Some("Zlib OR Apache-2.0 OR MIT"), &[], true)
            .package(
                "delta",
                "1.0.0",
                Some("Apache-2.0 OR MIT"),
                &[("LICENSE-APACHE", APACHE), ("NOTICE", "Delta's notice.")],
                true,
            )
            .package("unlinked", "1.0.0", Some("GPL-3.0"), &[], false)
            .package("bindings-sys", "0.1.0", Some("MIT"), &[("LICENSE", MIT_A)], true)
            .package(
                "bindings-src",
                "0.1.0",
                Some("MIT"),
                &[("LICENSE", MIT_B), ("vendor/LICENSE", "Vendored C's licence."), ("vendor/COPYING", "GPL")],
                false,
            )
            .builds("bindings-sys", "bindings-src");
        fixture.config = r#"
            prefer = ["Zlib", "MIT", "BSD-3-Clause", "Apache-2.0"]

            [compiled-in]
            bindings-src = "its build script compiles the vendored C into bindings-sys"

            [[vendored]]
            crate = "bindings-src"
            ship = ["vendor/LICENSE"]
            skip = ["vendor/COPYING"]
            why = "the C, taken under its own licence and not the GPL"
        "#
        .to_owned();
        fixture
    }

    /// Each licence text once, naming every crate that ships it, under the licence taken: MIT before Apache
    /// (the prefer list's order), Zlib needing no text, a build dependency compiled in, a vendored licence.
    #[test]
    fn groups_the_crates_by_licence_text() {
        let fixture = linked_crates();
        let notices = fixture.notices().unwrap();
        let text = &notices.text;
        assert_eq!(notices.crates, 7, "{text}");
        assert!(
            text.starts_with(
                "game 0.2.0, built for aarch64-apple-darwin: the notices of the code it ships.\n"
            )
        );
        assert!(text.contains("content/NOTICES.txt"), "it points at the fonts'");
        assert!(!text.contains("unlinked") && !text.contains("game 0.2.0\n"), "{text}");

        // alpha, beta (under MIT, of its choice) and bindings-sys ship one text.
        let group = format!(
            "{}\nMIT\n  alpha 1.0.0\n  beta 2.1.0, under MIT OR Apache-2.0\n  bindings-sys 0.1.0\n\nMIT License\n\nCopyright (c) Ada\n\nPermission is hereby granted.\n",
            "=".repeat(80)
        );
        assert!(text.contains(&group), "{text}");
        // gamma's text is its own, its line endings and trailing spaces aside; Apache's appears only with delta's
        // notice, as delta has no MIT text.
        assert!(text.contains(
            "MIT\n  gamma 0.3.0\n\nMIT License\n\nCopyright (c) Bo\n\nPermission is hereby granted.\n"
        ));
        assert!(text.contains("Apache-2.0\n  delta 1.0.0, under Apache-2.0 OR MIT\n\nApache License\nVersion 2.0, January 2004\n\nDelta's notice.\n"), "{text}");
        assert_eq!(text.matches("Apache License").count(), 1, "beta's Apache text isn't taken");
        // Zlib asks nothing of a binary: named, with no text.
        assert!(text.contains("Crates under licences that ask for no notice in a binary\n\nZlib\n  metal-fx 0.3.2, under Zlib OR Apache-2.0 OR MIT\n"));
        // The build dependency compiled in, with the vendored C's licence it ships and not the one it skips.
        assert!(text.contains("MIT\n  bindings-src 0.1.0\n\nMIT License\n\nCopyright (c) Bo\n\nPermission is hereby granted.\n\nVendored in bindings-src, its vendor/LICENSE:\n\nVendored C's licence.\n"), "{text}");
        assert!(!text.contains("GPL"));
        // FSR 1's, always, then the standard library's, without its note.
        let rule = "=".repeat(80);
        assert!(text.contains(&format!("AMD FidelityFX Super Resolution 1 (FSR 1)\n\nThe upscaler follows its method.\n\nCopyright (c) 2021 Advanced Micro Devices, Inc.\n\nPermission is hereby granted.\n\n{rule}\nThe Rust standard library (Rust 1.0.0)\n\nstd's notice.\n\n{rule}\n")), "{text}");
        assert!(!text.contains("How it was derived"));
        assert_eq!(notices.groups, 4, "alpha's, gamma's, delta's and bindings-src's");
        assert!(!text.contains(&fixture.dir.display().to_string()), "no paths");
    }

    /// The same build writes the same bytes, whatever order cargo lists its packages in.
    #[test]
    fn the_bytes_are_stable() {
        let mut fixture = linked_crates();
        let first = fixture.notices().unwrap().text;
        assert_eq!(fixture.notices().unwrap().text, first);
        fixture.packages.reverse();
        fixture.nodes.reverse();
        fixture.tree.reverse();
        fixture.tree.push("alpha v1.0.0 (*)".into());
        assert_eq!(fixture.notices().unwrap().text, first);
    }

    /// Source kept in the repository is named in a build that links the crate which compiles it, and only there.
    #[test]
    fn third_party_source_in_a_workspace_crate_is_named_when_its_linked() {
        let mut fixture = linked_crates();
        fixture.config.push_str(
            r#"
            [[in-workspace]]
            crate = "engine_native_sys"
            name = "Some Physics"
            version = "5.7.0"
            license = "MIT"
            file = "third_party/physics/LICENSE"
            why = "fixture"
            "#,
        );
        fixture
            .in_workspace
            .insert("third_party/physics/LICENSE".into(), "Copyright Cy\r\n\r\nGranted.\n".into());
        let without = fixture.notices().unwrap();
        assert!(!without.text.contains("Some Physics") && !without.text.contains("Cy"), "{}", without.text);

        // As cargo names a workspace member.
        fixture.tree.push("engine_native_sys v0.2.0 (/work/engine/crates/engine_native_sys)".into());
        fixture.packages.push(json!({
            "id": "engine_native_sys 0.2.0", "name": "engine_native_sys", "version": "0.2.0", "license": "MIT",
            "license_file": null, "manifest_path": "/work/engine/crates/engine_native_sys/Cargo.toml",
        }));
        fixture.members.push("engine_native_sys 0.2.0".into());
        let with = fixture.notices().unwrap();
        assert_eq!((with.crates, with.groups), (without.crates + 1, without.groups + 1));
        assert!(
            with.text.contains("MIT\n  Some Physics 5.7.0\n\nCopyright Cy\n\nGranted.\n"),
            "{}",
            with.text
        );
        assert!(!with.text.contains("engine_native_sys"), "the crate itself is ours");

        fixture.deny = DENY_FIXTURE.replace("\"MIT\", ", "");
        assert!(fixture.error().contains("Some Physics 5.7.0: it's under `MIT`"), "{}", fixture.error());
        fixture.deny = DENY_FIXTURE.to_owned();
        fixture.in_workspace.clear();
        assert!(fixture.error().contains("Some Physics 5.7.0: third_party/physics/LICENSE wasn't read"));
    }

    /// Jolt's own entry: the crate that builds it, the version its README pins, and its licence as vendored.
    #[test]
    fn jolts_notice_is_the_vendored_librarys() {
        let root = workspace::root();
        let config = Config::parse(&fs::read_to_string(root.join(CONFIG)).unwrap()).unwrap();
        let jolt = config.in_workspace.iter().find(|entry| entry.krate == "sapphire_jolt_sys").unwrap();
        assert!(root.join("crates").join(&jolt.krate).is_dir());
        let readme = fs::read_to_string(root.join("third_party/jolt/README.md")).unwrap();
        assert!(readme.starts_with(&format!("# {} {}\n", jolt.name, jolt.version)), "{jolt:?}");
        let licence = fs::read_to_string(root.join(&jolt.file)).unwrap();
        assert!(licence.contains("Jorrit Rouwe") && licence.contains("Permission is hereby granted"));
    }

    #[test]
    fn a_missing_licence_file_fails_naming_the_crate() {
        let mut fixture = linked_crates();
        fixture.package("bare", "0.1.0", Some("MIT OR Apache-2.0"), &[], true);
        let error = fixture.error();
        assert!(
            error.contains(
                "bare 0.1.0: it's under `MIT OR Apache-2.0` and ships no licence text for Apache-2.0 or MIT"
            ),
            "{error}"
        );

        // A crate that splits its texts by licence has none for one it doesn't name.
        let mut fixture = linked_crates();
        fixture.package(
            "split",
            "0.1.0",
            Some("MIT"),
            &[("LICENSE-APACHE", APACHE), ("COPYRIGHT", "see LICENSE-*")],
            true,
        );
        assert!(fixture.error().contains("split 0.1.0: it's under `MIT` and ships no licence text for MIT (it has COPYRIGHT, LICENSE-APACHE)"));
    }

    #[test]
    fn a_licence_outside_the_allow_list_fails_naming_it() {
        let mut fixture = linked_crates();
        fixture.package("copyleft", "3.0.0", Some("GPL-3.0-only"), &[("LICENSE", "GPL")], true);
        let error = fixture.error();
        assert!(
            error.contains(
                "copyleft 3.0.0: it's under `GPL-3.0-only`, which offers no licence deny.toml allows"
            ),
            "{error}"
        );

        // A crate's own exception allows it there alone, and the notices say where its source is.
        let mut fixture = linked_crates();
        fixture
            .package(
                "buffer",
                "9.0.0",
                Some("MPL-2.0"),
                &[("LICENSE", "Mozilla Public License Version 2.0")],
                true,
            )
            .package(
                "other-buffer",
                "1.0.0",
                Some("MPL-2.0"),
                &[("LICENSE", "Mozilla Public License Version 2.0")],
                true,
            );
        let error = fixture.error();
        assert!(
            error.contains("other-buffer 1.0.0: it's under `MPL-2.0`, which offers no licence"),
            "{error}"
        );
        assert!(!error.contains("buffer 9.0.0"));
        fixture.packages.pop();
        fixture.tree.pop();
        let text = fixture.notices().unwrap().text;
        assert!(
            text.contains("MPL-2.0\n  buffer 9.0.0; its source: https://crates.io/crates/buffer/9.0.0\n"),
            "{text}"
        );
    }

    #[test]
    fn a_source_notice_is_checked_and_shipped_once_beside_the_package_licence() {
        let mut fixture = Fixture::new("headers");
        fixture.package(
            "native",
            "1.0.0",
            Some("MIT"),
            &[
                ("LICENSE", "MIT package licence"),
                ("src/a.c", "/* preserve this notice */\nvoid a();"),
                ("src/b.c", "/* preserve this notice */\nvoid b();"),
            ],
            true,
        );
        fixture.config.push_str(
            r#"
            [[source-header]]
            crate = "native"
            version = "1.0.0"
            files = ["src/a.c", "src/b.c"]
            text = "/* preserve this notice */"
        "#,
        );
        let text = fixture.notices().unwrap().text;
        assert_eq!(text.matches("MIT package licence").count(), 1);
        assert_eq!(text.matches("preserve this notice").count(), 1);
        fs::write(fixture.dir.join("native-1.0.0/src/b.c"), "changed").unwrap();
        assert!(fixture.notices().unwrap_err().to_string().contains("review changed source header"));
        fixture.config = fixture.config.replace("1.0.0", "0.9.0");
        assert!(fixture.notices().unwrap_err().to_string().contains("review source headers pinned"));
    }

    /// A crate that ships no licence file takes the standard text [[unfiled]] names, with its copyright; the
    /// entry must stay true.
    #[test]
    fn an_unfiled_crate_takes_the_standard_text() {
        let mut fixture = linked_crates();
        fixture.package("bare", "0.1.0", Some("MIT"), &[], true).package(
            "bare-dual",
            "0.2.0",
            Some("MIT OR Apache-2.0"),
            &[],
            true,
        );
        fixture.config.push_str(
            r#"
            [[unfiled]]
            crate = "bare"
            version = "0.1.0"
            license = "MIT"
            copyright = ["2024 Bare's Authors", "2020 Its Origin"]
            holders = "the authors its manifest names, and its origin's"
            why = "its package has no licence file"

            [[unfiled]]
            crate = "bare-dual"
            license = "Apache-2.0"
            why = "its package has no licence file; Apache-2.0's text names no holder"
        "#,
        );
        let text = fixture.notices().unwrap().text;
        assert!(
            text.contains(
                "MIT\n  bare 0.1.0\n\nNo licence file ships in these crates' packages: the holders below are the authors its manifest names, and its origin's.\n\nCopyright (c) 2024 Bare's Authors\nCopyright (c) 2020 Its Origin\n\nPermission is hereby granted.\n"
            ),
            "{text}"
        );
        assert!(text.contains("Apache-2.0\n  bare-dual 0.2.0, under MIT OR Apache-2.0\n\nApache License\nVersion 2.0, January 2004\n"), "{text}");

        // Stale: the crate ships a file now, or the entry takes what the crate doesn't offer.
        let mut stale = linked_crates();
        stale.package("bare", "0.1.0", Some("MIT"), &[("LICENSE", MIT_A)], true);
        stale.config = fixture.config.replace("bare-dual", "alpha");
        assert!(
            stale
                .error()
                .contains("bare 0.1.0: it ships licence files now (LICENSE): remove its [[unfiled]] entry")
        );
        let mut offered = linked_crates();
        offered.package("bare", "0.1.0", Some("MIT"), &[], true);
        offered.config = fixture.config.replace("license = \"MIT\"", "license = \"Apache-2.0\"");
        assert!(
            offered
                .error()
                .contains("bare 0.1.0: its [[unfiled]] entry takes `Apache-2.0`, which isn't one of `MIT`'s")
        );
    }

    #[test]
    fn a_licence_file_below_the_root_must_be_listed() {
        let mut fixture = linked_crates();
        fixture.package(
            "vendors",
            "1.0.0",
            Some("MIT"),
            &[("LICENSE", MIT_A), ("third_party/lib/LICENSE", "Lib's.")],
            true,
        );
        let error = fixture.error();
        assert!(error.contains("vendors 1.0.0: it holds licence files below its root that [[vendored]] doesn't ship or skip: third_party/lib/LICENSE"), "{error}");

        let mut fixture = linked_crates();
        fixture.config =
            fixture.config.replace("\"vendor/COPYING\"", "\"vendor/COPYING\", \"vendor/gone.txt\"");
        assert!(fixture.error().contains(
            "bindings-src 0.1.0: its [[vendored]] entry lists what it doesn't hold: vendor/gone.txt"
        ));
    }

    /// A licence the expression ANDs in whose text sits below the root (tracy-client-sys's BSD-3-Clause) is
    /// covered by what `vendored` ships, and nothing else can cover it.
    #[test]
    fn a_vendored_text_can_cover_the_crates_own_licence() {
        let mut fixture = linked_crates();
        fixture.package(
            "tracy-sys",
            "0.1.0",
            Some("(MIT OR Apache-2.0) AND BSD-3-Clause"),
            &[("LICENSE-MIT", MIT_A), ("LICENSE-APACHE", APACHE), ("tracy/LICENSE", "Tracy's BSD.")],
            true,
        );
        fixture.config.push_str(
            r#"
            [[vendored]]
            crate = "tracy-sys"
            ship = ["tracy/LICENSE"]
            why = "Tracy's C++"
        "#,
        );
        let error = fixture.error();
        assert!(error.contains("tracy-sys 0.1.0: it's under `(MIT OR Apache-2.0) AND BSD-3-Clause` and ships no licence text for Apache-2.0 or BSD-3-Clause or MIT (it has LICENSE-APACHE, LICENSE-MIT)"), "{error}");

        fixture.config = fixture.config.replace(
            "why = \"Tracy's C++\"",
            "covers = { \"BSD-3-Clause\" = \"tracy/LICENSE\" }\nwhy = \"\"",
        );
        let text = fixture.notices().unwrap().text;
        assert!(text.contains("MIT AND BSD-3-Clause\n  tracy-sys 0.1.0, under (MIT OR Apache-2.0) AND BSD-3-Clause\n\nMIT License\n\nCopyright (c) Ada\n\nPermission is hereby granted.\n\nVendored in tracy-sys, its tracy/LICENSE:\n\nTracy's BSD.\n"), "{text}");

        fixture.config = fixture.config.replace("covers = {", "covers = { ISC = \"tracy/LICENSE\",");
        assert!(fixture.error().contains("tracy-sys 0.1.0: its [[vendored]] entry covers what `(MIT OR Apache-2.0) AND BSD-3-Clause` doesn't offer: ISC"));
    }

    /// A NOTICE or COPYRIGHT alone isn't a licence's text: it only goes with one.
    #[test]
    fn a_notice_alone_is_no_licence_text() {
        for pointer in ["COPYRIGHT", "NOTICE"] {
            let mut fixture = linked_crates();
            fixture.package("pointer", "0.1.0", Some("MIT"), &[(pointer, "See the repository.")], true);
            let error = fixture.error();
            assert!(
                error.contains(&format!(
                    "pointer 0.1.0: it's under `MIT` and ships no licence text for MIT (it has {pointer})"
                )),
                "{error}"
            );
            // Settled as unfiled, it ships with the standard text.
            fixture.config.push_str(
                r#"
                [[unfiled]]
                crate = "pointer"
                version = "0.1.0"
                license = "MIT"
                copyright = ["Pointer's Authors"]
                holders = "the authors its manifest names"
                why = ""
            "#,
            );
            let text = fixture.notices().unwrap().text;
            assert!(text.contains("Permission is hereby granted.\n\nSee the repository.\n"), "{text}");
        }
    }

    /// Every crate at fault is named at once, sorted, so one bundle says everything there is to settle.
    #[test]
    fn every_crate_at_fault_is_named() {
        let mut fixture = linked_crates();
        fixture.package("zeta", "1.0.0", Some("GPL-2.0-only"), &[], true).package(
            "eta",
            "1.0.0",
            None,
            &[],
            true,
        );
        let error = fixture.error();
        let eta = error.find("eta 1.0.0: its manifest names no licence expression").unwrap();
        let zeta = error.find("zeta 1.0.0: it's under `GPL-2.0-only`").unwrap();
        assert!(eta < zeta, "{error}");
    }

    /// Every target's notices can be written for the shipping game, the `dev` sandbox and the `tracy`
    /// sandbox: what to run after a change of dependencies, before a bundle finds it, and what CI's Lint job
    /// runs. It builds nothing, but reads the sources of every target's crates, which cargo fetches where they
    /// aren't unpacked yet (pinned by the lockfile), so it's kept out of the default run.
    #[test]
    #[ignore = "reads every target's crate sources, which cargo fetches where they aren't unpacked; CI's Lint job runs it"]
    fn every_targets_notices_can_be_written() {
        // On CI its cargo commands run `--locked`, as `xtask --locked` runs a bundle's. Only there: the flag is
        // the process's, and locally other tests may run beside this one.
        if std::env::var_os("CI").is_some() {
            workspace::set_locked(true);
        }
        let targets = [
            "aarch64-apple-darwin",
            "aarch64-apple-ios",
            "aarch64-apple-ios-sim",
            "aarch64-linux-android",
            "x86_64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
        ];
        let mut problems = Vec::new();
        let sandbox = crate::platforms::test_app;
        for (app, features) in [
            (crate::platforms::test_game(), vec![]),
            (sandbox(), vec!["dev".to_owned()]),
            (sandbox(), vec!["tracy".to_owned()]),
        ] {
            for target in targets {
                match for_build(&app, Some(target), &features) {
                    Ok(notices) => eprintln!(
                        "{} {features:?} {target}: {} crates, {} texts, {} bytes",
                        app.package,
                        notices.crates,
                        notices.groups,
                        notices.text.len()
                    ),
                    Err(error) => problems.push(format!("{} {features:?} {target}: {error:#}", app.package)),
                }
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// [`RUST_STD`] was derived for the toolchain `rust-toolchain.toml` pins: a bump re-derives it, by its
    /// header's recipe, and its shipped half names what it gives.
    #[test]
    fn the_standard_librarys_notices_name_the_pinned_toolchain() {
        let root = workspace::root();
        #[derive(Deserialize)]
        struct Pin {
            toolchain: Toolchain,
        }
        #[derive(Deserialize)]
        struct Toolchain {
            channel: String,
        }
        let pin: Pin =
            toml::from_str(&fs::read_to_string(root.join("rust-toolchain.toml")).unwrap()).unwrap();
        let written = fs::read_to_string(root.join(RUST_STD)).unwrap();
        assert!(written.starts_with("# "), "{RUST_STD} opens with how it was derived");
        let shipped = rust_std(&written);
        let title = format!("The Rust standard library (Rust {})", pin.toolchain.channel);
        assert_eq!(
            shipped.lines().next(),
            Some(title.as_str()),
            "{RUST_STD} was derived for another toolchain: re-derive it as its header says"
        );
        for named in
            ["std, core, alloc", "hashbrown", "The Rust Project Developers", "Permission is hereby granted"]
        {
            assert!(shipped.contains(named), "{named}");
        }
        assert!(shipped.contains("UNICODE LICENSE V3") && !shipped.contains('#'));
    }

    #[test]
    fn unfiled_licences_require_one_choice() {
        let config = fs::read_to_string(workspace::root().join(CONFIG)).unwrap();
        let case = |license: &str| {
            Config::parse(&format!(
                "{config}\n[[unfiled]]\ncrate = 'example'\nwhy = 'fixture'\nlicense = '{license}'\n"
            ))
        };
        assert!(case("MIT OR ISC").unwrap_err().to_string().contains("one licence option"));
        case("MIT AND ISC").unwrap();
    }

    #[test]
    fn other_vendored_texts_cannot_substitute_for_a_missing_font_licence() {
        let config = fs::read_to_string(workspace::root().join(CONFIG)).unwrap();
        for (file, licence) in [("fonts/OFL.txt", "OFL-1.1"), ("fonts/UFL.txt", "Ubuntu-font-1.0")] {
            let missing = config.replacen(&format!("\"{file}\", "), "", 1);
            let error = Config::parse(&missing).unwrap_err().to_string();
            assert!(
                error.contains("epaint_default_fonts") && error.contains(file) && error.contains(licence),
                "{error}"
            );
        }
    }

    /// The real configuration reads, every licence it takes a standard text for has one, and its `prefer` list
    /// holds every licence `deny.toml` allows, the ones that ask nothing of a binary first.
    #[test]
    fn the_configuration_and_the_policy_read() {
        let root = workspace::root();
        let config = Config::parse(&fs::read_to_string(root.join(CONFIG)).unwrap()).unwrap();
        let standard = standard_texts(&root.join(STANDARD_TEXTS)).unwrap();
        for unfiled in &config.unfiled {
            let vendored = config.vendored.iter().find(|entry| entry.krate == unfiled.krate);
            let mut names_holder = false;
            for option in parse_expression(&unfiled.license).unwrap() {
                for licence in option.iter().filter(|licence| !OWES_NOTHING.contains(&licence.as_str())) {
                    match standard.get(licence) {
                        Some(text) => names_holder |= text.contains("{copyright}"),
                        None => assert!(
                            vendored.is_some_and(|entry| entry.covers.contains_key(licence)),
                            "{}: no standard text for {licence}",
                            unfiled.krate
                        ),
                    }
                }
            }
            assert_eq!(names_holder, !unfiled.copyright.is_empty(), "{}", unfiled.krate);
        }
        assert!(!standard.contains_key("rust-std"), "{RUST_STD} is no standard text");

        let policy = Policy::parse(&fs::read_to_string(root.join(DENY)).unwrap()).unwrap();
        let prefer = &config.prefer;
        let first: Vec<&str> = prefer.iter().take(OWES_NOTHING.len()).map(String::as_str).collect();
        assert_eq!(first, OWES_NOTHING, "{CONFIG}'s prefer starts with the licences that owe nothing");
        for licence in &policy.allow {
            assert!(prefer.contains(licence), "{CONFIG}'s prefer lacks {licence}, which {DENY} allows");
        }
        // Then the shorter notices before the longer.
        let at = |licence: &str| prefer.iter().position(|preferred| preferred == licence).unwrap();
        assert!(at("Zlib") < at("MIT") && at("MIT") < at("ISC") && at("ISC") < at("BSD-2-Clause"));
        assert!(at("BSD-2-Clause") < at("BSD-3-Clause") && at("BSD-3-Clause") < at("Apache-2.0"));
        assert!(policy.allows("triple_buffer", "MPL-2.0") && !policy.allows("kira", "MPL-2.0"));
        assert!(fs::read_to_string(root.join(FSR1)).unwrap().contains("Advanced Micro Devices"));
    }
}
