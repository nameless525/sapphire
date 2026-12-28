//! Android: build the app as a shared library, package it with the Gradle project in
//! `platform/android/`, and run it on a device or the emulator.
//!
//! Gradle owns the APK. xtask generates its inputs under
//! `target/android/build/<Name>/gen/<variant>/` and points the project's source sets there, and
//! Gradle's outputs at `target/android/build/<Name>/gradle/`, so nothing generated lands in the
//! source tree (spec §7.3) and each app keeps its own build. A build with features keeps its own
//! too, `<Name>-<features>` (`SapphireSandbox-dev`), and each keeps Gradle's project cache, its
//! task history and configuration cache, in `gradle-cache/` beside it ([`build_dir`], M6 X7):
//!
//! - `java/<bundle id as a path>/<Class>.java`: the app's launcher activity, from the one template
//!   `platform/android/app/src/main/AppActivity.java.in`, and `CrashCapture.java` beside it, from its own
//!   template, only if the app's library links crash capture ([`Variant`], M7 ED13).
//! - `java/org/libsdl/app/`: SDL's Java glue, copied from the `sdl3-src` crate that
//!   Cargo.lock pins, so the Java side always matches the SDL linked into the app.
//! - `jniLibs/arm64-v8a/lib<package>.so`: the app crate as a `cdylib`, with SDL and libc++
//!   linked in statically, exporting `JNI_OnLoad` and `SDL_main`.
//! - `assets/content/`: the mobile cook.
//!
//! App identity and version reach Gradle as `-Psapphire.*` properties.
//!
//! Needs a macOS or Linux host, NDK r28+ (16 KB page alignment, spec §6.7), the Android
//! SDK, and JDK 17+ for Gradle.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::hash::{BuildHasher as _, RandomState};
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::Duration;
use std::{env, thread};

use anyhow::{Context as _, anyhow, bail, ensure};
use serde::Deserialize;

use sapphire_time::Stopwatch;

use super::notices::{self, Notices};
use super::{App, Bundle, BundleClaim, Options, PhoneContent, Platform, aab, shipped};
use crate::version;
use crate::workspace::{self, BuildProfile, CargoBuild};

/// The Rust target the app's library builds for.
pub(super) const TARGET: &str = "aarch64-linux-android";
/// The one ABI the app ships: its library is at `base/lib/<ABI>/` in the AAB.
pub(super) const ABI: &str = "arm64-v8a";
/// `minSdk` in `platform/android/app/build.gradle.kts` (Android 10, spec §2). The NDK's
/// compiler drivers carry it in their names, and SDL's CMake build targets it too.
const MIN_SDK: u32 = 29;
/// `targetSdk` there: Android 16, which Play requires of new apps and updates from 2026-08-31.
const TARGET_SDK: u32 = 36;
/// The first NDK release that links 16 KB-aligned libraries by default (spec §6.7).
const MIN_NDK: u32 = 28;
/// The emulator `run` boots when no device is connected.
const AVD: &str = "sapphire_api36";
const BOOT_TIMEOUT_SECS: u32 = 300;
/// How long an emulator that holds the AVD's lock gets to show up in `adb devices`.
const REGISTER_TIMEOUT_SECS: u32 = 30;
/// The lock files an emulator keeps in its AVD's folder while it runs, each naming its process. One killed
/// before it could clean up leaves them (M5's device rows), and [`start_avd`] would wait on them for ever.
const AVD_LOCKS: [&str; 2] = ["hardware-qemu.ini.lock", "snapshot.lock.lock"];
/// How long a bench walk's launch has to give SDL a surface, so that it runs the app's main function, before
/// it's launched again, once (M6 X4). A launch on the emulator gets one in a few seconds, under load in
/// tens; one that got none sat to its unit's deadline, four times the walk's length and ten minutes more
/// (1,156 s for a walk of about 140, M5's device rows). A minute is a tenth of the least deadline.
const SURFACE_BOUND: Duration = Duration::from_secs(60);
/// How long a stopped app has to be gone, process and activity, and how often that's asked.
const GONE_TIMEOUT: Duration = Duration::from_secs(30);
const GONE_POLL: Duration = Duration::from_millis(250);
/// The launcher activity's template, in the Gradle project. It sits outside the source sets: xtask
/// compiles only what it fills in.
const ACTIVITY_TEMPLATE: &str = "app/src/main/AppActivity.java.in";
/// Crash capture's managed half, beside it: written out only for a build whose library has the native half
/// ([`Variant`]).
const CAPTURE_TEMPLATE: &str = "app/src/main/CrashCapture.java.in";
/// The class [`CAPTURE_TEMPLATE`] holds.
const CAPTURE_CLASS: &str = "CrashCapture";
/// The activity's call to it.
const CAPTURE_CALL: &str = "CrashCapture.beforeSdl(this);";
/// The intent extra the activity's `getArguments()` reads: a base64-encoded JSON array
/// of strings, honored only by debuggable builds.
const ARGS_EXTRA: &str = "sapphire.args";

/// Builds the APK and copies it to `target/android/<Name>.apk`.
pub fn bundle(app: &App, options: &Options) -> anyhow::Result<Bundle> {
    ensure!(options.exe.is_none(), "--exe is not supported for android");
    let sdk = sdk_dir()?;
    let ndk = Ndk::locate(&sdk)?;
    // Fail now rather than after the native build.
    require_java()?;
    let variant = Variant::of(app, &options.features)?;
    let app = &variant.app;
    let claim = BundleClaim::take(Platform::Android)?;
    let library = build_library(app, &ndk, BuildProfile::app(options.release), &options.features, &[])?;
    let notices = notices::for_build(app, Some(TARGET), &options.features)?;
    let content = PhoneContent::of(options)?;
    let task = if options.release { GradleTask::AssembleProfile } else { GradleTask::AssembleDebug };
    let build_dir = build_dir(&super::bundle_dir(Platform::Android), app, &options.features);
    let gradle = Gradle { sdk: &sdk, ndk: &ndk, build_dir: &build_dir };
    let assets = Assets { content, notices: &notices };
    let built = gradle.build(&variant, version::development_number(), &library, assets, task)?;
    let apk = claim.staging(&format!("{}.apk", app.bundle_name))?;
    fs::copy(&built, &apk).with_context(|| format!("failed to copy {}", built.display()))?;
    claim.publish(&apk)
}

/// An app as one build of it installs on Android: with crash capture's managed half where its library links
/// the native one, which this alone decides, so the two can't be chosen apart (M7 ED13).
#[derive(Debug, PartialEq, Eq)]
struct Variant {
    app: App,
    captures: bool,
}

impl Variant {
    /// What `app` built with `features` is, by the crates Cargo resolves for exactly that build.
    fn of(app: &App, features: &[String]) -> anyhow::Result<Self> {
        let mut tree = workspace::cargo("tree");
        tree.args(["-p", &app.package, "--target", TARGET, "-e", "normal,no-proc-macro"])
            .args(["--prefix", "none", "--format", "{p}"]);
        if !features.is_empty() {
            tree.args(["--features", &features.join(",")]);
        }
        Ok(Self::from_tree(app, &workspace::output(&mut tree)?))
    }

    /// [`Variant::of`] for `cargo tree`'s output. The game with crash capture is another app to Android, so it
    /// neither replaces a player's install nor reads its files. The sandbox always captures and no player has it.
    fn from_tree(app: &App, tree: &str) -> Self {
        let captures = tree.lines().any(|line| line.split_whitespace().next() == Some(CAPTURE_CRATE));
        let app = if captures && app.package == super::GAME { app.qa() } else { app.clone() };
        Self { app, captures }
    }

    /// Fails unless `library` and the DEX files of `built`, the APK or AAB Gradle made around it, both hold crash
    /// capture or both don't, as this variant says: what was built, not what was asked for.
    fn check(&self, library: &Path, built: &Path) -> anyhow::Result<()> {
        let native = fs::read(library).with_context(|| format!("failed to read {}", library.display()))?;
        let dex = Command::new("unzip").arg("-p").arg(built).arg("*.dex").output();
        let dex = dex.with_context(|| format!("failed to run unzip on {}", built.display()))?;
        ensure!(dex.status.success() && !dex.stdout.is_empty(), "{} holds no DEX file", built.display());
        self.check_halves(shipped::captures_natively(&native), shipped::captures_in_dex(&dex.stdout))
            .with_context(|| format!("{} was put together wrong", built.display()))
    }

    fn check_halves(&self, native: bool, managed: bool) -> anyhow::Result<()> {
        let has = |half: bool| if half { "has" } else { "lacks" };
        ensure!(
            native == self.captures && managed == self.captures,
            "{} was to be built {} crash capture, but its library {} it and its Java {} it",
            self.app.package,
            if self.captures { "with" } else { "without" },
            has(native),
            has(managed)
        );
        Ok(())
    }
}

/// `app` as it installs when built with `features`: under its QA identity if that build captures crashes.
pub fn installed(app: &App, features: &[String]) -> anyhow::Result<App> {
    Ok(Variant::of(app, features)?.app)
}

/// The crate that is crash capture's native half.
const CAPTURE_CRATE: &str = "sapphire_crash";

/// Where `bundle` builds `app` with `features`, under the platform's output directory: `build/<Name>`, and
/// `build/<Name>-<features>` with features, sorted and joined by `-`. Each bundle a job makes keeps its own
/// Gradle outputs and history (M6 X7): main's CI of 2026-12-19 built the sandbox, then the game in its own
/// directory from the same project, then the sandbox's `dev` build in the sandbox's directory again, and
/// Gradle failed `mergeDebugResources` there in under a second, "Failed to clean up output files".
fn build_dir(root: &Path, app: &App, features: &[String]) -> PathBuf {
    let mut features: Vec<String> = features
        .iter()
        .map(|feature| {
            feature.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
        })
        .collect();
    features.sort();
    features.dedup();
    let name = std::iter::once(app.bundle_name.clone()).chain(features).collect::<Vec<_>>().join("-");
    root.join("build").join(name)
}

/// What a store package of the app holds for Android: the AAB Gradle's `bundleRelease` makes from a
/// `shipping` build of the library, that library before Gradle strips it, for its symbols, release lint's
/// report, and what the bundle's checks found ([`aab`]).
pub struct Packaged {
    pub aab: PathBuf,
    pub library: PathBuf,
    pub lint: PathBuf,
    pub checked: aab::Checked,
}

/// Builds the app's library in the `shipping` profile with `env` (the build's number and ID), and an AAB
/// around it and `content`, with Gradle working in `work_dir`, then checks it ([`aab::check`]). Release
/// lint fails it on any error. It's signed with the upload key if the environment names one
/// ([`aab::UPLOAD_KEYSTORE`]), and with the debug key otherwise.
pub fn package(
    app: &App,
    build: u32,
    env: &[(&str, OsString)],
    content: &Path,
    work_dir: &Path,
) -> anyhow::Result<Packaged> {
    let sdk = sdk_dir()?;
    let ndk = Ndk::locate(&sdk)?;
    require_java()?;
    let key = aab::Key::from_env();
    let variant = Variant::of(app, &[])?;
    ensure!(!variant.captures, "{} has crash capture without being asked: no store build does", app.package);
    let library = build_library(app, &ndk, BuildProfile::Shipping, &[], env)?;
    let notices = notices::for_build(app, Some(TARGET), &[])?;
    let gradle = Gradle { sdk: &sdk, ndk: &ndk, build_dir: work_dir };
    let assets = Assets { content: PhoneContent::Given(content.to_owned()), notices: &notices };
    let aab = gradle.build(&variant, build, &library, assets, GradleTask::BundleRelease)?;
    let tools = aab::Tools::locate(&sdk, &gradle.dir().join(BUNDLETOOL_CLASSPATH))?;
    let expected = aab::Expected {
        package: &app.bundle_id,
        version_code: build,
        version_name: &app.version,
        min_sdk: MIN_SDK,
        target_sdk: TARGET_SDK,
        activity: activity(app).name(),
        abi: ABI,
        library: library_file(app),
        key,
    };
    let assets = work_dir.join("gen").join(GradleTask::BundleRelease.variant()).join("assets");
    let checked = aab::check(&aab, &expected, &tools, &work_dir.join("checks"), &assets)?;
    Ok(Packaged { aab, library, lint: gradle.dir().join(LINT_REPORT), checked })
}

/// What Gradle's `bundletoolClasspath` task writes, under its build directory.
const BUNDLETOOL_CLASSPATH: &str = "bundletool.classpath";
/// Release lint's text report, under Gradle's build directory.
const LINT_REPORT: &str = "reports/lint-results-release.txt";

/// The Gradle builds xtask runs, and what each leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GradleTask {
    /// `bundle` and `run`'s development APK.
    AssembleDebug,
    /// `bundle` and `run`'s `--release` APK, for profiling: optimized, but debuggable, so it takes launch
    /// arguments.
    AssembleProfile,
    /// `package`'s store bundle: not debuggable, with the library's symbols, held to release lint, and
    /// with bundletool's classpath listed for its checks.
    BundleRelease,
}

impl GradleTask {
    /// Gradle's arguments: the tasks, and for the store build, the configuration cache off, so the upload
    /// key's passwords never reach it.
    fn args(self) -> &'static [&'static str] {
        match self {
            Self::AssembleDebug => &["assembleDebug"],
            Self::AssembleProfile => &["assembleProfile"],
            Self::BundleRelease => {
                &["--no-configuration-cache", "bundleRelease", "lintRelease", "bundletoolClasspath"]
            }
        }
    }

    fn variant(self) -> &'static str {
        match self {
            Self::AssembleDebug => "debug",
            Self::AssembleProfile => "profile",
            Self::BundleRelease => "release",
        }
    }

    /// What it builds, under Gradle's build directory.
    fn output(self) -> PathBuf {
        let variant = self.variant();
        match self {
            Self::AssembleDebug | Self::AssembleProfile => format!("outputs/apk/{variant}/app-{variant}.apk"),
            Self::BundleRelease => format!("outputs/bundle/{variant}/app-{variant}.aab"),
        }
        .into()
    }
}

/// The Gradle project in `platform/android/`, building one app in `build_dir`: its generated inputs in
/// `gen/<variant>/`, Gradle's own outputs in `gradle/` and its project cache in `gradle-cache/`.
struct Gradle<'a> {
    sdk: &'a Path,
    ndk: &'a Ndk,
    build_dir: &'a Path,
}

