//! Falling rain and snow (M6 W6): a declared pipeline means the first rainy frame builds nothing; a dry frame
//! adds no pass and draws nothing; under temporal AA rain draws after the resolve, never into the history, so
//! the frame after it stops is byte for byte a frame that never saw it; and a tier change in place draws it as
//! the new tier does. Hail and dust, the curl, the draughts and the far sheets (M6 Y5): each kind draws in the
//! one draw and W6's arm draws neither; calm air curls nothing, so rain and snow draw as W6's arm draws them;
//! turbulence curls and a draught pushes where the tier's GPU takes volumes; a layer's sheets are instances
//! of its draw, under its drops, collapse under the shelter and move with the wind; hail falls over ground
//! near and far below. Every layer's sheets draw under every layer's drops (M6 Y6). After the resolve the sheets draw
//! fused, a group of three an instance, as the quads drew them to within a code, and every draw there shares one
//! render pass, to the byte (M6 Y5c). Their streaks read from the kind's table draw the hashed frame, to the byte
//! (M6 Y5e). Run with
//! `cargo test -p sapphire_render --test gpu precipitation:: -- --ignored --test-threads=1`.
//!
//! Over [`vfx`](super::vfx)'s harness: a flat grey sky, the camera at the origin looking down -Z.

use std::sync::Arc;

use glam::Vec3;
use sapphire_look::{Precipitation, PrecipitationKind, Wind, WindField, WindVolume};
use sapphire_render::precipitation::encode_height;
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::{
    AfterResolvePasses, Beam, Fog, FogLayer, FramePacket, HeightFog, PipelineInventory, PrecipitationKinds,
    PrecipitationSettings, RenderSettings, SheetStreaks, ShelterMap, Underwater, WindSettings,
};

use super::vfx::{Harness, flat_settings, paths, temporal_settings};

/// Rain at its heaviest, as the kind's authored look.
const RAIN: Precipitation =
    Precipitation { kind: PrecipitationKind::Rain, density: 1.0, size: 1.0, speed: 1.0 };

fn rain(packet: &mut FramePacket) {
    packet.precipitation.layers[0] = Some(RAIN);
}

/// The pixels two frames differ in.
fn differing(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

#[test]
#[ignore = "needs a GPU"]
fn a_declared_pipeline_builds_nothing_at_the_first_rain() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.add_wall(-5.0, Vec3::new(0.05, 0.1, 0.05));
        harness.render(|_| {});
        let before = harness.render_pipelines();
        assert_eq!(harness.renderer.stats().precipitation.pipelines, 0, "{path}: nothing until declared");
        let built = harness
            .renderer
            .prewarm(&PipelineInventory { precipitation: true, ..PipelineInventory::default() });
        assert!(built > 0, "{path}: the declaration builds the pipeline");
        let declared = harness.render_pipelines();
        assert!(declared > before, "{path}");
        let builds = harness.renderer.stats().pipelines.first_use_builds;
        harness.render(rain);
        let stats = harness.renderer.stats();
        // After the resolve the far sheets draw fused, through a second pipeline (M6 Y5c).
        let pipelines = if settings.temporal { 2 } else { 1 };
        assert_eq!(stats.precipitation.pipelines, pipelines, "{path}: the declared ones");
        assert_eq!(harness.render_pipelines(), declared, "{path}: none at the first rainy frame");
        assert_eq!(stats.pipelines.first_use_builds, builds, "{path}: and no first use");
        assert!(stats.precipitation.drops > 0 && stats.precipitation.layers == 1, "{path}: {stats:?}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_dry_frame_adds_no_pass_and_draws_nothing() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.add_wall(-5.0, Vec3::new(0.05, 0.1, 0.05));
        for _ in 0..2 {
            harness.render(|_| {});
        }
        let (pipelines, passes) = (harness.render_pipelines(), harness.graph.stats().passes);
        let dry = harness.render(|_| {});
        assert_eq!(harness.graph.stats().passes, passes, "{path}: no pass");
        assert_eq!(harness.render_pipelines(), pipelines, "{path}: no pipeline");
        let stats = harness.renderer.stats().precipitation;
        assert_eq!((stats.layers, stats.drops, stats.passes, stats.pipelines), (0, 0, 0, 0), "{path}");

        let wet = harness.render(rain);
        // A pass of its own only after the resolve; without temporal AA it draws at the main pass's end.
        let stats = harness.renderer.stats().precipitation;
        assert!(stats.drops > 0, "{path}: rain draws");
        assert_eq!(stats.passes, u32::from(settings.temporal), "{path}: its passes");
        assert!(differing(&wet.pixels, &dry.pixels) > 0, "{path}: and shows");
        // Dry again: no pass. Without temporal AA, the frame as it was; with it, the history keeps settling
        // frame to frame, so that it never held the rain is the next test's, beside a renderer that saw none.
        let again = harness.render(|_| {});
        assert_eq!(harness.renderer.stats().precipitation.passes, 0, "{path}");
        assert_eq!(harness.graph.stats().passes, passes, "{path}: no pass again");
        if !settings.temporal {
            assert_eq!(differing(&again.pixels, &dry.pixels), 0, "{path}");
        }
    }
}

/// Rain under temporal AA draws after the resolve, so the history never holds a drop: once it stops, the frame
/// is byte for byte what a renderer that never saw rain shows.
#[test]
#[ignore = "needs a GPU"]
fn rain_under_temporal_aa_leaves_the_history_untouched() {
    let wall = Vec3::new(0.05, 0.1, 0.05);
    let mut clean = Harness::new(temporal_settings());
    let mut rained = Harness::new(temporal_settings());
    clean.add_wall(-5.0, wall);
    rained.add_wall(-5.0, wall);
    let mut shown = 0;
    for _ in 0..6 {
        let a = clean.render(|_| {});
        let b = rained.render(rain);
        shown = shown.max(differing(&a.pixels, &b.pixels));
    }
    assert!(shown > 0, "the rain showed");
    for _ in 0..3 {
        let (a, b) = (clean.render(|_| {}), rained.render(|_| {}));
        assert_eq!(differing(&a.pixels, &b.pixels), 0, "the frames after the rain");
    }
}

