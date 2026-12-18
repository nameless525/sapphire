//! Froxel fog (M6 V14a): nothing is built or dispatched for it on a frame that doesn't light it, on a tier
//! without it or without temporal AA (the phones'), and a declared grid means the first lit frame builds nothing;
//! with no shadow, no lamp and no sun share its composite adds exactly nothing; a lamp in the grid lights the air in
//! front of the sky, a wall past the grid and one inside it alike, and one past the grid lights none; past the grid
//! the light it adds carries on, so a floor across its far end shows no step; a column the key light can't reach
//! takes back the analytic fog's lobe, `sun × (1 − T)`, which `froxels::tests` checks the integration's CPU twin
//! against `Fog::ray` for; with a sun share, a caster's shadow darkens the air behind it seen from the side; a lit
//! grid takes the beam of a lamp inside it (one glow a lamp); and the composite draws after the resolve, so the
//! history never holds it and a frame that doesn't light it goes through the graph as one that never did; and a
//! frame under water lights none. And the lookups (M6 V14b): an effect that covers what's behind it, inside a
//! lamp's halo, adds back the halo's light in front of it and none from behind it; and the effects' and the rain's
//! pipelines over the grid are built only where the grid is, declared with it so its first lit frame builds
//! nothing, and a frame that doesn't light it draws as a renderer without it. Run with
//! `cargo test -p sapphire_render --test gpu froxels:: -- --ignored --test-threads=1`.
//!
//! Over [`vfx`](super::vfx)'s harness: a flat grey sky, the camera at the origin looking down -Z.

use glam::{Mat4, Vec3};
use sapphire_look::{Precipitation, PrecipitationKind};
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::{
    Beam, BeamSettings, CameraData, DirectionalLight, Fog, FramePacket, FroxelAir, HeightFog, LightKind,
    LocalLight, PipelineInventory, RenderSettings, ShadowSettings, Underwater, VfxSprite,
};

use super::vfx::{Frame, Harness, temporal_settings};

const WALL: Vec3 = Vec3::new(0.05, 0.1, 0.05);
const DENSITY: f32 = 0.03;

/// A desktop's: temporal AA and froxel fog.
pub(super) fn froxel_settings() -> RenderSettings {
    RenderSettings { froxels: true, ..temporal_settings() }
}

/// Homogeneous fog, its key light's lobe a warm glow.
fn fog() -> Fog {
    Fog {
        height: HeightFog { color: Vec3::splat(0.3), density: DENSITY, falloff: 0.0, base: 0.0 },
        sun_inscatter: Vec3::new(0.4, 0.3, 0.2),
        characters: 1.0,
        ..Fog::default()
    }
}

/// The fog, lit in froxels (with no sun share) or not.
pub(super) fn foggy(froxels: bool) -> impl FnOnce(&mut FramePacket) {
    move |packet| {
        packet.fog = fog();
        packet.froxels = froxels.then(FroxelAir::default);
    }
}

/// A lamp at `position` lighting `range` metres about it.
pub(super) fn lamp(position: Vec3, range: f32) -> LocalLight {
    LocalLight { position, color: Vec3::new(1.0, 0.7, 0.4), intensity: 6.0, range, kind: LightKind::Point }
}

/// Compute pipelines the device holds (`Harness::render_pipelines` counts render pipelines).
fn compute_pipelines(harness: &Harness) -> usize {
    let report = harness.gpu.instance().raw().generate_report().expect("a wgpu-core backend");
    report.hub.compute_pipelines.num_kept_from_user
}

