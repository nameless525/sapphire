//! The sun's caustics (M6 H4; `sapphire_render::water`, "Caustics"): the pattern keeps its mean as the pixel's
//! footprint grows; the dive pass lights the bed and what stands on it under the surface, in lines, and nothing in
//! shadow, above the surface, in the sky, at night or in a full storm, and leaves scene colour's alpha (the
//! character mask) as it was; through the surface the bed shows the lines in the sun alone; a dive builds no
//! pipeline on any tier nor after a tier change, and a renderer without water makes none of it.

use super::*;
use sapphire_render::{
    Desaturation, EffectCoverage, FogLayer, ShadowSettings, VfxMesh, VfxMeshShape, VfxPattern, WaterCaustics,
};

/// The key light alone, from high over the viewer's shoulder (+z), over a faint sky.
const SUN: Light =
    Light { ambient: 0.0, sky: Vec3::splat(0.2), key: 1.0, key_direction: Vec3::new(0.0, -0.8, -0.6) };

/// Clear water: its surface at height 0, its fog thin.
const CLEAR: Underwater =
    Underwater { surface_y: 0.0, tint: Vec3::new(0.05, 0.2, 0.25), density: 0.02, frozen: false };

fn context() -> Arc<GpuContext> {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"))
}

/// Temporal AA and its scene prepass, with shadows, the water's caustics as `caustics` says.
fn drawing(caustics: WaterCaustics) -> RenderSettings {
    RenderSettings {
        temporal: true,
        msaa: Msaa::Off,
        shadows: Some(ShadowSettings::default()),
        water: WaterSettings { scene_depth: true, caustics, ..WaterSettings::default() },
        ..RenderSettings::default()
    }
}

/// A matt surface giving off `light`, so a frame holds the same light in and out of the sun.
fn glowing(light: Vec3) -> EnvironmentMaterial {
    EnvironmentMaterial {
        base_color: [0.0, 0.0, 0.0, 1.0],
        emission: light.to_array(),
        emission_steady: 1.0,
        ..EnvironmentMaterial::default()
    }
}

/// A pool 1.5 m deep seen from under its surface, the sun over the viewer's shoulder: its floor, a wall on the left
/// standing from the floor through the surface, a roof over the water whose shadow takes the right half, and the sky
/// past them.
fn pool(gpu: &Arc<GpuContext>, caustics: WaterCaustics, floor: Vec3) -> Harness {
    pool_drawn(gpu, drawing(caustics), floor)
}

/// [`pool`], drawn with `settings`.
fn pool_drawn(gpu: &Arc<GpuContext>, settings: RenderSettings, floor: Vec3) -> Harness {
    let mut harness = Harness::on(gpu.clone(), settings, SUN);
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, -0.4, 2.4), Vec3::new(0.0, -0.9, -0.5), Vec3::Y, FOV, 1.0, 0.05);
    harness.underwater = Some(CLEAR);
    harness.renderer.prewarm(&PipelineInventory { water: true, ..PipelineInventory::default() });
    let level = |x: (f32, f32), y: f32, z: (f32, f32)| {
        [Vec3::new(x.0, y, z.0), Vec3::new(x.0, y, z.1), Vec3::new(x.1, y, z.1), Vec3::new(x.1, y, z.0)]
    };
    harness.quad(level((-4.0, 4.0), -1.5, (-4.0, 4.0)), Vec3::Y, &glowing(floor));
    let wall = [
        Vec3::new(-2.0, -1.5, -1.6),
        Vec3::new(-0.2, -1.5, -1.6),
        Vec3::new(-0.2, 1.5, -1.6),
        Vec3::new(-2.0, 1.5, -1.6),
    ];
    harness.quad(wall, Vec3::Z, &glowing(floor));
    harness.quad(level((0.0, 4.0), 1.0, (-1.0, 8.0)), Vec3::Y, &glowing(floor));
    harness
}

