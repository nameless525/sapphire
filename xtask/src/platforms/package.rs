//! `cargo xtask package`: the game built for a store (M4 S1), the one route every store's package takes.
//!
//! A package is the game (`game_app`) built in the `shipping` profile, with the cook for its platform, the
//! version and build number ([`crate::version`]) everywhere a platform reads them, the identity
//! ([`super::IDENTITY_FILE`]) and the project's icon compiled for the platform. It's staged under
//! `<out>/partial/<platform>/` and moved to `<out>/<platform>/` whole, `<out>` being `target/package/`
//! unless `--out` says otherwise:
//!
//! | Platform | What's there |
//! |---|---|
//! | `ios` | `<Name>.xcarchive` ([`super::ios_store`]): the app and its dSYM, as Xcode's Organizer reads them, and `checks/` |
//! | `ios-sim` | `<Name>.app`: the executable, the mobile cook, Info.plist, `en.lproj` and `ja.lproj`, and actool's `Assets.car` with the icon's keys merged into Info.plist; with the store's keys and privacy manifest, signed ad hoc with the game's entitlements |
//! | `macos` | `<Name>.app`: as iOS's, nested under `Contents/`, with the desktop cook, and actool's `AppIcon.icns` too; signed ad hoc with the hardened runtime and no entitlements, checked ([`super::steam`]) |
//! | `android` | `<Name>.aab` from Gradle's `bundleRelease`, offline, checked ([`super::aab`]), and `icons/play_store_512.png`; in `checks/`, the APKs Play would make of it for local testing, their badging and release lint's report |
//! | `windows`, `linux` | `<Name>/`: the executable and the desktop cook; Linux's icon and `.desktop` file beside them, and Windows' `.ico` in `icons/` too; checked for Steam ([`super::steam`]) |
//! | every app | `NOTICES.txt` beside its `content/` (in the resources on Apple, the assets on Android): the licences of the crates the shipping build links and FSR 1's ([`super::notices`], M6 X6), the cook's `content/NOTICES.txt` keeping the fonts' |
//! | every one | `package.json`: the app, version, build number and kind, commit, identity and files; `symbols/`, the symbols from the same link: the dSYM (in the archive for `ios`), the PDB, or the unstripped executable or Android library; and in `modules`, each shipped binary's debug file and ID, checked against them ([`super::symbols`]) |
//!
//! It makes what every store's package shares. What a store checks is its own package's: S2 wraps the
//! iOS app in an `.xcarchive` with its store keys and privacy manifest, S3 signs the AAB (with the upload
//! key only when the environment names it) and checks it, S4 signs macOS with the hardened runtime, links
//! Windows' resources and checks Linux's against Steam's runtime (`steampipe` makes the depots from those
//! three). Every binary a package ships is stripped, and its ID is checked against its symbols' (C1). The
//! build remaps this machine's paths (the workspace, Cargo's home, the NDK) to fixed ones, and the package
//! fails if the app or its symbols still hold one (C2); `cargo xtask symbolicate` maps them back to read a
//! crash. It fails too if they hold any of the engine's own crash capture ([`super::shipped`], M7 ED13): a
//! store build leaves crashes to the operating system. And it fails if anything in the game's code fuses a multiply
//! and an add that `xtask/fused.toml` doesn't allow ([`super::fused`], M7 ED14). Nothing here uploads or notarizes.
//!
//! Shipping builds link with fat LTO, so a package takes minutes and gigabytes: run it through the gate
//! slots (`slot --all --load 8`), never on a PR's CI (m4-plan §3, "CI").

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use anyhow::{Context as _, anyhow, ensure};
use serde_json::json;

use super::apple::{self, BundleLayout};
use super::privacy::PrivacyPolicy;
use super::{
    App, BundleClaim, GAME, aab, android, desktop, fused, ios_store, notices, shipped, steam, symbols,
};
use crate::content::{self, Cook};
use crate::release::{self, Release};
use crate::version::{Build, Kind};
use crate::workspace::{self, BuildProfile, CargoBuild};

/// A platform a store package is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Ios,
    /// The same app for the Simulator: what S2's recipe runs headless.
    IosSim,
    Android,
    MacOs,
    Windows,
    Linux,
}

