//! What a script's compiler and a script's source leave in a build (spec §5.24, M7 ED12). A shipping one runs bytecode
//! baked before it was built, so either one there is a path that shouldn't be, and `cargo xtask check-shipped`
//! ([`crate::platforms::shipped`]) refuses it, in any file of a package.
//!
//! The compiler is known by the messages it raises and its classes' names, which the exceptions it throws keep in a
//! stripped executable too. What that can't see is a compiler with all of these changed, which a Luau upgrade could
//! bring, so it's only as good as its control: `cargo xtask check-shipped target/debug/sapphire_pipeline --must-leak
//! script-compiler` fails if the cooker, which compiles every script, passes for one that can't.
//!
//! A script is a `.luau` file. A dialogue's conditions, as they were written, are part of its document and its
//! cooked form, and nothing in a shipping build compiles them, so they aren't looked for.

/// What Luau's parser, compiler and bytecode builder leave in an executable, on any platform.
pub const COMPILER: &[&str] = &[
    // The parser's and the compiler's own words.
    "Exceeded constant limit; simplify the code to compile",
    "Exceeded closure limit; simplify the code to compile",
    "attribute, but got",
    // Their classes, as Itanium's ABI and MSVC's write them.
    "4Luau12CompileError",
    "4Luau10ParseError",
    "CompileError@Luau@@",
];

/// A line this long says which file it's from.
const TELLING: usize = 40;

/// A script with no such line is looked for whole, if it's this long. A shorter one, `return {}` say, could be in
/// an executable by chance, and has no room for a hook that does anything.
const WHOLE: usize = 16;

/// What a script's `text` is known by: any long line of it, or the whole of a short one.
pub fn markers(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| line.len() >= TELLING).collect();
    if lines.is_empty() {
        Vec::from_iter(Some(text.trim()).filter(|text| text.len() >= WHOLE))
    } else {
        lines
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::workspace;

    #[test]
    fn a_short_script_is_known_whole_and_the_shortest_not_at_all() {
        assert_eq!(markers("\nreturn { names = {} }\n"), ["return { names = {} }"]);
        assert_eq!(markers("return {}\n"), [""; 0]);
        let long = "local a_name_long_enough_to_be_known_by = 1";
        assert_eq!(markers(&format!("return {{}}\n  {long}\n")), [long]);
    }

    /// `mlua-sys` is ours, changed for one version of `mlua` and Luau (third_party/mlua-sys/SOURCE.md). Any other,
    /// or crates.io's own, could bring the compiler back or run baked bytes it can't.
    #[test]
    fn the_luau_a_build_links_is_the_one_patched() {
        let lock = fs::read_to_string(workspace::root().join("Cargo.lock")).unwrap();
        let lock: toml::Table = lock.parse().unwrap();
        let mut held: Vec<(&str, &str, bool)> = lock["package"]
            .as_array()
            .unwrap()
            .iter()
            .map(|package| (package["name"].as_str().unwrap(), package["version"].as_str().unwrap(), package))
            .filter(|(name, ..)| ["luau0-src", "mlua", "mlua-sys"].contains(name))
            .map(|(name, version, package)| (name, version, package.get("source").is_some()))
            .collect();
        held.sort_unstable();
        // The last says whether it's from a registry.
        let pinned =
            [("luau0-src", "0.22.0+luau740", true), ("mlua", "0.12.2", true), ("mlua-sys", "0.13.0", false)];
        assert_eq!(held, pinned, "third_party/mlua-sys/SOURCE.md says how to take another");
    }
}
