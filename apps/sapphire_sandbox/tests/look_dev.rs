//! The look-dev stage's one path (M6 T15a): `sapphire_sandbox --look-dev hero --day <file> --capture` draws, at
//! every tier, for a complete day and for a partial one (a cave's, which `--day` lays over the look-dev day),
//! what `sapphire_stage::lookdev::capture` draws of the typed stand of the same description, to the
//! pixel, as two look-dev captures of one day agree (most often exactly; now and then by a code or two in a few
//! pixels, the renderer's own run-to-run difference, which the editor's `how_far_two_look_dev_captures_agree`
//! measures at each tier and its `assert_look_runs_agree` bounds: four codes, 24 pixels). The sandbox
//! builds that description from its flags and applies the rest where the stand leaves them, so this holds that its
//! flags don't change what a plain look-dev capture is; the editor's `viewport_stage` holds its look pane, after a
//! live edit, to the same typed capture. Together they hold that the pane draws a sandbox capture. The effects
//! pane's `--effect` (M6 T14) and the weather pane's `--weather-state` and five-share `--weather` (M6 Y8) are
//! held the same way.
//!
//! It draws, so it needs a GPU and cooked content and is `#[ignore]`d: `cargo xtask content`, then
//! `cargo test -p sapphire_sandbox --test look_dev --locked -- --ignored`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use sapphire_platform::Host;
use sapphire_render::quality::TierId;
use sapphire_stage::headless_gpu;
use sapphire_stage::lookdev::{self, LookDevDesc, Shot};
use sapphire_stage::scene::TownLook;
use sapphire_world::tod::TodTimeline;

/// The captures' size, and how many frames each draws.
const SIZE: (u32, u32) = (480, 270);
const FRAMES: u32 = 16;
/// Between the afternoon's key and the golden hour's, so the edited key shows in the blend.
const HOUR: f32 = 17.5;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(Path::parent).expect("apps/<app>").to_owned()
}

/// A PNG's pixels, as tightly packed RGBA8 rows.
fn read_png(path: &Path) -> Vec<u8> {
    let file = fs::File::open(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut reader = png::Decoder::new(std::io::BufReader::new(file)).read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut pixels).expect("its pixels");
    assert_eq!((info.width, info.height, info.color_type), (SIZE.0, SIZE.1, png::ColorType::Rgba));
    pixels.truncate(info.buffer_size());
    pixels
}