/// How much brighter each of `points` is in `lit` than in `plain`: 1 the same.
fn gains(lit: &Frame, plain: &Frame, points: &[Vec3]) -> Vec<f32> {
    let seen = |at: Vec3| {
        let ndc = (lit.camera.proj * lit.camera.view).project_point3(at);
        assert!(ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0, "{at} is out of the view");
        lit.at(at).element_sum() / plain.at(at).element_sum().max(1e-4)
    };
    points.iter().map(|&at| seen(at)).collect()
}

/// A grid of points over `from`..`to`, an axis that doesn't change held.
fn grid(from: Vec3, to: Vec3) -> Vec<Vec3> {
    const SIDE: usize = 12;
    let mut points = Vec::new();
    for i in 0..SIDE {
        for j in 0..SIDE {
            let (u, v) = (i as f32 / (SIDE - 1) as f32, j as f32 / (SIDE - 1) as f32);
            points.push(from + (to - from) * Vec3::new(u, v, v));
        }
    }
    points
}

#[test]
#[ignore = "needs a GPU"]
fn a_dive_lights_what_the_sun_reaches_under_the_surface_and_nothing_else() {
    let gpu = context();
    let draw = |caustics, night| {
        let mut harness = pool(&gpu, caustics, Vec3::splat(0.2));
        harness.day_night = night;
        harness.settle(8)
    };
    let (plain, lit) = (draw(WaterCaustics::Off, 0.0), draw(WaterCaustics::Dive, 0.0));
    assert_eq!((plain.stats.water.dive_passes, lit.stats.water.dive_passes), (0, 1));
    // In lines: some of the floor well brighter, some as it was, and the whole by the pattern's mean.
    let lines = |name: &str, points: &[Vec3]| {
        let gains = gains(&lit, &plain, points);
        let mean = gains.iter().sum::<f32>() / gains.len() as f32;
        let (low, high) = gains.iter().fold((f32::MAX, 0.0_f32), |(low, high), &g| (low.min(g), high.max(g)));
        eprintln!("{name}: {low:.3} to {high:.3} times as bright, {mean:.3} in the mean");
        assert!(low > 0.98 && low < 1.1 && high > 1.35 && (1.05..1.6).contains(&mean), "{name}");
    };
    lines("the floor", &grid(Vec3::new(-0.8, -1.5, -1.3), Vec3::new(-0.2, -1.5, 0.6)));
    lines("the wall under the surface", &grid(Vec3::new(-1.6, -1.4, -1.6), Vec3::new(-0.4, -0.3, -1.6)));
    // Nothing in the roof's shadow, on the wall over the surface, or in the sky.
    let same = |name: &str, points: &[Vec3]| {
        for (point, gain) in points.iter().zip(gains(&lit, &plain, points)) {
            assert!((gain - 1.0).abs() < 0.02, "{name} at {point}: {gain}");
        }
    };
    same("the shadow", &grid(Vec3::new(0.2, -1.5, -1.3), Vec3::new(0.8, -1.5, 0.6)));
    same("over the surface", &grid(Vec3::new(-1.5, 0.15, -1.6), Vec3::new(-0.5, 0.5, -1.6)));
    same("the sky", &grid(Vec3::new(1.0, 12.0, -60.0), Vec3::new(8.0, 14.0, -60.0)));
    // At night, whose key is the moon's, the pass isn't taken and the frame is the same to the byte.
    let (plain, night) = (draw(WaterCaustics::Off, 1.0), draw(WaterCaustics::Dive, 1.0));
    assert_eq!(night.stats.water.dive_passes, 0);
    assert!(night.pixels == plain.pixels, "a night under water");
    // Nor after sunset, the moon already the key and high while the night is still coming in.
    let mut dusk = pool(&gpu, WaterCaustics::Dive, Vec3::splat(0.2));
    dusk.day_night = 0.7;
    dusk.celestial.sun.direction = Vec3::new(0.8, 0.6, 0.0);
    dusk.celestial.moon.direction = SUN.key_direction;
    assert_eq!(dusk.settle(2).stats.water.dive_passes, 0, "the moon gathers none");
}

