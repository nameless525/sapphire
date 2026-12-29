//! What the game takes on its command line: only what a run with nobody playing needs (see the crate's docs).

use std::path::{Path, PathBuf};

use game_combat::combat::CombatOption;
use game_flow::boot::MakeShow;
use game_flow::capture::GameCapture;
use game_flow::flow::FlowCommand;
use game_flow::game::{GameSetup, Unsaved};
use game_flow::progress::progress_store;
use game_flow::show::GameShow;
use game_flow::update::PatchSetup;
use game_ui::hud::OffscreenDisplay;
use game_ui::menus::PlayerSettings;
use sapphire_platform::{AppInitError, ContentFs, DeviceClass, Platform, durable_replace};
use sapphire_render::quality::{QualitySettings, Switch};

use crate::build_info;

const CAPTURE_FLAG: &str = "--capture";

#[cfg(feature = "crash-capture")]
macro_rules! crash_usage {
    () => {
        "\n  --crash panic|fault       Crash once crash capture is installed"
    };
}
#[cfg(not(feature = "crash-capture"))]
macro_rules! crash_usage {
    () => {
        ""
    };
}

/// `--help`'s text. The crate's docs say more of each.
pub(crate) const USAGE: &str = concat!(
    "\
Usage: game_app [options]

  --help, -h                Print this and exit
  --version                 Print the version and exit
  --new-game, --continue    Go past the title at once (--open-fight is --new-game)
  --script <name>           Each run plays this script
  --save-dir <dir>          Keep the save here
  --record <dir>            Keep each run's replay here
  --replay <file>           Play this run's file in place of anyone's input
  --patch-dir <dir>         Install and stage patches here
  --capture <png>           Draw with no window, write the last frame and exit
    --size <w>x<h>          The frame's size (1280x720)
    --ticks <n>             How many steps to draw (180)
    --at-tick <n>           Draw this tick of --replay's run
    --photo                 Take photo mode's picture over the run",
    crash_usage!(),
    "

Only dev builds take these:
  --update-host <url>       Look for an update here
  --lose-device <frames>    Destroy the window's GPU device after this many frames"
);

/// How many more frames than ticks `--at-tick` may take: ten minutes of a cutscene's held steps.
const HELD_FRAMES: u32 = 10 * 60 * 60;

/// A run's arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    /// What the title's chosen at once: a new game, or a continue.
    pub choose: Option<FlowCommand>,
    pub script: Option<String>,
    /// Where the game's save is kept, in place of the platform's directory for it.
    pub save_dir: Option<PathBuf>,
    /// Where each run's replay is kept.
    pub record: Option<PathBuf>,
    /// A run's file each run plays, from its start, in place of anyone's input (M4 F2).
    pub replay: Option<PathBuf>,
    /// With `--capture` and `--replay`: the run's tick whose frame it draws.
    pub at_tick: Option<u64>,
    pub capture: Option<PathBuf>,
    /// `--photo` (with `--capture` and `--new-game`, `--continue` or `--replay`): photo mode opens over the paused
    /// fight before the last frame, as the pause's row opens it, and takes a picture into the player's pictures
    /// (M6 W18): what proves a device saves one. A capture that never took one fails.
    pub photo: bool,
    pub size: (u32, u32),
    pub ticks: u32,
    /// Where patches install and stage, in place of the platform's directory for them (M4 P4).
    pub patch_dir: Option<PathBuf>,
    /// `--update-host <url>` (dev builds): where the boot looks for an update, in place of the build's host, so
    /// a patch served on this machine reaches a desktop, the Simulator and the emulator (M4 P4).
    #[cfg(feature = "dev")]
    pub update_host: Option<String>,
    /// `--lose-device <frames>` (dev builds): the window's GPU device is destroyed once, after that many frames
    /// were presented, so the game's rebuild runs where no device is lost when asked (M4 S6), as the sandbox's
    /// `debug.lose_device` does. The boot screen's frames count, so a small count loses it mid-boot (M4 H4).
    #[cfg(feature = "dev")]
    pub lose_device: Option<u64>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            choose: None,
            script: None,
            save_dir: None,
            record: None,
            replay: None,
            at_tick: None,
            capture: None,
            photo: false,
            size: (1280, 720),
            ticks: 180,
            patch_dir: None,
            #[cfg(feature = "dev")]
            update_host: None,
            #[cfg(feature = "dev")]
            lose_device: None,
        }
    }
}

