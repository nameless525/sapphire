//! `[lines]`: how long a source file is without its tests, held under a ceiling.
//!
//! The files it holds are long lists that every new feature is tempted to add to. A ceiling keeps what a
//! feature does in the feature's own module, and leaves the list its line.

use std::path::Path;

use anyhow::Context as _;

use super::{Config, Violation};

/// Ceilings come in steps of this, so that two changes in flight seldom both touch one.
const STEP: usize = 250;

/// What a ceiling leaves free on the day it's set, so that a small change doesn't run into it.
const FREE: usize = 125;

/// The lowest ceiling a file of `lines` may be given: the next step that leaves [`FREE`].
fn lowest_ceiling(lines: usize) -> usize {
    (lines + FREE).next_multiple_of(STEP)
}

/// Reads each file `[lines]` names and holds it to its ceiling.
pub(super) fn check_files(config: &Config, root: &Path) -> anyhow::Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for (file, &ceiling) in &config.lines {
        let text = std::fs::read_to_string(root.join(file)).ok();
        violations
            .extend(check(file, text.as_deref(), ceiling).with_context(|| format!("counting `{file}`"))?);
    }
    Ok(violations)
}

fn check(file: &str, text: Option<&str>, ceiling: usize) -> anyhow::Result<Option<Violation>> {
    let file = file.to_owned();
    let Some(text) = text else { return Ok(Some(Violation::LinesFileMissing { file })) };
    if !ceiling.is_multiple_of(STEP) {
        return Ok(Some(Violation::LinesOffStep { file, ceiling, step: STEP }));
    }
    let lines = without_tests(text)?;
    Ok(if lines > ceiling {
        Some(Violation::LinesOver { file, lines, ceiling })
    } else if lines + 2 * STEP <= ceiling {
        Some(Violation::LinesUnder { file, lines, ceiling, lower: lowest_ceiling(lines) })
    } else {
        None
    })
}

/// The lines of `text` outside modules that only a test build has.
///
/// It goes by the layout `cargo fmt` leaves: a module ends at the first `}` as far in as its attribute. A raw
/// string in the tests with such a line ends the count of tests early, so the file comes out longer than it
/// is, never shorter.
fn without_tests(text: &str) -> anyhow::Result<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let mut counted = 0;
    let mut at = 0;
    while let Some(line) = lines.get(at) {
        let unindented = line.trim_start();
        let module = at + lines[at..].iter().take_while(|line| before_an_item(line)).count();
        match lines.get(module) {
            Some(opening) if needs_test(code(line)) && is_module(opening) => {
                at = if code(opening).ends_with('{') {
                    let indent = &line[..line.len() - unindented.len()];
                    let closes = |line: &&str| {
                        line.strip_prefix(indent)
                            .is_some_and(|rest| rest.starts_with('}') && code(rest) == "}")
                    };
                    let body = lines[module..].iter().position(closes);
                    module
                        + body.with_context(|| format!("line {} opens a module with no end", module + 1))?
                } else {
                    module
                } + 1;
            }
            _ => {
                counted += 1;
                at += 1;
            }
        }
    }
    Ok(counted)
}

/// A line without its indent and any comment after it.
fn code(line: &str) -> &str {
    let comment = ["//", "/*"].iter().filter_map(|mark| line.find(mark)).min();
    line[..comment.unwrap_or(line.len())].trim()
}

/// Whether a line is an attribute or a doc comment, which stand between a `cfg` and its item.
fn before_an_item(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("#[") || line.starts_with("///")
}

fn is_module(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("mod ") || (line.starts_with("pub") && line.contains(" mod "))
}