/// Without MSAA the dive draws in the main pass (M6 H4b), beside its own depth or after the scene prepass's: no pass
/// of its own, the graph's passes as without it, and the main pass split in two only over the prepass's depth, whose
/// stencil its first render pass writes (with its own depth, nothing here splits it: no surface, no copy).
/// Under MSAA as well as temporal AA it draws in a pass of its own over the resolved scene, through the same
/// pipeline: the floor lit, the shadow and the sky as they were.
#[test]
#[ignore = "needs a GPU"]
fn a_dive_takes_a_pass_of_its_own_only_under_msaa() {
    let gpu = context();
    for (msaa, main_depth) in
        [(Msaa::Off, MainDepth::Own), (Msaa::Off, MainDepth::FromPrepass), (Msaa::X4, MainDepth::Own)]
    {
        let draw = |caustics| {
            let settings = RenderSettings { msaa, main_depth, ..drawing(caustics) };
            let mut harness = pool_drawn(&gpu, settings, Vec3::splat(0.2));
            let frame = harness.settle(8);
            (frame, harness.graph.stats().passes)
        };
        let ((plain, plain_passes), (lit, lit_passes)) =
            (draw(WaterCaustics::Off), draw(WaterCaustics::Dive));
        assert_eq!(
            (plain.stats.water.dive_passes, lit.stats.water.dive_passes),
            (0, 1),
            "{msaa:?} {main_depth:?}"
        );
        assert_eq!(lit.stats.main_depth, main_depth, "{msaa:?}: the main depth asked for is the one taken");
        assert_eq!(
            lit_passes,
            plain_passes + u32::from(msaa != Msaa::Off),
            "{msaa:?} {main_depth:?}: the graph's passes"
        );
        let split = u32::from(main_depth == MainDepth::FromPrepass);
        assert_eq!(
            (plain.stats.passes.main.split_render_passes, lit.stats.passes.main.split_render_passes),
            (0, split),
            "{msaa:?} {main_depth:?}: the main pass's render passes after its first"
        );
        let floor = gains(&lit, &plain, &grid(Vec3::new(-0.8, -1.5, -1.3), Vec3::new(-0.2, -1.5, 0.6)));
        let mean = floor.iter().sum::<f32>() / floor.len() as f32;
        assert!((1.05..1.6).contains(&mean), "{msaa:?} {main_depth:?}: the floor lit: {mean}");
        for (name, from, to) in [
            ("the shadow", Vec3::new(0.2, -1.5, -1.3), Vec3::new(0.8, -1.5, 0.6)),
            ("the sky", Vec3::new(1.0, 12.0, -60.0), Vec3::new(8.0, 14.0, -60.0)),
        ] {
            for gain in gains(&lit, &plain, &grid(from, to)) {
                assert!((gain - 1.0).abs() < 0.02, "{msaa:?} {main_depth:?}: {name}: {gain}");
            }
        }
    }
}

/// A storm takes the dive's caustics as it grows: half of them at half its share, and at a full one the pass isn't
/// taken and the frame is the same to the byte.
#[test]
#[ignore = "needs a GPU"]
fn a_storm_takes_the_dives_caustics_away() {
    let gpu = context();
    let draw = |caustics, sea| {
        let mut harness = pool(&gpu, caustics, Vec3::splat(0.2));
        harness.sea = sea;
        harness.settle(8)
    };
    // What the lines add to the sunlit floor's light in the mean.
    let adds = |sea: f32| {
        let (plain, lit) = (draw(WaterCaustics::Off, sea), draw(WaterCaustics::Dive, sea));
        assert_eq!(lit.stats.water.dive_passes, 1, "a sea at {sea}");
        let gains = gains(&lit, &plain, &grid(Vec3::new(-0.8, -1.5, -1.3), Vec3::new(-0.2, -1.5, 0.6)));
        gains.iter().sum::<f32>() / gains.len() as f32 - 1.0
    };
    let (clear, half, last) = (adds(0.5), adds(0.75), adds(0.98));
    eprintln!(
        "the floor gains {clear:.4} in fair weather, {half:.4} in half a storm, {last:.4} near a whole one"
    );
    assert!(
        clear > 0.05 && (half / clear - 0.5).abs() < 0.05 && last.abs() < 0.06 * clear,
        "{clear} {half} {last}"
    );
    let (plain, storm) = (draw(WaterCaustics::Off, 1.0), draw(WaterCaustics::Dive, 1.0));
    assert_eq!(storm.stats.water.dive_passes, 0);
    assert!(storm.pixels == plain.pixels, "a storm under water");
}