impl Target {
    pub(super) const ALL: [Self; 6] =
        [Self::Ios, Self::IosSim, Self::Android, Self::MacOs, Self::Windows, Self::Linux];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ios => "ios",
            Self::IosSim => "ios-sim",
            Self::Android => "android",
            Self::MacOs => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }

    /// Refuses a host whose own architecture isn't the one the store's players have (spec §2): a desktop
    /// builds for its host. The phones build for a named target on any.
    fn check_arch(self, arch: &str) -> anyhow::Result<()> {
        let needed = match self {
            Self::Windows | Self::Linux => "x86_64",
            Self::MacOs => "aarch64",
            Self::Ios | Self::IosSim | Self::Android => return Ok(()),
        };
        ensure!(arch == needed, "the {self} Steam package needs an {needed} host, found {arch}");
        Ok(())
    }

    fn cook(self) -> Cook {
        match self {
            Self::Ios | Self::IosSim | Self::Android => Cook::Mobile,
            Self::MacOs | Self::Windows | Self::Linux => Cook::Desktop,
        }
    }

    /// The host operating systems (`std::env::consts::OS`) that can build it: Apple's tools are on macOS
    /// alone, and the desktops build natively, with no cross toolchain.
    fn hosts(self) -> &'static [&'static str] {
        match self {
            Self::Ios | Self::IosSim | Self::MacOs => &["macos"],
            Self::Android => &["macos", "linux"],
            Self::Windows => &["windows"],
            Self::Linux => &["linux"],
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Target {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> anyhow::Result<Self> {
        Self::ALL.into_iter().find(|target| target.name() == s).ok_or_else(|| {
            let names: Vec<_> = Self::ALL.iter().map(|target| target.name()).collect();
            anyhow!("unknown platform `{s}`; expected one of: {}", names.join(", "))
        })
    }
}

/// Where packages go unless `--out` says: `target/package/`.
pub fn default_out() -> PathBuf {
    workspace::output_dir().join("package")
}

/// Where a signed package lays its content's release out for a host, inside the package.
const RELEASE_DIR: &str = "release";

/// Only temporary siblings of the staged package. Preserve its own checks on a
/// failed build and never clean anything after the output claim is released.
struct Scratch<'a>(&'a Path);

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        for suffix in ["icons", "content", "gradle", "unpacked"] {
            if let Err(error) = workspace::remove_dir_if_exists(&self.0.with_extension(suffix)) {
                eprintln!("warning: {error:#}");
            }
        }
    }
}

