//! Light shafts from a low sun (M5 L13, `post`'s `shafts` module): off draws nothing and builds nothing; only open
//! sky casts, so a wall between a pixel and the sun leaves it dark while the sky beside it is lit, and neither a
//! glowing lantern nor a bright wall casts; the open sky's ramp steps no more than a code value; a still camera
//! draws the same bytes twice; the shafts fade continuously as the sun leaves the frame and are gone behind the
//! camera; with the sun set they stream from the moon on a tier with moon shafts (M6 V10) and nowhere else, in her
//! glow's hue and never brighter than it, through a broken deck on the three tiers with shafts (M6 V16b); the
//! sun lands on the same pixel at any render scale; bloom's intensity neither scales nor cuts them; and
//! their three pipelines build with the renderer, so the frame a key first asks for them builds nothing. Run with
//! `cargo test -p sapphire_render --test gpu shafts:: -- --ignored --test-threads=1 --nocapture`.
//!
//! The scenes are `vfx`'s: linear values as they are, the camera at the origin looking down -Z over 90° of the
//! frame's height, a dark sky. 4× MSAA with Mobile-High's ambient occlusion, capsules alone since M6 F3, so the
//! shafts are the scene prepass's one reader and run it on their frames, and a single frame shows them completely;
//! and the desktops' temporal AA where a test says.

use glam::{Mat4, Quat, Vec3};
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::{
    BloomParams, LightShafts, Msaa, RenderSettings, ShadowSettings, SkyDisc, SkyGradient, StormDeck, StormSky,
};

use super::vfx::{Frame, Harness, passthrough};

const SIZE: (u32, u32) = (256, 256);
/// The sky, dark, so the shafts show.
const SKY: f32 = 0.04;
/// Soft and long, so the open sky's ramp is gentle at this size.
const SHAFTS: LightShafts = LightShafts { strength: 0.3, tint: Vec3::new(1.0, 0.8, 0.6), length: 1.0 };

/// A faint moon with a glow, which her shafts are held to (M6 V16b: [`SHAFTS`] asks more): bright enough to show
/// them, dim enough that nothing at her middle clips, where their gain would flatten.
const MOON: SkyDisc =
    SkyDisc { color: Vec3::ONE, intensity: 0.05, glow: Vec3::new(0.12, 0.15, 0.25), glow_radius: 0.3 };

/// 4× MSAA, five bloom levels and Mobile-High's ambient occlusion (capsules alone), with shafts or not.
fn settings(shafts: bool) -> RenderSettings {
    let mobile_high = TierTable::shipped().get(TierId::MobileHigh).render_settings();
    RenderSettings {
        msaa: Msaa::X4,
        bloom_levels: 5,
        ambient_occlusion: mobile_high.ambient_occlusion,
        shafts,
        ..RenderSettings::default()
    }
}

/// The sun `yaw` degrees right of the view's axis and `pitch` above the horizon.
fn sun(yaw: f32, pitch: f32) -> Vec3 {
    let (yaw, pitch) = (yaw.to_radians(), pitch.to_radians());
    Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), -yaw.cos() * pitch.cos())
}

/// One frame with the sun `toward`, shafts as `shafts` asks, and bloom at `intensity` with a threshold nothing in
/// these scenes reaches, so bloom itself adds nothing.
fn frame(harness: &mut Harness, toward: Vec3, shafts: LightShafts, intensity: f32) -> Frame {
    harness.render(|packet| {
        let sky = Vec3::splat(SKY);
        packet.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
        packet.celestial.sun.direction = -toward;
        packet.post = sapphire_render::PostParams {
            bloom: BloomParams { intensity, threshold: 8.0, knee: 0.0, ..BloomParams::default() },
            shafts,
            ..passthrough()
        };
    })
}

fn harness(shafts: bool) -> Harness {
    Harness::sized(settings(shafts), SIZE)
}

