//! `cargo --locked xtask --locked verify-m6-handoff --tag v0.3.0`: holds a checkout to what M7 takes from M6
//! (docs/m7/designs/m7-plan.md, "M6 handoff"), as `xtask/m6_0_3_0_contract.lock` records it.
//!
//! Every problem is reported at once:
//!
//! - **The contract itself:** each package it names is one of M7's, and each gate is met, accepted or deferred.
//! - **The release tag,** read from Git's objects alone and never from the working tree: the tag, the objects M7
//!   relies on, each listed format's version there and at M7's planning pin, and the text of each input's row in
//!   M6's plan.
//! - **This checkout:** it descends from the tag, its `Cargo.lock` is the committed one, and the version of each
//!   format the contract lists is the last one written: M6's, or the one M7 reserved and marked as written. An
//!   asset kind is M6's or reserved.
//!
//! So a number nobody reserved fails here, and so does one whose package hasn't said it wrote it. Two branches of
//! one package that both write its number, with different layouts, pass: that is for their review.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::{env, fs, iter};

use anyhow::{Context as _, bail, ensure};
use serde::Deserialize;

use crate::workspace;

const CONTRACT: &str = "xtask/m6_0_3_0_contract.lock";
const COMMAND: &str = "cargo --locked xtask --locked verify-m6-handoff --tag v0.3.0";
const M6_PLAN: &str = "docs/m6-plan.md";
const M7_PLAN: &str = "docs/m7/designs/m7-plan.md";

/// Who reserves a version for a repair that is no package's.
const REPAIR: &str = "repair";

/// The gates M7's plan sets between the tag and M7-A. One may change its state, and none may leave.
const GATES: [&str; 14] = [
    "a5c",
    "exit-test-11",
    "exit-test-15",
    "exit-test-6",
    "jolt-x86-64",
    "kill-lines",
    "n8b-n9-for-n14",
    "register-owners",
    "release-timing",
    "w10-timing",
    "w11-mirror",
    "z1-z2-exit-run",
    "z3-reviews",
    "z4-handoff",
];

/// The parsed contract. Its header comment says who changes it and when.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Contract {
    tag: Tag,
    /// The commit M7 was planned against.
    planning_pin: String,
    /// Paths at the tag, each with the ID of its blob or tree.
    objects: BTreeMap<String, String>,
    kinds: Kinds,
    versions: BTreeMap<String, Format>,
    inputs: BTreeMap<String, Input>,
    gates: Gates,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tag {
    name: String,
    object: String,
    commit: String,
}

/// The asset kinds' numbers. M6's are the formats with a `kind`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kinds {
    file: String,
    now_file: Option<String>,
    first_new: u32,
    /// M7's kinds in order, from `first_new` up.
    new: Vec<String>,
}

/// One format's version.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Format {
    kind: Option<u32>,
    /// Where it's declared at the tag.
    file: String,
    /// The constant: `NAME`, or `Type::NAME`.
    constant: String,
    /// Where this checkout declares it, and as what, once M7 has moved or renamed it.
    now_file: Option<String>,
    now_constant: Option<String>,
    /// The version at the planning pin; none for a format that wasn't there.
    pin: Option<u32>,
    /// Where the planning pin declares it, if not in `file`.
    pin_file: Option<String>,
    tag: u32,
    /// The versions M7 has reserved, in the order they are written.
    #[serde(default)]
    next: Vec<Reservation>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reservation {
    version: u32,
    /// The package that writes it, or [`REPAIR`].
    package: String,
    /// Set by the change that writes it.
    #[serde(default)]
    written: bool,
}

/// One of the 46 packages of M6 that M7 builds on.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    state: State,
    /// The package whose row it shares, where M6's plan has none for the part alone.
    part_of: Option<String>,
    /// Its row in M6's plan at the tag, without the newline, as Git hashes a blob.
    row: String,
    #[expect(dead_code, reason = "a reader's: that there is one is all that's checked")]
    decision: String,
    /// What reading the row left open.
    unsure: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