#[test]
#[ignore = "needs a GPU and a cook"]
#[allow(clippy::print_stdout, reason = "the counts are for a person reading --nocapture")]
fn a_look_dev_capture_of_a_day_draws_the_typed_stands_capture_at_every_tier() {
    let workspace = workspace();
    let cook = workspace.join("target").join("content").join("desktop");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("look_dev");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("a folder");
    // The look-dev day with its golden hour's exposure raised, as an edit saved from the editor leaves it.
    let shipped = fs::read_to_string(workspace.join("content/lookdev/lookdev_day.ron")).expect("the day");
    assert_eq!(shipped.matches("exposure: -0.05,").count(), 1, "the golden hour's exposure");
    let text = shipped.replace("exposure: -0.05,", "exposure: 0.6,");
    let day = dir.join("edited_day.ron");
    fs::write(&day, &text).expect("a day");
    let look = TownLook { day: TodTimeline::from_ron(&text).expect("a day"), ..TownLook::default() };
    // A partial day, a biome's: `--day` lays it over the look-dev day, as the look pane does.
    let cave = workspace.join("content/looks/biomes/cave_day.ron");
    let partial = TodTimeline::from_ron(&fs::read_to_string(&cave).expect("the cave")).expect("a day");
    assert!(!partial.is_complete(), "a partial day");
    let cave_look = TownLook { over: Some(partial), ..TownLook::default() };
    let host = Host::with_content_at(&cook);
    let gpu = Arc::new(headless_gpu().expect("a GPU"));
    let mut apart = Vec::new();
    for ((name, day, look), tier) in [("edited", &day, &look), ("cave", &cave, &cave_look)]
        .into_iter()
        .flat_map(|case| TierId::ALL.map(|tier| (case, tier)))
    {
        let png = dir.join(format!("{name}_{}.png", tier.key()));
        let output = Command::new(env!("CARGO_BIN_EXE_sapphire_sandbox"))
            .current_dir(&workspace)
            .args(["--look-dev", "hero", "--tier", tier.key(), "--time-of-day", &HOUR.to_string()])
            .arg("--day")
            .arg(day)
            .arg("--capture")
            .arg(&png)
            .args(["--capture-ticks", "0", "--capture-frames", &FRAMES.to_string()])
            .args(["--size", &format!("{}x{}", SIZE.0, SIZE.1)])
            .env("SAPPHIRE_CONTENT_DIR", &cook)
            .env_remove("RUST_LOG")
            .output()
            .expect("the sandbox runs");
        assert!(output.status.success(), "{}: {}", tier.name(), String::from_utf8_lossy(&output.stderr));
        let sandbox = read_png(&png);
        let desc = LookDevDesc::new(
            &host,
            &gpu,
            (Shot::Hero, tier, HOUR),
            look.clone(),
            game_combat::playable::KIND,
        );
        let mut stage = lookdev::stand(&host, Arc::clone(&gpu), desc).expect("the typed stand");
        assert_eq!(stage.quality.active().id, tier);
        let typed = lookdev::capture(&mut stage, SIZE, FRAMES).expect("its capture");
        let pipelines = stage.renderer.stats().pipelines;
        assert_eq!(
            (pipelines.first_use_builds, pipelines.frame_thread_builds, pipelines.frame_waits),
            (0, 0, 0),
            "{}: {}",
            tier.name(),
            stage.renderer.first_use_report()
        );
        let (mut most, mut differ) = (0_u8, 0_usize);
        for (a, b) in sandbox.as_chunks::<4>().0.iter().zip(typed.as_chunks::<4>().0) {
            let by = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
            most = most.max(by);
            differ += usize::from(by > 0);
        }
        println!("{name} {}: {differ} of {} pixels differ, by at most {most}", tier.name(), SIZE.0 * SIZE.1);
        apart.push((name, tier, most, differ));
    }
    // As two look-dev captures of one day agree: by a code or two in at most a few pixels.
    assert!(apart.iter().all(|(_, _, most, differ)| *most <= 4 && *differ <= 24), "{apart:?}");
}

