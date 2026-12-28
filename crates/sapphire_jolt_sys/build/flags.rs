//! What Jolt and the bridge are compiled with: one list for both, for every target and every profile.
//!
//! The numbers a step gives depend on this list. Two builds of one architecture with it give the same bytes.
//! [`check`] reads the finished command line, since `CXXFLAGS` from the environment comes after ours and the
//! last word wins.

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
        // No `/EH` flag: exceptions are off until one turns them on. The build adds `cpp/no_contract.h`.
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

/// Refuses a command line that would compute something else than [`flags`] says: fused operations on, another
/// instruction set, or a flag that takes one of ours back.
pub fn check(compiler: Compiler, args: &[String]) -> Result<(), String> {
    let mut contracts = compiler != Compiler::Msvc;
    let mut includes_no_contract = false;
    for arg in args {
        // Each compiler takes `/` and `-` for MSVC's flags, and clang-cl hides GNU's behind `/clang:`.
        let flag = arg.strip_prefix("/clang:").or_else(|| arg.strip_prefix("-clang:")).unwrap_or(arg);
        let flag = if compiler.is_msvc() {
            flag.strip_prefix('/').map_or(flag.to_owned(), |rest| format!("-{rest}"))
        } else {
            flag.to_owned()
        };
        match flag.as_str() {
            "-ffp-contract=off" | "-ffp-model=strict" => contracts = false,
            "-ffp-model=precise" | "-fp:precise" if compiler != Compiler::Msvc => contracts = true,
            _ if flag.starts_with("-FI") && flag.ends_with("no_contract.h") => includes_no_contract = true,
            _ if refused(&flag) => {
                return Err(format!(
                    "the compiler is given {arg}, which changes what Jolt computes or how it's built. Take it out \
                     of CXXFLAGS, or out of build/flags.rs"
                ));
            }
            _ => {}
        }
    }
    if contracts {
        return Err(
            "fused multiply-adds are on: `-ffp-contract=off` must be the last word on them".to_owned()
        );
    }
    if compiler == Compiler::Msvc && !includes_no_contract {
        return Err("cpp/no_contract.h isn't included, so MSVC may fuse multiply-adds".to_owned());
    }
    Ok(())
}

fn refused(flag: &str) -> bool {
    const EXACT: [&str; 11] = [
        "-ffast-math",
        "-Ofast",
        "-funsafe-math-optimizations",
        "-fassociative-math",
        "-freciprocal-math",
        "-ffinite-math-only",
        "-fexceptions",
        "-frtti",
        "-flto",
        "-GL",
        "-GR",
    ];
    const STARTS: [&str; 11] = [
        "-ffp-contract=",
        "-ffp-model=",
        "-fp:fast",
        "-fp:contract",
        "-flto=",
        "-march=",
        "-mcpu=",
        "-mfma",
        "-mavx",
        "-arch:",
        "-EH",
    ];
    if EXACT.contains(&flag) || STARTS.iter().any(|start| flag.starts_with(start)) {
        return true;
    }
    // A definition of Jolt's that isn't in our list, or is another value of one that is.
    let Some(definition) = flag.strip_prefix("-D") else {
        return false;
    };
    let (name, value) =
        definition.split_once('=').map_or((definition, None), |(name, value)| (name, Some(value)));
    name.starts_with("JPH_")
        && !DEFINITIONS.contains(&(name, value))
        && !(value.is_none() && X86_64_DEFINITIONS.contains(&name))
}
