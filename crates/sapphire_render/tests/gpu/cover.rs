//! The weather's cover (M6 V5), on wet surfaces' floor and harness (a child of `wet`): snow whitens the floor and
//! a bare frame after it draws to the byte as before; a declared cover builds nothing as it comes, an undeclared
//! one its pipelines as first uses, and a tier that draws no cover none; no snow or frost lies under the shelter;
//! and snow glints on the desktops, on none on Mobile-Low; a footprint takes snow's shade only where the cover
//! draws (M6 V7); and a body leaves a trench in the snow along its path and nowhere else, whose floor a print
//! doesn't darken twice (M6 V8b). Run with
//! `cargo test -p sapphire_render --test gpu cover:: -- --ignored --test-threads=1`.
//!
//! The cover's thresholds are held to a CPU model by the library's own GPU test
//! (`cover_surfaces::tests::the_include_s_cover_matches_the_cpu_model`).

use sapphire_render::{CoverSurfaceSettings, CoverSurfaceStats, Glints, SnowPressSettings};

use super::*;

const SNOW: Weather = Weather { snow: 1.0, ..Weather::DRY };

/// A mid grey, rough and not porous, under a key from straight above: what's drawn is the diffuse.
fn grey_floor(settings: RenderSettings) -> Harness {
    Harness::new(settings, &surface(0.3, 0.9, 0.0, Some(0.0)), 3.0, KEY_ONLY)
}

