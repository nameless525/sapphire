//! Fused arithmetic in a linked image (M7 ED14): every instruction that rounds a product and a sum once, where it
//! is and whose code it was, from the disassembly of the file that ships and the `.sym` of its link.
//!
//! A fused multiply-add rounds once where a multiply and an add round twice, so code that holds one gives other
//! bits on a machine that has none. This only reads: `cargo xtask check-fused` says which of them may stay.
//!
//! - **Every executable section is read whole.** The disassembler's lines must follow one another from a section's
//!   first byte to its last, so nothing is passed over, and what it can't decode is listed ([`Report::undecoded`]).
//! - **A function is read from its start.** Data among x86-64's code can put the disassembler out of step with it, so
//!   where it read no instruction at a function's address, that function is read again by itself.
//! - **Only the opcode counts.** Operands and symbols may hold any text.
//! - **Whose it is** is the whole stack of inlined calls at the address, outermost first, each with the source file
//!   its code is in: an inlined call keeps its own function there, whichever one it ended up in.
//! - **A helper hides one.** `fma`, `fmaf` and `fmal` fuse out of sight, so an image that imports or defines one says
//!   so ([`Report::helpers`]), and each call, tail call or load of one counts as an instruction that fuses, under the
//!   helper's name. x86-64's Rust calls them for `mul_add`, which AArch64 has an instruction for: a Mach-O image's
//!   stubs aren't followed, so there a helper is only listed.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context as _, bail, ensure};
use breakpad_symbols::SymbolFile;
use goblin::mach::constants::{S_ATTR_PURE_INSTRUCTIONS, S_ATTR_SOME_INSTRUCTIONS};
use goblin::mach::load_command::CommandVariant;

use crate::{Binary, DebugId};

/// What an image's code holds.
#[derive(Debug)]
pub struct Report {
    pub arch: &'static str,
    /// The system it was linked for: `macos`, `ios`, `ios-sim`, `windows`, `linux` or `android`.
    pub system: &'static str,
    /// The disassembler, as it names its own version.
    pub disassembler: String,
    /// How many instructions were read.
    pub instructions: u64,
    pub fused: Vec<Site>,
    pub undecoded: Vec<Site>,
    pub helpers: Vec<Helper>,
    /// Every function it holds under its own name: one that was only ever inlined isn't among them.
    pub functions: BTreeSet<String>,
    /// How many functions' inlined calls the symbols hold and can't be read, with the first, if any. What fuses there
    /// is said to be the function's own, and may be another's.
    pub unread: Option<String>,
}

/// An instruction, and the calls it was reached by.
#[derive(Debug, PartialEq, Eq)]
pub struct Site {
    /// From the image's base, as a `.sym` counts.
    pub address: u64,
    /// The instruction's, or the helper's name where it calls one.
    pub opcode: String,
    /// The function that holds it first, then each call inlined there, the innermost last. Empty if no symbol covers
    /// it.
    pub frames: Vec<Frame>,
    /// Where none does, the function it stands after. An ELF gives assembly's functions their size, so text their
    /// author put after the code is in none.
    pub after: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub function: String,
    /// The source file this frame's code is in, where the symbols say.
    pub file: Option<String>,
    /// Its line there: the one that made the next frame's call, or the innermost's own.
    pub line: Option<u32>,
}

/// A library function that fuses.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Helper {
    pub name: String,
    /// Whether the image holds it, rather than asking the system for it.
    pub defined: bool,
}

impl Report {
    pub fn to_json(&self) -> serde_json::Value {
        let sites = |sites: &[Site]| -> Vec<serde_json::Value> {
            sites
                .iter()
                .map(|site| {
                    let frame = |frame: &Frame| {
                        serde_json::json!({ "function": frame.function, "file": frame.file, "line": frame.line })
                    };
                    let frames: Vec<_> = site.frames.iter().map(frame).collect();
                    serde_json::json!({
                        "address": site.address, "opcode": site.opcode, "frames": frames, "after": site.after,
                    })
                })
                .collect()
        };
        let helpers: Vec<_> = self
            .helpers
            .iter()
            .map(|helper| serde_json::json!({ "name": helper.name, "defined": helper.defined }))
            .collect();
        serde_json::json!({
            "arch": self.arch,
            "system": self.system,
            "disassembler": self.disassembler,
            "instructions": self.instructions,
            "fused": sites(&self.fused),
            "undecoded": sites(&self.undecoded),
            "helpers": helpers,
            "functions": self.functions,
            "unread": self.unread,
        })
    }
}

/// Reads `image`'s code with `disassembler` (an `llvm-objdump`) and names it by `symbols`: a `.sym`, or the dSYM,
/// unstripped ELF or PDB one is made from. Fails unless both are of one link.
pub fn read(image: &Path, symbols: &Path, disassembler: &Path) -> anyhow::Result<Report> {
    let bytes = crate::read(image)?;
    let binary = Binary::parse(&bytes, image)?;
    let code = Code::of(&binary).with_context(|| format!("in {}", image.display()))?;
    let symbols = Symbols::open(image, symbols, crate::identity(&binary, &bytes, image)?)?;
    let defined = symbols.helpers();
    let imported =
        code.imports.iter().filter_map(|name| helper(name)).map(|name| Helper { name, defined: false });
    let helpers: BTreeSet<Helper> = defined
        .iter()
        .map(|(_, name)| Helper { name: name.clone(), defined: true })
        .chain(imported)
        .collect();
    let mut listing = Listing::new(&code, &code.sections, symbols.starts(&code));
    listing.helpers.extend(defined.into_iter().map(|(address, name)| (address + code.base, name)));
    for (slot, address) in &code.own {
        if let Some(name) = listing.helpers.get(address).cloned() {
            listing.helpers.insert(*slot, name);
        }
    }
    let alone = Alone::new(&without_symbols(&binary, &bytes))?;
    let version = version(disassembler)?;
    listing
        .fill(disassembler, &alone.image, None)
        .with_context(|| format!("reading the code of {}", image.display()))?;
    // x86-64's instructions have no one length, so data before a function can take its first bytes for its own, and
    // what follows then reads as something else. Data lies among the code by right, so the function is read again
    // from where it starts.
    for range in listing.missed() {
        let (start, end) = range;
        let sections = [range];
        let mut again = Listing::new(&code, &sections, vec![start]);
        again.helpers.clone_from(&listing.helpers);
        again.fill(disassembler, &alone.image, Some(range)).with_context(|| {
            let frames = symbols.frames(start - code.base);
            let name = frames.first().map_or("", |frame| &frame.function);
            format!("reading `{name}` in {}, from {start:#x} to {end:#x}", image.display())
        })?;
        listing.replace(range, again);
    }
    let site = |(address, opcode): (u64, String)| {
        let address = address - code.base;
        let frames = symbols.frames(address);
        let after = if frames.is_empty() { symbols.before(address) } else { None };
        Site { address, opcode, frames, after }
    };
    // A PDB may not name an import's thunk. A function that only jumps through the slot looks the same and is named, and
    // the call in it is its own.
    listing.thunks.retain(|address, _| symbols.is_unnamed(address - code.base));
    // A helper's own code isn't somebody's call of it.
    let calls = listing.calls().into_iter().map(site);
    let calls =
        calls.filter(|site| site.frames.first().is_none_or(|frame| helper(&frame.function).is_none()));
    let mut fused: Vec<Site> = listing.fused.into_iter().map(site).chain(calls).collect();
    fused.sort_by_key(|site| site.address);
    Ok(Report {
        unread: symbols.unread.clone(),
        arch: code.arch,
        system: code.system,
        disassembler: version,
        instructions: listing.instructions,
        fused,
        undecoded: listing.undecoded.into_iter().map(site).collect(),
        helpers: helpers.into_iter().collect(),
        functions: symbols.functions(),
    })
}

