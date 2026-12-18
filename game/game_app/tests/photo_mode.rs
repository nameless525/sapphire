//! Photo mode (M6 W18) over the game's own run, on the GPU: the run's file played through the flow to the fight,
//! paused, then photo mode opened over it.
//!
//! - **Its picture supersamples the window:** drawn at twice a frame's width and height and boxed down, it
//!   matches the same frame drawn at its own size within [`SUPERSAMPLED`], a FLIP bound: a line's width and
//!   depth of field's blur are shares of the picture's height, so they read the same at either size, and what
//!   differs is the edges twice the pixels resolve.
//! - **Leaving puts the stage back:** each choice that touches the stage (the hour, the weather, the face, the
//!   look and the focus) is stepped on, and once its screen has gone the hour's clock and the weather's tool are
//!   as photo mode found them, byte for byte, and a picture of the paused frame matches the same frame of the
//!   same walk without photo mode within [`LEFT`]: no look, no focus and no hour is left on it. A face can't be
//!   told at 640 × 360: `game_combat`'s `photo_modes_face_holds_lets_go_and_ends_through_the_fight` holds the
//!   face's release instead.
//! - **It settles the eye and the flares:** its fight's clock stands, so every frame drawn in photo mode settles
//!   eye adaptation and the lens flares at once on what it shows (M6 V10b, `PostStats::settled`).
//!
//! The platform's loop must own the process's main thread, so this test supplies its own `main`
//! (`harness = false`). It needs a GPU and cooked content: `cargo xtask content`, then
//! `cargo test -p game_app --test photo_mode -- --ignored`. Run on Metal, locally and in CI's nightly
//! (`nightly-metal`), so its bounds' figures are Metal's, on Desktop-High, which it pins: an M5 stands on it, and
//! CI's paravirtual GPU would choose Desktop-Low.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use game_app::{GameApp, GameShow};
use game_flow::capture::{GameCapture, capture_with};
use game_flow::flow::FlowCommand;
use game_flow::game::GameSetup;
use game_flow::photo::{Picture, take_picture};
use game_ui::hud::OffscreenDisplay;
use game_ui::menus::PlayerSettings;
use game_ui::photo::PhotoAsk;
use sapphire_platform::{App, AppControl, AppInitError, AppMetadata, Event, Platform, RunOptions, run_with};
use sapphire_render::quality::{QualitySettings, TierId};
use sapphire_stage::Stage;
use sapphire_testkit::golden::{Image, Thresholds, compare};

/// The game's own run, from a new game to the win, from the repository's root.
const WALK: &str = "tests/replays/ward-whole-walk.sreplay";
/// The run's tick photo mode opens at: in the court's fight.
const OPENS_AT: u64 = 600;
/// The frame's size, and the picture's at one and two times it.
const SIZE: (u32, u32) = (640, 360);
/// How far a picture at twice the frame's size, boxed down, may be from one at its size: FLIP's mean, its 99th
/// percentile and its worst 16-pixel tile. Above the goldens' own gates ([`Thresholds::default`]), since the two
/// resolve every edge, outline and leaf from different samples (the one at its size is the softer); measured at
/// the mean 0.057, the p99 0.30 and the worst tile 0.29 on Metal at 640×360, and the paused frame before photo
/// mode's choices, against the picture with them, fails it at the mean 0.58.
const SUPERSAMPLED: Thresholds =
    Thresholds { mean: 0.08, percentile: 99.0, percentile_max: 0.4, tile_max: 0.38 };
/// How far the paused frame after photo mode may be from the same frame of the walk without it. Not byte for
/// byte: the renderer's history (temporal AA's, the shadows' caches) restarts at the cuts photo mode makes as it
/// opens and leaves, and its pictures drew another view in between; measured at the mean 0.013, the p99 0.084 and
/// the worst tile 0.096 on Metal with every choice stepped, within the goldens' own p99 and tile gates, where a
/// look or an hour left on fails it.
const LEFT: Thresholds = Thresholds { mean: 0.02, percentile: 99.0, percentile_max: 0.12, tile_max: 0.15 };

fn run_tick(stage: &Stage<GameShow>) -> Option<u64> {
    Some(stage.show.shown.fight.combat.as_ref()?.simulation().tick())
}

/// Where the test stands, frame after frame from the tick photo mode opens at.
#[derive(Debug, Default)]
struct Walk {
    /// Whether photo mode opens: the walk without it draws the same pictures at the same frames, to hold what
    /// photo mode leaves against.
    photo: bool,
    /// Frames since the run stood at [`OPENS_AT`].
    at: Option<u32>,
    /// The hour's clock and the weather's tool as photo mode found them, and the paused frame drawn then.
    found: Option<(String, String, Picture)>,
    stepped: bool,
    pictures: Option<(Picture, Picture)>,
    closed: bool,
    left: Option<(String, String, Picture)>,
    failed: Vec<String>,
}

fn stage_state(stage: &Stage<GameShow>) -> (String, String) {
    (format!("{:?}", stage.scene.time_of_day().clock()), format!("{:?}", stage.scene.weather_system().tool()))
}

