//! The game: its flow from the title through its runs, with the game's menus (M3 S2, U7, G1).
//!
//! Everything it draws is `sapphire_stage`'s and everything it plays `game_flow`'s, `game_combat`'s and
//! `game_ui`'s: what stands on the stage is `game_flow`'s [`GameShow`], which the sandbox's `--game` stands
//! too. This app owns the window's frame (`app.rs`), its flags (`options.rs`) and what mobile links. It loads
//! [player settings](game_ui::menus::PlayerSettings) with [`game_flow::kept::Kept::load_settings`].
//! Scene-building flags belong to the sandbox, which stays the bench and the goldens' host.
//!
//! The flow is the one the content names (`content/game.documents.ron`'s `flow`); content that names none
//! plays the arena's fight alone, as before G1. The save is in the platform's directory for the player's
//! files.
//!
//! # Controls
//!
//! A menu that's up has every press (`game_ui::menus`, `sapphire_controls`' `MenuControls`): the title's new
//! game starts a run from the scenario's start, its continue from where the save says, and Back or `Esc`
//! leaves. The pause goes back to the title, under the wipe. In a run, it's combat's bindings
//! (`sapphire_controls`' `combat_bindings.ron`), the HUD's touch zones and its pause button; what pauses
//! opens the pause's screen.
//!
//! # Arguments
//!
//! - `--help` or `-h`: prints these in short and exits, as `--version` does.
//! - `--version`: prints `Sapphire <version>`, the workspace's version, with the build number after it in a
//!   packaged build (`Sapphire <version> (1234)`), and exits before any platform, window or GPU work. The title
//!   shows the same build as `v<version> (1234)` in its corner ([`build_version`]).
//!
//! For runs nobody's playing:
//! - `--new-game` or `--continue`: past the title at once, as its row would. `--open-fight` is `--new-game`.
//! - `--script <name>`: each run plays this script, not whoever's there, and logs how it's going.
//! - `--save-dir <dir>`: the save's kept here. A capture needs this to save. Playback ignores it.
//! - `--record <dir>`: each run's replay is kept here, `<scenario>-<n>.sreplay`.
//! - `--capture <png>`, with `--size <w>x<h>` and `--ticks <n>`: draws that many steps with no window, writes
//!   the last frame and exits. With `--photo` (and `--new-game`, `--continue` or `--replay`), photo mode opens over
//!   the paused fight before the last frame and takes a picture, saved where the player's pictures go (M6 W18,
//!   `sapphire_platform::pictures_dir`): what shows a simulator or an emulator saves one. A capture that took
//!   none fails.
//! - `--replay <file>`: each run plays this run's file from its start, past the title, in place of anyone's
//!   input (M4 F2): a playtest's run watched again. With `--capture`, `--at-tick <n>` draws the frame of the
//!   run's tick `n` in place of `--ticks`: what a playtest's report gives for each mark.
//! - `--patch-dir <dir>`: patches install and stage here, not in the player's directory's `patch/`. A capture
//!   patches only where this says.
//! - `--update-host <url>` (dev builds): the boot looks for an update here, `http://127.0.0.1:<port>/` from
//!   `cargo xtask patch serve`, in place of the build's host (`platform/patch.toml`, empty until the
//!   maintainer names one).
//! - `--lose-device <frames>` (dev builds): destroys the GPU device once, after that many frames presented, so
//!   the rebuild below runs where nothing loses a device when asked. The boot screen's frames count, so a count
//!   smaller than the boot's frames loses it mid-boot.
//! - `--crash panic|fault` (every build, the store's too): crashes as soon as crash capture is installed, so
//!   `cargo xtask symbolicate` can show the crash read back (M4 C2). On Android, where a store build takes no
//!   launch arguments, `adb shell setprop debug.sapphire.crash panic|fault` asks instead.
//!
//! # Leaving the foreground, and a lost device (M4 S6)
//!
//! A trip to the background pauses a run someone's playing, writes the save, the settings and a kept run's
//! file, and suspends the audio; the return lands on the pause's screen, the "tap to continue" (`app.rs`). A
//! lost device takes the stage: the game boots again on a new device, under the boot screen (M4 H2), and goes
//! back where its save has it, paused if someone was playing (`game_flow`'s `Boot` and `Reload`; a test stands
//! it at once with [`stand_game`]).
//!
//! # Quality tiers (M4 T3)
//!
//! The settings' graphics page chooses the tier (automatic or held), the frame cap, dynamic resolution (on from
//! the start on a phone) and the battery saver. Each frame the platform's heat goes to the tier's thermal ladder; a tier the ladder or the
//! player wants is built off the frame and changed to at the title, a pause or a wipe ([`tiers`]). A Steam Deck
//! starts on Desktop-Low, fullscreen at its panel's 1280 × 800.
//!
//! # Patches (M4 P4)
//!
//! The first boot checks the build's host before anything else, downloads and installs a newer release under
//! its boot screen's bar, and stands the game on it; nothing it can't do stops the game, which then starts on
//! what it has (`game_flow::update`). A build trusts the keys `platform/patch.toml` lists, and a dev build
//! the test key too (`sapphire_patch::TEST_KEY`).
//!
//! # A playtest build (M4 F1)
//!
//! Built with `playtest` (`cargo xtask playtest`), the game keeps each session beside the save, under
//! `sessions/`: every run as a replay with the checksums it reached, a second of frame times and heat a row,
//! the settings and the build, and the marks the player sets from the pause's row that only this build shows
//! (`playtest.rs`, `sapphire_playtest`'s docs for the format). A store build is built without it, and so has
//! neither the session's code nor the mark.
//!
//! # What it doesn't do yet
//!
//! A lost device costs what was played since the save.