/// Whether an attribute is a `cfg` that holds in test builds alone: `test`, or `all(…)` with `test` in it.
fn needs_test(attribute: &str) -> bool {
    let Some(condition) = attribute.strip_prefix("#[cfg(").and_then(|rest| rest.strip_suffix(")]")) else {
        return false;
    };
    let all = condition.strip_prefix("all(").and_then(|rest| rest.strip_suffix(')'));
    let mut depth = 0;
    all.unwrap_or(condition)
        .split(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            c == ',' && depth == 0
        })
        .any(|part| part.trim() == "test")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_only_a_test_build_has_are_not_counted() {
        let text = r#"use a::b;
#[cfg(test)]
mod in_a_file;
#[cfg(any(test, feature = "dev"))]
pub mod for_both {
    fn kept() {}
}
#[cfg(all(test, feature = "dev"))]
/// Said about it.
#[allow(dead_code)]
pub(crate) mod tests {
    mod inner {
    }
}

impl A {
    #[cfg(test)]
    fn kept() {}
}
mod outer {
    #[cfg(test)] // For the tests.
    mod tests { // Opens here.
        fn gone() {}
        } // Not the end: it's further in.
    } // mod tests
    fn kept() {}
}
#[cfg(test)]
mod last {
} /* last */
"#;
        let kept = [
            "use a::b;",
            "#[cfg(any(test, feature = \"dev\"))]",
            "pub mod for_both {",
            "    fn kept() {}",
            "}",
            "",
            "impl A {",
            "    #[cfg(test)]",
            "    fn kept() {}",
            "}",
            "mod outer {",
            "    fn kept() {}",
            "}",
        ];
        assert_eq!(without_tests(text).unwrap(), kept.len());
        assert_eq!(without_tests("").unwrap(), 0);
        assert!(without_tests("#[cfg(test)]\nmod tests {\n").is_err());
    }

    #[test]
    fn a_cfg_counts_as_a_tests_only_if_it_needs_one() {
        for yes in ["#[cfg(test)]", "#[cfg(all(test, unix))]", "#[cfg(all(any(unix, windows), test))]"] {
            assert!(needs_test(yes), "{yes}");
        }
        for no in [
            "#[cfg(any(test, unix))]",
            "#[cfg(not(test))]",
            "#[cfg(all(not(test), unix))]",
            "#[cfg(all(any(unix, test, windows), unix))]",
            "#[cfg(feature = \"test\")]",
            "#[test]",
        ] {
            assert!(!needs_test(no), "{no}");
        }
    }

    #[test]
    fn a_file_stays_under_its_ceiling_and_near_it() {
        let check = |lines: usize, ceiling| check("a.rs", Some(&"x\n".repeat(lines)), ceiling).unwrap();
        let file = || "a.rs".to_owned();
        assert_eq!(check(1000, 1000), None);
        assert_eq!(check(501, 1000), None);
        let over = check(1001, 1000).unwrap();
        assert_eq!(over, Violation::LinesOver { file: file(), lines: 1001, ceiling: 1000 });
        assert!(over.to_string().contains("1001 lines without its tests"), "{over}");
        let under = check(500, 1000).unwrap();
        assert_eq!(under, Violation::LinesUnder { file: file(), lines: 500, ceiling: 1000, lower: 750 });
        assert!(under.to_string().contains("lower it to 750"), "{under}");
        assert_eq!([625, 626, 750].map(lowest_ceiling), [750, 1000, 1000]);
        assert_eq!(
            check(900, 1001),
            Some(Violation::LinesOffStep { file: file(), ceiling: 1001, step: 250 })
        );
        let missing = super::check("a.rs", None, 250).unwrap().unwrap();
        assert_eq!(missing, Violation::LinesFileMissing { file: file() });
        assert!(missing.to_string().contains("If it moved, give its new place"), "{missing}");
    }

    #[test]
    fn the_shipped_files_are_under_theirs() {
        let config = Config::parse(include_str!("../../layers.toml")).unwrap();
        assert!(config.lines.contains_key("crates/sapphire_stage/src/scene.rs"));
        assert_eq!(check_files(&config, &crate::workspace::root()).unwrap(), []);
    }
}
