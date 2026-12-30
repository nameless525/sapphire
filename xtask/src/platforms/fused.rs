//! `cargo xtask check-fused`: whose code in a linked image fuses a multiply and an add, and whether it may (M7 ED14).
//!
//! A fused multiply-add rounds once where a multiply and an add round twice. x86-64's baseline has none and AArch64's
//! has, so a simulation that holds one plays differently on the two. No list of compiler flags shows that none is
//! left: what was linked does. `sapphire_symbols fused` reads every instruction of the image and the stack of calls
//! inlined at each that fuses, and [`Allowed`] (`xtask/fused.toml`) says which may stay:
//!
//! | Whose | How it's judged |
//! |---|---|
//! | the simulation's (`[simulation]` in `xtask/layers.toml`, and every crate of ours those link): any call on the stack is in one of its crates | by function: only those listed, each to go, or listed for presentation alone and called by it |
//! | another crate of ours | allowed: it draws and sounds, and nothing it works out reaches a checksum |
//! | a library's | by name, with a reason, and only through the crate it's listed with, if it names one |
//! | the system's or its toolchain's, a C runtime say | by symbol, with a reason, on the systems it's listed for |
//! | one no list names, or no symbol | refused, by name |
//!
//! A replay runner draws nothing, so there nothing is taken for presentation: a crate of ours is held by function, and
//! a library only as one the simulation may link. That holds code two crates' identical functions were folded into. It
//! has only what a replay runs, though, so the game's own image is what holds the rest.
//!
//! The lists hold for the images whose whole table someone has read, which `[recorded]` names by system. Any other
//! fails with its table printed, for the lists to be made from.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, anyhow, ensure};
use serde::Deserialize;

use super::package::Target;
use super::{desktop, symbols};
use crate::layers::{self, Crates};
use crate::workspace::{self, BuildProfile, CargoBuild};

/// What may fuse, from the root.
pub(super) const ALLOWED: &str = "xtask/fused.toml";

/// `xtask/fused.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Allowed {
    /// By image, the systems whose table these lists were made from, as `<system>-<arch>`.
    recorded: BTreeMap<String, BTreeSet<String>>,
    /// What the simulation still fuses.
    #[serde(default)]
    simulation: Vec<Functions>,
    #[serde(default)]
    libraries: BTreeMap<String, Library>,
    /// What the toolchain links that no lockfile has, a C runtime say.
    #[serde(default)]
    system: BTreeMap<String, System>,
    /// The functions on x86-64 that fuse for whoever calls them, with why the image has one. Who calls one is judged
    /// as if it fused there.
    #[serde(default)]
    helpers: BTreeMap<String, String>,
    /// Data among the code, by the symbol it's under, with why it's there.
    #[serde(default)]
    data: BTreeMap<String, String>,
}

/// Functions of the simulation's that fuse for one reason.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Functions {
    reason: String,
    /// The crate whose code, inlined there, does it. Without one, anything in the function may.
    by: Option<String>,
    /// Whether only presentation calls them, though the simulation links their crate. They may fuse where it does.
    #[serde(default)]
    presentation: bool,
    functions: BTreeSet<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Library {
    reason: String,
    by: Option<String>,
    /// Whether the simulation links it.
    #[serde(default)]
    simulation: bool,
    /// How its symbols begin, where no symbol says what file they're from: assembly's.
    #[serde(default)]
    symbols: Vec<String>,
}

/// A system's library, whose symbols say nothing of whose they are.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct System {
    reason: String,
    /// The systems whose images have it, as in `[recorded]`. On another, a library's own function may have the name.
    on: BTreeSet<String>,
    /// `*` stands for anything.
    symbols: Vec<String>,
    /// Which of its symbols keep a `switch`'s table after their code.
    #[serde(default)]
    tables: Vec<String>,
}

/// What `sapphire_symbols fused` prints.
#[derive(Debug, Deserialize)]
struct Report {
    arch: String,
    system: String,
    disassembler: String,
    instructions: u64,
    fused: Vec<Site>,
    undecoded: Vec<Site>,
    helpers: Vec<Helper>,
    /// What it holds under its own name, not only inlined.
    functions: BTreeSet<String>,
    /// What of its symbols couldn't be read, so what fuses there may be somebody else's.
    unread: Option<String>,
}