mod app;
mod offscreen;
mod options;
#[cfg(feature = "playtest")]
mod playtest;
pub mod tiers;
mod voice;

/// What this build of the game is, compiled in by the build script: the bundle ID from
/// `platform/identity.toml`, and the build number and ID `cargo xtask package` gave it. The patch manifest
/// reads [`BUILD_NUMBER`](build_info::BUILD_NUMBER) as the build this binary is.
pub mod build_info {
    include!(concat!(env!("OUT_DIR"), "/build_info.rs"));
}

use game_combat::combat::CombatOption;
use game_combat::fight::{StandPlan, fight_stage};
use game_ui::version::{BuildVersion, is_version_flag};
use sapphire_core::alloc::EngineAllocator;
use sapphire_crash::{CrashConfig, CrashGuard};
use sapphire_platform::{App, AppInitError, Host};
use sapphire_rhi::{GpuContext, wgpu};
use sapphire_stage::{AppStartup, Content, Stage, StageDesc};

pub use app::GameApp;
pub use game_flow::show::GameShow;
pub use offscreen::OffscreenGame;

/// mimalloc, counted so the R6 check can see allocations.
#[global_allocator]
static GLOBAL: EngineAllocator = sapphire_core::alloc::engine_allocator();

/// Log target for the game's app.
pub(crate) const LOG_TARGET: &str = "game::app";

/// Crash capture for the whole process: installed by [`startup`], released by [`shutdown`].
static PROCESS: AppStartup<CrashGuard> = AppStartup::new();

/// Process setup that runs before SDL starts, in the order `sapphire_crash` requires: logging, crash
/// capture, a crash if one's asked for (`--crash`, or Android's `debug.sapphire.crash`), then the job system
/// (spec §5.2). Called from `main` on desktop and iOS (after
/// `sapphire_crash::run_monitor_if_requested`), and from `SDL_main` on Android, where it must not panic. Only
/// the first call does anything.
pub fn startup() {
    PROCESS.start(install_crash_capture, || {
        #[cfg(target_os = "android")]
        let request = sapphire_crash::ForcedCrash::requested();
        #[cfg(not(target_os = "android"))]
        let request = options::crash_requested(&process_args());
        match request {
            Ok(Some(crash)) => crash.now(),
            Ok(None) => {}
            Err(error) => tracing::warn!(target: LOG_TARGET, %error, "no crash forced"),
        }
        // Each worker in its kind's class, the compute workers in Android's hint session (M6 J3). The frame
        // thread (the process's main thread, which records the frame: there is no render thread of its own) takes
        // no class here: the OS starts an app the player opened with its main thread at user-interactive on macOS
        // and iOS, and Android's answer is the hint session. Only a bench, run from a background shell, sets its
        // own.
        sapphire_jobs::init_with_starts(sapphire_jobs::JobConfig::default(), sapphire_stage::worker_starts());
        tracing::info!(target: LOG_TARGET, classes = %sapphire_platform::worker_classes(), "job system ready");
    });
}

