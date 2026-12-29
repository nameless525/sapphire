//! Sapphire's: has MSVC work out a script's numbers as every other compiler does (msvc/sapphire_luau_math.h).

use std::env;
use std::path::Path;

const HEADER: &str = "sapphire_luau_math.h";

/// Has `luau0-src` force the header into every file, through the two variables it reads for a caller's own flags.
/// It splits the flags at spaces and not the folders, so the header is named alone and looked for in its folder.
pub fn force_header() {
    // Clang and GCC take `/FI...` for a file to compile.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("build").join("msvc");
    let given = env::var_os("LUAU_INCLUDE_DIRS").unwrap_or_default();
    // An empty list splits into one empty folder, and MSVC stops at a `/I` with nothing after it.
    let given = env::split_paths(&given).filter(|folder| !folder.as_os_str().is_empty());
    let folders = env::join_paths([folder].into_iter().chain(given))
        .expect("the workspace's path has no semicolon");
    let flags = format!("{} /FI{HEADER}", env::var("LUAU_CXXFLAGS").unwrap_or_default());
    // SAFETY: a build script's main thread, before anything has started another.
    unsafe {
        env::set_var("LUAU_INCLUDE_DIRS", folders);
        env::set_var("LUAU_CXXFLAGS", flags);
    }
}