/// `image`'s bytes, an ELF's with no symbol table. `llvm-objdump` prints what a symbol there calls data as bytes and not
/// as code, wherever it lies, so an image not stripped yet would read as another than the one that ships.
fn without_symbols<'a>(binary: &Binary<'_>, image: &'a [u8]) -> Cow<'a, [u8]> {
    use goblin::elf::section_header::{SHT_NULL, SHT_SYMTAB};
    let mut image = Cow::Borrowed(image);
    let Binary::Elf(elf) = binary else { return image };
    for (index, _) in
        elf.section_headers.iter().enumerate().filter(|(_, header)| header.sh_type == SHT_SYMTAB)
    {
        // A header's second word is its kind.
        let at = elf.header.e_shoff as usize + index * usize::from(elf.header.e_shentsize) + 4;
        image.to_mut()[at..at + 4].copy_from_slice(&SHT_NULL.to_le_bytes());
    }
    image
}

/// A copy of an image in a folder of its own, removed when dropped. `llvm-objdump` reads a dSYM it finds beside an
/// image, or fails on one it can't, so what it says would hang on what else is there.
struct Alone {
    dir: PathBuf,
    image: PathBuf,
}

impl Alone {
    fn new(bytes: &[u8]) -> anyhow::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("sapphire-fused-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
        let alone = Self { image: dir.join("image"), dir };
        fs::write(&alone.image, bytes)
            .with_context(|| format!("failed to write {}", alone.image.display()))?;
        Ok(alone)
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The disassembler this machine has: rustup's `llvm-tools` component, of the toolchain that builds, else Xcode's.
pub fn disassembler() -> anyhow::Result<PathBuf> {
    let printed = |command: &mut Command| {
        let output = command.stderr(Stdio::null()).output().ok().filter(|output| output.status.success())?;
        Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
    };
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    if let Some(libdir) = printed(Command::new(rustc).args(["--print", "target-libdir"])) {
        let tool = format!("llvm-objdump{}", std::env::consts::EXE_SUFFIX);
        let tool = Path::new(&libdir).with_file_name("bin").join(tool);
        if tool.is_file() {
            return Ok(tool);
        }
    }
    if cfg!(target_os = "macos")
        && let Some(tool) = printed(Command::new("xcrun").args(["--find", "llvm-objdump"]))
    {
        return Ok(tool.into());
    }
    bail!("no llvm-objdump to read code with: install it with `rustup component add llvm-tools`")
}

/// What `tool` says it is.
fn version(tool: &Path) -> anyhow::Result<String> {
    let started = || format!("failed to start {}", tool.display());
    let version = Command::new(tool).arg("--version").output().with_context(started)?;
    let version = String::from_utf8_lossy(&version.stdout).into_owned();
    let version = version.lines().map(str::trim).find(|line| line.contains("version"));
    Ok(version.with_context(|| format!("{} names no version", tool.display()))?.to_owned())
}

/// Runs `tool` on `image`, or on what lies between `range`'s two addresses, and gives each line to `read`.
fn disassemble(
    tool: &Path,
    image: &Path,
    arch: &str,
    range: Option<(u64, u64)>,
    read: &mut dyn FnMut(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut command = Command::new(tool);
    // Zeros are left out unless asked for, and an instruction the default processor lacks reads as unknown.
    command.args(["--disassemble", "--disassemble-zeroes", "--no-show-raw-insn"]);
    if arch == "arm64" {
        command.arg("--mattr=+all");
    }
    if let Some((start, end)) = range {
        command.arg(format!("--start-address={start:#x}")).arg(format!("--stop-address={end:#x}"));
    }
    let child = command.arg(image).stdout(Stdio::piped()).spawn();
    let mut child = child.with_context(|| format!("failed to start {}", tool.display()))?;
    let mut lines = BufReader::with_capacity(1 << 20, child.stdout.take().context("stdout is piped")?);
    let mut line = Vec::new();
    let result = loop {
        line.clear();
        match lines.read_until(b'\n', &mut line) {
            Ok(0) => break Ok(()),
            Ok(_) => {
                if let Err(error) = read(String::from_utf8_lossy(&line).trim_end()) {
                    break Err(error);
                }
            }
            Err(error) => break Err(error.into()),
        }
    };
    // Closed first, so a tool still writing after an error here ends rather than waits.
    drop(lines);
    let status = child.wait()?;
    result?;
    ensure!(status.success(), "{} failed ({status})", tool.display());
    Ok(())
}

/// What an image says of its own code.
#[derive(Debug, PartialEq, Eq)]
struct Code {
    arch: &'static str,
    system: &'static str,
    /// Where it asks to be loaded, which a `.sym` counts from.
    base: u64,
    /// Each executable section's first address and the one past its last, in order.
    sections: Vec<(u64, u64)>,
    /// What it asks the system for, by name.
    imports: Vec<String>,
    /// Where the loader writes each helper it asks for: the address of the slot, and the helper's name.
    slots: Vec<(u64, String)>,
    /// Each slot the loader writes an address of the image's own into, and that address (ELF's only).
    own: Vec<(u64, u64)>,
    /// ELF's stubs, each of which jumps through a slot.
    stubs: Vec<Stubs>,
}

/// A section of stubs of one size, one after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stubs {
    start: u64,
    end: u64,
    each: u64,
}

impl Stubs {
    /// `section`'s, called `name`, if it's one of stubs.
    fn of(name: &str, section: &goblin::elf::SectionHeader) -> Option<Self> {
        name.starts_with(".plt").then(|| Self {
            start: section.sh_addr,
            end: section.sh_addr.saturating_add(section.sh_size),
            // 16 bytes each, but in GNU ld's `.plt.got`, which says so.
            each: if section.sh_entsize == 8 { 8 } else { 16 },
        })
    }

    /// Where the stub at `address` starts, if it's in one of these.
    fn stub(&self, address: u64) -> Option<u64> {
        (self.start..self.end).contains(&address).then(|| address - (address - self.start) % self.each)
    }
}

impl Code {
    fn of(binary: &Binary<'_>) -> anyhow::Result<Self> {
        let mut sections = Vec::new();
        let mut imports = Vec::new();
        let (mut slots, mut own, mut stubs) = (Vec::new(), Vec::new(), Vec::new());
        let (arch, system, base);
        match binary {
            Binary::MachO(macho) => {
                arch = crate::mach_arch(macho.header.cputype)?;
                system = macho
                    .load_commands
                    .iter()
                    .find_map(|command| match &command.command {
                        CommandVariant::BuildVersion(built) => match built.platform {
                            1 => Some("macos"),
                            2 => Some("ios"),
                            7 => Some("ios-sim"),
                            _ => None,
                        },
                        _ => None,
                    })
                    .context("the image names no platform it was built for")?;
                let mut text = None;
                for segment in &macho.segments {
                    if segment.name()? == "__TEXT" {
                        text = Some(segment.vmaddr);
                    }
                    for (section, _) in segment.sections()? {
                        if section.flags & (S_ATTR_PURE_INSTRUCTIONS | S_ATTR_SOME_INSTRUCTIONS) != 0 {
                            sections.push((section.addr, section.size));
                        }
                    }
                }
                base = text.context("no __TEXT segment")?;
                for symbol in macho.symbols() {
                    let (name, nlist) = symbol?;
                    if !nlist.is_stab() && nlist.is_undefined() {
                        imports.push(name.to_owned());
                    }
                }
            }
            Binary::Elf(elf) => {
                arch = crate::elf_arch(elf.header.e_machine)?;
                // The NDK's start files put it in every image.
                let android = |section: &goblin::elf::SectionHeader| {
                    elf.shdr_strtab.get_at(section.sh_name) == Some(".note.android.ident")
                };
                system = if elf.section_headers.iter().any(android) { "android" } else { "linux" };
                base = crate::elf_base(elf)?;
                sections.extend(
                    elf.section_headers
                        .iter()
                        .filter(|section| section.is_executable())
                        .map(|section| (section.sh_addr, section.sh_size)),
                );
                imports.extend(
                    elf.dynsyms
                        .iter()
                        .filter(goblin::elf::Sym::is_import)
                        .filter_map(|symbol| elf.dynstrtab.get_at(symbol.st_name))
                        .map(str::to_owned),
                );
                for relocation in elf.dynrelas.iter().chain(elf.pltrelocs.iter()) {
                    if relocation.r_sym == 0 {
                        own.extend(relocation.r_addend.map(|addend| (relocation.r_offset, addend as u64)));
                        continue;
                    }
                    let name =
                        elf.dynsyms.get(relocation.r_sym).and_then(|s| elf.dynstrtab.get_at(s.st_name));
                    slots.extend(name.and_then(helper).map(|name| (relocation.r_offset, name)));
                }
                stubs.extend(
                    elf.section_headers
                        .iter()
                        .filter_map(|section| Stubs::of(elf.shdr_strtab.get_at(section.sh_name)?, section)),
                );
            }
            Binary::Pe(pe) => {
                use goblin::pe::section_table::IMAGE_SCN_MEM_EXECUTE;
                arch = crate::pe_arch(pe.header.coff_header.machine)?;
                system = "windows";
                base = pe.image_base as u64;
                sections.extend(
                    pe.sections
                        .iter()
                        .filter(|section| section.characteristics & IMAGE_SCN_MEM_EXECUTE != 0)
                        // What's in the file past the section's own size is padding, and never loaded as code.
                        .map(|section| {
                            let held = section.virtual_size.min(section.size_of_raw_data);
                            (base + u64::from(section.virtual_address), u64::from(held))
                        }),
                );
                for import in &pe.imports {
                    slots.extend(helper(&import.name).map(|name| (base + import.offset as u64, name)));
                    imports.push(import.name.clone().into_owned());
                }
            }
        }
        let mut sections: Vec<_> = sections
            .into_iter()
            .filter(|&(_, size)| size > 0)
            .map(|(start, size)| Some((start, start.checked_add(size)?)))
            .collect::<Option<_>>()
            .context("a section runs past the address space")?;
        sections.sort_unstable();
        ensure!(!sections.is_empty(), "no executable section");
        Ok(Self { arch, system, base, sections, imports, slots, own, stubs })
    }
}

/// A disassembly as it's read: what it holds, and how far it has got through each section.
struct Listing<'a> {
    arch: &'static str,
    x86: bool,
    /// What it covers, each its first address and the one past its last: every executable section, or a part of one.
    sections: &'a [(u64, u64)],
    read: Vec<bool>,
    /// Where code is known to start, in order, and how many of them the listing has got past.
    starts: Vec<u64>,
    passed: usize,
    /// The starts it read no instruction at.
    missed: Vec<u64>,
    /// The section being read, and the last instruction's address.
    at: Option<(usize, u64)>,
    instructions: u64,
    fused: Vec<(u64, String)>,
    undecoded: Vec<(u64, String)>,
    /// Each helper's name by the address it's called at or its slot is.
    helpers: HashMap<u64, String>,
    stubs: &'a [Stubs],
    /// What names a helper's address, or a stub's, and that address. All that names any in a PE, whose thunks no
    /// section tells apart.
    named: Vec<(u64, u64)>,
    /// Whether it's a PE's.
    pe: bool,
    /// Where a PE jumps through a helper's slot, and the helper's name: an import's thunk, if no function of
    /// somebody's is there.
    thunks: HashMap<u64, String>,
}

/// The longest instruction x86-64 has, in bytes.
const LONGEST: u64 = 15;

impl<'a> Listing<'a> {
    /// Of `code`, in `sections`, which has code start at each of `starts` (in order).
    fn new(code: &'a Code, sections: &'a [(u64, u64)], starts: Vec<u64>) -> Self {
        Self {
            arch: code.arch,
            x86: code.arch == "x86_64",
            sections,
            read: vec![false; sections.len()],
            starts,
            passed: 0,
            missed: Vec::new(),
            at: None,
            instructions: 0,
            fused: Vec::new(),
            undecoded: Vec::new(),
            helpers: code.slots.iter().cloned().collect(),
            stubs: &code.stubs,
            named: Vec::new(),
            pe: code.system == "windows",
            thunks: HashMap::new(),
        }
    }

