//! Every compiler here rounds a product and a sum as two operations, on every target: what `.cargo/config.toml` and
//! a package's own flags ([`super::symbols::link_env`]) tell them, held as tests. `check-fused` reads what came of it.
//!
//! C and C++ on AArch64 are told not to fuse, since Clang and GCC would. x86-64's baseline can't, so there it's
//! enough that nothing raises the baseline, and rustc never fuses by itself: neither needs a flag. But given `fma`,
//! glam's own code uses it, so Rust's baseline is held too.

use super::package::Target;
use super::symbols::{link_env, triple};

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

#[test]
fn no_build_fuses_c_or_raises_a_baseline() {
    let config = config();
    for target in Target::ALL {
        let triple = triple(target);
        let env = link_env(target, &[]).unwrap();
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