/// `sapphire_sandbox --look-dev hero --effect <name>@<seconds> --effect-library <file> --capture` (M6 T14) draws, at
/// every tier, what the typed stand with that effect at that time draws ([`LookDevDesc::effect`]), as two look-dev
/// captures agree: the capture the editor's effects pane is held to, of a library edited as the pane saves one.
#[test]
#[ignore = "needs a GPU and a cook"]
#[allow(clippy::print_stdout, reason = "the counts are for a person reading --nocapture")]
fn a_look_dev_capture_of_an_effect_draws_the_typed_stands_capture_at_every_tier() {
    use sapphire_stage::vfx::{EffectAt, EffectPlace};
    use sapphire_vfx::EffectLibrary;
    let workspace = workspace();
    let cook = workspace.join("target").join("content").join("desktop");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("look_dev_effect");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("a folder");
    // The shipped library with its first flash's size key moved, as a drag in the effects pane saves it.
    let shipped =
        fs::read_to_string(workspace.join("crates/sapphire_vfx/default_effects.ron")).expect("the library");
    let (was, now) =
        ("size: [(0.0, 0.04), (0.2, 0.24), (1.0, 0.07)]", "size: [(0.0, 0.04), (0.4, 0.4), (1.0, 0.07)]");
    assert_eq!(shipped.matches(was).count(), 1, "hit_spark's flash");
    let text = shipped.replace(was, now);
    let file = dir.join("edited.effects.ron");
    fs::write(&file, &text).expect("a library");
    let library = Arc::new(EffectLibrary::from_ron(&text).expect("a library"));
    // 0.05 s is 3 ticks of the fixed step, with the flash still up.
    let ticks = 3;
    let host = Host::with_content_at(&cook);
    let gpu = Arc::new(headless_gpu().expect("a GPU"));
    let mut apart = Vec::new();
    for tier in TierId::ALL {
        let png = dir.join(format!("effect_{}.png", tier.key()));
        let output = Command::new(env!("CARGO_BIN_EXE_sapphire_sandbox"))
            .current_dir(&workspace)
            .args(["--look-dev", "hero", "--tier", tier.key(), "--time-of-day", "13"])
            .args(["--effect", "hit_spark@0.05", "--effect-library"])
            .arg(&file)
            .arg("--capture")
            .arg(&png)
            .args(["--capture-ticks", "0", "--capture-frames", &FRAMES.to_string()])
            .args(["--size", &format!("{}x{}", SIZE.0, SIZE.1)])
            .env("SAPPHIRE_CONTENT_DIR", &cook)
            .env_remove("RUST_LOG")
            .output()
            .expect("the sandbox runs");
        assert!(output.status.success(), "{}: {}", tier.name(), String::from_utf8_lossy(&output.stderr));
        let sandbox = read_png(&png);
        let typed = |effect: Option<EffectAt>| {
            let mut desc = LookDevDesc::new(
                &host,
                &gpu,
                (Shot::Hero, tier, 13.0),
                TownLook::default(),
                game_combat::playable::KIND,
            );
            desc.effect = effect;
            let mut stage = lookdev::stand(&host, Arc::clone(&gpu), desc).expect("the typed stand");
            assert_eq!(stage.quality.active().id, tier);
            let pixels = lookdev::capture(&mut stage, SIZE, FRAMES).expect("its capture");
            let built = stage.renderer.stats().pipelines;
            assert_eq!(
                (built.first_use_builds, built.frame_thread_builds, built.frame_waits),
                (0, 0, 0),
                "{}: {}",
                tier.name(),
                stage.renderer.first_use_report()
            );
            pixels
        };
        let effect = EffectAt {
            library: Arc::clone(&library),
            effect: "hit_spark".to_owned(),
            place: EffectPlace::Ground,
            ticks,
        };
        let with = typed(Some(effect.clone()));
        let apart_of = |one: &[u8], other: &[u8]| {
            let (mut most, mut differ) = (0_u8, 0_usize);
            for (a, b) in one.as_chunks::<4>().0.iter().zip(other.as_chunks::<4>().0) {
                let by = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
                most = most.max(by);
                differ += usize::from(by > 0);
            }
            (most, differ)
        };
        let (most, differ) = apart_of(&sandbox, &with);
        // The effect shows, or agreeing proves nothing of it.
        let (_, shows) = apart_of(&with, &typed(None));
        println!("{}: {differ} pixels differ, by at most {most}; the effect covers {shows}", tier.name());
        // By more than the 24 pixels two captures may differ in.
        assert!(shows > 24, "{}: the effect draws", tier.name());
        // And the edit: a sandbox that drew the shipped library, not `--effect-library`'s, would agree only if the
        // edit didn't show, which this rules out.
        if tier == TierId::DesktopHigh {
            let library = Arc::new(EffectLibrary::from_ron(&shipped).expect("the shipped library"));
            let (_, edit_shows) = apart_of(&with, &typed(Some(EffectAt { library, ..effect })));
            println!("the edit moves {edit_shows} pixels of the shipped library's capture");
            assert!(edit_shows > 24, "the edit draws: {edit_shows}");
        }
        apart.push((tier, most, differ));
    }
    assert!(apart.iter().all(|(_, most, differ)| *most <= 4 && *differ <= 24), "{apart:?}");
}