/// Split the command line once by the same rules for early launch decisions and the full parse.
/// The program name and option operands are never interpreted as switches.
pub(crate) fn arguments(args: &[String]) -> impl Iterator<Item = (&str, Option<&str>)> {
    let mut args = args.iter().skip(1).map(String::as_str);
    std::iter::from_fn(move || {
        let flag = args.next()?;
        if let Some((CAPTURE_FLAG, path)) = flag.split_once('=') {
            return Some((CAPTURE_FLAG, Some(path)));
        }
        let value = match flag {
            "--script" | "--save-dir" | "--patch-dir" | "--record" | "--replay" | "--at-tick"
            | CAPTURE_FLAG | "--size" | "--ticks" => args.next(),
            #[cfg(feature = "crash-capture")]
            sapphire_crash::CRASH_FLAG => args.next(),
            #[cfg(feature = "dev")]
            "--update-host" | "--lose-device" => args.next(),
            _ => None,
        };
        Some((flag, value))
    })
}

pub(crate) fn asks_offscreen(args: &[String]) -> bool {
    arguments(args).any(|(flag, _)| flag == CAPTURE_FLAG)
}

impl Options {
    /// `args`, the program's name first. What it doesn't know it refuses: the platform's own arguments never
    /// reach here, and a typo in an unattended run should say so.
    pub(crate) fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self::default();
        let (mut ticks, mut size) = (false, false);
        for (arg, operand) in arguments(args) {
            let value = || operand.ok_or_else(|| format!("{arg} needs a value"));
            match arg {
                // `--open-fight` is M3 S2's name for it, from before the flow.
                "--new-game" | "--open-fight" => options.choose = Some(FlowCommand::NewGame),
                "--continue" => options.choose = Some(FlowCommand::Continue),
                "--photo" => options.photo = true,
                "--script" => options.script = Some(value()?.to_owned()),
                "--save-dir" => options.save_dir = Some(PathBuf::from(value()?)),
                "--patch-dir" => options.patch_dir = Some(PathBuf::from(value()?)),
                #[cfg(feature = "dev")]
                "--update-host" => options.update_host = Some(value()?.to_owned()),
                "--record" => options.record = Some(PathBuf::from(value()?)),
                "--replay" => options.replay = Some(PathBuf::from(value()?)),
                "--at-tick" => {
                    let raw = value()?;
                    let tick = raw.parse().ok().filter(|&tick| tick > 0);
                    options.at_tick =
                        Some(tick.ok_or_else(|| format!("--at-tick expects a tick from 1, got {raw:?}"))?);
                }
                CAPTURE_FLAG => {
                    let path = value()?;
                    if path.is_empty() {
                        return Err("--capture needs a nonempty path".to_owned());
                    }
                    options.capture = Some(PathBuf::from(path));
                }
                "--size" => {
                    size = true;
                    let raw = value()?;
                    let size = raw
                        .split_once('x')
                        .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)));
                    options.size = size
                        .filter(|&(width, height)| width > 0 && height > 0)
                        .ok_or_else(|| format!("--size expects <w>x<h>, got {raw:?}"))?;
                }
                "--ticks" => {
                    ticks = true;
                    let raw = value()?;
                    options.ticks =
                        raw.parse().map_err(|_| format!("--ticks expects a count, got {raw:?}"))?;
                }
                // `startup` crashes first where the process's own arguments ask (desktop and iOS); a debuggable
                // Android build's arrive here, from the launching intent.
                #[cfg(feature = "crash-capture")]
                sapphire_crash::CRASH_FLAG => sapphire_crash::ForcedCrash::from_name(value()?)?.now(),
                #[cfg(feature = "dev")]
                "--lose-device" => {
                    let raw = value()?;
                    options.lose_device = Some(
                        raw.parse()
                            .map_err(|_| format!("--lose-device expects a count of frames, got {raw:?}"))?,
                    );
                }
                _ => return Err(format!("unknown argument {arg:?}")),
            }
        }
        if options.replay.is_some() {
            if options.script.is_some()
                || options.record.is_some()
                || options.choose == Some(FlowCommand::Continue)
            {
                return Err(
                    "--replay plays its file from its start, as recorded: drop --script, --record and \
                            --continue"
                        .to_owned(),
                );
            }
            // There's nothing to choose: the title's new game is the file's run.
            options.choose = Some(FlowCommand::NewGame);
        }
        if let Some(tick) = options.at_tick {
            if options.replay.is_none() || options.capture.is_none() {
                return Err(
                    "--at-tick draws a tick of a run's file: it needs --replay and --capture".to_owned()
                );
            }
            if ticks {
                return Err("--at-tick draws as many frames as the tick takes: drop --ticks".to_owned());
            }
            options.ticks = u32::try_from(tick)
                .ok()
                .and_then(|tick| tick.checked_add(HELD_FRAMES))
                .ok_or_else(|| format!("--at-tick {tick} is past any run's end"))?;
        }
        for (given, flag) in [(size, "--size"), (ticks, "--ticks")] {
            if given && options.capture.is_none() {
                return Err(format!("{flag} says what a capture draws: it needs --capture"));
            }
        }
        #[cfg(feature = "dev")]
        if options.lose_device.is_some() && options.capture.is_some() {
            return Err("--lose-device destroys a window's device: drop --capture".to_owned());
        }
        #[cfg(feature = "dev")]
        if options.update_host.is_some() && !options.patches() {
            return Err(
                "--update-host with --capture needs --patch-dir: a capture patches only there".to_owned()
            );
        }
        if options.photo && options.capture.is_none() {
            return Err("--photo takes a picture in a capture's photo mode: it needs --capture".to_owned());
        }
        if options.photo && options.choose.is_none() {
            // Photo mode opens over a fight, which a capture of the title never reaches.
            return Err(
                "--photo opens photo mode over the fight: it needs --new-game, --continue or --replay"
                    .to_owned(),
            );
        }
        if options.choose == Some(FlowCommand::Continue) && !options.saves() {
            // It would draw the title, as a continue with nothing to continue does, and say nothing.
            return Err("--continue with --capture continues the save in --save-dir: a capture keeps none \
                        of its own"
                .to_owned());
        }
        Ok(options)
    }

    /// Playback never touches progress. Other captures keep it only with `--save-dir`.
    fn saves(&self) -> bool {
        self.replay.is_none() && (self.capture.is_none() || self.save_dir.is_some())
    }

    /// Whether the game patches: always in a window, and in a capture only where `--patch-dir` says, so a run
    /// nobody's watching neither installs nor fetches into anybody's game.
    fn patches(&self) -> bool {
        self.capture.is_none() || self.patch_dir.is_some()
    }

    /// How this run patches (M4 P4), if it does: in `--patch-dir` or the player's directory's `patch/`, from the
    /// build's host (or `--update-host`'s, in a dev build), trusting the build's keys (and the test key, in a dev
    /// build), as the build `cargo xtask package` numbered, or 0 for one it didn't.
    pub(crate) fn patch_setup(&self, platform: &Platform) -> Option<PatchSetup> {
        if !self.patches() {
            return None;
        }
        let dir = self.patch_dir.clone().unwrap_or_else(|| platform.user_dir().join("patch"));
        let host = Some(build_info::PATCH_HOST).filter(|host| !host.is_empty()).map(str::to_owned);
        #[cfg(feature = "dev")]
        let host = self.update_host.clone().or(host);
        let mut root_keys = build_info::RELEASE_KEYS.to_vec();
        if cfg!(feature = "dev") {
            root_keys.push(sapphire_patch::TEST_KEY);
        }
        Some(PatchSetup { dir, host, root_keys, app_build: build_info::BUILD_NUMBER.unwrap_or(0) })
    }

    /// The show this run stands with `settings` on `content`, and the run it stands first: the game's flow over
    /// its runs where the content names one, with its save where `--save-dir` or the platform says, else the
    /// arena's fight alone.
    pub(crate) fn show(
        &self,
        platform: &Platform,
        content: &ContentFs,
        settings: PlayerSettings,
    ) -> Result<(GameShow, CombatOption), AppInitError> {
        (self.make_show(platform.user_dir(), settings, None))(content)
    }

    /// What makes [`Self::show`] on any content, its save in `user_dir` unless `--save-dir` says where: a boot's,
    /// which makes it again on a release it installs. After a lost device its game goes on from the last one's
    /// `unsaved` progress, if it had any.
    pub(crate) fn make_show(
        &self,
        user_dir: &Path,
        settings: PlayerSettings,
        unsaved: Option<Box<Unsaved>>,
    ) -> MakeShow {
        let dir = self.save_dir.clone().unwrap_or_else(|| user_dir.to_owned());
        let (saves, script, record, replay) =
            (self.saves(), self.script.clone(), self.record.clone(), self.replay.clone());
        Box::new(move |content| {
            if saves {
                std::fs::create_dir_all(&dir).map_err(|error| {
                    AppInitError::msg(format!("creating save directory {}: {error}", dir.display()))
                })?;
            }
            let setup = GameSetup {
                store: saves.then(|| progress_store(&dir, durable_replace)),
                script: script.clone(),
                record: record.clone(),
                replay: replay.clone(),
                unsaved: unsaved.clone(),
            };
            let made = GameShow::from_content(content, settings.clone(), setup).map(|(mut show, first)| {
                show.show_version(crate::build_version().label());
                (show, first)
            });
            // A playtest build's show offers the mark and hands each run over, however often it's made again.
            #[cfg(feature = "playtest")]
            let made = made.map(|(show, first)| (crate::playtest::asked(show), first));
            made
        })
    }

    /// What `--capture` draws: with the authored exposure (M6 V4) and no glare (M6 V15), as every capture keeps them.
    pub(crate) fn capture(&self) -> GameCapture {
        GameCapture {
            choose: self.choose,
            size: self.size,
            ticks: self.ticks,
            at_tick: self.at_tick,
            quality: QualitySettings {
                adaptation: Switch::Off,
                glare: Switch::Off,
                ..QualitySettings::default()
            },
            forward: false,
            draw_from: 0,
            boot: true,
            display: OffscreenDisplay::default(),
            shadow_cache: None,
            local_air: None,
            spring_wind: None,
            photo: self.photo,
        }
    }
}

