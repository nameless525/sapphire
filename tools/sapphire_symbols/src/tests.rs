//! Each test links a small program the way `cargo xtask package` links the game on the host it runs on:
//! Mach-O with a dSYM on macOS, ELF with a build ID and a stripped copy on Linux, PE with a PDB on Windows.
//! CI's test job runs them on all three, so each format is read from a real linker's output.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;

/// What a link left: the binary a package ships, and its symbols.
pub(crate) struct Linked {
    pub(crate) shipped: PathBuf,
    pub(crate) symbols: PathBuf,
}

/// A directory of its own for a test, emptied first.
pub(crate) fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sapphire_symbols-{}-{test}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(command: &mut Command) {
    let output = command.output().unwrap_or_else(|e| panic!("{command:?} didn't start: {e}"));
    assert!(output.status.success(), "{command:?} failed: {}", String::from_utf8_lossy(&output.stderr));
}

/// Links `source` as `name` in `dir`, as a shipping package does on this host, stripped unless `strip`
/// is false.
pub(crate) fn link(dir: &Path, name: &str, source: &str, strip: bool) -> Linked {
    link_with(dir, name, source, strip, &["debuginfo=2"])
}

/// [`link`], with rustc's `-C` given each of `codegen`.
pub(crate) fn link_with(dir: &Path, name: &str, source: &str, strip: bool, codegen: &[&str]) -> Linked {
    let source_path = dir.join(format!("{name}.rs"));
    fs::create_dir_all(dir).unwrap();
    fs::write(&source_path, source).unwrap();
    let mut rustc = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    rustc.arg(&source_path).args(["--edition", "2024"]);
    rustc.args(codegen.iter().flat_map(|option| ["-C", option]));
    rustc.args(["--crate-name", name]);
    // The workspace's cargo `[env]` sets it for every process cargo runs, tests too.
    rustc.env_remove("IPHONEOS_DEPLOYMENT_TARGET");
    match std::env::consts::OS {
        "macos" => {
            rustc.args(["-C", "split-debuginfo=packed"]);
            if strip {
                rustc.args(["-C", "strip=symbols"]);
            }
            run(rustc.arg("-o").arg(dir.join(name)));
            Linked { shipped: dir.join(name), symbols: dir.join(format!("{name}.dSYM")) }
        }
        "windows" => {
            run(rustc.arg("--out-dir").arg(dir));
            Linked { shipped: dir.join(format!("{name}.exe")), symbols: dir.join(format!("{name}.pdb")) }
        }
        _ => {
            let symbols = dir.join("symbols").join(name);
            fs::create_dir_all(symbols.parent().unwrap()).unwrap();
            rustc.args(["-C", "split-debuginfo=off", "-C", "link-arg=-Wl,--build-id=sha1"]);
            run(rustc.arg("-o").arg(&symbols));
            let shipped = dir.join(name);
            fs::copy(&symbols, &shipped).unwrap();
            if strip {
                run(Command::new("strip").arg("--strip-all").arg(&shipped));
            }
            Linked { shipped, symbols }
        }
    }
}

const HELLO: &str = "fn main() { println!(\"{}\", std::env::args().count()); }\n";
const OTHER: &str = "fn main() { println!(\"{:?}\", std::env::args().collect::<Vec<_>>()); }\n";

