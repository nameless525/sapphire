//! No fused operation is anywhere in the built library on arm64, whose compilers fuse `a * b + c` by default.
//! x86-64 has none to emit: the build gives it no `-mfma`, and refuses one (`build/flags.rs`).
//!
//! Nor does the library ask the system's C library for maths, which rounds as each system likes and on Windows by the
//! processor. That's read in a Mach-O or ELF archive for arm64 and in no other: Windows' objects give this test no
//! calls, and x86-64 doesn't run it. The callers in Windows' x86-64 game were read by hand on 2026-12-30, and Jolt
//! was none of them, but for `fmodf`, whose result is exact.
//!
//! It reads the instructions themselves, every word of code of the archive that was linked. The flag that turns
//! fusing off isn't enough: a pragma of Jolt's turns it back on for one constructor under Clang
//! (`flags::flags`). `SAPPHIRE_JOLT_SCAN=<archive>` scans another arm64 one, an iOS or Android build's.
#![cfg(target_arch = "aarch64")]

#[path = "../build/flags.rs"]
#[allow(dead_code, reason = "the build script uses the rest")]
mod flags;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use flags::Compiler;
use goblin::Object;
use goblin::archive::Archive;

/// A64's instructions that multiply and add with one rounding: a mask, the bits under it, and a name.
const FUSED: [(u32, u32, &str); 29] = [
    (0xff00_0000, 0x1f00_0000, "FMADD, FMSUB, FNMADD or FNMSUB"),
    (0xbfa0_fc00, 0x0e20_cc00, "FMLA (vector)"),
    (0xbfa0_fc00, 0x0ea0_cc00, "FMLS (vector)"),
    (0xbfe0_fc00, 0x0e40_0c00, "FMLA (vector, half)"),
    (0xbfe0_fc00, 0x0ec0_0c00, "FMLS (vector, half)"),
    (0xbf80_f400, 0x0f80_1000, "FMLA (by element)"),
    (0xbf80_f400, 0x0f80_5000, "FMLS (by element)"),
    (0xbfc0_f400, 0x0f00_1000, "FMLA (by element, half)"),
    (0xbfc0_f400, 0x0f00_5000, "FMLS (by element, half)"),
    (0xff80_f400, 0x5f80_1000, "FMLA (scalar by element)"),
    (0xff80_f400, 0x5f80_5000, "FMLS (scalar by element)"),
    (0xffc0_f400, 0x5f00_1000, "FMLA (scalar by element, half)"),
    (0xffc0_f400, 0x5f00_5000, "FMLS (scalar by element, half)"),
    (0xbfe0_fc00, 0x0e20_ec00, "FMLAL"),
    (0xbfe0_fc00, 0x0ea0_ec00, "FMLSL"),
    (0xbfe0_fc00, 0x2e20_cc00, "FMLAL2"),
    (0xbfe0_fc00, 0x2ea0_cc00, "FMLSL2"),
    (0xbfc0_f400, 0x0f80_0000, "FMLAL (by element)"),
    (0xbfc0_f400, 0x0f80_4000, "FMLSL (by element)"),
    (0xbfc0_f400, 0x2f80_8000, "FMLAL2 (by element)"),
    (0xbfc0_f400, 0x2f80_c000, "FMLSL2 (by element)"),
    (0xbf20_e400, 0x2e00_c400, "FCMLA"),
    (0xbfc0_9400, 0x2f40_1000, "FCMLA (by element, half)"),
    (0xbfc0_9400, 0x2f80_1000, "FCMLA (by element)"),
    // The steps of a reciprocal's and a root's estimate, `2 - a * b` and `(3 - a * b) / 2`.
    (0xbfa0_fc00, 0x0e20_fc00, "FRECPS"),
    (0xbfa0_fc00, 0x0ea0_fc00, "FRSQRTS"),
    (0xffa0_fc00, 0x5e20_fc00, "FRECPS (scalar)"),
    (0xffa0_fc00, 0x5ea0_fc00, "FRSQRTS (scalar)"),
    // Nothing here is built for SVE, so all of it counts rather than its own fused ones alone.
    (0x1e00_0000, 0x0400_0000, "SVE"),
];