impl Report {
    /// The system it's for, as `[recorded]` names it.
    fn system(&self) -> String {
        format!("{}-{}", self.system, self.arch)
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Site {
    address: u64,
    opcode: String,
    frames: Vec<Frame>,
    /// The function it stands after, if it's in none.
    after: Option<String>,
}

impl Site {
    /// The symbol it's under or stands after, as the image writes it. Nothing, if there's none.
    fn symbol(&self) -> &str {
        let holds = self.frames.first().map(|frame| frame.function.as_str());
        holds.or(self.after.as_deref()).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Frame {
    function: String,
    file: Option<String>,
    line: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct Helper {
    name: String,
    defined: bool,
}

/// The crates Rust itself brings: code of theirs is whoever's called it.
const STD: [&str; 5] = ["core", "alloc", "std", "stdarch", "portable-simd"];

impl Frame {
    /// The crate, or C library, its code is from: its source file's, else its name's.
    fn krate(&self) -> Option<String> {
        self.file.as_deref().and_then(crate_of_file).or_else(|| {
            let name = plain(&self.function);
            let (krate, _) = name.split_once("::")?;
            let named = !krate.is_empty() && krate.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            // `<f32 as Trait>::f` is Rust's own.
            let own = ["f32", "f64", "str", "bool", "char", "u8", "u16", "u32", "u64", "usize", "i32", "i64"];
            named.then(|| if own.contains(&krate) { "core" } else { krate }.to_owned())
        })
    }
}

/// The crate the source file at `path` is in, as a shipping build names paths ([`symbols::remaps`]) or as this
/// machine does.
fn crate_of_file(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    // Windows' own form of a full path, which a build script's `canonicalize` gives.
    let path = path.strip_prefix("//?/").unwrap_or(&path);
    let after = |mark: &str| path.split_once(mark).map(|(_, rest)| rest);
    let first = |rest: &str| rest.split_once('/').map(|(first, _)| first.to_owned());
    // `kira-0.12.6`, `luau0-src-0.22.0+luau740`, `sdl3-sys-9b6464e3695cf032`.
    let unversioned = |name: String| {
        let version = name.rmatch_indices('-').map(|(at, _)| at).find(|&at| {
            name[at + 1..].starts_with(|c: char| c.is_ascii_digit())
                || name.len() - at == 17 && name[at + 1..].chars().all(|c| c.is_ascii_hexdigit())
        });
        version.map_or(name.clone(), |at| name[..at].to_owned())
    };
    if let Some(rest) = after("/registry/src/") {
        return first(rest.split_once('/')?.1).map(unversioned);
    }
    if let Some(rest) = after("/git/checkouts/").or_else(|| after("/rust/deps/")) {
        return first(rest).map(unversioned);
    }
    if path.starts_with("/rustc/") || path.contains("/rustlib/src/rust/") {
        return first(after("/library/")?);
    }
    if path.starts_with("/ndk/") {
        return Some("ndk".to_owned());
    }
    if let Some((_, rest)) = path.split_once("/build/").filter(|(_, rest)| rest.contains("/out/")) {
        return first(rest).map(unversioned);
    }
    let root = workspace::root().to_string_lossy().replace('\\', "/");
    // MSVC, whose paths nothing remaps, may write this machine's in letters of either case.
    let local = path.split_at_checked(root.len()).filter(|(start, _)| start.eq_ignore_ascii_case(&root));
    let inside = path.strip_prefix(symbols::WORKSPACE_PREFIX).or(local.map(|(_, rest)| rest));
    let inside =
        inside.and_then(|rest| rest.strip_prefix('/')).or((!path.starts_with('/')).then_some(path))?;
    let (folder, rest) = inside.split_once('/')?;
    ["crates", "game", "apps", "tools", "third_party"].contains(&folder).then(|| first(rest))?
}

/// A function's path without what it's generic over, the trait it's of or the closure in it: `a::B::c` for
/// `<a::B<T> as Trait>::c::<U>::{closure#0}`. The same source is then one name wherever the compiler copies it. A PDB has
/// `a::B::c<U>::closure$0`, but a trait's `c` is `a::impl$1::c` there, which doesn't say what it's of.
fn plain(function: &str) -> String {
    let bytes = function.as_bytes();
    // `->` ends no list.
    let closes = |at: usize| bytes[at] == b'>' && (at == 0 || bytes[at - 1] != b'-');
    let mut out = String::new();
    let mut rest = 0;
    if bytes.first() == Some(&b'<') {
        let (mut depth, mut end, mut named) = (0, bytes.len(), None);
        for at in 0..bytes.len() {
            if bytes[at] == b'<' {
                depth += 1;
            } else if closes(at) {
                depth -= 1;
                if depth == 0 {
                    end = at;
                    break;
                }
            } else if depth == 1 && named.is_none() && bytes[at..].starts_with(b" as ") {
                named = Some(at);
            }
        }
        out = plain(&function[1.min(end)..named.unwrap_or(end)]);
        rest = (end + 1).min(bytes.len());
    }
    let mut depth = 0;
    let mut text = String::new();
    for (at, c) in function[rest..].char_indices().map(|(at, c)| (at + rest, c)) {
        if c == '<' {
            depth += 1;
        } else if c == '>' && closes(at) {
            depth -= 1;
        } else if depth == 0 {
            text.push(c);
        }
    }
    let windows = |part: &str| {
        let Some((kind, number)) = part.split_once('$') else { return false };
        let unnamed = ["closure", "async_fn", "async_block", "async_closure", "gen_fn", "gen_block"];
        unnamed.contains(&kind) && number.chars().all(|c| c.is_ascii_digit())
    };
    let parts = text.split("::").filter(|part| !part.is_empty() && !part.starts_with('{') && !windows(part));
    for part in parts {
        if !out.is_empty() {
            out.push_str("::");
        }
        out.push_str(part);
    }
    out
}

/// Whose a site is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    /// The simulation's, or in a replay runner any crate's of ours.
    Simulation {
        krate: String,
    },
    Ours {
        krate: String,
    },
    Library {
        name: String,
    },
    System {
        name: String,
    },
    /// No symbol, or one that says nothing.
    Unknown,
}

/// A site, whose it is and why it can't stay, if it can't.
#[derive(Debug)]
struct Judged<'a> {
    site: &'a Site,
    owner: Owner,
    /// The function it's looked up by, if it is by function.
    function: Option<String>,
    /// The crates its calls go through after the owner's.
    through: Vec<String>,
    refused: Option<String>,
}

impl Allowed {
    fn load() -> anyhow::Result<Self> {
        let path = workspace::root().join(ALLOWED);
        let text = std::fs::read_to_string(&path).with_context(|| format!("failed to read {ALLOWED}"))?;
        Self::parse(&text).with_context(|| format!("in {ALLOWED}"))
    }

    fn parse(text: &str) -> anyhow::Result<Self> {
        let allowed: Self = toml::from_str(text)?;
        let mut listed = BTreeSet::new();
        for group in &allowed.simulation {
            for function in &group.functions {
                ensure!(plain(function) == *function, "`{function}` is written `{}`", plain(function));
                ensure!(listed.insert(function), "`{function}` is listed twice");
            }
        }
        let reasons = allowed.simulation.iter().map(|group| &group.reason);
        let reasons = reasons.chain(allowed.libraries.values().map(|library| &library.reason));
        let reasons = reasons.chain(allowed.system.values().map(|system| &system.reason));
        let mut reasons = reasons.chain(allowed.helpers.values()).chain(allowed.data.values());
        ensure!(reasons.all(|reason| reason.len() > 10), "something is allowed with no reason");
        // A whole name takes no other, however short: `sin`.
        let patterns = allowed.system.values().flat_map(|system| system.symbols.iter().chain(&system.tables));
        let mut patterns = patterns.filter(|pattern| pattern.contains('*'));
        ensure!(patterns.all(|pattern| pattern.len() > 4), "a system's symbol takes nearly any name");
        Ok(allowed)
    }

    /// What's listed for `system`, by name.
    fn systems(&self, system: &str) -> impl Iterator<Item = (&String, &System)> {
        self.system.iter().filter(move |(_, listed)| listed.on.contains(system))
    }

    /// Whose `site` is, in an image for `system`, and whether it may stay.
    fn judge<'a>(&self, site: &'a Site, system: &str, crates: &Crates, replay: bool) -> Judged<'a> {
        let owned: Vec<Option<String>> = site.frames.iter().map(Frame::krate).collect();
        let ours = |krate: &Option<String>| {
            let set = if replay { &crates.ours } else { &crates.simulation };
            krate.as_ref().is_some_and(|krate| set.contains(krate))
        };
        let innermost = owned.iter().rposition(ours);
        // Rust's own is whoever's called it, unless nobody else is there.
        let outermost = owned
            .iter()
            .position(|krate| krate.as_deref().is_some_and(|krate| !STD.contains(&krate)))
            .or_else(|| owned.iter().position(Option::is_some));
        let after =
            |at: usize| owned.get(at + 1..).into_iter().flatten().flatten().cloned().collect::<Vec<_>>();
        // What the compiler made of two instructions keeps only what their stacks share, down to a function of the
        // owner's or with no line. Rust fuses nothing by itself, so it was some call's in there.
        let unsaid = site.frames.last().is_some_and(|frame| frame.line.is_none_or(|line| line == 0));
        let through = |by: Option<&String>, owner: &str, after: &[String]| {
            by.is_none_or(|by| unsaid || after.contains(by) || after.iter().all(|krate| krate == owner))
        };

        if let Some(at) = innermost {
            let function = plain(&site.frames[at].function);
            let krate = owned[at].clone().unwrap_or_default();
            let after = after(at);
            let mut refused = self.refuses_function(&function, |by| through(by, &krate, &after));
            let steps = replay || owned[..=at].iter().flatten().any(|krate| crates.steps.contains(krate));
            let drawn = |group: &Functions| group.presentation && group.functions.contains(&function);
            if refused.is_none() && steps && self.simulation.iter().any(drawn) {
                refused =
                    Some(format!("the simulation runs `{function}`, which is listed for presentation alone"));
            }
            let owner = Owner::Simulation { krate };
            return Judged { site, owner, function: Some(function), through: after, refused };
        }
        let symbol = site.symbol();
        let by_symbol = || {
            let named =
                |library: &Library| library.symbols.iter().any(|start| symbol.starts_with(start.as_str()));
            let name = self.libraries.iter().find(|(_, library)| named(library))?.0;
            Some((0, name.clone()))
        };
        let named = |listed: &System| listed.symbols.iter().any(|pattern| matches(pattern, symbol));
        if let Some((name, _)) = self.systems(system).find(|(_, listed)| named(listed)) {
            let owner = Owner::System { name: name.clone() };
            let function = Some(symbol.to_owned());
            return Judged { site, owner, function, through: Vec::new(), refused: None };
        }
        let owner = outermost.and_then(|at| Some((at, owned[at].clone()?))).or_else(by_symbol);
        let Some((at, name)) = owner else {
            let function = (!symbol.is_empty()).then(|| symbol.to_owned());
            let refused = function.as_ref().map_or_else(
                || "nothing says whose the code under no symbol is".to_owned(),
                |function| format!("nothing says whose `{function}` is"),
            );
            let refused = Some(refused);
            return Judged { site, owner: Owner::Unknown, function, through: Vec::new(), refused };
        };
        let after = after(at);
        if crates.ours.contains(&name) {
            let owner = Owner::Ours { krate: name };
            return Judged { site, owner, function: None, through: after, refused: None };
        }
        let mut function = None;
        let refused = match self.libraries.get(&name) {
            Some(library) if replay && !library.simulation => {
                Some(format!("`{name}` isn't listed as one the simulation links"))
            }
            Some(library) if through(library.by.as_ref(), &name, &after) => None,
            Some(library) => {
                Some(format!("`{name}` may only through `{}`", library.by.as_deref().unwrap_or_default()))
            }
            // One with functions among the simulation's.
            None => {
                let named = function.insert(plain(&site.frames[at].function));
                self.refuses_function(named, |by| through(by, &name, &after))
                    .map(|_| format!("`{name}` isn't listed"))
            }
        };
        Judged { site, owner: Owner::Library { name }, function, through: after, refused }
    }

    /// Why the simulation's `function` may not fuse, if it may not; `through` says whether it was a crate's doing.
    fn refuses_function(&self, function: &str, through: impl Fn(Option<&String>) -> bool) -> Option<String> {
        let Some(group) = self.simulation.iter().find(|group| group.functions.contains(function)) else {
            return Some(format!("the simulation's `{function}` isn't listed"));
        };
        (!through(group.by.as_ref())).then(|| {
            format!(
                "the simulation's `{function}` may only through `{}`",
                group.by.as_deref().unwrap_or_default()
            )
        })
    }

    /// The table of `report`, the image `name`'s, and what in it can't stay.
    fn read(&self, name: &str, report: &Report, crates: &Crates, replay: bool) -> (String, Vec<String>) {
        let x86 = report.arch == "x86_64";
        let system = report.system();
        // What each is, how many there are and where the first is.
        let mut problems: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let mut problem = |what: String, place: String| problems.entry(what).or_insert((0, place)).0 += 1;
        if let Some(unread) = &report.unread {
            problem(format!("nothing says whose all the code is: {unread}"), String::new());
        }
        for helper in &report.helpers {
            let has = if helper.defined { "holds" } else { "asks the system for" };
            // AArch64 has the instruction, so nothing there needs one, and an Apple image's calls of one aren't
            // followed.
            if !x86 || !self.helpers.contains_key(&helper.name) {
                problem(format!("{name} {has} `{}`, which fuses out of sight", helper.name), String::new());
            } else if replay && !report.fused.iter().any(|site| site.opcode == helper.name) {
                // Something reaches it by its address, and that may be the simulation.
                problem(
                    format!("{name} {has} `{}`, and nothing says who calls it", helper.name),
                    String::new(),
                );
            }
        }
        let tables = self.systems(&system).flat_map(|(_, listed)| &listed.tables);
        let data: Vec<&String> = self.data.keys().chain(tables).collect();
        for site in &report.undecoded {
            let symbol = site.symbol();
            if !data.iter().any(|pattern| matches(pattern, symbol)) {
                problem(
                    format!("`{symbol}` holds something that isn't an instruction"),
                    format!("{} at {:#x}", site.opcode, site.address),
                );
            }
        }
        let judged: Vec<Judged<'_>> =
            report.fused.iter().map(|site| self.judge(site, &system, crates, replay)).collect();
        for judged in &judged {
            if let Some(refused) = &judged.refused {
                let Site { address, opcode, .. } = judged.site;
                problem(refused.clone(), format!("{opcode} at {address:#x}, {}", stack(judged.site)));
            }
        }
        // The game links all the simulation, so what AArch64's doesn't fuse there isn't fused at all. A runner, which
        // every pull request links, has some of it, and what stands there whole says so sooner.
        if !x86 {
            let there: BTreeSet<&str> =
                judged.iter().filter_map(|judged| judged.function.as_deref()).collect();
            let whole: BTreeSet<String> = report.functions.iter().map(|function| plain(function)).collect();
            let listed = self.simulation.iter().flat_map(|group| &group.functions);
            let gone = listed.filter(|function| !there.contains(function.as_str()));
            for gone in gone.filter(|function| !replay || whole.contains(*function)) {
                let unless = if replay { ", unless the game still fuses it" } else { "" };
                problem(
                    format!("`{gone}` no longer fuses or has another name now: its entry goes{unless}"),
                    String::new(),
                );
            }
        }
        let said = |(what, (count, place)): (String, (usize, String))| match (count, place.is_empty()) {
            (_, true) => what,
            (1, _) => format!("{what}: {place}"),
            _ => format!("{what}: {count}, the first {place}"),
        };
        (table(&judged), problems.into_iter().map(said).collect())
    }
}

/// Whether `symbol` is `pattern`, whose `*` stands for anything.
fn matches(pattern: &str, symbol: &str) -> bool {
    match pattern.split_once('*') {
        Some((start, end)) => {
            symbol.len() >= start.len() + end.len() && symbol.starts_with(start) && symbol.ends_with(end)
        }
        None => pattern == symbol,
    }
}

/// The calls a site is inside, outermost first.
fn stack(site: &Site) -> String {
    if site.frames.is_empty() {
        return site
            .after
            .as_ref()
            .map_or_else(|| "under no symbol".to_owned(), |name| format!("after {name}"));
    }
    site.frames.iter().map(|frame| plain(&frame.function)).collect::<Vec<_>>().join(" > ")
}

/// Every site, by whose it is, how it got there and what it is, with how many.
fn table(judged: &[Judged<'_>]) -> String {
    let mut rows: BTreeMap<(&Owner, Option<&str>, String), BTreeMap<&str, usize>> = BTreeMap::new();
    for judged in judged {
        // How a crate that may do as it likes got there says nothing.
        let mut through =
            if matches!(judged.owner, Owner::Ours { .. }) { Vec::new() } else { judged.through.clone() };
        through.retain(|krate| !STD.contains(&krate.as_str()));
        through.dedup();
        *rows
            .entry((&judged.owner, judged.function.as_deref(), through.join(" > ")))
            .or_default()
            .entry(&judged.site.opcode)
            .or_default() += 1;
    }
    let mut table = String::new();
    for ((owner, function, through), opcodes) in rows {
        let owner = match owner {
            Owner::Simulation { krate } => format!("simulation {krate}"),
            Owner::Ours { krate } => format!("presentation {krate}"),
            Owner::Library { name } => format!("library {name}"),
            Owner::System { name } => format!("system {name}"),
            Owner::Unknown => "unknown".to_owned(),
        };
        let function = function.map(|function| format!(": {function}")).unwrap_or_default();
        let through = if through.is_empty() { through } else { format!(" through {through}") };
        let opcodes: Vec<_> = opcodes.iter().map(|(opcode, count)| format!("{count} {opcode}")).collect();
        let _ = writeln!(table, "  {owner}{function}{through}: {}", opcodes.join(", "));
    }
    table
}

/// Fails, naming each, if the image at `image` holds fused arithmetic that may not be there, or if nobody has read
/// this image's table for its system yet. `symbols` is of its link: a `.sym`, a dSYM, an unstripped ELF or a PDB.
/// `again` is the `cargo xtask` command that builds it and reads it again.
pub fn check(image: &Path, symbols: &Path, again: &str) -> anyhow::Result<()> {
    let line = workspace::output(
        Command::new(symbols::checker()?)
            .arg("fused")
            .arg("--image")
            .arg(image)
            .arg("--symbols")
            .arg(symbols),
    )?;
    let report: Report = serde_json::from_str(line.trim())
        .with_context(|| format!("`sapphire_symbols` printed {} bytes that aren't a report", line.len()))?;
    let name = image_name(image)?;
    let crates = layers::crates()?;
    let (said, verdict) = Allowed::load()?.verdict(&name, &report, &crates, again);
    eprintln!("{said}");
    verdict
}

impl Allowed {
    /// What to say of `report`, the image `name`'s, and whether it passes. `again` is the `cargo xtask` command that
    /// reads it again.
    fn verdict(
        &self,
        name: &str,
        report: &Report,
        crates: &Crates,
        again: &str,
    ) -> (String, anyhow::Result<()>) {
        let (table, problems) = self.read(name, report, crates, crates.runners.contains(name));
        let Report { disassembler, instructions, .. } = report;
        let system = report.system();
        let read = format!(
            "{name} for {system}: {instructions} instructions read by {disassembler}, {} of them fused",
            report.fused.len()
        );
        let recorded = self.recorded.get(name).is_some_and(|systems| systems.contains(&system));
        if recorded && problems.is_empty() {
            return (format!("{read}, all of them listed"), Ok(()));
        }
        // Everything, so the lists can be made from what a machine only CI has says.
        let said = format!("{read}:\n{table}");
        let error = if problems.is_empty() {
            anyhow!(
                "{name} for {system} is not recorded: read the table above, then add \"{system}\" to \
                 `recorded.{name}` in {ALLOWED}"
            )
        } else {
            anyhow!(
                "{name} for {system} holds what {ALLOWED} doesn't allow:\n  {}\n\
                 In the simulation, write it without the fused path (`sapphire_math::det`'s `quat_rotate`, \
                 `quat_mul` and `quat_slerp`, and `Vec3` for `Vec3A`), or rename its entry if only its name \
                 changed; that file's header says what else may be listed. `cargo xtask {again}` \
                 prints the table again.",
                problems.join("\n  ")
            )
        };
        (said, Err(error))
    }
}

/// [`check`]s each replay runner, linked as a package links the game for this machine: what a replay runs of the
/// simulation and nothing that draws, so whatever fuses in it is the simulation's or a library's it's listed with.
/// They're built in `target_dir`, if there's one.
pub fn check_runners(target_dir: Option<&Path>) -> anyhow::Result<()> {
    // It has no script compiler, so its scripts are the baked ones.
    crate::baked::check()?;
    let host = std::env::consts::OS;
    let target: Target = host.parse()?;
    let remaps = symbols::remaps()?;
    let link = symbols::link_env(target, &remaps)?;
    let env = runners_env(&link, target_dir)?;
    for runner in layers::crates()?.runners {
        let build = runner_build(&runner, &env);
        let image = workspace::build_binary(&build, &runner)?;
        // Beside it, whichever the system has: an ELF keeps its own.
        let symbols = match target {
            Target::MacOs => image.with_extension("dSYM"),
            Target::Windows => image.with_extension("pdb"),
            _ => image.clone(),
        };
        let dir = target_dir.map(|dir| format!(" --target-dir {}", dir.display())).unwrap_or_default();
        check(&image, &symbols, &format!("check-fused --runners{dir}"))?;
    }
    Ok(())
}

/// `runner`'s build, as a package's is.
fn runner_build<'a>(runner: &'a str, env: &'a [(&'a str, OsString)]) -> CargoBuild<'a> {
    CargoBuild { package: runner, target: None, profile: BuildProfile::Shipping, features: &[], env }
}