/// The game's `show` stood on a stage on `gpu`, drawing into `format` targets, at its title with `first` the
/// run behind it, in one go: what a test does with no window. The window boots it over frames instead, under
/// the boot screen (`game_flow::boot`, M4 H2), at startup and again on a new device after one's lost (M4 S6). Fails if the device is lost while it stands, rather than hand back a stage of
/// dead objects.
pub fn stand_game(
    host: &Host,
    gpu: GpuContext,
    format: wgpu::TextureFormat,
    mut show: GameShow,
    first: &CombatOption,
) -> Result<Stage<GameShow>, AppInitError> {
    let quality = tiers::starting_quality(&show, host.system_info().device_class);
    let mut desc = fight_stage(StageDesc::new(host, &gpu, format, quality));
    let mut content = Content::new(host, desc.character, desc.sky)?;
    let combat = show.shown.fight.prepare_stock_combat(first, &mut content)?;
    desc.first_zone = Some(StandPlan::of_combat(&combat).map_err(AppInitError::msg)?.zone_stem().to_owned());
    let mut stage = Stage::new_with_content(gpu, desc, content)?.with_show(show);
    let Stage { show, scene, content, renderer, gpu, quality, .. } = &mut stage;
    show.stand(combat, scene, content, renderer, gpu, quality.active().id)?;
    // Uploads to a lost device do nothing, so what stood on it holds dead objects.
    if stage.gpu.is_lost() {
        return Err(AppInitError::msg("the GPU device was lost while the game stood"));
    }
    Ok(stage)
}

/// What this build is (0.1.0): the workspace's version, and the number `cargo xtask package` gave it, if it
/// made this build. The title's label and `--version`'s line both say it.
#[must_use]
pub fn build_version() -> BuildVersion<'static> {
    BuildVersion { version: env!("CARGO_PKG_VERSION"), build: build_info::BUILD_NUMBER }
}

/// `--version`'s line, if the process's arguments ask for it: `main` prints it and exits before anything
/// starts.
pub fn version_requested() -> Option<String> {
    version_asked(&process_args())
}

/// `--help`'s text, if the process's arguments ask for it, which `main` prints as it does `--version`'s line.
pub fn help_requested() -> Option<&'static str> {
    help_asked(&process_args())
}

/// [`help_requested`] for `args`, the program's name first.
fn help_asked(args: &[String]) -> Option<&'static str> {
    options::arguments(args).any(|(flag, _)| matches!(flag, "--help" | "-h")).then_some(options::USAGE)
}

fn process_args() -> Vec<String> {
    std::env::args_os().map(|arg| arg.to_string_lossy().into_owned()).collect()
}

/// [`version_requested`] for `args`, the program's name first.
fn version_asked(args: &[String]) -> Option<String> {
    options::arguments(args)
        .any(|(flag, _)| is_version_flag(flag))
        .then(|| build_version().line(GameApp::METADATA.name))
}

/// Whether the arguments ask for [`OffscreenGame`] in the background, not the window.
pub fn offscreen_requested() -> bool {
    asks_offscreen(&process_args())
}

/// Whether `args`, program name first, ask for [`OffscreenGame`]. Android supplies them through `SDL_main`.
pub fn asks_offscreen(args: &[String]) -> bool {
    options::asks_offscreen(args)
}

/// Releases process-wide resources once the platform loop has returned (desktop). iOS never returns from
/// `run`, and Android keeps the process alive, so neither calls it.
pub fn shutdown() {
    PROCESS.shutdown();
}