/// A wall `half` metres either side of `centre` (x, y) at depth `z`, glowing `emission`.
fn add_block(harness: &mut Harness, centre: (f32, f32), half: (f32, f32), z: f32, emission: f32) {
    let transform = Mat4::from_scale_rotation_translation(
        Vec3::new(half.0, half.1, 1.0),
        Quat::IDENTITY,
        Vec3::new(centre.0, centre.1, -z),
    );
    harness.add_surface(transform, Vec3::splat(emission));
}

fn code(frame: &Frame, (x, y): (u32, u32)) -> i32 {
    i32::from(frame.pixels[(y * frame.width + x) as usize][0])
}

/// The largest difference in code values between two frames.
fn largest_difference(a: &Frame, b: &Frame) -> i32 {
    a.pixels
        .iter()
        .zip(&b.pixels)
        .map(|(a, b)| {
            (0..3).map(|channel| (i32::from(a[channel]) - i32::from(b[channel])).abs()).max().unwrap_or(0)
        })
        .max()
        .unwrap_or(0)
}

/// The pixel `with` brightens most over `without` in linear light, by its largest channel; the first in reading
/// order on a tie. Linear, so a glow under the gain (the moon's, M6 V16b) doesn't shrink it as code values would.
fn brightest_gain(with: &Frame, without: &Frame) -> (u32, u32) {
    let mut best = ((0, 0), f32::MIN);
    for y in 0..SIZE.1 {
        for x in 0..SIZE.0 {
            let gain = (with.linear((x, y)) - without.linear((x, y))).max_element();
            if gain > best.1 {
                best = ((x, y), gain);
            }
        }
    }
    best.0
}

/// The pixel the sun's direction projects into.
fn pixel_of(toward: Vec3) -> (u32, u32) {
    let camera = super::vfx::camera_for(SIZE);
    let clip = (camera.proj * camera.view) * toward.extend(0.0);
    let ndc = clip.truncate() / clip.w;
    (((ndc.x + 1.0) * 0.5 * SIZE.0 as f32) as u32, ((1.0 - ndc.y) * 0.5 * SIZE.1 as f32) as u32)
}

/// Off is nothing: a tier with shafts and a key asking for none, or a key asking on a tier without them, draws the
/// tier without's bytes, records no pass of theirs and builds none of their pipelines without them; a tier with
/// them builds their three with the renderer, so the frame a key first asks builds nothing.
#[test]
#[ignore = "needs a GPU"]
fn off_draws_nothing_and_their_pipelines_build_with_the_renderer() {
    let toward = sun(0.0, 20.0);
    for (path, temporal) in [("MSAA, the prepass theirs alone", false), ("temporal AA", true)] {
        let with = |shafts| RenderSettings {
            temporal,
            msaa: if temporal { Msaa::Off } else { Msaa::X4 },
            ..settings(shafts)
        };
        let mut base = Harness::sized(with(false), SIZE);
        let mut asked_without = Harness::sized(with(false), SIZE);
        let mut tier_with = Harness::sized(with(true), SIZE);
        let mut expected = frame(&mut base, toward, LightShafts::NONE, 0.2);
        let mut without = frame(&mut asked_without, toward, SHAFTS, 0.2);
        let mut none = frame(&mut tier_with, toward, LightShafts::NONE, 0.2);
        for _ in 0..3 {
            expected = frame(&mut base, toward, LightShafts::NONE, 0.2);
            without = frame(&mut asked_without, toward, SHAFTS, 0.2);
            none = frame(&mut tier_with, toward, LightShafts::NONE, 0.2);
        }
        assert!(without.pixels == expected.pixels, "{path}: a tier without them draws none");
        assert!(none.pixels == expected.pixels, "{path}: a key asking none draws none");
        let (base_stats, with_stats) = (base.renderer.stats(), tier_with.renderer.stats());
        assert!(!asked_without.renderer.stats().post.shafts && !with_stats.post.shafts, "{path}");
        assert_eq!(base_stats.passes, with_stats.passes, "{path}: no pass of theirs");
        assert_eq!(asked_without.renderer.stats().post.pipelines, base_stats.post.pipelines, "{path}");
        assert_eq!(
            with_stats.post.pipelines,
            base_stats.post.pipelines + 3,
            "{path}: their three, at the start"
        );
        // The key's strength rises from zero: drawn, nothing built on the frame.
        let builds = with_stats.pipelines.frame_thread_builds;
        let lit = frame(&mut tier_with, toward, SHAFTS, 0.2);
        let stats = tier_with.renderer.stats();
        assert!(stats.post.shafts, "{path}: drawn");
        assert_eq!(stats.post.first_use_builds, 0, "{path}: nothing built on the frame");
        assert_eq!(stats.pipelines.frame_thread_builds, builds, "{path}");
        assert_eq!(
            stats.passes.post.draws,
            base_stats.passes.post.draws + 2,
            "{path}: the mask and the march"
        );
        assert!(largest_difference(&lit, &expected) > 10, "{path}: they show");
    }
}