impl Gradle<'_> {
    /// Gradle's own build directory.
    fn dir(&self) -> PathBuf {
        self.build_dir.join("gradle")
    }

    /// The flags every Gradle run takes: the project cache (the task history and the configuration cache) kept
    /// with the build rather than in the shared project's `.gradle/`, so one build directory's outputs are never
    /// judged by another's history; and a stack trace when it fails, which names what it couldn't do.
    fn flags(&self) -> Vec<OsString> {
        vec!["--stacktrace".into(), "--project-cache-dir".into(), self.build_dir.join("gradle-cache").into()]
    }

    /// Generates the project's inputs for `variant` (the activity, SDL's Java, `library`, the `assets`, the icon
    /// and the names) and runs `task` offline, returning what it built once its halves are seen to agree.
    fn build(
        &self,
        variant: &Variant,
        build: u32,
        library: &Path,
        assets: Assets<'_>,
        task: GradleTask,
    ) -> anyhow::Result<PathBuf> {
        let app = &variant.app;
        let gen_dir = self.build_dir.join("gen").join(task.variant());
        let gradle_dir = self.dir();
        workspace::remove_dir_if_exists(&gen_dir)?;
        let project = workspace::root().join("platform/android");
        write_activity(&project, variant, &gen_dir.join("java"))?;
        sync_sdl_java(&gen_dir.join("java/org/libsdl/app"))?;
        let abi_dir = gen_dir.join("jniLibs").join(ABI);
        fs::create_dir_all(&abi_dir).with_context(|| format!("failed to create {}", abi_dir.display()))?;
        fs::copy(library, abi_dir.join(library_file(app)))
            .with_context(|| format!("failed to copy {}", library.display()))?;
        assets.write_into(&gen_dir.join("assets"))?;
        write_resources(app, &self.build_dir.join("icons"), &gen_dir.join("res"))?;

        // Offline unless `SAPPHIRE_GRADLE_ONLINE` is set: Gradle's Maven artifacts are downloads, which a build
        // on a developer's machine never makes, so one missing from Gradle's cache fails the build, naming it
        // (m4-plan §3, "Android packaging"). CI starts each job with an empty cache, so its Android job sets
        // the variable and Gradle fetches the Android plugin there, as it did before packaging went offline.
        let mut gradle = Command::new(project.join("gradlew"));
        gradle.current_dir(&project);
        if gradle_offline(env::var_os(GRADLE_ONLINE).as_deref()) {
            gradle.arg("--offline");
        }
        gradle
            .args(self.flags())
            .args(task.args())
            .args(gradle_properties(app, build, self.ndk, &gen_dir, &gradle_dir))
            .env("ANDROID_HOME", self.sdk);
        give_passwords(&mut gradle, UPLOAD_PASSWORDS.get().map_or(&[], Vec::as_slice));
        workspace::run(&mut gradle)?;
        let built = gradle_dir.join(task.output());
        variant.check(library, &built)?;
        Ok(built)
    }
}

/// What an app's `assets/` holds: the cooked content in `content/`, and the notices of what its library
/// links beside it (M6 X6), the cook's own (the fonts') staying in `content/`.
struct Assets<'a> {
    content: PhoneContent,
    notices: &'a Notices,
}

impl Assets<'_> {
    fn write_into(self, assets: &Path) -> anyhow::Result<()> {
        workspace::copy_dir(self.content.dir(), &assets.join("content"))?;
        self.notices.write_into(assets)
    }
}

/// The variables that hold the upload key's passwords, which only `app/build.gradle.kts` reads.
const PASSWORD_VARS: [&str; 2] = ["SAPPHIRE_UPLOAD_KEYSTORE_PASSWORD", "SAPPHIRE_UPLOAD_KEY_PASSWORD"];

