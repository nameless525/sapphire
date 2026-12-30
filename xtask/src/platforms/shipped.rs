//! `cargo xtask check-shipped`: what a built artifact must not hold, read from its bytes (M7 ED13, D41).
//!
//! `check-layers` holds the crates Cargo would link. This holds what was made: an executable, an `.app` or a
//! package's folder, an APK, an AAB, or the symbols of one. It opens every file, and every archive inside, and looks for
//! each [`Rule`]'s marks: strings a compiler can't drop while what they belong to still works, and names only
//! symbols keep. `package` runs it on what a store gets and on the symbols of that link, where even a function whose
//! strings were optimized away still has its name.
//!
//! Some rules hold a phone's build alone ([`PHONES`]). What was made for a phone says so itself, in its headers.
//!
//! A gate that has never refused anything proves nothing, so each mark has a crafted artifact that leaks it alone in
//! the tests here, and `--must-leak <rules>` turns the check round for a real one: it passes only if every rule
//! named refuses the artifact, which CI asks of a QA build.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context as _, bail, ensure};
use memchr::memmem;

use crate::{baked, script_free, workspace};

/// One thing that must not ship, and how it shows.
pub struct Rule {
    /// What `--must-leak` and a refusal call it.
    pub name: &'static str,
    /// What finding it means.
    pub what: &'static str,
    /// Marks in native code and in anything else that isn't Java's: text, notices, symbols.
    pub native: &'static [&'static str],
    /// Marks in Java's code (DEX and class files), which holds the names of all it calls.
    pub managed: &'static [&'static str],
}

/// The engine's own crash capture (`sapphire_crash`), which `game_app`'s `crash-capture` feature links. The operating
/// system's own reporting is none of this, and stays. `tombstone` alone is no mark: hash tables have them.
pub const CRASH_CAPTURE: &[Rule] = &[
    Rule {
        name: "crash-crates",
        what: "links the crash writer or what it's made of",
        native: &[
            "sapphire_crash",
            "sapphire::crash",
            "crash_handler",
            "crash-handler",
            "minidumper",
            "minidump_writer",
            "minidump-writer",
            "minidump_common",
            "minidump-common",
        ],
        managed: &[],
    },
    Rule {
        name: "crash-monitor",
        what: "can start itself as the crash monitor",
        native: &["--sapphire-crash-monitor", "SAPPHIRE_CRASH_MONITOR", "sapphire-crash-"],
        managed: &[],
    },
    Rule { name: "crash-option", what: "takes --crash", native: &["--crash"], managed: &["--crash"] },
    Rule {
        name: "crash-property",
        what: "reads the property that asks for a crash",
        native: &["debug.sapphire.crash"],
        managed: &["debug.sapphire.crash"],
    },
    Rule {
        name: "tombstone-importer",
        what: "copies the system's tombstones",
        native: &["tombstones.last", "tombstone.pb"],
        managed: &["tombstones.last", "tombstone.pb", "keepTombstones", "CrashCapture"],
    },
    Rule {
        name: "exit-history",
        what: "reads or marks the app's exit history",
        // Native code could call it through JNI, by the same names.
        native: EXIT_HISTORY,
        managed: EXIT_HISTORY,
    },
];

/// What no phone's app holds, in Java's code or in native code or its symbols (M7 ED14). A desktop's may: Luau's code
/// generator is planned there. Memory asked for by flag alone (`MAP_JIT`) and a system call made by number leave no name,
/// so these look for who asks. Code just made has to be told to the processor: on an Apple phone that's a call of
/// `sys_icache_invalidate`, and on Android of `__clear_cache`, which only the symbols name. Luau's generator, linked for
/// both and stripped, still has its classes' names.
const PHONES: &[Rule] = &[
    Rule {
        name: "code-generation",
        what: "makes machine code as it runs, which no phone's app may",
        native: &[
            // Luau's generator, linked and stripped: its classes, which their type information names, and its settings.
            "4Luau7CodeGen",
            "CodegenHeuristics",
            // The same as symbols write it.
            "Luau::CodeGen",
            "luau_codegen_",
            // What any generator calls, and Apple's two entitlements.
            "sys_icache_invalidate",
            "__clear_cache",
            "pthread_jit_write_",
            "com.apple.security.cs.allow-jit",
            "com.apple.security.cs.allow-unsigned-executable-memory",
        ],
        managed: &[],
    },
    Rule {
        name: "io-uring",
        what: "has io_uring, which Android's apps may not call",
        native: &["io_uring", "io-uring", "liburing"],
        managed: &["io_uring", "liburing"],
    },
    Rule {
        name: "console",
        what: "was built for a console, or with a console's SDK",
        // rustc's own console targets, and what SDL calls in Microsoft's. SDL names controllers by their makers in every
        // build, so a maker's name is no mark.
        native: &[
            "nintendo-switch",
            "nintendo-3ds",
            "sony-vita",
            "sony-psp",
            "sony-psx",
            "xgameruntime",
            "XGameRuntime",
            "XTaskQueueCreate",
        ],
        managed: &[],
    },
];