    /// Reads all of it from `image`, `range` alone if there's one.
    fn fill(&mut self, tool: &Path, image: &Path, range: Option<(u64, u64)>) -> anyhow::Result<()> {
        disassemble(tool, image, self.arch, range, &mut |line| self.line(line))?;
        self.finish()
    }

    /// What to read again: from each start no instruction was read at to the next start, or the section's end.
    fn missed(&self) -> Vec<(u64, u64)> {
        let end = |start: u64| {
            let section = self.sections.iter().find(|&&(from, to)| (from..to).contains(&start))?.1;
            let next = self.starts.get(self.starts.partition_point(|&other| other <= start));
            Some(next.map_or(section, |&next| next.min(section)))
        };
        self.missed.iter().filter_map(|&start| Some((start, end(start)?))).collect()
    }

    /// Puts what `again` read of the code from `start` to `end` in place of what was read there.
    fn replace(&mut self, (start, end): (u64, u64), again: Listing<'_>) {
        let kept = |address: u64| !(start..end).contains(&address);
        self.fused.retain(|(address, _)| kept(*address));
        self.undecoded.retain(|(address, _)| kept(*address));
        self.named.retain(|(address, _)| kept(*address));
        self.thunks.retain(|address, _| kept(*address));
        self.instructions += again.instructions;
        self.fused.extend(again.fused);
        self.undecoded.extend(again.undecoded);
        self.named.extend(again.named);
        self.thunks.extend(again.thunks);
    }

    fn line(&mut self, line: &str) -> anyhow::Result<()> {
        // The rest of a shuffle's comment, which says what it does and then where it reads from.
        if line.trim_start().starts_with('#') {
            return Ok(());
        }
        // The first line is the image's path and its format, and a path may hold anything.
        if self.instructions == 0 && line.contains(":\tfile format ") {
            return Ok(());
        }
        let hex = |text: &str| {
            let digits = text.chars().all(|c| c.is_ascii_hexdigit());
            digits.then(|| u64::from_str_radix(text, 16).ok()).flatten()
        };
        // Then nothing, a section's name or a function's, which hold no instruction.
        let named = || {
            let (address, name) = line.split_once(' ')?;
            hex(address).filter(|_| name.starts_with('<') && name.ends_with(">:"))
        };
        let section = line.starts_with("Disassembly of section ") && line.ends_with(':');
        if line.is_empty() || section || named().is_some() {
            return Ok(());
        }
        // An instruction has its address alone before its colon, and nothing but blanks from there to its tab. A line
        // that's none of these may be a damaged one: on x86-64 no gap need show what it held.
        let instruction = line.split_once(':').and_then(|(address, text)| {
            let blank = text.split_once('\t')?.0.chars().all(|c| c == ' ');
            Some((hex(address.trim_start_matches(' ')).filter(|_| blank)?, text))
        });
        let (address, text) =
            instruction.with_context(|| format!("can't read the disassembly's {line:?}"))?;
        self.step(address)?;
        self.instructions += 1;
        match opcode(text) {
            Some(opcode) if fuses(opcode, self.x86) => self.fused.push((address, opcode.to_owned())),
            Some(opcode) => {
                if let Some(target) = target(opcode, text) {
                    let helper = self.helpers.get(&target);
                    // Only through a slot is there a comment that works the address out.
                    if self.pe
                        && opcode.starts_with("jmp")
                        && text.contains('#')
                        && let Some(name) = helper
                    {
                        self.thunks.insert(address, name.clone());
                    }
                    if self.pe || helper.is_some() || self.stub(target).is_some() {
                        self.named.push((address, target));
                    }
                }
            }
            None => self.undecoded.push((address, text.trim().to_owned())),
        }
        Ok(())
    }

    /// Where the stub that holds `address` starts, if one does.
    fn stub(&self, address: u64) -> Option<u64> {
        self.stubs.iter().find_map(|stubs| stubs.stub(address))
    }