fn picture(stage: &mut Stage<GameShow>, scale: u32, walk: &mut Walk) -> Option<Picture> {
    let taken = take_picture(stage, 1.0, SIZE, scale)
        .map_err(|error| walk.failed.push(format!("a picture: {error}")))
        .ok();
    if taken.is_some() && stage.show.shows_photo_mode() && !stage.renderer.stats().post.settled {
        walk.failed.push("the picture's readback frame didn't settle the eye and flares".to_owned());
    }
    taken
}

impl Walk {
    fn after(&mut self, stage: &mut Stage<GameShow>) {
        if self.at.is_none() && run_tick(stage).is_some_and(|tick| tick >= OPENS_AT) {
            self.at = Some(0);
        }
        let Some(at) = self.at.as_mut() else { return };
        *at += 1;
        let at = *at;
        // Photo mode's fight stands on a held clock, so each frame it draws settles eye adaptation and the lens
        // flares at once on what it shows (M6 V10b), or they would stand where photo mode found them.
        if stage.show.photo_mode().is_some() && !stage.renderer.stats().post.settled {
            self.failed.push(format!("frame {at} in photo mode didn't settle the eye and the flares"));
        }
        match at {
            // The fight paused, as the pause's key pauses it, with nothing over it.
            1 => stage.show.controls.set_paused(true),
            3 => {
                let (clock, tool) = stage_state(stage);
                if let Some(before) = picture(stage, 1, self) {
                    self.found = Some((clock, tool, before));
                }
                if self.photo {
                    stage.show.open_photo_mode();
                }
            }
            30 if self.photo => {
                if stage.show.photo_mode().is_none() {
                    self.failed.push("photo mode didn't open from the pause".into());
                }
                for ask in
                    [PhotoAsk::Hour, PhotoAsk::Weather, PhotoAsk::Expression, PhotoAsk::Look, PhotoAsk::Focus]
                {
                    stage.show.ask_photo(ask);
                }
            }
            32 => {
                let (clock, tool) = stage_state(stage);
                let found = self.found.as_ref().map(|(clock, tool, _)| (clock.clone(), tool.clone()));
                self.stepped = found.is_some_and(|found| found.0 != clock && found.1 != tool);
                for empty in [(0, SIZE.1), (SIZE.0, 0)] {
                    assert!(take_picture(stage, 1.0, empty, 1).is_err());
                }
                let one = picture(stage, 1, self);
                let two = picture(stage, 2, self);
                self.pictures = one.zip(two);
            }
            34 if self.photo => {
                stage.show.close_photo_mode();
                self.closed = !stage.show.shows_photo_mode();
            }
            70 => {
                if stage.show.photo_mode().is_some() {
                    self.failed.push("photo mode is still open after its screen's gone".into());
                }
                let (clock, tool) = stage_state(stage);
                if let Some(after) = picture(stage, 1, self) {
                    self.left = Some((clock, tool, after));
                }
            }
            _ => {}
        }
    }
}

fn image(picture: &Picture) -> Image {
    Image { width: picture.width, height: picture.height, rgba: picture.pixels.clone() }
}

/// Plays the walk to [`OPENS_AT`] and, if `photo`, photo mode over it.
fn walk(platform: &Platform, photo: bool) -> Result<Walk, AppInitError> {
    let replay = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(WALK);
    let setup = GameSetup { replay: Some(replay), ..GameSetup::default() };
    let (show, first) = GameShow::from_content(platform.content(), PlayerSettings::default(), setup)?;
    let capture = GameCapture {
        choose: Some(FlowCommand::NewGame),
        size: SIZE,
        ticks: OPENS_AT as u32 + 400,
        at_tick: None,
        // The tier its bounds were measured on, not the device's: CI's Metal runner chooses Desktop-Low.
        quality: QualitySettings { tier: Some(TierId::DesktopHigh), ..QualitySettings::default() },
        forward: false,
        draw_from: 0,
        boot: false,
        display: OffscreenDisplay::default(),
        shadow_cache: None,
        local_air: None,
        spring_wind: None,
        photo: false,
    };
    let mut walk = Walk { photo, ..Walk::default() };
    capture_with(platform.host(), show, &first, &capture, None, |stage| walk.after(stage))?;
    Ok(walk)
}

/// Does it all in `init`, and the first frame exits.
struct OutsideCaller;

impl App for OutsideCaller {
    const METADATA: AppMetadata = AppMetadata {
        name: "Game Photo Mode Test",
        organization: "Sapphire",
        identifier: "dev.sapphire.game_photo_mode_test",
        version: GameApp::METADATA.version,
    };

