//! The library is built as these declarations expect, and a build that isn't is noticed: by what the library
//! says of itself, and by the build script's reading of its own command line.

#[path = "../build/flags.rs"]
#[allow(dead_code, reason = "the build script uses the rest")]
mod flags;

use std::path::Path;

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
        size_step_report size_world_counts size_convex size_place size_field size_entry size_cast size_hit
    }
    assert_eq!(EXPECTED_BUILD.check(), Ok(()));
}

fn command_line(compiler: Compiler, arch: &str, extra: &[&str]) -> Vec<String> {
    let mut args: Vec<String> =
        flags::flags(compiler, arch, "unknown").iter().map(|&flag| flag.into()).collect();
    for (name, value) in flags::DEFINITIONS {
        args.push(value.map_or_else(|| format!("-D{name}"), |value| format!("-D{name}={value}")));
    }
    let header = flags::header(compiler, Path::new("/sapphire/crates/sapphire_jolt_sys/cpp"));
    args.extend(header.into_iter().map(|flag| flag.into_string().unwrap()));
    args.extend(extra.iter().map(|&arg| arg.into()));
    args
}

const COMPILERS: [Compiler; 4] = [Compiler::Clang, Compiler::Gnu, Compiler::Msvc, Compiler::ClangCl];

fn check(compiler: Compiler, arch: &str, extra: &[&str]) -> Result<(), String> {
    flags::check(compiler, arch, &command_line(compiler, arch, extra))
}

/// What cc 1.10 puts before our flags, by platform, and what a shipping build puts after them.
#[test]
fn our_own_command_lines_pass() {
    let mac = ["-O3", "-ffunction-sections", "-fPIC", "-gdwarf-2", "-fno-omit-frame-pointer"];
    let gnu = ["-O3", "-ffunction-sections", "-fdata-sections", "-fPIC", "-g", "-fno-omit-frame-pointer"];
    let frames = "-mno-omit-leaf-frame-pointer";
    let remap = ["-ffile-prefix-map=/a=/b", "-fdebug-prefix-map=/a=/b"];
    let sdk = ["-isysroot", "/Xcode.app/MacOSX.sdk"];
    for (compiler, arch, sets) in [
        (
            Compiler::Clang,
            "aarch64",
            &[&mac[..], &sdk, &["--target=arm64-apple-macosx", "-mmacosx-version-min=14.0"], &[frames]][..],
        ),
        (Compiler::Clang, "x86_64", &[&mac, &["-m64", "--target=x86_64-apple-macosx"], &[frames]]),
        (Compiler::Clang, "aarch64", &[&mac, &["--target=arm64-apple-ios", "-miphoneos-version-min=17.0"]]),
        (
            Compiler::Clang,
            "aarch64",
            &[&mac, &["--target=arm64-apple-ios-simulator", "-mios-simulator-version-min=17.0"]],
        ),
        (Compiler::Clang, "aarch64", &[&gnu, &["-DANDROID", "--target=aarch64-linux-android30"], &remap]),
        (Compiler::Clang, "x86_64", &[&gnu, &["-DANDROID", "-m64", frames], &remap]),
        (Compiler::Clang, "x86_64", &[&gnu, &["-m64", "--target=x86_64-unknown-linux-gnu"]]),
        (Compiler::Gnu, "x86_64", &[&gnu, &["-m64", frames], &remap]),
        (Compiler::Gnu, "aarch64", &[&gnu, &["-arch", "arm64"], &remap]),
        (
            Compiler::Msvc,
            "x86_64",
            &[&["-nologo", "-MT", "-O2", "-Z7", "-Brepro", "/jumptablerdata", "/d1trimfile:C:\\work"]],
        ),
        (Compiler::Msvc, "aarch64", &[&["-nologo", "-MD", "-O2", "-Brepro"]]),
        (
            Compiler::ClangCl,
            "x86_64",
            &[&["-nologo", "-MD", "-O2", "-Brepro", "-m64", "--target=x86_64-pc-windows-msvc"]],
        ),
        (Compiler::ClangCl, "aarch64", &[&["-MD", "-O2", "--target=aarch64-pc-windows-msvc"]]),
    ] {
        check(compiler, arch, &sets.concat()).unwrap();
    }
}