    /// Every instruction that calls, jumps to or loads a helper, and the helper's name.
    fn calls(&self) -> Vec<(u64, String)> {
        let (stubs, code): (Vec<_>, Vec<_>) =
            self.named.iter().copied().partition(|&(address, _)| self.stub(address).is_some());
        let stubs: HashMap<u64, &String> = stubs
            .into_iter()
            .filter_map(|(address, target)| Some((self.stub(address)?, self.helpers.get(&target)?)))
            .collect();
        code.into_iter()
            .filter_map(|(address, target)| {
                let known = self.helpers.get(&target).or_else(|| self.thunks.get(&target));
                let name = known.or_else(|| stubs.get(&self.stub(target)?).copied())?;
                Some((address, name.clone()))
            })
            .collect()
    }

    /// Holds the instruction at `address` to follow the last, or to begin a section.
    fn step(&mut self, address: u64) -> anyhow::Result<()> {
        if let Some((section, last)) = self.at
            && address < self.sections[section].1
            && address > last
        {
            ensure!(self.follows(last, address), "nothing is read between {last:#x} and {address:#x}");
            self.at = Some((section, address));
            self.pass(address);
            return Ok(());
        }
        self.end_section()?;
        let section = self.sections.iter().position(|&(start, _)| start == address);
        let section = section.with_context(|| format!("{address:#x} begins no executable section"))?;
        ensure!(!self.read[section], "the section at {address:#x} is read twice");
        self.read[section] = true;
        self.at = Some((section, address));
        self.passed = self.starts.partition_point(|&start| start < address);
        self.pass(address);
        Ok(())
    }

    /// Has every start before `address`, an instruction's, missed, and one at it read.
    fn pass(&mut self, address: u64) {
        while let Some(&start) = self.starts.get(self.passed)
            && start <= address
        {
            if start < address {
                self.missed.push(start);
            }
            self.passed += 1;
        }
    }

    fn follows(&self, last: u64, next: u64) -> bool {
        if self.x86 { next - last <= LONGEST } else { next - last == 4 }
    }

    fn end_section(&mut self) -> anyhow::Result<()> {
        if let Some((section, last)) = self.at.take() {
            let end = self.sections[section].1;
            ensure!(
                self.follows(last, end),
                "nothing is read between {last:#x} and its section's end, {end:#x}"
            );
            let rest = self.starts[self.passed..].iter().take_while(|&&start| start < end);
            self.missed.extend(rest);
        }
        Ok(())
    }

    fn finish(&mut self) -> anyhow::Result<()> {
        self.end_section()?;
        if let Some(missed) = self.read.iter().position(|read| !read) {
            bail!("the disassembler passed over the executable section at {:#x}", self.sections[missed].0);
        }
        Ok(())
    }
}

/// The opcode of an instruction's text, past any prefix, or nothing where the disassembler couldn't tell one.
fn opcode(text: &str) -> Option<&str> {
    const PREFIXES: [&str; 17] = [
        "lock", "rep", "repe", "repne", "repz", "repnz", "data16", "addr32", "rex64", "notrack", "xacquire",
        "xrelease", "bnd", "cs", "ds", "es", "ss",
    ];
    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let prefix = PREFIXES.contains(&word) || word.starts_with("rex.") || word.starts_with('{');
        if prefix && words.peek().is_some() {
            continue;
        }
        let known = word.starts_with(|c: char| c.is_ascii_lowercase())
            && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ',' | '+' | '-'));
        return known.then_some(word);
    }
    None
}

/// The address an instruction calls, jumps to or reads, where its text says: a branch's operand, or what the
/// disassembler works out for an operand counted from the instruction, after a `#`.
fn target(opcode: &str, text: &str) -> Option<u64> {
    let hex = |text: &str| {
        let digits = text.trim_start().strip_prefix("0x")?;
        let end = digits.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(digits.len());
        u64::from_str_radix(&digits[..end], 16).ok()
    };
    if let Some((_, worked_out)) = text.split_once("# ") {
        return hex(worked_out);
    }
    let branch = opcode.starts_with("call") || opcode.starts_with('j') || matches!(opcode, "b" | "bl");
    branch.then(|| hex(text.split_once(opcode)?.1)).flatten()
}

/// Whether `opcode` rounds a product and a sum once.
///
/// From the Arm Architecture Reference Manual (A64's floating-point, SIMD, SVE and SME instructions) and Intel's
/// Software Developer's Manual and instruction set extensions. By element, half precision and each vector size have
/// the scalar's or the vector's own mnemonic.
fn fuses(opcode: &str, x86: bool) -> bool {
    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| opcode.starts_with(prefix));
    if x86 {
        // FMA3, FMA4 and AVX-512's: with alternating signs, by complex pairs, and in half precision and BF16.
        return starts(&["vfmadd", "vfmsub", "vfnmadd", "vfnmsub", "vfcmadd"])
            // Complex products, which round at each multiply-add's end, and sums of four or of pairs.
            || starts(&["vfmulc", "vfcmulc", "v4fmadd", "v4fnmadd", "vdpbf16ps", "vdpphps"])
            // AMX's floating-point tiles.
            || starts(&["tdpb", "tdph", "tdpfp16", "tcmm", "tmmult", "ttdpb", "ttdpfp16", "ttcmm", "ttmmult"])
                && opcode.ends_with("ps");
    }
    // Xcode's syntax puts the arrangement on the mnemonic: `fmla.4s`.
    let opcode = opcode.split('.').next().unwrap_or(opcode);
    // BFloat16's are named as single precision's with a `b` before.
    let plain = opcode.strip_prefix('b').unwrap_or(opcode);
    matches!(
        opcode,
        "fmadd" | "fmsub" | "fnmadd" | "fnmsub" | "fmad" | "fmsb" | "fnmad" | "fnmsb" | "fnmla" | "fnmls" | "fcmla" | "ftmad"
            // The reciprocal estimates' steps, 2 - ab and (3 - ab) / 2.
            | "frecps" | "frsqrts"
    ) || ["fmla", "fmls", "fmmla", "fdot", "fvdot"].iter().any(|prefix| plain.starts_with(prefix))
        // Outer products: `fmopa`, `fmops`, `ftmopa`, `fmop4a`.
        || plain.starts_with('f') && plain.contains("mop")
}

/// The helper `name` is, if it's one, without what a platform or a linker puts before it: C's, or the Rust
/// standard library's own copy of it (`compiler_builtins`, `libm`).
fn helper(name: &str) -> Option<String> {
    const HELPERS: [&str; 6] = ["fma", "fmaf", "fmal", "fmaf16", "fmaf128", "fmaq"];
    let (path, last) = name.rsplit_once("::").unwrap_or(("", name));
    let rust = path.is_empty() || path.starts_with("compiler_builtins") || path.starts_with("libm");
    // ELF's may carry a version: `fmaf@GLIBC_2.2.5`.
    let last = last.split('@').next().unwrap_or(last);
    let last = last.strip_prefix("__imp_").unwrap_or(last).trim_start_matches('_');
    (rust && HELPERS.contains(&last)).then(|| last.to_owned())
}

/// A module's `.sym`, read back.
struct Symbols {
    file: SymbolFile,
    unread: Option<String>,
}

impl Symbols {
    /// `path`'s, for `image`, whose ID is `id`.
    fn open(image: &Path, path: &Path, id: DebugId) -> anyhow::Result<Self> {
        let (text, unread) = if path.is_file() && crate::read(path)?.starts_with(b"MODULE ") {
            (crate::read(path)?, None)
        } else {
            let module = crate::matched(image, path)?;
            let mut text = Vec::new();
            let unread = crate::sym::write(&module, path, &mut text)?;
            (text, unread)
        };
        let file = SymbolFile::from_bytes(&text).with_context(|| format!("in {}", path.display()))?;
        crate::same_link(&id.to_string(), &file.module_id)?;
        Ok(Self { file, unread })
    }

    fn functions(&self) -> BTreeSet<String> {
        self.file.functions.ranges_values().map(|(_, function)| function.name.clone()).collect()
    }

    /// Where `code` has code start by its symbols, in order.
    fn starts(&self, code: &Code) -> Vec<u64> {
        let functions = self.file.functions.ranges_values().map(|(_, function)| function.address);
        // One with no length: a system library's, or assembly's. Every AArch64 instruction is 4 bytes, so none is
        // ever read out of step there, and a Mach-O's may be data.
        let publics = self.file.publics.iter().map(|public| public.address);
        let publics = publics.filter(|_| code.arch == "x86_64");
        let starts: BTreeSet<u64> = functions.chain(publics).map(|address| address + code.base).collect();
        starts.into_iter().collect()
    }