#[test]
#[ignore = "needs a GPU"]
fn snow_whitens_the_floor_and_a_bare_frame_after_it_draws_as_before() {
    for specular in [EnvironmentSpecular::Full, EnvironmentSpecular::Approximate, EnvironmentSpecular::Off] {
        let mut harness = grey_floor(settings(specular));
        let bare = harness.settle(Weather::DRY, 3);
        assert_eq!(bare.stats.cover_surfaces, CoverSurfaceStats::default(), "{specular:?}: a bare frame");
        let snowy = harness.settle(SNOW, 2);
        for point in POINTS {
            let (snow, grey) = (snowy.at(point), bare.at(point));
            assert!(
                snow.min_element() > 2.0 * grey.max_element(),
                "{specular:?}: snow {snow} over grey {grey}"
            );
            assert!(snow.z >= snow.x, "{specular:?}: a cool white, {snow}");
        }
        assert_eq!(snowy.stats.cover_surfaces.covered, 1);
        assert_eq!(snowy.stats.cover_surfaces.snow, 1000);
        let again = harness.settle(Weather::DRY, 2);
        assert_eq!(again.differs_from(&bare), 0, "{specular:?}: bare again draws to the byte as bare did");
        // Wet and snowy at once: the snow lies over the water.
        let both = harness.settle(Weather { wetness: 1.0, puddles: 1.0, snow: 1.0, ..Weather::DRY }, 2);
        assert!(both.at(POINTS[0]).min_element() > 2.0 * bare.at(POINTS[0]).max_element(), "{specular:?}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_declared_cover_builds_nothing_as_it_comes_and_an_undeclared_one_as_first_uses() {
    let mut harness = grey_floor(settings(EnvironmentSpecular::Full));
    let bare = harness.settle(Weather::DRY, 3);
    let declared = PipelineInventory { cover_surfaces: true, ..PipelineInventory::default() };
    let built = harness.renderer.prewarm(&declared);
    assert!(built > 0, "the declaration builds the covered surfaces beside the bare");
    let (pipelines, stats) = (harness.pipelines(), harness.renderer.stats().pipelines);
    let snowy = harness.settle(SNOW, 2);
    assert!(snowy.differs_from(&bare) > 10);
    assert_eq!(harness.pipelines(), pipelines, "no pipeline built for the snowy frames");
    assert_eq!(snowy.stats.pipelines, stats, "none at first use");

    let mut undeclared = grey_floor(settings(EnvironmentSpecular::Full));
    let bare = undeclared.settle(Weather::DRY, 3);
    let builds = bare.stats.pipelines.first_use_builds;
    let snowy = undeclared.settle(SNOW, 2);
    assert!(snowy.stats.pipelines.first_use_builds > builds, "an undeclared cover builds as first uses");
    let again = undeclared.settle(Weather::DRY, 2);
    assert_eq!(again.differs_from(&bare), 0);

    // A tier that draws no cover (the sandbox's `--cover off`) builds none and draws snow as bare.
    let off = RenderSettings {
        cover_surfaces: CoverSurfaceSettings { cover: false, ..CoverSurfaceSettings::default() },
        ..settings(EnvironmentSpecular::Full)
    };
    let mut harness = grey_floor(off);
    let bare = harness.settle(Weather::DRY, 3);
    assert_eq!(harness.renderer.prewarm(&declared), 0, "nothing to build");
    let pipelines = harness.pipelines();
    let snowy = harness.settle(SNOW, 2);
    assert_eq!(snowy.differs_from(&bare), 0, "no cover drawn");
    assert_eq!(harness.pipelines(), pipelines);
    assert_eq!(snowy.stats.cover_surfaces, CoverSurfaceStats::default());
}

/// A footprint under snow (M6 V7): a disc's print in the floor's middle, its own shade a warm red, takes the snow's
/// cool shade where the cover lies, a hollow darker and bluer than the bare snow beside it, and with the cover off
/// (`--cover off`) keeps its own in the same snow, drawing to the byte as it does on dry ground.
#[test]
#[ignore = "needs a GPU"]
fn a_print_under_snow_takes_the_covers_shade_and_with_the_cover_off_its_own() {
    let print = VfxStamp {
        position: Vec3::ZERO,
        rotation: glam::Quat::IDENTITY,
        size: glam::Vec2::splat(1.6),
        shape: sapphire_look::StampShape::Disc.layer(),
        shade: Vec3::new(0.9, 0.3, 0.3),
        depth: 1.0,
    };
    let middle = Vec3::ZERO;
    let mut on = grey_floor(settings(EnvironmentSpecular::Full));
    on.stamps = vec![print];
    let dry = on.settle(Weather::DRY, 3);
    let warm = dry.at(middle);
    assert!(warm.x > 2.0 * warm.z, "on dry ground its own red: {warm}");
    let snow = on.settle(SNOW, 2);
    let (snowy, beside) = (snow.at(middle), snow.at(Vec3::new(1.2, 0.0, 0.0)));
    assert!(snowy.z >= snowy.x, "in the snow the cover's cool shade: {snowy}");
    // Against the bare snow beside it, past the disc's rim: a hollow, darker and bluer.
    assert!(snowy.x <= 0.9 * beside.x, "darker than the snow beside it: {snowy} against {beside}");
    assert!(
        snowy.z / snowy.x > beside.z / beside.x,
        "bluer than the snow beside it: {snowy} against {beside}"
    );

    let off = RenderSettings {
        cover_surfaces: CoverSurfaceSettings { cover: false, ..CoverSurfaceSettings::default() },
        ..settings(EnvironmentSpecular::Full)
    };
    let mut off = grey_floor(off);
    off.stamps = vec![print];
    let dry = off.settle(Weather::DRY, 3);
    let snowy = off.settle(SNOW, 2);
    assert!(snowy.at(middle).x > 2.0 * snowy.at(middle).z, "its own red under the snow");
    assert_eq!(snowy.differs_from(&dry), 0, "with the cover off, the snow changes nothing of it");
}

#[test]
#[ignore = "needs a GPU"]
fn no_snow_lies_under_the_shelter() {
    for specular in [EnvironmentSpecular::Full, EnvironmentSpecular::Off] {
        let mut harness = grey_floor(without_drops(settings(specular)));
        let bare = harness.settle(Weather::DRY, 3);
        harness.precipitation = PrecipitationFrame {
            shelter: Some(Arc::new(roof(|x, _| x < 0.0))),
            ..PrecipitationFrame::default()
        };
        let half = harness.settle(SNOW, 3);
        let (covered, open) = (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(half.at(covered), bare.at(covered), "{specular:?}: bare under the roof");
        assert!(
            half.at(open).min_element() > 2.0 * bare.at(open).max_element(),
            "{specular:?}: snow in the open"
        );
    }
}

/// Frost, which a cold clear plan keys with nothing falling, stops under the shelter as snow does (M6 Z3, review
/// 11's 1c: such a plan plans its shelter): the roofed half draws bare, the open half rimed.
#[test]
#[ignore = "needs a GPU"]
fn no_frost_rimes_under_the_shelter() {
    for specular in [EnvironmentSpecular::Full, EnvironmentSpecular::Off] {
        let mut harness = grey_floor(without_drops(settings(specular)));
        let bare = harness.settle(Weather::DRY, 3);
        harness.precipitation = PrecipitationFrame {
            shelter: Some(Arc::new(roof(|x, _| x < 0.0))),
            ..PrecipitationFrame::default()
        };
        harness.frost = 1.0;
        let half = harness.settle(Weather::DRY, 3);
        assert_eq!(half.stats.cover_surfaces.frost, 1000, "{specular:?}: a frosted frame");
        let (covered, open) = (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(half.at(covered), bare.at(covered), "{specular:?}: bare under the roof");
        let (rimed, was) = (half.at(open), bare.at(open));
        assert!(
            (rimed - was).abs().max_element() > 0.05,
            "{specular:?}: rimed in the open: {rimed} against {was}"
        );
    }
}

#[test]
#[ignore = "needs a GPU"]
fn snow_glints_on_the_desktops_and_not_on_mobile_low() {
    // Seen from 0.5 m up, a pixel is narrower than a glint's cell, under a key whose mirror lies in the view.
    let close = |cover_surfaces: CoverSurfaceSettings, specular: EnvironmentSpecular| {
        let light = Light { lit_sky: false, key: 1.0, key_direction: Vec3::new(0.0, -0.5, 0.4).normalize() };
        let floor = surface(0.3, 0.9, 0.0, Some(0.0));
        let mut harness =
            Harness::new(RenderSettings { cover_surfaces, ..settings(specular) }, &floor, 3.0, light);
        harness.camera = CameraData::look_at(Vec3::new(0.0, 0.5, 0.4), Vec3::ZERO, Vec3::Y, FOV, 1.0, 0.05);
        harness.settle(SNOW, 2)
    };
    let full = CoverSurfaceSettings::default();
    let glinting = close(full, EnvironmentSpecular::Full);
    let plain = close(CoverSurfaceSettings { glints: Glints::Off, ..full }, EnvironmentSpecular::Full);
    let glints = changed(&glinting, &plain);
    assert!(glints > 0 && glints < (SIDE * SIDE / 10) as usize, "sparse glints: {glints} pixels");
    assert_eq!(glinting.stats.cover_surfaces.glints, 1);
    assert_eq!(plain.stats.cover_surfaces.glints, 0);
    // Half the strength on Mobile-High: fewer cells glint.
    let half = close(CoverSurfaceSettings { glints: Glints::Half, ..full }, EnvironmentSpecular::Full);
    let halved = changed(&half, &plain);
    assert!(halved > 0 && halved < glints, "{halved} of {glints}");
    // Mobile-Low's shipped settings: none.
    let shipped = TierTable::shipped().get(TierId::MobileLow).render_settings().cover_surfaces;
    assert_eq!(shipped, CoverSurfaceSettings { cover: true, glints: Glints::Off });
    // Under Mobile-Low's specular a tier that glints would show them: Mobile-Low's own draws as glints off.
    let low = close(shipped, EnvironmentSpecular::Off);
    let low_glinting = close(full, EnvironmentSpecular::Off);
    let low_plain = close(CoverSurfaceSettings { glints: Glints::Off, ..full }, EnvironmentSpecular::Off);
    assert!(changed(&low_glinting, &low_plain) > 0, "glints show under Mobile-Low's specular");
    assert_eq!(low.differs_from(&low_plain), 0, "Mobile-Low draws no glint");
    assert_eq!(low.stats.cover_surfaces.glints, 0);
}

/// Where a walk ends and how long it is: a body from x = −1.5 m to 1.5 m along z = 0.
const WALK: u32 = 20;

/// A floor under `weather` after a body walked over it ([`WALK`] frames at 30 a second, at about 4.5 m/s), the body
/// gone, with the snow's press declared as a load that may lay a cover does.
fn walked(
    settings: RenderSettings,
    weather: Weather,
    change: impl Fn(&mut Harness),
) -> (Frame, sapphire_render::SnowPressStats) {
    let light = Light { key_direction: Vec3::new(0.0, -0.6, -0.8), ..KEY_ONLY };
    let mut harness = Harness::new(without_drops(settings), &surface(0.3, 0.9, 0.0, Some(0.0)), 3.0, light);
    change(&mut harness);
    harness.renderer.prewarm(&PipelineInventory { cover_surfaces: true, ..PipelineInventory::default() });
    let built = harness.renderer.stats().pipelines.first_use_builds;
    harness.weather = weather;
    for step in 0..=WALK {
        let place = Vec3::new(-1.5 + 3.0 * step as f32 / WALK as f32, 0.0, 0.0);
        harness.bodies = vec![CharacterBody::capsule(place, place + Vec3::Y * 1.4, 0.3)];
        harness.time += 1.0 / 30.0;
        harness.draw();
    }
    let pressed = harness.renderer.stats().grass_trail.press;
    harness.bodies.clear();
    harness.time += 1.0 / 30.0;
    let frame = harness.settle(weather, 1);
    let after = harness.renderer.stats();
    if harness.stamps.is_empty() {
        assert_eq!(
            after.pipelines.first_use_builds, built,
            "a declared cover's trenches build nothing as they come"
        );
    }
    assert_eq!(
        (after.grass_trail.press.copied, after.grass_trail.press.refills),
        (0, 0),
        "a still frame copies nothing"
    );
    (frame, pressed)
}

/// Whether the device makes a press at all (it renders `R16Unorm` as a target).
fn pressed_at_all(stats: &sapphire_render::SnowPressStats) -> bool {
    if stats.bytes == 0 {
        eprintln!("skipped: this device renders no R16Unorm, so it makes no press");
    }
    stats.bytes > 0
}

/// Trenches on the environment's family (M6 V8b): a body's walk through the snow darkens the floor along its path, the
/// side toward the light darker than the side that faces it, and leaves every pixel off its path as the snow without
/// a press draws it, to the byte, relief or none; on bare ground and under a roof the press changes nothing; and
/// Mobile-Low, which has none, draws the walk as the untouched snow.
#[test]
#[ignore = "needs a GPU"]
fn a_walk_leaves_a_trench_in_the_snow_and_nothing_beside_it() {
    let full = settings(EnvironmentSpecular::Full);
    let off = RenderSettings { snow_press: SnowPressSettings::OFF, ..full };
    let (smooth, none) = walked(off, SNOW, |_| {});
    assert_eq!(none, sapphire_render::SnowPressStats::default());
    for relief in [0, 1, 4] {
        let on = RenderSettings { snow_press: SnowPressSettings { relief, ..full.snow_press }, ..full };
        let (trench, stats) = walked(on, SNOW, |_| {});
        if !pressed_at_all(&stats) {
            return;
        }
        assert_eq!(stats.copied, 2 * 512 * 512, "{stats:?}");
        assert!(stats.trenches >= 2, "the walk's metres in view: {stats:?}");
        for step in 0..9 {
            let x = -1.2 + 0.3 * step as f32;
            let at = |z: f32| Vec3::new(x, 0.0, z);
            let (floor, snow) = (trench.at(at(0.0)), smooth.at(at(0.0)));
            // Darker in all (the floor is cooler, so blue holds nearly as it was).
            let sum = |color: Vec3| color.x + color.y + color.z;
            assert!(sum(floor) < 0.95 * sum(snow), "relief {relief}, x {x}: {floor} in {snow}");
            for z in [-0.8, 0.8, 1.2] {
                assert_eq!(trench.at(at(z)), smooth.at(at(z)), "relief {relief}: untouched at ({x}, {z})");
            }
            // The light comes from +Z: the wall on that side leans away from it, the far one faces it.
            let (near, far) = (trench.at(at(0.24)), trench.at(at(-0.24)));
            assert!(
                near.y < 0.9 * far.y,
                "relief {relief}, x {x}: the near wall {near} against the far {far}"
            );
        }
    }

    let (bare, _) = walked(full, Weather::DRY, |_| {});
    let (unpressed, _) = walked(off, Weather::DRY, |_| {});
    assert_eq!(bare.differs_from(&unpressed), 0, "no snow, no trench");

    let roofed = |harness: &mut Harness| {
        harness.precipitation = PrecipitationFrame {
            shelter: Some(Arc::new(roof(|x, _| x < 0.0))),
            ..PrecipitationFrame::default()
        };
    };
    let (half, _) = walked(full, SNOW, roofed);
    let (open, under) = (Vec3::new(0.9, 0.0, 0.0), Vec3::new(-0.9, 0.0, 0.0));
    assert_eq!(half.at(under), bare.at(under), "bare under the roof, walked or not");
    let sum = |color: Vec3| color.x + color.y + color.z;
    assert!(sum(half.at(open)) < 0.95 * sum(smooth.at(open)), "a trench in the open");

    let low = TierTable::shipped().get(TierId::MobileLow).render_settings();
    let (low_walked, stats) = walked(low.clone(), SNOW, |_| {});
    assert_eq!(stats, sapphire_render::SnowPressStats::default(), "Mobile-Low has no press");
    let middle = Vec3::ZERO;
    assert_eq!(low_walked.at(middle), low_walked.at(Vec3::new(0.0, 0.0, 0.8)), "one flat white");
}

/// A print trodden into a trench (M6 V8b) takes the darker of its shade and the trench floor's: no lighter than the
/// floor without it, and lighter than both shades one over the other.
#[test]
#[ignore = "needs a GPU"]
fn a_print_in_a_trench_is_not_shaded_twice() {
    let print = VfxStamp {
        position: Vec3::ZERO,
        rotation: glam::Quat::IDENTITY,
        size: glam::Vec2::splat(0.5),
        shape: sapphire_look::StampShape::Disc.layer(),
        shade: Vec3::new(0.9, 0.3, 0.3),
        depth: 1.0,
    };
    let full = settings(EnvironmentSpecular::Full);
    let off = RenderSettings { snow_press: SnowPressSettings::OFF, ..full };
    let printed = |harness: &mut Harness| harness.stamps = vec![print];
    let (trench, stats) = walked(full, SNOW, |_| {});
    if !pressed_at_all(&stats) {
        return;
    }
    let (both, _) = walked(full, SNOW, printed);
    let (alone, _) = walked(off, SNOW, printed);
    let (smooth, _) = walked(off, SNOW, |_| {});
    let middle = |frame: &Frame| frame.at(Vec3::ZERO);
    let twice = middle(&trench) * middle(&alone) / middle(&smooth);
    assert!(
        (middle(&both) - 0.01).cmple(middle(&trench)).all(),
        "{} over {}",
        middle(&both),
        middle(&trench)
    );
    assert!(middle(&both).x > 1.05 * twice.x, "{} against twice {twice}", middle(&both));
}