/// `sapphire_sandbox --look-dev hero --time-of-day <h> --weather-state <blend> --weather <shares> [--day <look>]
/// --capture` (M6 Y8) draws, at Desktop-High and Mobile-Low, what the typed stand with that weather
/// ([`TownLook::weather`]) and that look over the town draws, as two look-dev captures agree: the typed stand the
/// editor's weather pane is held to at each point of its own walk (`viewport_stage`), which links the two as T15a's
/// look pane is linked. These points are written here, in the spelling the pane prints, not taken from the pane's
/// walk. The points: a state settled, a change halfway between two (the presets' rain into storm), a region's snow,
/// and the rain under an atmosphere volume's look (the cave biome's). Each one's weather shows: the typed capture
/// differs from the day's with no weather.
#[test]
#[ignore = "needs a GPU and a cook"]
#[allow(clippy::print_stdout, reason = "the counts are for a person reading --nocapture")]
fn a_look_dev_capture_of_the_weather_draws_the_typed_stands_capture() {
    use sapphire_look::Weather;
    use sapphire_stage::scene::TownWeather;
    use sapphire_world::tod::weather::WeatherBlend;
    use sapphire_world::weather::default_weather;
    let workspace = workspace();
    let cook = workspace.join("target").join("content").join("desktop");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("look_dev_weather");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("a folder");
    let states = default_weather();
    let index = |name: &str| {
        states.states().iter().position(|state| state.name == name).unwrap_or_else(|| panic!("no {name}"))
    };
    let (rain, storm, snow) = (index("rain"), index("storm"), index("snow"));
    let wet = Weather { wetness: 0.8, puddles: 0.5, ..Weather::DRY };
    let snowy = Weather { snow: 0.7, ice: 0.2, ..Weather::DRY };
    let cave = workspace.join("content/looks/biomes/cave_day.ron");
    let partial = TodTimeline::from_ron(&fs::read_to_string(&cave).expect("the cave")).expect("a day");
    let points = [
        ("rain", "rain", WeatherBlend::settled(rain), wet, None),
        (
            "into_storm",
            "rain:storm@0.5",
            WeatherBlend { from: Some(rain), to: storm, weight: 0.5 },
            wet,
            None,
        ),
        ("snow", "snow", WeatherBlend::settled(snow), snowy, None),
        ("cave", "rain", WeatherBlend::settled(rain), wet, Some(&cave)),
    ];
    let host = Host::with_content_at(&cook);
    let gpu = Arc::new(headless_gpu().expect("a GPU"));
    let typed = |tier: TierId, look: TownLook| {
        let desc = LookDevDesc::new(&host, &gpu, (Shot::Hero, tier, 13.0), look, game_combat::playable::KIND);
        let mut stage = lookdev::stand(&host, Arc::clone(&gpu), desc).expect("the typed stand");
        assert_eq!(stage.quality.active().id, tier);
        let pixels = lookdev::capture(&mut stage, SIZE, FRAMES).expect("its capture");
        let built = stage.renderer.stats().pipelines;
        assert_eq!(
            (built.first_use_builds, built.frame_thread_builds, built.frame_waits),
            (0, 0, 0),
            "{}: {}",
            tier.name(),
            stage.renderer.first_use_report()
        );
        pixels
    };
    let apart_of = |one: &[u8], other: &[u8]| {
        let (mut most, mut differ) = (0_u8, 0_usize);
        for (a, b) in one.as_chunks::<4>().0.iter().zip(other.as_chunks::<4>().0) {
            let by = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
            most = most.max(by);
            differ += usize::from(by > 0);
        }
        (most, differ)
    };
    let mut apart = Vec::new();
    for tier in [TierId::DesktopHigh, TierId::MobileLow] {
        for (name, state, blend, shares, over) in &points {
            let png = dir.join(format!("{name}_{}.png", tier.key()));
            let spelled = [shares.wetness, shares.puddles, shares.snow, shares.sand, shares.ice]
                .map(|share| share.to_string());
            let mut sandbox = Command::new(env!("CARGO_BIN_EXE_sapphire_sandbox"));
            sandbox
                .current_dir(&workspace)
                .args(["--look-dev", "hero", "--tier", tier.key(), "--time-of-day", "13"])
                .args(["--weather-state", state, "--weather", &spelled.join(",")]);
            if let Some(over) = over {
                sandbox.arg("--day").arg(over);
            }
            let output = sandbox
                .arg("--capture")
                .arg(&png)
                .args(["--capture-ticks", "0", "--capture-frames", &FRAMES.to_string()])
                .args(["--size", &format!("{}x{}", SIZE.0, SIZE.1)])
                .env("SAPPHIRE_CONTENT_DIR", &cook)
                .env_remove("RUST_LOG")
                .output()
                .expect("the sandbox runs");
            assert!(
                output.status.success(),
                "{name} {}: {}",
                tier.name(),
                String::from_utf8_lossy(&output.stderr)
            );
            let over = over.map(|_| partial.clone());
            let weather = TownWeather { states: Arc::clone(&states), blend: *blend, shares: *shares };
            let look = TownLook { over: over.clone(), weather: Some(weather), ..TownLook::default() };
            let with = typed(tier, look);
            let (most, differ) = apart_of(&read_png(&png), &with);
            // The weather shows, or agreeing proves nothing of it: by more than the 24 pixels two captures may
            // differ in.
            let (_, shows) = apart_of(&with, &typed(tier, TownLook { over, ..TownLook::default() }));
            println!(
                "{name} {}: {differ} pixels differ, by at most {most}; the weather moves {shows}",
                tier.name()
            );
            assert!(shows > 24, "{name} {}: the weather draws", tier.name());
            apart.push((*name, tier, most, differ));
        }
    }
    assert!(apart.iter().all(|(_, _, most, differ)| *most <= 4 && *differ <= 24), "{apart:?}");
}