/// Behind the camera, or set, the sun casts nothing: no pass, and the bytes of a frame without.
#[test]
#[ignore = "needs a GPU"]
fn a_sun_behind_the_camera_or_set_records_nothing() {
    let mut shafted = harness(true);
    let mut plain = harness(true);
    for toward in [sun(180.0, 20.0), sun(0.0, -5.0)] {
        let expected = frame(&mut plain, toward, LightShafts::NONE, 0.2);
        let drawn = frame(&mut shafted, toward, SHAFTS, 0.2);
        assert!(!shafted.renderer.stats().post.shafts, "{toward}");
        assert!(drawn.pixels == expected.pixels, "{toward}");
    }
}

/// With the sun set and the moon up (M6 V10), a tier with moon shafts streams them from the moon, as the sun's would
/// from the same place: brightest where the moon is, as the sun's are where it is put in the moon's place. One
/// without draws none: the bytes of a frame without shafts.
#[test]
#[ignore = "needs a GPU"]
fn the_moon_streams_shafts_where_the_tier_has_them() {
    let moon = sun(10.0, 15.0);
    let lit_by = |harness: &mut Harness, (toward_sun, toward_moon): (Vec3, Vec3), shafts: LightShafts| {
        harness.render(|packet| {
            let sky = Vec3::splat(SKY);
            packet.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
            packet.celestial.sun.direction = -toward_sun;
            packet.celestial.moon.direction = -toward_moon;
            // A drawn disc, faint: the sky streams moon shafts only from a moon it draws, and with a glow, which
            // they never outshine (M6 V16b).
            packet.sky_layers.moon = MOON;
            packet.post = sapphire_render::PostParams {
                bloom: BloomParams { intensity: 0.2, threshold: 8.0, knee: 0.0, ..BloomParams::default() },
                shafts,
                ..passthrough()
            };
        })
    };
    let night = |harness: &mut Harness, shafts: LightShafts| lit_by(harness, (sun(0.0, -20.0), moon), shafts);
    let mut moonlit = Harness::sized(RenderSettings { moon_shafts: true, ..settings(true) }, SIZE);
    let mut sunlit = harness(true);
    let mut plain = harness(true);
    let expected = night(&mut plain, LightShafts::NONE);
    let without = night(&mut sunlit, SHAFTS);
    let stats = sunlit.renderer.stats().post;
    assert!(!stats.shafts && !stats.moon_shafts, "no moon shafts on the tier: {stats:?}");
    assert!(without.pixels == expected.pixels, "and the frame without them");
    let with = night(&mut moonlit, SHAFTS);
    let stats = moonlit.renderer.stats().post;
    assert!(stats.shafts && stats.moon_shafts, "from the moon: {stats:?}");
    assert!(largest_difference(&with, &expected) > 0, "and they show");
    // Where they stream from: the pixel they brighten most is at the moon's place, as the sun's is when it stands
    // there (the moon set below, so it can't be theirs).
    let moon_peak = brightest_gain(&with, &expected);
    // A moon the sky doesn't draw streams nothing: a dark disc, the bytes of a frame without shafts.
    let dark = moonlit.render(|packet| {
        let sky = Vec3::splat(SKY);
        packet.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
        packet.celestial.sun.direction = -sun(0.0, -20.0);
        packet.celestial.moon.direction = -moon;
        packet.post = sapphire_render::PostParams {
            bloom: BloomParams { intensity: 0.2, threshold: 8.0, knee: 0.0, ..BloomParams::default() },
            shafts: SHAFTS,
            ..passthrough()
        };
    });
    assert!(!moonlit.renderer.stats().post.shafts, "no shafts from a dark moon");
    let dark_plain = plain.render(|packet| {
        let sky = Vec3::splat(SKY);
        packet.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
        packet.celestial.sun.direction = -sun(0.0, -20.0);
        packet.celestial.moon.direction = -moon;
        packet.post = sapphire_render::PostParams {
            bloom: BloomParams { intensity: 0.2, threshold: 8.0, knee: 0.0, ..BloomParams::default() },
            ..passthrough()
        };
    });
    assert!(dark.pixels == dark_plain.pixels, "and the frame without them");
    let put = (moon, sun(0.0, -20.0));
    let sun_there = lit_by(&mut moonlit, put, SHAFTS);
    let sun_there_plain = lit_by(&mut plain, put, LightShafts::NONE);
    assert!(!moonlit.renderer.stats().post.moon_shafts, "the sun's, standing at the moon's place");
    let sun_peak = brightest_gain(&sun_there, &sun_there_plain);
    let (x, y) = pixel_of(moon);
    let near = |(px, py): (u32, u32), (qx, qy): (u32, u32), within: u32| {
        px.abs_diff(qx).max(py.abs_diff(qy)) <= within
    };
    assert!(near(moon_peak, (x, y), 12), "brightest at the moon's place {:?}: {moon_peak:?}", (x, y));
    assert!(near(moon_peak, sun_peak, 6), "as the sun's from there: {moon_peak:?} and {sun_peak:?}");
    // By day the sun is their source again, moon up or not.
    frame(&mut moonlit, sun(0.0, 15.0), SHAFTS, 0.2);
    let stats = moonlit.renderer.stats().post;
    assert!(stats.shafts && !stats.moon_shafts, "the sun's by day: {stats:?}");
}