/// The upload key's passwords xtask was started with, by variable, once [`take_upload_passwords`] has them.
static UPLOAD_PASSWORDS: OnceLock<Vec<(&'static str, OsString)>> = OnceLock::new();

/// Takes the upload key's passwords out of this process's environment, as `release::take_key` does the release
/// key, so cargo and the build scripts it runs start without them. Only Gradle gets them back.
///
/// # Safety
///
/// No other thread may be running, as [`std::env::remove_var`] asks.
pub unsafe fn take_upload_passwords() {
    let mut taken = Vec::new();
    for name in PASSWORD_VARS {
        if let Some(password) = env::var_os(name) {
            // SAFETY: no other thread is running, as this function asks of its caller.
            unsafe { env::remove_var(name) };
            taken.push((name, password));
        }
    }
    let _ = UPLOAD_PASSWORDS.set(taken);
}

/// Sets `passwords` on Gradle's run. Every task needs them, since the project reads them as it's configured.
fn give_passwords(gradle: &mut Command, passwords: &[(&'static str, OsString)]) {
    for (name, password) in passwords {
        gradle.env(name, password);
    }
}

/// The variable that lets Gradle fetch what its cache lacks: CI's Android job sets it, since each job starts
/// with an empty cache. Anywhere else Gradle runs offline.
const GRADLE_ONLINE: &str = "SAPPHIRE_GRADLE_ONLINE";

/// Whether Gradle runs `--offline`, given `SAPPHIRE_GRADLE_ONLINE`: unless it's set to something other than
/// empty or `0`.
fn gradle_offline(online: Option<&OsStr>) -> bool {
    online.is_none_or(|value| value.is_empty() || value == "0")
}

/// Writes the app's Android resources under `res`: its name in each language (`values/strings.xml`,
/// `values-ja/strings.xml`), and the launcher icon's mipmaps, made from the project's icon in `icons`.
fn write_resources(app: &App, icons: &Path, res: &Path) -> anyhow::Result<()> {
    super::make_icons(icons)?;
    workspace::copy_dir(&icons.join("android/res"), res)?;
    for (language, name) in app.display_name.by_language() {
        let dir = res.join(if language == "en" { "values".to_owned() } else { format!("values-{language}") });
        fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
        let path = dir.join("strings.xml");
        fs::write(&path, strings_xml(name)).with_context(|| format!("failed to write {}", path.display()))?;
    }
    Ok(())
}

/// A strings resource naming the app `app_name`, escaped as Android's resource compiler reads a string:
/// XML's metacharacters, quotes and backslashes, and a leading `@` or `?`, which would make it a reference.
fn strings_xml(name: &str) -> String {
    let mut escaped = String::with_capacity(name.len());
    for (i, c) in name.chars().enumerate() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\'' | '"' | '\\' => {
                escaped.push('\\');
                escaped.push(c);
            }
            '@' | '?' if i == 0 => {
                escaped.push('\\');
                escaped.push(c);
            }
            c => escaped.push(c),
        }
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- Made by xtask from platform/identity.toml. -->\n<resources>\n    \
         <string name=\"app_name\">{escaped}</string>\n</resources>\n"
    )
}

/// Bundles, picks the connected device (booting the emulator if there is none), installs
/// and launches, then streams the app's logcat until the app exits or Ctrl-C. Succeeds only
/// if the app's main function returned, with status 0 where the app logs it: a nonzero
/// status, a process that ends without returning, a logcat that stops under a running app
/// and a device that drops all fail the run.
pub fn run(app: &App, options: &Options, args: &[String]) -> anyhow::Result<()> {
    let apk = bundle(app, options)?;
    let app = &installed(app, &options.features)?;
    let sdk = sdk_dir()?;
    let program = sdk.join("platform-tools/adb");
    if options.dry_run {
        let mut install = Command::new(&program);
        install.args(["install", "-r"]).arg(&apk.path);
        let mut start = Command::new(&program);
        start_args(&mut start, app, args);
        for command in [&install, &start] {
            eprintln!("dry run: {}", workspace::shell_line(command));
        }
        return Ok(());
    }

    let adb = Adb::connect(&sdk, program)?;
    workspace::run(adb.command().args(["install", "-r"]).arg(&apk.path))?;
    drop(apk); // The device has its own copy now.
    start_and_follow(&adb, app, args, None)
}

/// Launches `app`, already installed on the booted device `serial`, with `args`, and streams its logcat
/// until its main function returns, judged as [`run`] judges it (M5 Z2: `bench-scale device`'s walks). The
/// last launch's app is stopped and gone first, and a launch that gets no surface within [`SURFACE_BOUND`]
/// is launched again, once (M6 X4).
pub fn launch(serial: &str, app: &App, args: &[String]) -> anyhow::Result<()> {
    let adb = Adb { program: adb()?, serial: serial.to_owned() };
    for again in [false, true] {
        adb.stop(&app.bundle_id)?;
        match start_and_follow(&adb, app, args, Some(SURFACE_BOUND)) {
            Err(error) if !again && error.is::<NoSurface>() => eprintln!("{error}; launching it again, once"),
            followed => return followed,
        }
    }
    unreachable!("the second launch's result is returned")
}

/// Installs `apk`, `app`'s, on the connected device `serial`, uninstalling it first so its pipeline cache starts
/// cold (M6 X3: the phone session's first reading is the cold warm-up).
pub fn install_fresh(serial: &str, app: &App, apk: &Path) -> anyhow::Result<()> {
    let adb = Adb { program: adb()?, serial: serial.to_owned() };
    adb.install_fresh(app, apk)
}

/// Puts `files` in `folder` of `app`'s cache on the device `serial`, through `/data/local/tmp` and `run-as`
/// (M6 X3: the phone session's replays), and returns the folder as the app reads it: its relative paths resolve
/// under its cache.
pub fn put_files(serial: &str, app: &App, files: &[PathBuf], folder: &str) -> anyhow::Result<String> {
    let adb = Adb { program: adb()?, serial: serial.to_owned() };
    let staging = format!("/data/local/tmp/{folder}");
    workspace::output(adb.command().args(["shell", "mkdir", "-p", &staging]))?;
    workspace::output(
        adb.command().args(["shell", "run-as", &app.bundle_id, "mkdir", "-p"]).arg(format!("cache/{folder}")),
    )?;
    for file in files {
        let name = file.file_name().context("a file to put has a name")?.to_string_lossy().into_owned();
        workspace::output(adb.command().arg("push").arg(file).arg(format!("{staging}/{name}")))?;
        workspace::output(
            adb.command()
                .args(["shell", "run-as", &app.bundle_id, "cp"])
                .arg(format!("{staging}/{name}"))
                .arg(format!("cache/{folder}/{name}")),
        )?;
    }
    Ok(folder.to_owned())
}

/// One of the device's own readings, as text (M6 X3): `surfaces` (`dumpsys SurfaceFlinger`), `battery`
/// (`dumpsys battery`), `thermal` (`dumpsys thermalservice`) or `brightness` (the screen's setting and mode).
pub fn read_device(serial: &str, what: &str) -> anyhow::Result<String> {
    let adb = Adb { program: adb()?, serial: serial.to_owned() };
    let shell = |args: &[&str]| workspace::output(adb.command().arg("shell").args(args));
    match what {
        "surfaces" => shell(&["dumpsys", "SurfaceFlinger"]),
        "battery" => shell(&["dumpsys", "battery"]),
        "thermal" => shell(&["dumpsys", "thermalservice"]),
        "brightness" => Ok(format!(
            "screen_brightness={}\nscreen_brightness_mode={} (0 fixed, 1 automatic)\n",
            shell(&["settings", "get", "system", "screen_brightness"])?.trim(),
            shell(&["settings", "get", "system", "screen_brightness_mode"])?.trim()
        )),
        other => bail!("no device reading {other:?}: surfaces, battery, thermal or brightness"),
    }
}

/// The size the phone session gives logcat's main buffer (M6 X3): a bench logs its whole result in one burst as
/// it ends, about 250 KB for the longest arm, and logd's default buffer (256 KiB on the emulator) wraps before
/// `adb logcat` has read it, dropping the lines the report reads. Sixty times the longest log, with room for the
/// rest of the device's logging.
pub const SESSION_LOG_BUFFER: &str = "16M";

/// The size of the device's main log buffer, as `logcat -G` takes it (`256K`), from `logcat -b main -g`; `None`
/// if its answer can't be read.
pub fn log_buffer(serial: &str) -> anyhow::Result<Option<String>> {
    let adb = Adb { program: adb()?, serial: serial.to_owned() };
    Ok(ring_size(&workspace::output(adb.command().args(["logcat", "-b", "main", "-g"]))?))
}

/// Sets the device's main log buffer to `size` (`16M`, `256K`) and returns its answer to `logcat -g` after,
/// which says whether logd took it.
pub fn set_log_buffer(serial: &str, size: &str) -> anyhow::Result<String> {
    let adb = Adb { program: adb()?, serial: serial.to_owned() };
    workspace::output(adb.command().args(["logcat", "-b", "main", "-G", size]))
        .with_context(|| format!("setting {serial}'s main log buffer to {size}"))?;
    Ok(workspace::output(adb.command().args(["logcat", "-b", "main", "-g"]))?.trim().to_owned())
}

/// The ring buffer's size in `logcat -g`'s answer, as `-G` takes it: `main: ring buffer is 256 KiB (…)` (or
/// `256Kb` on older Android) is `256K`.
fn ring_size(answer: &str) -> Option<String> {
    let rest = answer.split_once("ring buffer is ")?.1.trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let unit = rest[digits.len()..].trim_start().chars().next();
    let suffix = match unit? {
        'K' | 'k' => "K",
        'M' | 'm' => "M",
        'B' | 'b' => "",
        _ => return None,
    };
    (!digits.is_empty()).then(|| format!("{digits}{suffix}"))
}

/// Whether the device `serial` is an emulator, not a phone: its serial, or `ro.kernel.qemu` or `ro.boot.qemu`
/// (newer emulator images may set only the second), for one reached by a TCP serial.
fn is_emulator(serial: &str) -> anyhow::Result<bool> {
    if serial.starts_with("emulator-") {
        return Ok(true);
    }
    let adb = Adb { program: adb()?, serial: serial.to_owned() };
    for property in ["ro.kernel.qemu", "ro.boot.qemu"] {
        if workspace::output(adb.command().args(["shell", "getprop", property]))?.trim() == "1" {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A TCP address or emulator port can name another device on the next run.
pub(super) fn session_device(serial: &str) -> anyhow::Result<(bool, String)> {
    let adb = Adb { program: adb()?, serial: serial.to_owned() };
    let property = |name: &str| -> anyhow::Result<String> {
        let value = workspace::output(adb.command().args(["shell", "getprop", name]))?;
        let value = value.trim();
        ensure!(!value.is_empty() && value != "unknown", "missing Android session property {name}");
        Ok(value.to_owned())
    };
    let runtime = property("ro.build.fingerprint")?;
    if !is_emulator(serial)? {
        return Ok((true, format!("{} {runtime}", property("ro.serialno")?)));
    }
    let profile = property("ro.boot.qemu.avd_name").or_else(|_| -> anyhow::Result<String> {
        let response = workspace::output(adb.command().args(["emu", "avd", "name"]))?;
        let name = response.lines().next().context("the emulator has no AVD name")?;
        ensure!(!name.is_empty() && !name.starts_with("KO") && name != "OK", "missing AVD name");
        Ok(name.to_owned())
    })?;
    let size = workspace::output(adb.command().args(["shell", "wm", "size"]))?;
    let density = workspace::output(adb.command().args(["shell", "wm", "density"]))?;
    Ok((false, format!("{profile} {runtime} {size} {density}")))
}

/// Starts `app`'s activity with `args` and follows its logcat to the end ([`follow_logcat`]), giving it up
/// with [`NoSurface`] if its main function hasn't started within `surface_bound`.
fn start_and_follow(
    adb: &Adb,
    app: &App,
    args: &[String],
    surface_bound: Option<Duration>,
) -> anyhow::Result<()> {
    let component = activity(app).component();
    let mut start = adb.command();
    start_args(&mut start, app, args);
    // A PID alone can match a previous launch still in logd. The activity echoes this tag
    // and its PID before SDL starts, so no other process's buffered logs reach the report.
    let token = format!("{:016x}", RandomState::new().hash_one(adb.serial.as_str()));
    start.args(["--es", "sapphire.launch", &token]);
    eprintln!("launching {component} on {}", adb.serial);
    // `am` prints its report, errors included, on stdout, and some versions exit 0 on errors.
    let launch = start.stderr(Stdio::inherit()).output().context("failed to run adb")?;
    let report = String::from_utf8_lossy(&launch.stdout);
    eprint!("{report}");
    ensure!(launch.status.success() && !report.contains("Error"), "failed to launch {component}");

    let pids = adb.pids(&app.bundle_id).map_err(|why| anyhow!("lost {} during launch: {why}", adb.serial))?;
    let pid = match pids.as_slice() {
        [pid] => pid.clone(),
        [] => {
            // A short app can have returned before `am start -W` handed back control.
            let lines =
                workspace::output(adb.command().args(["logcat", "-d", "-v", "raw", "-s", "Sapphire:I"]))?;
            launch_pid(&lines, &token).context("the app exited without a launch marker")?.to_owned()
        }
        _ => bail!("{} runs as several processes ({})", app.bundle_id, pids.join(", ")),
    };
    eprintln!("streaming logcat for pid {pid}; Ctrl-C detaches and leaves the app running");
    follow_logcat(adb, &app.bundle_id, &pid, &token, surface_bound)
}

fn launch_pid<'a>(lines: &'a str, token: &str) -> Option<&'a str> {
    let prefix = format!("sapphire launch={token} pid=");
    lines.lines().find_map(|line| line.trim().strip_prefix(&prefix).filter(|pid| pid.parse::<u32>().is_ok()))
}

/// `am start`'s arguments for `app` with `args`. `-S` stops a running instance first: the activity is
/// single-instance, so a running one would get the new intent, and its arguments, only through
/// `onNewIntent`.
fn start_args(command: &mut Command, app: &App, args: &[String]) {
    command.args(["shell", "am", "start", "-S", "-W", "-n", &activity(app).component()]);
    if !args.is_empty() {
        command.args(["--es", ARGS_EXTRA, &encode_args(args)]);
    }
}

/// The headless emulator booted for a run of walks (M5 Z2), with an app installed fresh on it, killed when
/// this drops: [`AVD`] started as `run` starts it, but saving no snapshot, so it keeps nothing.
pub struct Emulator {
    adb: Adb,
    /// The emulator process this started, and its log.
    process: (Child, PathBuf),
}

impl Emulator {
    /// Boots [`AVD`] headless (`-no-window -gpu host`), waits for Android to finish booting, then installs
    /// `apk`, `app` uninstalled first so its pipeline cache starts cold. Refuses to start beside a device
    /// already connected or an emulator already starting: a run of walks is on the emulator it boots, alone.
    pub fn boot(app: &App, apk: &Path) -> anyhow::Result<Self> {
        let sdk = sdk_dir()?;
        let program = sdk.join("platform-tools/adb");
        ensure!(program.is_file(), "adb not found; install the SDK's platform-tools");
        let connected = list_devices(&workspace::output(Command::new(&program).arg("devices"))?);
        if let Some(device) = connected.first() {
            bail!("{} is already connected: a run of walks boots its own emulator, alone", device.serial);
        }
        let (serial, process) = start_avd(&sdk, &program, &["-no-snapshot-save"])?;
        let Some(process) = process else {
            bail!("{AVD} was already starting: a run of walks boots its own emulator, alone");
        };
        let mut emulator = Self { adb: Adb { program, serial }, process };
        emulator.adb.wait_for_boot(Some(&mut emulator.process))?;
        emulator.adb.install_fresh(app, apk)?;
        Ok(emulator)
    }

    pub fn serial(&self) -> &str {
        &self.adb.serial
    }
}

impl Drop for Emulator {
    /// Kills the emulator through its console, and waits a minute at most for it to go.
    fn drop(&mut self) {
        eprintln!("stopping {}", self.adb.serial);
        let _ = self.adb.command().args(["emu", "kill"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let (child, log) = &mut self.process;
        for _ in 0..60 {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
        eprintln!(
            "the emulator was still up a minute after `emu kill`; killing it (its log: {})",
            log.display()
        );
        stop_child(child);
    }
}

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Only for the process started by this run. A reused emulator never passes through here.
fn register_child(
    child: &mut Child,
    log: &Path,
    attempts: u32,
    mut discover: impl FnMut() -> anyhow::Result<Option<String>>,
) -> anyhow::Result<String> {
    let mut wait = || -> anyhow::Result<String> {
        for _ in 0..attempts {
            if let Some(status) = child.try_wait()? {
                bail!("the emulator exited during startup ({status}); see {}", log.display());
            }
            if let Some(serial) = discover()? {
                return Ok(serial);
            }
            thread::sleep(Duration::from_secs(1));
        }
        bail!("the emulator did not reach adb in {attempts} s; see {}", log.display())
    };
    match wait() {
        Ok(serial) => Ok(serial),
        Err(error) => {
            stop_child(child);
            Err(error)
        }
    }
}

/// SDLActivity logs this as it calls `SDL_main`, which it does only once its surface is ready, the activity
/// resumed and its window focused.
const MAIN_STARTED: &str = "Running main function";

/// SDLActivity logs this once `SDL_main` has returned, whatever it returned.
const MAIN_FINISHED: &str = "Finished main function";

/// The platform layer's `android_main` logs this (tag `sapphire`, info), then the integer
/// status, as the app's main function returns: `main returned status=<n>`. Builds from
/// before it have only [`MAIN_FINISHED`].
const MAIN_RETURNED: &str = "main returned status=";

/// What a process logs as it crashes: bionic for a fatal signal (a Rust panic aborts, and
/// crash capture passes the signal on), the Java runtime for an uncaught exception.
const CRASH_MARKERS: [&str; 2] = ["Fatal signal", "FATAL EXCEPTION"];

/// Streams process `pid`'s logcat to stdout until the app's main function returns (the
/// process itself lives on, cached), the process dies, logcat stops, the device drops
/// (`logcat --pid` would outlive the first two) or, given a `surface_bound`, the main function
/// hasn't started within it, then judges the run by [`AppLog::outcome`].
fn follow_logcat(
    adb: &Adb,
    package: &str,
    pid: &str,
    token: &str,
    surface_bound: Option<Duration>,
) -> anyhow::Result<()> {
    follow_logcat_with_timing(
        adb,
        package,
        pid,
        token,
        LogcatTiming { process_poll: Duration::from_secs(1), drain: Duration::from_secs(1), surface_bound },
    )
}

/// Real devices need time for their final log lines to arrive. Synthetic process fixtures can
/// acknowledge that their output is already in the pipe instead of waiting out those intervals.
struct LogcatTiming {
    process_poll: Duration,
    drain: Duration,
    /// How long the app's main function has to start, if there's a limit.
    surface_bound: Option<Duration>,
}

/// What the logcat forwarder tells [`follow_logcat`] of.
enum Seen {
    /// The activity marked this launch.
    Launched,
    /// SDL started the app's main function: it had a surface.
    Started,
    /// The app's main function returned.
    Returned,
}

/// A launch whose activity got no surface within its bound, so SDL never ran the app's main function: what
/// [`launch`] launches again.
#[derive(Debug)]
struct NoSurface(Duration);

impl std::fmt::Display for NoSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the app got no surface in {} s, so SDL never ran its main function", self.0.as_secs())
    }
}

impl std::error::Error for NoSurface {}

fn follow_logcat_with_timing(
    adb: &Adb,
    package: &str,
    pid: &str,
    token: &str,
    timing: LogcatTiming,
) -> anyhow::Result<()> {
    let mut command = adb.command();
    command.arg("logcat").arg(format!("--pid={pid}")).stdout(Stdio::piped());
    eprintln!("$ adb -s {} logcat --pid={pid}", adb.serial);
    let mut logcat = command.spawn().context("failed to start adb logcat")?;
    let stdout = logcat.stdout.take().expect("stdout is piped");
    let (seen, seen_rx) = mpsc::channel();
    let marker = format!("sapphire launch={token} pid={pid}");
    let forward = thread::spawn(move || -> std::io::Result<AppLog> {
        let mut log = AppLog::default();
        let mut current = false;
        let mut out = std::io::stdout().lock();
        for line in BufReader::new(stdout).lines() {
            let line = line?;
            if !current {
                if line.trim_end().ends_with(&marker) {
                    current = true;
                    log.unmarked.clear();
                    let _ = seen.send(Seen::Launched);
                } else {
                    log.hold(line);
                }
                continue;
            }
            writeln!(out, "{line}")?;
            let started = log.started;
            // The receiver is gone only if the caller already stopped following.
            if log.observe(&line) {
                let _ = seen.send(Seen::Returned);
            } else if log.started && !started {
                let _ = seen.send(Seen::Started);
            }
        }
        Ok(log)
    });

    let clock = Stopwatch::start();
    let mut launched = false;
    let mut started = false;
    let stop = loop {
        let stop = match seen_rx.recv_timeout(timing.process_poll) {
            Ok(Seen::Returned) => break None,
            Ok(Seen::Launched) => {
                launched = true;
                continue;
            }
            Ok(Seen::Started) => {
                started = true;
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => match adb.process(package, pid) {
                Process::Running => Stop::LogcatEnded,
                Process::Gone => Stop::ProcessGone,
                Process::Unreachable(why) => Stop::DeviceLost(why),
            },
            Err(mpsc::RecvTimeoutError::Timeout) => match adb.process(package, pid) {
                Process::Running if !launched && clock.elapsed() > SURFACE_BOUND => Stop::NoMarker,
                Process::Running => match timing.surface_bound {
                    Some(bound) if !started && clock.elapsed() > bound => Stop::NoSurface(bound),
                    _ => continue,
                },
                Process::Gone => Stop::ProcessGone,
                Process::Unreachable(why) => Stop::DeviceLost(why),
            },
        };
        break Some(stop);
    };
    thread::sleep(timing.drain); // Let logcat print the last lines.
    // Ok if it exited already: then `wait` returns its own status, which `Stop::LogcatEnded` reports.
    let _ = logcat.kill();
    let status = logcat.wait()?;
    let log = forward.join().expect("the logcat forwarder doesn't panic")?;
    eprintln!("{}", log.outcome(stop, &status.to_string())?);
    Ok(())
}

/// Why [`follow_logcat`] stopped before the app's main function returned.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stop {
    /// The activity marker never reached the reader.
    NoMarker,
    /// `pidof` no longer lists the process.
    ProcessGone,
    /// `adb logcat` exited while the process still ran.
    LogcatEnded,
    /// adb no longer reaches the device: what it said.
    DeviceLost(String),
    /// The app's main function hadn't started within this bound.
    NoSurface(Duration),
}

/// What the app's logcat showed.
#[derive(Debug, Default)]
struct AppLog {
    /// SDLActivity logged [`MAIN_STARTED`].
    started: bool,
    /// SDLActivity logged [`MAIN_FINISHED`].
    main_finished: bool,
    /// The status the app's main function returned, where the platform layer logged it
    /// ([`MAIN_RETURNED`]).
    status: Option<i32>,
    /// The first line that reported a crash.
    crash: Option<String>,
    /// The last [`UNMARKED_LINES`] before this launch's marker, until it comes: an earlier process's of the same
    /// ID, or this one's if it ended before its activity could mark the launch.
    unmarked: VecDeque<String>,
}

/// How many lines a launch that never marked itself is reported with: a Java exception's trace and what's around it.
const UNMARKED_LINES: usize = 60;

impl AppLog {
    /// Keeps a line from before this launch's marker, and says nothing of it unless the marker never comes.
    fn hold(&mut self, line: String) {
        if self.unmarked.len() == UNMARKED_LINES {
            self.unmarked.pop_front();
        }
        self.unmarked.push_back(line);
    }

    /// What was held, to end an error with.
    fn unmarked_lines(&self) -> String {
        let mut text = String::new();
        if !self.unmarked.is_empty() {
            text.push_str(". Its log's last lines, which may be an earlier process's of the same ID:");
        }
        for line in &self.unmarked {
            text.push('\n');
            text.push_str(line);
        }
        text
    }

    /// Takes in one logcat line; true when it says the app's main function returned.
    fn observe(&mut self, line: &str) -> bool {
        if line.contains(MAIN_STARTED) {
            self.started = true;
            return false;
        }
        if line.contains(MAIN_FINISHED) {
            self.main_finished = true;
            return true;
        }
        if let Some((_, rest)) = line.split_once(MAIN_RETURNED)
            && let Some(Ok(status)) = rest.split_whitespace().next().map(str::parse)
        {
            self.status = Some(status);
            return true;
        }
        if self.crash.is_none() && CRASH_MARKERS.iter().any(|marker| line.contains(marker)) {
            self.crash = Some(line.trim().to_owned());
        }
        false
    }

    /// The run's result once following stopped: `stop` is `None` when the main function
    /// returned, and `logcat` is how logcat exited. Only a returned main function succeeds,
    /// and only with status 0 where the platform layer logged it ([`MAIN_RETURNED`]). Without
    /// that line SDL's carries no status, so an app that fails from main passes there. Ctrl-C
    /// never gets here; it ends xtask and leaves the app running.
    fn outcome(&self, stop: Option<Stop>, logcat: &str) -> anyhow::Result<&'static str> {
        if let Some(status) = self.status {
            ensure!(status == 0, "the app's main function returned status {status}");
            return Ok("the app's main function returned status 0");
        }
        let Some(stop) = stop.filter(|_| !self.main_finished) else {
            return Ok("the app's main function returned");
        };
        match (stop, &self.crash) {
            (Stop::ProcessGone, Some(crash)) => bail!("the app crashed: {crash}"),
            (Stop::ProcessGone, None) if !self.unmarked.is_empty() => bail!(
                "the app's process ended before its activity marked this launch{}",
                self.unmarked_lines()
            ),
            (Stop::ProcessGone, None) => bail!(
                "the app's process ended without returning from its main function: it was stopped (swiped \
                 away, `am force-stop`, low memory) or crashed without saying why; see the log above"
            ),
            (Stop::LogcatEnded, _) => bail!("adb logcat ended ({logcat}) while the app still ran"),
            (Stop::DeviceLost(why), _) => {
                bail!("lost the device while the app ran ({why}); its outcome is unknown")
            }
            (Stop::NoMarker, _) => {
                bail!("logcat never showed this launch's activity marker{}", self.unmarked_lines())
            }
            (Stop::NoSurface(bound), _) => Err(NoSurface(bound).into()),
        }
    }
}

/// What became of the app's process.
#[derive(Debug, PartialEq, Eq)]
enum Process {
    Running,
    Gone,
    /// adb no longer reaches the device: what it said.
    Unreachable(String),
}

/// The app's launcher activity: a class named for the bundle ID's last segment, in the Java package
/// the bundle ID names, which is also the Gradle namespace.
struct Activity<'a> {
    package: &'a str,
    class: String,
}

fn activity(app: &App) -> Activity<'_> {
    // `App::new` holds every segment to ASCII letters and digits, starting with a letter.
    let last = app.bundle_id.rsplit('.').next().expect("rsplit yields at least one piece");
    let (first, rest) = last.split_at(1);
    Activity { package: &app.bundle_id, class: format!("{}{rest}Activity", first.to_ascii_uppercase()) }
}