/// Packages the game for `target` under `out`, and returns where. `dev` allows a build that isn't a
/// release's, marked dev ([`crate::version`]). With `release`, the content's release is signed and laid out
/// for its host in `release/` ([`release::publish`]), and the app carries the signed manifest; without it,
/// the cook's unsigned one, which no patch can follow.
pub fn package(target: Target, out: &Path, dev: bool, release: Option<&Release>) -> anyhow::Result<PathBuf> {
    let host = std::env::consts::OS;
    ensure!(
        target.hosts().contains(&host),
        "a {target} package builds on {} only, not {host}",
        target.hosts().join(" or ")
    );
    target.check_arch(std::env::consts::ARCH)?;
    // A package is a shipping build, `--dev` too, and what's wrong with it is best known before it cooks.
    super::check_scripts(&[])?;
    let app = App::load(GAME)?;
    let build = Build::for_package(dev)?;
    let out = prepare(out, build.number, release)?;
    eprintln!("packaging {} {} for {target}: {build}", app.package, app.version);
    if matches!(build.kind, Kind::Dev(_)) {
        eprintln!("warning: a DEV package, for no store");
    }
    if app.placeholder {
        eprintln!(
            "warning: {} is a placeholder identity ({}): no store will take this package until the maintainer \
             chooses the game's",
            app.bundle_id,
            super::IDENTITY_FILE
        );
    }
    let policy = PrivacyPolicy::load(app.placeholder)?;
    if policy.placeholder {
        eprintln!(
            "warning: the privacy policy's address, which the game shows and every store asks for, is a \
             placeholder: `privacy-url` in {}",
            super::privacy::STRINGS.map(|(_, file)| file).join(" and ")
        );
    }

    let claim = BundleClaim::take_in(out.clone())?;
    let stage = claim.staging(target.name())?;
    workspace::remove_dir_if_exists(&stage)?;
    fs::create_dir_all(&stage).with_context(|| format!("failed to create {}", stage.display()))?;
    let scratch = Scratch(&stage);
    let icons = stage.with_extension("icons");
    super::make_icons(&icons)?;
    let content = stage.with_extension("content");
    content::cook(target.cook())?.snapshot(&content)?;
    if let Some(release) = release {
        let manifest = release::publish(&content, &stage.join(RELEASE_DIR), release)?;
        replace_manifest(&content, &manifest)?;
    } else if !dev {
        eprintln!(
            "warning: the content's release isn't signed, so no patch can follow this package: give \
             --release-version, --expires and --min-build, with {} set",
            release::KEY_VAR
        );
    }
    let mut env: Vec<(&str, OsString)> =
        build.env(&app.version).into_iter().map(|(name, value)| (name, value.into())).collect();
    env.extend(steam::build_env(target, &icons));
    let mut remaps = symbols::remaps()?;
    if target == Target::Android {
        remaps.push(symbols::Remap { local: android::ndk_root()?, shipped: symbols::NDK_PREFIX });
    }
    let link = symbols::link_env(target, &remaps)?;
    env.extend(link.iter().map(|(name, value)| (name.as_str(), value.clone())));
    // Android's library, unpacked from the AAB to be checked and scanned.
    let unpacked = stage.with_extension("unpacked");

    let mut made = match target {
        Target::Ios | Target::IosSim | Target::MacOs => {
            apple_app(target, &app, &build, &env, &content, &icons, &stage)?
        }
        Target::Android => {
            let work = stage.with_extension("gradle");
            let packaged = android::package(&app, build.number, &env, &content, &work)?;
            check_binary(&packaged.library)?;
            let aab = format!("{}.aab", app.bundle_name);
            copy(&packaged.aab, &stage.join(&aab))?;
            let library = packaged.library.file_name().context("the library has a name")?;
            let unstripped = stage.join("symbols").join(library);
            copy(&packaged.library, &unstripped)?;
            copy(&icons.join("android/play_store_512.png"), &stage.join("icons/play_store_512.png"))?;
            let checked = &packaged.checked;
            let (apks, badging, lint) =
                ("checks/local-testing.apks", "checks/badging.txt", "checks/lint-results-release.txt");
            copy(&checked.apks, &stage.join(apks))?;
            fs::write(stage.join(badging), &checked.badging).context("failed to write the badging")?;
            copy(&packaged.lint, &stage.join(lint))?;
            if checked.key == aab::Key::Debug {
                eprintln!(
                    "warning: {aab} is signed with the debug key, which Play refuses: set {} and its passwords \
                     to sign with the upload key",
                    aab::UPLOAD_KEYSTORE
                );
            }
            let checks = checked.summary(apks, badging, lint);
            workspace::remove_dir_if_exists(&work)?;
            let entry = format!("base/lib/{}/{}", android::ABI, library.to_string_lossy());
            let module =
                symbols::check_in_archive(&stage, &stage.join(&aab), &entry, &unstripped, &unpacked)?;
            Made {
                app: aab,
                symbols: vec![format!("symbols/{}", library.to_string_lossy())],
                modules: vec![module],
                checks,
            }
        }
        Target::Windows | Target::Linux => desktop_app(target, &app, &env, &content, &icons, &stage)?,
    };
    // As soon as there's something to read, so whatever fails next, what each image holds has been said. One that's
    // refused stays in `partial/`, but for a library unpacked from an AAB, until it's packaged again.
    let again = format!("package --platform {target}{}", if dev { " --dev" } else { "" });
    let read = read_modules(&made.modules, &stage, &unpacked, |image, symbols| {
        fused::check(image, symbols, &again)
    })?;
    if steam::ships_on_steam(target) {
        made.checks = steam::finish(target, &app, &build, &stage)?;
    }
    workspace::remove_dir_if_exists(&icons)?;
    workspace::remove_dir_if_exists(&content)?;

    // What ships and its symbols; not `checks/`, which is for testing here and names local files. An iOS
    // package's dSYM is in its archive, and `symbols/` is gone.
    let (app_path, symbols_dir) = (stage.join(&made.app), stage.join("symbols"));
    let mut shipped = vec![app_path.as_path()];
    for dir in [&symbols_dir, &unpacked] {
        // MSVC's link writes into the PDB the directory it ran in and every object's path, which nothing
        // remaps: a Windows package's PDB names this machine. No store takes one, so it stays the
        // maintainer's, and the scan reads what ships.
        if dir.exists() && !(target == Target::Windows && *dir == symbols_dir) {
            shipped.push(dir);
        }
    }
    symbols::remap_dsym_relocations(&shipped, &remaps)?;
    let mut manifest = manifest(target, &app, &policy, &build, &made, release);
    if steam::ships_on_steam(target) {
        manifest["depot_content"] = super::steampipe::inventory(&app_path, target.name())?;
    }
    let path = stage.join("package.json");
    fs::write(&path, serde_json::to_string_pretty(&manifest).expect("JSON values serialize") + "\n")
        .with_context(|| format!("failed to write {}", path.display()))?;
    symbols::scan(&shipped, &remaps)?;
    // The PDB too, which the scan above leaves out: no store takes it, but it names every function linked.
    if target == Target::Windows {
        shipped.push(&symbols_dir);
    }
    let held = hold(&read, &shipped)?;
    workspace::remove_dir_if_exists(&unpacked)?;
    eprintln!("neither the app nor its symbols hold this machine's paths");
    // Never publish a release assembled while the checkout changed. Dev builds can
    // include local edits but still belong to the revision counted above.
    let current = crate::version::Checkout::while_staging(&workspace::root(), Some(&out))?;
    ensure!(current.commit == build.commit, "HEAD changed during packaging, please rebuild");
    if build.kind == Kind::Release {
        Build::of(&current, false).context("the release checkout changed during packaging")?;
    }
    drop(scratch);
    publish(claim, &stage, held)
}

/// That [`hold`] read all a package holds, which nothing else makes and [`publish`] asks for.
struct Held(());

/// What [`read_modules`] read: each image, by its bytes, and why any of them can't ship.
struct Read {
    hashes: Vec<u64>,
    refused: Vec<String>,
}