/// A wall between a pixel and the sun leaves it as it was, while open sky beside the wall is lit; and neither a
/// glowing lantern nor a bright wall in front of the dark sky casts anything.
#[test]
#[ignore = "needs a GPU"]
fn only_open_sky_casts() {
    // The wall covers the frame's right half, the sun behind it.
    let toward = sun(30.0, 15.0);
    let (sun_x, sun_y) = pixel_of(toward);
    assert!(sun_x > SIZE.0 * 5 / 8, "the sun behind the wall");
    let mut shafted = harness(true);
    let mut plain = harness(true);
    for harness in [&mut shafted, &mut plain] {
        add_block(harness, (10.0, 0.0), (10.0, 20.0), 5.0, 0.1);
    }
    let lit = frame(&mut shafted, toward, SHAFTS, 0.2);
    let base = frame(&mut plain, toward, LightShafts::NONE, 0.2);
    // On the wall, a mask texel or more in from its edge, every line to the sun stays on it: exactly nothing.
    for y in (0..SIZE.1).step_by(4) {
        for x in (SIZE.0 / 2 + 12..SIZE.0).step_by(4) {
            assert_eq!(code(&lit, (x, y)), code(&base, (x, y)), "on the wall at ({x}, {y})");
        }
    }
    // The open sky beside it, on the sun's row: lit.
    let beside = (SIZE.0 / 2 - 24, sun_y);
    assert!(
        code(&lit, beside) > code(&base, beside) + 8,
        "{} against {}",
        code(&lit, beside),
        code(&base, beside)
    );

    // A bright wall covering the frame and a lantern glowing far brighter in front of it, the sun behind both.
    let toward = sun(0.0, 15.0);
    let mut shafted = harness(true);
    let mut plain = harness(true);
    for harness in [&mut shafted, &mut plain] {
        add_block(harness, (0.0, 0.0), (40.0, 40.0), 6.0, 0.9);
        add_block(harness, (0.0, 1.0), (0.3, 0.3), 3.0, 6.0);
    }
    let lit = frame(&mut shafted, toward, SHAFTS, 0.2);
    let base = frame(&mut plain, toward, LightShafts::NONE, 0.2);
    assert!(shafted.renderer.stats().post.shafts, "drawn, over no sky");
    assert!(lit.pixels == base.pixels, "neither the wall nor the lantern casts");
}