/// The C library's maths whose last bits are its own. `fmod` isn't here: its result is exact.
const LIBRARY_MATHS: [&str; 23] = [
    "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "cbrt", "cos", "cosh", "exp", "exp2",
    "expm1", "hypot", "log", "log10", "log1p", "log2", "pow", "sin", "sinh", "tan", "tanh",
];

/// Whether `call` is one of those, for a `float` or wider too, or both of a sine and a cosine at once: GCC's
/// `sincosf`, and Apple's `__sincosf_stret`.
fn library_maths(call: &str) -> bool {
    let name = call.trim_start_matches('_');
    let name = name.strip_suffix("_stret").unwrap_or(name);
    let known = |name: &str| name == "sincos" || LIBRARY_MATHS.contains(&name);
    known(name) || name.strip_suffix(['f', 'l']).is_some_and(known)
}

fn fused(word: u32) -> Option<&'static str> {
    FUSED.iter().find(|(mask, bits, _)| word & mask == *bits).map(|&(_, _, name)| name)
}

#[derive(Default)]
struct Scan {
    objects: usize,
    words: usize,
    /// The objects with code that runs before `main`.
    early: Vec<String>,
    /// What was found, by object and instruction, with how many.
    found: BTreeMap<String, usize>,
}

/// Reads every word of every section of code in an archive of arm64 objects, and each object's calls out.
fn scan(archive: &Path) -> Scan {
    let bytes = fs::read(archive).unwrap_or_else(|error| panic!("{}: {error}", archive.display()));
    let parsed = Archive::parse(&bytes).unwrap();
    let mut scan = Scan::default();
    for index in 0..parsed.len() {
        let member = parsed.get_at(index).unwrap();
        let start = usize::try_from(member.offset).unwrap();
        let object = &bytes[start..start + member.size()];
        let name = member.extended_name();
        let (code, calls) = read_object(name, object);
        scan.objects += 1;
        // Mach-O's, ELF's and COFF's sections of such code's addresses.
        if [&b"__mod_init_func"[..], b".init_array", b".CRT$XC"].iter().any(|named| contains(object, named)) {
            // The compiler's objects are named `<hash>-<source>.o`.
            scan.early.push(name.rsplit('-').next().unwrap().split('.').next().unwrap().to_owned());
        }
        for section in code {
            assert_eq!(section.len() % 4, 0, "{name}: A64's instructions are words");
            for word in section.as_chunks::<4>().0 {
                scan.words += 1;
                if let Some(what) = fused(u32::from_le_bytes(*word)) {
                    *scan.found.entry(format!("{name}: {what}")).or_default() += 1;
                }
            }
        }
        for call in calls {
            if matches!(call.trim_start_matches('_'), "fma" | "fmaf" | "fmal") || library_maths(&call) {
                *scan.found.entry(format!("{name}: a call to {call}")).or_default() += 1;
            }
        }
    }
    scan
}

fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|window| window == part)
}

