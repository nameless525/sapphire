//! That a build with no script compiler runs what the scripts say now (M7 ED12, spec §5.24).
//!
//! The replay runner and an app built without `dev` run the bytecode in `content/baked/`, whatever the sources
//! beside it say: with an edited script they'd play, record or ship the old one, and nothing in them could tell.
//! So [`check`] runs before every such build here, and holds each source, and each file of bytecode made from
//! one, to its digest in the bake's index: the bytecode loads with no scan, so a file that isn't the bake's is
//! code nobody read.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context as _, ensure};

use crate::workspace;

/// The bake's folder, which holds its list and the bytecode.
const BAKED: &str = "content/baked";
/// The list: each source's path, the BLAKE3 of the text it was compiled from, and its bytecode's file and BLAKE3.
const INDEX: &str = "content/baked/index.inc";

/// What bakes, and what holds every byte of the bake.
const BAKE: &str = "SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline --test scripts_baked";

/// Where the Luau a game runs comes from: the scripts, and the VM's prelude.
const SOURCES: [&str; 3] = ["content", "crates/sapphire_script/test_content", "crates/sapphire_script/src"];

/// Every script's source, by its path from the repository's `root`, with `/` between its parts. The editor's own
/// scripts aren't a game's.
pub fn sources(root: &Path) -> anyhow::Result<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    let mut folders = SOURCES.map(str::to_owned).to_vec();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(root.join(&folder)).with_context(|| format!("reading {folder}"))? {
            let entry = entry?;
            let path = format!("{folder}/{}", entry.file_name().to_string_lossy());
            if entry.file_type()?.is_dir() {
                folders.push(path);
            } else if path.ends_with(".luau") && !path.ends_with(".edit.luau") {
                let text = fs::read_to_string(entry.path()).with_context(|| format!("reading {path}"))?;
                found.insert(path, text);
            }
        }
    }
    Ok(found)
}

/// Fails, with the command that bakes, unless the prelude and every script are the text `content/baked/` was
/// compiled from. For a build without `dev`: one with it compiles what's changed.
pub fn check() -> anyhow::Result<()> {
    let root = workspace::root();
    let index = fs::read_to_string(root.join(INDEX)).with_context(|| format!("reading {INDEX}"))?;
    let mut stale = stale(&index, &sources(&root)?)?;
    stale.extend(changed_chunks(&index, &chunks(&root)?)?);
    ensure!(
        stale.is_empty(),
        "this build runs the bytecode in content/baked/, which isn't what was baked of these scripts:\n  {}\nBake them, and commit \
         what it writes:\n  {BAKE}\n(It also bakes the dialogues' conditions, which only that test, without the \
         variable, holds to their documents.)",
        stale.join("\n  ")
    );
    Ok(())
}

/// What `index` doesn't have as `sources` has it, a line each.
fn stale(index: &str, sources: &BTreeMap<String, String>) -> anyhow::Result<Vec<String>> {
    let mut baked = rows(index)?;
    let mut stale = Vec::new();
    for (path, text) in sources {
        match baked.remove(path.as_str()) {
            Some(digest) if blake3::hash(text.as_bytes()).to_hex().as_str() == digest => {}
            Some(_) => stale.push(format!("{path} has changed since")),
            // Only a test's script may go without: the bake's own test lists those.
            None if path.starts_with("content/") => stale.push(format!("{path} isn't baked")),
            None => {}
        }
    }
    stale.extend(baked.keys().map(|path| format!("{path} is baked and isn't there")));
    Ok(stale)
}

/// Every file of bytecode the bake's folder has, by name.
fn chunks(root: &Path) -> anyhow::Result<BTreeMap<String, Vec<u8>>> {
    let folder = root.join(BAKED);
    let mut chunks = BTreeMap::new();
    for entry in fs::read_dir(&folder).with_context(|| format!("reading {BAKED}"))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != "index.inc" {
            let bytes = fs::read(entry.path()).with_context(|| format!("reading {BAKED}/{name}"))?;
            chunks.insert(name, bytes);
        }
    }
    Ok(chunks)
}

/// Where `chunks` aren't what `index` says was baked, a line each: a script's, the prelude's or a dialogue's.
fn changed_chunks(index: &str, chunks: &BTreeMap<String, Vec<u8>>) -> anyhow::Result<Vec<String>> {
    let mut listed = BTreeMap::new();
    for line in index.lines().filter_map(|line| line.trim().strip_prefix("chunk: ")) {
        let row = line
            .strip_prefix("include_bytes!(\"")
            .and_then(|line| line.split_once("\"), // blake3 "))
            .filter(|(_, digest)| digest.len() == 64);
        let (file, digest) =
            row.with_context(|| format!("{INDEX} doesn't read as the bake writes it: {line}"))?;
        listed.insert(file, digest);
    }
    ensure!(
        !listed.is_empty() && listed.len() == index.matches("include_bytes!").count(),
        "{INDEX} doesn't read as the bake writes it: {} files",
        listed.len()
    );
    let mut changed = Vec::new();
    for (file, bytes) in chunks {
        match listed.remove(file.as_str()) {
            Some(digest) if blake3::hash(bytes).to_hex().as_str() == digest => {}
            Some(_) => changed.push(format!("{BAKED}/{file} isn't the bytes that were baked")),
            None => changed.push(format!("{BAKED}/{file} isn't in the bake's list")),
        }
    }
    changed.extend(listed.keys().map(|file| format!("{BAKED}/{file} was baked and isn't there")));
    Ok(changed)
}