/// Over open sky the shafts' ramp steps at most a code value between neighbours along a line from the sun, and a
/// still camera draws the same bytes frame after frame.
#[test]
#[ignore = "needs a GPU"]
fn the_open_sky_ramp_is_smooth_and_holds_still() {
    let toward = sun(0.0, 20.0);
    let (sun_x, sun_y) = pixel_of(toward);
    let mut harness = harness(true);
    let first = frame(&mut harness, toward, SHAFTS, 0.2);
    let second = frame(&mut harness, toward, SHAFTS, 0.2);
    assert!(first.pixels == second.pixels, "a still camera draws the same bytes");
    for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (1, 1)] {
        let (mut x, mut y) = (sun_x as i32, sun_y as i32);
        let mut last = code(&first, (x as u32, y as u32));
        loop {
            (x, y) = (x + dx, y + dy);
            if x < 0 || y < 0 || x >= SIZE.0 as i32 || y >= SIZE.1 as i32 {
                break;
            }
            let value = code(&first, (x as u32, y as u32));
            assert!((value - last).abs() <= 1, "a step of {} at ({x}, {y}) along ({dx}, {dy})", value - last);
            last = value;
        }
    }
    // Brightest at the sun, falling away from it.
    assert!(code(&first, (sun_x, sun_y)) > code(&first, (sun_x, SIZE.1 - 1)) + 20);
}

/// As the sun leaves the frame past its right edge the light at a pixel near that edge falls continuously, a code
/// value or two a step of a quarter degree, to none.
#[test]
#[ignore = "needs a GPU"]
fn the_fade_is_continuous_across_the_margin() {
    let mut harness = harness(true);
    let probe = (SIZE.0 - 4, SIZE.1 / 2);
    let base = code(&frame(&mut harness, sun(0.0, 20.0), LightShafts::NONE, 0.2), probe);
    let mut last: Option<i32> = None;
    let mut yaw = 35.0;
    while yaw < 80.0 {
        let value = code(&frame(&mut harness, sun(yaw, 2.0), SHAFTS, 0.2), probe);
        if let Some(last) = last {
            assert!((value - last).abs() <= 2, "a step of {} at {yaw} degrees", value - last);
        }
        last = Some(value);
        yaw += 0.25;
    }
    assert_eq!(last, Some(base), "gone well outside the frame");
}