/// A tier change in place builds the rain's pass for the new tier (M6 W6), off the frame: from one with temporal
/// AA to one without, it draws at the main pass's end, byte for byte as a renderer made at that tier does, where
/// the pass it had drew after a resolve the new tier hasn't got; and back, after the resolve again. No frame after
/// either change builds a pipeline.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_in_place_draws_the_rain_as_the_new_tier_does() {
    let wall = Vec3::new(0.05, 0.1, 0.05);
    let declared = PipelineInventory { precipitation: true, ..PipelineInventory::default() };
    let mut changed = Harness::new(temporal_settings());
    let mut made = Harness::new(flat_settings());
    for harness in [&mut changed, &mut made] {
        harness.add_wall(-5.0, wall);
        harness.renderer.prewarm(&declared);
        harness.render(rain);
    }
    changed.change_tier(flat_settings());
    let builds = changed.renderer.stats().pipelines.first_use_builds;
    for _ in 0..2 {
        let (a, b) = (changed.render(rain), made.render(rain));
        assert_eq!(differing(&a.pixels, &b.pixels), 0, "drawn as the tier without temporal AA draws it");
    }
    let stats = changed.renderer.stats();
    assert_eq!(stats.precipitation.passes, 0, "at the main pass's end");
    assert!(stats.precipitation.drops > 0, "{stats:?}");
    assert_eq!(stats.pipelines.first_use_builds, builds, "nothing built on a frame");

    changed.change_tier(temporal_settings());
    changed.render(rain);
    let stats = changed.renderer.stats();
    assert_eq!(stats.precipitation.passes, 1, "after the resolve again");
    assert_eq!(stats.pipelines.first_use_builds, builds, "nothing built on a frame");
}

/// A layer of `kind` at `density`, as the kind's authored look.
fn falling(kind: PrecipitationKind, density: f32) -> Precipitation {
    Precipitation { kind, density, size: 1.0, speed: 1.0 }
}

/// `settings` drawing `kinds`, with `far_sheets` a layer.
fn storm(settings: RenderSettings, kinds: PrecipitationKinds, far_sheets: u32) -> RenderSettings {
    let precipitation = PrecipitationSettings { kinds, far_sheets, ..settings.precipitation };
    RenderSettings { precipitation, ..settings }
}

/// A frame 3 s into the weather, `layer` falling in `wind`, past `shelter`.
fn weather(
    layer: Precipitation,
    wind: WindField,
    shelter: Option<&Arc<ShelterMap>>,
) -> impl FnOnce(&mut FramePacket) {
    let shelter = shelter.cloned();
    move |packet| {
        packet.time_seconds = 3.0;
        packet.wind = wind;
        packet.precipitation.layers[0] = Some(layer);
        packet.precipitation.shelter = shelter;
    }
}

/// The air with no turbulence and no volume.
fn calm() -> WindField {
    WindField::new(Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.0 })
}

/// The pixels two frames differ in, in the view's top two fifths: well above the horizon of the level camera.
fn differing_above(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    let top = a.len() * 2 / 5;
    differing(&a[..top], &b[..top])
}

/// M6 Y5: hail and dust draw in the one draw, each its own look; the `RainSnow` arm, W6's draw, draws neither,
/// and its frame is a dry frame's. Hail hops off a floor only where the tier splashes, and over the floor it
/// still falls: with hops off the stones in the air above it draw as they do with no shelter at all, and with
/// hops on at least half of them do, and all of them over ground below the box.
#[test]
#[ignore = "needs a GPU"]
fn hail_and_dust_draw_and_the_w6_arm_draws_neither() {
    let floor = Arc::new(floor_at(-1.0));
    for (path, settings) in paths() {
        let mut all = Harness::new(storm(settings, PrecipitationKinds::All, 0));
        let mut w6 = Harness::new(storm(settings, PrecipitationKinds::RainSnow, 0));
        let dry = w6.render(weather(falling(PrecipitationKind::Rain, 0.0), calm(), None));
        let mut drawn = Vec::new();
        for kind in [PrecipitationKind::Hail, PrecipitationKind::Dust] {
            let frame = all.render(weather(falling(kind, 1.0), calm(), None));
            let stats = all.renderer.stats().precipitation;
            assert_eq!((stats.layers, stats.drops, stats.pipelines), (1, 8_000, 1), "{path}: {kind:?}");
            assert!(differing(&frame.pixels, &dry.pixels) > 0, "{path}: {kind:?} shows");
            drawn.push(frame);

            let none = w6.render(weather(falling(kind, 1.0), calm(), None));
            assert_eq!(w6.renderer.stats().precipitation.drops, 0, "{path}: {kind:?} under the W6 arm");
            assert_eq!(differing(&none.pixels, &dry.pixels), 0, "{path}: {kind:?} draws nothing");
        }
        assert!(differing(&drawn[0].pixels, &drawn[1].pixels) > 0, "{path}: hail and dust look apart");

        // Over a floor 1 m below the eye, hail hops where the tier splashes and only there.
        let hail = falling(PrecipitationKind::Hail, 1.0);
        let hopping = all.render(weather(hail, calm(), Some(&floor)));
        let quiet = PrecipitationSettings { splashes: false, ..settings.precipitation };
        // The floor's frame and the open air's are each a fresh renderer's first, so they stand at the same place
        // in temporal AA's history: on lavapipe a second frame's resolve differs from a first's below a code value,
        // which tips 25 of the stones' pixels by one, with no floor at all (line 41's CI).
        let still = || {
            Harness::new(storm(
                RenderSettings { precipitation: quiet, ..settings },
                PrecipitationKinds::All,
                0,
            ))
        };
        let landed = still().render(weather(hail, calm(), Some(&floor)));
        assert!(differing(&hopping.pixels, &landed.pixels) > 0, "{path}: the hops show");
        let open = still().render(weather(hail, calm(), None));
        let in_air = differing_above(&open.pixels, &dry.pixels);
        assert!(in_air > 0, "{path}: hail in the air");
        assert_eq!(differing_above(&landed.pixels, &open.pixels), 0, "{path}: hail falls over a floor");
        assert!(differing_above(&hopping.pixels, &dry.pixels) * 2 > in_air, "{path}: and while it hops");

        // Over ground 10 m down, under the box's floor, no hop would show, so none takes a stone's place: the
        // air above the horizon is the frame with no shelter's, hops on.
        let deep = Arc::new(floor_at(-10.0));
        let below = all.render(weather(hail, calm(), Some(&deep)));
        let unsheltered = all.render(weather(hail, calm(), None));
        assert_eq!(
            differing_above(&below.pixels, &unsheltered.pixels),
            0,
            "{path}: hail falls over ground far below"
        );
    }
}

