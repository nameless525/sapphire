//! `cargo xtask check-script-free <executable>`: that a shipping executable holds no Luau compiler and no
//! script's source (spec §5.24, M7 ED12). It runs bytecode baked before it was built, so either one there is a
//! path that shouldn't be.
//!
//! [`leftovers`] reads the file's bytes for what the compiler can't be linked without: the messages it raises
//! and its classes' names, which the exceptions it throws keep in a stripped executable too. Only an
//! executable's first bytes are read as a format, to refuse anything else: in a package the same bytes are
//! compressed, and would pass. What it can't see is a compiler with all of these changed,
//! which a Luau upgrade could bring: so the check is only as good as its control, a build with a compiler,
//! which `--control` holds it to. `cargo xtask check-script-free --control target/debug/sapphire_pipeline`
//! fails if the cooker, which compiles every script, passes for one that can't.
//!
//! A script is a `.luau` file. A dialogue's conditions, as they were written, are part of its document and its
//! cooked form, and nothing in a shipping build compiles them, so they aren't looked for.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context as _, ensure};

use crate::{baked, workspace};

/// What Luau's parser, compiler and bytecode builder leave in an executable, on any platform.
const COMPILER: [&str; 6] = [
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

/// What `executable`'s bytes hold of Luau's compiler and of `sources`, each a name and its text: a line for
/// each thing found, none for an executable that can only run what was compiled before it.
pub fn leftovers(executable: &[u8], sources: &BTreeMap<String, String>) -> Vec<String> {
    let holds = |text: &str| find(executable, text.as_bytes());
    let compiler = COMPILER.iter().filter(|&&marker| holds(marker));
    let mut found: Vec<String> = compiler.map(|marker| format!("Luau's compiler: {marker:?}")).collect();
    for (name, text) in sources {
        if let Some(marker) = markers(text).into_iter().find(|marker| holds(marker)) {
            found.push(format!("{name}'s source: {marker:?}"));
        }
    }
    found
}

/// What a script's `text` is known by: any long line of it, or the whole of a short one.
fn markers(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| line.len() >= TELLING).collect();
    if lines.is_empty() {
        Vec::from_iter(Some(text.trim()).filter(|text| text.len() >= WHOLE))
    } else {
        lines
    }
}

/// Fails unless `bytes` start as a Mach-O, ELF or PE file does.
fn check_format(shown: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let known = match word(0) {
        // 64-bit Mach-O.
        Some(0xfeed_facf) => true,
        // Mach-O for several architectures, whose header is big-endian: a Java class starts with the same four
        // bytes, then its version, 45 or more, where this has how many architectures.
        Some(0xbeba_feca | 0xbfba_feca) => word(4).is_some_and(|count| (1..45).contains(&count.swap_bytes())),
        Some(magic) if magic.to_le_bytes() == *b"\x7fELF" => true,
        // PE: `MZ`, and at 0x3c where its own header is.
        Some(magic) if magic.to_le_bytes().starts_with(b"MZ") => {
            word(0x3c).and_then(|at| word(at as usize)).is_some_and(|magic| magic.to_le_bytes() == *b"PE\0\0")
        }
        _ => false,
    };
    ensure!(
        known,
        "{shown} isn't an executable (Mach-O, ELF or PE), so nothing found in it would mean nothing: unpack a \
         package and check what's inside"
    );
    Ok(())
}

/// Whether `haystack` holds `needle`, by the first byte it could end at.
fn find(haystack: &[u8], needle: &[u8]) -> bool {
    let Some((&last, before)) = needle.split_last() else { return true };
    let mut shift = [needle.len(); 256];
    for (at, &byte) in before.iter().enumerate() {
        shift[usize::from(byte)] = before.len() - at;
    }
    let mut end = before.len();
    while let Some(&byte) = haystack.get(end) {
        if byte == last && haystack[end - before.len()..end] == *before {
            return true;
        }
        end += shift[usize::from(byte)];
    }
    false
}

/// Fails if `executable`, the bytes of the one `shown` names, holds a compiler or a script's source.
pub fn check(shown: &str, executable: &[u8]) -> anyhow::Result<()> {
    check_format(shown, executable)?;
    let found = leftovers(executable, &baked::sources(&workspace::root())?);
    ensure!(found.is_empty(), "{shown} isn't a shipping build's:\n  {}", found.join("\n  "));
    Ok(())
}

