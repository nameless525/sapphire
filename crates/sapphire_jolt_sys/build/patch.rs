//! A small strict reader of `git diff`'s output, so a build needs neither `git` nor `patch`.
//!
//! Every line a hunk keeps or removes must be exactly at the place the hunk names, or the patch is refused:
//! `patch`'s search nearby and its fuzz could put a change into the wrong function without a word. A patch
//! here changes files that exist. It can't add, remove or rename one.

use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

/// Applies every patch `patches.lock` names, in its order, to the files under `tree`, and returns the files
/// changed, as the patches name them. The lock is `shasum -a 256`'s output over the folder.
pub fn apply_locked(patches: &Path, tree: &Path) -> Result<Vec<String>, String> {
    let read = |path: &Path| fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()));
    let lock = read(&patches.join("patches.lock"))?;
    let mut locked = Vec::new();
    let mut changed = Vec::new();
    for line in lock.lines() {
        let (sha256, name) = line
            .split_once("  ")
            .ok_or_else(|| format!("patches.lock: not a checksum and a name: {line}"))?;
        let text = read(&patches.join(name))?;
        let found = hex(&Sha256::digest(text.as_bytes()));
        if found != sha256 {
            return Err(format!("{name} isn't the patch in patches.lock: its SHA-256 is {found}"));
        }
        for file in parse(&text).map_err(|error| format!("{name}: {error}"))? {
            let path = tree.join(&file.path);
            let patched = file.apply(&read(&path)?).map_err(|error| format!("{name}: {error}"))?;
            fs::write(&path, patched).map_err(|error| format!("{}: {error}", path.display()))?;
            changed.push(file.path);
        }
        locked.push(name.to_owned());
    }
    // A patch beside the lock and not in it would look applied.
    for entry in fs::read_dir(patches).map_err(|error| format!("{}: {error}", patches.display()))? {
        let name = entry.map_err(|error| error.to_string())?.file_name().to_string_lossy().into_owned();
        if name.ends_with(".patch") && !locked.contains(&name) {
            return Err(format!("{name} isn't in patches.lock"));
        }
    }
    if changed.is_empty() {
        return Err("patches.lock names no patch".to_owned());
    }
    Ok(changed)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// One file's part of a patch.
pub struct FilePatch {
    /// Relative to the tree, with forward slashes.
    pub path: String,
    hunks: Vec<Hunk>,
}

struct Hunk {
    /// The first line it reads, counted from 0.
    old_start: usize,
    /// The first line it writes, counted from 0.
    new_start: usize,
    /// Each line's mark (` `, `-` or `+`) and its text, line ending included.
    lines: Vec<(char, String)>,
}

pub fn parse(patch: &str) -> Result<Vec<FilePatch>, String> {
    let mut files: Vec<FilePatch> = Vec::new();
    let mut lines = patch.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        if line.starts_with("diff --git ") || line.starts_with("index ") {
            continue;
        }
        if let Some(old) = line.strip_prefix("--- ") {
            let new = lines.next().and_then(|line| line.strip_prefix("+++ ")).ok_or("no +++ after ---")?;
            let old = old.trim_end().strip_prefix("a/").ok_or("the old file's name has no a/")?;
            let new = new.trim_end().strip_prefix("b/").ok_or("the new file's name has no b/")?;
            if old != new || old.split('/').any(|part| part == "..") {
                return Err(format!("{old} becomes {new}"));
            }
            files.push(FilePatch { path: old.to_owned(), hunks: Vec::new() });
            continue;
        }
        let Some(ranges) = line.strip_prefix("@@ -") else {
            return Err(format!("a line outside a hunk: {}", line.trim_end()));
        };
        let file = files.last_mut().ok_or("a hunk before a file")?;
        let (ranges, _) = ranges.split_once(" @@").ok_or("a hunk's header doesn't end")?;
        let (old, new) = ranges.split_once(" +").ok_or("a hunk's header has one range")?;
        let ((old_start, old_count), (new_start, new_count)) = (range(old)?, range(new)?);
        let mut hunk = Hunk { old_start, new_start, lines: Vec::new() };
        let (mut read, mut written) = (0, 0);
        while read < old_count || written < new_count {
            let line = lines.next().ok_or("a hunk ends early")?;
            let mark = line.chars().next().ok_or("an empty line")?;
            match mark {
                ' ' => (read, written) = (read + 1, written + 1),
                '-' => read += 1,
                '+' => written += 1,
                _ => return Err(format!("a hunk's line starts with {mark:?}")),
            }
            hunk.lines.push((mark, line[1..].to_owned()));
        }
        if read != old_count || written != new_count {
            return Err("a hunk's lines aren't as many as its header says".to_owned());
        }
        file.hunks.push(hunk);
    }
    if files.is_empty() || files.iter().any(|file| file.hunks.is_empty()) {
        return Err("a patch changes something in every file it names".to_owned());
    }
    Ok(files)
}

/// `start,count` as a hunk's header has it: the first line, from 0, and how many.
fn range(text: &str) -> Result<(usize, usize), String> {
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    let number = |text: &str| text.parse::<usize>().map_err(|_| format!("not a hunk's range: {text}"));
    let (start, count) = (number(start)?, number(count)?);
    // An empty range names the line before it.
    let start = if count == 0 { start } else { start.checked_sub(1).ok_or("a hunk starts at line 0")? };
    Ok((start, count))
}

impl FilePatch {
    pub fn apply(&self, source: &str) -> Result<String, String> {
        let source: Vec<&str> = source.split_inclusive('\n').collect();
        let mut patched = String::new();
        let (mut at, mut written) = (0, 0);
        for hunk in &self.hunks {
            let before = source
                .get(at..hunk.old_start)
                .ok_or_else(|| format!("{}: a hunk starts outside the file or before the last", self.path))?;
            patched.extend(before.iter().copied());
            written += before.len();
            at = hunk.old_start;
            if written != hunk.new_start {
                return Err(format!("{}: a hunk's two starts don't agree", self.path));
            }
            for (mark, text) in &hunk.lines {
                if *mark != '+' {
                    if source.get(at) != Some(&text.as_str()) {
                        let found = source.get(at).map_or("the file's end", |line| line.trim_end());
                        return Err(format!(
                            "{}:{}: the patch expects `{}`, and the file has `{found}`",
                            self.path,
                            at + 1,
                            text.trim_end()
                        ));
                    }
                    at += 1;
                }
                if *mark != '-' {
                    patched.push_str(text);
                    written += 1;
                }
            }
        }
        patched.extend(source[at..].iter().copied());
        Ok(patched)
    }
}