/// The caustics lie behind the frame's fog, as what they fall on does: in air's fog so thick the floor is all but gone
/// the lines are gone with it, and in half of it they're half as strong.
#[test]
#[ignore = "needs a GPU"]
fn a_dive_lies_behind_the_fog() {
    let gpu = context();
    let most = |density: f32| {
        let draw = |caustics| {
            let mut harness = pool(&gpu, caustics, Vec3::splat(0.2));
            harness.fog.near = FogLayer { color: Vec3::splat(0.3), density, start: 0.0 };
            harness.settle(8)
        };
        let (plain, lit) = (draw(WaterCaustics::Off), draw(WaterCaustics::Dive));
        assert_eq!(lit.stats.water.dive_passes, 1);
        let floor = grid(Vec3::new(-0.8, -1.5, -1.3), Vec3::new(-0.2, -1.5, 0.6));
        gains(&lit, &plain, &floor).into_iter().fold(0.0_f32, f32::max) - 1.0
    };
    let (clear, hazy, thick) = (most(0.0), most(0.25), most(2.0));
    eprintln!(
        "the floor's brightest line adds {clear:.3} in clear water, {hazy:.3} in haze, {thick:.3} in thick fog"
    );
    assert!(clear > 0.35 && thick < 0.03, "{clear} {thick}");
    // 2 to 4 m of it: 0.37 to 0.6 of the light behind it shows.
    assert!((0.3..0.75).contains(&(hazy / clear)), "{hazy} of {clear}");
}

/// The dive writes no alpha, which is post's character mask: with the world drained of colour and characters kept,
/// a character in the caustics keeps its colour as the floor beside it stays grey.
#[test]
#[ignore = "needs a GPU"]
fn a_dive_leaves_the_character_mask() {
    let gpu = context();
    let draw = |caustics| {
        let mut harness = pool(&gpu, caustics, Vec3::new(0.3, 0.1, 0.1));
        harness.character(Vec3::new(-0.7, -1.0, 0.0), 0.35, Vec3::new(0.1, 0.5, 0.1));
        harness.effects.desaturation =
            Desaturation { amount: 1.0, coverage: EffectCoverage::WORLD, ..Desaturation::NONE };
        harness.settle(8)
    };
    let (plain, lit) = (draw(WaterCaustics::Off), draw(WaterCaustics::Dive));
    assert_eq!(lit.stats.water.dive_passes, 1);
    for frame in [&plain, &lit] {
        let character = frame.at(Vec3::new(-0.7, -0.9, 0.35));
        assert!(character.y > 2.0 * character.x, "the character keeps its green: {character}");
        for point in grid(Vec3::new(-0.3, -1.5, -0.3), Vec3::new(-0.1, -1.5, 0.3)) {
            let floor = frame.at(point);
            assert!((floor.x - floor.y).abs() < 0.02, "the floor is grey: {floor}");
        }
    }
    assert!(lit.light() > plain.light() * 1.01, "the caustics drew");
}