    /// The helpers the image holds itself, by address.
    fn helpers(&self) -> Vec<(u64, String)> {
        let functions =
            self.file.functions.ranges_values().map(|(_, function)| (function.address, &function.name));
        let publics = self.file.publics.iter().map(|public| (public.address, &public.name));
        functions.chain(publics).filter_map(|(address, name)| Some((address, helper(name)?))).collect()
    }

    /// Whether `address` is in no function with a length and no other symbol is at it, but for a helper's.
    fn is_unnamed(&self, address: u64) -> bool {
        let function = self.file.functions.get(address).map(|function| &function.name);
        let publics = self.file.publics.iter().filter(|public| public.address == address);
        function.into_iter().chain(publics.map(|public| &public.name)).all(|name| helper(name).is_some())
    }

    /// The function that starts last before `address`.
    fn before(&self, address: u64) -> Option<String> {
        let functions =
            self.file.functions.ranges_values().map(|(_, function)| (function.address, &function.name));
        let publics = self.file.publics.iter().map(|public| (public.address, &public.name));
        let before = functions.chain(publics).filter(|(start, _)| *start <= address);
        before.max_by_key(|(start, _)| *start).map(|(_, name)| name.clone())
    }

    /// The functions at `address`, outermost first.
    fn frames(&self, address: u64) -> Vec<Frame> {
        let file = |id: u32| self.file.files.get(&id).filter(|name| *name != "<unknown>").cloned();
        let Some(function) = self.file.functions.get(address) else {
            // A symbol with no extent runs to the next one's start.
            let public = self.file.publics.iter().filter(|public| public.address <= address);
            let Some(public) = public.max_by_key(|public| public.address) else { return Vec::new() };
            let between = self
                .file
                .functions
                .ranges_values()
                .any(|(range, _)| range.start > public.address && range.start <= address);
            return Vec::from_iter((!between).then(|| Frame::named(&public.name)));
        };
        let mut frames = vec![Frame::named(&function.name)];
        while let Some((call_file, call_line, _, origin)) =
            function.get_inlinee_at_depth(frames.len() as u32 - 1, address)
        {
            let caller = frames.last_mut().expect("begins with one");
            (caller.file, caller.line) = (file(call_file), Some(call_line));
            frames.push(Frame::named(self.file.inline_origins.get(&origin).map_or("", String::as_str)));
        }
        let innermost = frames.last_mut().expect("begins with one");
        if let Some(line) = function.lines.get(address) {
            (innermost.file, innermost.line) = (file(line.file), Some(line.line));
        }
        // The compiler gives an instruction it made from two no line. The function itself still has a file: that of
        // its first line, or of the first call inlined there.
        if frames[0].file.is_none() {
            frames[0].file = function.get_outermost_sourceloc(function.address).and_then(|(id, ..)| file(id));
        }
        frames
    }
}

impl Frame {
    fn named(function: &str) -> Self {
        Self { function: function.to_owned(), file: None, line: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{BAD_ANNOTATION, Linked, damaged_pdb, fixture, link, link_with, scratch};

    fn tool() -> PathBuf {
        disassembler().unwrap_or_else(|error| panic!("these tests read what they link: {error}"))
    }

    fn read_linked(linked: &Linked) -> Report {
        read(&linked.shipped, &linked.symbols, &tool()).unwrap()
    }

    /// The sites of the program's own function `name`, without what `std` may hold.
    fn sites<'a>(sites: &'a [Site], name: &str) -> Vec<&'a Site> {
        let holds = |site: &&Site| site.frames.iter().any(|frame| frame.function.ends_with(name));
        sites.iter().filter(holds).collect()
    }

    /// One instruction of each family, by its bytes, since no one processor has them all: scalar and vector, by
    /// element, half precision and BFloat16, widening, complex, matrix, the estimates' steps, SVE's and SME's.
    #[cfg(target_arch = "aarch64")]
    const FAMILIES: &[(&str, &str)] = &[
        ("fmadd", ".inst 0x1f020c20"),
        ("fnmsub", ".inst 0x1f628c20"),
        ("fmsub", ".inst 0x1fc28c20"),
        ("fmla", ".inst 0x4e22cc20"),
        ("fmls", ".inst 0x4ee2cc20"),
        ("fmla", ".inst 0x4e420c20"),
        ("fmla", ".inst 0x4fa21020"),
        ("fmls", ".inst 0x5fa25820"),
        ("fmlal", ".inst 0x4e22ec20"),
        ("fmlsl2", ".inst 0x6ea2cc20"),
        ("fcmla", ".inst 0x6e82cc20"),
        ("bfmlalb", ".inst 0x2ec2fc20"),
        ("bfmmla", ".inst 0x6e42ec20"),
        ("bfdot", ".inst 0x6e42fc20"),
        ("frecps", ".inst 0x4e22fc20"),
        ("frsqrts", ".inst 0x5ea2fc20"),
        ("fmla", ".inst 0x65a20020"),
        ("fmad", ".inst 0x65e28020"),
        ("fnmsb", ".inst 0x65a2e020"),
        ("fcmla", ".inst 0x64820020"),
        ("fmmla", ".inst 0x64a2e420"),
        ("ftmad", ".inst 0x65918020"),
        ("fdot", ".inst 0x64228020"),
        ("fvdot", ".inst 0xc1500008"),
        ("fmopa", ".inst 0x80812000"),
        ("fmops", ".inst 0x80c12010"),
        ("bfmopa", ".inst 0x81812000"),
    ];
    /// FMA3's scalar and packed, with alternating signs; AVX-512's with a mask and its own rounding, half precision's
    /// and its complex products, BFloat16's; FMA4's; AMX's.
    #[cfg(target_arch = "x86_64")]
    const FAMILIES: &[(&str, &str)] = &[
        ("vfmadd231ss", ".byte 0xc4,0xe2,0x69,0xb9,0xc1"),
        ("vfmsub132pd", ".byte 0xc4,0xe2,0xed,0x9a,0xc1"),
        ("vfnmadd213sd", ".byte 0xc4,0xe2,0xe9,0xad,0xc1"),
        ("vfnmsub231ps", ".byte 0xc4,0xe2,0x69,0xbe,0xc1"),
        ("vfmaddsub213ps", ".byte 0xc4,0xe2,0x6d,0xa6,0xc1"),
        ("vfmsubadd231pd", ".byte 0xc4,0xe2,0xed,0xb7,0xc1"),
        ("vfmadd231ps", ".byte 0x62,0xf2,0x6d,0x99,0xb8,0xc1"),
        ("vfmaddss", ".byte 0xc4,0xe3,0xe9,0x6a,0xc3,0x10"),
        ("vfmadd231ph", ".byte 0x62,0xf6,0x6d,0x48,0xb8,0xc1"),
        ("vfcmaddcph", ".byte 0x62,0xf6,0x6f,0x48,0x56,0xc1"),
        ("vfmulcph", ".byte 0x62,0xf6,0x6e,0x48,0xd6,0xc1"),
        ("vdpbf16ps", ".byte 0x62,0xf2,0x6e,0x48,0x52,0xc1"),
        ("tdpbf16ps", ".byte 0xc4,0xe2,0x72,0x5c,0xda"),
    ];
    /// Bytes no instruction has.
    const NOTHING: &str = if cfg!(target_arch = "aarch64") { ".inst 0xffffffff" } else { ".byte 0x06" };

