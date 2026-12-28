//! The library is built as these declarations expect, and a build that isn't is noticed: by what the library
//! says of itself, and by the build script's reading of its own command line.

#[path = "../build/flags.rs"]
#[allow(dead_code, reason = "the build script uses the rest")]
mod flags;

use flags::Compiler;
use sapphire_jolt_sys::{BuildInfo, EXPECTED_BUILD, Status, check_build, sj_build_info};

#[test]
fn the_library_is_built_as_expected() {
    check_build().unwrap();
    let mut info = BuildInfo::default();
    // SAFETY: `info` is a `BuildInfo`, which the check above holds to the library's own size.
    assert_eq!(unsafe { sj_build_info(&mut info) }, Status::OK);
    assert_eq!(info, EXPECTED_BUILD);
}

/// Every field, one at a time, so none is left out of the comparison.
#[test]
fn a_wrong_definition_or_size_is_named() {
    fn one_wrong(field: &str, change: impl Fn(&mut BuildInfo)) {
        let mut info = EXPECTED_BUILD;
        change(&mut info);
        let mismatch = info.check().expect_err(field);
        assert_eq!(mismatch.field, field, "{mismatch}");
        assert_eq!(mismatch.found, mismatch.expected ^ 1, "{mismatch}");
    }
    macro_rules! each {
        ($($field:ident)*) => {
            // Names every field, so a new one can't be forgotten here.
            let BuildInfo { $($field: _),* } = EXPECTED_BUILD;
            $(one_wrong(stringify!($field), |info| info.$field ^= 1);)*
        };
    }
    each! {
        version_id abi_version double_precision cross_platform_deterministic object_layer_bits cache_line_size
        broadphase_reserve asserts profiler debug_renderer object_stream fp_exceptions allocators_disabled
        cpp_exceptions rtti simd fused size_object_layer size_body_id size_body size_vec3 size_rvec3
        size_transformed_shape size_build_info size_memory size_world_config size_pose size_velocity size_body_desc
        size_step_report
    }
    assert_eq!(EXPECTED_BUILD.check(), Ok(()));
}

fn command_line(compiler: Compiler, arch: &str, extra: &[&str]) -> Vec<String> {
    let mut args: Vec<String> =
        flags::flags(compiler, arch, "unknown").iter().map(|&flag| flag.into()).collect();
    for (name, value) in flags::DEFINITIONS {
        args.push(value.map_or_else(|| format!("-D{name}"), |value| format!("-D{name}={value}")));
    }
    if compiler == Compiler::Msvc {
        args.push("/FIC:\\sapphire\\crates\\sapphire_jolt_sys\\cpp\\no_contract.h".into());
    }
    args.extend(extra.iter().map(|&arg| arg.into()));
    args
}

const COMPILERS: [Compiler; 4] = [Compiler::Clang, Compiler::Gnu, Compiler::Msvc, Compiler::ClangCl];

#[test]
fn our_own_command_lines_pass() {
    for compiler in COMPILERS {
        for arch in ["aarch64", "x86_64"] {
            // With what a shipping build adds, and cc's own.
            let extra: &[&str] = if compiler.is_msvc() {
                &["/d1trimfile:C:\\work", "-O2", "-MT"]
            } else {
                &["-ffile-prefix-map=/a=/b", "-O3"]
            };
            flags::check(compiler, &command_line(compiler, arch, extra)).unwrap();
        }
    }
}

/// `-ffp-model=precise` turns contraction back on, so a command line that ends with it fuses.
#[test]
fn contraction_must_be_off_last() {
    for (compiler, on) in [(Compiler::Clang, "-ffp-model=precise"), (Compiler::ClangCl, "/fp:precise")] {
        let error = flags::check(compiler, &command_line(compiler, "aarch64", &[on])).unwrap_err();
        assert!(error.contains("must be the last word"), "{error}");
    }
    let mut without = command_line(Compiler::Gnu, "aarch64", &[]);
    without.retain(|flag| flag != "-ffp-contract=off");
    assert!(flags::check(Compiler::Gnu, &without).is_err(), "GCC fuses by default");
    let mut without = command_line(Compiler::Msvc, "x86_64", &[]);
    without.retain(|flag| !flag.starts_with("/FI"));
    assert!(flags::check(Compiler::Msvc, &without).is_err());
    // The environment's own, which the workspace sets for some hosts.
    flags::check(Compiler::Clang, &command_line(Compiler::Clang, "aarch64", &["-ffp-contract=off"])).unwrap();
}

#[test]
fn a_flag_that_changes_the_results_or_the_build_is_refused() {
    for compiler in COMPILERS {
        for flag in [
            "-ffp-contract=fast",
            "-ffast-math",
            "-Ofast",
            "-march=native",
            "-mcpu=apple-m4",
            "-mfma",
            "-mavx2",
            "-flto",
            "-flto=thin",
            "-fexceptions",
            "-frtti",
            "-DJPH_ENABLE_ASSERTS",
            "-DJPH_PROFILE_ENABLED",
            "-DJPH_DEBUG_RENDERER",
            "-DJPH_OBJECT_LAYER_BITS=16",
            "-DJPH_CACHE_LINE_SIZE",
        ] {
            assert!(
                flags::check(compiler, &command_line(compiler, "x86_64", &[flag])).is_err(),
                "{compiler:?} {flag}"
            );
        }
    }
    for flag in ["/arch:AVX2", "/fp:fast", "/fp:contract", "/EHsc", "/GR", "/GL", "/DJPH_ENABLE_ASSERTS"] {
        assert!(
            flags::check(Compiler::Msvc, &command_line(Compiler::Msvc, "x86_64", &[flag])).is_err(),
            "{flag}"
        );
    }
}
