//! What Jolt and the bridge are compiled with: one list for both, for every target and every profile.
//!
//! The numbers a step gives depend on this list. Two builds of one architecture with it give the same bytes.
//! [`check`] reads the finished command line, since `CXXFLAGS` from the environment comes after ours and the
//! last word wins. It can't see what a compiler takes from anywhere else: MSVC's `CL` variable, or a
//! configuration file of Clang's.

use std::ffi::OsString;
use std::path::Path;

/// Preprocessor definitions. `src/lib.rs` holds what the built library says it was built with to its own
/// constants, so a change here fails until it's made there too.
pub const DEFINITIONS: &[(&str, Option<&str>)] = &[
    // Positions in f64. Velocities, rotations and shapes stay f32.
    ("JPH_DOUBLE_PRECISION", None),
    // No `rsqrte`, `rcp` or fused shortcuts, which differ between CPUs, and Jolt's own sine and cosine.
    ("JPH_CROSS_PLATFORM_DETERMINISTIC", None),
    ("JPH_OBJECT_LAYER_BITS", Some("64")),
    // Apple's cores have 128-byte lines. One value for every target keeps the layouts the same.
    ("JPH_CACHE_LINE_SIZE", Some("128")),
    // Turns `patches/broadphase-reserve.patch` on.
    ("JPH_BROADPHASE_RESERVE", None),
    // The C library's `assert`. Jolt's own asserts are off because nothing here turns them on.
    ("NDEBUG", None),
];

/// x86-64's definitions beside its flags: Jolt's own names for the instructions, since MSVC has no macro for
/// SSE4.2.
const X86_64_DEFINITIONS: [&str; 2] = ["JPH_USE_SSE4_1", "JPH_USE_SSE4_2"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compiler {
    /// Clang, Apple's and the NDK's.
    Clang,
    Gnu,
    Msvc,
    /// Clang with MSVC's command line.
    ClangCl,
}

impl Compiler {
    pub fn of(tool: &cc::Tool) -> Self {
        if tool.is_like_clang_cl() {
            Self::ClangCl
        } else if tool.is_like_msvc() {
            Self::Msvc
        } else if tool.is_like_clang() {
            Self::Clang
        } else {
            Self::Gnu
        }
    }

    /// Takes MSVC's command line and makes a `.lib`.
    pub fn is_msvc(self) -> bool {
        matches!(self, Self::Msvc | Self::ClangCl)
    }
}

/// Our flags, in order. Contraction (`a * b + c` rounded once) is off, and the flag that turns it off comes
/// after `-ffp-model=precise`, which turns it back on.
///
/// Under Clang the source still has a say. Jolt puts `#pragma float_control(precise, on, push)` around the
/// constructor of `EPAConvexHullBuilder::Triangle`, and that allows contraction inside it whatever the flags are.
/// Nothing there fuses today. `tests/fused.rs`, which reads the library's instructions, is what proves it.
pub fn flags(compiler: Compiler, arch: &str, vendor: &str) -> Vec<&'static str> {
    let mut flags: Vec<&str> = match compiler {
        Compiler::Clang => vec![
            "-fno-exceptions",
            "-fno-rtti",
            "-fno-lto",
            "-pthread",
            // Clang warns that the second flag overrides part of the first, which is the point.
            "-Wno-unknown-warning-option",
            "-Wno-overriding-option",
            "-Wno-overriding-t-option",
            "-ffp-model=precise",
            "-ffp-contract=off",
        ],
        Compiler::Gnu => vec![
            "-fno-exceptions",
            "-fno-rtti",
            "-fno-lto",
            "-pthread",
            // False alarms, which Jolt's own build turns off too.
            "-Wno-stringop-overflow",
            "-Wno-psabi",
            "-fno-fast-math",
            "-ffp-contract=off",
        ],
        // No `/EH` flag: exceptions are off until one turns them on.
        Compiler::Msvc => {
            vec!["/GR-", "/wd4577", "/GL-", "/Zc:__cplusplus", "/bigobj", "/fp:precise", "/fp:except-"]
        }
        Compiler::ClangCl => vec![
            "/GR-",
            "/Zc:__cplusplus",
            "-fno-lto",
            "-Wno-unknown-warning-option",
            "-Wno-overriding-option",
            "/fp:precise",
            "/clang:-ffp-contract=off",
        ],
    };
    if vendor == "apple" {
        // C++17's aligned `new`, which Clang leaves out for the macOS versions before it.
        flags.insert(0, "-faligned-allocation");
    }
    if arch == "x86_64" {
        // SSE4.2 and POPCNT, and neither AVX nor FMA. MSVC takes the intrinsics without a flag.
        if compiler != Compiler::Msvc {
            flags.splice(0..0, ["-msse4.2", "-mpopcnt"]);
        }
        let define = if compiler.is_msvc() {
            ["/DJPH_USE_SSE4_1", "/DJPH_USE_SSE4_2"]
        } else {
            ["-DJPH_USE_SSE4_1", "-DJPH_USE_SSE4_2"]
        };
        flags.splice(0..0, define);
    }
    flags
}