/// Installs crash capture into the app's cache directory, which is never backed up. Failure leaves the app
/// running without it.
fn install_crash_capture() -> Option<CrashGuard> {
    let metadata = GameApp::METADATA;
    let dir = match sapphire_platform::cache_dir(&metadata) {
        Ok(dir) => dir.join("crashes"),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "no cache directory; crash capture off");
            return None;
        }
    };
    match sapphire_crash::install(CrashConfig::new(metadata.name, build_info::BUILD_ID, dir)) {
        Ok(guard) => Some(guard),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "crash capture unavailable");
            None
        }
    }
}

sapphire_platform::export_android_main!(
    GameApp,
    init = startup,
    offscreen = OffscreenGame,
    when = asks_offscreen
);

#[cfg(test)]
mod tests {
    use super::{asks_offscreen, build_info, build_version, help_asked, version_asked};

    /// Android's entry picks the app by this: a capture runs offscreen and ends, and anything else is
    /// the window's.
    #[test]
    fn an_intent_asking_for_a_capture_runs_offscreen() {
        let args = |list: &[&str]| list.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>();
        assert!(asks_offscreen(&args(&["game", "--open-fight", "--capture", "fight.png", "--ticks", "600"])));
        assert!(asks_offscreen(&args(&["game", "--capture=title.png"])));
        assert!(!asks_offscreen(&args(&["game", "--open-fight", "--script", "fight-back"])));
        assert!(!asks_offscreen(&[]));
        let paths = args(&["--capture", "--save-dir", "--version", "--record", "--capture"]);
        assert!(!asks_offscreen(&paths));
        assert_eq!(version_asked(&paths), None);
        assert_eq!(help_asked(&args(&["game", "--record", "--help"])), None);
        let parsed = super::options::Options::parse(&paths).unwrap();
        assert_eq!(parsed.record, Some("--capture".into()));
        assert_eq!(parsed.save_dir, Some("--version".into()));
        #[cfg(not(target_os = "android"))]
        assert!(
            super::options::crash_requested(&args(&["game", "--record", "--crash", "panic"]))
                .unwrap()
                .is_none()
        );
    }

    /// `--version` says the game's name and this build's version, and its number only where `cargo xtask
    /// package` made it; the title's label says the same build.
    #[test]
    fn version_says_the_game_and_its_build() {
        let args = |list: &[&str]| list.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>();
        let version = env!("CARGO_PKG_VERSION");
        let line = version_asked(&args(&["game_app", "--version"])).expect("asked");
        let label = build_version().label();
        match build_info::BUILD_NUMBER {
            None => {
                assert_eq!(line, format!("Sapphire {version}"));
                assert_eq!(label, format!("v{version}"));
            }
            Some(number) => {
                assert_eq!(line, format!("Sapphire {version} ({number})"));
                assert_eq!(label, format!("v{version} ({number})"));
            }
        }
        assert_eq!(version_asked(&args(&["game_app", "--capture", "a.png"])), None);
        assert_eq!(version_asked(&args(&["--version"])), None, "the program's name isn't an argument");
    }

    /// `--help` answers rather than failing as an argument nobody knows, and names every option the parser takes.
    #[test]
    fn help_names_every_option() {
        let args = |list: &[&str]| list.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>();
        let help = help_asked(&args(&["game_app", "--new-game", "-h"])).expect("asked");
        assert_eq!(help_asked(&args(&["game_app", "--help"])), Some(help));
        assert_eq!(help_asked(&args(&["game_app"])), None);
        let source = include_str!("options.rs");
        let parser = &source[source.find("fn parse(").unwrap()..source.find("Ok(options)").unwrap()];
        let arms = parser.lines().filter(|line| line.contains("=>") && line.trim_start().starts_with("\"--"));
        let mut named = 0;
        for flag in arms.flat_map(|line| line.split('"').filter(|part| part.starts_with("--"))) {
            assert!(help.contains(flag), "{flag} isn't in --help");
            named += 1;
        }
        assert!(named >= 13, "{named} options found in the parser");
    }
}