impl Activity<'_> {
    /// As `am start -n` takes it, and as the runbooks write it.
    fn component(&self) -> String {
        format!("{}/.{}", self.package, self.class)
    }

    /// As the manifest names it.
    fn name(&self) -> String {
        format!("{}.{}", self.package, self.class)
    }

    /// Where its source goes, under a Java source root.
    fn source_path(&self) -> PathBuf {
        let mut path: PathBuf = self.package.split('.').collect();
        path.push(format!("{}.java", self.class));
        path
    }
}

/// Fills the activity's template for `variant`. The values are a bundle ID, a package name and a call of our
/// own, which need no escaping in Java.
fn render_activity(template: &str, variant: &Variant) -> anyhow::Result<String> {
    let app = &variant.app;
    let activity = activity(app);
    let variables = [
        ("PACKAGE", activity.package),
        ("CLASS", activity.class.as_str()),
        ("LIBRARY", app.package.as_str()),
        ("BEFORE_SDL", if variant.captures { CAPTURE_CALL } else { "" }),
    ];
    super::fill_template(template, "activity", &variables, String::push_str)
}

/// Writes `variant`'s activity under the Java source root `java_dir`, from the templates in the Gradle project
/// `project`, and crash capture's class beside it if its library has the rest.
fn write_activity(project: &Path, variant: &Variant, java_dir: &Path) -> anyhow::Result<()> {
    let read = |template: &str| {
        let path = project.join(template);
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))
    };
    let path = java_dir.join(activity(&variant.app).source_path());
    let dir = path.parent().expect("the path has a parent");
    fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let mut files = vec![(path.clone(), render_activity(&read(ACTIVITY_TEMPLATE)?, variant)?)];
    if variant.captures {
        let class = super::fill_template(
            &read(CAPTURE_TEMPLATE)?,
            "crash capture",
            &[("PACKAGE", &variant.app.bundle_id)],
            String::push_str,
        )?;
        files.push((dir.join(format!("{CAPTURE_CLASS}.java")), class));
    }
    for (path, text) in files {
        fs::write(&path, text).with_context(|| format!("failed to write {}", path.display()))?;
    }
    Ok(())
}

/// Everything the Gradle project takes from xtask (see `app/build.gradle.kts`): `build` is the build
/// number, Android's `versionCode`.
fn gradle_properties(app: &App, build: u32, ndk: &Ndk, gen_dir: &Path, gradle_dir: &Path) -> Vec<OsString> {
    let path = |name: &str, path: &Path| {
        let mut property = OsString::from(format!("-Psapphire.{name}="));
        property.push(path);
        property
    };
    vec![
        path("genDir", gen_dir),
        path("buildDir", gradle_dir),
        path("ndkPath", &ndk.root),
        format!("-Psapphire.ndkVersion={}", ndk.revision).into(),
        format!("-Psapphire.applicationId={}", app.bundle_id).into(),
        format!("-Psapphire.activity={}", activity(app).name()).into(),
        format!("-Psapphire.versionName={}", app.version).into(),
        format!("-Psapphire.versionCode={build}").into(),
    ]
}

/// The NDK a package builds with, whose C and C++ headers' and runtime's paths a shipping build remaps
/// ([`super::symbols`]).
pub(super) fn ndk_root() -> anyhow::Result<PathBuf> {
    Ok(Ndk::locate(&sdk_dir()?)?.root)
}

/// The SDK's `adb`.
pub fn adb() -> anyhow::Result<PathBuf> {
    Ok(sdk_dir()?.join("platform-tools/adb"))
}

/// The Android SDK: `ANDROID_HOME`, else the deprecated `ANDROID_SDK_ROOT`, else Android
/// Studio's default location.
fn sdk_dir() -> anyhow::Result<PathBuf> {
    let configured = configured_path(env::var_os("ANDROID_HOME"))
        .or_else(|| configured_path(env::var_os("ANDROID_SDK_ROOT")));
    match configured.map(PathBuf::from).or_else(default_sdk_dir) {
        Some(dir) if dir.is_dir() => Ok(dir),
        Some(dir) => bail!("no Android SDK at {}; set ANDROID_HOME", dir.display()),
        None => bail!("Android SDK not found; set ANDROID_HOME"),
    }
}

fn configured_path(value: Option<OsString>) -> Option<OsString> {
    value.filter(|path| !path.as_encoded_bytes().trim_ascii().is_empty())
}

fn default_sdk_dir() -> Option<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME")?);
    match env::consts::OS {
        "macos" => Some(home.join("Library/Android/sdk")),
        "linux" => Some(home.join("Android/Sdk")),
        _ => None,
    }
}

/// Gradle runs on `JAVA_HOME`, or else on the `java` in `PATH`.
fn require_java() -> anyhow::Result<()> {
    if env::var_os("JAVA_HOME").is_some_and(|home| !home.is_empty()) {
        return Ok(());
    }
    let java = Command::new("java").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status();
    ensure!(
        java.is_ok_and(|status| status.success()),
        "Gradle needs a JDK 17+: set JAVA_HOME (for example to /opt/homebrew/opt/openjdk@17)"
    );
    Ok(())
}

/// An Android NDK.
struct Ndk {
    root: PathBuf,
    /// `Pkg.Revision`, for example `29.0.14206865`.
    revision: String,
}

impl Ndk {
    /// `ANDROID_NDK_HOME`, else the newest NDK installed in the SDK.
    fn locate(sdk: &Path) -> anyhow::Result<Self> {
        let root = match configured_path(env::var_os("ANDROID_NDK_HOME")) {
            Some(root) => PathBuf::from(root),
            None => {
                let dir = sdk.join("ndk");
                let names = fs::read_dir(&dir).into_iter().flatten().flatten().map(|entry| entry.file_name());
                let names: Vec<String> = names.filter_map(|name| name.into_string().ok()).collect();
                let newest = newest_version(names.iter().map(String::as_str)).with_context(|| {
                    format!(
                        "no NDK in {}; install r{MIN_NDK}+ with `sdkmanager \"ndk;<version>\"` or set ANDROID_NDK_HOME",
                        dir.display()
                    )
                })?;
                dir.join(newest)
            }
        };
        let properties = root.join("source.properties");
        let text = fs::read_to_string(&properties)
            .with_context(|| format!("{} is not an NDK: cannot read source.properties", root.display()))?;
        let revision = ndk_revision(&text)
            .with_context(|| format!("no Pkg.Revision in {}", properties.display()))?
            .to_owned();
        let major = revision.split('.').next().and_then(|major| major.parse::<u32>().ok());
        ensure!(
            major.is_some_and(|major| major >= MIN_NDK),
            "NDK {revision} at {} is too old: 16 KB page alignment needs r{MIN_NDK}+ (spec §6.7)",
            root.display()
        );
        Ok(Self { root, revision })
    }

    /// The environment for cross-compiling to Android: cc-rs and CMake for C and C++, and
    /// the linker for rustc.
    fn cargo_env(&self) -> anyhow::Result<Vec<(&'static str, OsString)>> {
        let bin = self.root.join("toolchains/llvm/prebuilt").join(host_tag()?).join("bin");
        let clang = bin.join(format!("{TARGET}{MIN_SDK}-clang"));
        ensure!(clang.is_file(), "{} is missing from the NDK", clang.display());
        let mut clang_cxx = clang.clone().into_os_string();
        clang_cxx.push("++");
        Ok(vec![
            ("ANDROID_NDK_HOME", self.root.clone().into()),
            ("ANDROID_NDK_ROOT", self.root.clone().into()),
            // SDL's CMake build fails without the NDK's toolchain file.
            ("CMAKE_TOOLCHAIN_FILE_aarch64_linux_android", self.cmake_toolchain()?.into()),
            ("CC_aarch64_linux_android", clang.clone().into()),
            ("CXX_aarch64_linux_android", clang_cxx),
            ("AR_aarch64_linux_android", bin.join("llvm-ar").into()),
            ("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER", clang.into()),
        ])
    }

    /// A CMake toolchain file that wraps the NDK's to build for [`MIN_SDK`]; the NDK's
    /// own defaults to its oldest supported API level (21). Written to
    /// `target/android/cmake/` only when it changes. It keeps the NDK file's name, which is
    /// how the `cmake` crate recognizes an NDK build. sdl3-sys doesn't rebuild when this
    /// changes: after an NDK or minSdk change, `cargo clean -p sdl3-sys --target
    /// aarch64-linux-android`.
    fn cmake_toolchain(&self) -> anyhow::Result<PathBuf> {
        let ndk_file = self.root.join("build/cmake/android.toolchain.cmake");
        let text = format!(
            "# Generated by cargo xtask (xtask/src/platforms/android.rs).\n\
             set(ANDROID_PLATFORM android-{MIN_SDK})\n\
             include(\"{}\")\n",
            ndk_file.display().to_string().replace('\\', "/")
        );
        Self::publish_toolchain(&super::bundle_dir(Platform::Android).join("cmake"), &text)
    }

    /// A package and a dev build have separate locks and can use different NDKs.
    /// Publish under a content-specific directory so an active reader's include never changes.
    fn publish_toolchain(root: &Path, text: &str) -> anyhow::Result<PathBuf> {
        use std::hash::{DefaultHasher, Hash as _, Hasher as _};
        let mut key = DefaultHasher::new();
        text.hash(&mut key);
        let dir = root.join(format!("{:016x}", key.finish()));
        fs::create_dir_all(&dir)?;
        let lock = workspace::lock_file(&dir.join("publish.lock"))?;
        lock.lock()?;
        let path = dir.join("android.toolchain.cmake");
        match fs::read_to_string(&path) {
            Ok(prior) => ensure!(prior == text, "unexpected toolchain at {}", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let partial = dir.join("toolchain.partial");
                fs::write(&partial, text)?;
                fs::rename(partial, &path)?;
            }
            Err(error) => return Err(error.into()),
        }
        Ok(path)
    }
}

/// The NDK's prebuilt toolchain directory for this host. The macOS NDK ships universal
/// binaries under the `darwin-x86_64` name.
fn host_tag() -> anyhow::Result<&'static str> {
    match env::consts::OS {
        "macos" => Ok("darwin-x86_64"),
        "linux" => Ok("linux-x86_64"),
        os => bail!("Android builds need a macOS or Linux host, not {os} (spec §2)"),
    }
}

/// The highest dotted version among `names`, compared numerically; other names are ignored.
pub(super) fn newest_version<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let parse = |name: &str| name.split('.').map(|part| part.parse::<u32>().ok()).collect::<Option<Vec<_>>>();
    names.into_iter().filter_map(|name| Some((parse(name)?, name))).max().map(|(_, name)| name)
}

/// `Pkg.Revision` from an NDK's `source.properties`.
fn ndk_revision(source_properties: &str) -> Option<&str> {
    source_properties.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "Pkg.Revision").then(|| value.trim())
    })
}

fn library_file(app: &App) -> String {
    format!("lib{}.so", app.package)
}

/// Builds the app crate's library as a `cdylib` in `profile`, with `features` and the extra environment
/// `extra`, and returns its path.
fn build_library(
    app: &App,
    ndk: &Ndk,
    profile: BuildProfile,
    features: &[String],
    extra: &[(&str, OsString)],
) -> anyhow::Result<PathBuf> {
    super::check_scripts(features)?;
    eprintln!("using NDK {} at {}", ndk.revision, ndk.root.display());
    let mut env = ndk.cargo_env()?;
    env.extend(extra.iter().map(|(name, value)| (*name, value.clone())));
    let file = library_file(app);
    // `cargo rustc` adds the cdylib crate type for this build only, so desktop and iOS keep
    // linking the crate as an rlib. The soname names the library for Android's loader.
    let build = CargoBuild { package: &app.package, target: Some(TARGET), profile, features, env: &env };
    let mut command = build.command("rustc");
    command.args(["--lib", "--crate-type", "cdylib", "--", "-C"]);
    command.arg(format!("link-arg=-Wl,-soname,{file}"));
    workspace::build_artifact(&mut command, &file, |artifact| {
        artifact.filenames.into_iter().find(|path| path.file_name().is_some_and(|name| *name == *file))
    })
}

/// Copies SDL's Java glue from the `sdl3-src` crate that Cargo.lock pins into `dest`.
fn sync_sdl_java(dest: &Path) -> anyhow::Result<()> {
    let sdl = locked_package("sdl3-src")?;
    let source = sdl.dir.join("SDL/android-project/app/src/main/java/org/libsdl/app");
    workspace::copy_dir(&source, dest)?;
    eprintln!("copied SDL {} Java sources into {}", sdl.version, super::display(dest));
    Ok(())
}

/// A dependency as Cargo.lock resolves it.
struct LockedPackage {
    version: String,
    /// Where cargo unpacked its sources.
    dir: PathBuf,
}