/// The flags that put a header of `cpp` ahead of every file, for the compilers that need one. `cpp` is the folder's
/// path.
pub fn header(compiler: Compiler, cpp: &Path) -> Vec<OsString> {
    match compiler {
        Compiler::Gnu => vec!["-include".into(), cpp.join("gcc10.h").into()],
        Compiler::Msvc => {
            let mut flag = OsString::from("/FI");
            flag.push(cpp.join("no_contract.h"));
            vec![flag]
        }
        Compiler::Clang | Compiler::ClangCl => Vec::new(),
    }
}

/// Refuses a command line that would compute something else than [`flags`] says. That's fused operations on, another
/// instruction set, maths that isn't IEEE 754's, a definition Jolt or the compiler gives a meaning, a flag that
/// takes one of ours back, or one whose meaning can't be read here, such as a file of flags. `args` is all the
/// compiler is given but its own path.
pub fn check(compiler: Compiler, arch: &str, args: &[String]) -> Result<(), String> {
    let mut contracts = compiler != Compiler::Msvc;
    let mut includes_no_contract = false;
    let mut defined = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        // Each compiler takes `/` and `-` for MSVC's flags, and clang-cl hides GNU's behind `/clang:`.
        let flag = arg.strip_prefix("/clang:").or_else(|| arg.strip_prefix("-clang:")).unwrap_or(arg);
        let flag = if compiler.is_msvc() {
            flag.strip_prefix('/').map_or(flag.to_owned(), |rest| format!("-{rest}"))
        } else {
            flag.to_owned()
        };
        let mut shown = arg.clone();
        let fits = match flag.as_str() {
            "-ffp-contract=off" => {
                contracts = false;
                true
            }
            "-ffp-model=precise" | "-fp:precise" => {
                contracts = compiler != Compiler::Msvc;
                true
            }
            // The path after it isn't a flag, though it may start with MSVC's `/`.
            "-I" | "-external:I" | "-imsvc" if compiler.is_msvc() => {
                args.next();
                true
            }
            // An architecture's name can stand for a newer CPU, as `x86_64h` does.
            "-arch" | "-target" => {
                let target = args.next().map_or("", String::as_str);
                shown = format!("{arg} {target}");
                is_arch(target, arch)
            }
            "-include" if compiler == Compiler::Gnu => {
                let header = args.next().map_or("", String::as_str);
                shown = format!("{arg} {header}");
                is_file(header, "gcc10.h")
            }
            _ if compiler.is_msvc() && flag.starts_with("-FI") => {
                let ours = is_file(&flag[3..], "no_contract.h");
                includes_no_contract |= ours;
                ours
            }
            _ if flag.starts_with("--target=") => is_arch(&flag["--target=".len()..], arch),
            _ if flag.starts_with("-D") => defines(&flag[2..], arch, &mut defined),
            // Hands the preprocessor what's between the commas.
            _ if flag.starts_with("-Wp,") => flag[4..].split(',').all(|part| {
                !refused(compiler, part)
                    && part
                        .strip_prefix("-D")
                        .is_none_or(|definition| defines(definition, arch, &mut defined))
            }),
            _ => !refused(compiler, &flag),
        };
        if !fits {
            return Err(format!(
                "the compiler is given {shown}, which can change what Jolt computes or how it's built. Take it out \
                 of CXX and CXXFLAGS, or out of build/flags.rs"
            ));
        }
    }
    if contracts {
        return Err(
            "fused multiply-adds are on: `-ffp-contract=off` must be the last flag about them".to_owned()
        );
    }
    if compiler == Compiler::Msvc && !includes_no_contract {
        return Err("cpp/no_contract.h isn't included, so MSVC may fuse multiply-adds".to_owned());
    }
    Ok(())
}

fn is_file(path: &str, name: &str) -> bool {
    Path::new(path).file_name().is_some_and(|file| file == name)
}

