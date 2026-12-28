//! Finding the assets the engine's code names (`--code`, M3 W2).
//!
//! A pack's reach sees what documents name, and not a constant in the stage. So an asset named only by
//! code, like the look-dev scene's plants, is shared for as long as no zone reaches it, and the day one
//! zone does it moves to that zone's pack: every app that doesn't mount that zone loses it, and only on
//! the device that first tries. [`pack::check_code_names`](crate::pack::check_code_names) makes that a
//! failed cook, naming the line.
//!
//! A scan rather than a list, so there's nothing to keep up: any ID-shaped string literal in `.rs` files
//! under the root counts, however it's reached (`AssetId::from_text`, a `match`). What it can't see is an
//! ID computed at run time, such as a sub-asset's. M3 S3 turns these constants into lists documents
//! name, and what's left of this goes with the last of them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;

use crate::text_tokens::{raw_string_end, string_end, trivia};

/// An asset some code names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeName {
    pub id: AssetId,
    pub path: PathBuf,
    /// From 1.
    pub line: usize,
}

/// Every asset named in the `.rs` files under `root`, in no particular order.
pub fn scan(root: &Path) -> io::Result<Vec<CodeName>> {
    let mut names = Vec::new();
    let mut directories = vec![(root.to_owned(), root.ends_with("src"))];
    while let Some((directory, in_source)) = directories.pop() {
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if entry.file_type()?.is_dir() {
                // Exclude workspace tools, the documents (the M7 kit's prototypes among them, which no app
                // links) and build/test roots, not modules of those names under a runtime source tree. Dot
                // directories may hold other checkouts.
                let outside_apps =
                    !in_source && directory == root && matches!(&*name, "docs" | "tools" | "xtask");
                let auxiliary = !in_source && matches!(&*name, "target" | "tests");
                if !name.starts_with('.') && !outside_apps && !auxiliary {
                    directories.push((path, in_source || name == "src"));
                }
            } else if name.ends_with(".rs") {
                let text = fs::read_to_string(&path)?;
                names.extend(in_text(&text).map(|(line, id)| CodeName { id, path: path.clone(), line }));
            }
        }
    }
    Ok(names)
}

/// ID-shaped literals and their opening lines. Skip full strings (including Rust raw strings)
/// and nested comments so embedded quotes and comment markers cannot change the next match.
fn in_text(text: &str) -> impl Iterator<Item = (usize, AssetId)> {
    let bytes = text.as_bytes();
    let mut names = Vec::new();
    // Ordinary and raw literals both enclose an ID's 36 ASCII bytes directly in double quotes.
    // Most files have none. Only tokenize those with a candidate to distinguish comments, escapes
    // and nested quotes, and to find the lines.
    if !text.split('"').any(|part| part.len() == 36 && part.parse::<AssetId>().is_ok()) {
        return names.into_iter();
    }
    let (mut at, mut line) = (0, 1);
    while at < bytes.len() {
        let start = at;
        match bytes[at] {
            b'/' if matches!(bytes.get(at + 1), Some(b'/' | b'*')) => at = trivia(text, at),
            // Only character literals containing a double quote could open a spurious string.
            b'\'' if bytes[at..].starts_with(b"'\"'") => at += 3,
            b'\'' if bytes[at..].starts_with(b"'\\\"'") => at += 4,
            b'"' => {
                let Some(end) = string_end(text, at) else { break };
                if let Ok(id) = text[at + 1..end - 1].parse() {
                    names.push((line, id));
                }
                at = end;
            }
            b'r' if matches!(bytes.get(at + 1), Some(b'"' | b'#')) => {
                if let Some(end) = raw_string_end(text, at) {
                    let hashes = bytes[at + 1..].iter().take_while(|&&b| b == b'#').count();
                    if let Ok(id) = text[at + 2 + hashes..end - 1 - hashes].parse() {
                        names.push((line, id));
                    }
                    at = end;
                } else {
                    at += 1; // A raw identifier such as `r#type`.
                }
            }
            _ => {
                line += usize::from(bytes[at] == b'\n');
                at += 1;
                continue;
            }
        }
        line += bytes[start..at].iter().filter(|&&byte| byte == b'\n').count();
    }
    names.into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "1ff3290e-5fa9-4f61-b891-2ca6d76b285f";
    const TWO: &str = "c6a8f3d2-5b47-4e19-8d0c-27f1b9e46a13";

    #[test]
    fn any_literal_of_an_ids_shape_counts_however_its_used() {
        let text = format!(
            "const A: AssetId = AssetId::from_text(\"{ONE}\");\n\nlet b = AssetId::from_text(match plant {{\n    Plant::Pine => \"{TWO}\",\n}});\nlet not = \"1ff3290e\";\n// \"not an id\"\n//! materials: {{\"timber\": \"{ONE}\"}},\n"
        );
        let found: Vec<(usize, String)> = in_text(&text).map(|(line, id)| (line, id.to_string())).collect();
        assert_eq!(found, [(1, ONE.to_owned()), (4, TWO.to_owned())]);
    }

    #[test]
    fn only_complete_literals_outside_comments_count() {
        let text = format!(
            r####"let quote = '"'; // "{ONE}"
/* "{TWO}" /* "{ONE}" */
   "{TWO}" */ let r#type = "{ONE}";
let example = r##" // "{TWO}" and /* "##;
let escaped = "\" // "; let q = '\"'; let raw = r#"{TWO}"#;
"####
        );
        let names: Vec<_> = in_text(&text).collect();
        assert_eq!(names, [(3, ONE.parse().unwrap()), (5, TWO.parse().unwrap())]);
    }

    #[test]
    fn a_raw_literal_alone_survives_the_candidate_scan() {
        let text = format!("// café\r\nlet id = r###\"{ONE}\"###;\r\n");
        assert_eq!(in_text(&text).collect::<Vec<_>>(), [(2, ONE.parse().unwrap())]);
        let text = format!("let s = \"\\\"{ONE}\\\"\";\r\n/* \"{TWO}\" */\r\n");
        assert_eq!(in_text(&text).count(), 0);
    }

    #[test]
    fn it_reads_runtime_code_and_leaves_out_tools_documents_and_other_checkouts() {
        let root = std::env::temp_dir().join(format!("sapphire_code_names_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let write = |relative: &str, id: &str| {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("\n\"{id}\"\n")).unwrap();
        };
        write("crates/stage/src/tools/lookdev.rs", ONE);
        write("crates/stage/src/docs/mod.rs", ONE);
        write("tools/cooker/src/main.rs", TWO);
        write("xtask/src/main.rs", TWO);
        write("docs/m7/designs/tools/zone/navigation.rs", TWO);
        write("crates/stage/tests/walk.rs", TWO);
        write(".claude/worktrees/other/crates/stage/src/lib.rs", TWO);
        write("target/debug/build/out.rs", TWO);
        write("crates/stage/src/lookdev.txt", TWO);

        let names = scan(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();
        let mut files: Vec<_> = names.iter().map(|name| name.path.strip_prefix(&root).unwrap()).collect();
        files.sort_unstable();
        assert_eq!(
            files,
            ["crates/stage/src/docs/mod.rs", "crates/stage/src/tools/lookdev.rs"].map(Path::new)
        );
        assert!(names.iter().all(|name| name.id == ONE.parse().unwrap() && name.line == 2), "{names:?}");
    }
}