/// `-ffp-model=precise` turns contraction back on, so a command line that ends with it fuses.
#[test]
fn contraction_must_be_off_last() {
    for (compiler, on) in [(Compiler::Clang, "-ffp-model=precise"), (Compiler::ClangCl, "/fp:precise")] {
        let error = check(compiler, "aarch64", &[on]).unwrap_err();
        assert!(error.contains("must be the last flag"), "{error}");
    }
    let mut without = command_line(Compiler::Gnu, "aarch64", &[]);
    without.retain(|flag| flag != "-ffp-contract=off");
    assert!(flags::check(Compiler::Gnu, "aarch64", &without).is_err(), "GCC fuses by default");
    let mut without = command_line(Compiler::Msvc, "x86_64", &[]);
    without.retain(|flag| !flag.starts_with("/FI"));
    assert!(flags::check(Compiler::Msvc, "x86_64", &without).is_err());
    // The environment's own, which the workspace sets for some hosts.
    check(Compiler::Clang, "aarch64", &["-ffp-contract=off"]).unwrap();
}

/// Someone's own `CXXFLAGS`, which change nothing here.
#[test]
fn a_harmless_flag_passes() {
    const GNU: &[&[&str]] = &[
        &["-O2"],
        &["-O0"],
        &["-g"],
        &["-ggdb3"],
        &["-Wall"],
        &["-Wextra", "-Wno-error"],
        &["-I/opt/include"],
        &["-I", "/opt/include"],
        &["-isystem", "/opt/include"],
        &["--sysroot=/opt/sysroot"],
        &["--sysroot", "/opt/sysroot"],
        &["-isysroot", "/Xcode.app/MacOSX.sdk"],
        &["-fPIC"],
        &["-pipe"],
        &["-pthread"],
        &["-fno-strict-aliasing"],
        &["-fno-math-errno"],
        &["-fstack-protector-strong"],
        &["-fcolor-diagnostics"],
        &["-fno-exceptions"],
        &["-fno-omit-frame-pointer"],
        &["-MMD"],
        &["-DNDEBUG"],
        &["-DMY_OWN=1"],
        &["-D_FORTIFY_SOURCE=2", "-Wp,-D_GLIBCXX_ASSERTIONS", "-D__STDC_FORMAT_MACROS"],
    ];
    const MSVC: &[&[&str]] = &[
        &["/O2"],
        &["-O2"],
        &["/Zi"],
        &["/W4"],
        &["-Wall"],
        &["/MP"],
        &["/IC:\\include"],
        &["/I", "C:\\include"],
        // A path that looks like `/U`, from clang-cl on another system than Windows.
        &["-I", "/Unix/include"],
        &["/utf-8"],
        &["/DMY_OWN=1"],
    ];
    for arch in ["aarch64", "x86_64"] {
        for compiler in [Compiler::Clang, Compiler::Gnu] {
            for extra in GNU {
                check(compiler, arch, extra).unwrap();
            }
        }
        for compiler in [Compiler::Msvc, Compiler::ClangCl] {
            for extra in MSVC {
                check(compiler, arch, extra).unwrap();
            }
        }
        let target = format!("{arch}-unknown-linux-gnu");
        check(Compiler::Clang, arch, &["-target", &target, "-stdlib=libc++"]).unwrap();
        check(Compiler::ClangCl, arch, &["/clang:-Wextra", "-Wno-unused", "-imsvc", "/usr/xwin/crt"])
            .unwrap();
    }
    check(Compiler::Clang, "aarch64", &["-arch", "arm64", "-target", "arm64-apple-macosx14.0"]).unwrap();
}