/// Whether a target, or the architecture it starts with, is `arch` as Rust names it and no more.
fn is_arch(target: &str, arch: &str) -> bool {
    let name = target.split('-').next().unwrap_or_default();
    name == arch || (arch == "aarch64" && name == "arm64")
}

/// Whether a definition may be there: one of ours, once, or one that neither Jolt nor the compiler reads. An empty
/// one is in the next argument, out of sight here.
fn defines(definition: &str, arch: &str, defined: &mut Vec<String>) -> bool {
    let (name, value) =
        definition.split_once('=').map_or((definition, None), |(name, value)| (name, Some(value)));
    if name.starts_with("JPH_") {
        let ours = DEFINITIONS.contains(&(name, value))
            || (arch == "x86_64" && value.is_none() && X86_64_DEFINITIONS.contains(&name));
        let again = defined.iter().any(|earlier| earlier == name);
        defined.push(name.to_owned());
        return ours && !again;
    }
    // `__AVX2__` and its like are how Jolt finds the instructions it may use. `__STDC_` ones ask the C library's
    // headers for names.
    !name.is_empty() && (!name.starts_with("__") || name.starts_with("__STDC_"))
}

/// The `-m` flags a build has: ours for x86-64, and what cc adds for the word's size, Apple's oldest system and
/// frame pointers. Any other can change the instructions, and there are too many to name.
const MACHINE: [&str; 4] = ["-m64", "-msse4.2", "-mpopcnt", "-mno-omit-leaf-frame-pointer"];
const MACHINE_STARTS: [&str; 3] =
    ["-mmacosx-version-min=", "-miphoneos-version-min=", "-mios-simulator-version-min="];

fn refused(compiler: Compiler, flag: &str) -> bool {
    const EXACT: [&str; 18] = [
        // Maths by looser rules than IEEE 754's.
        "-ffast-math",
        "-Ofast",
        "--optimize=fast",
        "-funsafe-math-optimizations",
        "-fassociative-math",
        "-freciprocal-math",
        "-ffinite-math-only",
        "-fno-honor-nans",
        "-fno-honor-infinities",
        "-fno-signed-zeros",
        "-fapprox-func",
        "-fno-protect-parens",
        "-fsingle-precision-constant",
        "-frounding-math",
        "-frtti",
        // Definitions taken away, all at once.
        "-undef",
        // More flags in the next argument, and a header ahead of ours.
        "-Xpreprocessor",
        "--include",
    ];
    const STARTS: [&str; 25] = [
        // `check` takes the two that are ours.
        "-ffp-contract",
        "-ffp-model",
        "-ffp-eval-method",
        "-ffp-exception-behavior",
        "-fexcess-precision",
        "-fdenormal-fp-math",
        "-fcx-",
        "-fcomplex-arithmetic",
        // OpenCL's, which Clang takes for C++ too.
        "-cl-",
        "-fveclib",
        "-flto",
        "-U",
        "--define-macro",
        "--undefine-macro",
        "-include",
        "--include=",
        "-imacros",
        "--imacros",
        "-Xclang",
        "-Xarch_",
        "-fplugin",
        "-fpass-plugin",
        "--config",
        "-specs",
        "--specs",
    ];
    const MSVC_EXACT: [&str; 4] = ["-GL", "-GR", "-Qfast_transcendentals", "-u"];
    // `-d2` hands the code generator flags Microsoft doesn't document.
    const MSVC_STARTS: [&str; 5] = ["-fp:", "-arch:", "-favor:", "-EH", "-d2"];

    let machine = (flag.starts_with("-m") || flag.starts_with("--machine"))
        && !MACHINE.contains(&flag)
        && !MACHINE_STARTS.iter().any(|start| flag.starts_with(start));
    // `-fexceptions`, `-fcxx-exceptions` and theirs.
    let exceptions = flag.starts_with("-f") && !flag.starts_with("-fno-") && flag.ends_with("-exceptions")
        || flag == "-fexceptions";
    let msvc = compiler.is_msvc()
        && flag != "-fp:except-"
        && (MSVC_EXACT.contains(&flag) || MSVC_STARTS.iter().any(|start| flag.starts_with(start)));
    // GCC reads `--fast-math` as `-ffast-math`, and so on for each.
    let long = flag.strip_prefix("--").is_some_and(|rest| refused(compiler, &format!("-f{rest}")));
    // A response file holds flags of its own.
    machine
        || exceptions
        || msvc
        || long
        || flag.starts_with('@')
        || EXACT.contains(&flag)
        || STARTS.iter().any(|start| flag.starts_with(start))
}