/// What compiles a script (M7 ED12): a store build runs bytecode baked before it was built.
const SCRIPTS: &[Rule] = &[Rule {
    name: "script-compiler",
    what: "has Luau's compiler",
    native: script_free::COMPILER,
    managed: &[],
}];
/// What [`Reading::look_for_scripts`] refuses: a script as it was written, by marks the scripts themselves give.
const SCRIPT_SOURCE: &str = "script-source";

fn rules() -> impl Iterator<Item = &'static Rule> {
    CRASH_CAPTURE.iter().chain(SCRIPTS).chain(PHONES)
}

const EXIT_HISTORY: &[&str] = &[
    "getHistoricalProcessExitReasons",
    "ApplicationExitInfo",
    "getTraceInputStream",
    "setProcessStateSummary",
];

/// Whether native code holds any of [`CRASH_CAPTURE`].
pub fn captures_natively(code: &[u8]) -> bool {
    CRASH_CAPTURE.iter().any(|rule| find(code, rule.native).is_some())
}

/// Whether DEX files hold any of [`CRASH_CAPTURE`].
pub fn captures_in_dex(code: &[u8]) -> bool {
    CRASH_CAPTURE.iter().any(|rule| find(code, rule.managed).is_some())
}

fn find(bytes: &[u8], marks: &[&'static str]) -> Option<&'static str> {
    marks.iter().copied().find(|mark| memmem::find(bytes, mark.as_bytes()).is_some())
}

/// What a file is, by its first bytes: an artifact's names say what its maker meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Content {
    /// Machine code or its symbols: ELF, Mach-O, PE, PDB, or a static library.
    Native,
    /// DEX or a class file.
    Managed,
    /// An APK, an AAB, a JAR, or any other ZIP.
    Archive,
    /// Compressed some other way, so what it holds can't be read here.
    Closed,
    Other,
}

impl Content {
    fn of(bytes: &[u8]) -> Self {
        const NATIVE: [&[u8]; 8] = [
            b"\x7fELF",
            b"Microsoft C/C++ MSF 7.00",
            b"!<arch>\n",
            // Mach-O: 32 and 64 bits, each byte order, and 64-bit universal.
            b"\xfe\xed\xfa\xce",
            b"\xfe\xed\xfa\xcf",
            b"\xce\xfa\xed\xfe",
            b"\xcf\xfa\xed\xfe",
            b"\xca\xfe\xba\xbf",
        ];
        if bytes.starts_with(b"PK\x03\x04") {
            return Self::Archive;
        }
        const CLOSED: [&[u8]; 5] = [
            b"\x1f\x8b",
            b"\xfd7zXZ\0",
            // Zstandard.
            b"\x28\xb5\x2f\xfd",
            b"BZh",
            b"7z\xbc\xaf\x27\x1c",
        ];
        if CLOSED.iter().any(|magic| bytes.starts_with(magic)) {
            return Self::Closed;
        }
        if bytes.starts_with(b"dex\n") {
            return Self::Managed;
        }
        // A universal Mach-O and a class file begin alike. The next word counts the one's architectures, and is
        // the other's version, 45 at the least.
        if let Some(rest) = bytes.strip_prefix(b"\xca\xfe\xba\xbe") {
            let word = rest.first_chunk().map_or(0, |word| u32::from_be_bytes(*word));
            return match word {
                0 => Self::Other,
                1..45 => Self::Native,
                _ => Self::Managed,
            };
        }
        // Windows' own header is where the word at 0x3c says. Two letters alone are no executable.
        if bytes.starts_with(b"MZ") {
            let at = bytes.get(0x3c..).and_then(|rest| rest.first_chunk()).map(|at| u32::from_le_bytes(*at));
            let header = at.and_then(|at| bytes.get(at as usize..));
            let portable = header.is_some_and(|header| header.starts_with(b"PE\0\0"));
            return if portable { Self::Native } else { Self::Other };
        }
        if NATIVE.iter().any(|magic| bytes.starts_with(magic)) { Self::Native } else { Self::Other }
    }
}

/// Whether a native file holds code to run, and not a link's symbols alone: a PDB, a dSYM, or what `objcopy
/// --only-keep-debug` leaves of a library, whose code takes no room in the file.
fn runs(bytes: &[u8]) -> bool {
    let word = |at: usize| bytes.get(at..)?.first_chunk().map(|word| u32::from_le_bytes(*word));
    let long = |at: usize| bytes.get(at..)?.first_chunk().map(|long| u64::from_le_bytes(*long));
    let half = |at: usize| bytes.get(at..)?.first_chunk().map(|half| u16::from_le_bytes(*half));
    const DSYM: u32 = 0xa;
    // 64 bits, little-endian. One that's cut short isn't known to hold none.
    if bytes.starts_with(b"\x7fELF\x02\x01") {
        const LOAD: u32 = 1;
        const EXECUTE: u32 = 1;
        let (Some(at), Some(size), Some(count)) = (long(0x20), half(0x36), half(0x38)) else { return true };
        return (0..u64::from(count)).any(|segment| {
            let at =
                usize::try_from(at.saturating_add(segment * u64::from(size))).unwrap_or(usize::MAX - 0x20);
            let (Some(kind), Some(flags), Some(held)) = (word(at), word(at + 4), long(at + 0x20)) else {
                return true;
            };
            kind == LOAD && flags & EXECUTE != 0 && held > 0
        });
    }
    if bytes.starts_with(b"\xcf\xfa\xed\xfe") {
        return word(12) != Some(DSYM);
    }
    !bytes.starts_with(b"Microsoft C/C++ MSF 7.00")
}

/// Whether native code was linked for a phone: for Android, whose NDK puts a note in all it links, or for iOS or its
/// simulator, which a Mach-O's header says.
fn is_phones(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"\x7fELF") {
        // The note's kind, 1, and its owner.
        return memmem::find(bytes, b"\x01\0\0\0Android\0").is_some();
    }
    let word = |at: usize| Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
    if bytes.starts_with(b"\xca\xfe\xba\xbe") {
        let word = |at: usize| word(at).map(|word| u32::from_be_bytes(word.to_le_bytes()) as usize);
        // Each architecture's row has where its own file is and how long that is third and fourth.
        return (0..word(4).unwrap_or(0).min(45)).any(|arch| {
            let row = 8 + arch * 20;
            let (Some(at), Some(size)) = (word(row + 8), word(row + 12)) else { return false };
            at > 0 && bytes.get(at..at.saturating_add(size)).is_some_and(is_phones)
        });
    }
    if !bytes.starts_with(b"\xcf\xfa\xed\xfe") {
        return false;
    }
    // The load commands follow a header of 32 bytes, each its kind, its size and the rest.
    const BUILD_VERSION: u32 = 0x32;
    const VERSION_MIN_IPHONEOS: u32 = 0x25;
    const MACOS: u32 = 1;
    let mut at = 32;
    for _ in 0..word(16).unwrap_or(0) {
        let (Some(kind), Some(size)) = (word(at), word(at + 4)) else { return false };
        if kind == VERSION_MIN_IPHONEOS || kind == BUILD_VERSION && word(at + 8) != Some(MACOS) {
            return true;
        }
        at += size as usize;
    }
    false
}