/// Through the surface, from above: the lines on the bed of the water in the sun, none where a roof shades it, none
/// at night, and the pattern moving with the clock.
#[test]
#[ignore = "needs a GPU"]
fn the_bed_shows_the_caustics_through_the_surface() {
    let gpu = context();
    // From +x: the roof stands out of the view and shades the water past x = 0.
    let light = Light { key_direction: Vec3::new(-0.6, -0.8, 0.0), sky: Vec3::ZERO, ..SUN };
    let draw = |caustics, night: f32, time: f64| {
        let mut harness = Harness::on(gpu.clone(), drawing(caustics), light);
        harness.day_night = night;
        harness.time = time;
        let roof = [
            Vec3::new(1.5, 2.0, -6.0),
            Vec3::new(1.5, 2.0, 6.0),
            Vec3::new(9.0, 2.0, 6.0),
            Vec3::new(9.0, 2.0, -6.0),
        ];
        harness.quad(roof, Vec3::Y, &glowing(Vec3::ZERO));
        let material = harness.material(&WaterMaterial { clear_depth: 4.0, ..still() });
        // 0.6 m deep everywhere, far from the shore.
        harness.lake(&Lake::new([(19, 200); 4], 4), Some(material));
        harness.settle(8)
    };
    let sunlit = grid(Vec3::new(-1.7, 0.0, -1.7), Vec3::new(-0.3, 0.0, 1.7));
    let shaded = grid(Vec3::new(0.3, 0.0, -1.7), Vec3::new(1.7, 0.0, 1.7));
    let added = |lit: &Frame, plain: &Frame, points: &[Vec3]| -> Vec<f32> {
        points.iter().map(|&at| (lit.at(at) - plain.at(at)).max_element()).collect()
    };
    let (plain, lit) = (draw(WaterCaustics::Off, 0.0, 0.0), draw(WaterCaustics::Surface, 0.0, 0.0));
    assert_eq!(lit.stats.water.dive_passes, 0, "the camera is over the water");
    let sun = added(&lit, &plain, &sunlit);
    let (least, most) = sun.iter().fold((f32::MAX, 0.0_f32), |(a, b), &v| (a.min(v), b.max(v)));
    eprintln!("the sunlit bed gains {least:.3} to {most:.3}");
    assert!(least < 0.02 && most > 0.06, "lines, not a glow: {least} to {most}");
    let shade = added(&lit, &plain, &shaded);
    assert!(shade.iter().all(|&gain| gain.abs() < 0.01), "none in the shade: {shade:?}");
    let later = draw(WaterCaustics::Surface, 0.0, 2.0);
    let moved = sunlit.iter().filter(|&&at| (later.at(at) - lit.at(at)).abs().max_element() > 0.03).count();
    assert!(moved > sunlit.len() / 10, "{moved} of {} points moved in two seconds", sunlit.len());
    let (plain, night) = (draw(WaterCaustics::Off, 1.0, 0.0), draw(WaterCaustics::Surface, 1.0, 0.0));
    let dark = added(&night, &plain, &sunlit);
    assert!(dark.iter().all(|&gain| gain.abs() < 0.004), "none at night: {dark:?}");
}

/// A dive on every shipped tier whose load declared water, with the bend the stage lays on the desktops, builds
/// nothing: the pass and the bends come with the load. On the desktops alone, and only with the camera under.
#[test]
#[ignore = "needs a GPU"]
fn a_dive_builds_no_pipeline_on_any_tier() {
    let gpu = context();
    for tier in TierTable::shipped().tiers() {
        let desktop = matches!(tier.id, TierId::DesktopHigh | TierId::DesktopLow);
        let mut harness = declared(&gpu, tier.render_settings());
        let above = harness.settle(3);
        assert_eq!(above.stats.water.dive_passes, 0, "{:?}", tier.id);
        assert!(!above.stats.fog.underwater);
        dive(&mut harness, desktop);
        let under = harness.settle(3);
        assert!(under.stats.fog.underwater, "{:?}", tier.id);
        assert_eq!(under.stats.water.dive_passes, u32::from(desktop), "{:?}", tier.id);
        assert_eq!(under.stats.vfx.distortions, u32::from(desktop), "{:?}: the bend", tier.id);
        eprintln!("{:?}: light {} over the water, {} under", tier.id, above.light(), under.light());
        // Lit by day under the surface (M6 H8a), as brightly as over it or more: never black.
        assert!(under.light() > 100.0 && under.light() < 2.0 * above.light(), "{:?}", tier.id);
        assert_eq!(
            under.stats.pipelines.first_use_builds, above.stats.pipelines.first_use_builds,
            "{:?}: nothing built by the dive",
            tier.id
        );
        assert_eq!(under.stats.post.first_use_builds, above.stats.post.first_use_builds, "{:?}", tier.id);
        assert_eq!(under.stats.water.pipelines, above.stats.water.pipelines, "{:?}", tier.id);
    }
}

