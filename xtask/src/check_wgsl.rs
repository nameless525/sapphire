//! `cargo xtask check-wgsl` and `check-wgsl-const`: M7's rules for the renderer's shaders (package L0).
//!
//! The rules and their controls are `sapphire_render`'s tests (`src/shaders/rules.rs`), which read each program as
//! the renderer puts it together. These commands run those alone and print what they say. CI's Test job runs them
//! with the crate's other tests, so it has no step for these.

use std::process::{Command, Stdio};

use anyhow::{Context as _, ensure};

use crate::workspace;

/// `check-wgsl`'s tests: W-01 to W-06.
pub const RULES: &str = "shaders::rules::w_rules::";
/// `check-wgsl-const`'s: no `fma` folded in half precision.
pub const CONST: &str = "shaders::rules::const_rules::";

pub fn run(tests: &str) -> anyhow::Result<()> {
    let mut cargo = workspace::cargo("test");
    if !workspace::locked() {
        cargo.arg("--locked");
    }
    cargo.args(["--package", "sapphire_render", "--lib", "--", tests]);
    let (passed, out) = tested(&mut cargo)?;
    eprint!("{out}");
    ensure!(passed, "the renderer's shaders break a rule, or a rule misjudged a control (above)");
    // libtest is content with a filter that names nothing.
    ensure!(ran(&out) > 0, "no test is named `{tests}`: nothing was checked");
    Ok(())
}

fn tested(cargo: &mut Command) -> anyhow::Result<(bool, String)> {
    let output = cargo.stderr(Stdio::inherit()).output().context("running the renderer's tests")?;
    Ok((output.status.success(), String::from_utf8_lossy(&output.stdout).into_owned()))
}

/// How many tests libtest says passed.
fn ran(out: &str) -> u32 {
    let results = out.lines().filter_map(|line| line.strip_prefix("test result: ok. "));
    results.filter_map(|line| line.split(' ').next()?.parse::<u32>().ok()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_that_names_nothing_ran_nothing() {
        let result = |passed: u32| {
            format!("\nrunning {passed} tests\n\ntest result: ok. {passed} passed; 0 failed; 0 ignored\n")
        };
        assert_eq!(ran(&result(7)), 7);
        assert_eq!(ran(&result(0)), 0);
        assert_eq!(ran("error: could not compile"), 0);
    }
}