/// Has `read` ([`fused::check`]) judge each module's code by its symbols. One it refuses doesn't stop the next from being
/// read, and is said at once: [`hold`] fails on it.
fn read_modules(
    modules: &[serde_json::Value],
    stage: &Path,
    unpacked: &Path,
    read: impl Fn(&Path, &Path) -> anyhow::Result<()>,
) -> anyhow::Result<Read> {
    let (mut hashes, mut refused) = (Vec::new(), Vec::new());
    for module in modules {
        let (image, symbols) = module_files(module, stage, unpacked)?;
        if let Err(error) = read(&image, &symbols) {
            let error = format!("{error:#}");
            eprintln!("{error}");
            refused.push(error);
        }
        let bytes = fs::read(&image).with_context(|| format!("failed to read {}", image.display()))?;
        hashes.push(shipped::hash(&bytes));
    }
    Ok(Read { hashes, refused })
}

/// Fails if any module was refused, if [`shipped::check`] refuses any of `shipped`, the app first, or if the app has code
/// that's no module's: nobody read that.
fn hold(read: &Read, shipped: &[&Path]) -> anyhow::Result<Held> {
    ensure!(read.refused.is_empty(), "{}", read.refused.join("\n"));
    let code = shipped::check(shipped)?;
    let app = code.first().context("the app is first of what ships")?;
    let unread: Vec<&str> =
        app.iter().filter(|code| !read.hashes.contains(&code.hash)).map(|code| code.file.as_str()).collect();
    ensure!(
        unread.is_empty(),
        "nobody read what fuses in {}: a package lists every executable and library in its `modules`, with the \
         symbols of its link",
        unread.join(", ")
    );
    Ok(Held(()))
}

fn publish(claim: BundleClaim, stage: &Path, _: Held) -> anyhow::Result<PathBuf> {
    Ok(claim.publish(stage)?.path.clone())
}

/// Check the enclosing app before cooking. Resolve the caller's output once, before Gradle
/// and Cargo consume staging paths from their own project directories.
fn prepare(out: &Path, build: u32, release: Option<&Release>) -> anyhow::Result<PathBuf> {
    if let Some(release) = release {
        ensure!(
            release.min_build <= build,
            "content requires --min-build {}, newer than the packaged app build {build}",
            release.min_build
        );
    }
    std::path::absolute(out).with_context(|| format!("resolving package output {}", out.display()))
}

/// What a package made, by path inside it: the app, the symbols from its link, the modules
/// [`symbols::check`] found in them, and what its store's checks found, where it has them.
#[derive(Debug, PartialEq, Eq)]
struct Made {
    app: String,
    symbols: Vec<String>,
    modules: Vec<serde_json::Value>,
    checks: serde_json::Value,
}

/// Where a module of [`Made::modules`] and its symbols are: in `stage`, or, for one that ships inside an archive, where
/// that was `unpacked`.
fn module_files(
    module: &serde_json::Value,
    stage: &Path,
    unpacked: &Path,
) -> anyhow::Result<(PathBuf, PathBuf)> {
    let field = |key: &str| module.get(key).and_then(serde_json::Value::as_str);
    let shipped = field("shipped").context("a module says what ships")?;
    let symbols = field("symbols").context("a module says where its symbols are")?;
    let image = field("entry").map_or_else(|| stage.join(shipped), |entry| unpacked.join(entry));
    Ok((image, stage.join(symbols)))
}

/// Replace only the private snapshot's unsigned manifest.
fn replace_manifest(snapshot: &Path, manifest: &Path) -> anyhow::Result<()> {
    let signed = fs::read(manifest).with_context(|| format!("failed to read {}", manifest.display()))?;
    crate::patch::refuse_test_key("the release's manifest", &signed)?;
    copy(manifest, &snapshot.join(release::MANIFEST))
}

/// `package.json`: what a package is, for what reads it next (S2–S4, C1, and the patch manifest, which
/// takes the version and build number from it).
fn manifest(
    target: Target,
    app: &App,
    policy: &PrivacyPolicy,
    build: &Build,
    made: &Made,
    release: Option<&Release>,
) -> serde_json::Value {
    let (kind, why) = match &build.kind {
        Kind::Release => ("release", None),
        Kind::Dev(why) => ("dev", Some(why.as_str())),
    };
    let release = match release {
        Some(release) => json!({
            "signed": true,
            "version": release.version,
            "expires": release.expires,
            "min_build": release.min_build,
            "patch_of": release.patch_from.as_ref().and_then(|path| path.file_name()).map(|name| name.to_string_lossy()),
            "host_dir": RELEASE_DIR,
        }),
        None => json!({ "signed": false }),
    };
    json!({
        "app": app.package,
        "platform": target.name(),
        "version": app.version,
        "build": {
            "number": build.number,
            "id": build.id(&app.version),
            "kind": kind,
            "dev_because": why,
            "commit": build.commit,
        },
        "identity": {
            "bundle_id": app.bundle_id,
            "bundle_name": app.bundle_name,
            "display_name": { "en": app.display_name.en, "ja": app.display_name.ja },
            "placeholder": app.placeholder,
        },
        "privacy_policy": {
            "urls": policy
                .urls
                .iter()
                .map(|(language, url)| ((*language).to_owned(), json!(url)))
                .collect::<serde_json::Map<_, _>>(),
            "placeholder": policy.placeholder,
        },
        "profile": "shipping",
        "cook": target.cook().name(),
        "release": release,
        "app_path": made.app,
        "symbols": made.symbols,
        "modules": made.modules,
        "checks": made.checks,
    })
}

