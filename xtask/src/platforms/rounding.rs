//! Every compiler here rounds a product and a sum as two operations, on every target: what `.cargo/config.toml` and
//! a package's own flags ([`super::symbols::link_env`]) tell them, held as tests. `check-fused` reads what came of it.
//!
//! C and C++ on AArch64 are told not to fuse, since Clang and GCC would. x86-64's baseline can't, so there it's
//! enough that nothing raises the baseline, and rustc never fuses by itself: neither needs a flag. But given `fma`,
//! glam's own code uses it, so Rust's baseline is held too.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::package::Target;
#[cfg(target_env = "msvc")]
use super::symbols::triple;
use super::symbols::{link_env_for, triple_on};
use crate::workspace;

/// `.cargo/config.toml`, as every build reads it.
fn config() -> toml::Table {
    toml::from_str(include_str!("../../../.cargo/config.toml")).unwrap()
}

/// What `variable` holds in `config`'s `[env]`, as separate flags: none if it isn't there.
fn configured(config: &toml::Table, variable: &str) -> Vec<String> {
    let value = config["env"].get(variable).map(|value| value.as_str().expect("a string").to_owned());
    value.unwrap_or_default().split_whitespace().map(str::to_owned).collect()
}

/// Whether Clang and GCC are left told not to fuse: the last flag that has a say is the one that says so.
fn unfused(flags: &[String]) -> bool {
    let has_a_say = |flag: &&String| {
        ["-ffp-contract=", "-ffp-model=", "-ffast-math", "-Ofast", "-funsafe-math-optimizations"]
            .iter()
            .any(|start| flag.starts_with(start))
    };
    flags.iter().rfind(has_a_say).is_some_and(|flag| flag == "-ffp-contract=off")
}

/// What would have a compiler use more than its target's baseline, or MSVC round as it likes.
fn raised(flags: &[String]) -> Vec<&String> {
    let raises = |flag: &&String| {
        let flag = flag.strip_prefix('/').or_else(|| flag.strip_prefix('-')).unwrap_or(flag);
        ["fp:fast", "fp:contract", "arch:", "march=", "mcpu=", "mfma", "mavx", "Ctarget-cpu", "target-cpu"]
            .iter()
            .any(|start| flag.starts_with(start))
            || (flag.contains("target-feature") && ["+fma", "+avx"].iter().any(|raise| flag.contains(raise)))
    };
    flags.iter().filter(raises).collect()
}

/// Every target this builds for, by its triple: a desktop's on both architectures, since no machine of CI's is an
/// ARM Linux and only a Mac is ARM at all.
fn targets() -> BTreeMap<String, Target> {
    let on = |arch| Target::ALL.map(|target| (triple_on(target, arch), target));
    on("aarch64").into_iter().chain(on("x86_64")).collect()
}

#[test]
fn no_build_fuses_c_or_raises_a_baseline() {
    let config = config();
    for (triple, target) in targets() {
        let env = link_env_for(target, &triple, &[]).unwrap();
        for compiler in ["CFLAGS", "CXXFLAGS"] {
            let key = format!("{compiler}_{}", triple.replace('-', "_"));
            let package = &env.iter().find(|(name, _)| *name == key).expect("it's given").1;
            let package: Vec<String> =
                package.to_str().unwrap().split_whitespace().map(str::to_owned).collect();
            let other = configured(&config, &key);
            assert_eq!(raised(&package), [""; 0], "{key} in a package");
            assert_eq!(raised(&other), [""; 0], "{key} in any other build");
            if triple.starts_with("aarch64") && !triple.ends_with("msvc") {
                assert!(unfused(&package), "{key} in a package: {package:?}");
                // A Mac's tools, which make the committed sounds, aren't told: there the C would move their bytes.
                let told = key != "CFLAGS_aarch64_apple_darwin";
                assert_eq!(unfused(&other), told, "{key} in any other build: {other:?}");
            }
        }
        let rust = format!("CARGO_TARGET_{}_RUSTFLAGS", triple.to_uppercase().replace('-', "_"));
        let rust = env.iter().find(|(name, _)| *name == rust).expect("it's given").1.to_str().unwrap();
        let rust: Vec<String> = rust.split_whitespace().map(str::to_owned).collect();
        assert_eq!(raised(&rust), [""; 0], "Rust's for {triple}");
    }
    // `.cargo/config.toml` names no other AArch64 target: one would need its own flags, and its place above.
    let known: Vec<String> = targets().into_keys().collect();
    let named =
        config["env"].as_table().unwrap().keys().filter_map(|key| key.find("aarch64").map(|at| &key[at..]));
    for named in named.chain(config["target"].as_table().unwrap().keys().map(String::as_str)) {
        let named = named.replace('_', "-");
        assert!(named.starts_with("x86") || known.contains(&named), "{named}");
    }
    for (triple, table) in config["target"].as_table().unwrap() {
        let rust: Vec<String> = table["rustflags"].clone().try_into().unwrap();
        assert_eq!(raised(&rust), [""; 0], "Rust's for {triple}");
    }
    // Every target's Luau, whose own flags come before its target's.
    let luau = configured(&config, "LUAU_CXXFLAGS");
    assert!(unfused(&luau) && raised(&luau).is_empty(), "{luau:?}");
}