/// The index's scripts and prelude, a path and a digest each. A dialogue's conditions have no path: their source
/// is made by its cook, which nothing here can run.
fn rows(index: &str) -> anyhow::Result<BTreeMap<&str, &str>> {
    let mut rows = BTreeMap::new();
    let mut path = None;
    for line in index.lines() {
        if let Some(named) = quoted(line, "path") {
            path = Some(named);
        } else if let Some(digest) = quoted(line, "source")
            && let Some(path) = path.take()
        {
            rows.insert(path, digest);
        }
    }
    ensure!(
        !rows.is_empty() && rows.len() == index.matches("path: ").count(),
        "{INDEX} doesn't read as the bake writes it: {} rows",
        rows.len()
    );
    Ok(rows)
}

/// The text of `field: "text",`, if `line` is that.
fn quoted<'a>(line: &'a str, field: &str) -> Option<&'a str> {
    line.trim().strip_prefix(field)?.strip_prefix(": \"")?.strip_suffix("\",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_committed_is_baked() {
        check().unwrap();
    }

    #[test]
    fn an_edited_a_new_and_a_lost_script_are_each_stale() {
        let root = workspace::root();
        let index = fs::read_to_string(root.join(INDEX)).unwrap();
        let sources = sources(&root).unwrap();
        let listed: Vec<String> = rows(&index).unwrap().into_keys().map(str::to_owned).collect();
        assert!(listed.iter().any(|path| path.starts_with("content/")), "{listed:?}");
        assert!(listed.iter().any(|path| path.ends_with("/prelude.luau")), "{listed:?}");
        for path in &listed {
            let mut edited = sources.clone();
            edited.get_mut(path).expect("it's there").push(' ');
            assert_eq!(stale(&index, &edited).unwrap(), [format!("{path} has changed since")]);
            edited.remove(path);
            assert_eq!(stale(&index, &edited).unwrap(), [format!("{path} is baked and isn't there")]);
        }
        let mut more = sources.clone();
        more.insert("content/combat/new/new.luau".to_owned(), "return {}".to_owned());
        assert_eq!(stale(&index, &more).unwrap(), ["content/combat/new/new.luau isn't baked"]);
    }

    /// One byte of any file changed, a file added and a file lost, each by name: a script's chunk, the prelude's and a
    /// dialogue's.
    #[test]
    fn bytecode_that_isnt_the_bakes_is_refused() {
        let root = workspace::root();
        let index = fs::read_to_string(root.join(INDEX)).unwrap();
        let held = chunks(&root).unwrap();
        for ending in ["prelude.luauc", ".conditions.luauc", "arena-scripted.luauc"] {
            assert!(held.keys().any(|name| name.ends_with(ending)), "{ending}: {:?}", held.keys());
        }
        for name in held.keys() {
            let mut edited = held.clone();
            *edited.get_mut(name).unwrap().last_mut().unwrap() ^= 1;
            let refused = [format!("content/baked/{name} isn't the bytes that were baked")];
            assert_eq!(changed_chunks(&index, &edited).unwrap(), refused);
            edited.remove(name);
            let refused = [format!("content/baked/{name} was baked and isn't there")];
            assert_eq!(changed_chunks(&index, &edited).unwrap(), refused);
        }
        let mut more = held.clone();
        more.insert("new.luauc".to_owned(), vec![1]);
        assert_eq!(
            changed_chunks(&index, &more).unwrap(),
            ["content/baked/new.luauc isn't in the bake's list"]
        );
        // A row whose digest is gone, or cut short, holds its file to nothing.
        let digest = index.split_once(" // blake3 ").unwrap().1.split_once('\n').unwrap().0;
        for broken in
            [index.replacen(&format!(" // blake3 {digest}"), "", 1), index.replacen(digest, "00", 1)]
        {
            assert!(changed_chunks(&broken, &held).is_err());
        }
        assert!(changed_chunks("", &held).is_err());
    }

    /// A list this can't read would pass every script, or none.
    #[test]
    fn an_index_of_another_shape_is_refused() {
        for index in ["", "path: \"a.luau\",\nsource: 5,\n", "path: \"a.luau\", source: \"00\",\n"] {
            assert!(rows(index).is_err(), "{index:?}");
        }
    }
}