#[test]
fn dsym_selection_ignores_finder_metadata_but_refuses_two_images() {
    let root = scratch("finder");
    let dwarf = root.join("Contents/Resources/DWARF");
    fs::create_dir_all(&dwarf).unwrap();
    fs::write(dwarf.join(".DS_Store"), "").unwrap();
    assert!(dsym_dwarf(&root).is_err());
    fs::write(dwarf.join("game"), "image").unwrap();
    assert_eq!(dsym_dwarf(&root).unwrap(), dwarf.join("game"));
    fs::write(dwarf.join("other"), "image").unwrap();
    assert!(dsym_dwarf(&root).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ids_print_and_file_as_breakpad_does() {
    let raw: [u8; 16] = std::array::from_fn(|index| index as u8);
    assert_eq!(DebugId::from_le_guid(raw, 0).to_string(), "030201000504070608090A0B0C0D0E0F0");
    assert_eq!(DebugId::from_le_guid(raw, 0x1a).to_string(), "030201000504070608090A0B0C0D0E0F1A");
    assert_eq!(DebugId { guid: raw, age: 0 }.to_string(), "000102030405060708090A0B0C0D0E0F0");

    let mut module = Module {
        format: Format::Pe,
        arch: "x86_64",
        debug_file: "game_app.pdb".into(),
        debug_id: DebugId { guid: raw, age: 2 },
        code_id: String::new(),
    };
    assert_eq!(module.store_path(), Path::new("game_app.pdb/000102030405060708090A0B0C0D0E0F2/game_app.sym"));
    for ext in ["PDB", "PdB", "pdb"] {
        module.debug_file = format!("game_app.{ext}");
        module.debug_id.age = 0x1a;
        let expected = format!("game_app.{ext}/000102030405060708090A0B0C0D0E0F1a/game_app.sym");
        assert_eq!(module.store_path(), Path::new(&expected));
    }
    module.debug_id.age = 2;
    module.debug_file = "libgame_app.so".into();
    assert_eq!(
        module.store_path(),
        Path::new("libgame_app.so/000102030405060708090A0B0C0D0E0F2/libgame_app.so.sym")
    );
}

#[test]
fn a_shipping_link_checks_out() {
    let dir = scratch("link");
    let linked = link(&dir, "hello", HELLO, true);
    let module = check(&linked.shipped, &linked.symbols).unwrap();
    let format = match std::env::consts::OS {
        "macos" => Format::MachO,
        "windows" => Format::Pe,
        _ => Format::Elf,
    };
    assert_eq!(module.format, format);
    let expected_file = if format == Format::Pe { "hello.pdb" } else { "hello" };
    assert_eq!(module.debug_file, expected_file);
    assert_eq!(module.arch, if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" });
    assert_ne!(module.debug_id.guid, [0; 16]);
    match format {
        // Mach-O's and ELF's age is always 0; the ELF code ID is the whole 20-byte SHA-1 build ID.
        Format::MachO => assert_eq!(module.code_id, module.debug_id.to_string()[..32]),
        Format::Elf => {
            assert_eq!(module.debug_id.age, 0);
            assert_eq!(module.code_id.len(), 40);
        }
        Format::Pe => assert!(module.debug_id.age >= 1, "{}", module.debug_id),
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn symbols_from_another_link_are_refused() {
    let dir = scratch("another");
    let hello = link(&dir.join("hello"), "hello", HELLO, true);
    let other = link(&dir.join("other"), "hello", OTHER, true);
    let error = check(&hello.shipped, &other.symbols).unwrap_err();
    assert!(format!("{error:#}").contains("the symbols come from another link"), "{error:#}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unstripped_binary_is_refused() {
    if std::env::consts::OS == "windows" {
        // MSVC's linker writes debug information only to the PDB: there's nothing to strip.
        return;
    }
    let dir = scratch("unstripped");
    let linked = link(&dir, "hello", HELLO, false);
    let error = check(&linked.shipped, &linked.symbols).unwrap_err();
    assert!(format!("{error:#}").contains("isn't stripped"), "{error:#}");
    fs::remove_dir_all(dir).unwrap();
}

/// A function nothing was inlined into, linked with line tables only (the dev profile's, which the crash
/// test reads): LLVM gives it no DWARF entry outside Apple platforms, so on Linux it's read from the symbol
/// table, and still names its line.
#[test]
fn a_leaf_with_line_tables_only_names_its_line() {
    const LEAF: &str = "#[inline(never)]\nfn leaf(n: usize) -> usize {\n    n.wrapping_mul(31) ^ (n >> 3)\n}\n\n\
                        fn main() { println!(\"{}\", leaf(std::env::args().count())); }\n";
    let dir = scratch("leaf");
    let linked = link_with(&dir, "leaf", LEAF, true, &["debuginfo=line-tables-only"]);
    let module = check(&linked.shipped, &linked.symbols).unwrap();
    let mut out = Vec::new();
    sym::write(&module, &linked.symbols, &mut out).unwrap();
    let sym = String::from_utf8(out).unwrap();
    let mut records =
        sym.lines().skip_while(|line| !(line.starts_with("FUNC ") && line.ends_with(" leaf::leaf")));
    assert!(records.next().is_some(), "no FUNC for leaf::leaf");
    let lines: Vec<u64> = records
        .take_while(|record| !record.starts_with("FUNC ") && !record.starts_with("PUBLIC "))
        .filter(|record| !record.starts_with("INLINE "))
        .filter_map(|record| record.split(' ').nth(2)?.parse().ok())
        .collect();
    assert!(lines.contains(&3), "leaf::leaf's lines are {lines:?}");
    fs::remove_dir_all(dir).unwrap();
}

/// A call the compiler inlined is written with its own name and file and the line it was made from, whichever format
/// held it: a crash there, or a rounding, is the callee's.
#[test]
fn an_inlined_call_is_written_on_every_system() {
    const INLINED: &str = "mod inner {
    #[inline(always)]
    pub fn mix(x: f32) -> f32 {
        x.sqrt() * 3.0
    }
}
#[inline(never)]
fn outer(x: f32) -> f32 {
    inner::mix(x) - 1.0
}
fn main() {
    println!(\"{}\", outer(std::env::args().count() as f32));
}
";
    let dir = scratch("inline-records");
    let linked = link_with(&dir, "inlined", INLINED, true, &["opt-level=3", "debuginfo=limited"]);
    let module = check(&linked.shipped, &linked.symbols).unwrap();
    let mut out = Vec::new();
    sym::write(&module, &linked.symbols, &mut out).unwrap();
    let sym = String::from_utf8(out).unwrap();
    let field = |line: &str, at: usize| line.split(' ').nth(at).unwrap().to_owned();
    let origin = sym.lines().find(|line| line.starts_with("INLINE_ORIGIN ") && line.ends_with("inner::mix"));
    let origin = field(origin.unwrap_or_else(|| panic!("no inner::mix in:\n{sym}")), 1);
    let mut outer = sym.lines().skip_while(|line| !(line.starts_with("FUNC ") && line.ends_with("::outer")));
    let inline = outer
        .find(|line| line.starts_with("INLINE ") && field(line, 4) == origin)
        .expect("it's inlined into `outer`");
    assert_eq!((field(inline, 1), field(inline, 2)), ("0".into(), "9".into()), "{inline}");
    let file = format!("FILE {} ", field(inline, 3));
    let file = sym.lines().find(|line| line.starts_with(&file)).unwrap();
    assert!(file.ends_with("inlined.rs"), "{file}");
    // Its own line, where its code is.
    let lines = outer.take_while(|line| !line.starts_with("FUNC ") && !line.starts_with("PUBLIC "));
    assert!(lines.filter(|line| !line.starts_with("INLINE ")).any(|line| field(line, 2) == "4"), "{sym}");
    fs::remove_dir_all(&dir).unwrap();
}

pub(crate) fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// The `.sym` of `tests/fixtures/inlined.exe` by `pdb`, from its first function on, and what was left out of it.
fn inlined_sym(pdb: &Path) -> (String, Option<String>) {
    let module = check(&fixture("inlined.exe"), pdb).unwrap();
    let mut out = Vec::new();
    let unread = sym::write(&module, pdb, &mut out).unwrap();
    let sym = String::from_utf8(out).unwrap();
    (sym[sym.find("FUNC ").unwrap()..].to_owned(), unread)
}

/// Windows' own case, read on every system. A call inside another is one deeper and names the line it was made from
/// there, the next one beside them isn't inside either, and one that left no code (`fence`) claims nobody's.
#[test]
fn a_pdbs_inlined_calls_nest_and_take_only_their_own_code() {
    let (sym, unread) = inlined_sym(&fixture("inlined.pdb"));
    // `mix` at line 29, `root` in it at line 19, `last` at line 30.
    let expected = "FUNC 1000 2d 0 outer
INLINE 0 29 0 0 1000 14
INLINE 1 19 0 1 1000 c
INLINE 0 30 0 2 101c 8
1000 c 11 0
100c 8 21 0
1014 8 29 0
101c 8 25 0
1024 9 32 0
FUNC 1030 d 0 start
1030 d 38 0
";
    assert_eq!((sym.as_str(), unread), (expected, None));
}

/// A PDB needn't say that assembly's names are functions, and they're written all the same, or its code would go under
/// the name before it. Those in sections of data aren't, and where two names are one address, the one that's said to be
/// a function is kept.
#[test]
fn a_pdbs_assembly_has_its_own_names() {
    let pdb = fixture("publics.pdb");
    let module = check(&fixture("publics.exe"), &pdb).unwrap();
    let mut out = Vec::new();
    sym::write(&module, &pdb, &mut out).unwrap();
    let sym = String::from_utf8(out).unwrap();
    let publics: Vec<&str> = sym.lines().filter(|line| line.starts_with("PUBLIC ")).collect();
    assert_eq!(publics, ["PUBLIC 1000 0 by_hand", "PUBLIC 1010 0 typed"]);
}

/// `tests/fixtures/inlined.pdb` in `dir` with `from`, which it holds once, made `to`.
pub(crate) fn damaged_pdb(dir: &Path, from: &[u8], to: &[u8]) -> PathBuf {
    let mut bytes = fs::read(fixture("inlined.pdb")).unwrap();
    let found: Vec<usize> =
        bytes.windows(from.len()).enumerate().filter(|(_, held)| *held == from).map(|(at, _)| at).collect();
    let [at] = found[..] else { panic!("{from:x?} is at {found:x?}") };
    bytes[at..at + to.len()].copy_from_slice(to);
    let path = dir.join("inlined.pdb");
    fs::write(&path, bytes).unwrap();
    path
}

/// `root`'s lines, as `inlined.pdb` writes them, with an operation there's none of.
pub(crate) const BAD_ANNOTATION: (&[u8], &[u8]) = (&[0x0b, 0x20, 0x04, 0x0c], &[0x7f]);

/// One function's inlined calls that can't be read cost a crash's report those alone, and it says so.
#[test]
fn an_inlined_call_that_cant_be_read_costs_its_function_alone() {
    let dir = scratch("damaged-pdb");
    // The first of `mix`'s lines, in a file there's none of.
    let bad_file: (&[u8], &[u8]) = (&[0x0b, 0x20, 0x0b, 0x2c, 0x0b, 0x20, 0x04, 0x08], &[0x05, 0x7f]);
    for (from, to) in [BAD_ANNOTATION, bad_file] {
        let (sym, unread) = inlined_sym(&damaged_pdb(&dir, from, to));
        let expected = "FUNC 1000 2d 0 outer
1000 14 29 0
1014 8 29 0
101c 8 30 0
1024 9 32 0
FUNC 1030 d 0 start
1030 d 38 0
";
        assert_eq!(sym, expected);
        let unread = unread.unwrap();
        let said = "functions of inlined.pdb whose inlined calls can't be read: 1, the first `outer`: ";
        assert!(unread.starts_with(said), "{unread}");
    }
    fs::remove_dir_all(dir).unwrap();
}

/// A package's whole store, as the nightly packages keep it: every module its `package.json` lists gets
/// its `.sym` where Breakpad looks, and filling it again writes nothing new.
#[test]
fn a_package_fills_its_store() {
    let dir = scratch("store");
    let linked = link(&dir, "hello", HELLO, true);
    let module = check(&linked.shipped, &linked.symbols).unwrap();
    let mut listed = module.to_json();
    let symbols = linked.symbols.strip_prefix(&dir).unwrap();
    let symbols: Vec<&str> = symbols.iter().map(|part| part.to_str().unwrap()).collect();
    listed["symbols"] = symbols.join("/").into();
    fs::write(dir.join("package.json"), serde_json::json!({ "modules": [listed] }).to_string()).unwrap();

    let packaged = store::packaged(std::slice::from_ref(&dir)).unwrap();
    let store = store::Store { root: dir.join("store") };
    let written = store.fill(&packaged).unwrap();
    assert_eq!(written, [store.root.join(module.store_path())]);
    let sym = fs::read_to_string(&written[0]).unwrap();
    let first = sym.lines().next().unwrap();
    assert!(
        first.starts_with("MODULE ")
            && first.ends_with(&format!("{} {}", module.debug_id, module.debug_file))
    );
    assert!(sym.lines().any(|line| line.starts_with("FUNC ")), "no functions in {}", written[0].display());
    let modified = fs::metadata(&written[0]).unwrap().modified().unwrap();
    assert_eq!(store.fill(&packaged).unwrap(), written);
    assert_eq!(fs::metadata(&written[0]).unwrap().modified().unwrap(), modified);
    fs::remove_dir_all(dir).unwrap();
}