/// M6 Y5 (a fix after its review): a far sheet's pattern moves with the wind. Snow's one sheet, alone (the frame with
/// it less the frame without), drawn twice in a wind toward +X a second and a half apart, inside one carry's fuller
/// half: the shift that best lines the two up is toward screen right, +X, by about the carry's 3.6 m at the sheet's
/// 67 m.
#[test]
#[ignore = "needs a GPU"]
fn a_far_sheet_moves_with_the_wind() {
    const SIZE: u32 = 384;
    let snow = falling(PrecipitationKind::Snow, 1.0);
    let mut with = Harness::sized(storm(flat_settings(), PrecipitationKinds::All, 1), (SIZE, SIZE));
    let mut without = Harness::sized(storm(flat_settings(), PrecipitationKinds::All, 0), (SIZE, SIZE));
    // Snow's carry is 2.5 m/s in this wind (its drift, 2.5), a saw 4.8 s: from 0.35 to 0.65 of the first carry's
    // saw. If snow's drift moves (Y6), re-pick the two times so the first carry's shares stay about ½.
    let mut sheet = |time: f64| -> Vec<f32> {
        let at = |packet: &mut FramePacket| {
            packet.time_seconds = time;
            packet.wind = calm();
            packet.precipitation.layers[0] = Some(snow);
        };
        let (a, b) = (with.render(at), without.render(at));
        let alone: Vec<f32> = a
            .pixels
            .iter()
            .zip(&b.pixels)
            .map(|(a, b)| (0..3).map(|c| f32::from(a[c]) - f32::from(b[c])).sum::<f32>())
            .collect();
        // Its change across, so the sheet's fades (up it and over its whole width) don't pull the match to 0.
        let side = SIZE as usize;
        (0..alone.len())
            .map(|i| if i % side == 0 || i % side == side - 1 { 0.0 } else { alone[i + 1] - alone[i - 1] })
            .collect()
    };
    let (before, after) = (sheet(1.68), sheet(3.12));
    assert!(before.iter().filter(|v| v.abs() > 0.0).count() > 1_000, "the sheet's pattern shows");
    let side = SIZE as i32;
    let at = |image: &[f32], x: i32, y: i32| image[(y * side + x) as usize];
    let mut best = (f32::MIN, 0, 0);
    for dx in -20..=20 {
        for dy in -10..=10 {
            let mut score = 0.0;
            for y in 12..side - 12 {
                for x in 24..side - 24 {
                    score += at(&before, x, y) * at(&after, x + dx, y + dy);
                }
            }
            if score > best.0 {
                best = (score, dx, dy);
            }
        }
    }
    let (_, dx, dy) = best;
    assert!(
        (5..=16).contains(&dx),
        "the pattern moved {dx} px across, {dy} down: with the wind is +10 or so"
    );
}

/// M6 Y5 (a fix after its review): a layer's drops blend over its far sheets, as the nearer over the farther. Snow and
/// its one sheet in a red fog, which takes all of the sky, three quarters of the sheet at 67 m and little of the near
/// flakes' white: where a flake covers the sky, the sheet behind it changes the pixel by no more than it changes the
/// open sky (drawn after the drops, it veiled them, and moved a flake's pixel by 31 levels to the sky's 5).
#[test]
#[ignore = "needs a GPU"]
fn the_drops_blend_over_their_far_sheets() {
    let fog = Fog {
        near: FogLayer { color: Vec3::new(0.8, 0.05, 0.05), density: 0.02, start: 2.0 },
        far: FogLayer::default(),
        height: HeightFog::default(),
        sun_inscatter: Vec3::ZERO,
        characters: 1.0,
    };
    let snow = falling(PrecipitationKind::Snow, 1.0);
    for (path, settings) in paths() {
        let mut with = Harness::new(storm(settings, PrecipitationKinds::All, 1));
        let mut without = Harness::new(storm(settings, PrecipitationKinds::All, 0));
        let at = |layer: Precipitation| {
            move |packet: &mut FramePacket| {
                packet.time_seconds = 3.0;
                packet.wind = calm();
                packet.fog = fog;
                packet.precipitation.layers[0] = Some(layer);
            }
        };
        let dry = without.render(at(falling(PrecipitationKind::Snow, 0.0))).pixels;
        let (veiled, bare) = (with.render(at(snow)).pixels, without.render(at(snow)).pixels);
        let apart = |a: &[u8; 4], b: &[u8; 4]| (0..3).map(|c| a[c].abs_diff(b[c]) as u32).sum::<u32>();
        // What the sheet does to the open sky, at its most, and to a pixel a flake covers well.
        let (mut sky, mut flake, mut flakes) = (0, 0, 0);
        for ((v, b), d) in veiled.iter().zip(&bare).zip(&dry) {
            if b == d {
                sky = sky.max(apart(v, b));
            } else if apart(b, d) >= 90 {
                flake = flake.max(apart(v, b));
                flakes += 1;
            }
        }
        assert!(sky >= 3 && flakes >= 20, "{path}: the sheet shows ({sky}) over {flakes} near flakes");
        assert!(flake <= sky + 3, "{path}: a flake's pixel moved by {flake}, the open sky by {sky}");
    }
}