    /// A linked program with every family is read as holding each, in the function it's in, and nothing in the one
    /// that has none. What isn't an instruction is listed too.
    #[test]
    fn every_family_is_found_in_a_linked_image() {
        let mut source = String::from("use std::arch::naked_asm;\n");
        let mut calls = String::new();
        for (index, (_, bytes)) in FAMILIES.iter().chain(&[("nothing", NOTHING)]).enumerate() {
            source += &format!(
                "#[unsafe(naked)] extern \"C\" fn family_{index}_() {{ naked_asm!(\"{bytes}\", \"ret\") }}\n"
            );
            calls += &format!("std::hint::black_box(family_{index}_ as extern \"C\" fn());\n");
        }
        source += &format!("fn main() {{\n{calls}}}\n");
        let report = read_linked(&link(&scratch("families"), "families", &source, true));
        for (index, (opcode, _)) in FAMILIES.iter().enumerate() {
            let found = sites(&report.fused, &format!("family_{index}_"));
            let opcodes: Vec<_> =
                found.iter().map(|site| site.opcode.split('.').next().unwrap_or_default()).collect();
            assert_eq!(opcodes, [*opcode], "{}", FAMILIES[index].1);
        }
        assert_eq!(sites(&report.undecoded, &format!("family_{}_", FAMILIES.len())).len(), 1);
        assert!(sites(&report.undecoded, "main").is_empty() && sites(&report.fused, "main").is_empty());
        assert!(report.instructions > 1_000, "std's are read too");
        assert_eq!(report.system, std::env::consts::OS);
        assert!(report.disassembler.contains("LLVM"), "{}", report.disassembler);
    }

