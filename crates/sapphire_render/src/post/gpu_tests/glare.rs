//! Glare (M6 V15, `post`'s `glare` module), rendered and read back: a source past the threshold throws arms in its
//! own tint along the star's directions and one under it throws none; the arms follow the exposure post's constants
//! hold, the authored one's and eye adaptation's; a frame with glare off is the frame without it, byte for byte; and
//! its one pipeline builds where the tier has it and nowhere else. They need a GPU:
//! `cargo test -p sapphire_render --lib -- --ignored post::gpu_tests::glare`.
//!
//! The scenes are one flat sphere in the middle of a dark frame, through post with bloom on (no threshold's knee) and
//! the passthrough tone curve, so what glare adds is the difference against the same frame drawn without it.

use glam::{Vec2, Vec3};

use super::{Harness, added, flat, passthrough};
use crate::quality::{TierId, TierTable};
use crate::{
    BloomParams, GLARE_TAPS, GlareSettings, Msaa, PostParams, RenderSettings, SkyGradient, ViewData,
};

const SIZE: (u32, u32) = (640, 360);
/// A four-armed star reaching a fifth of the frame's height: up, left, down and right.
const CROSS: GlareSettings = GlareSettings { arms: 4, length: 0.2 };
/// A wide source's radius: about 25 pixels, a flat bright area to the quarter's texels and their surround.
const WIDE: f32 = 0.3;
/// A point source's radius: about 2.5 pixels at 640 x 360, a texel or so of the quarter, as a glowing eye.
const HOT: f32 = 0.03;

fn settings(glare: GlareSettings) -> RenderSettings {
    RenderSettings { msaa: Msaa::Off, bloom_levels: 5, glare, ..RenderSettings::default() }
}

/// Bloom at full strength past a hard threshold of 1, so the bloom level's light is the source's past 1.
fn blooming(exposure: f32) -> PostParams {
    PostParams {
        exposure,
        bloom: BloomParams { threshold: 1.0, knee: 0.0, intensity: 1.0, scatter: 0.7 },
        ..passthrough()
    }
}

/// A harness drawing a sphere of `radius` in the middle of the frame, flat in `rgb`.
fn source(glare: GlareSettings, (rgb, radius): ([f32; 3], f32)) -> Harness {
    let mut harness = Harness::new(settings(glare), SIZE);
    harness.sphere(Vec3::ZERO, radius, flat(rgb), false);
    harness
}

/// The light `values` hold in the pixels from `from` to `to` pixels out from the middle along `toward`.
fn along(values: &[f32], toward: Vec2, (from, to): (u32, u32)) -> f32 {
    let middle = Vec2::new(SIZE.0 as f32, SIZE.1 as f32) * 0.5;
    (from..to)
        .map(|distance| {
            let pixel = middle + toward.normalize() * distance as f32;
            values[pixel.y as usize * SIZE.0 as usize + pixel.x as usize].max(0.0)
        })
        .sum()
}

/// What `glare` added to a frame of a sphere flat in `rgb` of `radius` under `post`, against the same frame without
/// glare.
fn glare_of(
    glare: GlareSettings,
    sphere: ([f32; 3], f32),
    post: PostParams,
) -> (Vec<f32>, Vec<[u8; 4]>, Vec<[u8; 4]>) {
    let with = source(glare, sphere).render(post);
    let without = source(GlareSettings::OFF, sphere).render(post);
    (added(&with, &without), with, without)
}