/// M6 Y6 (as Y5's review found): every layer's far sheets draw before any layer's drops, so in a blend of two kinds
/// the later layer's sheets never veil the earlier layer's drops. Blizzard into sandstorm at its midpoint (snow
/// at half its density, size and speed, then dust at half its), Desktop-High's three sheets a layer, in the red
/// fog of the test above: where a snow flake covers the sky and no mote covers the flake, both layers' sheets
/// change the pixel by no more than they change the open sky. Drawn a layer at a time, dust's sheets over the
/// snow's flakes, they moved a flake's pixel by 32 levels to the sky's 9 and took 14% of the flakes' contrast
/// against the sky (103 levels to 89; the main pass, Apple M5 Max). Every layer's sheets first, they move it by 6
/// and take none.
#[test]
#[ignore = "needs a GPU"]
fn a_later_layers_sheets_never_veil_an_earlier_layers_drops() {
    let fog = Fog {
        near: FogLayer { color: Vec3::new(0.8, 0.05, 0.05), density: 0.02, start: 2.0 },
        far: FogLayer::default(),
        height: HeightFog::default(),
        sun_inscatter: Vec3::ZERO,
        characters: 1.0,
    };
    // Snow (density 0.5, size 1.1, speed 1.6) and dust (0.45, 1.0, 1.4): about half the density of the presets'
    // blizzard (1.0, its flakes 1.5 since M6 Y6, 1.6) and sandstorm (0.9, 1.0, 1.4). The order hangs on no size.
    let snow = Precipitation { kind: PrecipitationKind::Snow, density: 0.5, size: 1.1, speed: 1.6 };
    let dust = Precipitation { kind: PrecipitationKind::Dust, density: 0.45, size: 1.0, speed: 1.4 };
    for (path, settings) in paths() {
        let mut with = Harness::new(storm(settings, PrecipitationKinds::All, 3));
        let mut without = Harness::new(storm(settings, PrecipitationKinds::All, 0));
        let at = |layers: [Option<Precipitation>; 2]| {
            move |packet: &mut FramePacket| {
                packet.time_seconds = 3.0;
                packet.wind = calm();
                packet.fog = fog;
                packet.precipitation.layers[..2].copy_from_slice(&layers);
            }
        };
        let dry = without.render(at([None, None])).pixels;
        let flakes_alone = without.render(at([Some(snow), None])).pixels;
        let (veiled, bare) = (
            with.render(at([Some(snow), Some(dust)])).pixels,
            without.render(at([Some(snow), Some(dust)])).pixels,
        );
        assert_eq!(with.renderer.stats().precipitation.sheets, 6, "{path}: three sheets a layer");
        let apart = |a: &[u8; 4], b: &[u8; 4]| (0..3).map(|c| a[c].abs_diff(b[c]) as u32).sum::<u32>();
        // What the sheets do to the open sky, at their most, and to a pixel a snow flake covers well with no
        // mote over it.
        let (mut sky, mut flake, mut flakes) = (0, 0, 0);
        for (((v, b), d), f) in veiled.iter().zip(&bare).zip(&dry).zip(&flakes_alone) {
            if b == d {
                sky = sky.max(apart(v, b));
            } else if b == f && apart(f, d) >= 90 {
                flake = flake.max(apart(v, b));
                flakes += 1;
            }
        }
        assert!(sky >= 3 && flakes >= 20, "{path}: the sheets show ({sky}) over {flakes} near flakes");
        assert!(flake <= sky + 3, "{path}: a flake's pixel moved by {flake}, the open sky by {sky}");
    }
}

/// M6 Y5: on Mobile-Low, which has no hops, hail over a floor still falls, and draws in the air as with no
/// shelter at all.
#[test]
#[ignore = "needs a GPU"]
fn hail_falls_over_a_floor_on_mobile_low() {
    let low = TierTable::shipped().get(TierId::MobileLow).render_settings();
    assert!(!low.precipitation.splashes, "Mobile-Low splashes nothing");
    let settings = RenderSettings { precipitation: low.precipitation, wind: low.wind, ..flat_settings() };
    let mut phone = Harness::new(storm(settings, PrecipitationKinds::All, 0));
    let floor = Arc::new(floor_at(-1.0));
    let hail = falling(PrecipitationKind::Hail, 1.0);
    let dry = phone.render(weather(falling(PrecipitationKind::Hail, 0.0), calm(), None));
    let open = phone.render(weather(hail, calm(), None));
    let over = phone.render(weather(hail, calm(), Some(&floor)));
    assert!(phone.renderer.stats().precipitation.drops > 0);
    assert!(differing_above(&over.pixels, &dry.pixels) > 0, "hail in the air over a floor");
    assert_eq!(differing_above(&over.pixels, &open.pixels), 0, "as with no shelter");
}

/// M6 Y5: in calm air (no turbulence, no volume) the curl adds nothing, so rain and snow with every kind's code
/// in and no far sheet draw as W6's arm draws them, to the byte.
#[test]
#[ignore = "needs a GPU"]
fn calm_air_curls_nothing_and_rain_and_snow_draw_as_w6s() {
    for (path, settings) in paths() {
        let mut all = Harness::new(storm(settings, PrecipitationKinds::All, 0));
        let mut w6 = Harness::new(storm(settings, PrecipitationKinds::RainSnow, 0));
        for kind in [PrecipitationKind::Rain, PrecipitationKind::Snow] {
            let a = all.render(weather(falling(kind, 1.0), calm(), None));
            let b = w6.render(weather(falling(kind, 1.0), calm(), None));
            assert!(all.renderer.stats().precipitation.drops > 0, "{path}: {kind:?}");
            assert_eq!(differing(&a.pixels, &b.pixels), 0, "{path}: {kind:?} as W6 drew it");
        }
    }
}

/// M6 Y5: turbulence curls snow off W6's paths, and a draught about the eye pushes it on a tier whose GPU takes
/// volumes; a tier whose GPU takes none (Mobile-Low's `WIND_VOLUMES` 0) draws it as in still air.
#[test]
#[ignore = "needs a GPU"]
fn turbulence_curls_snow_and_a_draught_pushes_it_where_the_tier_takes_volumes() {
    let snow = falling(PrecipitationKind::Snow, 1.0);
    let settings = storm(flat_settings(), PrecipitationKinds::All, 0);
    let mut turbulent = calm();
    turbulent.turbulence = 0.6;
    let mut all = Harness::new(settings);
    let mut w6 = Harness::new(storm(settings, PrecipitationKinds::RainSnow, 0));
    let curled = all.render(weather(snow, turbulent, None));
    let plain = w6.render(weather(snow, turbulent, None));
    assert!(differing(&curled.pixels, &plain.pixels) > 0, "the curl moves flakes");

    let mut draught = calm();
    draught.push(WindVolume::directional(Vec3::ZERO, 30.0, Vec3::new(0.0, 0.0, 4.0)).with_falloff(0.25));
    let still = all.render(weather(snow, calm(), None));
    let pushed = all.render(weather(snow, draught, None));
    assert!(differing(&still.pixels, &pushed.pixels) > 0, "the draught pushes flakes");
    let none = RenderSettings { wind: WindSettings { volumes: 0, cpu_volumes: 4 }, ..settings };
    let mut phone = Harness::new(none);
    let (a, b) = (phone.render(weather(snow, calm(), None)), phone.render(weather(snow, draught, None)));
    assert_eq!(differing(&a.pixels, &b.pixels), 0, "no volume on a GPU that takes none");
}