enum State {
    #[serde(rename = "built")]
    Built,
    #[serde(rename = "killed unbuilt")]
    Killed,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Gates {
    met: BTreeMap<String, Met>,
    accepted: BTreeMap<String, Accepted>,
    deferred: BTreeMap<String, Deferred>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Met {
    #[expect(dead_code, reason = "a reader's: that there is one is all that's checked")]
    what: String,
    evidence: Vec<Evidence>,
}

/// A miss the maintainer accepted, and the packages that own it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Accepted {
    what: String,
    by: String,
    on: String,
    owners: Vec<String>,
    evidence: Vec<Evidence>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Deferred {
    what: String,
    why: String,
    settled_by: String,
    /// The packages that can't close until it is settled.
    stops: Vec<String>,
    /// Work that waits for it, whoever does it.
    stops_work: Option<String>,
    #[serde(default)]
    evidence: Vec<Evidence>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    #[expect(dead_code, reason = "a reader's: that there is one is all that's checked")]
    ran: String,
    /// A file of this repository that has the record, with an anchor where it has one, or a run of CI.
    r#where: String,
    /// The commit it was run or read at.
    at: String,
    /// What that commit is, where this checkout's history doesn't have it.
    note: Option<String>,
}

#[allow(clippy::print_stdout, reason = "the receipt is the command's output, to keep with a review")]
pub fn run(tag: &str) -> anyhow::Result<()> {
    let root = workspace::root();
    let text =
        fs::read_to_string(root.join(CONTRACT)).with_context(|| format!("failed to read {CONTRACT}"))?;
    match verify(&root, &text, tag, workspace::locked())? {
        Ok(receipt) => {
            print!("{receipt}");
            Ok(())
        }
        Err(problems) => bail!(
            "the M6 handoff doesn't hold, {} problem{}:\n  - {}",
            problems.len(),
            if problems.len() == 1 { "" } else { "s" },
            problems.join("\n  - ")
        ),
    }
}

/// The receipt, or everything that's wrong. An `Err` outside is a contract or a Git that can't be read at all.
fn verify(root: &Path, text: &str, tag: &str, locked: bool) -> anyhow::Result<Result<String, Vec<String>>> {
    let contract: Contract = toml::from_str(text).with_context(|| format!("failed to parse {CONTRACT}"))?;
    ensure!(
        tag == contract.tag.name,
        "{CONTRACT} is {}'s contract and says nothing about {tag}",
        contract.tag.name
    );
    let git = Git { root };
    let known =
        git.ids(&[&contract.tag.commit, &contract.planning_pin].map(|id| format!("{id}^{{commit}}")))?;
    if git.text(&["rev-parse", "--is-shallow-repository"])?.trim() == "true" || known.contains(&None) {
        return Ok(Err(vec![format!(
            "this clone doesn't hold the history back to {tag} and to M7's planning pin, so nothing was checked: \
             `git fetch --unshallow --tags` in a shallow clone (`fetch-depth: 0` on CI), `git fetch --tags` in another"
        )]));
    }
    let mut problems = Vec::new();
    if !locked {
        problems.push(format!(
            "xtask wasn't given --locked, so what it ran could change Cargo.lock: run `{COMMAND}`"
        ));
    }
    contract.check_text(root, &mut problems);
    let written = contract.check_versions_here(root, &mut problems);
    contract.check_tag(&git, &mut problems)?;
    contract.check_objects(&git, &mut problems)?;
    contract.check_versions_there(&git, &mut problems)?;
    contract.check_rows(&git, &mut problems)?;
    contract.check_checkout(&git, &mut problems)?;
    if !problems.is_empty() {
        return Ok(Err(problems));
    }
    Ok(Ok(contract.receipt(&git, text, &written)?))
}

impl Contract {
    /// What the contract says of itself: M7's packages, the reservations' order, and one state for each gate.
    fn check_text(&self, root: &Path, problems: &mut Vec<String>) {
        let plan = fs::read_to_string(root.join(M7_PLAN)).unwrap_or_default();
        let next =
            self.versions.iter().flat_map(|(of, format)| format.next.iter().map(move |n| (of, &n.package)));
        let owners =
            self.gates.accepted.iter().flat_map(|(of, gate)| gate.owners.iter().map(move |o| (of, o)));
        let stops = self.gates.deferred.iter().flat_map(|(of, gate)| gate.stops.iter().map(move |s| (of, s)));
        for (of, package) in next.filter(|(_, package)| *package != REPAIR).chain(owners).chain(stops) {
            if !plan.contains(&format!("<a id=\"pkg-{}\"></a>", package.to_lowercase())) {
                problems.push(format!("{of} names {package}, which isn't a package of {M7_PLAN}"));
            }
        }
        for (id, _) in self.gates.deferred.iter().filter(|(_, gate)| gate.stops.is_empty()) {
            problems.push(format!("gate {id} is deferred and stops no package"));
        }
        for (id, _) in self.gates.accepted.iter().filter(|(_, gate)| gate.owners.is_empty()) {
            problems.push(format!("gate {id} is accepted and nobody owns it"));
        }

        for (name, format) in &self.versions {
            let rising = format.next.iter().map(|next| next.version);
            if !iter::once(format.tag).chain(rising).is_sorted_by(|a, b| a < b)
                || !format.next.is_sorted_by_key(|next| !next.written)
            {
                problems.push(format!(
                    "{name}'s reservations in {CONTRACT} aren't in the order they're written: each is above the one \
                     before it, and the written ones come first. One that was overtaken takes a new number, last"
                ));
            }
        }

        let mut seen = BTreeSet::new();
        for (id, evidence, needed) in self.evidence() {
            if !seen.insert(id) {
                problems.push(format!("gate {id} is in two states"));
            }
            if needed && evidence.is_empty() {
                problems.push(format!(
                    "gate {id} has no evidence: say what was run, where its record is and at which commit"
                ));
            }
        }
        for id in GATES.iter().filter(|id| !seen.contains(*id)) {
            problems.push(format!("gate {id} is missing: M7's plan asks for it, met, accepted or deferred"));
        }
    }

    /// Each gate with its evidence, and whether its state needs some.
    fn evidence(&self) -> impl Iterator<Item = (&str, &[Evidence], bool)> {
        let Gates { met, accepted, deferred } = &self.gates;
        let met = met.iter().map(|(id, gate)| (id.as_str(), &gate.evidence[..], true));
        let accepted = accepted.iter().map(|(id, gate)| (id.as_str(), &gate.evidence[..], true));
        met.chain(accepted).chain(deferred.iter().map(|(id, gate)| (id.as_str(), &gate.evidence[..], false)))
    }

    /// Each gate's evidence can be followed. A record is a file here or, once M7 retires it, at the tag. A commit is
    /// in this checkout's history, or its entry says what it is: one that is only in this clone, on a branch, would
    /// be missing from the next.
    fn check_evidence(&self, git: &Git<'_>, problems: &mut Vec<String>) -> anyhow::Result<()> {
        for (id, evidence, _) in self.evidence() {
            for Evidence { r#where, at, note, .. } in evidence {
                let file = r#where.split('#').next().unwrap_or_default();
                if !file.starts_with("https://") && !git.root.join(file).is_file() {
                    let there = git.ids(&[format!("{}:{file}", self.tag.commit)])?.remove(0);
                    if there.is_none_or(|(kind, _)| kind != "blob") {
                        problems.push(format!(
                            "gate {id} points at `{where}`, which isn't a file here or at {}",
                            self.tag.name
                        ));
                    }
                }
                if !(7..=40).contains(&at.len()) || !at.bytes().all(|b| b.is_ascii_hexdigit()) {
                    problems.push(format!("gate {id} has evidence at `{at}`, which isn't a commit's ID"));
                } else if note.as_ref().is_none_or(|note| note.trim().is_empty())
                    && !git.output(&["merge-base", "--is-ancestor", at, "HEAD"], b"")?.status.success()
                {
                    problems.push(format!(
                        "gate {id} has evidence at `{at}`, which isn't a commit of this checkout's history: correct it, \
                         or say in its `note` what it is"
                    ));
                }
            }
        }
        Ok(())
    }

    /// The tag is the release's own object, which fixes what it points at.
    fn check_tag(&self, git: &Git<'_>, problems: &mut Vec<String>) -> anyhow::Result<()> {
        let Tag { name, object, .. } = &self.tag;
        let reference = format!("refs/tags/{name}");
        let line =
            git.text(&["for-each-ref", "--format=%(symref)|%(objecttype) %(objectname)", &reference])?;
        match line.trim().split_once('|') {
            None => problems.push(format!(
                "there is no tag {name} here (a branch of that name doesn't count): `git fetch origin tag {name}`"
            )),
            Some(("", found)) if found == format!("tag {object}") => {}
            Some(("", found)) => problems.push(format!(
                "{name} is {found} here, and the release's is tag {object}: it was moved or made again. \
                 `git fetch --force origin tag {name}` gets the release's"
            )),
            Some((alias, _)) => problems.push(format!("{name} is another name for {alias}, not a tag of its own")),
        }
        Ok(())
    }

    /// The objects M7 relies on are the ones at the tag.
    fn check_objects(&self, git: &Git<'_>, problems: &mut Vec<String>) -> anyhow::Result<()> {
        let Tag { name, commit, .. } = &self.tag;
        let specs: Vec<String> = self.objects.keys().map(|path| format!("{commit}:{path}")).collect();
        for ((path, id), found) in self.objects.iter().zip(git.ids(&specs)?) {
            match found {
                Some((_, found)) if found == *id => {}
                Some((kind, found)) => {
                    problems.push(format!("{path} is {kind} {found} at {name}, and the contract says {id}"));
                }
                None => problems.push(format!("{path} isn't at {name}")),
            }
        }
        Ok(())
    }

    /// The contract's versions and kinds are what the tag and the planning pin declare.
    fn check_versions_there(&self, git: &Git<'_>, problems: &mut Vec<String>) -> anyhow::Result<()> {
        let mut wanted = Vec::new();
        for (name, format) in &self.versions {
            wanted.push((name, &self.tag.commit, &format.file, format, Some(format.tag)));
            let pin_file = format.pin_file.as_ref().unwrap_or(&format.file);
            wanted.push((name, &self.planning_pin, pin_file, format, format.pin));
        }
        let kinds = format!("{}:{}", self.tag.commit, self.kinds.file);
        let mut specs: Vec<String> =
            wanted.iter().map(|(_, commit, file, ..)| format!("{commit}:{file}")).collect();
        specs.push(kinds.clone());
        specs.sort();
        specs.dedup();
        let sources: BTreeMap<&String, Option<String>> = specs.iter().zip(git.files(&specs)?).collect();
        for (name, commit, file, format, version) in wanted {
            let source = sources[&format!("{commit}:{file}")].as_deref();
            let found = match source.map(|source| declared(source, &format.constant)).as_deref() {
                Some([found]) => *found,
                _ => None,
            };
            if found != version {
                let say = |version: Option<u32>| {
                    version.map_or("not declared".to_owned(), |version| version.to_string())
                };
                problems.push(format!(
                    "{name} is {} in {file} at {}, and the contract says {}",
                    say(found),
                    &commit[..commit.len().min(9)],
                    say(version)
                ));
            }
        }
        let inherited: BTreeMap<u32, &str> =
            self.versions.iter().filter_map(|(name, format)| Some((format.kind?, name.as_str()))).collect();
        let source = sources[&kinds].as_deref().unwrap_or_default();
        if kinds_of(source).0.iter().map(|(number, name)| (*number, name.as_str())).ne(inherited) {
            problems.push(format!(
                "the kinds in {} at {} aren't the ones the contract's formats name",
                self.kinds.file, self.tag.name
            ));
        }
        Ok(())
    }

    /// Each version and kind this checkout declares is M6's, or the last M7 wrote. Returns what M7 has written.
    fn check_versions_here(&self, root: &Path, problems: &mut Vec<String>) -> Vec<String> {
        let mut written = Vec::new();
        for (name, format) in &self.versions {
            let file = format.now_file.as_ref().unwrap_or(&format.file);
            let constant = format.now_constant.as_ref().unwrap_or(&format.constant);
            let source = fs::read_to_string(root.join(file)).unwrap_or_default();
            match declared(&source, constant)[..] {
                [Some(found)] => problems.extend(format.judge(name, found, file)),
                [None] => problems.push(format!(
                    "{constant} in {file} isn't a plain number, so {name}'s version can't be checked: write the number"
                )),
                _ => problems.push(format!(
                    "{file} doesn't declare `{constant}: u32` once, so {name}'s version can't be read: if it moved or \
                     was renamed, put its path in `now_file` or its name in `now_constant` in {CONTRACT}"
                )),
            }
            written.extend(
                format
                    .next
                    .iter()
                    .filter(|next| next.written)
                    .map(|Reservation { version, package, .. }| format!("{name} {version} ({package})")),
            );
        }

        let file = self.kinds.now_file.as_ref().unwrap_or(&self.kinds.file);
        let Ok(source) = fs::read_to_string(root.join(file)) else {
            problems.push(format!(
                "the asset kinds' file {file} is gone: put its new path in `now_file` under [kinds] in {CONTRACT}"
            ));
            return written;
        };
        let (mut here, unread) = kinds_of(&source);
        problems.extend(unread.iter().map(|line| {
            format!(
                "{file} has `{line}` among the asset kinds, which isn't `Name = number,` on a line of its own"
            )
        }));
        for (name, kind) in self.versions.iter().filter_map(|(name, format)| Some((name, format.kind?))) {
            let found = here
                .iter()
                .position(|(number, held)| *number == kind || held == name)
                .map(|i| here.remove(i));
            if found.as_ref() != Some(&(kind, name.clone())) {
                problems.push(format!(
                    "asset kind {kind} is {name} in every pack of M6's, and {file} no longer says so"
                ));
            }
        }
        for (number, name) in here {
            let reserved =
                number.checked_sub(self.kinds.first_new).and_then(|i| self.kinds.new.get(i as usize));
            if reserved == Some(&name) {
                written.push(format!("kind {number} {name}"));
            } else {
                problems.push(match reserved {
                    Some(reserved) => format!("asset kind {number} is reserved for {reserved}, and {file} gives it to {name}"),
                    None => format!(
                        "asset kind {number} ({name}, in {file}) isn't reserved: M7's are {} to {}, listed under [kinds] in \
                         {CONTRACT}, and the numbers between M6's and those stay free",
                        self.kinds.first_new,
                        self.kinds.first_new as usize + self.kinds.new.len() - 1
                    ),
                });
            }
        }
        written
    }

    /// Each input's row in M6's plan at the tag is the one its decision was made on.
    fn check_rows(&self, git: &Git<'_>, problems: &mut Vec<String>) -> anyhow::Result<()> {
        let Some(plan) = git.files(&[format!("{}:{M6_PLAN}", self.tag.commit)])?.remove(0) else {
            problems.push(format!("{M6_PLAN} isn't at {}", self.tag.name));
            return Ok(());
        };
        for (id, input) in &self.inputs {
            // Another table of the plan may start a row with the same ID.
            let start = format!("| {} |", input.part_of.as_ref().unwrap_or(id));
            let mut found = Vec::new();
            for row in plan.lines().filter(|line| line.starts_with(&start)) {
                found.push(git.hash(row)?);
            }
            if found.is_empty() {
                problems.push(format!("input {id} has no row in {M6_PLAN} at {}", self.tag.name));
            } else if !found.contains(&input.row) {
                problems.push(format!(
                    "input {id}'s row in {M6_PLAN} at {} is {}, not the {} that was reviewed",
                    self.tag.name,
                    found.join(" or "),
                    input.row
                ));
            }
        }
        Ok(())
    }

    /// The checkout descends from the tag and from what the gates rest on, and its `Cargo.lock` is the committed one.
    fn check_checkout(&self, git: &Git<'_>, problems: &mut Vec<String>) -> anyhow::Result<()> {
        let status = git.output(&["merge-base", "--is-ancestor", &self.tag.commit, "HEAD"], b"")?.status;
        if status.code() == Some(1) {
            problems
                .push(format!("HEAD doesn't descend from {}: rebase the branch onto main", self.tag.name));
        } else {
            ensure!(status.success(), "git couldn't compare HEAD with {}", self.tag.name);
            self.check_evidence(git, problems)?;
        }
        let committed = git.ids(&["HEAD:Cargo.lock".to_owned()])?.remove(0).map(|(_, id)| id);
        // With the path, so the checkout's line endings are undone as `git add` would. A missing file prints nothing.
        let here = git.output(&["hash-object", "--", "Cargo.lock"], b"")?.stdout;
        if committed.as_deref() != Some(String::from_utf8_lossy(&here).trim()) {
            problems.push(
                "Cargo.lock isn't the one HEAD holds: it's gone, a cargo call without --locked rewrote it, or its \
                 change isn't committed yet"
                    .to_owned(),
            );
        }
        Ok(())
    }

    fn receipt(&self, git: &Git<'_>, text: &str, written: &[String]) -> anyhow::Result<String> {
        let head = git.text(&["rev-parse", "HEAD"])?;
        let edited = !git.text(&["status", "--porcelain", "--untracked-files=no"])?.trim().is_empty();
        let states = |state| self.inputs.values().filter(|input| input.state == state).count();
        let unsure = self.inputs.values().filter(|input| input.unsure.is_some()).count();
        let moved = self.versions.values().filter(|format| format.pin != Some(format.tag)).count();
        let Gates { met, accepted, deferred } = &self.gates;
        let mut out = String::new();
        let _ = writeln!(out, "The M6 handoff holds: M7-A's code may merge.\n");
        let _ = writeln!(out, "tag        {} {}", self.tag.name, self.tag.object);
        let _ = writeln!(out, "commit     {}", self.tag.commit);
        let _ = writeln!(out, "contract   {CONTRACT} {}", git.hash(text)?);
        let _ = writeln!(
            out,
            "verifier   {}{}",
            head.trim(),
            if edited { ", and this checkout has tracked files that differ from it" } else { "" }
        );
        let _ = writeln!(
            out,
            "versions   {} read, {moved} of them moved between M7's planning pin and the tag. Written by M7: {}",
            self.versions.len(),
            if written.is_empty() { "none yet".to_owned() } else { written.join(", ") }
        );
        let _ = writeln!(
            out,
            "inputs     {} decided: {} built, {} killed unbuilt; {unsure} leave something open",
            self.inputs.len(),
            states(State::Built),
            states(State::Killed)
        );
        let _ = writeln!(
            out,
            "gates      {} met: {}",
            met.len(),
            met.keys().map(String::as_str).collect::<Vec<_>>().join(", ")
        );
        let _ = writeln!(out, "           {} accepted as M6 left them:", accepted.len());
        for (id, gate) in accepted {
            let _ = writeln!(out, "             {id}: {}", gate.what);
            let _ = writeln!(
                out,
                "               accepted by {} on {}, owned by {}",
                gate.by,
                gate.on,
                gate.owners.join(", ")
            );
        }
        let _ = writeln!(out, "           {} deferred:", deferred.len());
        for (id, gate) in deferred {
            let _ = writeln!(out, "             {id}: {} {}", gate.what, gate.why);
            let _ = writeln!(out, "               settled by: {}", gate.settled_by);
            let work = gate.stops_work.as_ref().map(|work| format!("; and {work}")).unwrap_or_default();
            let _ =
                writeln!(out, "               until then these can't close: {}{work}", gate.stops.join(", "));
        }
        Ok(out)
    }
}

impl Format {
    /// What's wrong with this checkout's version, unless it's the last one written.
    fn judge(&self, name: &str, found: u32, file: &str) -> Option<String> {
        let last = self.next.iter().rfind(|next| next.written);
        let expected = last.map_or(self.tag, |next| next.version);
        if found == expected {
            return None;
        }
        let by = last.map_or("M6", |next| &next.package);
        Some(match self.next.iter().find(|next| next.version == found) {
            Some(Reservation { package, written: false, .. }) => format!(
                "{name} is {found} in {file}, the number reserved for {package}. If this change is {package}'s, set \
                 `written = true` on it in {CONTRACT}. If it's another package's, reserve that package a number of its own"
            ),
            None if found > expected => format!(
                "{name} is {found} in {file}, which nobody has reserved. The last one written is {by}'s {expected}: \
                 reserve the next free number for your package, or for `{REPAIR}` if the change is no package's, in \
                 {CONTRACT}, whose header lists what else to change, then write that"
            ),
            _ => format!(
                "{name} is {found} in {file}, and the last one written is {by}'s {expected}: bring a branch from before \
                 that up to main, and mark a number written in {CONTRACT} only in the change that writes it"
            ),
        })
    }
}

/// What a source gives `constant`, `NAME` at the top level or `Type::NAME` in one of the type's impls: each
/// declaration's number, or `None` for one that isn't a plain number. It reads rustfmt's layout, so a test
/// module's own declarations, which are indented further, don't count.
fn declared(source: &str, constant: &str) -> Vec<Option<u32>> {
    let (owner, name) =
        constant.split_once("::").map_or((None, constant), |(owner, name)| (Some(owner), name));
    let indent = if owner.is_some() { "    " } else { "" };
    let mut inside = owner.is_none();
    let mut found = Vec::new();
    for line in source.lines() {
        if let Some(owner) = owner
            && !line.starts_with([' ', '/', '#'])
            && !line.is_empty()
        {
            let header = line.strip_prefix("impl ").and_then(|line| line.strip_suffix(" {"));
            inside = header.is_some_and(|header| header.rsplit(" for ").next() == Some(owner));
        }
        let Some(item) = line.strip_prefix(indent).filter(|_| inside) else { continue };
        let item = ["pub(crate) ", "pub "].iter().find_map(|word| item.strip_prefix(word)).unwrap_or(item);
        let value =
            item.strip_prefix("const ").and_then(|item| item.strip_prefix(name)?.strip_prefix(": u32 ="));
        found.extend(value.map(|value| value.trim().split_once(';')?.0.parse().ok()));
    }
    found
}

/// The numbers and names of `pub enum AssetKind` in number order, and each line in it that can't be read as one.
fn kinds_of(source: &str) -> (Vec<(u32, String)>, Vec<&str>) {
    let (mut kinds, mut unread) = (Vec::new(), Vec::new());
    let lines = source.lines().skip_while(|line| *line != "pub enum AssetKind {").skip(1);
    for line in lines.take_while(|line| *line != "}").map(str::trim) {
        let kind = line.strip_suffix(',').and_then(|line| line.split_once(" = "));
        match kind.and_then(|(name, number)| Some((number.parse().ok()?, name.to_owned()))) {
            Some(kind) => kinds.push(kind),
            None if line.is_empty()
                || line.starts_with("//")
                || line.starts_with("#[") && line.ends_with(']') => {}
            None => unread.push(line),
        }
    }
    kinds.sort();
    (kinds, unread)
}

/// Git, reading `root`'s repository whatever hook or alias this runs under, with no replaced object standing in
/// for another.
struct Git<'a> {
    root: &'a Path,
}

impl Git<'_> {
    fn output(&self, args: &[&str], input: &[u8]) -> anyhow::Result<Output> {
        let mut command = Command::new("git");
        for (key, _) in env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                command.env_remove(key);
            }
        }
        let mut child = command
            .args(["--no-replace-objects", "-C"])
            .arg(self.root)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("failed to start git")?;
        let mut stdin = child.stdin.take().expect("git's input is piped");
        std::thread::scope(|scope| {
            // From its own thread: git answers as it reads, and stops reading once its output's pipe is full.
            // One that ended early leaves the write to fail, and its status says why.
            scope.spawn(move || {
                let _ = stdin.write_all(input);
            });
            child.wait_with_output().context("failed to read git's output")
        })
    }

    fn bytes(&self, args: &[&str], input: &[u8]) -> anyhow::Result<Vec<u8>> {
        let output = self.output(args, input)?;
        ensure!(
            output.status.success(),
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(output.stdout)
    }

    fn text(&self, args: &[&str]) -> anyhow::Result<String> {
        String::from_utf8(self.bytes(args, b"")?)
            .with_context(|| format!("`git {}` printed non-UTF-8 output", args.join(" ")))
    }

    /// The ID Git gives a blob of `text`.
    fn hash(&self, text: &str) -> anyhow::Result<String> {
        let id = self.bytes(&["hash-object", "--stdin"], text.as_bytes())?;
        Ok(String::from_utf8(id)?.trim().to_owned())
    }

    /// The type and ID of each object, `None` where there's none.
    fn ids(&self, specs: &[String]) -> anyhow::Result<Vec<Option<(String, String)>>> {
        let input = specs.join("\n") + "\n";
        let output =
            self.bytes(&["cat-file", "--batch-check=%(objecttype) %(objectname)"], input.as_bytes())?;
        let output = String::from_utf8(output)?;
        ensure!(
            output.lines().count() == specs.len(),
            "git answered for {} objects of {}",
            output.lines().count(),
            specs.len()
        );
        let answers = output.lines().zip(specs);
        Ok(answers
            .map(|(line, spec)| {
                let (kind, id) = line.split_once(' ').filter(|_| *line != format!("{spec} missing"))?;
                Some((kind.to_owned(), id.to_owned()))
            })
            .collect())
    }

    /// The text of each file, `None` where there's none.
    fn files(&self, specs: &[String]) -> anyhow::Result<Vec<Option<String>>> {
        let input = specs.join("\n") + "\n";
        let output = self.bytes(&["cat-file", "--batch"], input.as_bytes())?;
        let mut rest = &output[..];
        let mut files = Vec::new();
        for spec in specs {
            let end = rest.iter().position(|b| *b == b'\n').context("git's answer ends early")?;
            let header = str::from_utf8(&rest[..end])?;
            rest = &rest[end + 1..];
            if header == format!("{spec} missing") {
                files.push(None);
                continue;
            }
            let size: usize =
                header.rsplit(' ').next().unwrap_or_default().parse().context("git's answer has no size")?;
            let content = rest.get(..size).context("git's answer ends early")?;
            files.push(Some(
                String::from_utf8(content.to_vec()).with_context(|| format!("{spec} isn't text"))?,
            ));
            rest = rest.get(size + 1..).context("git's answer ends early")?;
        }
        Ok(files)
    }
}

#[cfg(test)]
#[path = "handoff/tests.rs"]
mod tests;