    /// `mul_add` in one module inlined into another's function: the stack says both, whether the processor has an
    /// instruction for it or the image calls a helper. The same sum with two roundings isn't there at all.
    #[test]
    fn an_inlined_call_keeps_whose_it_was() {
        let source = "
            mod sim {
                #[inline(always)]
                pub fn step(x: f32, v: f32, t: f32) -> f32 { v.mul_add(t, x) }
                #[inline(always)]
                pub fn apart(x: f32, v: f32, t: f32) -> f32 { v * t + x }
            }
            mod show {
                #[inline(never)]
                pub fn draws_fused(x: f32, v: f32, t: f32) -> f32 { super::sim::step(x, v, t) - 1.0 }
                #[inline(never)]
                pub fn draws_apart(x: f32, v: f32, t: f32) -> f32 { super::sim::apart(x, v, t) - 1.0 }
            }
            fn main() {
                let x = std::env::args().count() as f32;
                println!(\"{} {}\", show::draws_fused(x, x, x), show::draws_apart(x, x, x));
            }";
        let codegen = ["opt-level=3", "debuginfo=limited"];
        let report = read_linked(&link_with(&scratch("inlined"), "inlined", source, true, &codegen));
        let fused = sites(&report.fused, "show::draws_fused");
        assert!(!fused.is_empty(), "{:?}", report.helpers);
        for site in fused {
            let names: Vec<_> = site.frames.iter().map(|frame| frame.function.as_str()).collect();
            assert!(names[0].ends_with("show::draws_fused") && names[1].ends_with("sim::step"), "{names:?}");
            let file = site.frames[1].file.as_deref().unwrap_or_default();
            assert!(file.ends_with("inlined.rs"), "{file}");
        }
        assert!(sites(&report.fused, "show::draws_apart").is_empty());
        let held = |name: &str| report.functions.iter().any(|function| function.ends_with(name));
        assert!(held("show::draws_fused") && !held("sim::step"), "{:?}", report.functions);
        if cfg!(target_arch = "x86_64") {
            assert!(report.helpers.iter().any(|helper| helper.name == "fmaf"), "{:?}", report.helpers);
        }
    }

    /// A tail call holds no instruction that fuses, and its helper is still seen.
    #[test]
    fn a_tail_call_of_a_helper_is_found() {
        let source = "
            unsafe extern \"C\" { fn fmaf(a: f32, b: f32, c: f32) -> f32; }
            #[inline(never)]
            fn ends_in_it(a: f32, b: f32, c: f32) -> f32 { unsafe { fmaf(a, b, c) } }
            fn main() {
                let x = std::env::args().count() as f32;
                println!(\"{}\", ends_in_it(x, x, x));
            }";
        let report = read_linked(&link(&scratch("tail"), "tail", source, true));
        assert!(report.helpers.iter().any(|helper| helper.name == "fmaf"), "{:?}", report.helpers);
        // An Apple image's stubs aren't followed.
        if cfg!(not(target_os = "macos")) {
            let calls = sites(&report.fused, "ends_in_it");
            assert!(calls.iter().any(|site| site.opcode == "fmaf"), "{calls:?}");
        }
    }

    /// Symbols of another link would put every name in the wrong place.
    #[test]
    fn another_links_symbols_are_refused() {
        let dir = scratch("fused-other");
        let one = link(&dir.join("a"), "one", "fn main() {}", true);
        let two = link(&dir.join("b"), "two", "fn main() { println!(\"two\"); }", true);
        assert!(read(&one.shipped, &two.symbols, &tool()).is_err());
    }

    /// An ELF says how long a function is, so what its author put after it is in none, and is still named by it.
    #[test]
    fn data_after_a_function_says_which() {
        let text = b"MODULE Linux arm64 000000000000000000000000000000000 a\nFUNC 10 8 0 first\nFUNC 40 8 0 second\nPUBLIC 60 0 third\n";
        let symbols = Symbols { file: SymbolFile::from_bytes(text).unwrap(), unread: None };
        for (address, holds, after) in [
            (0x8, None, None),
            (0x14, Some("first"), Some("first")),
            (0x18, None, Some("first")),
            (0x48, None, Some("second")),
            // One with no length runs to the next.
            (0x70, Some("third"), Some("third")),
        ] {
            let frames = symbols.frames(address);
            assert_eq!(frames.first().map(|frame| frame.function.as_str()), holds, "{address:#x}");
            assert_eq!(symbols.before(address).as_deref(), after, "{address:#x}");
        }
    }

    fn code(arch: &'static str, sections: &[(u64, u64)]) -> Code {
        Code {
            arch,
            system: "linux",
            base: 0,
            sections: sections.to_vec(),
            imports: Vec::new(),
            slots: vec![(0x3000, "fmaf".to_owned())],
            own: Vec::new(),
            stubs: vec![Stubs { start: 0x2000, end: 0x2020, each: 16 }],
        }
    }

    /// What fuses in a listing, and where what isn't an instruction is.
    type Found = (Vec<(u64, String)>, Vec<u64>);

    fn list(code: &Code, lines: &[&str]) -> anyhow::Result<Found> {
        let mut listing = Listing::new(code, &code.sections, Vec::new());
        for line in lines {
            listing.line(line)?;
        }
        listing.finish()?;
        let calls = listing.calls();
        Ok((
            listing.fused.into_iter().chain(calls).collect(),
            listing.undecoded.into_iter().map(|(address, _)| address).collect(),
        ))
    }

    /// Only the opcode is read: a symbol or a comment may say `fmadd` as it likes.
    #[test]
    fn only_the_opcode_counts() {
        let code = code("arm64", &[(0x1000, 0x1014)]);
        let lines = [
            "",
            "image:\tfile format elf64-littleaarch64",
            "Disassembly of section .text:",
            "0000000000001000 <fmadd>:",
            "    1000:      \tbl\t0x1010 <fmadd+0x10>",
            "    1004:      \tfmul\ts0, s1, s2 ; =fmadd",
            "    1008:      \tfmla.4s\tv0, v1, v2",
            "    100c:      \t<unknown>",
            "    1010:      \tret",
        ];
        assert_eq!(list(&code, &lines).unwrap(), (vec![(0x1008, "fmla.4s".to_owned())], vec![0x100c]));
        for (text, expected) in [
            ("\tlock\t\tcmpxchgq\t%rcx, (%rdx)", Some("cmpxchgq")),
            ("\trep\t\tmovsb", Some("movsb")),
            ("\trep", Some("rep")),
            ("\t{evex}\tvfmadd231ps\t%xmm0", Some("vfmadd231ps")),
            ("\t.long\t0xffffffff", None),
            ("\t(bad)", None),
            ("\t<unknown>", None),
        ] {
            assert_eq!(opcode(text), expected, "{text:?}");
        }
    }

    /// A listing begins with the image's path, which may look like an instruction's address: Windows' `C:` and `D:` are
    /// hexadecimal. What follows is an instruction however far in it stands, as each system writes one.
    #[test]
    fn an_images_path_is_no_instruction() {
        let arm = code("arm64", &[(0x1000, 0x1004)]);
        let (elf, pe) =
            (code("x86_64", &[(0x1000, 0x1001)]), code("x86_64", &[(0x1_4000_1000, 0x1_4000_1001)]));
        for path in [
            r"C:\Users\RUNNER~1\AppData\Local\Temp\sapphire-fused-1-0\image",
            r"D:\a\sapphire\image",
            r"\\server\share\image",
            r"\\?\C:\image",
            "C:/image",
            "C:image",
            "/tmp/sapphire-fused-1-0/image",
            // What only a Mac or Linux lets a path hold.
            "/tmp/c:\tb/image",
            "/tmp/ c: \tb: \tc/image",
            "c:\tb/image",
            "c: \tb/image",
            " c/image",
            "1000:\tret/image",
        ] {
            for (code, system, name, instruction) in [
                (&arm, "mach-o arm64", "0000000000001000 <_main>:", "    1000:      \tret"),
                (&elf, "elf64-x86-64", "0000000000001000 <main>:", "    1000:      \tretq"),
                (&pe, "coff-x86-64", "0000000140001000 <.text>:", "140001000:     \tretq"),
            ] {
                let header = format!("{path}:\tfile format {system}");
                let lines = ["", &header, "", "Disassembly of section .text:", "", name, instruction];
                assert_eq!(list(code, &lines).unwrap(), (Vec::new(), Vec::new()), "{header:?}");
            }
        }
        // It comes first or not at all: afterwards it would stand in an instruction's place.
        for text in ["C:\\image:\tfile format coff-x86-64", " c:\\image:\tfile format coff-x86-64"] {
            let lines = ["1000:\tnop", text, "1008:\tret"];
            assert!(list(&code("arm64", &[(0x1000, 0x100c)]), &lines).is_err(), "{text:?}");
        }
    }

    /// x86-64's instructions have no one length, so no gap need show that a line was passed over.
    #[test]
    fn a_line_of_no_known_kind_is_refused() {
        let code = code("x86_64", &[(0x1000, 0x1008)]);
        let whole = [
            "",
            "image:\tfile format coff-x86-64",
            "",
            "Disassembly of section .text:",
            "",
            "0000000000001000 <.text>:",
            "1000:     \tnop",
            "1001:     \tvfmadd231ss\t%xmm1, %xmm2, %xmm0",
            "                                # xmm0 = (xmm2 * xmm1) + xmm0",
            "",
            "0000000000001006 <a::b<c: d>>:",
            "1006:     \tnop",
            "1007:     \tretq",
        ];
        assert_eq!(list(&code, &whole).unwrap(), (vec![(0x1001, "vfmadd231ss".to_owned())], vec![]));
        for damaged in [
            "1001:",
            "1001",
            "1001:     vfmadd231ss",
            "1001\tvfmadd231ss\t%xmm1, %xmm2, %xmm0",
            "10g1:     \tvfmadd231ss\t%xmm1, %xmm2, %xmm0",
            "+1001:     \tvfmadd231ss\t%xmm1, %xmm2, %xmm0",
            ":     \tvfmadd231ss\t%xmm1, %xmm2, %xmm0",
            "\tvfmadd231ss\t%xmm1, %xmm2, %xmm0",
            "0000000000001000 <.text>",
            "0000000000001000 .text:",
            "main <.text>:",
            "Disassembly of section .te",
            "C:\\image:\tfile format coff-x86-64",
            "...",
        ] {
            let mut lines = whole;
            lines[7] = damaged;
            let error = list(&code, &lines).unwrap_err().to_string();
            assert!(error.contains(&format!("{damaged:?}")), "{damaged:?}: {error}");
        }
    }

    /// A listing with a gap, one cut short, and one without a section have each passed something over.
    #[test]
    fn code_that_was_passed_over_is_refused() {
        let arm = code("arm64", &[(0x1000, 0x1008)]);
        list(&arm, &["1000:\tnop", "1004:\tret"]).unwrap();
        assert!(list(&arm, &["1000:\tnop"]).is_err(), "cut short");
        assert!(list(&arm, &["1004:\tret"]).is_err(), "begins late");
        assert!(list(&arm, &["1000:\tnop", "1004:\tret", "1008:\tret"]).is_err(), "runs on");
        assert!(
            list(&code("arm64", &[(0x1000, 0x1008), (0x2000, 0x2004)]), &["1000:\tnop", "1004:\tret"])
                .is_err()
        );
        assert!(list(&code("arm64", &[(0x1000, 0x100c)]), &["1000:\tnop", "1008:\tret"]).is_err(), "a gap");
        assert!(list(&code("arm64", &[(0x1000, 0x1010)]), &["1000:\tnop", "\t\t...", "100c:\tret"]).is_err());
        let x86 = code("x86_64", &[(0x1000, 0x1020)]);
        assert!(list(&x86, &["1000:\tnop", "1010:\tretq", "1011:\tretq"]).is_err(), "longer than any is");
    }

    /// Data before a function on x86-64 takes its first bytes, and what fuses there is found all the same, whether the
    /// symbols say how long the function is or not.
    #[test]
    fn a_function_after_data_is_read_from_its_start() {
        for sim_step in ["FUNC 1180 8 0 sim_step", "PUBLIC 1180 0 sim_step"] {
            let report = read_desync(sim_step, |id| id).unwrap();
            let [site] = &report.fused[..] else { panic!("{sim_step}: {:?}", report.fused) };
            assert_eq!((site.opcode.as_str(), site.address), ("vfmadd231ss", 0x1180));
            assert_eq!(site.frames, [Frame::named("sim_step")]);
            assert_eq!(report.undecoded, []);
        }
        // Without the name nothing says that code starts there.
        assert_eq!(read_desync("FUNC 117c 1 0 _start", |id| id).unwrap().fused, []);
    }

    /// A `.sym` says which link it's of, as a dSYM or a PDB does.
    #[test]
    fn a_sym_of_another_link_is_refused() {
        let other = |id: String| id.replace(|c: char| c != '0', "0");
        let error = read_desync("FUNC 1180 8 0 sim_step", other).unwrap_err();
        assert!(format!("{error:#}").contains("the symbols come from another link"), "{error:#}");
    }

    /// Whose code fuses hangs on the inlined calls, so the report says where they can't be read, and holds the rest.
    #[test]
    fn a_pdb_with_calls_that_cant_be_read_says_so() {
        let dir = scratch("fused-damaged-pdb");
        let image = fixture("inlined.exe");
        let whole = read(&image, &fixture("inlined.pdb"), &tool()).unwrap();
        assert_eq!((&whole.fused[..], &whole.unread), (&[][..], &None));
        let damaged = damaged_pdb(&dir, BAD_ANNOTATION.0, BAD_ANNOTATION.1);
        let report = read(&image, &damaged, &tool()).unwrap();
        let unread = report.to_json()["unread"].as_str().unwrap_or_default().to_owned();
        assert!(unread.contains("whose inlined calls can't be read: 1"), "{unread}");
        assert_eq!((report.instructions, report.functions), (whole.instructions, whole.functions));
        fs::remove_dir_all(dir).unwrap();
    }

    /// An image reads the same whether or not it's stripped: a table its symbols call data is read as code is.
    #[test]
    fn a_table_among_an_unstripped_images_code_is_read_too() {
        let report = read_by("table.bin", "FUNC 117c 1 0 _start\nFUNC 1185 6 0 sim_step", |id| id).unwrap();
        let [site] = &report.fused[..] else { panic!("{:?}", report.fused) };
        assert_eq!(
            (site.opcode.as_str(), &site.frames[..]),
            ("vfmadd231ss", &[Frame::named("sim_step")][..])
        );
        assert_eq!((report.undecoded.len(), report.instructions), (8, 11));
    }

    /// Reads `tests/fixtures/desync.bin` by a `.sym` of `record` and of the ID that `id` makes of its own.
    fn read_desync(record: &str, id: impl Fn(String) -> String) -> anyhow::Result<Report> {
        read_by("desync.bin", &format!("FUNC 117d 1 0 blob_end\n{record}"), id)
    }

    /// Microsoft's linker needn't name an import's thunk, so what calls one is found by where the thunk jumps.
    #[test]
    fn a_call_through_an_imports_thunk_is_found_whether_its_named_or_not() {
        let program = "FUNC 1000 b 0 entry\nFUNC 1010 5 0 calls_it\nFUNC 1020 6 0 forwards";
        let calls = |records: &str| -> Vec<(u64, String)> {
            let report = read_by("thunk.exe", records, |id| id).unwrap();
            assert!(report.fused.iter().all(|site| site.opcode == "fmaf"), "{:?}", report.fused);
            let name = |site: &Site| site.frames.first().map_or("", |frame| &frame.function).to_owned();
            report.fused.iter().map(|site| (site.address, name(site))).collect()
        };
        let (calls_it, forwards) = ((0x1010, "calls_it".to_owned()), (0x1020, "forwards".to_owned()));
        // With no name it's nobody's, and is said rather than hidden.
        let thunk = (0x1030, String::new());
        assert_eq!(calls(program), [calls_it.clone(), forwards.clone(), thunk]);
        let named = format!("{program}\nPUBLIC 1030 0 fmaf");
        assert_eq!(calls(&named), [calls_it.clone(), forwards.clone()]);
        // `entry` calls `forwards`, which is a function and no thunk whether or not its length is known.
        let public = named.replace("FUNC 1020 6 0", "PUBLIC 1020 0");
        assert_eq!(calls(&public), [calls_it, forwards]);
    }

    fn read_by(image: &str, records: &str, id: impl Fn(String) -> String) -> anyhow::Result<Report> {
        let image = fixture(image);
        let bytes = crate::read(&image)?;
        let own = crate::identity(&Binary::parse(&bytes, &image)?, &bytes, &image)?.to_string();
        let dir = scratch(&format!("fixture-{:?}", std::thread::current().id()));
        let symbols = dir.join("fixture.sym");
        let text = format!("MODULE Linux x86_64 {} fixture\n{records}\n", id(own));
        fs::write(&symbols, text)?;
        let report = read(&image, &symbols, &tool());
        fs::remove_dir_all(dir)?;
        report
    }

    /// Each start no instruction was read at is read again up to the next one, in place of what was read there.
    #[test]
    fn what_was_read_out_of_step_is_read_again() {
        let code = code("x86_64", &[(0x1000, 0x1018), (0x2000, 0x2008)]);
        let starts = vec![0x1000, 0x1004, 0x1008, 0x100c, 0x1010, 0x1016, 0x2000, 0x2007, 0x3000];
        let mut listing = Listing::new(&code, &code.sections, starts);
        for line in [
            "1000:\tnop",
            "1002:\tmovabsq\t$0x1, %rax",
            "100c:\tnop",
            "100e:\tvfmadd231ss\t%xmm1, %xmm2, %xmm0",
            "1013:\t(bad)",
            "1014:\tvfmadd231ps\t%xmm1, %xmm2, %xmm0",
            "2000:\tinsertps\t$0x30, -0x1dca57(%rip), %xmm3 # xmm3 = xmm3[0,1,2],mem[0]",
            "                                                # 0x7938",
        ] {
            listing.line(line).unwrap();
        }
        listing.finish().unwrap();
        let missed =
            [(0x1004, 0x1008), (0x1008, 0x100c), (0x1010, 0x1016), (0x1016, 0x1018), (0x2007, 0x2008)];
        assert_eq!(listing.missed(), missed);

        let range = [(0x1010, 0x1016)];
        let mut again = Listing::new(&code, &range, vec![0x1010]);
        again.line("1010:\tvfnmadd213sd\t%xmm1, %xmm2, %xmm0").unwrap();
        again.finish().unwrap();
        listing.replace(range[0], again);
        let opcodes: Vec<_> =
            listing.fused.iter().map(|(address, opcode)| (*address, opcode.as_str())).collect();
        assert_eq!(opcodes, [(0x100e, "vfmadd231ss"), (0x1010, "vfnmadd213sd")]);
        assert_eq!(listing.undecoded, []);
        // What reads as nothing from its own start is refused.
        assert!(Listing::new(&code, &range, vec![0x1010]).finish().is_err());
    }

    /// Straight, through a stub and through the loader's slot, called or jumped to.
    #[test]
    fn calls_of_a_helper_are_followed() {
        let code = code("x86_64", &[(0x1000, 0x1018), (0x2000, 0x2020)]);
        let lines = [
            "1000:\tcallq\t0x2010 <fmaf@plt>",
            "1005:\tjmp\t0x2010 <fmaf@plt>",
            "100a:\tcallq\t*0x1ff0(%rip)            # 0x3000 <fmaf>",
            "1010:\tcallq\t0x2000 <sinf@plt>",
            "1015:\tnopw\t(%rax)",
            "2000:\tjmpq\t*0x2000(%rip)            # 0x3008 <sinf>",
            "2006:\tpushq\t$0x0",
            "200b:\tjmp\t0x2000",
            "2010:\tjmpq\t*0x2000(%rip)            # 0x3000 <fmaf>",
            "2016:\tpushq\t$0x1",
            "201b:\tjmp\t0x2000",
        ];
        let fmaf = |address| (address, "fmaf".to_owned());
        assert_eq!(list(&code, &lines).unwrap().0, [fmaf(0x1000), fmaf(0x1005), fmaf(0x100a)]);

        // GNU ld's `.plt.got`, whose stubs are 8 bytes: neither of two is the other.
        let mut code = self::code("x86_64", &[(0x1000, 0x100a), (0x2000, 0x2010)]);
        code.stubs = vec![Stubs { start: 0x2000, end: 0x2010, each: 8 }];
        let lines = [
            "1000:\tcallq\t0x2000 <sinf@plt>",
            "1005:\tcallq\t0x2008 <fmaf@plt>",
            "2000:\tjmpq\t*0x2000(%rip)            # 0x3008 <sinf>",
            "2006:\tnop",
            "2008:\tjmpq\t*0x2000(%rip)            # 0x3000 <fmaf>",
            "200e:\tnop",
        ];
        assert_eq!(list(&code, &lines).unwrap().0, [fmaf(0x1005)]);

        // Which it is, the section says.
        let mut section = goblin::elf::SectionHeader { sh_addr: 0x2000, sh_size: 0x10, ..Default::default() };
        for (size, each) in [(8, 8), (16, 16), (0, 16)] {
            section.sh_entsize = size;
            assert_eq!(Stubs::of(".plt.got", &section), Some(Stubs { start: 0x2000, end: 0x2010, each }));
        }
        assert_eq!(Stubs::of(".text", &section), None);
    }

    /// What multiplies and adds with two roundings, or with whole numbers, is no finding.
    #[test]
    fn what_rounds_twice_isnt_fused() {
        for opcode in
            ["fmul", "fadd.4s", "fmulx", "mla.4s", "madd", "fmov", "fmax", "frecpe", "sdot", "smopa", "faddp"]
        {
            assert!(!fuses(opcode, false), "{opcode}");
        }
        for opcode in
            ["mulss", "vmulps", "vaddsubps", "vpmaddwd", "vpdpbusd", "vfixupimmps", "tdpbssd", "vdpps"]
        {
            assert!(!fuses(opcode, true), "{opcode}");
        }
    }

    #[test]
    fn a_helper_is_known_by_each_platforms_name() {
        for (name, helped) in [
            ("_fmaf", Some("fmaf")),
            ("fma", Some("fma")),
            ("fmaf@GLIBC_2.2.5", Some("fmaf")),
            ("__imp_fmal", Some("fmal")),
            ("compiler_builtins::math::fmaf", Some("fmaf")),
            ("fmax", None),
            ("fmaxf", None),
            ("audio::mix::fma", None),
        ] {
            assert_eq!(helper(name).as_deref(), helped, "{name}");
        }
    }
}