#[test]
#[ignore = "needs a GPU"]
fn resolved_storm_sheets_leave_a_bright_wall_in_front_intact() {
    for froxels in [false, true] {
        let draw = |sheets, fuse| {
            let settings = RenderSettings { froxels, ..temporal_settings() };
            let mut harness = Harness::new(fused(storm(settings, PrecipitationKinds::All, sheets), fuse));
            harness.add_wall(-5.0, Vec3::new(0.6, 0.8, 0.3));
            harness.render(|packet| {
                rain(packet);
                packet.fog.height.density = 0.01;
                packet.froxels = froxels.then(sapphire_render::FroxelAir::default);
            })
        };
        let control = draw(0, false);
        for fuse in [false, true] {
            let storm = draw(3, fuse);
            assert_eq!(differing(&storm.pixels, &control.pixels), 0, "froxels {froxels}, fused {fuse}");
        }
    }
}

/// M6 Y5: a layer's far sheets are instances of its draw, as many as the tier draws from a density past a
/// quarter; they show behind the box, and where the shelter stands over them they collapse with the drops.
#[test]
#[ignore = "needs a GPU"]
fn far_sheets_draw_under_the_drops_and_collapse_under_the_shelter() {
    let roof = Arc::new(floor_at(200.0));
    for (path, settings) in paths() {
        for kind in [PrecipitationKind::Rain, PrecipitationKind::Dust] {
            let mut sheets = Harness::new(storm(settings, PrecipitationKinds::All, 3));
            let mut bare = Harness::new(storm(settings, PrecipitationKinds::All, 0));
            let layer = falling(kind, 1.0);
            let a = sheets.render(weather(layer, calm(), None));
            let b = bare.render(weather(layer, calm(), None));
            let stats = sheets.renderer.stats().precipitation;
            assert_eq!((stats.drops, stats.sheets), (8_000, 3), "{path}: {kind:?}");
            assert_eq!(bare.renderer.stats().precipitation.sheets, 0, "{path}: {kind:?}");
            assert!(differing(&a.pixels, &b.pixels) > 0, "{path}: {kind:?}'s sheets show");

            sheets.render(weather(falling(kind, 0.25), calm(), None));
            assert_eq!(
                sheets.renderer.stats().precipitation.sheets,
                0,
                "{path}: none at a drizzle's density"
            );

            // A roof 200 m up over everything about the eye: no drop and no sheet shows.
            let dry = bare.render(weather(falling(kind, 0.0), calm(), None));
            let under = sheets.render(weather(layer, calm(), Some(&roof)));
            assert_eq!(sheets.renderer.stats().precipitation.sheets, 3, "{path}: drawn, and collapsed");
            assert_eq!(differing(&under.pixels, &dry.pixels), 0, "{path}: {kind:?} under the roof");
        }
    }
}

/// M6 Y5: dust on a gale reads the shelter at most two meters upwind for each meter down, so under a roof
/// over a shelter window's size (128 m, 1 m texels) and 10 m up, just over the motes' box, no mote shows: one
/// step at its full slant (about 30 m a meter) would read past the window's edge, open, and draw them all.
#[test]
#[ignore = "needs a GPU"]
fn dust_on_a_gale_stays_out_from_under_a_roof() {
    let mut map = ShelterMap::open([-64.0, -64.0], 1.0, 128);
    map.heights.fill(encode_height(10.0));
    let roof = Arc::new(map);
    let gale = WindField::new(Wind { direction: Vec3::X, strength: 2.8, gustiness: 0.0 });
    for (path, settings) in paths() {
        let mut dust = Harness::new(storm(settings, PrecipitationKinds::All, 0));
        let dry = dust.render(weather(falling(PrecipitationKind::Dust, 0.0), gale, None));
        let open = dust.render(weather(falling(PrecipitationKind::Dust, 1.0), gale, None));
        assert!(differing(&open.pixels, &dry.pixels) > 0, "{path}: the motes show in the open");
        let under = dust.render(weather(falling(PrecipitationKind::Dust, 1.0), gale, Some(&roof)));
        assert_eq!(differing(&under.pixels, &dry.pixels), 0, "{path}: none under the roof");
    }
}

/// A shelter map 10 km a side about the origin (past where a mote blown slant under a roof 200 m up comes from),
/// everything under an occluder at `height`.
fn floor_at(height: f32) -> ShelterMap {
    let mut map = ShelterMap::open([-5000.0, -5000.0], 0.01, 100);
    map.heights.fill(encode_height(height));
    map
}

/// `settings` with the rain ending at the water (M6 H6b) on or off, no far sheets.
fn meets_water(settings: RenderSettings, water: bool) -> RenderSettings {
    let precipitation =
        PrecipitationSettings { water, ..storm(settings, PrecipitationKinds::All, 0).precipitation };
    RenderSettings { precipitation, ..settings }
}

/// A load that declares rain and water (M6 H6b: the rain's pipelines then read the water's map).
fn wet_load() -> PipelineInventory {
    PipelineInventory { precipitation: true, water: true, ..PipelineInventory::default() }
}

/// A frame 3 s into heavy rain in calm air over `water`, the water's rest surface about the eye (M6 H6b).
fn rain_over(water: Option<&Arc<ShelterMap>>) -> impl FnOnce(&mut FramePacket) {
    let water = water.cloned();
    move |packet| {
        weather(RAIN, calm(), None)(packet);
        packet.precipitation.water = water;
    }
}