#[test]
#[ignore = "needs a GPU"]
fn a_source_past_the_threshold_throws_arms_in_its_tint_and_one_under_it_none() {
    // Past the threshold: a small hot source throws arms along the star's four directions, out past its own bloom,
    // and next to none on the diagonals between them.
    let long = GlareSettings { arms: 4, length: 0.3 };
    let (glare, _, _) = glare_of(long, ([40.0; 3], HOT), blooming(0.0));
    let reach = (12, 60);
    let arms = [Vec2::NEG_Y, Vec2::X, Vec2::Y, Vec2::NEG_X].map(|toward| along(&glare, toward, reach));
    let between = [Vec2::ONE, Vec2::new(1.0, -1.0), Vec2::NEG_ONE, Vec2::new(-1.0, 1.0)]
        .map(|toward| along(&glare, toward, reach));
    eprintln!("arms {arms:?}, between {between:?}");
    assert!(arms.iter().all(|&arm| arm > 1.0), "every arm drew: {arms:?}");
    let weakest = arms.iter().copied().fold(f32::INFINITY, f32::min);
    assert!(between.iter().all(|&light| light < 0.1 * weakest), "a cross, not a halo: {between:?} {arms:?}");
    // An arm fades out toward its tip, and is gone past it (0.3 of 360 pixels, and the chain's blur).
    let near = along(&glare, Vec2::NEG_Y, (12, 36));
    let far = along(&glare, Vec2::NEG_Y, (36, 60));
    eprintln!("near {near}, far {far}");
    assert!(near > far && far > 0.0, "fading: {near} then {far}");
    assert!(along(&glare, Vec2::NEG_Y, (140, 175)) < 0.01, "nothing past the tip");
    // In the source's own tint: a red source throws red arms.
    let (red, red_with, red_without) = glare_of(long, ([40.0, 0.0, 0.0], HOT), blooming(0.0));
    assert!(along(&red, Vec2::X, reach) > 0.5, "a red source throws arms too");
    let x = SIZE.0 as usize / 2 + 30;
    let pixel = (SIZE.1 as usize / 2) * SIZE.0 as usize + x;
    assert!(red_with[pixel][0] > red_without[pixel][0], "{:?} {:?}", red_with[pixel], red_without[pixel]);
    assert_eq!(red_with[pixel][1..3], red_without[pixel][1..3], "no green or blue in a red arm");
    // A grey source's arms are grey: every pixel up its arm, past the sphere, within 4% of grey (bloom's levels hold
    // blue in a 10-bit float, its steps a 32nd of its value, red and green in 11).
    let (_, grey, _) = glare_of(long, ([40.0; 3], HOT), blooming(0.0));
    for distance in 12..60 {
        let texel = grey[(SIZE.1 as usize / 2 - distance) * SIZE.0 as usize + SIZE.0 as usize / 2];
        let (high, low) = (texel[..3].iter().max().unwrap(), texel[..3].iter().min().unwrap());
        assert!(f32::from(high - low) <= 0.04 * f32::from(*high), "{distance} pixels up: {texel:?}");
    }
    // Under the threshold (a point 0.3 past bloom's own, under glare's 0.5), none at all.
    let (_, dim_with, dim_without) = glare_of(CROSS, ([1.3; 3], HOT), blooming(0.0));
    assert_eq!(dim_with, dim_without, "under the threshold, the frame without glare");
}

#[test]
#[ignore = "needs a GPU"]
fn a_wide_bright_area_throws_next_to_none_of_what_a_point_as_bright_throws() {
    // The same brightness as a point and as an area about 50 pixels across, a lamp's pool or a lit wall: the area is
    // as bright as its surround, edges and all, so its arms are a small fraction of the point's, out past each.
    let long = GlareSettings { arms: 4, length: 0.3 };
    let (point, _, _) = glare_of(long, ([8.0; 3], HOT), blooming(0.0));
    let (area, _, _) = glare_of(long, ([8.0; 3], WIDE), blooming(0.0));
    let directions = [Vec2::NEG_Y, Vec2::X, Vec2::Y, Vec2::NEG_X];
    let point = directions.map(|toward| along(&point, toward, (12, 60))).iter().sum::<f32>();
    let area = directions.map(|toward| along(&area, toward, (35, 83))).iter().sum::<f32>();
    eprintln!("point {point}, area {area}");
    assert!(point > 4.0, "the point throws a star: {point}");
    assert!(area < 0.1 * point, "the area throws next to none: {area} against {point}");
    // The surround is the next level's up result, `mix(down, wider, scatter)`: at a key's lowest scatter (0.35) more
    // of it is the level's own light, so the point throws less, but still a star.
    let mut low = blooming(0.0);
    low.bloom.scatter = 0.35;
    let (lower, _, _) = glare_of(long, ([8.0; 3], HOT), low);
    let lower = directions.map(|toward| along(&lower, toward, (12, 60))).iter().sum::<f32>();
    eprintln!("at scatter 0.35: {lower}");
    assert!(lower > 0.0, "the point still throws at a low scatter: {lower}");
}