/// Finds `name` among the packages Cargo.lock resolves for the Android target.
fn locked_package(name: &str) -> anyhow::Result<LockedPackage> {
    #[derive(Deserialize)]
    struct Metadata {
        packages: Vec<Package>,
    }
    #[derive(Deserialize)]
    struct Package {
        name: String,
        version: String,
        manifest_path: PathBuf,
    }

    let json = workspace::output(workspace::cargo("metadata").args([
        "--format-version",
        "1",
        "--filter-platform",
        TARGET,
    ]))?;
    let metadata: Metadata = serde_json::from_str(&json).context("unexpected `cargo metadata` output")?;
    let mut found = metadata.packages.into_iter().filter(|package| package.name == name);
    match (found.next(), found.next()) {
        (Some(package), None) => {
            let dir = package.manifest_path.parent().context("manifest path has no parent")?.to_owned();
            Ok(LockedPackage { version: package.version, dir })
        }
        (None, _) => bail!("`{name}` is not in Cargo.lock"),
        (Some(_), Some(_)) => bail!("Cargo.lock has several versions of `{name}`"),
    }
}

/// `adb` talking to one device.
struct Adb {
    program: PathBuf,
    serial: String,
}

impl Adb {
    fn install_fresh(&self, app: &App, apk: &Path) -> anyhow::Result<()> {
        super::ensure_removed(
            || {
                let listing = workspace::output(self.command().args(["shell", "pm", "list", "packages"]))?;
                ensure!(
                    !listing.is_empty() && listing.lines().all(|line| line.starts_with("package:")),
                    "unexpected Android package list"
                );
                Ok(listing.lines().any(|line| line.strip_prefix("package:") == Some(&app.bundle_id)))
            },
            || workspace::run(self.command().args(["uninstall", &app.bundle_id])),
        )?;
        workspace::run(self.command().arg("install").arg(apk))
    }

    /// Picks the device: `ANDROID_SERIAL` if set, else the one connected device (an
    /// emulator that is still booting counts), else [`AVD`], reusing an instance that is
    /// already starting or booting it. Returns once Android has finished booting.
    fn connect(sdk: &Path, program: PathBuf) -> anyhow::Result<Self> {
        ensure!(program.is_file(), "adb not found; install the SDK's platform-tools");
        let mut emulator = None;
        let serial = match env::var("ANDROID_SERIAL") {
            Ok(serial) => serial,
            Err(_) => {
                let devices = list_devices(&workspace::output(Command::new(&program).arg("devices"))?);
                let usable: Vec<&Device> = devices.iter().filter(|d| d.usable()).collect();
                match usable.as_slice() {
                    [device] => device.serial.clone(),
                    [] => {
                        if let Some(device) = devices.iter().find(|d| !d.usable()) {
                            bail!(
                                "{} is {}; accept the USB debugging prompt on the device, or set ANDROID_SERIAL",
                                device.serial,
                                device.state
                            );
                        }
                        let (serial, child) = start_avd(sdk, &program, &[])?;
                        emulator = child;
                        serial
                    }
                    _ => {
                        let serials: Vec<&str> = usable.iter().map(|d| d.serial.as_str()).collect();
                        bail!(
                            "several devices are connected ({}); pick one with ANDROID_SERIAL",
                            serials.join(", ")
                        )
                    }
                }
            }
        };
        let adb = Self { program, serial };
        if let Err(error) = adb.wait_for_boot(emulator.as_mut()) {
            if let Some((mut child, _)) = emulator {
                stop_child(&mut child);
            }
            return Err(error);
        }
        Ok(adb)
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(["-s", &self.serial]);
        command
    }

    /// Waits until `sys.boot_completed` is set. `emulator` is the process this run started,
    /// if any, so its early exit is reported instead of waited out.
    fn wait_for_boot(&self, mut emulator: Option<&mut (Child, PathBuf)>) -> anyhow::Result<()> {
        for second in 0..BOOT_TIMEOUT_SECS {
            if self.boot_completed() {
                return Ok(());
            }
            if second == 0 {
                eprintln!("waiting for {} to finish booting...", self.serial);
            }
            if let Some((child, log)) = emulator.as_deref_mut()
                && let Some(status) = child.try_wait()?
            {
                bail!("the emulator exited during boot ({status}); see {}", log.display());
            }
            thread::sleep(Duration::from_secs(1));
        }
        bail!("{} did not finish booting in {BOOT_TIMEOUT_SECS} s", self.serial)
    }

    /// Whether `package` still runs as process `pid`.
    fn process(&self, package: &str, pid: &str) -> Process {
        match self.pids(package) {
            Ok(pids) if pids.iter().any(|p| p == pid) => Process::Running,
            Ok(_) => Process::Gone,
            Err(why) => Process::Unreachable(why),
        }
    }

    /// The IDs of `package`'s processes, none once it has none, or what adb said when it no
    /// longer reaches the device.
    fn pids(&self, package: &str) -> Result<Vec<String>, String> {
        let output = self
            .command()
            .args(["shell", "pidof", package])
            .stderr(Stdio::null())
            .output()
            .map_err(|error| format!("adb didn't start: {error}"))?;
        let pids: Vec<String> =
            String::from_utf8_lossy(&output.stdout).split_whitespace().map(str::to_owned).collect();
        // `pidof` prints nothing and fails once the process is gone, as adb does once the
        // device is: only the device's state tells them apart.
        if pids.is_empty() {
            self.online()?;
        }
        Ok(pids)
    }

    /// Ok while adb reports the device online; otherwise what adb said.
    fn online(&self) -> Result<(), String> {
        let output =
            self.command().arg("get-state").output().map_err(|error| format!("adb didn't start: {error}"))?;
        if output.status.success() && output.stdout.trim_ascii() == b"device" {
            return Ok(());
        }
        let said =
            [&output.stdout, &output.stderr].map(|text| String::from_utf8_lossy(text).trim().to_owned());
        let said: Vec<&str> = said.iter().map(String::as_str).filter(|text| !text.is_empty()).collect();
        Err(if said.is_empty() { format!("`adb get-state` {}", output.status) } else { said.join("; ") })
    }

    /// Stops `package` and waits until it's gone: no process of it left and no activity of it in the activity
    /// manager's tasks, so a launch after it can't meet the last one's activity on its way out (M5's device
    /// rows: a launch 1.5 s after a walk's main function returned got no surface).
    fn stop(&self, package: &str) -> anyhow::Result<()> {
        workspace::output(self.command().args(["shell", "am", "force-stop", package]))?;
        let clock = Stopwatch::start();
        loop {
            let pids = self
                .pids(package)
                .map_err(|why| anyhow!("lost {} stopping {package}: {why}", self.serial))?;
            let tasks =
                workspace::output(self.command().args(["shell", "dumpsys", "activity", "activities"]))?;
            if pids.is_empty() && !holds_activity(&tasks, package) {
                return Ok(());
            }
            ensure!(
                clock.elapsed() < GONE_TIMEOUT,
                "{package} was still there {} s after `am force-stop` ({})",
                GONE_TIMEOUT.as_secs(),
                if pids.is_empty() { "an activity of it in the tasks" } else { "its process running" }
            );
            thread::sleep(GONE_POLL);
        }
    }

    fn boot_completed(&self) -> bool {
        let output =
            self.command().args(["shell", "getprop", "sys.boot_completed"]).stderr(Stdio::null()).output();
        output.is_ok_and(|output| output.status.success() && output.stdout.trim_ascii() == b"1")
    }
}

/// Whether `dumpsys activity activities` holds an activity of `package` in a task's history, such as
/// `* Hist  #0: ActivityRecord{2b7c3d1 u0 dev.sapphire.sandbox/.SandboxActivity t15 f} isExiting}`, which a
/// stopped app's activity stays on for a few seconds (5 s on the emulator, 2026-11-27). The records the
/// window manager keeps of past orientation requests (`source=ActivityRecord{…}`) name activities long gone
/// and don't count.
fn holds_activity(tasks: &str, package: &str) -> bool {
    let component = format!(" {package}/");
    tasks.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("* Hist ") && line.contains("ActivityRecord{") && line.contains(&component)
    })
}

/// One line of `adb devices`.
#[derive(Debug, PartialEq, Eq)]
struct Device {
    serial: String,
    /// `device` when ready; `offline` while an emulator boots; `unauthorized`, ...
    state: String,
}

impl Device {
    fn usable(&self) -> bool {
        self.state == "device" || (self.state == "offline" && self.serial.starts_with("emulator-"))
    }
}

fn list_devices(adb_devices: &str) -> Vec<Device> {
    adb_devices
        .lines()
        .skip(1) // "List of devices attached"
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some(Device { serial: fields.next()?.to_owned(), state: fields.next()?.to_owned() })
        })
        .collect()
}

/// Returns the serial of the emulator running [`AVD`], starting one if none is. An
/// emulator that already holds the AVD's lock but hasn't reached `adb devices` yet is
/// waited for: a second instance would fail on the lock. Also returns the process this
/// call started, with its log, if any. `extra` are arguments the emulator takes besides `run`'s.
fn start_avd(sdk: &Path, adb: &Path, extra: &[&str]) -> anyhow::Result<(String, Option<(Child, PathBuf)>)> {
    clear_dead_locks(&avd_dir()?)?;
    if avd_dir()?.join("hardware-qemu.ini.lock").exists() {
        eprintln!("an emulator for {AVD} is already starting; waiting for it");
        for _ in 0..REGISTER_TIMEOUT_SECS {
            if let Some(serial) = find_avd(adb)? {
                return Ok((serial, None));
            }
            thread::sleep(Duration::from_secs(1));
        }
        bail!(
            "{AVD} is locked ({}) but no emulator for it reached adb in {REGISTER_TIMEOUT_SECS} s; if \
             none is running, delete the lock file",
            avd_dir()?.join("hardware-qemu.ini.lock").display()
        );
    }

    let emulator = sdk.join("emulator/emulator");
    let avds = workspace::output(Command::new(&emulator).arg("-list-avds"))
        .context("the Android emulator is not installed")?;
    ensure!(
        avds.lines().any(|avd| avd.trim() == AVD),
        "no device is connected and there is no `{AVD}` emulator to boot; connect a device, or create \
         the AVD (Pixel 8, system-images;android-36;google_apis;arm64-v8a) with avdmanager"
    );

    let dir = super::bundle_dir(Platform::Android);
    fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let log_path = dir.join("emulator.log");
    let log = File::create(&log_path).with_context(|| format!("failed to create {}", log_path.display()))?;
    let mut command = Command::new(&emulator);
    // Headless, always. `host` gives the guest hardware Vulkan: gfxstream over the host's
    // Vulkan (MoltenVK on macOS). `auto` would pick the lavapipe software renderer.
    command.args(["-avd", AVD, "-no-window", "-gpu", "host", "-no-audio", "-no-boot-anim"]).args(extra);
    command.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
    // Its own process group, so Ctrl-C on the logcat stream leaves the emulator running.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    eprintln!("no device connected; booting {AVD} headless (log: {})", super::display(&log_path));
    let mut child = command.spawn().context("failed to start the emulator")?;

    let serial = register_child(&mut child, &log_path, REGISTER_TIMEOUT_SECS, || find_avd(adb))?;
    Ok((serial, Some((child, log_path))))
}

/// Deletes the [`AVD_LOCKS`] in the AVD's folder `dir` that name a process that's gone, saying so; keeps any
/// whose process runs, or whose process it can't read. Nothing else in the folder is touched.
fn clear_dead_locks(dir: &Path) -> anyhow::Result<()> {
    clear_locks(dir, emulator_runs)
}

/// [`clear_dead_locks`], with `runs` telling whether a lock's process is an emulator that runs.
fn clear_locks(dir: &Path, runs: impl Fn(u32) -> bool) -> anyhow::Result<()> {
    for name in AVD_LOCKS {
        let path = dir.join(name);
        let Ok(metadata) = fs::symlink_metadata(&path) else { continue };
        let Some(pid) = lock_pid(&path) else { continue };
        if runs(pid) {
            continue;
        }
        eprintln!("{} names process {pid}, which is no emulator now: deleting it", path.display());
        let removed = if metadata.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
        removed.with_context(|| format!("failed to delete {}", path.display()))?;
    }
    Ok(())
}

/// The process an emulator's lock at `path` names: the emulator writes its ID as a symbolic link's target,
/// in a file (as the emulator 37.2 on macOS does, with a NUL after it), or in a `pid` file in a folder, by
/// version and host, so any of the three is read, its last digits taken.
fn lock_pid(path: &Path) -> Option<u32> {
    let metadata = fs::symlink_metadata(path).ok()?;
    let text = if metadata.file_type().is_symlink() {
        fs::read_link(path).ok()?.to_string_lossy().into_owned()
    } else if metadata.is_dir() {
        fs::read_to_string(path.join("pid")).ok()?
    } else {
        fs::read_to_string(path).ok()?
    };
    // The emulator's own writes the ID and a NUL.
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    let digits = text.trim_end_matches(|c: char| c.is_ascii_digit());
    text[digits.len()..].parse().ok().filter(|&pid| pid > 0)
}

/// Whether process `pid` runs on this machine and is an emulator, by `ps`: a dead emulator's ID that another
/// process took since doesn't keep its lock. True when that can't be told, so a lock is kept.
fn emulator_runs(pid: u32) -> bool {
    let listed =
        Command::new("ps").args(["-p", &pid.to_string(), "-o", "comm="]).stderr(Stdio::null()).output();
    match listed {
        Ok(output) if !output.status.success() => false,
        Ok(output) => names_an_emulator(&String::from_utf8_lossy(&output.stdout)),
        Err(_) => true,
    }
}

/// Whether `ps`'s command name `comm` is the emulator's, by its last part: `emulator`, or the `qemu-system-…`
/// it runs. A name `ps` gave none of is taken as one, so its lock is kept.
fn names_an_emulator(comm: &str) -> bool {
    let comm = comm.trim();
    let name = comm.rsplit('/').next().unwrap_or(comm);
    name.is_empty() || name.starts_with("emulator") || name.starts_with("qemu-system")
}

/// The serial of an emulator in `adb devices`, booting or booted, that runs [`AVD`].
fn find_avd(adb: &Path) -> anyhow::Result<Option<String>> {
    let devices = list_devices(&workspace::output(Command::new(adb).arg("devices"))?);
    Ok(devices.into_iter().filter(|d| d.serial.starts_with("emulator-")).map(|d| d.serial).find(|serial| {
        // The emulator console answers before adbd does, so this works while booting.
        let name =
            Command::new(adb).args(["-s", serial, "emu", "avd", "name"]).stderr(Stdio::null()).output();
        name.is_ok_and(|output| {
            String::from_utf8_lossy(&output.stdout).lines().next().map(str::trim) == Some(AVD)
        })
    }))
}