/// M6 H6b: where a load declared water, a drop ends at the water's surface: under water 200 m up over everything about
/// the eye no drop shows, and the stats count every one of the box's drops at the water; under water below the box,
/// every drop shows and none ends there. A load that declared no water builds the pipeline as before, which reads no
/// map, nor does the probe's `off` arm: the drops fall through the water.
#[test]
#[ignore = "needs a GPU"]
fn a_drop_ends_at_the_waters_surface_where_the_load_declared_water() {
    let (flooded, low) = (Arc::new(floor_at(200.0)), Arc::new(floor_at(-50.0)));
    for (path, settings) in paths() {
        for (what, water, declared) in [("on", true, true), ("off", false, true), ("undeclared", true, false)]
        {
            // A load without water declares the rain alone. A twin sees the same frames with no rain falling, so
            // after the resolve its history matches frame for frame.
            let dry_load = PipelineInventory { precipitation: true, ..PipelineInventory::default() };
            let load = if declared { wet_load() } else { dry_load };
            let [mut harness, mut twin] = [(); 2].map(|()| {
                let mut harness = Harness::new(meets_water(settings, water));
                harness.add_wall(-5.0, Vec3::new(0.05, 0.1, 0.05));
                harness.renderer.prewarm(&load);
                harness
            });
            harness.render(weather(falling(PrecipitationKind::Rain, 0.0), calm(), None));
            twin.render(weather(falling(PrecipitationKind::Rain, 0.0), calm(), None));
            let pipelines = harness.render_pipelines();
            let under = harness.render(rain_over(Some(&flooded)));
            let still = twin.render(weather(falling(PrecipitationKind::Rain, 0.0), calm(), None));
            let stats = harness.renderer.stats().precipitation;
            assert_eq!(harness.render_pipelines(), pipelines, "{path}, {what}: nothing built");
            assert_eq!((stats.drops, stats.pipelines), (8_000, 1), "{path}, {what}");
            assert_eq!(stats.water_bytes, if water { 20_000 } else { 0 }, "{path}, {what}: the map's texels");
            let ends = what == "on";
            assert_eq!(stats.at_water, if ends { 8_000 } else { 0 }, "{path}, {what}");
            let shown = differing(&under.pixels, &still.pixels);
            assert_eq!(shown == 0, ends, "{path}, {what}: {shown} pixels of rain in the water");
            let over = harness.render(rain_over(Some(&low)));
            assert_eq!(harness.renderer.stats().precipitation.at_water, 0, "{path}, {what}");
            let still = twin.render(weather(falling(PrecipitationKind::Rain, 0.0), calm(), None));
            assert!(
                differing(&over.pixels, &still.pixels) > 0,
                "{path}, {what}: the rain over the water shows"
            );
        }
    }
}

/// M6 H6b: with the camera under the water's surface none falls, the rain over the surface seen from below and the far
/// sheets dropped with it: no pass, no drop, and the frame byte for byte a twin's that saw no rain. With the eye just
/// over the surface it falls, and the probe's `off` arm draws it under water too.
#[test]
#[ignore = "needs a GPU"]
fn none_falls_with_the_camera_under_the_water() {
    let below = Underwater { surface_y: 10.0, tint: Vec3::new(0.05, 0.2, 0.25), density: 0.1, frozen: false };
    let over = Underwater { surface_y: -0.2, ..below };
    for (path, settings) in paths() {
        let sheets = storm(settings, PrecipitationKinds::All, 3);
        let frames = |settings: RenderSettings, water: Underwater, rains: bool| {
            let mut harness = Harness::new(settings);
            harness.add_wall(-5.0, Vec3::new(0.05, 0.1, 0.05));
            harness.renderer.prewarm(&wet_load());
            let frames: Vec<_> = (0..3)
                .map(|_| {
                    harness.render(|packet| {
                        weather(
                            falling(PrecipitationKind::Rain, if rains { 1.0 } else { 0.0 }),
                            calm(),
                            None,
                        )(packet);
                        packet.underwater = Some(water);
                    })
                })
                .collect();
            (frames, harness.renderer.stats().precipitation)
        };
        let (rained, stats) = frames(sheets, below, true);
        let (dry, _) = frames(sheets, below, false);
        assert_eq!(
            (stats.drops, stats.sheets, stats.passes, stats.layers),
            (0, 0, 0, 0),
            "{path}: {stats:?}"
        );
        for (rained, dry) in rained.iter().zip(&dry) {
            assert_eq!(differing(&rained.pixels, &dry.pixels), 0, "{path}: nothing of the rain under water");
        }
        let (_, stats) = frames(sheets, over, true);
        assert_eq!((stats.drops, stats.sheets), (8_000, 3), "{path}: over the surface it falls");
        let off = RenderSettings {
            precipitation: PrecipitationSettings { water: false, ..sheets.precipitation },
            ..sheets
        };
        let (_, stats) = frames(off, below, true);
        assert_eq!(stats.drops, 8_000, "{path}: the `off` arm draws it under water");
    }
}

/// `settings` with its far sheets fused after the resolve or drawn a quad each (M6 Y5c).
fn fused(settings: RenderSettings, fused_sheets: bool) -> RenderSettings {
    let precipitation = PrecipitationSettings { fused_sheets, ..settings.precipitation };
    RenderSettings { precipitation, ..settings }
}

/// The most two frames differ by in any channel, in code values.
fn most_apart(a: &[[u8; 4]], b: &[[u8; 4]]) -> u8 {
    a.iter().zip(b).flat_map(|(a, b)| (0..3).map(|c| a[c].abs_diff(b[c]))).max().unwrap_or(0)
}