/// The executable cargo builds for `target` in the shipping profile, and the other files the link left
/// beside it (a dSYM or a PDB).
fn shipping_executable(
    app: &App,
    rust_target: Option<&str>,
    env: &[(&str, OsString)],
) -> anyhow::Result<(PathBuf, Vec<PathBuf>)> {
    let build = CargoBuild {
        package: &app.package,
        target: rust_target,
        profile: BuildProfile::Shipping,
        features: &[],
        env,
    };
    let mut command = build.command("build");
    command.args(["--bin", &app.package]);
    let mut split = Vec::new();
    let executable = workspace::build_artifact(&mut command, &app.package, |artifact| {
        let is_bin =
            artifact.target.name == app.package && artifact.target.kind.iter().any(|kind| kind == "bin");
        if !is_bin {
            return None;
        }
        let executable = artifact.executable?;
        split = artifact.filenames.into_iter().filter(|file| *file != executable).collect();
        Some(executable)
    })?;
    check_binary(&executable)?;
    Ok((executable, split))
}

/// Fails if the game's `binary` trusts the test key (`patch::refuse_test_key`), which `platform/patch.toml` then
/// lists. The rest that can't ship is looked for in the whole package ([`shipped`]).
fn check_binary(binary: &Path) -> anyhow::Result<()> {
    let bytes = fs::read(binary).with_context(|| format!("failed to read {}", binary.display()))?;
    crate::patch::refuse_test_key(&format!("the game's binary, {},", binary.display()), &bytes)
}

fn apple_app(
    target: Target,
    app: &App,
    build: &Build,
    env: &[(&str, OsString)],
    content: &Path,
    icons: &Path,
    stage: &Path,
) -> anyhow::Result<Made> {
    let (rust_target, template_dir, minimum_key, actool_platform) = match target {
        Target::Ios => (Some("aarch64-apple-ios"), "ios", "MinimumOSVersion", "iphoneos"),
        Target::IosSim => (Some("aarch64-apple-ios-sim"), "ios", "MinimumOSVersion", "iphonesimulator"),
        Target::MacOs => (None, "macos", "LSMinimumSystemVersion", "macosx"),
        Target::Android | Target::Windows | Target::Linux => unreachable!("an Apple target"),
    };
    // A macOS host build needs the SDK named (see `macos::build_env`); iOS's pick theirs by target.
    let mut env = env.to_vec();
    if target == Target::MacOs {
        env.extend(desktop::build_env()?);
    }
    let (executable, split) = shipping_executable(app, rust_target, &env)?;
    let (template_path, template) = super::info_plist_template(template_dir)?;
    let info_plist = apple::render_info_plist(&template, app, build.number)
        .map_err(|e| e.context(format!("in {}", template_path.display())))?;
    let notices = notices::for_build(app, rust_target, &[])?;

    let name = format!("{}.app", app.bundle_name);
    let root = stage.join(&name);
    let layout = if target == Target::MacOs { BundleLayout::macos(root) } else { BundleLayout::ios(root) };
    apple::assemble(&layout, app, &info_plist, &executable, content, &notices)?;
    let minimum = apple::verify_minimum_os(&executable, &layout.info_plist, minimum_key)?;
    let catalog = icons.join(if target == Target::MacOs { "macos" } else { "ios" }).join("Assets.xcassets");
    compile_icon(&catalog, &layout, actool_platform, &minimum, &icons.join("actool"))?;
    match target {
        Target::MacOs => steam::sign_macos(&layout, &stage.join("checks"))?,
        _ => ios_store::finish_app(&layout, app, target == Target::Ios, &stage.join("checks"))?,
    }

    let mut dsyms = Vec::new();
    for file in split.iter().filter(|file| file.extension().is_some_and(|ext| ext == "dSYM")) {
        let file_name = file.file_name().context("a dSYM has a name")?;
        workspace::copy_dir(file, &stage.join("symbols").join(file_name))?;
        dsyms.push(format!("symbols/{}", file_name.to_string_lossy()));
    }
    ensure!(!dsyms.is_empty(), "the shipping build left no dSYM beside {}", executable.display());
    let in_app = layout.executable_dir.join(&app.package);
    let in_app = in_app.strip_prefix(stage.join(&name)).context("the executable is in the app")?;
    if target == Target::Ios {
        let (archive, dsym) = ios_store::archive(app, build, stage, &name, &dsyms)?;
        // What ships is the archive's app, checked against the dSYM as the archive names it.
        let shipped = stage.join(&archive).join("Products/Applications").join(&name).join(in_app);
        let module = symbols::check(stage, &shipped, &stage.join(&dsym))?;
        return Ok(Made {
            app: archive,
            symbols: vec![dsym],
            modules: vec![module],
            checks: serde_json::Value::Null,
        });
    }
    let module = symbols::check(stage, &stage.join(&name).join(in_app), &stage.join(&dsyms[0]))?;
    Ok(Made { app: name, symbols: dsyms, modules: vec![module], checks: serde_json::Value::Null })
}