/// Where the emulator keeps [`AVD`]: `$ANDROID_AVD_HOME`, `$ANDROID_USER_HOME/avd` or
/// `~/.android/avd`.
fn avd_dir() -> anyhow::Result<PathBuf> {
    let home = env::var_os("ANDROID_AVD_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("ANDROID_USER_HOME").map(|home| PathBuf::from(home).join("avd")))
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".android/avd")))
        .context("HOME is not set")?;
    Ok(home.join(format!("{AVD}.avd")))
}

/// Encodes launch arguments for [`ARGS_EXTRA`]: JSON keeps every argument intact (empty
/// ones and trailing backslashes included), and base64 keeps it clear of the device
/// shell's and `am`'s quoting rules.
fn encode_args(args: &[String]) -> String {
    base64(serde_json::to_string(args).expect("strings serialize").as_bytes())
}

/// Standard base64 with padding (RFC 4648 §4), as `android.util.Base64.DEFAULT` decodes it.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let bits = chunk.iter().enumerate().fold(0u32, |bits, (i, &b)| bits | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(ALPHABET[(bits >> (18 - 6 * i) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platforms::{test_app, test_game};

    /// `logcat -g`'s answer, in the units `-G` takes, from current Android's and older answers (M6 X3).
    #[test]
    fn the_log_buffers_size_reads_as_g_takes_it() {
        let current =
            "main: ring buffer is 256 KiB (253 KiB consumed), max entry is 5120 B, max payload is 4068 B";
        assert_eq!(ring_size(current).as_deref(), Some("256K"));
        let older = "main: ring buffer is 256Kb (250Kb consumed), max entry is 5120b, max payload is 4068b";
        assert_eq!(ring_size(older).as_deref(), Some("256K"));
        assert_eq!(ring_size("main: ring buffer is 16 MiB (1 MiB consumed)").as_deref(), Some("16M"));
        assert_eq!(ring_size("main: ring buffer is 65536 B (0 B consumed)").as_deref(), Some("65536"));
        assert_eq!(ring_size("logcat: unknown buffer"), None);
    }

    #[test]
    fn gradle_is_given_the_upload_keys_passwords() {
        let passwords = PASSWORD_VARS.map(|name| (name, OsString::from("a password")));
        let mut gradle = Command::new("gradlew");
        give_passwords(&mut gradle, &passwords);
        let given: Vec<_> = gradle.get_envs().collect();
        assert_eq!(given.len(), 2);
        for name in PASSWORD_VARS {
            assert!(given.contains(&(OsStr::new(name), Some(OsStr::new("a password")))), "{name}");
        }
    }

    #[test]
    fn gradle_runs_offline_unless_the_environment_says_online() {
        assert!(gradle_offline(None));
        assert!(gradle_offline(Some(OsStr::new(""))));
        assert!(gradle_offline(Some(OsStr::new("0"))));
        assert!(!gradle_offline(Some(OsStr::new("1"))));
    }

    /// The app's assets hold the cook in `content/` and the crates' notices beside it, at `assets/NOTICES.txt`
    /// in the APK and the AAB's base module (the Gradle project's assets folder), the fonts' staying in
    /// `content/` (M6 X6).
    #[test]
    fn the_notices_lie_beside_the_content_in_the_assets() {
        let gradle = include_str!("../../../platform/android/app/build.gradle.kts");
        assert!(
            gradle.contains("assets.directories += \"$gen/assets\""),
            "the generated assets are the app's"
        );
        let scratch = env::temp_dir().join(format!("xtask-android-assets-{}", std::process::id()));
        workspace::remove_dir_if_exists(&scratch).unwrap();
        let cooked = scratch.join("cooked");
        fs::create_dir_all(&cooked).unwrap();
        fs::write(cooked.join("shared.spack"), "pack").unwrap();
        fs::write(cooked.join(notices::FILE), "the fonts' licences").unwrap();
        let notices = Notices { text: "the crates' licences".into(), crates: 0, groups: 0 };

        let assets = scratch.join("gen/debug/assets");
        Assets { content: PhoneContent::Given(cooked), notices: &notices }.write_into(&assets).unwrap();
        assert_eq!(fs::read_to_string(assets.join("NOTICES.txt")).unwrap(), "the crates' licences");
        assert_eq!(fs::read_to_string(assets.join("content/NOTICES.txt")).unwrap(), "the fonts' licences");
        assert_eq!(fs::read_to_string(assets.join("content/shared.spack")).unwrap(), "pack");
        workspace::remove_dir_if_exists(&scratch).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn failed_registration_reaps_only_the_child_it_started() {
        for (attempts, success) in [(0, false), (1, false), (1, true)] {
            let mut child = Command::new("sleep").arg("30").spawn().unwrap();
            let result = register_child(&mut child, Path::new("test.log"), attempts, || {
                if success { Ok(Some("serial".into())) } else { bail!("adb failed") }
            });
            assert_eq!(result.is_ok(), success);
            let running = child.try_wait().unwrap().is_none();
            if running {
                stop_child(&mut child);
            }
            assert_eq!(running, success);
        }
    }

    #[test]
    fn simultaneous_toolchains_keep_their_own_contents() {
        let root = env::temp_dir().join(format!("xtask-ndk-{}", std::process::id()));
        let publish = |text| Ndk::publish_toolchain(&root, text).unwrap();
        let paths = thread::scope(|scope| {
            let other = scope.spawn(|| publish("include(a)"));
            let b = publish("include(b)");
            let a = publish("include(a)");
            assert_eq!(other.join().unwrap(), a);
            [a, b]
        });
        for (path, text) in paths.into_iter().zip(["include(a)", "include(b)"]) {
            assert_eq!(path.file_name().unwrap(), "android.toolchain.cmake");
            assert_eq!(fs::read_to_string(path).unwrap(), text);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn blank_sdk_and_ndk_paths_do_not_disable_discovery() {
        for path in ["", "  ", "\t"] {
            assert!(configured_path(Some(path.into())).is_none());
        }
        assert_eq!(configured_path(Some("sdk folder".into())), Some("sdk folder".into()));
    }

    #[test]
    fn picks_the_newest_ndk_numerically() {
        let names = ["9.9.1", "28.2.13676358", "29.0.14206865", "ndk-bundle", ".DS_Store", "29.0.9"];
        assert_eq!(newest_version(names), Some("29.0.14206865"));
        assert_eq!(newest_version(["ndk-bundle"]), None);
    }

    #[test]
    fn reads_the_ndk_revision() {
        let properties = "Pkg.Desc = Android NDK\nPkg.Revision = 29.0.14206865\nPkg.ReleaseName = r29\n";
        assert_eq!(ndk_revision(properties), Some("29.0.14206865"));
        assert_eq!(ndk_revision("Pkg.Desc = Android NDK\r\nPkg.Revision = 28.2.1\r\n"), Some("28.2.1"));
        assert_eq!(ndk_revision("Pkg.Desc = Android NDK\n"), None);
    }

    #[test]
    fn treats_booting_emulators_as_devices() {
        let listing = "List of devices attached\nemulator-5554\toffline\nR5CT\tunauthorized\n\
                       0A1\tdevice product:x model:Pixel_8\n0B2\toffline\n\n";
        let devices = list_devices(listing);
        let usable: Vec<&str> = devices.iter().filter(|d| d.usable()).map(|d| d.serial.as_str()).collect();
        assert_eq!(usable, ["emulator-5554", "0A1"]);
        assert_eq!(devices.len(), 4);
        assert!(list_devices("List of devices attached\n\n").is_empty());
    }

    #[test]
    fn encodes_base64() {
        let cases = [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")];
        for (input, encoded) in cases {
            assert_eq!(base64(input.as_bytes()), encoded);
        }
        assert_eq!(base64(&[0xfb, 0xff]), "+/8=");
    }

    #[test]
    fn launch_arguments_round_trip() {
        let args = ["--frames", "120", "a,b", "it's", "", r"trailing\", "ünï"].map(String::from);
        let encoded = encode_args(&args);
        assert!(encoded.chars().all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c)));
        // What the activity does: base64 → UTF-8 → JSON array of strings.
        let json = decode_base64(&encoded);
        assert_eq!(serde_json::from_slice::<Vec<String>>(&json).unwrap(), args);
    }

    fn decode_base64(text: &str) -> Vec<u8> {
        const ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let sextets: Vec<u32> =
            text.trim_end_matches('=').chars().map(|c| ALPHABET.find(c).unwrap() as u32).collect();
        sextets
            .chunks(4)
            .flat_map(|chunk| {
                let bits = chunk.iter().enumerate().fold(0, |bits, (i, s)| bits | s << (18 - 6 * i));
                (0..chunk.len() - 1).map(move |i| (bits >> (16 - 8 * i)) as u8)
            })
            .collect()
    }

    /// Feeds logcat lines to an [`AppLog`].
    fn app_log(lines: &[&str]) -> AppLog {
        let mut log = AppLog::default();
        for line in lines {
            log.observe(line);
        }
        log
    }

    #[test]
    fn a_short_launch_can_be_found_by_its_own_marker() {
        let lines = "sapphire launch=old pid=777\nsapphire launch=current pid=4242\n";
        assert_eq!(launch_pid(lines, "current"), Some("4242"));
        assert_eq!(launch_pid(lines, "other"), None);
        assert!(ACTIVITY_SOURCE.contains("sapphire.launch"));
        assert!(ACTIVITY_SOURCE.contains("sapphire launch="));
    }

    #[test]
    fn only_a_returned_main_function_passes() {
        const RUNNING: &str = "10-27 12:00:00.000  4242  4260 V SDL     : Running main function SDL_main";
        const FINISHED: &str = "10-27 12:00:09.000  4242  4260 V SDL     : Finished main function";
        const NATIVE_CRASH: &str = "10-27 12:00:05.000  4242  4260 F libc    : Fatal signal 6 (SIGABRT), code -1 (SI_QUEUE) in tid 4260";
        const JAVA_CRASH: &str = "10-27 12:00:05.000  4242  4242 E AndroidRuntime: FATAL EXCEPTION: main";
        let lost = || Some(Stop::DeviceLost("error: device offline".into()));

        let finished = app_log(&[RUNNING, FINISHED]);
        assert!(finished.main_finished);
        assert!(finished.outcome(None, "signal: 9").is_ok());
        // Whatever comes after: the main function returned.
        for stop in [Stop::ProcessGone, Stop::LogcatEnded, Stop::DeviceLost("gone".into())] {
            assert!(finished.outcome(Some(stop), "exit status: 1").is_ok());
        }

        let running = app_log(&[RUNNING]);
        assert!(!running.main_finished && running.crash.is_none());
        let error =
            |log: &AppLog, stop: Option<Stop>| log.outcome(stop, "exit status: 7").unwrap_err().to_string();
        let killed = error(&running, Some(Stop::ProcessGone));
        assert!(
            killed.contains("without returning from its main function") && killed.contains("swiped away")
        );
        assert_eq!(
            error(&running, Some(Stop::LogcatEnded)),
            "adb logcat ended (exit status: 7) while the app still ran"
        );
        assert!(
            error(&running, lost()).contains("lost the device while the app ran (error: device offline)")
        );

        let native = app_log(&[RUNNING, NATIVE_CRASH, "F DEBUG   : backtrace:"]);
        assert_eq!(native.crash.as_deref(), Some(NATIVE_CRASH));
        assert_eq!(error(&native, Some(Stop::ProcessGone)), format!("the app crashed: {NATIVE_CRASH}"));
        let java = app_log(&[RUNNING, JAVA_CRASH]);
        assert_eq!(error(&java, Some(Stop::ProcessGone)), format!("the app crashed: {JAVA_CRASH}"));
        // A lost device stays the reason, crash or not: the process may still be running.
        assert!(error(&native, lost()).starts_with("lost the device"));
    }

    #[test]
    fn the_logged_status_decides_where_the_app_logs_one() {
        const FINISHED: &str = "10-27 12:00:09.000  4242  4260 V SDL     : Finished main function";
        let returned = |status: &str| {
            format!("10-27 12:00:09.000  4242  4260 I sapphire: main returned status={status}")
        };

        let mut log = AppLog::default();
        assert!(log.observe(&returned("0")), "the status line says main returned");
        log.observe(FINISHED);
        assert_eq!(log.status, Some(0));
        assert_eq!(log.outcome(None, "signal: 9").unwrap(), "the app's main function returned status 0");

        for (status, shown) in [("1", 1), ("-1", -1), ("101", 101)] {
            let failed = app_log(&[&returned(status), FINISHED]);
            assert_eq!(failed.status, Some(shown));
            let error = failed.outcome(None, "signal: 9").unwrap_err().to_string();
            assert_eq!(error, format!("the app's main function returned status {shown}"));
            // Whatever stopped the following: main returned, and with that status.
            assert!(failed.outcome(Some(Stop::ProcessGone), "exit status: 0").is_err());
        }
        assert!(app_log(&[&returned("0")]).outcome(Some(Stop::LogcatEnded), "exit status: 0").is_ok());

        // Not a status: the line is no status line, and SDL's line still decides.
        let garbled = app_log(&[&returned("x"), FINISHED]);
        assert_eq!(garbled.status, None);
        assert!(garbled.outcome(None, "signal: 9").is_ok());
    }

    /// A stand-in for adb that plays the scenario named by its serial (`-s <scenario>`): the
    /// app's logcat, `pidof` and `get-state`. It lives in `$TMPDIR/xtask-fake-adb-<pid>/`,
    /// which dropping it removes. One exists at a time, made during a [`Turn`]: the tests
    /// that use it take turns, so none writes the script while another's adb is being spawned
    /// (a child forked then would hold the script open for writing, and running it would fail
    /// with ETXTBSY on Linux).
    #[cfg(unix)]
    struct FakeAdb {
        dir: PathBuf,
        adb: Adb,
    }

    /// A test's turn with [`FakeAdb`].
    #[cfg(unix)]
    type Turn = std::sync::MutexGuard<'static, ()>;

    #[cfg(unix)]
    impl FakeAdb {
        const SCRIPT: &str = r#"#!/bin/sh
scenario=$2
shift 2
line() { printf '10-27 12:00:00.000  4242  4260 %s\n' "$1"; }
case "$scenario" in
    absent|present|lost|retained)
        case "$1" in
            shell)
                echo package:android
                echo package:dev.sapphire.sandbox.other
                if [ "$scenario" != absent ] && [ ! -f "$0.removed" ]; then echo package:dev.sapphire.sandbox; fi ;;
            uninstall)
                if [ "$scenario" = absent ] || [ "$scenario" = lost ]; then exit 1; fi
                if [ "$scenario" = present ]; then : > "$0.removed"; fi ;;
            install) : > "$0.installed" ;;
            *) exit 2 ;;
        esac
        exit 0 ;;