/// M6 Y5c: after the resolve, a layer's far sheets drawn fused, three to an instance (one draw of every group, farthest
/// first), make the frame the quads made, a quad a sheet, to within a code value: the same patterns, lights and fades,
/// blended in one blend where the quads blended one by one into a half-float frame, so a pixel two or three sheets
/// cover rounds once where it rounded at each. Rain's streaks, snow's and dust's
/// billows, the desktops' three sheets in one instance, and the most a tier may draw, eight, in three (3, 3 and 2), in
/// a fog that takes each sheet by its distance and in clear air, each over a wall that hides the farther sheets but
/// not the nearest across part of the view.
#[test]
#[ignore = "needs a GPU"]
fn fused_far_sheets_draw_as_their_quads_did() {
    let fog = Fog {
        near: FogLayer { color: Vec3::new(0.6, 0.3, 0.2), density: 0.01, start: 2.0 },
        far: FogLayer::default(),
        height: HeightFog::default(),
        sun_inscatter: Vec3::ZERO,
        characters: 1.0,
    };
    for sheets in [3, 8] {
        let settings = storm(temporal_settings(), PrecipitationKinds::All, sheets);
        let mut one = Harness::new(fused(settings, true));
        let mut quads = Harness::new(fused(settings, false));
        let mut bare = Harness::new(storm(temporal_settings(), PrecipitationKinds::All, 0));
        for harness in [&mut one, &mut quads, &mut bare] {
            // 50 m off, from 10 m left of the view's middle to past its right: behind the nearest sheet (39 m, or
            // 33 m of eight) and in front of the farther ones, which show only to its left.
            harness.add_surface(
                glam::Mat4::from_scale_rotation_translation(
                    Vec3::new(40.0, 60.0, 1.0),
                    glam::Quat::IDENTITY,
                    Vec3::new(30.0, 0.0, -50.0),
                ),
                Vec3::new(0.05, 0.1, 0.05),
            );
        }
        for kind in [PrecipitationKind::Rain, PrecipitationKind::Snow, PrecipitationKind::Dust] {
            for fogged in [false, true] {
                let at = |packet: &mut FramePacket| {
                    packet.time_seconds = 3.0;
                    packet.wind = calm();
                    if fogged {
                        packet.fog = fog;
                    }
                    packet.precipitation.layers[0] = Some(falling(kind, 1.0));
                };
                let (a, b, c) = (one.render(at), quads.render(at), bare.render(at));
                let what = format!("{kind:?}, {sheets} sheets, fogged {fogged}");
                assert_eq!(one.renderer.stats().precipitation.sheets, sheets, "{what}");
                assert!(differing(&b.pixels, &c.pixels) > 1_000, "{what}: the sheets show");
                let (apart, most) = (differing(&a.pixels, &b.pixels), most_apart(&a.pixels, &b.pixels));
                let shown = differing(&b.pixels, &c.pixels);
                // A code where the blend rounds once and not at each sheet: 3% to 6% of the sheets' pixels with
                // three sheets in one instance, 6% to 17% with eight in three (Apple M5 Max).
                assert!(most <= 1, "{what}: {apart} pixels apart, by at most {most}");
                assert!(apart * 4 <= shown, "{what}: {apart} of the sheets' {shown} pixels apart");
            }
        }
        let (one, quads) = (one.renderer.stats().precipitation, quads.renderer.stats().precipitation);
        assert_eq!((one.pipelines, quads.pipelines), (2, 1), "the sheets' own pipeline");
    }
}

/// M6 Y5c: the draws after the resolve, froxel fog's composite, the effects, the rain with its sheets and a light
/// beam, draw in one render pass, to the byte the frame a pass each drew, and the frame counts the passes it drew
/// there.
#[test]
#[ignore = "needs a GPU"]
fn the_draws_after_the_resolve_share_one_render_pass() {
    let one = storm(super::froxels::froxel_settings(), PrecipitationKinds::All, 3);
    let split = RenderSettings { after_resolve_passes: AfterResolvePasses::Split, ..one };
    let beam = Beam {
        position: Vec3::new(0.0, 1.5, -4.0),
        direction: Vec3::NEG_Y,
        half_angle: 0.5,
        radius: 0.1,
        length: 3.0,
        softness: 0.6,
        light: Vec3::new(1.0, 0.72, 0.42) * 8.0,
    };
    let at = |packet: &mut FramePacket| {
        super::froxels::foggy(true)(packet);
        packet.lights.push(super::froxels::lamp(Vec3::new(0.0, 1.0, -7.0), 3.0));
        packet.time_seconds = 3.0;
        packet.wind = calm();
        packet.precipitation.layers[0] = Some(falling(PrecipitationKind::Snow, 1.0));
        packet.vfx.sprites.push(super::vfx::dot(Vec3::new(0.5, 0.0, -3.0), 0.5, Vec3::new(2.0, 0.5, 0.2)));
        packet.beams.push(beam);
    };
    let (mut shared, mut apart) = (Harness::new(one), Harness::new(split));
    for harness in [&mut shared, &mut apart] {
        harness.add_wall(-13.0, Vec3::new(0.05, 0.1, 0.05));
    }
    for frame in 0..3 {
        let (a, b) = (shared.render(at), apart.render(at));
        assert_eq!(differing(&a.pixels, &b.pixels), 0, "frame {frame}: one pass as a pass each");
    }
    assert_eq!(shared.renderer.stats().froxels.passes, 2, "the grid lit, its composite drawn");
    assert_eq!(shared.renderer.stats().after_resolve_passes, 1);
    assert_eq!(
        apart.renderer.stats().after_resolve_passes,
        4,
        "the composite's, the effects', the rain's, the beams'"
    );
    assert_eq!(shared.graph.stats().passes + 3, apart.graph.stats().passes);
    shared.render(|_| {});
    assert_eq!(shared.renderer.stats().after_resolve_passes, 0, "nothing after the resolve");
}

/// `settings` with its far sheets' streaks read from the kind's table or hashed (M6 Y5e).
fn streaked(settings: RenderSettings, sheet_streaks: SheetStreaks) -> RenderSettings {
    let precipitation = PrecipitationSettings { sheet_streaks, ..settings.precipitation };
    RenderSettings { precipitation, ..settings }
}