/// Compiles the icon's asset catalog into the bundle's resources with `actool` (no Xcode project), and
/// merges the keys it names (`CFBundleIcons`, or `CFBundleIconFile` and `CFBundleIconName` on macOS) into
/// the bundle's Info.plist. `scratch` takes actool's partial plist.
fn compile_icon(
    catalog: &Path,
    layout: &BundleLayout,
    platform: &str,
    minimum: &str,
    scratch: &Path,
) -> anyhow::Result<()> {
    fs::create_dir_all(scratch).with_context(|| format!("failed to create {}", scratch.display()))?;
    let partial = scratch.join("partial.plist");
    let mut actool = Command::new("xcrun");
    actool
        .arg("actool")
        .arg(catalog)
        .arg("--compile")
        .arg(&layout.resources_dir)
        .args(["--platform", platform, "--minimum-deployment-target", minimum, "--app-icon", "AppIcon"])
        .arg("--output-partial-info-plist")
        .arg(&partial);
    if platform != "macosx" {
        actool.args(["--target-device", "iphone", "--target-device", "ipad"]);
    }
    actool.args(["--output-format", "human-readable-text", "--notices", "--warnings", "--errors"]);
    workspace::run(&mut actool)?;
    let merge = format!("Merge \"{}\"", partial.display());
    workspace::run(Command::new("/usr/libexec/PlistBuddy").args(["-c", &merge]).arg(&layout.info_plist))
}

fn desktop_app(
    target: Target,
    app: &App,
    env: &[(&str, OsString)],
    content: &Path,
    icons: &Path,
    stage: &Path,
) -> anyhow::Result<Made> {
    let (executable, split) = shipping_executable(app, None, env)?;
    let notices = notices::for_build(app, None, &[])?;
    let dir = stage.join(&app.bundle_name);
    let shipped = desktop::assemble(&dir, &executable, content, &notices)?;
    match target {
        Target::Linux => {
            copy(&icons.join("linux/icon_512.png"), &dir.join(format!("{}.png", app.bundle_id)))?
        }
        // The build links it into the executable (`steam::build_env`); this copy is Steamworks' client icon.
        Target::Windows => copy(&icons.join("windows/app.ico"), &stage.join("icons/app.ico"))?,
        _ => unreachable!("a desktop target"),
    }
    // Windows' symbols are the PDB its link wrote; Linux's are the unstripped executable, whose shipped
    // copy is stripped here.
    let from = match target {
        Target::Windows => split
            .iter()
            .find(|file| file.extension().is_some_and(|ext| ext == "pdb"))
            .with_context(|| format!("the shipping build left no PDB beside {}", executable.display()))?,
        Target::Linux => &executable,
        _ => unreachable!("a desktop target"),
    };
    let symbols_name = from.file_name().context("symbols have a name")?;
    let kept = stage.join("symbols").join(symbols_name);
    copy(from, &kept)?;
    if target == Target::Linux {
        symbols::strip_elf(&shipped)?;
    }
    let module = symbols::check(stage, &shipped, &kept)?;
    let symbols = vec![format!("symbols/{}", symbols_name.to_string_lossy())];
    Ok(Made { app: app.bundle_name.clone(), symbols, modules: vec![module], checks: serde_json::Value::Null })
}