#[test]
#[ignore = "needs a GPU"]
fn the_star_keeps_about_its_share_of_the_frame_from_360_rows_to_1440() {
    // The same point in the same view at the goldens' 640 x 360 (arms at the quarter, 90 rows) and Desktop-High's
    // 2560 x 1440 (at the eighth, 180 rows): the mean light the star adds over the frame, and its up arm's light at
    // the same share of the frame's height. The arm's light holds (Metal: 0.288 and 0.296); the eighth's arms are
    // half as wide in frame terms as the golden's quarter's, so the mean is about half (0.0038 and 0.0021). Within
    // 2.5x either way allows that factor of two and the backends' rounding, where the quarter at 1440 rows drew about
    // a third of the golden's energy and thinner arms.
    let star = GlareSettings { arms: 6, length: 0.12 };
    let measure = |size: (u32, u32)| {
        let frame = |glare: GlareSettings| {
            let mut harness = Harness::new(settings(glare), size);
            harness.sphere(Vec3::ZERO, HOT, flat([40.0; 3]), false);
            harness.render(blooming(0.0))
        };
        let added = added(&frame(star), &frame(GlareSettings::OFF));
        let mean = added.iter().map(|light| light.max(0.0)).sum::<f32>() / added.len() as f32;
        // The up arm's light, from a twentieth of the frame's height above the middle to an eighth.
        let (width, height) = (size.0 as usize, size.1 as usize);
        let rows = (height / 20)..(height / 8);
        let arm = rows.clone().map(|up| added[(height / 2 - up) * width + width / 2].max(0.0)).sum::<f32>()
            / rows.len() as f32;
        (mean, arm)
    };
    let (small, large) = (measure(SIZE), measure((2560, 1440)));
    eprintln!("640 x 360 {small:?}, 2560 x 1440 {large:?}");
    assert!(small.0 > 0.0 && large.0 > 0.0, "a star at both sizes");
    for (what, a, b) in [("mean", small.0, large.0), ("arm", small.1, large.1)] {
        let ratio = b / a;
        assert!((0.4..=2.5).contains(&ratio), "{what}: {b} at 1440 rows against {a} at 360 ({ratio})");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn the_arms_follow_the_exposure_the_authored_and_the_adapted() {
    // The same sphere throws none at the authored exposure and arms two stops brighter.
    let reach = (12, 60);
    let (_, plain_with, plain_without) = glare_of(CROSS, ([1.3; 3], HOT), blooming(0.0));
    assert_eq!(plain_with, plain_without);
    let (brighter, _, _) = glare_of(CROSS, ([1.3; 3], HOT), blooming(2.0));
    let arms = along(&brighter, Vec2::NEG_Y, reach);
    eprintln!("two stops up: {arms}");
    assert!(arms > 0.1, "exposed two stops up, it throws arms: {arms}");

    // Eye adaptation (M6 V4) opens a dim frame by up to 0.75 EV, and the arms read the adapted exposure: a point at
    // 3.0 (2.0 past bloom's threshold, under glare's once the quarter averages it and its surround is taken) is
    // 5.05 adapted, past it.
    let dim = Vec3::splat(0.001);
    let sky = SkyGradient { zenith: dim, horizon: dim, ground: dim };
    let frame = |adaptation: bool, glare: GlareSettings| {
        let mut harness = Harness::new(RenderSettings { adaptation, ..settings(glare) }, SIZE);
        harness.sphere(Vec3::ZERO, HOT, flat([3.0; 3]), false);
        harness.sky = sky;
        let camera = harness.camera;
        // A cut settles the eye at once at what the frame wants; frames after it hold there.
        harness.render_frames(1, blooming(0.0), |packet| {
            packet.views[0] = ViewData { cut: true, ..ViewData::new(camera) };
        });
        let shown = harness.render_frames(8, blooming(0.0), |_| {});
        (shown, harness.renderer.stats())
    };
    let (authored, _) = frame(false, CROSS);
    let (authored_without, _) = frame(false, GlareSettings::OFF);
    assert_eq!(authored, authored_without, "at the authored exposure, none");
    let (adapted, stats) = frame(true, CROSS);
    let (adapted_without, _) = frame(true, GlareSettings::OFF);
    assert_eq!(
        stats.adaptation.offset_milli_ev, 750,
        "the eye opened to the band's top: {:?}",
        stats.adaptation
    );
    let arms = along(&added(&adapted, &adapted_without), Vec2::NEG_Y, reach);
    eprintln!("adapted: {arms}");
    assert!(arms > 0.05, "adapted past the threshold, it throws arms: {arms}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_point_on_the_frames_edge_throws_its_inward_arm_as_one_in_the_middle_does() {
    // The same hot point in the frame's first rows and in its middle, at the same phase to the quarter's texels
    // (M6 Z3): the arm reaching down from it holds the same light at each distance. A tap past the frame's edge
    // once read the edge row, the point again, through the clamping sampler, so every farther tap of that arm
    // counted it (Metal: 3.2 times the middle's light 12 to 36 pixels down, 6 to 7 times past that). A tap landing
    // on the edge itself, half its footprint off screen, then read the edge texel whole where its coordinate rounded
    // to 0 (Metal: 1.5 times the middle's 12 to 36 pixels down) and nothing where it rounded just under (lavapipe:
    // 0.46), so a tap weighs its footprint's share on screen. Now each band agrees as near as the point's own light
    // at the quarter does, a little brighter in the frame's first rows where bloom's down chain clamps (Metal: 1.15,
    // 1.12 and 1.11). An arm crosses half the frame's height, so its taps above the edge reach far out.
    let long = GlareSettings { arms: 4, length: 0.5 };
    // The point's centre in row 2 (the camera's 0.8 rad high at 5 m), whole on screen, in the quarter's first row.
    let half_height = (0.4f32).tan() * 5.0;
    let at_row =
        |row: u32| Vec3::new(0.0, half_height * (1.0 - 2.0 * (row as f32 + 0.5) / SIZE.1 as f32), 0.0);
    let down = |row: u32| {
        let frame = |glare: GlareSettings| {
            let mut harness = Harness::new(settings(glare), SIZE);
            harness.sphere(at_row(row), HOT, flat([40.0; 3]), false);
            harness.render(blooming(0.0))
        };
        let glare = added(&frame(long), &frame(GlareSettings::OFF));
        let x = SIZE.0 as usize / 2;
        [(12, 36), (36, 60), (60, 84)].map(|(from, to)| {
            (from..to)
                .map(|distance| glare[(row + distance) as usize * SIZE.0 as usize + x].max(0.0))
                .sum::<f32>()
        })
    };
    let (edge, middle) = (down(2), down(182));
    eprintln!("down from the edge {edge:?}, from the middle {middle:?}");
    for (band, (edge, middle)) in edge.iter().zip(&middle).enumerate() {
        assert!(*middle > 0.05, "band {band}: an arm to compare: {middle}");
        let ratio = edge / middle;
        assert!((0.8..=1.3).contains(&ratio), "band {band}: {edge} from the edge against {middle} ({ratio})");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn off_builds_and_draws_nothing_and_on_counts_its_frames_and_taps() {
    // Off is the frame without glare to the byte, past the threshold or not, with no pipeline of its own.
    let mut off = source(GlareSettings::OFF, ([8.0; 3], WIDE));
    let mut base = source(RenderSettings::default().glare, ([8.0; 3], WIDE));
    assert_eq!(off.render(blooming(0.0)), base.render(blooming(0.0)));
    let stats = off.renderer.stats().post;
    assert!(!stats.glare && stats.glare_reads == 0, "{stats:?}");
    let mut on = source(CROSS, ([8.0; 3], WIDE));
    on.render(blooming(0.0));
    let glaring = on.renderer.stats().post;
    assert_eq!(glaring.pipelines, stats.pipelines + 1, "one pipeline, the up pass's twin");
    assert!(glaring.glare, "{glaring:?}");
    // The quarter of 640 × 360 is 160 × 90; four arms of six taps, two reads each.
    assert_eq!(glaring.glare_reads, 160 * 90 * 4 * u64::from(GLARE_TAPS) * 2);
    // A frame without bloom's chain draws none, and builds nothing for it.
    on.render(passthrough());
    let unbloomed = on.renderer.stats().post;
    assert!(!unbloomed.glare && unbloomed.glare_reads == 0 && unbloomed.first_use_builds == 0);
}

#[test]
#[ignore = "needs a GPU"]
fn the_desktops_build_the_glare_with_the_renderer_and_the_phones_none() {
    let table = TierTable::shipped();
    for id in TierId::ALL {
        let tier = table.get(id).render_settings();
        // Without temporal AA, which these frames don't need, and at the test's size.
        let settings = RenderSettings { temporal: false, msaa: Msaa::Off, ..tier };
        let mut with = Harness::new(settings, SIZE);
        let mut without = Harness::new(RenderSettings { glare: GlareSettings::OFF, ..settings }, SIZE);
        with.sphere(Vec3::ZERO, WIDE, flat([8.0; 3]), false);
        without.sphere(Vec3::ZERO, WIDE, flat([8.0; 3]), false);
        with.render(blooming(0.0));
        without.render(blooming(0.0));
        let (with, without) = (with.renderer.stats().post, without.renderer.stats().post);
        let desktop = matches!(id, TierId::DesktopHigh | TierId::DesktopLow);
        assert_eq!(with.pipelines, without.pipelines + u32::from(desktop), "{id}");
        assert_eq!(with.glare, desktop, "{id}");
        assert_eq!(with.first_use_builds, 0, "{id}: built with the renderer");
    }
}