#[test]
fn the_flags_that_would_fuse_are_known() {
    let flags = |text: &str| -> Vec<String> { text.split(' ').map(str::to_owned).collect() };
    for fused in ["-O3", "-ffp-contract=off -ffast-math", "-ffp-contract=off -ffp-contract=fast"] {
        assert!(!unfused(&flags(fused)), "{fused}");
    }
    assert!(unfused(&flags("-ffp-model=precise -ffp-contract=off -O3")));
    let raising = "/fp:fast -fp:contract /arch:AVX2 -march=native -mfma -mavx2 -Ctarget-cpu=native \
                   -Ctarget-feature=+crt-static,+fma target-feature=+avx2";
    assert_eq!(raised(&flags(raising)).len(), flags(raising).len());
    assert!(raised(&flags("/fp:precise -Ctarget-feature=+crt-static -ffp-contract=off")).is_empty());
}

/// Where the Luau this workspace builds was unpacked.
fn luau() -> PathBuf {
    let metadata = workspace::output(workspace::cargo("metadata").args(["--format-version", "1"])).unwrap();
    let metadata: serde_json::Value = serde_json::from_str(&metadata).unwrap();
    let packages = metadata["packages"].as_array().unwrap();
    let package = packages.iter().find(|package| package["name"] == "luau0-src").expect("mlua-sys builds it");
    PathBuf::from(package["manifest_path"].as_str().unwrap()).with_file_name("luau")
}

/// Luau's own files as MSVC reads them, with the flags a build gives them. Without our header each still asks for
/// `/fp:fast`, so the header does the work; with it, none does. That a build's flags have the header in is
/// `sapphire_script`'s `luau_was_built_with_our_header`.
#[cfg(target_env = "msvc")]
#[test]
fn msvc_reads_luau_without_fast_maths() {
    let vm = luau().join("VM");
    let ours = workspace::root().join("third_party/mlua-sys/build/msvc");
    let target = triple(Target::Windows);
    let read = |file: &str, forced: bool| {
        let mut build = cc::Build::new();
        build.cpp(true).std("c++17").target(&target).host(&target).opt_level(3).cargo_metadata(false);
        for flag in configured(&config(), "LUAU_CXXFLAGS") {
            build.flag(flag);
        }
        if forced {
            build.include(&ours).flag("/FIsapphire_luau_math.h");
        }
        build.define("LUA_API", "extern \"C\"").define("LUA_VECTOR_SIZE", "3");
        build.include(vm.join("../Common/include")).include(vm.join("include"));
        let text = build.file(vm.join("src").join(file)).try_expand().unwrap();
        let text = String::from_utf8_lossy(&text).replace(char::is_whitespace, "");
        assert!(text.contains("luai_nummod("), "{file} wasn't read");
        text.matches("float_control(precise,off").count()
    };
    for file in ["lbuiltins.cpp", "lvmexecute.cpp", "lvmutils.cpp"] {
        assert!(read(file, false) > 0, "{file} no longer asks for it: is the header still needed?");
        assert_eq!(read(file, true), 0, "{file} still does");
    }
}

/// Every place Luau asks is behind the two macros the header empties, and both are where it looks for them. A new
/// Luau that asks some other way fails here on every machine, and not on Windows alone. All of it is read: the
/// compiler folds `%` with a sum of its own, and the inliner takes the VM's.
#[test]
fn luau_asks_for_fast_maths_by_two_names_alone() {
    let luau = luau();
    let mut asks = Vec::new();
    let mut folders = vec![luau.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            for line in text.lines() {
                if ["float_control", "fp_contract", "FP_CONTRACT", "fenv_access", "optimize("]
                    .iter()
                    .any(|name| line.contains(name))
                {
                    asks.push(format!("{} {}", path.file_name().unwrap().display(), line.trim()));
                }
            }
        }
    }
    asks.sort();
    assert_eq!(
        asks,
        [
            "luaconf.h #define LUAU_FASTMATH_BEGIN __pragma(float_control(precise, off, push))",
            "luaconf.h #define LUAU_FASTMATH_END __pragma(float_control(pop))",
        ]
    );
    // What its build gives a compiler by itself. The caller's flags are ours, and no `sqrt`'s value hangs on `errno`.
    let build = std::fs::read_to_string(luau.with_file_name("src").join("lib.rs")).unwrap();
    let flags: Vec<&str> = build.lines().map(str::trim).filter(|line| line.contains(".flag")).collect();
    assert_eq!(
        flags,
        [
            "config.flag(flag);",
            "config.flag_if_supported(\"-fexceptions\");",
            "config.flag_if_supported(\"-fwasm-exceptions\");",
            "config.flag_if_supported(\"-fno-math-errno\");",
        ]
    );
}