esac
if [ "$scenario" = short ]; then
    case "$1 $2" in
        "shell am") for arg in "$@"; do token="$arg"; done; echo "$token" > "$0.token" ;;
        "shell pidof") exit 1 ;;
        "get-state "*) echo device ;;
        "logcat -d") echo "sapphire launch=$(cat "$0.token") pid=4242" ;;
        "logcat --pid=4242")
            line "I Sapphire: sapphire launch=$(cat "$0.token") pid=4242"
            line "I sapphire: main returned status=0" ;;
        *) exit 2 ;;
    esac
    exit 0
fi
if [ "$1" = logcat ]; then
    echo "$$" > "$0.pid"
    line 'I Sapphire: sapphire launch=previous pid=4242'
    line 'V SDL: Running main function SDL_main'
    line 'I sapphire: main returned status=0'
    line 'I sapphire: main returned status=1'
    if [ "$scenario" != unmarked ]; then line 'I Sapphire: sapphire launch=current pid=4242'; fi
fi
before_death() {
    # Force a process probe before the log line, to exercise startup/forwarding races.
    attempt=0
    while [ ! -f "$0.probed" ] && [ "$attempt" -lt 300 ]; do
        sleep 0.01
        attempt=$((attempt + 1))
    done
    if [ ! -f "$0.probed" ]; then echo 'fake adb was never probed' >&2; exit 2; fi
    line "$1"
    # Only now may pidof report the process gone: the log bytes are already in the pipe.
    : > "$0.ready"
    exec sleep 30
}
case "$1 $scenario" in
    "logcat failed") line "I sapphire: main returned status=12" ;;
    "logcat offline") echo 'error: device offline' >&2; exit 7 ;;
    "logcat finished") line 'V SDL     : Running main function SDL_main'; line 'V SDL     : Finished main function'; exec sleep 30 ;;
    "logcat killed") before_death 'I sapphire::sandbox: frame stats fps=30.0' ;;
    "logcat crashed") before_death 'F libc    : Fatal signal 6 (SIGABRT), code -1 (SI_QUEUE) in tid 4260 (SDLThread), pid 4242' ;;
    "logcat unmarked") before_death 'E AndroidRuntime: java.lang.UnsatisfiedLinkError: dlopen failed' ;;
    "logcat stopped") line 'I sapphire::sandbox: frame stats fps=30.0'; exit 0 ;;
    "logcat surfaceless") line 'V SDLActivity: onResume()'; exec sleep 30 ;;
    "shell finished"|"shell failed"|"shell stopped"|"shell surfaceless") echo 4242 ;;
    "shell killed"|"shell crashed"|"shell unmarked")
        : > "$0.probed"
        if [ -f "$0.ready" ]; then exit 1; else echo 4242; fi ;;
    "shell "*) exit 1 ;;
    "get-state offline") echo 'error: device offline' >&2; exit 1 ;;
    "get-state "*) echo device ;;
    *) echo "fake adb: unexpected $*" >&2; exit 2 ;;