    fn init(platform: &mut Platform) -> Result<Self, AppInitError> {
        let walk = walk(platform, true)?;
        // The paused frame moves from frame to frame though every clock stands (temporal AA's jitter and history
        // go on), so what photo mode left is held against the same frame of the same walk without it.
        let without = self::walk(platform, false)?;
        assert!(without.failed.is_empty(), "{:?}", without.failed);
        assert!(walk.failed.is_empty(), "{:?}", walk.failed);
        assert!(
            walk.at.is_some_and(|at| at >= 70),
            "the walk reached tick {OPENS_AT} and stood 70 frames after"
        );
        assert!(walk.stepped, "the hour and the weather moved as their rows were stepped on");
        assert!(walk.closed, "its back takes its screen out");

        let (one, two) = walk.pictures.expect("the pictures were drawn");
        assert_eq!((two.width, two.height), (SIZE.0 * 2, SIZE.1 * 2));
        let boxed = two.boxed_down(2);
        let compared = compare(&image(&one), &image(&boxed), &SUPERSAMPLED).expect("the same size");
        // `SAPPHIRE_PHOTO_DUMP=<dir>` writes the three pictures and the error map there, to look at.
        if let Some(dir) = std::env::var_os("SAPPHIRE_PHOTO_DUMP").map(PathBuf::from) {
            for (name, picture) in [("one", image(&one)), ("two", image(&two)), ("boxed", image(&boxed))] {
                picture.write_png(&dir.join(format!("photo-{name}.png"))).expect("written");
            }
            compared.error_map.write_png(&dir.join("photo-error.png")).expect("written");
        }
        eprintln!(
            "photo_mode: twice the size boxed down against once: mean {:.4}, p99 {:.4}, worst tile {:.4}",
            compared.mean, compared.percentile_value, compared.worst_tile
        );
        let (clock, tool, before) = walk.found.expect("photo mode opened");
        let (left_clock, left_tool, after) = walk.left.expect("photo mode left");
        // The bound tells pictures apart: the paused frame before photo mode's choices, against them, fails it.
        let apart = compare(&image(&before), &image(&one), &SUPERSAMPLED).expect("the same size");
        eprintln!(
            "photo_mode: before its choices against after: mean {:.4}, p99 {:.4}, worst tile {:.4}",
            apart.mean, apart.percentile_value, apart.worst_tile
        );
        let (_, _, unseen) = without.left.expect("the walk without photo mode stood as long");
        let (_, _, unopened) = without.found.expect("the walk without photo mode drew the paused frame");
        let unchanged = compare(&image(&unseen), &image(&after), &LEFT).expect("the same size");
        eprintln!(
            "photo_mode: bytes apart from the walk without photo mode: {} before it opened, {} after it left; FLIP \
             after it left: mean {:.4}, p99 {:.4}, worst tile {:.4}",
            before.pixels.iter().zip(&unopened.pixels).filter(|(a, b)| a != b).count(),
            after.pixels.iter().zip(&unseen.pixels).filter(|(a, b)| a != b).count(),
            unchanged.mean,
            unchanged.percentile_value,
            unchanged.worst_tile
        );
        if let Some(dir) = std::env::var_os("SAPPHIRE_PHOTO_DUMP").map(PathBuf::from) {
            for (name, picture) in
                [("before", image(&before)), ("after", image(&after)), ("unseen", image(&unseen))]
            {
                picture.write_png(&dir.join(format!("photo-{name}.png"))).expect("written");
            }
        }
        assert!(compared.passes(&SUPERSAMPLED), "{compared:?}");
        assert!(!apart.passes(&SUPERSAMPLED), "the bound can't tell photo mode's choices apart: {apart:?}");
        assert!(two.png().is_ok_and(|png| png.len() > 1000), "a picture encodes as PNG");

        assert_eq!(left_clock, clock, "the hour's clock is put back as it was found");
        assert_eq!(left_tool, tool, "the weather's tool is put back as it was found");
        let opened =
            compare(&image(&unopened), &image(&before), &Thresholds::default()).expect("the same size");
        assert!(
            opened.passes(&Thresholds::default()),
            "the two walks draw the paused frame alike: {opened:?}"
        );
        assert!(
            unchanged.passes(&LEFT),
            "the paused frame after photo mode is the one without it: {unchanged:?}"
        );
        let looked = compare(&image(&unseen), &image(&one), &LEFT).expect("the same size");
        assert!(!looked.passes(&LEFT), "the bound can't tell a look and an hour left on: {looked:?}");
        eprintln!("photo_mode: opened, stepped, pictured at 1x and 2x, and left as found");
        Ok(Self)
    }

    fn event(&mut self, _: &mut Platform, _: &Event) -> AppControl {
        AppControl::Continue
    }

    fn iterate(&mut self, _: &mut Platform) -> AppControl {
        AppControl::Exit
    }
}

fn main() -> ExitCode {
    if !std::env::args().any(|argument| argument == "--ignored") {
        eprintln!("photo_mode: needs a GPU and cooked content; run it with --ignored");
        return ExitCode::SUCCESS;
    }
    sapphire_core::log::init(Default::default(), None).expect("initialize app test logging");
    if std::env::var_os("SAPPHIRE_CONTENT_DIR").is_none() {
        let cook = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/content/desktop");
        // SAFETY: nothing else runs yet: the platform's loop and its threads start below.
        unsafe { std::env::set_var("SAPPHIRE_CONTENT_DIR", cook) };
    }
    run_with::<OutsideCaller>(RunOptions { background: true, headless: true })
}