/// At render scale 0.7 the shafts' brightest place, the sun, lands where it does at 1; and bloom's intensity
/// neither scales nor cuts them: at two intensities the frame is the same within a code value.
#[test]
#[ignore = "needs a GPU"]
fn neither_the_render_scale_nor_bloom_moves_them() {
    let toward = sun(10.0, 20.0);
    let centroid = |frame: &Frame, base: &Frame| {
        let (mut sum, mut weight) = (glam::Vec2::ZERO, 0.0);
        for y in 0..SIZE.1 {
            for x in 0..SIZE.0 {
                let lift = (code(frame, (x, y)) - code(base, (x, y))).max(0) as f32;
                let lift = (lift - 80.0).max(0.0);
                sum += glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * lift;
                weight += lift;
            }
        }
        sum / weight
    };
    let mut places = Vec::new();
    for scale in [1.0, 0.7] {
        let mut harness = harness(true);
        harness.renderer.set_render_scale(scale);
        let base = frame(&mut harness, toward, LightShafts::NONE, 0.2);
        let lit = frame(&mut harness, toward, SHAFTS, 0.2);
        places.push(centroid(&lit, &base));
    }
    assert!(places[0].distance(places[1]) < 1.0, "{places:?}");
    let sun = pixel_of(toward);
    assert!(places[0].distance(glam::Vec2::new(sun.0 as f32, sun.1 as f32)) < 3.0, "{places:?} {sun:?}");

    let mut harness = harness(true);
    let low = frame(&mut harness, toward, SHAFTS, 0.05);
    let high = frame(&mut harness, toward, SHAFTS, 0.8);
    assert!(largest_difference(&low, &high) <= 1, "{}", largest_difference(&low, &high));
}

/// [`settings`] with shadows, the world taking the storm deck's shadow where `clouds` (M6 V16 reads the tier's
/// cloud shadows for the shafts' mask).
fn clouded(shafts: bool, clouds: bool) -> RenderSettings {
    RenderSettings {
        shadows: Some(ShadowSettings { clouds, ..ShadowSettings::default() }),
        ..settings(shafts)
    }
}

/// The shipped storm's deck (`content/weather/presets.weather.ron`), 650 m up, `cover` of it.
fn storm(cover: f32) -> StormSky {
    StormSky { deck: StormDeck { cover, base: 650.0, darkness: 0.55, drift: 1.2 }, ..StormSky::default() }
}

/// [`frame`] under `storm`.
fn frame_under(harness: &mut Harness, toward: Vec3, shafts: LightShafts, storm: StormSky) -> Frame {
    harness.render(|packet| {
        let sky = Vec3::splat(SKY);
        packet.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
        packet.celestial.sun.direction = -toward;
        packet.storm = storm;
        packet.post = sapphire_render::PostParams {
            bloom: BloomParams { intensity: 0.2, threshold: 8.0, knee: 0.0, ..BloomParams::default() },
            shafts,
            ..passthrough()
        };
    })
}

/// What the shafts add to each pixel's red, in code values: `with` against `without`.
fn gains(with: &Frame, without: &Frame) -> Vec<i32> {
    with.pixels.iter().zip(&without.pixels).map(|(a, b)| i32::from(a[0]) - i32::from(b[0])).collect()
}

/// Without a deck, the mask's gaps (M6 V16) change nothing: a tier whose world takes the deck's shadow builds the
/// mask reading it and draws the bytes of one that doesn't, a wall's edge and the open sky's ramp alike; and the
/// frame isn't counted as under a deck.
#[test]
#[ignore = "needs a GPU"]
fn without_a_deck_the_mask_reads_the_sky_as_before() {
    let toward = sun(10.0, 15.0);
    let mut clouds = Harness::sized(clouded(true, true), SIZE);
    let mut none = Harness::sized(clouded(true, false), SIZE);
    for harness in [&mut clouds, &mut none] {
        add_block(harness, (-6.0, -1.0), (4.0, 3.0), 8.0, 0.1);
    }
    let mut frames = Vec::new();
    for harness in [&mut clouds, &mut none] {
        for _ in 0..3 {
            frame_under(harness, toward, SHAFTS, StormSky::default());
        }
        frames.push(frame_under(harness, toward, SHAFTS, StormSky::default()));
    }
    let (with, without) = (clouds.renderer.stats().post, none.renderer.stats().post);
    assert!(with.shafts && without.shafts, "drawn");
    assert_eq!(
        (with.cloud_shaft_pipelines, without.cloud_shaft_pipelines),
        (1, 0),
        "the mask reading the deck"
    );
    assert!(!with.cloud_shafts && !without.cloud_shafts, "no deck: {with:?}");
    assert!(frames[0].pixels == frames[1].pixels, "the bytes of a mask that can't read one");
}