/// The pixels two frames differ in.
fn differing(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

#[test]
#[ignore = "needs a GPU"]
fn nothing_is_built_or_dispatched_for_a_frame_that_doesnt_light_them() {
    // A desktop's renderer, its frame not asking: no pass, no pipeline, no grid.
    let mut plain = Harness::new(temporal_settings());
    let mut tier = Harness::new(froxel_settings());
    for harness in [&mut plain, &mut tier] {
        harness.add_wall(-5.0, WALL);
    }
    let (a, b) = (plain.render(foggy(false)), tier.render(foggy(false)));
    assert_eq!(differing(&a.pixels, &b.pixels), 0);
    assert_eq!(tier.graph.stats().passes, plain.graph.stats().passes, "no pass");
    assert_eq!(tier.render_pipelines(), plain.render_pipelines(), "no pipeline");
    assert_eq!(compute_pipelines(&tier), compute_pipelines(&plain), "no compute pipeline");
    assert_eq!(tier.renderer.stats().froxels, Default::default(), "nothing of them");
    // A frame that asks without fog lights nothing either.
    tier.render(|packet| packet.froxels = Some(FroxelAir::default()));
    assert_eq!(tier.renderer.stats().froxels.passes, 0, "no fog, nothing to light");

    // The phones, and a renderer without temporal AA: a frame that asks, with fog, builds and dispatches nothing,
    // and a load that declares them builds nothing either: frame by frame, the passes and pixels of a renderer
    // whose frames never ask (the phones' shadows alternate their cascades, so passes compare a frame at a time).
    let table = TierTable::shipped();
    let phones =
        [TierId::MobileHigh, TierId::MobileLow].map(|id| (id.to_string(), table.get(id).render_settings()));
    let untimed =
        ("no temporal AA".to_owned(), RenderSettings { froxels: true, ..super::vfx::flat_settings() });
    for (what, settings) in phones.into_iter().chain([untimed]) {
        let mut plain = Harness::new(settings);
        let mut asked = Harness::new(settings);
        for harness in [&mut plain, &mut asked] {
            harness.add_wall(-5.0, WALL);
        }
        let declared = PipelineInventory { froxels: true, ..Default::default() };
        assert_eq!(asked.renderer.prewarm(&declared), 0, "{what}: the declaration builds nothing");
        for _ in 0..3 {
            let (a, b) = (plain.render(foggy(false)), asked.render(foggy(true)));
            assert_eq!(differing(&a.pixels, &b.pixels), 0, "{what}: byte for byte");
            assert_eq!(asked.graph.stats().passes, plain.graph.stats().passes, "{what}: no pass");
            assert_eq!(asked.renderer.stats().froxels, Default::default(), "{what}");
        }
        assert_eq!(asked.render_pipelines(), plain.render_pipelines(), "{what}: no pipeline");
        assert_eq!(compute_pipelines(&asked), compute_pipelines(&plain), "{what}: no compute pipeline");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_declared_grid_builds_nothing_at_the_first_lit_frame() {
    let mut harness = Harness::new(froxel_settings());
    harness.add_wall(-5.0, WALL);
    harness.render(foggy(false));
    let before = (harness.render_pipelines(), compute_pipelines(&harness));
    let built =
        harness.renderer.prewarm(&PipelineInventory { froxels: true, ..PipelineInventory::default() });
    assert!(built > 0, "the declaration builds them");
    let declared = (harness.render_pipelines(), compute_pipelines(&harness));
    assert_eq!(declared, (before.0 + 1, before.1 + 2), "the composite, and light and integrate");
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    harness.render(foggy(true));
    let stats = harness.renderer.stats();
    assert_eq!(
        (harness.render_pipelines(), compute_pipelines(&harness)),
        declared,
        "none at the first lit frame"
    );
    assert_eq!(stats.pipelines.first_use_builds, builds, "and no first use");
    let froxels = stats.froxels;
    assert_eq!(
        (froxels.froxels, froxels.passes, froxels.pipelines),
        (sapphire_render::froxels::FROXELS, 2, 3)
    );
    assert_eq!(froxels.bytes, sapphire_render::froxels::GRID_BYTES);
}

/// A frame under water (M6 W4) lights no grid, a lamp in it or not: the grid's medium has no term for the water's
/// fog, which stands in front of the air's (`froxels`' "Not under water"). Out of the water again it lights.
#[test]
#[ignore = "needs a GPU"]
fn a_frame_under_water_lights_no_grid() {
    let mut harness = Harness::new(froxel_settings());
    harness.add_wall(-5.0, WALL);
    let light = lamp(Vec3::new(0.0, 0.3, -3.0), 3.0);
    let water = Underwater { surface_y: 10.0, tint: Vec3::new(0.05, 0.2, 0.25), density: 0.4, frozen: false };
    for _ in 0..3 {
        harness.render(|packet| {
            foggy(true)(packet);
            packet.lights.push(light);
            packet.underwater = Some(water);
        });
        assert_eq!(harness.renderer.stats().froxels.passes, 0, "nothing lit under water");
    }
    harness.render(|packet| {
        foggy(true)(packet);
        packet.lights.push(light);
    });
    assert_eq!(harness.renderer.stats().froxels.passes, 2, "lit out of it");
}

/// With no shadow, no lamp and no sun share the grid gathers nothing, so the composite adds exactly 0: the frame is
/// the analytic fog's byte for byte, near and past the grid's far end alike.
#[test]
#[ignore = "needs a GPU"]
fn with_no_shadow_and_no_lamp_the_composite_adds_nothing() {
    let mut off = Harness::new(froxel_settings());
    let mut on = Harness::new(froxel_settings());
    for harness in [&mut off, &mut on] {
        harness.add_wall(-5.0, WALL);
    }
    for _ in 0..3 {
        let (a, b) = (off.render(foggy(false)), on.render(foggy(true)));
        assert_eq!(on.renderer.stats().froxels.passes, 2, "lit");
        assert_eq!(differing(&a.pixels, &b.pixels), 0, "exactly the analytic fog");
    }
    // No wall: the sky, which takes what the grid gathered to its far end, as it was.
    let mut sky_off = Harness::new(froxel_settings());
    let mut sky_on = Harness::new(froxel_settings());
    let (a, b) = (sky_off.render(foggy(false)), sky_on.render(foggy(true)));
    assert_eq!(differing(&a.pixels, &b.pixels), 0, "the sky as it was");
}

/// A lamp in the grid lights the air about it, in front of the wall 5 m off; one past the grid's far end, before a
/// wall 150 m off, lights none.
#[test]
#[ignore = "needs a GPU"]
fn a_lamp_in_the_grid_lights_the_air_and_one_past_it_does_not() {
    let near = lamp(Vec3::new(0.0, 0.3, -3.0), 3.0);
    let far = lamp(Vec3::new(0.0, 0.0, -140.0), 12.0);
    for (what, wall, light, lit) in [("in the grid", -5.0, near, true), ("past it", -150.0, far, false)] {
        let mut off = Harness::new(froxel_settings());
        let mut on = Harness::new(froxel_settings());
        for harness in [&mut off, &mut on] {
            let material = harness.material(&super::vfx::glowing(WALL));
            let mesh = harness.mesh(&super::vfx::wall(wall, 200.0), material);
            harness.add(mesh);
        }
        let mut shown = 0;
        for _ in 0..3 {
            let a = off.render(|packet| {
                foggy(false)(packet);
                packet.lights.push(light);
            });
            let b = on.render(|packet| {
                foggy(true)(packet);
                packet.lights.push(light);
            });
            assert_eq!(on.renderer.stats().froxels.passes, 2, "{what}: lit");
            assert_eq!(on.renderer.stats().froxels.lights, 1, "the cluster input includes {what}");
            shown = shown.max(differing(&a.pixels, &b.pixels));
            // Added light: the lit frame is nowhere darker.
            for (a, b) in a.pixels.iter().zip(&b.pixels) {
                assert!((0..3).all(|channel| b[channel] >= a[channel]), "{what}: {a:?} against {b:?}");
            }
        }
        if lit {
            assert!(shown > 128 * 128 / 20, "{what}: the lamp's air shows, over {shown} pixels");
        } else {
            assert_eq!(shown, 0, "{what}: nothing");
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn per_object_lamps_do_not_count_as_clustered_fog_lights() {
    let mut harness = Harness::new(RenderSettings {
        light_path: sapphire_render::LightPath::PerObject,
        ..froxel_settings()
    });
    harness.render(|packet| {
        foggy(true)(packet);
        packet.lights.push(lamp(Vec3::new(0.0, 0.3, -3.0), 3.0));
    });
    let stats = harness.renderer.stats();
    assert_eq!(stats.lights.drawn, 1);
    assert_eq!(stats.froxels.passes, 2);
    assert_eq!((stats.froxels.lights, stats.froxels.left_to_beams), (0, 0));
}

/// The key light behind the wall: every froxel in front of it is shadowed, so the grid takes back the analytic
/// fog's lobe over the column, `sun × (1 − T)` at the wall's 5 m in the middle of the frame, within the harness's
/// tolerance.
#[test]
#[ignore = "needs a GPU"]
fn a_column_the_key_light_cannot_reach_takes_back_the_analytic_lobe() {
    let settings = RenderSettings { shadows: Some(ShadowSettings::default()), ..froxel_settings() };
    let mut off = Harness::new(settings);
    let mut on = Harness::new(settings);
    for harness in [&mut off, &mut on] {
        harness.add_wall(-5.0, WALL);
    }
    // The key light streams toward the camera from beyond the wall: the view looks into its lobe, and the wall
    // shades the air before it.
    let key = |froxels: bool| {
        move |packet: &mut FramePacket| {
            foggy(froxels)(packet);
            packet.sun = DirectionalLight { direction: Vec3::Z, color: Vec3::ONE, intensity: 1.0 };
        }
    };
    let (mut a, mut b) = (off.render(key(false)), on.render(key(true)));
    for _ in 0..4 {
        (a, b) = (off.render(key(false)), on.render(key(true)));
    }
    let lobe = fog().sun_inscatter * (1.0 - (-DENSITY * 5.0).exp());
    let taken = a.middle() - b.middle();
    super::vfx::assert_near(taken, lobe, "the lobe taken back");
    assert!(taken.max_element() > 0.02, "a lobe to take back: {taken}");
}

/// The output's last column reads the scene's depth inside the scene (M6 Z3): at 1280×540 drawn from 853×360, the
/// heights' ratio 1.5, column 1279 lands on texel 853, one past the scene's edge, which Vulkan's robust access and
/// D3D12 read as 0, the sky, so the column took a lamp's air from behind a wall. A lamp wholly behind a wall a metre
/// off, on the right edge's line of sight, adds nothing anywhere, the last column too; without the wall its air
/// shows there. Metal clamps the load on its own, so this fails only on lavapipe and WARP (CI).
#[test]
#[ignore = "needs a GPU"]
fn the_last_column_reads_the_scenes_depth_inside_the_scene() {
    const SIZE: (u32, u32) = (1280, 540);
    // Column 1279's centre looks along x = 2.3685 × depth (90° high, 1280 / 540 wide); the lamp's air spans
    // z = -1.5 to -4.5, wholly behind the wall at z = -1.
    let behind = lamp(Vec3::new(7.1, 0.0, -3.0), 1.5);
    let mut differences = Vec::new();
    for wall in [true, false] {
        let mut off = Harness::sized(froxel_settings(), SIZE);
        let mut on = Harness::sized(froxel_settings(), SIZE);
        for harness in [&mut off, &mut on] {
            harness.renderer.set_render_scale(2.0 / 3.0);
            if wall {
                harness.add_wall(-1.0, WALL);
            }
        }
        let (mut a, mut b) = (off.render(|_| {}), on.render(|_| {}));
        for _ in 0..3 {
            a = off.render(|packet| {
                foggy(false)(packet);
                packet.lights.push(behind);
            });
            b = on.render(|packet| {
                foggy(true)(packet);
                packet.lights.push(behind);
            });
        }
        assert_eq!(on.renderer.stats().froxels.passes, 2, "lit");
        let last = |frame: &Frame| frame.linear((SIZE.0 - 1, SIZE.1 / 2));
        differences.push((differing(&a.pixels, &b.pixels), last(&b) - last(&a)));
    }
    let (behind_the_wall, open) = (differences[0], differences[1]);
    assert_eq!(
        behind_the_wall.0, 0,
        "nothing in front of the wall, the last column too: {behind_the_wall:?}"
    );
    assert!(
        open.1.min_element() > 0.01,
        "without the wall the lamp's air shows in the last column: {open:?}"
    );
}

/// The composite draws after the resolve, so the history never holds it: once froxels go, the frame is byte for
/// byte what a renderer that never lit them shows.
#[test]
#[ignore = "needs a GPU"]
fn froxels_leave_the_history_untouched() {
    let near = lamp(Vec3::new(0.0, 0.3, -3.0), 3.0);
    let mut clean = Harness::new(froxel_settings());
    let mut lit = Harness::new(froxel_settings());
    clean.add_wall(-5.0, WALL);
    lit.add_wall(-5.0, WALL);
    let mut shown = 0;
    for _ in 0..4 {
        let a = clean.render(|packet| {
            foggy(false)(packet);
            packet.lights.push(near);
        });
        let b = lit.render(|packet| {
            foggy(true)(packet);
            packet.lights.push(near);
        });
        shown = shown.max(differing(&a.pixels, &b.pixels));
    }
    assert!(shown > 0, "the froxels showed");
    for _ in 0..3 {
        let a = clean.render(|packet| {
            foggy(false)(packet);
            packet.lights.push(near);
        });
        let b = lit.render(|packet| {
            foggy(false)(packet);
            packet.lights.push(near);
        });
        assert_eq!(differing(&a.pixels, &b.pixels), 0, "the frames after them");
        // And through the graph as a renderer that never lit them: no display frame held for the grid's composite.
        let (held, never) = (lit.graph.stats(), clean.graph.stats());
        assert_eq!(
            (held.passes, held.culled, held.transients, held.transient_slots),
            (never.passes, never.culled, never.transients, never.transient_slots),
            "the graph after them"
        );
    }
}

/// The light a lamp near the eye adds is gathered between the eye and what lies behind, so it is the same in front
/// of the sky, of a wall past the grid's far end (150 m) and of one inside it (100 m): the composite takes the grid's
/// far end for the sky and everything past it (V14a's review found it once added nothing over the sky and faded out
/// from 90 m).
#[test]
#[ignore = "needs a GPU"]
fn a_lamp_lights_the_air_in_front_of_whatever_lies_behind() {
    let near = lamp(Vec3::new(0.0, 1.0, -3.0), 3.0);
    let mut added = Vec::new();
    for (what, wall) in
        [("the sky", None), ("a wall at 150 m", Some(-150.0)), ("a wall at 100 m", Some(-100.0))]
    {
        let mut off = Harness::new(froxel_settings());
        let mut on = Harness::new(froxel_settings());
        if let Some(z) = wall {
            for harness in [&mut off, &mut on] {
                let material = harness.material(&super::vfx::glowing(WALL));
                let mesh = harness.mesh(&super::vfx::wall(z, 200.0), material);
                harness.add(mesh);
            }
        }
        let (mut a, mut b) = (off.render(|_| {}), on.render(|_| {}));
        for _ in 0..3 {
            a = off.render(|packet| {
                foggy(false)(packet);
                packet.lights.push(near);
            });
            b = on.render(|packet| {
                foggy(true)(packet);
                packet.lights.push(near);
            });
        }
        let light = b.middle() - a.middle();
        assert!(light.min_element() > 0.05, "{what}: the lamp's air shows: {light}");
        added.push((what, light));
    }
    for &(what, light) in &added[1..] {
        super::vfx::assert_near(light, added[0].1, what);
    }
}

/// Past the grid's far end the light it gathered carries on: a floor running from 80 m to 160 m under a sun share
/// in lit air adds, row by row, light that grows toward 120 m and holds past it, with no step there: the change
/// across 120 m is no more than across as many metres inside the grid (the floor's rows lie about 10 m apart there).
#[test]
#[ignore = "needs a GPU"]
fn a_floor_across_the_grids_far_end_shows_no_step() {
    const HEIGHT: f32 = 20.0;
    let thin = Fog {
        height: HeightFog { color: Vec3::splat(0.6), density: 0.006, falloff: 0.0, base: 0.0 },
        characters: 1.0,
        ..Fog::default()
    };
    let air = |froxels: bool, fog: Fog| {
        move |packet: &mut FramePacket| {
            packet.fog = fog;
            // The key light from ahead, high: the floor's rows look toward it, so the sun share adds light.
            packet.sun = DirectionalLight {
                direction: Vec3::new(0.0, -1.0, 1.0).normalize(),
                color: Vec3::ONE,
                intensity: 1.0,
            };
            packet.froxels = froxels.then_some(FroxelAir { sun_share: 1.0, ..FroxelAir::default() });
        }
    };
    let mut off = Harness::new(froxel_settings());
    let mut on = Harness::new(froxel_settings());
    for harness in [&mut off, &mut on] {
        // A floor HEIGHT below the eye, 80 m to 160 m ahead, 400 m wide.
        let corners = [[-200.0, 80.0], [200.0, 80.0], [200.0, 160.0], [-200.0, 160.0]];
        let flat = Mat4::from_translation(Vec3::new(0.0, -HEIGHT, 0.0))
            * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        harness.add_flat(&corners, vec![0, 1, 2, 0, 2, 3], flat, WALL);
    }
    let (mut a, mut b) = (off.render(air(false, thin)), on.render(air(true, thin)));
    for _ in 0..3 {
        (a, b) = (off.render(air(false, thin)), on.render(air(true, thin)));
    }
    // The floor's row at `distance` metres ahead.
    let camera =
        CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, std::f32::consts::FRAC_PI_2, 1.0, 0.05);
    let side = super::vfx::SIDE as f32;
    let row = |distance: f32| {
        let ndc = (camera.proj * camera.view).project_point3(Vec3::new(0.0, -HEIGHT, -distance));
        ((1.0 - ndc.y) * 0.5 * side) as u32
    };
    let added_to = |a: &Frame, b: &Frame, distance: f32| {
        let pixel = (super::vfx::SIDE / 2, row(distance));
        b.linear(pixel) - a.linear(pixel)
    };
    let added = |distance: f32| added_to(&a, &b, distance);
    let inside = added(100.0);
    assert!(inside.min_element() > 0.02, "the sun share lights the air: {inside}");
    // Past the far end, what it gathered to there, wherever the floor lies.
    assert!(added(150.0).min_element() > 0.02, "past the grid, its far end's light: {}", added(150.0));
    super::vfx::assert_near(added(150.0), added(130.0), "past the grid");
    // Across it, no step: the change from 115 m to 126 m no more than from 100 m to 111 m, where the light still
    // grows faster.
    let (across, inside) = (added(126.0) - added(115.0), added(111.0) - added(100.0));
    assert!(
        across.abs().max_element() <= inside.abs().max_element() + 0.005,
        "across 120 m {across}, inside {inside}"
    );
    // The same air thinning with height above its base at the eye (M6 H6b): every froxel the floor's rows look
    // through lies under the base and holds its density, so the light they gather is the even air's.
    let thinning = Fog { height: HeightFog { falloff: 0.3, ..thin.height }, ..thin };
    let (mut c, mut d) = (off.render(air(false, thinning)), on.render(air(true, thinning)));
    for _ in 0..3 {
        (c, d) = (off.render(air(false, thinning)), on.render(air(true, thinning)));
    }
    for distance in [100.0, 150.0] {
        super::vfx::assert_near(added_to(&c, &d, distance), added(distance), "under the base");
    }
}

/// With a sun share, the key light seen from the side (90° from it), a caster's shadow darkens the air behind it:
/// the middle of the frame looks through the shadow of a wall standing beside the view, which the light from +X
/// casts across it from 15 m to 45 m, and is darker than a frame without the wall; without a sun share the
/// grid's forward lobe has nothing to take back at 90°, and the air looks the same.
#[test]
#[ignore = "needs a GPU"]
fn a_casters_shadow_darkens_the_air_seen_from_the_side() {
    let settings = RenderSettings { shadows: Some(ShadowSettings::default()), ..froxel_settings() };
    let side = |sun_share: f32| {
        move |packet: &mut FramePacket| {
            packet.fog = fog();
            packet.sun = DirectionalLight {
                direction: Vec3::new(-1.0, -0.2, 0.0).normalize(),
                color: Vec3::ONE,
                intensity: 1.0,
            };
            packet.froxels = Some(FroxelAir { sun_share, ..FroxelAir::default() });
        }
    };
    for (sun_share, darker) in [(1.0, true), (0.0, false)] {
        let mut open = Harness::new(settings);
        let mut cast = Harness::new(settings);
        for harness in [&mut open, &mut cast] {
            harness.add_wall(-80.0, WALL);
        }
        // A wall in the plane x = 5, facing the light, from 15 m to 45 m ahead and 40 m tall.
        let corners = [[-15.0, -20.0], [15.0, -20.0], [15.0, 20.0], [-15.0, 20.0]];
        let place = Mat4::from_translation(Vec3::new(5.0, 0.0, -30.0))
            * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        cast.add_flat(&corners, vec![0, 1, 2, 0, 2, 3], place, WALL);
        let (mut a, mut b) = (open.render(side(sun_share)), cast.render(side(sun_share)));
        for _ in 0..4 {
            (a, b) = (open.render(side(sun_share)), cast.render(side(sun_share)));
        }
        let taken = a.middle() - b.middle();
        if darker {
            assert!(taken.min_element() > 0.03, "the shadowed air darkens: {taken}");
        } else {
            super::vfx::assert_near(taken, Vec3::ZERO, "no sun share, no shafts from the side");
        }
    }
}

/// One glow a lamp, the beam's: a lamp whose beam draws keeps it with the grid lit, and the grid leaves its air alone
/// (`FroxelStats::left_to_beams`), so the frame is the grid-off frame byte for byte; a lamp without a beam lights the
/// grid.
#[test]
#[ignore = "needs a GPU"]
fn a_beamed_lamp_keeps_its_beam_and_the_grid_leaves_its_air() {
    let light = lamp(Vec3::new(0.0, 1.0, -6.0), 4.0);
    let beam = Beam {
        position: light.position,
        direction: Vec3::NEG_Y,
        half_angle: 0.4,
        radius: 0.1,
        length: 3.0,
        softness: 0.5,
        light: Vec3::new(1.0, 0.7, 0.4),
    };
    let mut frames = Vec::new();
    for (froxels, beamed) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut harness = Harness::new(froxel_settings());
        harness.add_wall(-20.0, WALL);
        let mut frame = harness.render(|_| {});
        for _ in 0..3 {
            frame = harness.render(|packet| {
                foggy(froxels)(packet);
                packet.lights.push(light);
                if beamed {
                    packet.beams.push(beam);
                }
            });
        }
        let stats = harness.renderer.stats();
        let what = format!("froxels {froxels}, beamed {beamed}");
        assert_eq!(stats.beams.drawn, u32::from(beamed), "{what}");
        assert_eq!(stats.froxels.left_to_beams, u32::from(froxels && beamed), "{what}");
        assert_eq!(stats.froxels.lights, u32::from(froxels), "{what}");
        frames.push(frame);
    }
    assert_eq!(frames[1].pixels, frames[0].pixels, "the beam alone, the grid adding nothing for its lamp");
    let lit = frames[3].middle() - frames[2].middle();
    assert!(lit.min_element() > 0.05, "a lamp without a beam lights the grid's air: {lit}");
}

/// A halo the grid lights has no step at a froxel's edge: along the row through a point lamp's halo, and across a
/// sharp-edged spot's cone (its edge narrower than a froxel, which the light pass widens to one), at 640 × 360 (five
/// pixels a froxel across). The composite's trilinear lookup draws the light between two froxels' centres as a line,
/// five steps of a fifth each; a cut at a froxel's edge would put the whole change in one step. So no step between
/// neighbouring pixels may carry more than half the change over the five steps about it, plus a code value a
/// channel for 8-bit rounding.
#[test]
#[ignore = "needs a GPU"]
fn a_halos_edge_shows_no_step_at_froxel_boundaries() {
    const SIZE: (u32, u32) = (640, 360);
    let point = lamp(Vec3::new(0.0, 0.0, -6.0), 3.0);
    let spot = LocalLight {
        position: Vec3::new(0.0, 2.0, -6.0),
        range: 4.0,
        kind: LightKind::Spot { direction: Vec3::NEG_Y, inner_angle: 0.27, outer_angle: 0.3, shadow: false },
        ..point
    };
    for (what, light) in [("a point lamp", point), ("a sharp spot", spot)] {
        let mut harness = Harness::sized(froxel_settings(), SIZE);
        let mut frame = harness.render(|_| {});
        for _ in 0..3 {
            frame = harness.render(|packet| {
                foggy(true)(packet);
                packet.lights.push(light);
            });
        }
        // The middle row, through the point lamp's centre and 2 m under the spot, from the middle out past the halo.
        let y = SIZE.1 / 2;
        let row: Vec<i32> = (SIZE.0 / 2 - 8..SIZE.0 / 2 + 120)
            .map(|x| frame.pixels[(y * frame.width + x) as usize][..3].iter().map(|&c| i32::from(c)).sum())
            .collect();
        let rise = row.iter().max().unwrap() - row.iter().min().unwrap();
        assert!(rise > 30, "{what}: the halo shows ({rise} codes)");
        let steps: Vec<i32> = row.windows(2).map(|pair| pair[1] - pair[0]).collect();
        for at in 2..steps.len() - 2 {
            let around: i32 = steps[at - 2..=at + 2].iter().map(|step| step.abs()).sum();
            assert!(
                2 * steps[at].abs() <= around + 2 * 3,
                "{what}: a step of {} codes at x {} against {around} over the five about it",
                steps[at],
                SIZE.0 / 2 - 8 + at as u32,
            );
        }
    }
}

/// A beam drawn at part of its light hands the rest to the grid's halo, so trading the cap's last place fades rather
/// than blinks: with a cap of one and two equal lamps (a tie, each beam at half its light), each lamp's halo above it
/// is half a beamless lamp's.
#[test]
#[ignore = "needs a GPU"]
fn a_beam_at_the_cap_hands_its_share_of_the_light_to_the_halo() {
    let settings = RenderSettings { beams: BeamSettings { cap: 1 }, ..froxel_settings() };
    let lamps = [Vec3::new(-1.5, 1.0, -6.0), Vec3::new(1.5, 1.0, -6.0)];
    // Above each lamp, clear of its beam's cone (which reaches down): (±1.5, 1.6, −6) in a 90° view of 128 pixels.
    let above = [(48, 47), (80, 47)];
    let mut halos = Vec::new();
    for beamed in [false, true] {
        let mut frames = Vec::new();
        for froxels in [false, true] {
            let mut harness = Harness::new(settings);
            let mut frame = harness.render(|_| {});
            for _ in 0..3 {
                frame = harness.render(|packet| {
                    foggy(froxels)(packet);
                    for position in lamps {
                        // Dimmer than `lamp`'s, so neither halo clips at white and the halves compare.
                        packet.lights.push(LocalLight { intensity: 2.0, ..lamp(position, 4.0) });
                        if beamed {
                            packet.beams.push(Beam {
                                position,
                                direction: Vec3::NEG_Y,
                                half_angle: 0.4,
                                radius: 0.1,
                                length: 3.0,
                                softness: 0.5,
                                light: Vec3::new(1.0, 0.7, 0.4),
                            });
                        }
                    }
                });
            }
            let stats = harness.renderer.stats();
            assert_eq!(stats.beams.drawn, if beamed { 2 } else { 0 }, "both beams draw, at half their light");
            assert_eq!(stats.froxels.left_to_beams, if beamed && froxels { 2 } else { 0 });
            frames.push(frame);
        }
        halos.push(above.map(|pixel| frames[1].linear(pixel) - frames[0].linear(pixel)));
    }
    for (side, (whole, half)) in halos[0].iter().zip(&halos[1]).enumerate() {
        assert!(whole.min_element() > 0.02, "lamp {side}: a beamless lamp's halo shows: {whole}");
        super::vfx::assert_near(*half, *whole * 0.5, &format!("lamp {side}: half the halo"));
    }
}

/// The light pass widens a spot's cone edge sharper than a froxel to a froxel's spread as seen from its light
/// (`froxel_cone`), so the edge doesn't alias into a staircase: a sharp spot (its edge 0.01 rad) at the eye, pointing
/// along the view, lights a disc of air whose rim lies at its outer angle on screen at every depth. At 640 × 360
/// (five pixels a froxel across) the rim's 10–90% rise spans at least 8 pixels, about two froxels (11 measured on
/// Metal); point-sampled at the froxels' centres, unwidened, the trilinear lookup ramps it over one froxel's spacing
/// (4 measured), and this fails. Dim enough that the disc doesn't clip at white.
#[test]
#[ignore = "needs a GPU"]
fn a_sharp_spots_edge_is_widened_to_the_froxels() {
    const SIZE: (u32, u32) = (640, 360);
    let spot = LocalLight {
        position: Vec3::ZERO,
        color: Vec3::new(1.0, 0.7, 0.4),
        intensity: 1.5,
        range: 40.0,
        kind: LightKind::Spot { direction: Vec3::NEG_Z, inner_angle: 0.49, outer_angle: 0.5, shadow: false },
    };
    let mut harness = Harness::sized(froxel_settings(), SIZE);
    let mut frame = harness.render(|_| {});
    for _ in 0..3 {
        frame = harness.render(|packet| {
            foggy(true)(packet);
            packet.lights.push(spot);
        });
    }
    // The middle row from inside the disc out past its rim (tan 0.546, about 98 pixels right of the middle).
    let y = SIZE.1 / 2;
    let (from, to) = (SIZE.0 / 2 + 68, SIZE.0 / 2 + 130);
    let row: Vec<f32> = (from..to).map(|x| frame.linear((x, y)).dot(Vec3::ONE)).collect();
    let (inside, outside) =
        (row[..8].iter().sum::<f32>() / 8.0, row[row.len() - 8..].iter().sum::<f32>() / 8.0);
    assert!(inside - outside > 0.1, "the disc shows: {inside} inside, {outside} outside");
    let level =
        |share: f32| row.iter().position(|&value| value < outside + share * (inside - outside)).unwrap();
    let rise = level(0.1) - level(0.9);
    assert!(rise >= 8, "the rim's 10–90% rise spans {rise} pixels: {row:?}");
}

/// A dim quad of half-width `half` at `z` on the view's axis that covers what's behind it (dust, smoke).
fn covering(z: f32, half: f32) -> VfxSprite {
    VfxSprite { additive: 0.0, ..super::vfx::dot(Vec3::new(0.0, 0.0, z), half, Vec3::splat(0.05)) }
}

/// The lookups (M6 V14b): a lamp's halo spans the view's axis from about 4 m to 10 m. A quad that covers what's
/// behind it at 11 m, in front of a wall at 13 m, adds back the halo's light, as the composite adds it to the wall
/// with no quad (within the per-vertex read's spread); one at 3 m, with the whole halo behind it, adds none.
#[test]
#[ignore = "needs a GPU"]
fn a_covering_effect_takes_the_halos_light_in_front_and_none_behind() {
    let light = lamp(Vec3::new(0.0, 1.0, -7.0), 3.0);
    let added = |sprite: Option<VfxSprite>| {
        let mut off = Harness::new(froxel_settings());
        let mut on = Harness::new(froxel_settings());
        for harness in [&mut off, &mut on] {
            harness.add_wall(-13.0, WALL);
        }
        let (mut a, mut b) = (off.render(|_| {}), on.render(|_| {}));
        for _ in 0..3 {
            for (harness, frame, lit) in [(&mut off, &mut a, false), (&mut on, &mut b, true)] {
                *frame = harness.render(|packet| {
                    foggy(lit)(packet);
                    packet.lights.push(light);
                    packet.vfx.sprites.extend(sprite);
                });
            }
        }
        assert_eq!(on.renderer.stats().froxels.passes, 2, "lit");
        b.middle() - a.middle()
    };
    let wall = added(None);
    assert!(wall.min_element() > 0.05, "the halo's light over the wall: {wall}");
    let behind = added(Some(covering(-11.0, 0.6)));
    assert!(behind.min_element() > 0.02, "the halo's light in front of the quad: {behind}");
    let ratio = behind.element_sum() / wall.element_sum();
    assert!((0.5..1.25).contains(&ratio), "as the composite adds it over the wall: {behind} against {wall}");
    let in_front = added(Some(covering(-3.0, 0.6)));
    assert!(in_front.abs().max_element() < 0.01, "none from the halo behind the quad: {in_front}");
}

/// Rain at its heaviest.
fn rain(packet: &mut FramePacket) {
    packet.precipitation.layers[0] =
        Some(Precipitation { kind: PrecipitationKind::Rain, density: 1.0, size: 1.0, speed: 1.0 });
}

/// The effects' and the rain's pipelines over the grid (M6 V14b): a desktop's renderer whose frames have effects
/// and rain but don't light the grid builds none and draws as one without the grid, byte for byte; its first lit
/// frame builds the effects' twin and the rain's; and a load that declares the grid with effects and rain builds them
/// all, so the first lit frame builds nothing.
#[test]
#[ignore = "needs a GPU"]
fn the_lookups_are_built_only_where_the_grid_is() {
    let busy = |lit: bool| {
        move |packet: &mut FramePacket| {
            foggy(lit)(packet);
            packet.lights.push(lamp(Vec3::new(0.0, 1.0, -7.0), 3.0));
            packet.vfx.sprites.push(covering(-11.0, 0.6));
            rain(packet);
        }
    };
    let mut plain = Harness::new(temporal_settings());
    let mut tier = Harness::new(froxel_settings());
    for harness in [&mut plain, &mut tier] {
        harness.add_wall(-13.0, WALL);
    }
    for _ in 0..3 {
        let (a, b) = (plain.render(busy(false)), tier.render(busy(false)));
        assert_eq!(differing(&a.pixels, &b.pixels), 0, "byte for byte");
    }
    let (plain_stats, tier_stats) = (plain.renderer.stats(), tier.renderer.stats());
    assert_eq!(tier.render_pipelines(), plain.render_pipelines(), "no pipeline");
    assert_eq!(tier_stats.vfx.pipelines, plain_stats.vfx.pipelines);
    // The rain's drops and its fused far sheets (M6 Y5c), on both.
    assert_eq!((tier_stats.precipitation.pipelines, plain_stats.precipitation.pipelines), (2, 2));
    let before = tier.render_pipelines();
    tier.render(busy(true));
    let stats = tier.renderer.stats();
    assert_eq!(stats.froxels.passes, 2, "lit");
    assert_eq!(stats.precipitation.pipelines, 4, "the rain's over the grid, drops and sheets");
    assert_eq!(stats.vfx.pipelines, plain_stats.vfx.pipelines + 1, "the sprites' colour twin");
    assert_eq!(tier.render_pipelines(), before + 4, "the composite and the three lookups");

    // Declared: the first lit frame builds nothing.
    let mut declared = Harness::new(froxel_settings());
    declared.add_wall(-13.0, WALL);
    declared.render(|_| {});
    let inventory = PipelineInventory {
        froxels: true,
        effects: true,
        precipitation: true,
        ..PipelineInventory::default()
    };
    assert!(declared.renderer.prewarm(&inventory) > 0, "the declaration builds them");
    let (built, builds) = (declared.render_pipelines(), declared.renderer.stats().pipelines.first_use_builds);
    declared.render(busy(true));
    let stats = declared.renderer.stats();
    assert_eq!(stats.froxels.passes, 2, "lit");
    assert_eq!(stats.precipitation.pipelines, 4);
    assert_eq!(declared.render_pipelines(), built, "none at the first lit frame");
    assert_eq!(stats.pipelines.first_use_builds, builds, "and no first use");
}

/// A load's warm-up over a rain pass made already without the grid (a rainy zone before, M6 V14b's review): the
/// warm-up's threads build the rain's pipeline over the grid, and taking it in builds nothing on this thread; the
/// first lit frame then builds nothing either.
#[test]
#[ignore = "needs a GPU"]
fn a_warm_up_builds_the_rains_lookup_for_a_pass_made_already() {
    let mut harness = Harness::new(froxel_settings());
    harness.add_wall(-13.0, WALL);
    for _ in 0..2 {
        harness.render(|packet| {
            foggy(false)(packet);
            rain(packet);
        });
    }
    assert_eq!(
        harness.renderer.stats().precipitation.pipelines,
        2,
        "the rain's pass, plain: drops and sheets"
    );
    let on_this_thread = |stats: sapphire_render::PipelineStats| stats.prewarmed - stats.warmed_off_frame;
    let before = harness.renderer.stats().pipelines;
    let inventory = PipelineInventory { froxels: true, precipitation: true, ..PipelineInventory::default() };
    let request = harness.renderer.warm(&inventory);
    for _ in 0..30_000 {
        if harness.renderer.is_warm(request) {
            break;
        }
        harness.renderer.take_in_warm_up();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(harness.renderer.is_warm(request), "the warm-up is taken in");
    let after = harness.renderer.stats().pipelines;
    assert!(after.warmed_off_frame > before.warmed_off_frame, "the warm-up's threads built");
    assert_eq!(on_this_thread(after), on_this_thread(before), "taking it in builds nothing on this thread");
    assert_eq!(after.frame_thread_builds, before.frame_thread_builds);
    let built = harness.render_pipelines();
    harness.render(|packet| {
        foggy(true)(packet);
        packet.lights.push(lamp(Vec3::new(0.0, 1.0, -7.0), 3.0));
        rain(packet);
    });
    let stats = harness.renderer.stats();
    assert_eq!(stats.froxels.passes, 2, "lit");
    assert_eq!(stats.precipitation.pipelines, 4, "the rain's over the grid, warmed");
    assert_eq!(harness.render_pipelines(), built, "none at the first lit frame");
    assert_eq!(stats.pipelines.first_use_builds, after.first_use_builds, "and no first use");
}

/// The phones (M6 V14b): a load that declares the grid with effects and rain, and frames that ask for the grid with
/// a covering quad and rain, build no lookup: the pipelines and pixels of a renderer whose load declares the effects
/// and rain alone and whose frames never ask.
#[test]
#[ignore = "needs a GPU"]
fn the_phones_build_no_lookup_with_effects_and_rain_declared() {
    let busy = |lit: bool| {
        move |packet: &mut FramePacket| {
            foggy(lit)(packet);
            packet.lights.push(lamp(Vec3::new(0.0, 1.0, -7.0), 3.0));
            packet.vfx.sprites.push(covering(-11.0, 0.6));
            rain(packet);
        }
    };
    let table = TierTable::shipped();
    for id in [TierId::MobileHigh, TierId::MobileLow] {
        let settings = table.get(id).render_settings();
        let mut plain = Harness::new(settings);
        let mut asked = Harness::new(settings);
        for harness in [&mut plain, &mut asked] {
            harness.add_wall(-13.0, WALL);
        }
        let without =
            PipelineInventory { effects: true, precipitation: true, ..PipelineInventory::default() };
        let declared = PipelineInventory { froxels: true, ..without.clone() };
        assert_eq!(
            asked.renderer.prewarm(&declared),
            plain.renderer.prewarm(&without),
            "{id}: the same builds"
        );
        for _ in 0..3 {
            let (a, b) = (plain.render(busy(false)), asked.render(busy(true)));
            assert_eq!(differing(&a.pixels, &b.pixels), 0, "{id}: byte for byte");
        }
        let (plain_stats, asked_stats) = (plain.renderer.stats(), asked.renderer.stats());
        assert_eq!(asked_stats.froxels, Default::default(), "{id}: no grid");
        assert_eq!(asked_stats.vfx.pipelines, plain_stats.vfx.pipelines, "{id}: no effects twin");
        assert_eq!(
            asked_stats.precipitation.pipelines, plain_stats.precipitation.pipelines,
            "{id}: no rain's"
        );
        assert_eq!(asked.render_pipelines(), plain.render_pipelines(), "{id}: no pipeline");
        assert_eq!(asked_stats.pipelines.first_use_builds, plain_stats.pipelines.first_use_builds, "{id}");
    }
}

/// The rain's lookup by depth (M6 V14b): with the lamp's halo between 4 m and 10 m and a wall at 13 m, drops, many
/// behind the halo, take its light with the lookups on (against the same frames with them off); with a roof over
/// everything farther than 3 m, so every drop left falls in front of the halo, none take any, though the wall behind
/// them has the halo in front of it (a drop reads at its own depth, not the scene's).
#[test]
#[ignore = "needs a GPU"]
fn the_rain_takes_the_halos_light_in_front_and_none_behind() {
    let light = lamp(Vec3::new(0.0, 1.0, -7.0), 3.0);
    // Roofed far above the rain's box wherever z < -3 m: the drops under it collapse, out of view.
    let near_only = {
        let mut map = sapphire_render::ShelterMap::open([-20.0, -20.0], 1.0, 40);
        for row in 0..=16 {
            map.heights[row * 40..(row + 1) * 40].fill(sapphire_render::precipitation::encode_height(60.0));
        }
        std::sync::Arc::new(map)
    };
    let brighter = |roofed: bool| {
        let settings = RenderSettings {
            precipitation: sapphire_render::PrecipitationSettings {
                splashes: false,
                ..froxel_settings().precipitation
            },
            ..froxel_settings()
        };
        let mut off = Harness::new(settings);
        let mut on = Harness::new(settings);
        for harness in [&mut off, &mut on] {
            harness.add_wall(-13.0, WALL);
        }
        let (mut a, mut b) = (off.render(|_| {}), on.render(|_| {}));
        for _ in 0..3 {
            for (harness, frame, lookups) in [(&mut off, &mut a, false), (&mut on, &mut b, true)] {
                *frame = harness.render(|packet| {
                    packet.fog = fog();
                    packet.froxels = Some(FroxelAir { lookups_off: !lookups, ..FroxelAir::default() });
                    packet.lights.push(light);
                    rain(packet);
                    packet.precipitation.shelter = roofed.then(|| near_only.clone());
                });
            }
        }
        let stats = on.renderer.stats();
        assert!(stats.froxels.passes == 2 && stats.precipitation.drops > 0, "lit, raining");
        assert_eq!(stats.precipitation.pipelines, 4, "the rain's over the grid, drops and sheets");
        let lit = |a: &[u8; 4], b: &[u8; 4]| (0..3).any(|channel| b[channel] >= a[channel].saturating_add(3));
        let darker =
            |a: &[u8; 4], b: &[u8; 4]| (0..3).any(|channel| a[channel] >= b[channel].saturating_add(3));
        let brighter = a.pixels.iter().zip(&b.pixels).filter(|(a, b)| lit(a, b)).count();
        let dimmer = a.pixels.iter().zip(&b.pixels).filter(|(a, b)| darker(a, b)).count();
        (brighter, dimmer)
    };
    let (behind, dimmer) = brighter(false);
    assert!(behind > 20, "drops behind the halo take its light: {behind} pixels");
    assert_eq!(dimmer, 0, "and none darken");
    let (in_front, dimmer) = brighter(true);
    assert!(
        in_front == 0 && dimmer == 0,
        "drops in front of the halo take none: {in_front} and {dimmer} pixels"
    );
}