/// Copies a file, creating the directory it goes in.
fn copy(from: &Path, to: &Path) -> anyhow::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;
    }
    fs::copy(from, to).with_context(|| format!("failed to copy {} to {}", from.display(), to.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platforms::test_game;

    #[test]
    fn only_failed_package_scratch_is_removed() {
        let out = std::env::temp_dir().join(format!("xtask-scratch-{}", std::process::id()));
        let stage = out.join("partial/android");
        fs::create_dir_all(out.join("android")).unwrap();
        fs::write(out.join("android/old"), "published").unwrap();
        let fail = || -> anyhow::Result<()> {
            let _scratch = Scratch(&stage);
            fs::create_dir_all(stage.join("checks"))?;
            for suffix in ["icons", "content", "gradle", "unpacked"] {
                fs::create_dir_all(stage.with_extension(suffix).join("assets"))?;
            }
            anyhow::bail!("failed");
        };
        assert!(fail().is_err());
        assert!(stage.join("checks").is_dir());
        assert_eq!(fs::read_dir(out.join("partial")).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(out.join("android/old")).unwrap(), "published");
        fs::remove_dir_all(out).unwrap();
    }

    /// Android's module is in its AAB, whose library was unpacked beside the package.
    #[test]
    fn each_modules_files_are_found_where_its_package_keeps_them() {
        let (stage, unpacked) = (Path::new("p/partial/android"), Path::new("p/partial/android.unpacked"));
        let mac =
            json!({ "shipped": "Game.app/Contents/MacOS/game_app", "symbols": "symbols/game_app.dSYM" });
        assert_eq!(
            module_files(&mac, stage, unpacked).unwrap(),
            (stage.join("Game.app/Contents/MacOS/game_app"), stage.join("symbols/game_app.dSYM"))
        );
        let entry = "base/lib/arm64-v8a/libgame_app.so";
        let phone = json!({ "shipped": "Game.aab", "entry": entry, "symbols": "symbols/libgame_app.so" });
        assert_eq!(
            module_files(&phone, stage, unpacked).unwrap(),
            (unpacked.join(entry), stage.join("symbols/libgame_app.so"))
        );
        assert!(module_files(&json!({ "shipped": "Game.aab" }), stage, unpacked).is_err());
    }

    /// Every module is read by its own symbols, and code that's no module's stops the package, as a refusal does.
    #[test]
    fn a_package_is_read_whole_or_not_published() {
        // Mach-O headers: an executable's, a library's and a dSYM's.
        let macho =
            |kind: u8, id: u8| [b"\xcf\xfa\xed\xfe\x0c\0\0\x01\0\0\0\0", &[kind, 0, 0, 0, id][..]].concat();
        let root = std::env::temp_dir().join(format!("xtask-package-hold-{}", std::process::id()));
        workspace::remove_dir_if_exists(&root).unwrap();
        let (app, symbols) = (root.join("Game.app"), root.join("symbols"));
        let macos = app.join("Contents/MacOS");
        for dir in [&macos, &symbols] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(macos.join("game_app"), macho(2, 1)).unwrap();
        fs::write(app.join("Contents/game_app.dwarf"), macho(10, 1)).unwrap();
        fs::write(symbols.join("game_app.dwarf"), macho(10, 1)).unwrap();
        let module = |name: &str| json!({ "shipped": format!("Game.app/Contents/MacOS/{name}"), "symbols": "symbols/s" });
        let hold = |modules: &[serde_json::Value], refused: &str| {
            let read = std::cell::RefCell::new(Vec::new());
            let modules = read_modules(modules, &root, &root.join("none"), |image, symbols| {
                assert_eq!(symbols, root.join("symbols/s"));
                read.borrow_mut().push(image.strip_prefix(&macos).unwrap().to_owned());
                ensure!(!image.ends_with(refused), "it fuses");
                Ok(())
            });
            let held = hold(&modules.unwrap(), &[&app, &symbols]);
            (read.into_inner(), held.map(drop).map_err(|error| error.to_string()))
        };
        assert_eq!(hold(&[module("game_app")], "none"), (vec!["game_app".into()], Ok(())));
        assert_eq!(
            hold(&[module("game_app")], "game_app"),
            (vec!["game_app".into()], Err("it fuses".into()))
        );

        fs::write(macos.join("helper.dylib"), macho(6, 2)).unwrap();
        let unread = hold(&[module("game_app")], "none").1.unwrap_err();
        assert!(unread.contains("fuses in Game.app/Contents/MacOS/helper.dylib:"), "{unread}");
        let both = [module("game_app"), module("helper.dylib")];
        assert_eq!(hold(&both, "none"), (vec!["game_app".into(), "helper.dylib".into()], Ok(())));
        // The second is read whatever the first holds, so one run says what's in both.
        assert_eq!(
            hold(&both, "game_app"),
            (vec!["game_app".into(), "helper.dylib".into()], Err("it fuses".into()))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn package_preparation_resolves_output_and_checks_the_enclosing_build() {
        Target::Linux.check_arch("x86_64").unwrap();
        assert!(Target::Linux.check_arch("aarch64").is_err());
        Target::Android.check_arch("aarch64").unwrap();
        // The other two desktops build for their host as well.
        Target::Windows.check_arch("x86_64").unwrap();
        assert!(Target::Windows.check_arch("aarch64").is_err());
        Target::MacOs.check_arch("aarch64").unwrap();
        assert!(Target::MacOs.check_arch("x86_64").is_err());
        Target::Ios.check_arch("x86_64").unwrap();
        let relative = Path::new("target/exports with spaces");
        let absolute = std::env::current_dir().unwrap().join(relative);
        for out in [relative, absolute.as_path()] {
            assert_eq!(prepare(out, 42, None).unwrap(), absolute);
            for min_build in [41, 42, 43] {
                let release = Release {
                    version: 1,
                    expires: "2030-01-01".into(),
                    min_build,
                    next_keys: None,
                    patch_from: None,
                };
                let result = prepare(out, 42, Some(&release));
                if min_build > 42 {
                    let error = result.unwrap_err().to_string();
                    assert!(error.contains("43") && error.contains("42"), "{error}");
                } else {
                    assert_eq!(result.unwrap(), absolute);
                }
            }
        }
        assert_eq!(prepare(&default_out(), 42, None).unwrap(), default_out());
    }

    #[test]
    fn parses_targets_and_their_hosts() {
        for target in Target::ALL {
            assert_eq!(target.name().parse::<Target>().unwrap(), target);
        }
        let error = "desktop".parse::<Target>().unwrap_err().to_string();
        assert_eq!(
            error,
            "unknown platform `desktop`; expected one of: ios, ios-sim, android, macos, windows, linux"
        );
        assert_eq!(Target::Ios.cook(), Cook::Mobile);
        assert_eq!(Target::Linux.cook(), Cook::Desktop);
        assert_eq!(Target::Windows.hosts(), ["windows"]);
        assert!(default_out().ends_with("target/package"));
    }

    /// `package.json` carries the one version and build number, and says what isn't a release's or a
    /// chosen identity's, for whatever reads it next.
    #[test]
    fn the_manifest_says_what_the_package_is() {
        let app = test_game();
        let module = json!({ "debug_file": "game_app", "debug_id": "0123456789ABCDEF0123456789ABCDEF0" });
        let made = Made {
            app: "SapphireGame.app".into(),
            symbols: vec!["symbols/game_app.dSYM".into()],
            modules: vec![module],
            checks: json!({ "signed_with": "debug" }),
        };
        let release = Build { number: 4123, kind: Kind::Release, commit: "1a2b3c4d".into() };
        let policy = PrivacyPolicy {
            urls: vec![
                ("en", "https://example.com/privacy".into()),
                ("ja", "https://example.com/privacy/ja".into()),
            ],
            placeholder: true,
        };
        let written = manifest(Target::Ios, &app, &policy, &release, &made, None);
        assert_eq!(written["release"], json!({ "signed": false }));
        assert_eq!(written["version"], "0.1.0");
        assert_eq!(written["build"]["number"], 4123);
        assert_eq!(written["build"]["id"], "0.1.0+4123");
        assert_eq!(written["build"]["kind"], "release");
        assert!(written["build"]["dev_because"].is_null());
        assert_eq!(written["identity"]["bundle_id"], "com.example.sapphire.game");
        assert_eq!(written["identity"]["display_name"]["ja"], "サファイア");
        assert_eq!(written["identity"]["placeholder"], true);
        assert_eq!(written["privacy_policy"]["urls"]["ja"], "https://example.com/privacy/ja");
        assert_eq!(written["privacy_policy"]["placeholder"], true);
        assert_eq!(written["cook"], "mobile");
        assert_eq!(written["symbols"][0], "symbols/game_app.dSYM");
        assert_eq!(written["modules"][0]["debug_id"], "0123456789ABCDEF0123456789ABCDEF0");
        assert_eq!(written["checks"]["signed_with"], "debug");

        let dev = Build { kind: Kind::Dev("off main".into()), ..release };
        let signed = Release {
            version: 7,
            expires: "2027-06-01".into(),
            min_build: 4100,
            next_keys: None,
            patch_from: Some(Path::new("host").join("manifests").join("6.smanifest")),
        };
        let written = manifest(Target::MacOs, &app, &policy, &dev, &made, Some(&signed));
        assert_eq!(written["build"]["kind"], "dev");
        assert_eq!(written["build"]["dev_because"], "off main");
        assert_eq!(written["build"]["id"], "0.1.0+4123.dev.1a2b3c4");
        assert_eq!(
            written["release"],
            json!({
                "signed": true,
                "version": 7,
                "expires": "2027-06-01",
                "min_build": 4100,
                "patch_of": "6.smanifest",
                "host_dir": "release",
            })
        );
    }

    /// A signed package's app carries its cook with the signed manifest in place of the unsigned one, and the
    /// cook, which other runs read, stays as it was.
    #[test]
    fn a_signed_package_carries_the_signed_manifest_and_leaves_the_cook_alone() {
        let dir = std::env::temp_dir().join(format!("xtask-signed-content-{}", std::process::id()));
        let (cooked, out) = (dir.join("cooked"), dir.join("content"));
        fs::create_dir_all(cooked.join("documents")).unwrap();
        fs::write(cooked.join("shared.spack"), "a pack").unwrap();
        fs::write(cooked.join("documents/flags.ron"), "flags").unwrap();
        fs::write(cooked.join(release::MANIFEST), "unsigned").unwrap();
        fs::write(dir.join("signed.smanifest"), "signed").unwrap();

        workspace::copy_dir(&cooked, &out).unwrap();
        replace_manifest(&out, &dir.join("signed.smanifest")).unwrap();
        assert_eq!(fs::read_to_string(out.join(release::MANIFEST)).unwrap(), "signed");
        assert_eq!(fs::read_to_string(out.join("shared.spack")).unwrap(), "a pack");
        assert_eq!(fs::read_to_string(out.join("documents/flags.ron")).unwrap(), "flags");
        assert_eq!(fs::read_to_string(cooked.join(release::MANIFEST)).unwrap(), "unsigned");
        fs::remove_dir_all(&dir).unwrap();
    }
}