/// A tier change in place under water brings the dive's pipelines, from a phone's tier, which has none, and between
/// the desktops': the new tier's frames under water build nothing.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_under_water_brings_the_dive() {
    let gpu = context();
    let tiers = TierTable::shipped();
    let of = |id: TierId| {
        tiers.tiers().iter().find(|tier| tier.id == id).expect("a shipped tier").render_settings()
    };
    for (from, to) in [
        (TierId::MobileHigh, TierId::DesktopHigh),
        (TierId::DesktopHigh, TierId::DesktopLow),
        (TierId::DesktopLow, TierId::MobileLow),
    ] {
        let desktop = |id: TierId| matches!(id, TierId::DesktopHigh | TierId::DesktopLow);
        let mut harness = declared(&gpu, of(from));
        dive(&mut harness, desktop(from));
        let before = harness.settle(3);
        assert_eq!(before.stats.water.dive_passes, u32::from(desktop(from)), "{from:?}");
        harness.change_tier(of(to));
        let builds = harness.renderer.stats().pipelines.first_use_builds;
        dive(&mut harness, desktop(to));
        let after = harness.settle(3);
        assert_eq!(after.stats.water.dive_passes, u32::from(desktop(to)), "{from:?} to {to:?}");
        assert_eq!(after.stats.pipelines.first_use_builds, builds, "{from:?} to {to:?}: nothing built");
        assert_eq!(after.stats.pipelines.frame_thread_builds, 0, "{from:?} to {to:?}");
    }
}

/// A load without water makes none of it on a tier that dives: no pipeline of the water's or the bends', no pass.
#[test]
#[ignore = "needs a GPU"]
fn a_load_without_water_makes_no_dive() {
    let gpu = context();
    let mut harness = Harness::on(gpu, TierTable::shipped().tiers()[0].render_settings(), SUN);
    harness.renderer.prewarm(&PipelineInventory::default());
    harness.floor(-1.5, 4.0, (-4.0, 4.0));
    let dry = harness.settle(3).stats;
    assert_eq!((dry.water.pipelines, dry.water.dive_passes), (0, 0));
    assert_eq!(dry.vfx.pipelines, 0, "no bends");
}

/// A tier's renderer whose load declared water, a lake and its bed in it.
fn declared(gpu: &Arc<GpuContext>, settings: RenderSettings) -> Harness {
    let mut harness = Harness::on(gpu.clone(), settings, SUN);
    harness.renderer.prewarm(&PipelineInventory { water: true, ..PipelineInventory::default() });
    harness.lake(&Lake::new(OPEN, 4), None);
    harness.floor(-1.5, 4.0, (-4.0, 4.0));
    harness
}

/// Puts the camera under the water, looking along its bed, with a bend over the view where `bends`.
fn dive(harness: &mut Harness, bends: bool) {
    let eye = Vec3::new(0.0, -0.8, 1.5);
    harness.camera = CameraData::look_at(eye, Vec3::new(0.0, -1.2, -1.0), Vec3::Y, FOV, 1.0, 0.05);
    harness.underwater = Some(CLEAR);
    let mesh = VfxMesh {
        shape: VfxMeshShape::Card,
        position: eye - Vec3::Z * 1.6,
        rotation: glam::Quat::IDENTITY,
        scale: Vec3::splat(4.0),
        color: Vec3::ZERO,
        alpha: 1.0,
        additive: 0.0,
        soft: 0.5,
        fog: 0.0,
        pattern: VfxPattern::Noise,
        tiling: Vec2::ONE,
        scroll: Vec2::ZERO,
        erosion: None,
        flipbook: None,
    };
    harness.bend = bends.then_some(VfxDistortion { mesh, bend: VfxBend::Shimmer, strength: 0.003 });
}

