//! `[types]`: the types that one crate defines and no other may.
//!
//! A solver that needs a body's segments can number them itself in a minute, and nothing would say so until two
//! numberings differ. The layers can't: a second copy is no dependency at all.
//!
//! It reads lines and not Rust, so it can't see a type declared on the line of the macro call it's in, or a copy
//! that goes by another name.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Context as _;

use super::{Config, Metadata, Violation};

/// Reads every source file of every local crate for the types `[types]` gives a home.
pub(super) fn check_files(config: &Config, metadata: &Metadata) -> anyhow::Result<Vec<Violation>> {
    let mut found = BTreeSet::new();
    for package in metadata.packages.iter().filter(|package| package.is_local()) {
        let folder = package.manifest_path.parent().context("a manifest is in a folder")?;
        for part in ["src", "tests", "benches", "examples"] {
            read_folder(&folder.join(part), &mut |text| {
                found.extend(
                    defined(text)
                        .filter(|name| config.types.contains_key(*name))
                        .map(|name| (name.to_owned(), package.name.clone())),
                );
            })?;
        }
    }
    Ok(check(config, &found))
}

/// Gives `read` every `.rs` file under `folder`, which need not be there.
fn read_folder(folder: &Path, read: &mut impl FnMut(&str)) -> anyhow::Result<()> {
    if !folder.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(folder).with_context(|| format!("reading {}", folder.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            read_folder(&path, read)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let text = std::fs::read_to_string(&path);
            read(&text.with_context(|| format!("reading {}", path.display()))?);
        }
    }
    Ok(())
}

/// What `[types]` says against `found`: each type it lists, with each crate that defines one of that name.
fn check(config: &Config, found: &BTreeSet<(String, String)>) -> Vec<Violation> {
    let mut violations = Vec::new();
    for (name, home) in &config.types {
        let (name, home) = (name.clone(), home.clone());
        if !found.contains(&(name.clone(), home.clone())) {
            violations.push(Violation::TypeGone { name, home });
        }
    }
    for (name, krate) in found {
        if let Some(home) = config.types.get(name).filter(|home| *home != krate) {
            let (name, krate, home) = (name.clone(), krate.clone(), home.clone());
            violations.push(Violation::TypeElsewhere { name, krate, home });
        }
    }
    violations
}

/// The names of the types that `text` defines, one a line as `cargo fmt` leaves them, in a macro's call or out, and
/// those it gives to others: `use hands::Finger as HandId;`.
fn defined(text: &str) -> impl Iterator<Item = &str> {
    text.lines().flat_map(|line| {
        let code = line.split_once("//").map_or(line, |(code, _)| code);
        declared(code).into_iter().chain(renamed(code))
    })
}

/// The type that the line `code` declares.
fn declared(code: &str) -> Option<&str> {
    let mut words = code.split_whitespace();
    let mut word = words.next()?;
    if word.starts_with("pub") {
        // `pub(in a::b)` is two words.
        word = words.find(|word| !word.ends_with(')'))?;
    }
    if !["struct", "enum", "union", "type"].contains(&word) {
        return None;
    }
    words.next().and_then(name)
}

/// Every name after an `as` in `code`. A `use` gives it to something else, on one line or in a group of many. What
/// else follows an `as` is a cast's number or a trait, and `[types]` lists neither.
fn renamed(code: &str) -> impl Iterator<Item = &str> {
    code.split_whitespace()
        .zip(code.split_whitespace().skip(1))
        .filter_map(|(word, next)| if word == "as" { name(next) } else { None })
}

/// The name that `word` starts with.
fn name(word: &str) -> Option<&str> {
    word.split(|c: char| !c.is_alphanumeric() && c != '_').next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_is_found_however_it_is_defined() {
        let text = "
pub struct HandId(u8);
    pub(crate) enum Limit<T> {
pub(in a::b) type Alias = u8;
struct Plain;
union Either {
/// struct Said
// struct Commented;
use a::Used;
let structure = Made { a };
impl HandId {
fn of(id: HandId) {}
";
        let names: Vec<_> = defined(text).collect();
        assert_eq!(names, ["HandId", "Limit", "Alias", "Plain", "Either"]);
    }

    /// A type under a name that isn't its own is one more of that name.
    #[test]
    fn a_name_given_by_a_use_is_found() {
        let text = "
use hands::Finger as HandId;
pub use hands::{Palm as PalmId, Wrist};
use hands::{
    // Known as SaidId.
    nails::Nail as NailId,
    HandId as Hand,
};
fn of(id: &HandId) -> u8 { <HandId as Numbered>::number(id) as u8 }
";
        let names: Vec<_> = defined(text).collect();
        assert_eq!(names, ["HandId", "PalmId", "NailId", "Hand", "Numbered", "u8"]);
    }

    #[test]
    fn a_second_definition_is_refused_and_so_is_a_home_without_one() {
        let text = "[crates]\n[solvers]\ncrates = []\nforbidden = []\n[types]\nAnchorId = \"body\"\nSegmentId = \"body\"\n";
        let config = Config::parse(text).unwrap();
        let found = |pairs: &[(&str, &str)]| {
            pairs.iter().map(|&(name, krate)| (name.to_owned(), krate.to_owned())).collect::<BTreeSet<_>>()
        };
        assert_eq!(check(&config, &found(&[("AnchorId", "body"), ("SegmentId", "body")])), []);
        let two =
            check(&config, &found(&[("AnchorId", "body"), ("SegmentId", "body"), ("SegmentId", "hands")]));
        let [elsewhere] = &two[..] else { panic!("{two:?}") };
        assert!(elsewhere.to_string().contains("`hands` defines a `SegmentId` of its own"), "{elsewhere}");
        let moved = check(&config, &found(&[("AnchorId", "body")]));
        let [gone] = &moved[..] else { panic!("{moved:?}") };
        assert!(gone.to_string().contains("which doesn't define it"), "{gone}");
    }

    #[test]
    fn the_shipped_types_have_one_home() {
        let config = Config::parse(include_str!("../../layers.toml")).unwrap();
        assert_eq!(config.types.get("SegmentId").map(String::as_str), Some("sapphire_body"));
        assert_eq!(check_files(&config, &crate::layers::metadata().unwrap()).unwrap(), []);
    }
}