/// Under a broken deck (M6 V16) the shafts stream only through its gaps: the sky the deck paints casts less of
/// them than the same sky on a tier whose world takes no cloud shadows, but some; and under a whole lid the sky
/// high over the horizon's open band casts none, where without the deck's gaps it casts plenty. Post builds nothing
/// under a deck: the mask was built reading it.
#[test]
#[ignore = "needs a GPU"]
fn the_shafts_stream_only_through_the_decks_gaps() {
    let toward = sun(0.0, 30.0);
    let mut clouds = Harness::sized(clouded(true, true), SIZE);
    let mut none = Harness::sized(clouded(true, false), SIZE);
    let gained = |harness: &mut Harness, storm: StormSky| {
        let base = frame_under(harness, toward, LightShafts::NONE, storm);
        let lit = frame_under(harness, toward, SHAFTS, storm);
        (gains(&lit, &base), harness.renderer.stats())
    };
    let (broken, stats) = gained(&mut clouds, storm(0.3));
    assert!(stats.post.shafts && stats.post.cloud_shafts, "drawn through the deck: {:?}", stats.post);
    let (open, open_stats) = gained(&mut none, storm(0.3));
    assert!(open_stats.post.shafts && !open_stats.post.cloud_shafts, "a tier without cloud shadows");
    let total = |gains: &[i32]| gains.iter().map(|&gain| gain.max(0) as i64).sum::<i64>();
    let (broken_total, open_total) = (total(&broken), total(&open));
    assert!(broken_total > 0 && broken_total * 10 < open_total * 9, "{broken_total} against {open_total}");
    // High over the band under the deck's edge (rows over 0.4 of the sky up, the sun at 0.5), a lid lets none
    // through: every line from there to the sun crosses the lid.
    let (lid, lid_stats) = gained(&mut clouds, storm(1.0));
    let (lid_open, _) = gained(&mut none, storm(1.0));
    assert!(lid_stats.post.cloud_shafts);
    let top = (SIZE.1 / 4 * SIZE.0) as usize;
    assert!(lid[..top].iter().all(|&gain| gain <= 1), "a lid: {}", lid[..top].iter().max().unwrap_or(&0));
    assert!(lid_open[..top].iter().any(|&gain| gain > 20), "where the sky without its gaps casts");
    // A sun 5° up stands in the band under the lid's edge, which the sky thins toward the horizon as it paints
    // the deck (`CLOUD_GAP`): its shafts still stream from there, fewer than without the deck.
    let low = sun(0.0, 5.0);
    let low_gains = |harness: &mut Harness| {
        let base = frame_under(harness, low, LightShafts::NONE, storm(1.0));
        let lit = frame_under(harness, low, SHAFTS, storm(1.0));
        total(&gains(&lit, &base))
    };
    let (banded, banded_open) = (low_gains(&mut clouds), low_gains(&mut none));
    assert!(banded > 0 && banded < banded_open, "a low sun under a lid: {banded} against {banded_open}");
    assert_eq!(clouds.renderer.stats().post.first_use_builds, 0, "post built nothing under a deck");
}