#[test]
fn a_flag_that_changes_the_results_or_the_build_is_refused() {
    /// For every compiler, though none knows them all.
    const ANY: &[&[&str]] = &[
        &["-ffp-contract=fast"],
        &["-ffp-contract=on"],
        &["-ffp-model=fast"],
        &["-ffp-model=strict"],
        &["-ffast-math"],
        &["--fast-math"],
        &["--unsafe-math-optimizations"],
        &["--no-signed-zeros"],
        &["--exceptions"],
        &["--optimize=fast"],
        &["-cl-fast-relaxed-math"],
        &["-Ofast"],
        &["-funsafe-math-optimizations"],
        &["-fassociative-math"],
        &["-freciprocal-math"],
        &["-ffinite-math-only"],
        &["-fno-honor-nans"],
        &["-fno-honor-infinities"],
        &["-fno-signed-zeros"],
        &["-fapprox-func"],
        &["-fsingle-precision-constant"],
        &["-frounding-math"],
        &["-fcx-limited-range"],
        &["-fexcess-precision=fast"],
        &["-ffp-eval-method=extended"],
        &["-ffp-exception-behavior=ignore"],
        &["-fdenormal-fp-math=preserve-sign"],
        &["-fveclib=SLEEF"],
        &["-mfpmath=387"],
        &["-mrecip"],
        &["-mdaz-ftz"],
        // Another instruction set, or ours taken away.
        &["-march=native"],
        &["-march=x86-64-v3"],
        &["-mcpu=apple-m4"],
        &["-mtune=native"],
        &["-mfma"],
        &["-mavx"],
        &["-mavx2"],
        &["-mbmi"],
        &["-mbmi2"],
        &["-mlzcnt"],
        &["-msse4a"],
        &["-msse4"],
        &["-mf16c"],
        &["-mno-popcnt"],
        &["-mno-sse4.2"],
        &["-m32"],
        &["-mllvm", "-fp-contract=fast"],
        &["--machine-fma"],
        &["-arch", "x86_64h"],
        &["-arch", "arm64e"],
        &["-arch"],
        &["-target", "x86_64h-apple-macosx"],
        &["--target=x86_64h-apple-macosx"],
        &["--target=riscv64-linux-gnu"],
        // How it's built.
        &["-flto"],
        &["-flto=thin"],
        &["-fexceptions"],
        &["-fcxx-exceptions"],
        &["-fnon-call-exceptions"],
        &["-frtti"],
        // Definitions: another, one of ours changed or given twice, one taken away, and one out of sight.
        &["-DJPH_ENABLE_ASSERTS"],
        &["-DJPH_PROFILE_ENABLED"],
        &["-DJPH_DEBUG_RENDERER"],
        &["-DJPH_USE_FMADD=1"],
        &["-DJPH_OBJECT_LAYER_BITS=16"],
        &["-DJPH_CACHE_LINE_SIZE"],
        &["-DJPH_DOUBLE_PRECISION"],
        &["-D__AVX2__"],
        &["-D__FMA__=1"],
        &["-D", "JPH_ENABLE_ASSERTS"],
        &["-UJPH_DOUBLE_PRECISION"],
        &["-U", "JPH_DOUBLE_PRECISION"],
        &["-undef"],
        &["--define-macro=JPH_ENABLE_ASSERTS"],
        &["--undefine-macro=NDEBUG"],
        &["-Wp,-DJPH_ENABLE_ASSERTS"],
        &["-Wp,-MD,deps,-UNDEBUG"],
        &["-Wp,-D,JPH_ENABLE_ASSERTS"],
        // Flags of flags.
        &["-Xclang", "-menable-no-nans"],
        &["-Xpreprocessor", "-DJPH_ENABLE_ASSERTS"],
        &["-Xarch_x86_64", "-mavx2"],
        &["-include", "other.h"],
        &["-include", "other_gcc10.h"],
        &["-imacros", "other.h"],
        &["-fplugin=other.so"],
        &["--config=other.cfg"],
        &["-specs=other.specs"],
        &["@flags.txt"],
    ];
    /// For MSVC's command line.
    const MSVC: &[&[&str]] = &[
        &["/arch:AVX2"],
        &["-arch:AVX"],
        &["/favor:INTEL64"],
        &["/fp:fast"],
        &["/fp:contract"],
        &["/fp:strict"],
        &["/fp:except"],
        &["/Qfast_transcendentals"],
        &["/d2FH4"],
        &["/EHsc"],
        &["/GR"],
        &["/GL"],
        &["/DJPH_ENABLE_ASSERTS"],
        &["/D", "JPH_ENABLE_ASSERTS"],
        &["/UJPH_DOUBLE_PRECISION"],
        &["/u"],
        &["/FIother.h"],
        &["/FIother_no_contract.h"],
    ];
    fn refused(compiler: Compiler, arch: &str, extra: &[&str]) {
        assert!(check(compiler, arch, extra).is_err(), "{compiler:?} {arch} {extra:?}");
    }
    for arch in ["aarch64", "x86_64"] {
        for compiler in COMPILERS {
            for extra in ANY {
                refused(compiler, arch, extra);
            }
        }
        for extra in MSVC {
            refused(Compiler::Msvc, arch, extra);
            refused(Compiler::ClangCl, arch, extra);
        }
        for extra in ["/clang:-mbmi", "/clang:-fapprox-func", "-clang:-DJPH_ENABLE_ASSERTS", "/clang:-D"] {
            refused(Compiler::ClangCl, arch, &[extra]);
        }
    }
    // x86-64's own names, elsewhere.
    refused(Compiler::Clang, "aarch64", &["-DJPH_USE_SSE4_2"]);
    let error = check(Compiler::Clang, "x86_64", &["-O2", "-arch", "x86_64h"]).unwrap_err();
    assert!(error.contains("-arch x86_64h"), "{error}");
}