/// The water program's files, in its order.
const WATER: [ShaderFile; 11] = [
    ShaderFile::Frame,
    ShaderFile::Materials,
    ShaderFile::Lights,
    ShaderFile::Ambient,
    ShaderFile::ProbeFaces,
    ShaderFile::Reflections,
    ShaderFile::Rings,
    ShaderFile::Waves,
    ShaderFile::OceanGrid,
    ShaderFile::WaterCaustics,
    ShaderFile::Water,
];

/// The pattern's mean over the plane is `CAUSTIC_MEAN` from a footprint of nothing to one past which only the mean
/// is left, so a bed is as bright far off as near; and its contrast only falls on the way.
#[test]
#[ignore = "needs a GPU"]
fn the_caustics_keep_their_mean_as_the_footprint_grows() {
    /// `CAUSTIC_MEAN`.
    const MEAN: f32 = 0.175;
    let mut before = f32::MAX;
    for footprint in [0.0_f32, 0.015, 0.03, 0.06, 0.12, 1.0] {
        let values = pattern(footprint);
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        let spread = (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / values.len() as f32).sqrt();
        eprintln!("{footprint} m: mean {mean:.4}, spread {spread:.4}");
        assert!((mean - MEAN).abs() < 0.012, "{footprint} m: {mean}");
        assert!(spread <= before + 1e-3, "{footprint} m: {spread} after {before}");
        before = spread;
    }
    assert!(before < 1e-3, "only the mean is left: {before}");
}

/// Running water's caustics never jump where a phase of its ride starts over, whatever the current's speed, down to
/// water all but at rest: a frame changes each place by no more than the pattern passing over it would.
#[test]
#[ignore = "needs a GPU"]
fn running_caustics_never_jump() {
    // A column a frame: 256 frames at 60 a second, past a whole cycle of 4 s.
    let ride = "let ride = water_caustic_ride(f32(id.x) / 60.0, 0.25, GIVEN, 0.13);";
    for speed in [0.0_f32, 0.0002, 0.0005, 0.001, 0.002, 0.01, 0.05, 0.3, 1.5] {
        // Where the ride stands (the first row, metres) and how much of the lines shows there (the second).
        let values = sampled(&format!("{ride}\n    let value = select(ride.y, ride.x, id.y == 0u);"), speed);
        let (at, rest) = values.split_at(ACROSS as usize);
        let shown = &rest[..ACROSS as usize];
        let mut jump = 0.0_f32;
        for frame in 1..ACROSS as usize {
            // What it moves past its own travel is a phase starting over. The lines' steepest edges are about 4 mm
            // wide, so that is the share of the light a jump can change, by as much of the lines as shows.
            let over = ((at[frame] - at[frame - 1]).abs() - speed / 60.0 * 1.01).max(0.0);
            jump = jump.max((over / 0.004).min(1.0) * shown[frame].max(shown[frame - 1]));
        }
        assert!(jump < 0.25, "{speed} m/s: {jump}");
        if speed == 0.0 {
            // Water at rest keeps its net whole: no contrast coming and going with the phases.
            assert!(shown.iter().all(|&shown| shown == 1.0), "at rest: {shown:?}");
        }
    }
    // And in the light itself, a row a place, where the water is too slow for its own travel to show in a frame.
    for speed in [0.0002_f32, 0.0005, 0.001, 0.002, 0.004, 0.01] {
        let values = sampled(
            &format!(
                "{ride}
    let bed = vec2<f32>(f32(id.y) * 0.173 - ride.x, f32(id.y) * 0.0311);
    let value = mix(CAUSTIC_MEAN, caustic_pattern(bed, 0.0), ride.y);"
            ),
            speed,
        );
        let step = values
            .as_chunks::<{ ACROSS as usize }>()
            .0
            .iter()
            .flat_map(|place| place.windows(2).map(|pair| (pair[1] - pair[0]).abs()))
            .fold(0.0_f32, f32::max);
        assert!(step < 0.12, "{speed} m/s: {step}");
    }
}