/// M6 Y5e: far sheets whose streaks read their columns' draws from the kind's table draw the frame the hashed streaks
/// draw, byte for byte: rain's and hail's, in the main pass (a quad a sheet) and after the resolve (fused, and a quad a
/// sheet), with the desktops' three sheets, all in the table, and the most a tier may draw, eight, whose five past the
/// table hash, on two frames of a wind that carries the pattern, over a wall that hides the farther sheets across part
/// of the view. Snow's billows read no table: the same pipelines draw them, to the byte. Rain and hail falling
/// together, each layer's draws read its own kind's table, the second offset changing between them in one pass, to the
/// byte.
#[test]
#[ignore = "needs a GPU"]
fn far_sheets_streaks_from_the_table_draw_the_hashed_frame_byte_for_byte() {
    let ways = [
        ("the main pass", flat_settings(), true),
        ("after the resolve, fused", temporal_settings(), true),
        ("after the resolve, a quad a sheet", temporal_settings(), false),
    ];
    for (path, settings, fused_sheets) in ways {
        for sheets in [3, 8] {
            let settings = fused(storm(settings, PrecipitationKinds::All, sheets), fused_sheets);
            // Hashed on every tier since the table's kill line (line 78): the table is the arm.
            assert_eq!(settings.precipitation.sheet_streaks, SheetStreaks::Hash, "every tier's");
            let mut table = Harness::new(streaked(settings, SheetStreaks::Table));
            let mut hashed = Harness::new(streaked(settings, SheetStreaks::Hash));
            let mut bare = Harness::new(storm(settings, PrecipitationKinds::All, 0));
            for harness in [&mut table, &mut hashed, &mut bare] {
                // 50 m off, from 10 m left of the view's middle to past its right: behind the nearest sheet and in
                // front of the farther ones, which show only to its left.
                harness.add_surface(
                    glam::Mat4::from_scale_rotation_translation(
                        Vec3::new(40.0, 60.0, 1.0),
                        glam::Quat::IDENTITY,
                        Vec3::new(30.0, 0.0, -50.0),
                    ),
                    Vec3::new(0.05, 0.1, 0.05),
                );
            }
            for kind in [PrecipitationKind::Rain, PrecipitationKind::Hail, PrecipitationKind::Snow] {
                for time in [3.0, 4.5] {
                    let at = |packet: &mut FramePacket| {
                        packet.time_seconds = time;
                        packet.wind = calm();
                        packet.precipitation.layers[0] = Some(falling(kind, 1.0));
                    };
                    let (a, b, c) = (table.render(at), hashed.render(at), bare.render(at));
                    let what = format!("{path}, {kind:?}, {sheets} sheets, at {time} s");
                    assert_eq!(table.renderer.stats().precipitation.sheets, sheets, "{what}");
                    assert!(differing(&b.pixels, &c.pixels) > 1_000, "{what}: the sheets show");
                    assert_eq!(differing(&a.pixels, &b.pixels), 0, "{what}: the table's frame is the hash's");
                }
            }
            // Rain over hail: each layer's sheets and drops a draw of their own, rain's table at its offset, then
            // hail's at its own.
            let blend = |packet: &mut FramePacket| {
                packet.time_seconds = 3.0;
                packet.wind = calm();
                packet.precipitation.layers[0] = Some(falling(PrecipitationKind::Rain, 1.0));
                packet.precipitation.layers[1] = Some(falling(PrecipitationKind::Hail, 1.0));
            };
            let (a, b, c) = (table.render(blend), hashed.render(blend), bare.render(blend));
            let what = format!("{path}, rain over hail, {sheets} sheets a layer");
            let stats = table.renderer.stats().precipitation;
            assert_eq!(
                (stats.layers, stats.sheets),
                (2, 2 * sheets),
                "{what}: both layers, each with its sheets"
            );
            assert!(differing(&b.pixels, &c.pixels) > 1_000, "{what}: the sheets show");
            assert_eq!(differing(&a.pixels, &b.pixels), 0, "{what}: the table's frame is the hash's");
            let (one, other) = (table.renderer.stats().precipitation, hashed.renderer.stats().precipitation);
            assert_eq!(one.pipelines, other.pipelines, "{path}: the same pipelines, their constant apart");
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_change_of_snow_speed_at_a_pause_moves_no_flake() {
    for (_, settings) in paths() {
        let mut settings = storm(settings, PrecipitationKinds::All, 0);
        settings.precipitation.curl = false;
        let mut harness = Harness::new(settings);
        let mut control = Harness::new(settings);
        for strength in [0.0, 1.0] {
            let snow = |harness: &mut Harness, speed| {
                harness.render(|packet| {
                    packet.time_seconds = 125.0;
                    packet.wind = WindField::new(Wind { strength, ..Wind::CALM });
                    packet.precipitation.layers[0] =
                        Some(Precipitation { speed, ..falling(PrecipitationKind::Snow, 1.0) });
                })
            };
            snow(&mut harness, 1.0);
            snow(&mut control, 1.0);
            let first = snow(&mut control, 1.0);
            let faster = snow(&mut harness, 1.6);
            assert_eq!(differing(&first.pixels, &faster.pixels), 0);
            assert!(harness.renderer.stats().precipitation.drops > 0);
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_settings_change_at_a_pause_keeps_the_moving_deck() {
    use sapphire_render::{CameraData, StormDeck, StormSky, ViewData};
    let mut settings = flat_settings();
    let mut harness = Harness::new(settings);
    let deck = |harness: &mut Harness, time| {
        harness.render(|packet| {
            packet.time_seconds = time;
            packet.storm = StormSky {
                deck: StormDeck { cover: 0.5, base: 650.0, darkness: 0.55, drift: 1.2 },
                drift: glam::Vec2::new(40.0, 0.0),
                ..Default::default()
            };
            packet.sun.intensity = 1.0;
            packet.views[0] = ViewData::new(CameraData::look_at(
                Vec3::ZERO,
                Vec3::new(0.0, 0.5, -1.0),
                Vec3::Y,
                1.2,
                1.0,
                0.05,
            ));
        })
    };
    let start = deck(&mut harness, 0.0);
    for second in 1..10 {
        deck(&mut harness, f64::from(second));
    }
    let moved = deck(&mut harness, 10.0);
    assert!(differing(&start.pixels, &moved.pixels) > 0);
    settings.precipitation.drops -= 1;
    harness.change_tier(settings);
    let held = deck(&mut harness, 10.0);
    assert_eq!(differing(&moved.pixels, &held.pixels), 0);
}