/// An object's sections of code, and the symbols it takes from elsewhere.
fn read_object<'a>(name: &str, object: &'a [u8]) -> (Vec<&'a [u8]>, Vec<String>) {
    match Object::parse(object).unwrap_or_else(|error| panic!("{name}: {error}")) {
        Object::Mach(goblin::mach::Mach::Binary(mach)) => {
            use goblin::mach::constants::{S_ATTR_PURE_INSTRUCTIONS, S_ATTR_SOME_INSTRUCTIONS, cputype};
            assert_eq!(mach.header.cputype(), cputype::CPU_TYPE_ARM64, "{name}");
            let mut code = Vec::new();
            for segment in &mach.segments {
                for section in segment {
                    let (section, data) = section.unwrap();
                    if section.flags & (S_ATTR_PURE_INSTRUCTIONS | S_ATTR_SOME_INSTRUCTIONS) != 0 {
                        code.push(data);
                    }
                }
            }
            let calls = mach
                .symbols()
                .map(Result::unwrap)
                .filter(|(_, symbol)| symbol.is_undefined())
                .map(|(name, _)| name.to_owned())
                .collect();
            (code, calls)
        }
        Object::Elf(elf) => {
            use goblin::elf::{header::EM_AARCH64, section_header::SHF_EXECINSTR};
            assert_eq!(elf.header.e_machine, EM_AARCH64, "{name}");
            let code = elf
                .section_headers
                .iter()
                .filter(|section| section.sh_flags & u64::from(SHF_EXECINSTR) != 0)
                .map(|section| &object[section.file_range().unwrap()])
                .collect();
            let calls = elf
                .syms
                .iter()
                .filter(|symbol| symbol.st_shndx == 0)
                .map(|symbol| elf.strtab.get_at(symbol.st_name).unwrap_or_default().to_owned())
                .collect();
            (code, calls)
        }
        Object::COFF(coff) => {
            use goblin::pe::{header::COFF_MACHINE_ARM64, section_table::IMAGE_SCN_CNT_CODE};
            assert_eq!(coff.header.machine, COFF_MACHINE_ARM64, "{name}");
            let code = coff
                .sections
                .iter()
                .filter(|section| section.characteristics & IMAGE_SCN_CNT_CODE != 0)
                .map(|section| {
                    let start = section.pointer_to_raw_data as usize;
                    &object[start..start + section.size_of_raw_data as usize]
                })
                .collect();
            (code, Vec::new())
        }
        _ => panic!("{name} isn't an object this test reads"),
    }
}

#[test]
fn the_library_fuses_nothing() {
    let archive = env::var_os("SAPPHIRE_JOLT_SCAN")
        .map_or_else(|| PathBuf::from(env!("SAPPHIRE_JOLT_ARCHIVE")), PathBuf::from);
    let scan = scan(&archive);
    // The bridge's seven files and Jolt's 121, and as much code as they come to.
    assert_eq!(scan.objects, 128, "{}", archive.display());
    assert!(scan.words > 200_000, "{} instructions in {}", scan.words, archive.display());
    assert_eq!(scan.found, BTreeMap::new(), "in {}", archive.display());
}

/// What Jolt runs before `main` is before the CPU is checked, and only stores constants. Another object here may
/// use an instruction an older x86-64 CPU lacks: look at its x86-64 code first (`late-tables.patch`).
#[test]
fn little_runs_before_main() {
    let mut early = scan(Path::new(env!("SAPPHIRE_JOLT_ARCHIVE"))).early;
    early.sort();
    let known =
        ["Body", "CollisionGroup", "CylinderShape", "PhysicsMaterial", "PhysicsSystem", "QuadTree", "Shape"];
    assert!(early.iter().all(|name| known.contains(&name.as_str())), "{early:?}");
    assert!(!early.is_empty(), "the scan finds none, and Jolt has some");
}

#[test]
fn a_call_of_the_c_librarys_maths_is_known() {
    // As Mach-O and ELF name them.
    for call in ["_sinf", "cos", "powl", "_atan2f", "expf", "___sincosf_stret", "sincos"] {
        assert!(library_maths(call), "{call}");
    }
    for call in ["_fmodf", "_floorf", "sqrtf", "_memcpy", "_cosine", "__ZN3JPH3SinEf"] {
        assert!(!library_maths(call), "{call}");
    }
}

/// Compiles the control with the library's own compiler and flags, and scans it the same way.
fn control(fuse: bool) -> Scan {
    let name = if fuse { "fuses" } else { "rounds_twice" };
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("jolt_{name}_{}", std::process::id()));
    fs::create_dir_all(&out).unwrap();
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .opt_level(3)
        .debug(false)
        .target(env!("SAPPHIRE_JOLT_TARGET"))
        .host(env!("SAPPHIRE_JOLT_TARGET"))
        .cargo_metadata(false)
        .inherit_rustflags(false)
        .out_dir(&out)
        .file(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fused.cpp"));
    let compiler = Compiler::of(&build.get_compiler());
    for flag in
        flags::flags(compiler, "aarch64", if cfg!(target_vendor = "apple") { "apple" } else { "unknown" })
    {
        build.flag(flag);
    }
    if fuse {
        // The file asks for it itself, over the flags: the environment's own come after any given here.
        build.define("FUSE", None);
    }
    build.try_compile(name).unwrap();
    let archive = if compiler.is_msvc() { format!("{name}.lib") } else { format!("lib{name}.a") };
    let scanned = scan(&out.join(archive));
    fs::remove_dir_all(&out).unwrap();
    scanned
}