impl Options {
    /// The same options, with every path the command line names made absolute where this device can reach it: a
    /// relative one on a phone goes under the app's cache, since its app runs from nowhere it can write, and
    /// `adb shell run-as` and `devicectl` reach the cache (M3 Z2b); on a desktop, under the directory it was
    /// started in. `--capture`'s, `--patch-dir`'s (M4 H4), `--save-dir`'s and `--record`'s are written there, and
    /// `--replay`'s is read from beside them (M4 Z3e). Each `init` places what it parsed before it reads a path,
    /// so no use of one can miss it: a relative `--save-dir` once wrote to a phone's root, and a desktop's relative
    /// `--patch-dir` installed files the content refuses to place over its own, which must be absolute.
    #[must_use]
    pub(crate) fn placed(self, platform: &Platform) -> Self {
        let device = platform.system_info().device_class;
        let base = match device {
            DeviceClass::Desktop => std::env::current_dir().unwrap_or_default(),
            _ => platform.cache_dir().to_owned(),
        };
        self.placed_under(&base)
    }

    fn placed_under(self, base: &Path) -> Self {
        let place = |path: Option<PathBuf>| path.map(|path| base.join(path));
        Self {
            save_dir: place(self.save_dir),
            record: place(self.record),
            replay: place(self.replay),
            capture: place(self.capture),
            patch_dir: place(self.patch_dir),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every path the command line names, relative, goes under a phone's cache, as nothing else there is
    /// writable, or a desktop's directory: `--save-dir` and `--record` once went to a phone's root, where nothing
    /// could be written, and a desktop's relative `--patch-dir` installed nothing it could stand on (M4 Z3e).
    /// Absolute ones stay as they're given.
    #[test]
    fn every_relative_path_is_placed_under_the_devices_directory() {
        let cache = Path::new("/data/user/0/com.example.sapphire.game/cache");
        let args = [
            "--capture",
            "shot.png",
            "--save-dir",
            "saves",
            "--record",
            "runs",
            "--patch-dir",
            "/sdcard/patch",
            "--continue",
        ];
        let phone = parse(&args).unwrap().placed_under(cache);
        assert_eq!(phone.capture, Some(cache.join("shot.png")));
        assert_eq!(phone.save_dir, Some(cache.join("saves")));
        assert_eq!(phone.record, Some(cache.join("runs")));
        assert_eq!(phone.patch_dir, Some(PathBuf::from("/sdcard/patch")));
        let replay = parse(&["--replay", "walk.sreplay"]).unwrap().placed_under(cache);
        assert_eq!(replay.replay, Some(cache.join("walk.sreplay")));
        let desktop = parse(&args).unwrap().placed_under(Path::new("/opt/games"));
        assert_eq!(desktop.capture, Some(PathBuf::from("/opt/games/shot.png")));
        assert_eq!(desktop.patch_dir, Some(PathBuf::from("/sdcard/patch")));
    }

    fn parse(args: &[&str]) -> Result<Options, String> {
        let args: Vec<String> = ["game_app"].iter().chain(args).map(ToString::to_string).collect();
        Options::parse(&args)
    }

    #[test]
    fn a_run_with_no_arguments_waits_at_the_title_for_someone_to_play() {
        let options = parse(&[]).unwrap();
        assert_eq!(options.choose, None);
        assert!(options.saves(), "a window's game keeps its save");
    }

    #[test]
    fn a_capture_says_what_it_draws_and_keeps_no_save_unless_told_where() {
        let options =
            parse(&["--capture", "a.png", "--size", "640x360", "--ticks", "9", "--new-game"]).unwrap();
        assert_eq!(options.capture, Some(PathBuf::from("a.png")));
        assert_eq!((options.size, options.ticks), ((640, 360), 9));
        assert_eq!(
            options.capture(),
            GameCapture {
                choose: Some(FlowCommand::NewGame),
                size: (640, 360),
                ticks: 9,
                at_tick: None,
                quality: QualitySettings {
                    adaptation: Switch::Off,
                    glare: Switch::Off,
                    ..QualitySettings::default()
                },
                forward: false,
                draw_from: 0,
                boot: true,
                display: OffscreenDisplay::default(),
                shadow_cache: None,
                local_air: None,
                spring_wind: None,
                photo: false,
            }
        );
        assert!(!options.saves());
        assert!(!options.patches(), "a capture patches nothing unless told where");
        assert_eq!(parse(&["--capture=a.png"]), parse(&["--capture", "a.png"]));
        assert_eq!(parse(&["--capture=a=b.png"]).unwrap().capture, Some(PathBuf::from("a=b.png")));
        assert!(parse(&["--capture="]).is_err());
        assert!(parse(&["--capture"]).is_err());
        let options =
            parse(&["--capture", "a.png", "--save-dir", "saves", "--continue", "--record", "runs"]).unwrap();
        assert!(options.saves());
        assert!(!options.patches());
        assert_eq!(options.choose, Some(FlowCommand::Continue));
        assert_eq!(options.record, Some(PathBuf::from("runs")));
        let options = parse(&["--capture", "a.png", "--patch-dir", "patches"]).unwrap();
        assert_eq!(options.patch_dir, Some(PathBuf::from("patches")));
        assert!(options.patches());
        assert!(parse(&[]).unwrap().patches(), "a window's game patches");
        assert_eq!(parse(&["--open-fight"]).unwrap().choose, Some(FlowCommand::NewGame));
    }

    #[test]
    fn playback_never_attaches_the_players_save() {
        for args in [
            &["--replay", "a.sreplay"][..],
            &["--replay", "a.sreplay", "--save-dir", "saves"],
            &["--replay", "a.sreplay", "--capture", "a.png"],
            &["--replay", "a.sreplay", "--capture", "a.png", "--save-dir", "saves"],
        ] {
            assert!(!parse(args).unwrap().saves(), "{args:?}");
        }
    }

    #[test]
    fn a_replay_plays_a_runs_file_and_can_draw_one_of_its_ticks() {
        let options = parse(&["--replay", "runs/1/ward-run-1.sreplay"]).unwrap();
        assert_eq!(options.replay, Some(PathBuf::from("runs/1/ward-run-1.sreplay")));
        assert_eq!(options.choose, Some(FlowCommand::NewGame), "past the title, to the file's run");
        let options =
            parse(&["--replay", "a.sreplay", "--at-tick", "1634", "--capture", "mark-1.png"]).unwrap();
        let capture = options.capture();
        assert_eq!(capture.at_tick, Some(1634));
        assert_eq!(capture.ticks, 1634 + HELD_FRAMES);
        for refused in [
            &["--replay", "a.sreplay", "--script", "fight-back"][..],
            &["--replay", "a.sreplay", "--record", "runs"],
            &["--replay", "a.sreplay", "--continue"],
            &["--at-tick", "5", "--capture", "a.png"],
            &["--replay", "a.sreplay", "--at-tick", "5"],
            &["--replay", "a.sreplay", "--at-tick", "5", "--capture", "a.png", "--ticks", "9"],
            &["--replay", "a.sreplay", "--at-tick", "0", "--capture", "a.png"],
            &["--replay", "a.sreplay", "--at-tick", "soon", "--capture", "a.png"],
        ] {
            assert!(parse(refused).is_err(), "{refused:?}");
        }
    }

    /// Photo mode's picture in a capture (M6 W18), and only there, past the title to a fight.
    #[test]
    fn a_capture_can_take_photo_modes_picture() {
        let options = parse(&["--capture", "a.png", "--new-game", "--photo"]).unwrap();
        assert!(options.photo && options.capture().photo);
        assert!(!parse(&["--capture", "a.png"]).unwrap().capture().photo);
        assert!(parse(&["--photo"]).unwrap_err().contains("needs --capture"));
        let title = parse(&["--capture", "a.png", "--photo"]).unwrap_err();
        assert!(title.contains("needs --new-game, --continue or --replay"), "{title}");
        // A run's file starts its own new game, so it reaches the fight too.
        assert!(parse(&["--capture", "a.png", "--replay", "a.sreplay", "--photo"]).unwrap().photo);
    }

    #[test]
    fn what_it_cant_read_it_says() {
        assert!(parse(&["--stage"]).is_err());
        assert!(parse(&["--size", "640"]).is_err());
        assert!(parse(&["--size", "0x10"]).is_err());
        assert!(parse(&["--ticks", "many"]).is_err());
        assert!(
            parse(&["--size", "640x360"]).unwrap_err().contains("--capture"),
            "a window's size is its own"
        );
        assert!(parse(&["--ticks", "9"]).unwrap_err().contains("--capture"));
        assert!(parse(&["--script"]).is_err());
        assert!(parse(&["--save-dir"]).is_err());
        assert!(parse(&["--patch-dir"]).is_err());
        let refused = parse(&["--capture", "a.png", "--continue"]).expect_err("nothing to continue");
        assert!(refused.contains("--save-dir"), "{refused}");
        assert!(parse(&["--continue"]).is_ok(), "a window's game keeps its save");
    }

    /// A kind that isn't one is refused, rather than crashing some other way.
    #[cfg(feature = "crash-capture")]
    #[test]
    fn a_build_with_crash_capture_crashes_only_as_it_knows_how() {
        let refused = parse(&["--crash", "soon"]).expect_err("no such crash");
        assert!(refused.contains("panic, fault"), "{refused}");
        assert!(parse(&["--crash"]).unwrap_err().contains("needs a value"));
        assert!(USAGE.contains("\n  --crash panic|fault "), "{USAGE}");
    }

    #[cfg(not(feature = "crash-capture"))]
    #[test]
    fn a_build_without_crash_capture_has_no_such_option() {
        for args in [&["--crash", "panic"][..], &["--crash", "fault"], &["--crash"]] {
            assert_eq!(parse(args).unwrap_err(), "unknown argument \"--crash\"");
        }
        assert!(!USAGE.contains("--crash"), "{USAGE}");
    }

    #[cfg(feature = "dev")]
    #[test]
    fn a_dev_build_looks_for_updates_where_told() {
        let options = parse(&["--update-host", "http://127.0.0.1:8475/"]).unwrap();
        assert_eq!(options.update_host.as_deref(), Some("http://127.0.0.1:8475/"));
        assert!(parse(&["--update-host"]).is_err());
        let capture = ["--capture", "a.png", "--update-host", "http://127.0.0.1:8475/"];
        assert!(parse(&capture).unwrap_err().contains("--patch-dir"), "a capture that doesn't patch");
        assert!(parse(&[&capture[..], &["--patch-dir", "patches"]].concat()).is_ok());
    }

    #[cfg(not(feature = "dev"))]
    #[test]
    fn only_a_dev_build_looks_elsewhere_for_updates() {
        assert!(parse(&["--update-host", "http://127.0.0.1:8475/"]).is_err());
    }

    #[cfg(feature = "dev")]
    #[test]
    fn a_dev_build_loses_its_device_when_told_to() {
        assert_eq!(parse(&["--lose-device", "120"]).unwrap().lose_device, Some(120));
        assert_eq!(parse(&[]).unwrap().lose_device, None);
        assert!(parse(&["--lose-device", "soon"]).is_err());
        assert!(parse(&["--lose-device", "9", "--capture", "a.png"]).unwrap_err().contains("--capture"));
    }
}