/// [`check`]s the executable, or, for a `control`, fails if it holds no compiler.
pub fn run(executable: &Path, control: bool) -> anyhow::Result<()> {
    let bytes = fs::read(executable).with_context(|| format!("reading {}", executable.display()))?;
    let shown = executable.display();
    if control {
        check_format(&shown.to_string(), &bytes)?;
        let found = leftovers(&bytes, &baked::sources(&workspace::root())?);
        let compiler = found.iter().filter(|line| line.starts_with("Luau's compiler")).count();
        ensure!(
            compiler > 0,
            "{shown} compiles scripts, and the check finds no compiler in it: its markers are stale"
        );
        eprintln!("{shown} is refused, as it should be:\n  {}", found.join("\n  "));
        return Ok(());
    }
    check(&shown.to_string(), &bytes)?;
    eprintln!("{shown} holds no Luau compiler and no script's source");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compiler_or_a_source_anywhere_in_a_file_is_found() {
        let sources = baked::sources(&workspace::root()).unwrap();
        assert!(sources.iter().any(|(name, _)| name.starts_with("content/")), "{sources:?}");
        assert!(sources.iter().any(|(name, _)| name.ends_with("prelude.luau")));
        let clean: Vec<u8> = (0..20_000u32).map(|index| (index * 7 % 251) as u8).collect();
        assert_eq!(leftovers(&clean, &sources), [""; 0]);

        for at in [0, 9_999, clean.len()] {
            let with = |held: &str| {
                let mut file = clean.clone();
                file.splice(at..at, held.bytes());
                leftovers(&file, &sources)
            };
            for marker in COMPILER {
                assert_eq!(with(marker).len(), 1, "{marker} at {at}");
            }
            for (name, text) in &sources {
                assert!(with(text).iter().any(|found| found.starts_with(name.as_str())), "{name} at {at}");
            }
        }
    }

    #[test]
    fn a_short_script_is_known_whole_and_the_shortest_not_at_all() {
        assert_eq!(markers("\nreturn { names = {} }\n"), ["return { names = {} }"]);
        assert_eq!(markers("return {}\n"), [""; 0]);
        let long = "local a_name_long_enough_to_be_known_by = 1";
        assert_eq!(markers(&format!("return {{}}\n  {long}\n")), [long]);

        let sources = |text: &str| BTreeMap::from([("content/a.luau".to_owned(), text.to_owned())]);
        let file = b"\0\0return { names = {} }\0return {}\0";
        assert_eq!(leftovers(file, &sources("return { names = {} }\n")).len(), 1);
        assert_eq!(leftovers(file, &sources("return { names = { 'a' } }\n")), [""; 0]);
        assert_eq!(leftovers(file, &sources("return {}\n")), [""; 0]);
    }

    /// A package's files are compressed, so a compiler in one wouldn't show: it's refused, not passed.
    #[test]
    fn only_an_executable_is_checked() {
        let mut pe = b"MZ".to_vec();
        pe.resize(0x3c, 0);
        pe.extend(0x48_u32.to_le_bytes());
        pe.resize(0x48, 0);
        pe.extend(b"PE\0\0");
        for executable in
            [&b"\xcf\xfa\xed\xfe\x0c\0\0\x01"[..], b"\xca\xfe\xba\xbe\0\0\0\x02", b"\x7fELF\x02\x01", &pe]
        {
            check("a game", executable).unwrap();
        }
        for other in [
            &b"PK\x03\x04\x14\0\0\0"[..],
            b"\xca\xfe\xba\xbe\0\0\0\x41",
            b"!<arch>\n",
            b"MZ",
            &pe[..0x48],
            b"",
        ] {
            let refused = check("p.aab", other).unwrap_err().to_string();
            assert!(refused.contains("p.aab isn't an executable"), "{refused}");
        }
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

    #[test]
    fn a_needle_is_found_wherever_it_starts_and_not_in_part() {
        assert!(find(b"abababc", b"ababc") && find(b"xa", b"a") && find(b"ax", b"a") && find(b"", b""));
        assert!(!find(b"ababab", b"ababc") && !find(b"abab", b"ababc") && !find(b"", b"a"));
    }
}