/// What the runners' builds are given: a package's own `link`, and `target_dir` if there's one.
fn runners_env<'a>(
    link: &'a [(String, OsString)],
    target_dir: Option<&Path>,
) -> anyhow::Result<Vec<(&'a str, OsString)>> {
    let mut env: Vec<_> = link.iter().map(|(name, value)| (name.as_str(), value.clone())).collect();
    env.extend(desktop::build_env()?);
    env.extend(target_dir.map(|dir| ("CARGO_TARGET_DIR", dir.into())));
    Ok(env)
}

/// What an image's file is called, without what a system adds: `game_app` for `libgame_app.so`.
fn image_name(image: &Path) -> anyhow::Result<String> {
    let stem = image.file_stem().and_then(|stem| stem.to_str()).context("the image has a name")?;
    Ok(stem.strip_prefix("lib").unwrap_or(stem).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTS: &str = r#"
        [recorded]
        game_app = ["linux-arm64"]

        [[simulation]]
        reason = "glam's, until the re-recording"
        by = "glam"
        functions = ["sapphire_physics::narrow::sweep"]

        [[simulation]]
        reason = "exact on every machine"
        functions = ["math_noise"]

        [libraries.parry3d]
        reason = "the simulation's queries"
        by = "glam"
        simulation = true

        [libraries.kira]
        reason = "mixes the sound"

        [libraries.ring]
        reason = "text after the code"
        symbols = ["ring_core_"]

        [system.crt]
        reason = "picks its maths by the processor, so the simulation calls none of it"
        on = ["linux-x86_64"]
        symbols = ["*_fma3", "sin"]
        tables = ["strcspn"]

        [helpers]
        fmaf = "`f32::mul_add` where asked for"

        [data]
        "ring_core_*__mul" = "text after the code"
    "#;

    fn crates() -> Crates {
        let set = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
        Crates {
            ours: set(&["sapphire_physics", "sapphire_math", "sapphire_anim", "sapphire_stage"]),
            steps: set(&["sapphire_physics"]),
            simulation: set(&["sapphire_physics", "sapphire_math"]),
            runners: set(&["sapphire_replay"]),
        }
    }

    const RUST: &str = "/rustc/0a1b/library/core/src/num/f32.rs";
    const GLAM: (&str, &str) = (
        "<glam::Quat as core::ops::Mul<glam::Vec3>>::mul",
        "/cargo/registry/src/index/glam-0.33.12/src/quat.rs",
    );
    const SWEEP: (&str, &str) =
        ("sapphire_physics::narrow::sweep", "/sapphire/crates/sapphire_physics/src/narrow.rs");
    const DRAW: (&str, &str) =
        ("<sapphire_stage::Scene>::draw::<u8>", "/sapphire/crates/sapphire_stage/src/scene.rs");
    const MUL_ADD: (&str, &str) = ("core::f32::math::mul_add", RUST);

    fn site(opcode: &str, frames: &[(&str, &str)]) -> Site {
        let frame = |&(function, file): &(&str, &str)| Frame {
            function: function.to_owned(),
            file: (!file.is_empty()).then(|| file.to_owned()),
            line: Some(7),
        };
        Site {
            address: 0x40,
            opcode: opcode.to_owned(),
            frames: frames.iter().map(frame).collect(),
            after: None,
        }
    }

    fn report(arch: &str, fused: Vec<Site>) -> Report {
        Report {
            arch: arch.to_owned(),
            system: "linux".to_owned(),
            disassembler: "LLVM".to_owned(),
            instructions: 1,
            fused,
            undecoded: Vec::new(),
            helpers: Vec::new(),
            functions: BTreeSet::new(),
            unread: None,
        }
    }

    /// What the lists refuse of `fused` in the game, on x86-64, which owes them no function.
    fn refused(fused: Vec<Site>) -> Vec<String> {
        Allowed::parse(LISTS).unwrap().read("game_app", &report("x86_64", fused), &crates(), false).1
    }

    /// Wherever the compiler puts the simulation's code, it's the simulation's.
    #[test]
    fn the_simulations_code_inlined_into_presentation_is_its_own() {
        assert_eq!(refused(vec![site("fmla.4s", &[DRAW, GLAM])]), [""; 0], "presentation's own");
        assert_eq!(refused(vec![site("fmla.4s", &[DRAW, SWEEP, GLAM])]), [""; 0], "listed");
        let step = ("sapphire_physics::world::step::{closure#0}", SWEEP.1);
        let problems = refused(vec![site("fmadd", &[DRAW, step, GLAM]), site("fmadd", &[DRAW, step, GLAM])]);
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].starts_with(
                "the simulation's `sapphire_physics::world::step` isn't listed: 2, the first fmadd at 0x40, \
                 sapphire_stage::Scene::draw > sapphire_physics::world::step > glam::Quat::mul"
            ),
            "{problems:?}"
        );
    }

    /// What the simulation links of ours may reach a checksum, whoever called it here.
    #[test]
    fn a_crate_the_simulation_links_is_held_in_the_game_too() {
        let math = ("sapphire_math::det::sin", "/sapphire/crates/sapphire_math/src/det.rs");
        let problems = refused(vec![site("fmadd", &[DRAW, math, MUL_ADD])]);
        assert!(
            problems.len() == 1 && problems[0].contains("`sapphire_math::det::sin` isn't listed"),
            "{problems:?}"
        );
    }

    /// What's listed because only presentation calls it is refused where the simulation does.
    #[test]
    fn a_function_listed_for_presentation_stays_there() {
        let forward =
            ("sapphire_math::Transform::forward", "/sapphire/crates/sapphire_math/src/transform.rs");
        let group = "[[simulation]]\nreason = \"the camera's alone\"\npresentation = true\n\
                     functions = [\"sapphire_math::Transform::forward\"]\n";
        let allowed = Allowed::parse(&format!("{LISTS}\n{group}")).unwrap();
        let read = |frames: &[(&str, &str)], replay| {
            allowed.read("game_app", &report("x86_64", vec![site("fmla.4s", frames)]), &crates(), replay).1
        };
        assert_eq!(read(&[DRAW, forward, GLAM], false), [""; 0]);
        assert_eq!(read(&[forward, GLAM], false), [""; 0], "nothing says who calls it");
        let why =
            "the simulation runs `sapphire_math::Transform::forward`, which is listed for presentation alone";
        for (frames, replay) in [(&[DRAW, SWEEP, forward, GLAM][..], false), (&[forward, GLAM][..], true)] {
            let problems = read(frames, replay);
            assert!(problems.len() == 1 && problems[0].starts_with(why), "{problems:?}");
        }
    }

    /// A listed function fuses through glam, and a `mul_add` of its own, or by a helper, is another matter.
    #[test]
    fn a_listed_function_may_fuse_only_as_listed() {
        for opcode in ["fmadd", "vfmadd231ss", "fmaf"] {
            let problems = refused(vec![site(opcode, &[SWEEP, MUL_ADD])]);
            assert!(
                problems[0].contains("`sapphire_physics::narrow::sweep` may only through `glam`"),
                "{problems:?}"
            );
        }
        // What the compiler made of two of glam's says no more than the function, or has no line.
        assert_eq!(refused(vec![site("fmla.4s", &[SWEEP])]), [""; 0]);
        let mut unsaid = site("fmla.4s", &[SWEEP, MUL_ADD]);
        unsaid.frames[1].line = None;
        assert_eq!(refused(vec![unsaid]), [""; 0]);
    }

    #[test]
    fn a_library_is_known_by_name_or_refused() {
        let kira = ("kira::mix", "/cargo/registry/src/index/kira-0.12.6/src/lib.rs");
        let parry = ("parry3d::query::cast", "/cargo/registry/src/index/parry3d-0.31.1/src/query.rs");
        let sdl = ("SDL_ConvertStereoToMono", "/cargo/registry/src/index/sdl3-src-3.4.18/SDL/src/audio.c");
        assert_eq!(refused(vec![site("fmadd", &[kira]), site("fmla.4s", &[parry, GLAM])]), [""; 0]);
        assert_eq!(refused(vec![site("fnmls", &[("ring_core_0_17__mul", "")])]), [""; 0]);
        assert_eq!(
            refused(vec![site(
                "fmadd",
                &[("math_noise", "/cargo/registry/src/i/luau0-src-0.22.0+luau740/m.cpp")]
            )]),
            [""; 0]
        );
        for (frames, why) in [
            (vec![sdl], "`sdl3-src` isn't listed"),
            (vec![parry, MUL_ADD], "`parry3d` may only through `glam`"),
            (vec![GLAM], "`glam` isn't listed"),
            // Rust's own, with nobody's name on it.
            (vec![MUL_ADD], "`core` isn't listed"),
            (vec![("mystery", "")], "nothing says whose `mystery` is"),
            (vec![], "nothing says whose the code under no symbol is"),
        ] {
            let problems = refused(vec![site("fmadd", &frames)]);
            assert!(problems.len() == 1 && problems[0].starts_with(why), "{problems:?}");
        }
    }

    /// The one that's innermost in a stack is whose code it is, among the simulation's own functions too.
    #[test]
    fn the_simulations_innermost_function_is_the_one_held() {
        let step = ("sapphire_physics::world::step", SWEEP.1);
        let problems = refused(vec![site("fmla.4s", &[DRAW, SWEEP, step, GLAM])]);
        assert!(
            problems.len() == 1 && problems[0].contains("`sapphire_physics::world::step` isn't listed"),
            "{problems:?}"
        );
        assert_eq!(refused(vec![site("fmla.4s", &[DRAW, step, SWEEP, GLAM])]), [""; 0]);
    }

    /// Every function nobody owns is named, in the table and in the refusal, so one run is enough to list them, and
    /// what's listed for the system passes under its name.
    #[test]
    fn a_systems_function_is_known_by_name_or_named() {
        let allowed = Allowed::parse(LISTS).unwrap();
        let crt = |name: &str| site("vfmadd231ss", &[(name, "minkernel\\crts\\ucrt\\src\\trig.asm")]);
        let read = |names: &[&str]| {
            let fused = names.iter().map(|name| crt(name)).collect();
            allowed.read("game_app", &report("x86_64", fused), &crates(), false)
        };
        let (table, problems) = read(&["sinf_fma3", "sin", "sinf", "mystery"]);
        assert_eq!(
            table,
            "  system crt: sin: 1 vfmadd231ss\n  system crt: sinf_fma3: 1 vfmadd231ss\n  \
             unknown: mystery: 1 vfmadd231ss\n  unknown: sinf: 1 vfmadd231ss\n"
        );
        let named: Vec<_> = problems.iter().map(|problem| problem.split(':').next().unwrap()).collect();
        assert_eq!(named, ["nothing says whose `mystery` is", "nothing says whose `sinf` is"]);
        // Under one of the simulation's functions it's that function's.
        let step = ("sapphire_physics::world::step", SWEEP.1);
        assert_eq!(refused(vec![site("vfmadd231ss", &[step, ("sinf_fma3", "")])]).len(), 1);
    }

    /// A library's own `sin` on another system isn't the C runtime's, nor is what isn't an instruction there.
    #[test]
    fn a_systems_names_count_on_that_system_alone() {
        let allowed = Allowed::parse(LISTS).unwrap();
        let read = |system: &str, arch: &str| {
            let mut report = report(arch, vec![site("fmadd", &[("sin", "")])]);
            report.system = system.to_owned();
            report.undecoded = vec![site("<unknown>", &[("strcspn", "")])];
            let problems = allowed.read("game_app", &report, &crates(), false).1;
            // An arm64 image also misses what the lists say it fuses.
            problems.into_iter().filter(|problem| !problem.contains("no longer fuses")).collect::<Vec<_>>()
        };
        assert_eq!(read("linux", "x86_64"), [""; 0]);
        for (system, arch) in [("linux", "arm64"), ("windows", "x86_64"), ("android", "arm64")] {
            let problems = read(system, arch);
            assert_eq!(problems.len(), 2, "{system}-{arch}: {problems:?}");
            assert!(
                problems[0].contains("`strcspn` holds something that isn't an instruction"),
                "{problems:?}"
            );
            assert!(problems[1].contains("nothing says whose `sin` is"), "{problems:?}");
        }
    }

    /// An image passes only once somebody read its table for its system, and what's wrong says what to do about it.
    #[test]
    fn an_image_passes_recorded_and_with_nothing_refused() {
        let allowed = Allowed::parse(LISTS).unwrap();
        let noise = ("math_noise", "/cargo/registry/src/i/luau0-src-0.22.0+luau740/m.cpp");
        let listed = || vec![site("fmla.4s", &[SWEEP, GLAM]), site("fmadd", &[noise])];
        let verdict = |system: &str, fused| {
            let report = Report { system: system.to_owned(), ..report("arm64", fused) };
            let (said, verdict) =
                allowed.verdict("game_app", &report, &crates(), "check-fused game_app --symbols s");
            (said, verdict.map_err(|error| error.to_string()))
        };
        let (said, passed) = verdict("linux", listed());
        assert!(passed.is_ok() && said.ends_with("2 of them fused, all of them listed"), "{said}");

        let (said, refused) = verdict("macos", listed());
        assert!(said.contains("  library luau0-src: math_noise: 1 fmadd\n"), "{said}");
        let refused = refused.unwrap_err();
        assert!(refused.contains("add \"macos-arm64\" to `recorded.game_app`"), "{refused}");

        let step = ("sapphire_physics::world::step", SWEEP.1);
        let fused = listed().into_iter().chain([site("fmla.4s", &[step, GLAM])]).collect();
        let refused = verdict("linux", fused).1.unwrap_err();
        for said in [
            "world::step` isn't listed",
            "quat_rotate",
            "rename its entry",
            "check-fused game_app --symbols s",
        ] {
            assert!(refused.contains(said), "{refused}");
        }
    }

    /// A replay runner draws nothing, so what the game lets pass as presentation's is the simulation's there.
    #[test]
    fn nothing_in_a_replay_runner_passes_for_presentation() {
        let allowed = Allowed::parse(LISTS).unwrap();
        let read = |frames: &[(&str, &str)]| {
            allowed.read("sapphire_replay", &report("arm64", vec![site("fmadd", frames)]), &crates(), true).1
        };
        let anim = ("sapphire_anim::blend", "/sapphire/crates/sapphire_anim/src/lib.rs");
        assert!(read(&[anim, MUL_ADD])[0].contains("`sapphire_anim::blend` isn't listed"));
        assert_eq!(refused(vec![site("fmadd", &[anim, MUL_ADD])]), [""; 0]);
        let kira = ("kira::mix", "/cargo/registry/src/index/kira-0.12.6/src/lib.rs");
        assert!(read(&[kira])[0].contains("`kira` isn't listed as one the simulation links"));
        let parry = ("parry3d::query::cast", "/cargo/registry/src/index/parry3d-0.31.1/src/query.rs");
        assert_eq!(read(&[parry, GLAM]), [""; 0]);
    }

    #[test]
    fn a_function_that_no_longer_fuses_leaves_the_list() {
        let allowed = Allowed::parse(LISTS).unwrap();
        let problems = allowed.read("game_app", &report("arm64", Vec::new()), &crates(), false).1;
        assert_eq!(
            problems,
            [
                "`math_noise` no longer fuses or has another name now: its entry goes",
                "`sapphire_physics::narrow::sweep` no longer fuses or has another name now: its entry goes"
            ]
        );
    }

    /// A runner has only some of the simulation, so there an entry goes only if its function is there whole.
    #[test]
    fn a_runner_says_what_stopped_fusing_too() {
        let allowed = Allowed::parse(LISTS).unwrap();
        let read = |function: &str| {
            let functions = BTreeSet::from([function.to_owned()]);
            let report = Report { functions, ..report("arm64", Vec::new()) };
            allowed.read("sapphire_replay", &report, &crates(), true).1
        };
        let gone = "`sapphire_physics::narrow::sweep` no longer fuses or has another name now: its entry goes, unless the \
             game still fuses it";
        assert_eq!(read("sapphire_physics::narrow::sweep::<u8>"), [gone]);
        assert_eq!(read("sapphire_physics::narrow::contact"), [""; 0]);
    }

    /// Where the symbols can't all be read nothing passes, and the table is still said: a system's first run is what
    /// its lists are made from.
    #[test]
    fn what_cant_be_read_is_refused_beside_the_table() {
        let allowed = Allowed::parse(&LISTS.replace("linux-arm64", "linux-x86_64")).unwrap();
        let mut report = report("x86_64", vec![site("fmadd", &[DRAW, GLAM])]);
        allowed.verdict("game_app", &report, &crates(), "").1.unwrap();
        report.unread = Some("functions of a.pdb whose inlined calls can't be read: 1".to_owned());
        let (said, verdict) = allowed.verdict("game_app", &report, &crates(), "");
        assert!(said.contains("  presentation sapphire_stage: 1 fmadd\n"), "{said}");
        let error = verdict.unwrap_err().to_string();
        assert!(error.contains("whose inlined calls can't be read: 1"), "{error}");
    }

    /// CI keeps the runner's shipping build out of the directory it caches.
    #[test]
    fn the_runners_are_built_where_they_are_told() {
        let link = [("CARGO_PROFILE_SHIPPING_STRIP".to_owned(), OsString::from("symbols"))];
        let given = |target_dir: Option<&str>| {
            let env = runners_env(&link, target_dir.map(Path::new)).unwrap();
            let command = runner_build("sapphire_replay", &env).command("build");
            let value = |name: &str| {
                let found = command.get_envs().find(|(key, _)| *key == name);
                found.and_then(|(_, value)| value).map(|value| value.to_owned())
            };
            assert_eq!(value("CARGO_PROFILE_SHIPPING_STRIP"), Some("symbols".into()));
            value("CARGO_TARGET_DIR")
        };
        assert_eq!(given(Some("/ci/shipping-runner")), Some("/ci/shipping-runner".into()));
        assert_eq!(given(None), None);
    }

    /// Only x86-64 has a reason for a helper, and only for one that's listed.
    #[test]
    fn helpers_and_data_among_the_code_are_listed_too() {
        let allowed = Allowed::parse(LISTS).unwrap();
        let noise = ("math_noise", "/cargo/registry/src/i/luau0-src-0.22.0+luau740/m.cpp");
        let read = |arch: &str, helper: &str, data: &str| {
            let mut report = report(arch, vec![site(helper, &[noise])]);
            report.helpers = vec![Helper { name: helper.to_owned(), defined: false }];
            report.undecoded = vec![site("<unknown>", &[(data, "")])];
            allowed.read("sapphire_replay", &report, &crates(), true).1
        };
        assert_eq!(read("x86_64", "fmaf", "ring_core_0_17__mul"), [""; 0]);
        assert!(read("x86_64", "fma", "ring_core_0_17__mul")[0].contains("asks the system for `fma`"));
        assert!(read("arm64", "fmaf", "ring_core_0_17__mul")[0].contains("asks the system for `fmaf`"));
        // In a runner somebody has to be seen calling it. In the game, presentation may have its address.
        for (replay, problems) in [(true, 1), (false, 0)] {
            let mut report = report("x86_64", Vec::new());
            report.helpers = vec![Helper { name: "fmaf".to_owned(), defined: true }];
            let found = allowed.read("sapphire_replay", &report, &crates(), replay).1;
            assert_eq!(found.len(), problems, "{found:?}");
        }
        for symbol in ["ring_core_0_17__add", "sapphire_physics::narrow::sweep", ""] {
            let problems = read("x86_64", "fmaf", symbol);
            assert!(problems[0].contains("holds something that isn't an instruction"), "{problems:?}");
        }
        // In no function, it's judged by the one it stands after, and only for data and by a library's symbols.
        let after =
            |opcode: &str, function: &str| Site { after: Some(function.to_owned()), ..site(opcode, &[]) };
        for (function, problems) in [("ring_core_0_17__mul", 0), ("sapphire_physics::narrow::sweep", 2)] {
            let mut report = report("x86_64", vec![after("fnmls", function)]);
            report.undecoded = vec![after("<unknown>", function)];
            let found = allowed.read("game_app", &report, &crates(), false).1;
            assert_eq!(found.len(), problems, "{found:?}");
        }
    }

    #[test]
    fn a_list_says_why_and_says_it_once() {
        for (from, to) in [
            ("\"mixes the sound\"", "\"\""),
            ("[\"math_noise\"]", "[\"math_noise\", \"sapphire_physics::narrow::sweep\"]"),
            ("[\"math_noise\"]", "[\"<a::B>::c\"]"),
            ("simulation = true", "simulated = true"),
            ("\"picks its maths by the processor, so the simulation calls none of it\"", "\"maths\""),
            ("*_fma3", "*"),
            ("\"sin\"", "\"s*n\""),
        ] {
            assert!(LISTS.contains(from));
            assert!(Allowed::parse(&LISTS.replace(from, to)).is_err(), "{to}");
        }
    }

    /// The committed lists read, and name crates that are there: a list for one that has gone allows the next of its
    /// name.
    #[test]
    fn what_presentation_alone_calls_is_banned_in_the_simulation() {
        // `check-layers` holds every other copy to this one.
        let path = workspace::root().join("crates/sapphire_physics/clippy.toml");
        let bans: toml::Table = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let bans: Vec<&str> = bans["disallowed-methods"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|ban| ban["path"].as_str())
            .collect();
        let allowed = Allowed::load().unwrap();
        let groups = allowed.simulation.iter().filter(|group| group.presentation);
        for function in groups.flat_map(|group| &group.functions) {
            // The ban names it as its crate exports it: `sapphire_look::WindState::new`.
            let (krate, rest) = function.split_once("::").unwrap();
            let parts: Vec<&str> = rest.rsplitn(3, "::").collect();
            let exported = format!("{krate}::{}::{}", parts[1], parts[0]);
            assert!(bans.contains(&exported.as_str()), "the simulation may call `{function}`");
        }
    }

    #[test]
    fn the_committed_lists_name_what_the_lockfile_has() {
        let allowed = Allowed::load().unwrap();
        let lock = std::fs::read_to_string(workspace::root().join("Cargo.lock")).unwrap();
        for name in allowed.libraries.keys() {
            assert!(lock.contains(&format!("name = \"{name}\"\n")), "{name}");
        }
        let crates = layers::crates().unwrap();
        for function in allowed.simulation.iter().flat_map(|group| &group.functions) {
            let krate = function.split("::").next().unwrap();
            assert!(crates.simulation.contains(krate) || function == "math_noise", "{function}");
        }
        assert!(allowed.recorded.keys().all(|image| image == "game_app" || crates.runners.contains(image)));
        for (name, system) in &allowed.system {
            assert!(!system.on.is_empty() && system.on.is_subset(&allowed.recorded["game_app"]), "{name}");
        }
    }

    #[test]
    fn a_file_says_whose_it_is_on_every_system() {
        let root = workspace::root();
        let here = root.join("crates/sapphire_physics/src/narrow.rs");
        let root = root.to_str().unwrap();
        for (path, krate) in [
            ("/sapphire/crates/sapphire_physics/src/narrow.rs", Some("sapphire_physics")),
            ("/sapphire\\game\\game_combat\\src\\tools\\a.rs", Some("game_combat")),
            ("crates/sapphire_math/src/lib.rs", Some("sapphire_math")),
            (here.to_str().unwrap(), Some("sapphire_physics")),
            (&here.to_str().unwrap().replace(root, &root.to_lowercase()), Some("sapphire_physics")),
            (&here.to_str().unwrap().replace(root, &root.to_uppercase()), Some("sapphire_physics")),
            (&format!(r"\\?\{}", here.display()), Some("sapphire_physics")),
            (&format!(r"\\?\{}", here.display()).replace('/', "\\"), Some("sapphire_physics")),
            ("/work/other/crates/sapphire_physics/src/narrow.rs", None),
            (r"\\?\C:\Users\RUNNER~1\.cargo\registry\src\i\kira-0.12.6\src\lib.rs", Some("kira")),
            (r"\\?\D:\a\target\shipping\build\sdl3-sys-9b6464e3695cf032\out\a.c", Some("sdl3-sys")),
            ("/cargo/registry/src/index.crates.io-19/kira-0.12.6/src/lib.rs", Some("kira")),
            ("C:\\cargo\\registry\\src\\i\\luau0-src-0.22.0+luau740\\luau\\a.cpp", Some("luau0-src")),
            ("/cargo/git/checkouts/parley-0123456789abcdef/1a2b/src/lib.rs", Some("parley")),
            ("/rustc/ab12/library/core/src/num/f32.rs", Some("core")),
            ("/rustc/ab12/library\\core\\src\\num\\f32.rs", Some("core")),
            ("/ndk/toolchains/llvm/include/math.h", Some("ndk")),
            ("/sapphire/target/shipping/build/sdl3-sys-9b6464e3695cf032/out/build/a.c", Some("sdl3-sys")),
            // Jolt, from the patched copy its crate builds.
            (
                "/sapphire/target/shipping/build/sapphire_jolt_sys-9b6464e3695cf032/out/jolt/Jolt/Math/Quat.inl",
                Some("sapphire_jolt_sys"),
            ),
            ("/Applications/Xcode.app/a/NSGeometry.h", None),
        ] {
            assert_eq!(crate_of_file(path).as_deref(), krate, "{path}");
        }
        let named = |function: &str| Frame { function: function.to_owned(), ..Frame::default() }.krate();
        assert_eq!(named("<sapphire_stage::Scene>::draw").as_deref(), Some("sapphire_stage"));
        assert_eq!(named("<f32 as core::ops::Mul>::mul").as_deref(), Some("core"));
        assert_eq!(named("SDL_Init"), None);
    }

    #[test]
    fn a_name_is_the_same_whatever_its_made_for() {
        for (name, expected) in [
            ("a::b::c", "a::b::c"),
            ("<a::B<c::D> as e::F>::g::<h::I>::{closure#0}", "a::B::g"),
            ("a::map::<fn(u8) -> b::C<D>, 4>::{closure#1}::{closure#0}", "a::map"),
            ("<<a::B as c::D>::E>::f", "a::B::E::f"),
            ("<a::B>::c::<<d::E>::f::{closure#0}>", "a::B::c"),
            ("SDL_Init", "SDL_Init"),
            // As a PDB writes them.
            ("a::B::c<D,tuple$<> >::closure$0::closure$11", "a::B::c"),
            ("a::impl$1::c", "a::impl$1::c"),
            ("a::closure$b", "a::closure$b"),
            ("", ""),
            ("<", ""),
        ] {
            assert_eq!(plain(name), expected, "{name}");
        }
    }
}