/// The scan finds a fused operation where there is one: scalar and vector, `float` and `double`.
#[test]
fn the_scan_finds_a_control_that_fuses() {
    let fuses = control(true);
    assert_eq!(fuses.objects, 1);
    let found: Vec<&str> = fuses.found.keys().map(|key| key.split_once(": ").unwrap().1).collect();
    assert_eq!(found, ["FMADD, FMSUB, FNMADD or FNMSUB", "FMLA (vector)"]);
    assert_eq!(fuses.found.values().next(), Some(&2), "one in float and one in double: {:?}", fuses.found);

    // The same code under the library's flags alone.
    let rounds_twice = control(false);
    assert_eq!((rounds_twice.objects, rounds_twice.words > 10), (1, true));
    assert_eq!(rounds_twice.found, BTreeMap::new());
}

/// Words LLVM's assembler gave: each kind of fused instruction, and their neighbours that round twice or don't
/// round at all.
#[test]
fn each_kind_of_fused_instruction_is_known() {
    let fuse = [
        (0x1f02_0c20, "fmadd s0, s1, s2, s3"),
        (0x1f42_8c20, "fmsub d0, d1, d2, d3"),
        (0x1fe2_0c20, "fnmadd h0, h1, h2, h3"),
        (0x1f22_fc20, "fnmsub s0, s1, s2, s31"),
        (0x4e22_cc20, "fmla v0.4s, v1.4s, v2.4s"),
        (0x4e7d_cffe, "fmla v30.2d, v31.2d, v29.2d"),
        (0x0ea2_cc20, "fmls v0.2s, v1.2s, v2.2s"),
        (0x4e42_0c20, "fmla v0.8h, v1.8h, v2.8h"),
        (0x0ec2_0c20, "fmls v0.4h, v1.4h, v2.4h"),
        (0x4fa2_1820, "fmla v0.4s, v1.4s, v2.s[3]"),
        (0x4fc2_1820, "fmla v0.2d, v1.2d, v2.d[1]"),
        (0x0fa2_5020, "fmls v0.2s, v1.2s, v2.s[1]"),
        (0x4f32_1820, "fmla v0.8h, v1.8h, v2.h[7]"),
        (0x0f22_5020, "fmls v0.4h, v1.4h, v2.h[2]"),
        (0x5fa2_1820, "fmla s0, s1, v2.s[3]"),
        (0x5fc2_5820, "fmls d0, d1, v2.d[1]"),
        (0x5f32_1820, "fmla h0, h1, v2.h[7]"),
        (0x5f12_5020, "fmls h0, h1, v2.h[1]"),
        (0x4e22_ec20, "fmlal v0.4s, v1.4h, v2.4h"),
        (0x0ea2_ec20, "fmlsl v0.2s, v1.2h, v2.2h"),
        (0x6e22_cc20, "fmlal2 v0.4s, v1.4h, v2.4h"),
        (0x2ea2_cc20, "fmlsl2 v0.2s, v1.2h, v2.2h"),
        (0x4fb2_0820, "fmlal v0.4s, v1.4h, v2.h[7]"),
        (0x0f92_4020, "fmlsl v0.2s, v1.2h, v2.h[1]"),
        (0x6fb2_8020, "fmlal2 v0.4s, v1.4h, v2.h[3]"),
        (0x2f92_c020, "fmlsl2 v0.2s, v1.2h, v2.h[1]"),
        (0x6e82_cc20, "fcmla v0.4s, v1.4s, v2.4s, #90"),
        (0x6e42_dc20, "fcmla v0.8h, v1.8h, v2.8h, #270"),
        (0x6f82_5820, "fcmla v0.4s, v1.4s, v2.s[1], #180"),
        (0x6f62_3820, "fcmla v0.8h, v1.8h, v2.h[3], #90"),
        (0x4e22_fc20, "frecps v0.4s, v1.4s, v2.4s"),
        (0x4ee2_fc20, "frsqrts v0.2d, v1.2d, v2.2d"),
        (0x5e22_fc20, "frecps s0, s1, s2"),
        (0x5ee2_fc20, "frsqrts d0, d1, d2"),
        (0x65a2_0020, "fmla z0.s, p0/m, z1.s, z2.s"),
        (0x65e2_2020, "fmls z0.d, p0/m, z1.d, z2.d"),
        (0x65a2_8020, "fmad z0.s, p0/m, z1.s, z2.s"),
        (0x64aa_0020, "fmla z0.s, z1.s, z2.s[1]"),
    ];
    let mut kinds: Vec<&str> = fuse
        .iter()
        .map(|&(word, text)| fused(word).unwrap_or_else(|| panic!("{word:#010x} is {text}")))
        .collect();
    kinds.sort();
    kinds.dedup();
    assert_eq!(kinds.len(), FUSED.len(), "a kind no word here stands for");

    let others = [
        (0xd503_201f, "nop"),
        (0x1e22_0820, "fmul s0, s1, s2"),
        (0x1e62_2820, "fadd d0, d1, d2"),
        (0x6e22_dc20, "fmul v0.4s, v1.4s, v2.4s"),
        (0x4fa2_9820, "fmul v0.4s, v1.4s, v2.s[3]"),
        (0x4e22_dc20, "fmulx v0.4s, v1.4s, v2.4s"),
        (0x6e82_e420, "fcadd v0.4s, v1.4s, v2.4s, #90"),
        (0x4e22_d420, "fadd v0.4s, v1.4s, v2.4s"),
        (0x4ea2_d420, "fsub v0.4s, v1.4s, v2.4s"),
        (0x6e22_d420, "faddp v0.4s, v1.4s, v2.4s"),
        (0x4e22_f420, "fmax v0.4s, v1.4s, v2.4s"),
        (0x4ea2_c420, "fminnm v0.4s, v1.4s, v2.4s"),
        (0x6e22_e420, "fcmge v0.4s, v1.4s, v2.4s"),
        (0x6ea2_ec20, "facgt v0.4s, v1.4s, v2.4s"),
        (0x6e22_fc20, "fdiv v0.4s, v1.4s, v2.4s"),
        (0x6ea2_d420, "fabd v0.4s, v1.4s, v2.4s"),
        (0x4ea2_9420, "mla v0.4s, v1.4s, v2.4s"),
        (0x6ea2_9420, "mls v0.4s, v1.4s, v2.4s"),
        (0x6fa2_0020, "mla v0.4s, v1.4s, v2.s[1]"),
        (0x6f52_4020, "mls v0.8h, v1.8h, v2.h[1]"),
        (0x0e62_8020, "smlal v0.4s, v1.4h, v2.4h"),
        (0x6f52_2020, "umlal2 v0.4s, v1.8h, v2.h[1]"),
        (0x0f52_3020, "sqdmlal v0.4s, v1.4h, v2.h[1]"),
        (0x6fa2_d020, "sqrdmlah v0.4s, v1.4s, v2.s[1]"),
        (0x4fa2_d020, "sqrdmulh v0.4s, v1.4s, v2.s[1]"),
        (0x4fa2_e020, "sdot v0.4s, v1.16b, v2.4b[1]"),
        (0x6e82_9420, "udot v0.4s, v1.16b, v2.16b"),
        (0x9b02_0c20, "madd x0, x1, x2, x3"),
        (0x4ea1_d820, "frecpe v0.4s, v1.4s"),
        (0x6ea1_d820, "frsqrte v0.4s, v1.4s"),
        (0x6ea1_f820, "fsqrt v0.4s, v1.4s"),
        (0x6e22_1c20, "eor v0.16b, v1.16b, v2.16b"),
        (0x6e62_1c20, "bsl v0.16b, v1.16b, v2.16b"),
    ];
    for (word, text) in others {
        assert_eq!(fused(word), None, "{word:#010x} is {text}");
    }
}
