//! The weather's cover (M6 V5), on wet surfaces' floor and harness (a child of `wet`): snow whitens the floor and
//! a bare frame after it draws to the byte as before; a declared cover builds nothing as it comes, an undeclared
//! one its pipelines as first uses, and a tier that draws no cover none; no snow or frost lies under the shelter;
//! and snow glints on the desktops, on none on Mobile-Low; and a footprint takes snow's shade only where the cover
//! draws (M6 V7). Run with
//! `cargo test -p sapphire_render --test gpu cover:: -- --ignored --test-threads=1`.
//!
//! The cover's thresholds are held to a CPU model by the library's own GPU test
//! (`cover_surfaces::tests::the_include_s_cover_matches_the_cpu_model`).

use sapphire_render::{CoverSurfaceSettings, CoverSurfaceStats, Glints};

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