/// Running water's lines go out where a phase of their ride gives way, and never more than twice a second, down to
/// the shortest cycle a material may set, a quarter of a second (`flow.cycle`).
#[test]
#[ignore = "needs a GPU"]
fn running_caustics_never_blink_fast() {
    for (cycle, most) in [(0.25_f32, 2.0_f32), (0.5, 2.0), (1.0, 2.0), (2.0, 1.0), (16.0, 0.125)] {
        // A column a frame at 60 a second, and the rows one after the other: 256 times 256 frames, 18 minutes.
        let shown = sampled(
            "let frames = f32(id.y * 256u + id.x);
    let value = water_caustic_ride(frames / 60.0, GIVEN, 1.0, 0.13).y;",
            1.0 / cycle,
        );
        let dips = shown.windows(3).filter(|at| at[1] < 0.2 && at[1] < at[0] && at[1] <= at[2]).count();
        let seconds = shown.len() as f32 / 60.0;
        let rate = dips as f32 / seconds;
        assert!((rate - most).abs() < 0.02 * most + 1.0 / seconds, "a cycle of {cycle} s: {rate} a second");
    }
}

/// `caustic_pattern` over 40 m by 40 m at the clock's start, `footprint` metres a pixel.
fn pattern(footprint: f32) -> Vec<f32> {
    sampled(
        "let ground = (vec2<f32>(id.xy) + 0.37) * (40.0 / 256.0);
    let value = caustic_pattern(ground, GIVEN);",
        footprint,
    )
}

/// How many values [`sampled`] takes each way.
const ACROSS: u32 = 256;

/// What `body`, WGSL over `id` and `GIVEN` that sets `value`, gives in the water's program at each of [`ACROSS`] by
/// [`ACROSS`] points, the frame's uniforms all 0: the clock's start.
fn sampled(body: &str, given: f32) -> Vec<f32> {
    let gpu = context();
    let source = format!(
        "{}
@group(3) @binding(1) var<storage, read_write> results: array<f32>;
override GIVEN: f32 = 0.0;
@compute @workgroup_size(8, 8)
fn cs_caustics(@builtin(global_invocation_id) id: vec3<u32>) {{
    // Kept in the layout whatever the body reads.
    _ = frame.time.x;
    {body}
    results[id.y * {ACROSS}u + id.x] = value;
}}
",
        ShaderFile::join_compiled_in(&WATER),
    );
    let device = gpu.device();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("caustics sampler"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("caustics sampler"),
        layout: None,
        module: &module,
        entry_point: Some("cs_caustics"),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants: &[("GIVEN", f64::from(given))],
            ..Default::default()
        },
        cache: None,
    });
    let buffer = |size: u64, usage| {
        device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false })
    };
    let size = u64::from(ACROSS * ACROSS) * 4;
    // As large as every device takes.
    let frame = buffer(16_384, wgpu::BufferUsages::UNIFORM);
    let results = buffer(size, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let read = buffer(size, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
    let group = |index: u32, binding: u32, buffer: &wgpu::Buffer| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(index),
            entries: &[wgpu::BindGroupEntry { binding, resource: buffer.as_entire_binding() }],
        })
    };
    let (uniforms, outputs) = (group(0, 0, &frame), group(3, 1, &results));
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &uniforms, &[]);
        pass.set_bind_group(3, &outputs, &[]);
        pass.dispatch_workgroups(ACROSS / 8, ACROSS / 8, 1);
    }
    encoder.copy_buffer_to_buffer(&results, 0, &read, 0, size);
    gpu.queue().submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let values = bytemuck::pod_collect_to_vec(&read.get_mapped_range(..).expect("mapped")[..]);
    read.unmap();
    values
}