/// The moon at 21:00 under a broken deck (M6 V16b), the camera facing her: her shafts draw through its gaps on
/// Desktop-High, Desktop-Low and Mobile-High at their shipped settings, and none on Mobile-Low (V16's tiers); and
/// they are her light, not the key's: a soft cool beam, bluer than red wherever it adds most, never brighter in
/// any channel anywhere than her glow's light (`moonlit`'s cap: half what the sky paints at her middle, which
/// they stay under too), though the key, tuned for a low sun, asks a warm light many times hers. Unheld (before
/// V16b) they washed the night as the golden hour's. Each scene renders on a harness of its own, so no temporal
/// history crosses from one to the next.
#[test]
#[ignore = "needs a GPU"]
fn the_moon_streams_a_soft_cool_beam_through_a_broken_deck_on_the_tiers_with_shafts() {
    // The moon 17° up and a little right of the view's axis; the sun 17° below the horizon.
    let (moon, set) = (sun(8.0, 17.0), sun(180.0, -17.0));
    let glow = Vec3::new(0.06, 0.08, 0.15);
    // `moonlit`'s figure at exposure 0 EV: the glow's hue at the key's luminance, at most the glow's own.
    let luma = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    let key = SHAFTS.tint * SHAFTS.strength;
    let cap = glow * (luma(key).min(luma(glow)) / luma(glow));
    let night = |settings: RenderSettings, glow: Vec3, shafts: LightShafts, storm: StormSky| {
        let mut harness = Harness::sized(settings, SIZE);
        let mut frame = None;
        // Temporal AA's history settles over a few frames; each is the same packet.
        for _ in 0..4 {
            frame = Some(harness.render(|packet| {
                let sky = Vec3::splat(SKY);
                packet.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
                packet.celestial.sun.direction = -set;
                packet.celestial.moon.direction = -moon;
                packet.sky_layers.moon = SkyDisc { glow, glow_radius: 0.25, ..MOON };
                packet.storm = storm;
                packet.post = sapphire_render::PostParams {
                    bloom: BloomParams {
                        intensity: 0.2,
                        threshold: 8.0,
                        knee: 0.0,
                        ..BloomParams::default()
                    },
                    shafts,
                    ..passthrough()
                };
            }));
        }
        (frame.expect("drawn"), harness.renderer.stats().post)
    };
    let table = TierTable::shipped();
    for id in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
        let settings = table.get(id).render_settings();
        let (with, stats) = night(settings, glow, SHAFTS, storm(0.3));
        let (without, _) = night(settings, glow, LightShafts::NONE, storm(0.3));
        if id == TierId::MobileLow {
            assert!(!stats.shafts && !stats.moon_shafts && !stats.cloud_shafts, "{id:?}: none: {stats:?}");
            assert!(with.pixels == without.pixels, "{id:?}: the bytes of a frame without them");
            continue;
        }
        assert!(
            stats.shafts && stats.moon_shafts && stats.cloud_shafts,
            "{id:?}: through the deck: {stats:?}"
        );
        // Her glare: what her glow adds at her middle, on a clear night (the deck paints over her where it stands).
        let at = pixel_of(moon);
        let glare = night(settings, glow, LightShafts::NONE, StormSky::default()).0.linear(at)
            - night(settings, Vec3::ZERO, LightShafts::NONE, StormSky::default()).0.linear(at);
        assert!(glare.min_element() > 0.0, "{id:?}: her glow shows: {glare}");
        let mut most = Vec3::ZERO;
        let mut brightest = (Vec3::ZERO, 0.0);
        for y in 0..SIZE.1 {
            for x in 0..SIZE.0 {
                let gain = with.linear((x, y)) - without.linear((x, y));
                most = most.max(gain);
                if gain.max_element() > brightest.1 {
                    brightest = (gain, gain.max_element());
                }
            }
        }
        assert!(brightest.1 > 0.004, "{id:?}: they show through the gaps: {most}");
        // Two code values' steps in linear at her glow's level, for the readbacks' rounding. They add about 0.58 of
        // the cap here (0.087 of 0.15 in blue on Metal), so shafts twice as bright fail it.
        let step = 0.01;
        assert!(
            (most - cap).max_element() <= step,
            "{id:?}: never brighter than her glow's light: {most} against {cap}"
        );
        assert!(
            (most - glare).max_element() <= step,
            "{id:?}: nor than her glare as painted: {most} against {glare}"
        );
        let (gain, _) = brightest;
        assert!(gain.z > gain.x, "{id:?}: cool where they add most: {gain}");
    }
}