/// A rule's mark, and where it was.
#[derive(Debug, PartialEq, Eq)]
struct Leak {
    rule: &'static str,
    what: String,
    mark: String,
    /// The file, a `!` before each step into an archive.
    file: String,
}

/// Every script a build could hold the text of, and what each is known by ([`script_free::markers`]).
struct Scripts(Vec<(String, Vec<memmem::Finder<'static>>)>);

impl Scripts {
    fn of(sources: &BTreeMap<String, String>) -> Self {
        let finders = |text| {
            script_free::markers(text).iter().map(|mark| memmem::Finder::new(mark).into_owned()).collect()
        };
        Self(sources.iter().map(|(name, text)| (name.clone(), finders(text))).collect())
    }

    /// The checkout's.
    fn all() -> anyhow::Result<Self> {
        Ok(Self::of(&baked::sources(&workspace::root())?))
    }
}

/// What reading an artifact found.
#[derive(Debug, Default, PartialEq, Eq)]
struct Reading {
    leaks: Vec<Leak>,
    native: usize,
    managed: usize,
    /// Whether anything in it was made for a phone.
    phones: bool,
    code: Vec<Code>,
}

/// A file of machine code in an artifact.
#[derive(Debug, PartialEq, Eq)]
pub struct Code {
    /// Where it is, a `!` before each step into an archive.
    pub file: String,
    /// Of its bytes ([`hash`]).
    pub hash: u64,
}

pub fn hash(bytes: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hasher as _};
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

impl Reading {
    fn of(artifact: &Path, scripts: &Scripts) -> anyhow::Result<Self> {
        let mut reading = Self::default();
        // A link given as the artifact stands for what it names. Those inside one are left alone.
        let artifact =
            &fs::canonicalize(artifact).with_context(|| format!("failed to read {}", artifact.display()))?;
        let name = artifact
            .file_name()
            .map_or_else(|| artifact.display().to_string(), |n| n.to_string_lossy().into());
        reading.visit(artifact, &name, scripts)?;
        // One that was built, but holds none of what's looked for in, was read wrong.
        ensure!(reading.native > 0, "{} holds no native code: it isn't a built artifact", artifact.display());
        let apk = artifact.extension().is_some_and(|e| e == "apk" || e == "apks");
        ensure!(!apk || reading.managed > 0, "{} holds no DEX file", artifact.display());
        Ok(reading)
    }

    fn visit(&mut self, path: &Path, shown: &str, scripts: &Scripts) -> anyhow::Result<()> {
        let reading = || format!("failed to read {}", path.display());
        let kind = fs::symlink_metadata(path).with_context(reading)?.file_type();
        let base = shown.rsplit(['/', '!']).next().unwrap_or(shown).to_lowercase();
        if kind.is_dir() {
            let mut entries: Vec<_> =
                fs::read_dir(path).and_then(Iterator::collect::<Result<_, _>>).with_context(reading)?;
            entries.sort_by_key(fs::DirEntry::file_name);
            for entry in entries {
                self.visit(
                    &entry.path(),
                    &format!("{shown}/{}", entry.file_name().to_string_lossy()),
                    scripts,
                )?;
            }
            return Ok(());
        }
        // A link's target is read where it is, if the artifact holds it.
        if !kind.is_file() {
            return Ok(());
        }
        let bytes = fs::read(path).with_context(reading)?;
        match Content::of(&bytes) {
            Content::Archive => {
                drop(bytes);
                let unpacked = Unpacked::new(path)?;
                let before = self.managed;
                self.visit_unpacked(&unpacked.0, &format!("{shown}!"), scripts)?;
                // Wherever it is: a package's folder has one. A split APK may hold a library alone.
                ensure!(self.managed > before || !base.ends_with(".aab"), "{shown} holds no DEX file");
                Ok(())
            }
            Content::Closed => {
                bail!("{shown} is compressed in a way this can't open, so nothing is known of it")
            }
            Content::Managed => {
                self.managed += 1;
                // Nothing else here runs Java's.
                self.phones = true;
                self.look(shown, |rule| find(&bytes, rule.managed));
                self.look_for_scripts(shown, &bytes, scripts);
                Ok(())
            }
            content => {
                self.native += usize::from(content == Content::Native);
                self.phones |= content == Content::Native && is_phones(&bytes);
                if content == Content::Native && runs(&bytes) {
                    self.code.push(Code { file: shown.to_owned(), hash: hash(&bytes) });
                }
                self.look(shown, |rule| find(&bytes, rule.native));
                self.look_for_scripts(shown, &bytes, scripts);
                Ok(())
            }
        }
    }

    fn visit_unpacked(&mut self, dir: &Path, shown: &str, scripts: &Scripts) -> anyhow::Result<()> {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect())
            .with_context(|| format!("failed to list {}", dir.display()))?;
        entries.sort();
        for entry in entries {
            let name = entry.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.visit(&entry, &format!("{shown}{name}"), scripts)?;
        }
        Ok(())
    }

    fn look(&mut self, file: &str, marked: impl Fn(&Rule) -> Option<&'static str>) {
        self.leaks.extend(rules().filter_map(|rule| {
            let mark = marked(rule)?;
            Some(Leak {
                rule: rule.name,
                what: rule.what.to_owned(),
                mark: mark.to_owned(),
                file: file.to_owned(),
            })
        }));
    }

    fn look_for_scripts(&mut self, file: &str, bytes: &[u8], scripts: &Scripts) {
        self.leaks.extend(scripts.0.iter().filter_map(|(name, marks)| {
            let mark = marks.iter().find(|mark| mark.find(bytes).is_some())?;
            Some(Leak {
                rule: SCRIPT_SOURCE,
                what: format!("has {name} as it was written"),
                mark: String::from_utf8_lossy(mark.needle()).into_owned(),
                file: file.to_owned(),
            })
        }));
    }
}

/// An archive's files, in a folder of their own until dropped.
struct Unpacked(PathBuf);

impl Unpacked {
    fn new(archive: &Path) -> anyhow::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("xtask-shipped-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        workspace::remove_dir_if_exists(&dir)?;
        fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
        let unpacked = Self(dir);
        // Overwriting: resources are named by letters whose case differs, and a Mac's disk takes `aB` for `Ab`.
        // Those hold no code, and code is named by the build.
        workspace::output(Command::new("unzip").args(["-qq", "-o"]).arg(archive).arg("-d").arg(&unpacked.0))
            .with_context(|| format!("failed to unpack {}", archive.display()))?;
        Ok(unpacked)
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        if let Err(error) = workspace::remove_dir_if_exists(&self.0) {
            eprintln!("warning: {error:#}");
        }
    }
}

/// Every leak in `artifacts`, which are one build's: a phone's rules hold all of it, its symbols included, if any file in
/// it was made for one. And each one's code.
fn read_all(artifacts: &[&Path]) -> anyhow::Result<(Vec<Leak>, Vec<Vec<Code>>)> {
    let mut leaks = Vec::new();
    let mut code = Vec::new();
    let mut phones = false;
    let scripts = Scripts::all()?;
    for artifact in artifacts {
        let reading = Reading::of(artifact, &scripts)?;
        eprintln!(
            "read {}: {} native and {} DEX or class files",
            artifact.display(),
            reading.native,
            reading.managed
        );
        phones |= reading.phones;
        leaks.extend(reading.leaks);
        code.push(reading.code);
    }
    leaks.retain(|leak| phones || PHONES.iter().all(|rule| rule.name != leak.rule));
    Ok((leaks, code))
}

fn listed(leaks: &[Leak]) -> String {
    leaks.iter().fold(String::new(), |mut list, Leak { rule, what, mark, file }| {
        let _ = write!(list, "\n  {rule}: {file} {what} ({mark:?})");
        list
    })
}

/// Fails, naming each leak, if any of `artifacts` holds what a rule refuses. Returns the code each one holds.
pub fn check(artifacts: &[&Path]) -> anyhow::Result<Vec<Vec<Code>>> {
    ensure!(!artifacts.is_empty(), "nothing to check");
    let (leaks, code) = read_all(artifacts)?;
    ensure!(leaks.is_empty(), "this can't ship:{}", listed(&leaks));
    Ok(code)
}

/// The check's own control: fails unless every rule `names` lists refuses something in `artifacts`.
pub fn check_refused(artifacts: &[&Path], names: &[String]) -> anyhow::Result<()> {
    ensure!(
        !names.is_empty() && !artifacts.is_empty(),
        "a control names an artifact and the rules that refuse it"
    );
    for name in names {
        let known: Vec<_> = rules().map(|rule| rule.name).chain([SCRIPT_SOURCE]).collect();
        if !known.contains(&name.as_str()) {
            bail!("no rule `{name}`; the rules are: {}", known.join(", "));
        }
    }
    let (leaks, _) = read_all(artifacts)?;
    let missed: Vec<_> = names
        .iter()
        .filter(|name| !leaks.iter().any(|leak| leak.rule == name.as_str()))
        .map(String::as_str)
        .collect();
    ensure!(missed.is_empty(), "nothing refused by {}, only:{}", missed.join(", "), listed(&leaks));
    eprintln!("refused, as it should be:{}", listed(&leaks));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ELF: &[u8] = b"\x7fELF\x02\x01\x01 a library \0";
    const DEX: &[u8] = b"dex\n039\0 classes \0";
    /// One of Android's, by its note.
    const ANDROID: &[u8] = b"\x7fELF\x02\x01\x01 a library \x08\0\0\0\x84\0\0\0\x01\0\0\0Android\0\x1f\0\0\0";

    /// A Mach-O with a symbol table's command and the one that says what system it's for.
    fn macho(platform: u32) -> Vec<u8> {
        let words = [
            0xfeed_facf_u32,
            0x0100_000c,
            0,
            2,
            2,
            48,
            0,
            0,
            0x2,
            24,
            0,
            0,
            0,
            0,
            0x32,
            24,
            platform,
            0,
            0,
            0,
        ];
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    /// A Windows executable's headers.
    fn pe() -> Vec<u8> {
        let mut pe = b"MZ".to_vec();
        pe.resize(0x3c, 0);
        pe.extend(0x48_u32.to_le_bytes());
        pe.resize(0x48, 0);
        pe.extend(b"PE\0\0");
        pe
    }

    /// A universal Mach-O of one architecture.
    fn universal(file: &[u8]) -> Vec<u8> {
        let words = [0xcafe_babe_u32, 1, 0x0100_000c, 0, 28, u32::try_from(file.len()).unwrap(), 0];
        [&words.iter().flat_map(|word| word.to_be_bytes()).collect::<Vec<u8>>(), file].concat()
    }

    /// A folder of the test's own, removed afterwards.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("xtask-shipped-test-{name}-{}", std::process::id()));
            workspace::remove_dir_if_exists(&dir).unwrap();
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = workspace::remove_dir_if_exists(&self.0);
        }
    }

    fn with(code: &[u8], mark: &str) -> Vec<u8> {
        [code, mark.as_bytes(), b"\0"].concat()
    }

    /// The rules that refuse `artifact`, in the list's order, each once.
    fn refusals(artifact: &Path) -> Vec<&'static str> {
        let mut names: Vec<_> = Reading::of(artifact, &Scripts::all().unwrap())
            .unwrap()
            .leaks
            .iter()
            .map(|leak| leak.rule)
            .collect();
        names.dedup();
        names
    }

    /// Each mark on its own, in the one kind of file it's looked for in, against the same artifact without it.
    #[test]
    fn every_mark_is_refused_alone_and_nothing_else_is() {
        let dir = Dir::new("marks");
        let library = dir.write("app/lib/libgame_app.so", ELF);
        let classes = dir.write("app/dex/classes.dex", DEX);
        let app = dir.0.join("app");
        let clean = Reading::of(&app, &Scripts::all().unwrap()).unwrap();
        let code = vec![Code { file: "app/lib/libgame_app.so".into(), hash: hash(ELF) }];
        assert_eq!(clean, Reading { leaks: Vec::new(), native: 1, managed: 1, phones: true, code });
        check(&[&app]).unwrap();

        for rule in rules() {
            assert!(!rule.native.is_empty() || !rule.managed.is_empty(), "{} looks for nothing", rule.name);
            for (file, code, marks) in [(&library, ELF, rule.native), (&classes, DEX, rule.managed)] {
                for mark in marks {
                    fs::write(file, with(code, mark)).unwrap();
                    assert!(refusals(&app).contains(&rule.name), "{}: {mark}", rule.name);
                    let error = check(&[&app]).unwrap_err().to_string();
                    assert!(error.contains(rule.name) && error.contains(rule.what), "{error}");
                    check_refused(&[&app], &[rule.name.to_owned()]).unwrap();
                }
                fs::write(file, code).unwrap();
            }
            assert_eq!(refusals(&app), [""; 0]);
        }
    }

    /// A link's symbols hold its code's names and none of its code.
    #[test]
    fn symbols_alone_dont_run() {
        // One segment, loaded, by its flags and how much of it the file has.
        let elf = |flags: u32, held: u64| {
            let mut elf = vec![0; 0x40 + 0x38];
            elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
            elf[0x20..0x28].copy_from_slice(&0x40_u64.to_le_bytes());
            (elf[0x36], elf[0x38], elf[0x40]) = (0x38, 1, 1);
            elf[0x44..0x48].copy_from_slice(&flags.to_le_bytes());
            elf[0x60..0x68].copy_from_slice(&held.to_le_bytes());
            elf
        };
        let dsym = [&macho(1)[..12], &[0xa, 0, 0, 0]].concat();
        for symbols in [elf(4, 8), elf(5, 0), dsym, b"Microsoft C/C++ MSF 7.00\r\n".to_vec()] {
            assert_eq!(Content::of(&symbols), Content::Native);
            assert!(!runs(&symbols), "{symbols:x?}");
        }
        for code in
            [elf(5, 8), elf(5, 8)[..0x50].to_vec(), macho(1), universal(&macho(1)), pe(), ELF.to_vec()]
        {
            assert!(runs(&code), "{code:x?}");
        }
    }

    #[test]
    fn a_phones_file_says_so() {
        for phones in [ANDROID.to_vec(), macho(2), macho(7), universal(&macho(2))] {
            assert!(is_phones(&phones), "{phones:?}");
            for short in 0..phones.len() {
                // Cut short anywhere, it's read to its end and no further.
                is_phones(&phones[..short]);
            }
        }
        for other in
            [ELF.to_vec(), macho(1), universal(&macho(1)), b"MZ".to_vec(), b"\x7fELF Android\0".to_vec()]
        {
            assert!(!is_phones(&other), "{other:?}");
        }
    }

    /// A phone's rules hold its symbols too, whose own files needn't say what they're for, and no desktop's build.
    #[test]
    fn a_phones_rules_hold_all_of_its_build_and_no_other() {
        let dir = Dir::new("phones");
        let symbols = dir.write("symbols/symbols.elf", ELF);
        for rule in PHONES {
            for mark in rule.native {
                fs::write(&symbols, with(ELF, mark)).unwrap();
                for (system, app) in [("ios", macho(2)), ("ios-sim", macho(7)), ("android", ANDROID.to_vec())]
                {
                    let app = dir.write(&format!("{system}/game_app"), &app);
                    let error = check(&[&app, &symbols]).unwrap_err().to_string();
                    assert!(
                        error.contains(rule.name) && error.contains(rule.what),
                        "{system}, {mark}: {error}"
                    );
                }
                for (system, app) in [("macos", macho(1)), ("linux", ELF.to_vec())] {
                    let app = dir.write(&format!("{system}/game_app"), &with(&app, mark));
                    check(&[&app, &symbols]).unwrap();
                    assert!(check_refused(&[&app], &[rule.name.to_owned()]).is_err(), "{system}, {mark}");
                }
            }
        }
    }

    /// A library with the native half beside clean Java, and the reverse: neither hides behind the other.
    #[test]
    fn either_half_alone_is_refused() {
        let dir = Dir::new("halves");
        let library = dir.write("app/libgame_app.so", &with(ELF, "SAPPHIRE_CRASH_MONITOR"));
        let classes = dir.write("app/classes.dex", DEX);
        let app = dir.0.join("app");
        assert_eq!(refusals(&app), ["crash-monitor"]);
        assert!(
            captures_natively(&fs::read(&library).unwrap()) && !captures_in_dex(&fs::read(&classes).unwrap())
        );
        fs::write(&library, ELF).unwrap();
        fs::write(&classes, with(DEX, "getHistoricalProcessExitReasons")).unwrap();
        assert_eq!(refusals(&app), ["exit-history"]);
        assert!(
            !captures_natively(&fs::read(&library).unwrap()) && captures_in_dex(&fs::read(&classes).unwrap())
        );
    }

    #[test]
    fn a_file_is_what_its_first_bytes_say() {
        for (bytes, content) in [
            (ELF, Content::Native),
            (&pe(), Content::Native),
            (&pe()[..0x48], Content::Other),
            (b"MZ\x90", Content::Other),
            (b"Microsoft C/C++ MSF 7.00\r\n\x1aDS", Content::Native),
            (b"!<arch>\nx", Content::Native),
            (b"\xcf\xfa\xed\xfe", Content::Native),
            (b"\xca\xfe\xba\xbe\0\0\0\x02", Content::Native),
            (b"\xca\xfe\xba\xbe\0\0\0\0", Content::Other),
            (b"\xca\xfe\xba\xbe\0\0\0\x3d", Content::Managed),
            (DEX, Content::Managed),
            (b"PK\x03\x04", Content::Archive),
            (b"\x1f\x8b\x08", Content::Closed),
            (b"\xfd7zXZ\0", Content::Closed),
            (b"\x28\xb5\x2f\xfd", Content::Closed),
            (b"BZh9", Content::Closed),
            (b"7z\xbc\xaf\x27\x1c", Content::Closed),
            (b"Info", Content::Other),
            (b"", Content::Other),
        ] {
            assert_eq!(Content::of(bytes), content, "{bytes:?}");
        }
    }

    /// Every script, wherever it is in a file and whatever kind of file that is; a script too short to know a line of is
    /// known whole, and the shortest not at all.
    #[test]
    fn a_scripts_source_is_refused_in_any_file() {
        let sources = baked::sources(&workspace::root()).unwrap();
        assert!(sources.keys().any(|name| name.starts_with("content/")), "{:?}", sources.keys());
        assert!(sources.keys().any(|name| name.ends_with("prelude.luau")));
        let dir = Dir::new("scripts");
        let noise: Vec<u8> = (0..20_000u32).map(|index| (index * 7 % 251) as u8).collect();
        let app = dir.0.join("app");
        for (file, code) in
            [("game_app", ELF), ("game.exe", &pe()), ("classes.dex", DEX), ("data/readme.txt", b"text")]
        {
            dir.write("app/clean", ELF);
            let file = dir.write(&format!("app/{file}"), &[code, &noise].concat());
            check(&[&app]).unwrap();
            for (name, text) in &sources {
                for at in [0, 9_999, noise.len()] {
                    fs::write(&file, [code, &noise[..at], text.as_bytes(), &noise[at..]].concat()).unwrap();
                    let error = check(&[&app]).unwrap_err().to_string();
                    assert!(error.contains("script-source") && error.contains(name.as_str()), "{error}");
                }
            }
            check_refused(&[&app], &[SCRIPT_SOURCE.to_owned()]).unwrap();
            fs::remove_file(&file).unwrap();
        }

        let found = |text: &str| {
            let scripts = Scripts::of(&BTreeMap::from([("content/a.luau".to_owned(), text.to_owned())]));
            let file = dir.write("short/game_app", &with(ELF, "return { names = {} }\0return {}"));
            Reading::of(&file, &scripts).unwrap().leaks.len()
        };
        assert_eq!(found("return { names = {} }\n"), 1);
        assert_eq!(found("return { names = { 'a' } }\n"), 0);
        assert_eq!(found("return {}\n"), 0);
    }

    /// An empty folder, a script and an APK with no classes are each something other than what was built.
    #[test]
    fn what_isnt_an_artifact_doesnt_pass() {
        let dir = Dir::new("none");
        assert!(check(&[]).is_err());
        assert!(check(&[&dir.0.join("missing")]).is_err());
        assert!(check(&[&dir.0]).unwrap_err().to_string().contains("no native code"));
        let script = dir.write("game_app.sh", b"#!/bin/sh");
        assert!(check(&[&script]).unwrap_err().to_string().contains("no native code"));
        let apk = dir.write("Game.apk", ELF);
        assert!(check(&[&apk]).unwrap_err().to_string().contains("no DEX file"));
    }

    /// One it can't open is refused, clean code beside it or not.
    #[test]
    fn a_compressed_file_it_cant_open_is_refused() {
        let dir = Dir::new("closed");
        dir.write("app/game_app", ELF);
        dir.write("app/data/helpers.tar.zst", b"\x28\xb5\x2f\xfd and more");
        let error = check(&[&dir.0.join("app")]).unwrap_err().to_string();
        assert!(error.contains("app/data/helpers.tar.zst is compressed"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_an_artifact_is_read_as_the_artifact() {
        let dir = Dir::new("link");
        dir.write("app/game_app", &with(ELF, "--crash"));
        for (target, link) in [("app", "latest"), ("app/game_app", "game")] {
            let link = dir.0.join(link);
            std::os::unix::fs::symlink(dir.0.join(target), &link).unwrap();
            assert_eq!(refusals(&link), ["crash-option"], "{target}");
        }
    }

    #[test]
    fn a_control_that_finds_nothing_fails() {
        let dir = Dir::new("control");
        let clean = dir.write("game_app", ELF);
        let named = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        let error = check_refused(&[&clean], &named(&["crash-option"])).unwrap_err().to_string();
        assert!(error.contains("nothing refused by crash-option"), "{error}");
        let error = check_refused(&[&clean], &named(&["crash"])).unwrap_err().to_string();
        assert!(error.contains("no rule `crash`; the rules are: crash-crates, "), "{error}");
        assert!(check_refused(&[&clean], &[]).is_err());
        let leaking = dir.write("leaking", &with(ELF, "--crash"));
        assert!(check_refused(&[&leaking], &named(&["crash-option", "crash-crates"])).is_err(), "one of two");
        check_refused(&[&leaking], &named(&["crash-option"])).unwrap();
    }

    /// A package's files are compressed, so what's in one shows only once it's opened: the compiler in a zipped game,
    /// and one compressed as nothing here opens.
    #[cfg(not(windows))]
    #[test]
    fn a_compiler_shows_through_an_archive() {
        let dir = Dir::new("zipped-compiler");
        for mark in script_free::COMPILER {
            let game = dir.write("in/game_app", &with(ELF, mark));
            assert_eq!(refusals(&game), ["script-compiler"], "{mark}");
            let zipped = dir.0.join("Game.zip");
            workspace::output(Command::new("zip").args(["-q", "-9", "-j", "-FS"]).arg(&zipped).arg(&game))
                .unwrap();
            assert!(memmem::find(&fs::read(&zipped).unwrap(), b"PK\x03\x04").is_some());
            let error = check(&[&zipped]).unwrap_err().to_string();
            assert!(error.contains("script-compiler: Game.zip!game_app has Luau's compiler"), "{error}");
        }
        let closed = dir.write("Game.gz", b"\x1f\x8b\x08 a compiler, for all anyone knows");
        assert!(check(&[&closed]).unwrap_err().to_string().contains("Game.gz is compressed"));
    }

    /// Packages with archives are made on macOS and Linux, which have `unzip`.
    #[cfg(not(windows))]
    #[test]
    fn it_reads_an_archive_inside_an_archive() {
        let dir = Dir::new("archives");
        let apk = |dex: &[u8]| zip(&[("lib/arm64-v8a/libgame_app.so", ELF), ("classes2.dex", dex)]);
        let clean = dir.write("Clean.apks", &zip(&[("splits/base.apk", &apk(DEX))]));
        check(&[&clean]).unwrap();
        let leaking = zip(&[("splits/base.apk", &apk(&with(DEX, "keepTombstones")))]);
        let leaking = dir.write("Leaking.apks", &leaking);
        let error = check(&[&leaking]).unwrap_err().to_string();
        assert!(error.contains("tombstone-importer: Leaking.apks!splits/base.apk!classes2.dex"), "{error}");
        let bundle = dir.write("package/Game.aab", &zip(&[("base/lib/arm64-v8a/libgame_app.so", ELF)]));
        assert!(check(&[bundle.parent().unwrap()]).unwrap_err().to_string().contains("no DEX file"));
        let torn = dir.write("Torn.apk", b"PK\x03\x04 and no more");
        assert!(format!("{:#}", check(&[&torn]).unwrap_err()).contains("failed to unpack"));
    }

    /// A ZIP of `files`, stored.
    #[cfg(not(windows))]
    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let crc = |bytes: &[u8]| {
            !bytes.iter().fold(!0u32, |crc, byte| {
                (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                    (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
                })
            })
        };
        let word = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
        let (mut out, mut directory) = (Vec::new(), Vec::new());
        for (name, bytes) in files {
            let mut entry = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            entry.extend(crc(bytes).to_le_bytes());
            entry.extend([word(bytes.len()), word(bytes.len()), word(name.len())].concat());
            directory.extend(
                [b"PK\x01\x02\x14\0", &entry[..], &[0; 10], &word(out.len()), name.as_bytes()].concat(),
            );
            out.extend([b"PK\x03\x04", &entry[..], name.as_bytes(), bytes].concat());
        }
        let count = u16::try_from(files.len()).unwrap().to_le_bytes();
        let end =
            [&b"PK\x05\x06\0\0\0\0"[..], &count, &count, &word(directory.len()), &word(out.len()), &[0, 0]];
        [&out[..], &directory, &end.concat()].concat()
    }
}