esac
"#;

        /// Waits for this test's turn.
        fn turn() -> Turn {
            static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
            // A test that failed during its turn left nothing behind: its fake adb dropped.
            TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        }

        fn new(_turn: &Turn, scenario: &str) -> Self {
            use std::os::unix::fs::PermissionsExt as _;
            let dir = env::temp_dir().join(format!("xtask-fake-adb-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let program = dir.join("adb");
            fs::write(&program, Self::SCRIPT).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            Self { dir, adb: Adb { program, serial: scenario.to_owned() } }
        }
    }

    #[cfg(unix)]
    impl Drop for FakeAdb {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[cfg(unix)]
    fn follow(scenario: &str) -> anyhow::Result<()> {
        follow_within(scenario, None)
    }

    #[cfg(unix)]
    fn follow_within(scenario: &str, surface_bound: Option<Duration>) -> anyhow::Result<()> {
        let turn = FakeAdb::turn();
        let fake = FakeAdb::new(&turn, scenario);
        let result = follow_logcat_with_timing(
            &fake.adb,
            "dev.sapphire.sandbox",
            "4242",
            "current",
            LogcatTiming { process_poll: Duration::from_millis(5), drain: Duration::ZERO, surface_bound },
        );
        let dir = fake.dir.clone();
        assert!(fake.adb.program.is_file());
        if matches!(scenario, "killed" | "crashed") {
            assert!(dir.join("adb.probed").is_file(), "the process was probed before its log arrived");
            assert!(dir.join("adb.ready").is_file(), "the death marker followed the log write");
        }
        // A bound can give up before the fake's shell has run its first line, on a loaded machine,
        // and then it wrote no pid: `follow_logcat` killed and reaped it, so it's gone.
        match fs::read_to_string(dir.join("adb.pid")) {
            Ok(pid) => {
                let alive = Command::new("kill")
                    .args(["-0", pid.trim()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .expect("the Unix kill command");
                assert!(!alive.success(), "the fake logcat process outlived follow_logcat");
            }
            Err(why) => assert!(surface_bound.is_some(), "the fake logcat wrote no pid: {why}"),
        }
        drop(fake);
        // Checked within the turn, before another test makes it again.
        assert!(!dir.exists(), "the fake adb's directory outlived it");
        drop(turn);
        result
    }

    #[cfg(unix)]
    #[test]
    fn a_run_succeeds_once_main_returns() {
        follow("finished").unwrap();
        let error = follow("failed").unwrap_err().to_string();
        assert!(error.contains("status 12"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn install_waits_for_a_clean_device() {
        let turn = FakeAdb::turn();
        for scenario in ["absent", "present", "lost", "retained"] {
            let fake = FakeAdb::new(&turn, scenario);
            let success = matches!(scenario, "absent" | "present");
            assert_eq!(fake.adb.install_fresh(&test_app(), Path::new("fixture.apk")).is_ok(), success);
            assert_eq!(fake.dir.join("adb.installed").exists(), success);
        }
    }

    #[cfg(unix)]
    #[test]
    fn follows_a_short_launch_that_exited_before_pidof() {
        let turn = FakeAdb::turn();
        let fake = FakeAdb::new(&turn, "short");
        start_and_follow(&fake.adb, &test_app(), &[], Some(SURFACE_BOUND)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_run_fails_when_the_device_drops() {
        let error = follow("offline").unwrap_err().to_string();
        assert!(error.contains("device offline"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_run_fails_when_the_app_dies() {
        let error = follow("killed").unwrap_err().to_string();
        assert!(error.contains("without returning from its main function"), "{error}");
        let error = follow("crashed").unwrap_err().to_string();
        assert!(error.contains("crashed") && error.contains("Fatal signal 6"), "{error}");
    }

    /// An app that ends before its activity's `onCreate` marks nothing, so its lines are only in the error.
    #[cfg(unix)]
    #[test]
    fn a_run_that_dies_before_its_marker_shows_what_was_logged() {
        let error = follow("unmarked").unwrap_err().to_string();
        assert!(error.contains("before its activity marked this launch"), "{error}");
        assert!(error.ends_with("java.lang.UnsatisfiedLinkError: dlopen failed"), "{error}");

        let mut log = AppLog::default();
        for line in 0..UNMARKED_LINES + 5 {
            log.hold(format!("line {line}"));
        }
        let error = log.outcome(Some(Stop::NoMarker), "").unwrap_err().to_string();
        assert!(!error.contains("line 4\n") && error.contains("line 5\n"), "only the last lines: {error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_launch_with_no_surface_is_given_up_at_its_bound() {
        let error = follow_within("surfaceless", Some(Duration::from_millis(50))).unwrap_err();
        assert!(error.is::<NoSurface>(), "{error}");
        // A main function that started within its bound runs to its end.
        follow_within("finished", Some(Duration::from_secs(20))).unwrap();
    }

    #[test]
    fn a_stopped_apps_activity_is_read_from_the_tasks() {
        let tasks = "ACTIVITY MANAGER ACTIVITIES (dumpsys activity activities)\n\
                     Display #0 (activities from top to bottom):\n\
                     \x20 * Task{8d1c2e7 #15 type=standard A=10213:dev.sapphire.sandbox}\n\
                     \x20   * Hist  #0: ActivityRecord{2b7c3d1 u0 dev.sapphire.sandbox/.SandboxActivity t15 f} isExiting}\n\
                     \x20 ResumedActivity: ActivityRecord{6a0f2b4 u0 com.google.android.apps.nexuslauncher/.NexusLauncherActivity t2}";
        assert!(holds_activity(tasks, "dev.sapphire.sandbox"), "an activity on its way out is still there");
        assert!(!holds_activity(tasks, "dev.sapphire.game"));
        assert!(!holds_activity(tasks, "dev.sapphire"), "a package is matched whole");
        // Gone from the tasks, an activity stays in the window manager's orientation history.
        let gone = "Display #0 (activities from top to bottom):\n\
                    \x20   * Hist  #0: ActivityRecord{99937605 u0 com.google.android.apps.nexuslauncher/.NexusLauncherActivity t2}\n\
                    \x20       source=ActivityRecord{141010201 u0 dev.sapphire.sandbox/.SandboxActivity t47} SCREEN_ORIENTATION_USER_LANDSCAPE";
        assert!(!holds_activity(gone, "dev.sapphire.sandbox"));
    }

    #[cfg(unix)]
    #[test]
    fn only_a_lock_whose_process_is_gone_is_cleared() {
        let dir = env::temp_dir().join(format!("xtask-avd-locks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut gone = Command::new("true").spawn().unwrap();
        let gone_pid = gone.id();
        gone.wait().unwrap();
        let alive = std::process::id();

        // Each of the shapes an emulator writes, naming a process that's gone, is cleared.
        for shape in ["link", "file", "folder"] {
            let lock = dir.join(AVD_LOCKS[0]);
            match shape {
                "link" => std::os::unix::fs::symlink(gone_pid.to_string(), &lock).unwrap(),
                "file" => fs::write(&lock, format!("{gone_pid}\0")).unwrap(),
                _ => {
                    fs::create_dir(&lock).unwrap();
                    fs::write(lock.join("pid"), gone_pid.to_string()).unwrap();
                }
            }
            assert_eq!(lock_pid(&lock), Some(gone_pid), "{shape}");
            clear_dead_locks(&dir).unwrap();
            assert!(
                fs::symlink_metadata(&lock).is_err(),
                "a {shape} naming a process that's gone is cleared"
            );
        }
        // A lock whose ID another process took since, this test's own, is cleared too.
        std::os::unix::fs::symlink(alive.to_string(), dir.join(AVD_LOCKS[0])).unwrap();
        clear_dead_locks(&dir).unwrap();
        assert!(fs::symlink_metadata(dir.join(AVD_LOCKS[0])).is_err(), "a reused ID's lock is cleared");
        // A lock whose emulator runs, one naming none, and the folder's other files are kept.
        std::os::unix::fs::symlink(alive.to_string(), dir.join(AVD_LOCKS[0])).unwrap();
        fs::write(dir.join(AVD_LOCKS[1]), "").unwrap();
        fs::write(dir.join("multiinstance.lock"), gone_pid.to_string()).unwrap();
        clear_locks(&dir, |pid| pid == alive).unwrap();
        for kept in [AVD_LOCKS[0], AVD_LOCKS[1], "multiinstance.lock"] {
            assert!(fs::symlink_metadata(dir.join(kept)).is_ok(), "{kept} is kept");
        }
        assert_eq!(lock_pid(&dir.join(AVD_LOCKS[1])), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_emulators_process_names_hold_its_lock() {
        let emulators = [
            "qemu-system-aarch64",
            "/sdk/emulator/qemu/darwin-aarch64/qemu-system-aarch64\n",
            "emulator",
            "",
        ];
        for name in emulators {
            assert!(names_an_emulator(name), "{name:?}");
        }
        for name in ["/usr/libexec/sharingd", "xtask-0123abcd", "zsh"] {
            assert!(!names_an_emulator(name), "{name:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_run_fails_when_logcat_stops_under_a_running_app() {
        // Logcat's own exit status, not the kill's.
        let error = follow("stopped").unwrap_err().to_string();
        assert_eq!(error, "adb logcat ended (exit status: 0) while the app still ran");
    }

    const ACTIVITY_SOURCE: &str = include_str!("../../../platform/android/app/src/main/AppActivity.java.in");

    /// The properties xtask passes are the ones the project reads, each way round.
    #[test]
    fn gradle_project_matches_xtask() {
        let gradle = include_str!("../../../platform/android/app/build.gradle.kts");
        let manifest = include_str!("../../../platform/android/app/src/main/AndroidManifest.xml");
        assert!(gradle.contains(&format!("minSdk = {MIN_SDK} ")));
        assert!(gradle.contains(&format!("targetSdk = {TARGET_SDK}\n")));
        assert!(gradle.contains(&format!("abiFilters += \"{ABI}\"")));

        let ndk = Ndk { root: "ndk".into(), revision: "29.0.1".into() };
        let passed = gradle_properties(&test_app(), 1, &ndk, Path::new("gen"), Path::new("gradle"));
        let mut passed: Vec<String> = passed
            .iter()
            .map(|property| {
                let property = property.to_str().unwrap().strip_prefix("-Psapphire.").unwrap();
                property.split_once('=').unwrap().0.to_owned()
            })
            .collect();
        let mut read: Vec<String> = gradle
            .split("sapphire(\"")
            .skip(1)
            .map(|rest| rest.split_once('"').unwrap().0.to_owned())
            .collect();
        passed.sort_unstable();
        read.sort_unstable();
        read.dedup();
        assert_eq!(passed, read);

        // The app's identity decides all of it: nothing in the project names one app.
        assert!(gradle.contains("namespace = sapphire(\"applicationId\")"));
        assert!(gradle.contains("applicationId = sapphire(\"applicationId\")"));
        assert!(gradle.contains("manifestPlaceholders[\"activity\"] = sapphire(\"activity\")"));
        assert!(gradle.contains("layout.buildDirectory.set(file(sapphire(\"buildDir\")))"));
        assert!(manifest.contains("android:name=\"${activity}\""));
        // The name and icon are resources xtask writes ([`write_resources`]).
        assert!(manifest.contains("android:label=\"@string/app_name\""));
        assert!(manifest.contains("android:icon=\"@mipmap/ic_launcher\""));
        assert!(gradle.contains("res.directories += \"$gen/res\""));
        for file in [gradle, manifest] {
            assert!(!file.to_lowercase().contains("sandbox"), "{file}");
        }
    }

    /// Notes and runbooks type the sandbox's launch line, so its identity must not move.
    #[test]
    fn each_app_has_its_own_activity() {
        for (app, class, component, name, source) in [
            (
                test_app(),
                "SandboxActivity",
                "dev.sapphire.sandbox/.SandboxActivity",
                "dev.sapphire.sandbox.SandboxActivity",
                "dev/sapphire/sandbox/SandboxActivity.java",
            ),
            (
                test_game(),
                "GameActivity",
                "com.example.sapphire.game/.GameActivity",
                "com.example.sapphire.game.GameActivity",
                "com/example/sapphire/game/GameActivity.java",
            ),
        ] {
            let activity = activity(&app);
            assert_eq!(activity.class, class);
            assert_eq!(activity.component(), component);
            assert_eq!(activity.name(), name);
            assert_eq!(activity.source_path(), Path::new(source));
        }
    }

    #[test]
    fn the_template_fills_for_each_app() {
        for (app, package, class, library) in [
            (test_app(), "dev.sapphire.sandbox", "SandboxActivity", "sapphire_sandbox"),
            (test_game(), "com.example.sapphire.game", "GameActivity", "game_app"),
        ] {
            let java = render_activity(ACTIVITY_SOURCE, &Variant { app, captures: false }).unwrap();
            assert!(java.starts_with(&format!("package {package};\n")), "{java}");
            assert!(java.contains(&format!("public final class {class} extends SDLActivity")), "{java}");
            assert!(java.contains(&format!("new String[] {{\"{library}\"}}")), "{java}");
            assert!(java.contains(&format!("{{@code lib{library}.so}}")), "{java}");
            // `cargo xtask run -- <args>` reaches every app the same way.
            assert!(java.contains(&format!("EXTRA_ARGS = \"{ARGS_EXTRA}\"")), "{java}");
            assert!(!java.contains("$("), "{java}");
        }
        assert!(!ACTIVITY_SOURCE.to_lowercase().contains("sandbox"), "the template names no app");
    }

    #[test]
    fn an_unknown_placeholder_in_the_template_fails() {
        let game = Variant { app: test_game(), captures: false };
        let error = render_activity("package $(PACKAGE);\n$(TEAM)", &game).unwrap_err();
        assert_eq!(error.to_string(), "unknown placeholder $(TEAM) in activity template");
    }

    /// The sandbox always captures, the game only when Cargo links the crate, and then as another app.
    #[test]
    fn a_build_with_crash_capture_is_another_app_to_a_players_device() {
        let (without, with) = (
            "game_app v0.1.0 (/w)\nsapphire_playtest v0.1.0\n",
            "game_app v0.1.0\nsapphire_crash v0.1.0 (/w) (*)\n",
        );
        let game = Variant::from_tree(&test_game(), without);
        assert_eq!(game, Variant { app: test_game(), captures: false });
        let qa = Variant::from_tree(&test_game(), with);
        assert!(qa.captures);
        assert_eq!(qa.app.bundle_id, "com.example.sapphire.game.qa");
        assert_eq!(activity(&qa.app).component(), "com.example.sapphire.game.qa/.QaActivity");
        assert_ne!(qa.app.bundle_name, test_game().bundle_name, "its APK is another file");
        assert_ne!(qa.app.display_name, test_game().display_name);
        assert_eq!(Variant::from_tree(&test_app(), with), Variant { app: test_app(), captures: true });
    }

    #[test]
    fn half_a_crash_capture_fails_the_build() {
        for captures in [false, true] {
            let variant = Variant { app: test_game(), captures };
            variant.check_halves(captures, captures).unwrap();
            for (native, managed) in [(true, false), (false, true), (!captures, !captures)] {
                let error = variant.check_halves(native, managed).unwrap_err().to_string();
                assert!(error.contains("crash capture, but its library"), "{error}");
            }
        }
    }

    #[test]
    fn writes_the_activity_where_its_package_says() {
        let dir = env::temp_dir().join(format!("xtask-activity-{}", std::process::id()));
        workspace::remove_dir_if_exists(&dir).unwrap();
        let project = workspace::root().join("platform/android");
        let game = Variant { app: test_game(), captures: false };
        let qa = Variant { app: test_game().qa(), captures: true };
        for variant in [&Variant { app: test_app(), captures: true }, &game, &qa] {
            write_activity(&project, variant, &dir.join("java")).unwrap();
        }
        let read = |path: &str| fs::read_to_string(dir.join("java").join(path)).ok();
        let sandbox = read("dev/sapphire/sandbox/SandboxActivity.java").unwrap();
        let sandbox_capture = read("dev/sapphire/sandbox/CrashCapture.java").unwrap();
        let game = read("com/example/sapphire/game/GameActivity.java").unwrap();
        let game_capture = read("com/example/sapphire/game/CrashCapture.java");
        let qa = read("com/example/sapphire/game/qa/QaActivity.java").unwrap();
        let qa_capture = read("com/example/sapphire/game/qa/CrashCapture.java").unwrap();
        workspace::remove_dir_if_exists(&dir).unwrap();
        assert!(sandbox.contains("class SandboxActivity"));
        assert!(game.contains("class GameActivity"));
        for (activity, capture, package) in [
            (sandbox, sandbox_capture, "dev.sapphire.sandbox"),
            (qa, qa_capture, "com.example.sapphire.game.qa"),
        ] {
            let (call, sdl) =
                (activity.find(CAPTURE_CALL).unwrap(), activity.find("super.onCreate").unwrap());
            assert!(call < sdl, "the last run's tombstone is there before SDL starts the app");
            assert!(capture.starts_with(&format!("package {package};\n")), "{capture}");
            assert!(capture.contains(&format!("final class {CAPTURE_CLASS} {{")) && !capture.contains("$("));
            assert!(shipped::captures_in_dex(capture.as_bytes()));
        }
        // Nothing of it in the game's own activity, whose hooks stay.
        assert_eq!(game_capture, None);
        assert!(!game.contains(CAPTURE_CLASS) && !shipped::captures_in_dex(game.as_bytes()), "{game}");
        for hook in
            ["super.onCreate(savedInstanceState);", "void onTrimMemory(", "void onResume()", "void onPause()"]
        {
            assert!(game.contains(hook), "{hook}");
        }
    }

    #[test]
    fn gradle_gets_the_apps_identity() {
        let ndk = Ndk { root: "ndk".into(), revision: "29.0.1".into() };
        let properties = gradle_properties(&test_game(), 4123, &ndk, Path::new("gen"), Path::new("gradle"));
        let has = |expected: &str| properties.iter().any(|property| property == expected);
        assert!(has("-Psapphire.applicationId=com.example.sapphire.game"));
        assert!(has("-Psapphire.activity=com.example.sapphire.game.GameActivity"));
        assert!(has("-Psapphire.versionName=0.1.0"));
        assert!(has("-Psapphire.versionCode=4123"));
        assert!(has("-Psapphire.genDir=gen"));
        assert!(has("-Psapphire.buildDir=gradle"));
    }

    #[test]
    fn each_bundle_builds_in_a_directory_of_its_own() {
        let root = Path::new("target/android");
        let features = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        let sandbox = build_dir(root, &test_app(), &[]);
        let dev = build_dir(root, &test_app(), &features(&["dev"]));
        let game = build_dir(root, &test_game(), &[]);
        // CI's Android job makes these three in turn.
        assert_eq!(sandbox, Path::new("target/android/build/SapphireSandbox"));
        assert_eq!(dev, Path::new("target/android/build/SapphireSandbox-dev"));
        assert_eq!(game, root.join("build").join(&test_game().bundle_name));
        assert!(sandbox != dev && dev != game && game != sandbox);
        assert_eq!(
            build_dir(root, &test_app(), &features(&["b", "a", "b"])),
            build_dir(root, &test_app(), &features(&["a", "b"]))
        );
        assert_eq!(
            build_dir(root, &test_app(), &features(&["sapphire_sandbox/dev"])),
            Path::new("target/android/build/SapphireSandbox-sapphire_sandbox_dev"),
            "one path segment whatever a feature names"
        );
    }

    #[test]
    fn gradle_keeps_its_history_with_the_build() {
        let ndk = Ndk { root: "ndk".into(), revision: "29.0.1".into() };
        let gradle =
            Gradle { sdk: Path::new("sdk"), ndk: &ndk, build_dir: Path::new("build/SapphireSandbox-dev") };
        let flags = gradle.flags();
        let cache =
            flags.iter().position(|flag| flag == "--project-cache-dir").expect("a project cache of its own");
        assert_eq!(Path::new(&flags[cache + 1]), Path::new("build/SapphireSandbox-dev/gradle-cache"));
        assert!(flags.iter().any(|flag| flag == "--stacktrace"));
        assert_eq!(gradle.dir(), Path::new("build/SapphireSandbox-dev/gradle"));
    }

    /// Names go into resources as written, whatever they hold.
    #[test]
    fn escapes_names_for_android_resources() {
        let string = |name: &str| {
            let xml = strings_xml(name);
            let start = xml.find("\"app_name\">").unwrap() + "\"app_name\">".len();
            xml[start..xml.find("</string>").unwrap()].to_owned()
        };
        assert_eq!(string("サファイア"), "サファイア");
        assert_eq!(string("Sword & Shield <1>"), "Sword &amp; Shield &lt;1&gt;");
        assert_eq!(string("Tom's \"Game\" \\o/"), "Tom\\'s \\\"Game\\\" \\\\o/");
        assert_eq!(string("@home?"), "\\@home?");
        assert_eq!(string("?quiz"), "\\?quiz");
    }

    #[test]
    fn each_gradle_task_says_what_it_builds() {
        assert_eq!(GradleTask::BundleRelease.output(), Path::new("outputs/bundle/release/app-release.aab"));
        assert_eq!(GradleTask::AssembleDebug.output(), Path::new("outputs/apk/debug/app-debug.apk"));
        assert_eq!(GradleTask::AssembleProfile.output(), Path::new("outputs/apk/profile/app-profile.apk"));
        assert_eq!(GradleTask::AssembleProfile.args(), ["assembleProfile"]);
        // The store build runs lint and lists bundletool's classpath, and never writes the upload key's
        // passwords into the configuration cache.
        let store = GradleTask::BundleRelease.args();
        assert!(store.contains(&"--no-configuration-cache") && store.contains(&"lintRelease"));
    }

    /// The store build type is the one `package` checks, the profiling one what `bundle --release` takes
    /// launch arguments in, and lint reads its configuration.
    #[test]
    fn the_store_build_is_release_and_profiling_builds_are_profile() {
        let gradle = include_str!("../../../platform/android/app/build.gradle.kts");
        let release = gradle.split("release {").nth(1).unwrap().split("create(\"profile\")").next().unwrap();
        assert!(release.contains("isDebuggable = false"));
        assert!(release.contains("debugSymbolLevel = \"FULL\""));
        assert!(
            release.contains("signingConfigs.findByName(\"upload\") ?: signingConfigs.getByName(\"debug\")")
        );
        let profile = gradle.split("create(\"profile\")").nth(1).unwrap();
        assert!(profile.contains("isDebuggable = true"));
        assert!(profile.contains("signingConfig = signingConfigs.getByName(\"debug\")"));
        assert!(gradle.contains(&format!("providers.environmentVariable(\"{}\")", aab::UPLOAD_KEYSTORE)));
        assert!(gradle.contains("lintConfig = file(\"lint.xml\")") && gradle.contains("abortOnError = true"));
        assert!(gradle.contains("tasks.register(\"bundletoolClasspath\")"));
        assert!(gradle.contains(&format!("file(\"{BUNDLETOOL_CLASSPATH}\")")));
    }

    /// Every value of `android:configChanges`, as the compile SDK lists them, but
    /// [`NOT_HANDLED_CONFIG_CHANGE`].
    const CONFIG_CHANGES: [&str; 19] = [
        "mcc",
        "mnc",
        "locale",
        "touchscreen",
        "keyboard",
        "keyboardHidden",
        "navigation",
        "orientation",
        "screenLayout",
        "uiMode",
        "screenSize",
        "smallestScreenSize",
        "density",
        "layoutDirection",
        "colorMode",
        "grammaticalGender",
        "fontScale",
        "fontWeightAdjustment",
        "assetsPaths",
    ];
    /// Says the activity uses no Android resources at all, and overrides every other value, so
    /// it isn't one more change to handle.
    const NOT_HANDLED_CONFIG_CHANGE: &str = "resourcesUnused";

    /// SDL exits the process when its activity is recreated, so a change the manifest doesn't
    /// list ends the run, with no crash report (review PN-1).
    #[test]
    fn the_activity_handles_every_configuration_change() {
        let manifest = include_str!("../../../platform/android/app/src/main/AndroidManifest.xml");
        let (_, rest) = manifest.split_once("android:configChanges=\"").expect("the activity lists them");
        let (listed, _) = rest.split_once('"').expect("the attribute ends");
        let listed: Vec<&str> = listed.split('|').collect();
        let missing: Vec<&str> = CONFIG_CHANGES.into_iter().filter(|value| !listed.contains(value)).collect();
        assert!(
            missing.is_empty(),
            "AndroidManifest.xml's configChanges leaves out {missing:?}: a change of one recreates the \
             activity, and SDL then exits the process"
        );
        let unknown: Vec<&str> = listed.into_iter().filter(|value| !CONFIG_CHANGES.contains(value)).collect();
        assert!(unknown.is_empty(), "add {unknown:?} to this test's list of configChanges values");
    }

    /// A value a new compile SDK adds fails here until it has been considered for the manifest.
    /// Machines without that SDK platform can't tell, and pass.
    #[test]
    fn the_list_of_configuration_changes_is_the_compile_sdks() {
        let gradle = include_str!("../../../platform/android/app/build.gradle.kts");
        let compile_sdk = gradle
            .lines()
            .find_map(|line| line.trim().strip_prefix("compileSdk = "))
            .expect("build.gradle.kts sets compileSdk");
        let Ok(sdk) = sdk_dir() else { return };
        let path = sdk.join(format!("platforms/android-{compile_sdk}/data/res/values/attrs_manifest.xml"));
        let Ok(attrs) = fs::read_to_string(&path) else { return };

        let (_, rest) = attrs.split_once("<attr name=\"configChanges\">").expect("the attribute is declared");
        let (flags, _) = rest.split_once("</attr>").expect("its declaration ends");
        let mut flags: Vec<&str> = flags
            .split("<flag name=\"")
            .skip(1)
            .map(|flag| flag.split_once('"').expect("the flag's name ends").0)
            .collect();
        flags.sort_unstable();
        let mut expected = CONFIG_CHANGES.to_vec();
        expected.push(NOT_HANDLED_CONFIG_CHANGE);
        expected.sort_unstable();
        assert_eq!(
            flags,
            expected,
            "{} lists other values: consider each for AndroidManifest.xml's configChanges and this test's list",
            path.display()
        );
    }
}
