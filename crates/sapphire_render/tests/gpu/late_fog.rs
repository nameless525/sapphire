//! Fog volumes on what draws after the resolve (M6 V17): the effects (sprites and ribbons, meshes, stateless
//! particles), the rain and the beams take a frame's volumes as the meshes do. Through a volume each dims, and takes
//! its light, as the model says and as a mesh at the same point does; a beam thickens in one; out of one they draw as
//! before, to the bit; under water each takes the water's fog; with the froxel grid on the draws and the composite
//! agree inside a volume, and the lookups' clamps hold no more than the grid's steps; and a load that declares volumes
//! builds all of it, so a camera going into a volume builds nothing on any tier, nor after a shader reload or a tier
//! change. A tier's setting (`FogVolumeSettings::after_resolve`) leaves each family on the layers' fog alone, and has
//! the beams dim without thickening. Run with
//! `cargo test -p sapphire_render --test gpu late_fog:: -- --ignored --test-threads=1`.
//!
//! Over [`vfx`](super::vfx)'s harness: a flat grey sky, the camera at the origin looking down -Z.

use glam::{Mat4, Quat, Vec2, Vec3};
use sapphire_look::{Precipitation, PrecipitationKind};
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::{
    Beam, BeamFogVolumes, DirectionalLight, Fog, FogLayer, FogVolume, FogVolumeSettings, FogVolumeShape,
    FramePacket, FroxelAir, HeightFog, LateFogVolumes, PipelineInventory, RenderSettings, ShaderFile,
    ShadowSettings, Underwater, VfxMesh, VfxMeshShape, VfxPattern, VfxSprite,
};

use super::vfx::{GREY, Harness, SIDE, TOLERANCE, assert_near, dot, paths, temporal_settings};
use super::vfx_stateless;

const WALL: Vec3 = Vec3::new(0.05, 0.1, 0.05);
const COLOR: Vec3 = Vec3::new(0.7, 0.4, 0.2);

/// Thin layers, so the volumes show through them.
fn fog() -> Fog {
    Fog {
        near: FogLayer { color: Vec3::new(0.6, 0.5, 0.4), density: 0.002, start: 1.0 },
        far: FogLayer::default(),
        height: HeightFog { color: Vec3::new(0.4, 0.5, 0.6), density: 0.004, falloff: 0.1, base: 0.0 },
        sun_inscatter: Vec3::ZERO,
        characters: 1.0,
    }
}

/// A box of fog across the whole view from `near` to `far` metres ahead.
fn bank(near: f32, far: f32, density: f32) -> FogVolume {
    FogVolume {
        center: Vec3::new(0.0, 0.0, -0.5 * (near + far)),
        shape: FogVolumeShape::Box { half_extents: Vec3::new(60.0, 60.0, 0.5 * (far - near)) },
        yaw: 0.0,
        density,
        color: Some(Vec3::new(0.2, 0.55, 0.9)),
        falloff: 0.0,
        edge: 0.0,
        darkness: 0.0,
    }
}

/// A covering quad wide enough that its middle pixels' fog is its corners' mean within the vertex's error.
fn quad(z: f32) -> VfxSprite {
    VfxSprite { additive: 0.0, ..dot(Vec3::new(0.0, 0.0, z), 0.8, COLOR) }
}

fn card(z: f32) -> VfxMesh {
    VfxMesh {
        shape: VfxMeshShape::Card,
        position: Vec3::new(0.0, 0.0, z),
        rotation: Quat::IDENTITY,
        scale: Vec3::new(1.5, 1.5, 1.0),
        color: COLOR,
        alpha: 1.0,
        additive: 0.0,
        soft: 1e-3,
        fog: 1.0,
        pattern: VfxPattern::Solid,
        tiling: Vec2::ONE,
        scroll: Vec2::ZERO,
        erosion: None,
        flipbook: None,
    }
}

fn lamp(light: f32) -> Beam {
    Beam {
        position: Vec3::new(0.0, 1.5, -6.0),
        direction: Vec3::NEG_Y,
        half_angle: 0.5,
        radius: 0.1,
        length: 3.0,
        softness: 0.6,
        light: Vec3::new(1.0, 0.72, 0.42) * light,
    }
}

fn rain(packet: &mut FramePacket) {
    packet.precipitation.layers[0] =
        Some(Precipitation { kind: PrecipitationKind::Rain, density: 1.0, size: 1.0, speed: 1.0 });
}

/// One of every family after the resolve.
fn every_family(packet: &mut FramePacket) {
    packet.vfx.sprites.push(quad(-11.0));
    packet.vfx.meshes.push(card(-9.0));
    vfx_stateless::burst(&mut packet.vfx);
    packet.beams.push(lamp(8.0));
    rain(packet);
}

/// What a load declares for [`every_family`] in volumes.
fn declared() -> PipelineInventory {
    PipelineInventory {
        fog_volumes: true,
        effects: true,
        effect_meshes: true,
        stateless_effects: true,
        precipitation: true,
        beams: true,
        ..PipelineInventory::default()
    }
}

fn differing(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

/// How much of a light straight ahead at `distance` comes through `volumes`' extinction alone.
fn through(volumes: &[FogVolume], dir: Vec3, distance: f32) -> f32 {
    volumes.iter().map(|volume| (-volume.depth(Vec3::ZERO, dir, distance)).exp()).product()
}

/// A covering sprite and an effect mesh inside a volume take the model's fog, which is what a mesh's glowing surface
/// at the same point takes, in the main pass and over temporal AA's resolve.
#[test]
#[ignore = "needs a GPU"]
fn a_surface_of_each_effect_family_fogs_in_a_volume_as_a_mesh_there_does() {
    for (path, settings) in paths() {
        let volumes = [bank(4.0, 20.0, 0.12)];
        let shown = |fill: &dyn Fn(&mut FramePacket), wall: bool| {
            let mut harness = Harness::new(settings);
            if wall {
                harness.add_wall(-10.0, COLOR);
            }
            let mut frame = harness.render(|_| {});
            for _ in 0..3 {
                frame = harness.render(|packet| {
                    packet.fog = fog();
                    packet.fog_volumes.extend(volumes);
                    fill(packet);
                });
            }
            assert!(harness.renderer.stats().fog.volume_constants, "{path}");
            frame.middle()
        };
        let mesh = shown(&|_| {}, true);
        let ray = fog().ray_through(
            Vec3::ZERO,
            Vec3::NEG_Z,
            10.0,
            1.0,
            (Vec3::splat(GREY), Vec3::Z),
            (&volumes, &[]),
        );
        assert!((0.3..0.7).contains(&ray.transmittance), "the test's fog: {}", ray.transmittance);
        assert_near(mesh, ray.apply(COLOR), path);
        let sprite = shown(&|packet| packet.vfx.sprites.push(quad(-10.0)), false);
        assert_near(sprite, mesh, &format!("{path}: a covering sprite"));
        let drawn = shown(&|packet| packet.vfx.meshes.push(card(-10.0)), false);
        assert_near(drawn, mesh, &format!("{path}: an effect mesh"));
    }
}

/// What adds light (a stateless burst and a beam) comes through a volume standing in front of it by the model's
/// transmittance, pixel by pixel; the rain behind a volume nothing comes through is the volume's own light, so the
/// frame is the frame without rain but for the drops in front of it.
#[test]
#[ignore = "needs a GPU"]
fn light_and_rain_behind_a_volume_dim_by_its_transmittance() {
    type Fill = fn(&mut FramePacket);
    let burst: Fill = |packet| vfx_stateless::burst(&mut packet.vfx);
    let beam: Fill = |packet| packet.beams.push(lamp(8.0));
    for (path, settings) in paths() {
        for (what, fill, ahead) in [("a stateless burst", burst, 7.0), ("a beam", beam, 6.0)] {
            let mut harness = Harness::new(settings);
            harness.add_wall(-20.0, Vec3::ZERO);
            let volumes = [bank(1.0, 3.0, 0.4)];
            let mut added = |volumes: &[FogVolume]| {
                let mut frames = [false, true].map(|lit| {
                    let mut frame = harness.render(|_| {});
                    for _ in 0..3 {
                        frame = harness.render(|packet| {
                            packet.fog = fog();
                            packet.fog_volumes.extend_from_slice(volumes);
                            if lit {
                                fill(packet);
                            }
                        });
                    }
                    frame
                });
                let [without, with] = &mut frames;
                (0..SIDE * SIDE)
                    .map(|at| (at % SIDE, at / SIDE))
                    .map(|at| with.linear(at) - without.linear(at))
                    .collect::<Vec<Vec3>>()
            };
            let (clear, dimmed) = (added(&[]), added(&volumes));
            let mut compared = 0;
            for (at, (clear, dimmed)) in clear.iter().zip(&dimmed).enumerate() {
                let side = SIDE as f32;
                let (x, y) = ((at as u32 % SIDE) as f32 + 0.5, (at as u32 / SIDE) as f32 + 0.5);
                let dir = Vec3::new(2.0 * x / side - 1.0, 1.0 - 2.0 * y / side, -1.0).normalize();
                let expected = *clear * through(&volumes, dir, ahead * 2.0);
                assert!(
                    (*dimmed - expected).abs().max_element() < TOLERANCE,
                    "{path}: {what} at {x}, {y}: {dimmed} against {expected}"
                );
                compared += usize::from(clear.max_element() > 0.06);
            }
            assert!(compared > 10, "{path}: {what} shows: {compared} pixels");
        }
        // Rain: a bank from 2 m that lets nothing through.
        let rained = |after_resolve: LateFogVolumes| {
            let fog_volumes = FogVolumeSettings { after_resolve, ..FogVolumeSettings::default() };
            let mut harness = Harness::new(RenderSettings { fog_volumes, ..settings });
            harness.add_wall(-20.0, Vec3::ZERO);
            let mut frames = [false, true].map(|raining| {
                let mut frame = harness.render(|_| {});
                for _ in 0..3 {
                    frame = harness.render(|packet| {
                        packet.fog = fog();
                        packet.fog_volumes.push(bank(0.2, 18.0, 6.0));
                        if raining {
                            rain(packet);
                        }
                    });
                }
                frame
            });
            let [dry, wet] = &mut frames;
            let far = |a: &[u8; 4], b: &[u8; 4]| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 3);
            dry.pixels.iter().zip(&wet.pixels).filter(|(a, b)| far(a, b)).count()
        };
        let (volumes, layers) = (rained(LateFogVolumes::ALL), rained(LateFogVolumes::OFF));
        assert!(layers > 100, "{path}: rain on the layers' fog alone shows over the bank: {layers}");
        assert!(volumes * 20 < layers, "{path}: in the bank it takes its light: {volumes} of {layers}");
    }
}

/// A covering sprite and an effect mesh are the mesh there in a dark volume, with the camera inside one, and both.
#[test]
#[ignore = "needs a GPU"]
fn a_surface_of_each_effect_family_fogs_as_a_mesh_in_the_dark_and_from_inside() {
    for (path, settings) in paths() {
        for (what, volume) in [
            ("in a dark volume", FogVolume { darkness: 0.9, ..bank(4.0, 20.0, 0.12) }),
            ("from inside", bank(-6.0, 20.0, 0.08)),
            ("from inside, dark", FogVolume { darkness: 0.7, ..bank(-6.0, 20.0, 0.08) }),
        ] {
            surfaces_agree(settings, &format!("{path}, {what}"), |packet| packet.fog_volumes.push(volume));
        }
    }
}

/// Under water a covering sprite and an effect mesh take the water's fog as the mesh there does.
#[test]
#[ignore = "needs a GPU"]
fn a_surface_of_each_effect_family_fogs_under_water_as_a_mesh_there_does() {
    for (path, settings) in paths() {
        surfaces_agree(settings, &format!("{path}, under water"), |packet| {
            packet.underwater = Some(water(0.1))
        });
    }
}

/// Holds a covering sprite and an effect mesh at 10 m to the glowing wall there, in `air`.
fn surfaces_agree(settings: RenderSettings, what: &str, air: impl Fn(&mut FramePacket)) {
    let shown = |fill: &dyn Fn(&mut FramePacket), wall: bool| {
        let mut harness = Harness::new(settings);
        if wall {
            harness.add_wall(-10.0, COLOR);
        }
        let mut frame = harness.render(|_| {});
        for _ in 0..3 {
            frame = harness.render(|packet| {
                packet.fog = fog();
                air(packet);
                fill(packet);
            });
        }
        frame.middle()
    };
    let mesh = shown(&|_| {}, true);
    assert!((mesh - COLOR).abs().max_element() > 0.1, "{what}: the air shows: {mesh}");
    assert_near(
        shown(&|packet| packet.vfx.sprites.push(quad(-10.0)), false),
        mesh,
        &format!("{what}: a sprite"),
    );
    assert_near(
        shown(&|packet| packet.vfx.meshes.push(card(-10.0)), false),
        mesh,
        &format!("{what}: a mesh"),
    );
}

/// The view wholly under a surface 10 m up.
fn water(density: f32) -> Underwater {
    Underwater { surface_y: 10.0, tint: Vec3::new(0.05, 0.2, 0.25), density, frozen: false }
}

/// Under water a beam's light comes through the water by its extinction, pixel by pixel, and rain in water nothing
/// comes through is the water.
#[test]
#[ignore = "needs a GPU"]
fn a_beam_and_the_rain_take_the_waters_fog() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.add_wall(-20.0, Vec3::ZERO);
        let mut shot = |under: Option<Underwater>, fill: &dyn Fn(&mut FramePacket)| {
            let mut frame = harness.render(|_| {});
            for _ in 0..3 {
                frame = harness.render(|packet| {
                    packet.fog = fog();
                    packet.underwater = under;
                    fill(packet);
                });
            }
            assert_eq!(harness.renderer.stats().fog.underwater, under.is_some(), "{path}");
            frame
        };
        let beam = |packet: &mut FramePacket| packet.beams.push(lamp(8.0));
        let mut added = |under| {
            let (without, with) = (shot(under, &|_| {}), shot(under, &beam));
            (0..SIDE * SIDE)
                .map(|at| (at % SIDE, at / SIDE))
                .map(|at| with.linear(at) - without.linear(at))
                .collect::<Vec<Vec3>>()
        };
        let density = 0.15;
        let (clear, dimmed) = (added(None), added(Some(water(density))));
        let mut compared = 0;
        for (at, (clear, dimmed)) in clear.iter().zip(&dimmed).enumerate() {
            let side = SIDE as f32;
            let (x, y) = ((at as u32 % SIDE) as f32 + 0.5, (at as u32 / SIDE) as f32 + 0.5);
            let dir = Vec3::new(2.0 * x / side - 1.0, 1.0 - 2.0 * y / side, -1.0);
            // The beam hangs about a vertical axis 6 m off, so a ray's march has its middle over the axis's nearest
            // point to it on the ground.
            let flat = Vec3::new(dir.x, 0.0, dir.z);
            let expected = *clear * (-density * 6.0 / flat.length_squared() * dir.length()).exp();
            assert!(
                (*dimmed - expected).abs().max_element() < TOLERANCE,
                "{path}: the beam at {x}, {y}: {dimmed} against {expected}"
            );
            compared += usize::from((*clear - expected).max_element() > 2.0 * TOLERANCE);
        }
        assert!(compared > 10, "{path}: the water shows on the beam: {compared} pixels");
        let mut falls = |under| {
            let (dry, wet) = (shot(under, &|_| {}), shot(under, &rain));
            let far = |a: &[u8; 4], b: &[u8; 4]| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 3);
            dry.pixels.iter().zip(&wet.pixels).filter(|(a, b)| far(a, b)).count()
        };
        let (air, under) = (falls(None), falls(Some(water(6.0))));
        assert!(air > 100, "{path}: the rain shows in the air: {air}");
        assert!(under * 20 < air, "{path}: under thick water it is the water: {under} of {air}");
    }
}

/// A beam inside a volume thickens by the volume's extinction, up to four times a clear one's light: the beam in a
/// thin bank no wider than itself is brighter than in clear air, though the bank dims it, and the dark of a cave (a
/// volume whose darkness takes its light) dims it no more than the same volume lit, so it reads as its lantern does.
#[test]
#[ignore = "needs a GPU"]
fn a_beam_thickens_inside_a_volume_and_its_darkness_takes_nothing_from_it() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.add_wall(-20.0, Vec3::ZERO);
        let mut light = |volumes: &[FogVolume]| {
            let mut shown = [Vec3::ZERO; 2];
            for (lit, shown) in [false, true].into_iter().zip(&mut shown) {
                for _ in 0..3 {
                    *shown = harness
                        .render(|packet| {
                            packet.fog = Fog { near: FogLayer::default(), ..fog() };
                            packet.fog.height.density = 1e-5;
                            packet.fog_volumes.extend_from_slice(volumes);
                            if lit {
                                packet.beams.push(lamp(9.0));
                            }
                        })
                        .middle();
                }
            }
            shown[1] - shown[0]
        };
        let clear = light(&[]);
        let mist = bank(4.0, 8.0, 0.01);
        let thick = light(&[mist]);
        // 200 × 0.01 a metre: 1 + 2 of the clear air's, through up to 2 m of it.
        let share = thick.x / clear.x;
        assert!(clear.x > 0.02, "{path}: the beam shows: {clear}");
        assert!((2.6..3.1).contains(&share), "{path}: {share} of the clear beam ({thick} of {clear})");
        let dark = light(&[FogVolume { darkness: 0.9, ..mist }]);
        assert_near(dark, thick, &format!("{path}: in the dark"));
    }
}

/// Out of every volume (one behind the camera, drawn and reaching no ray) each family draws as with none, to the
/// bit; and with no volume in the frame, a renderer whose pipelines take the constants draws as one whose never did.
#[test]
#[ignore = "needs a GPU"]
fn outside_a_volume_every_family_draws_as_without_one_to_the_bit() {
    for (path, settings) in paths() {
        let mut never = Harness::new(settings);
        let mut takes = Harness::new(settings);
        for harness in [&mut never, &mut takes] {
            harness.add_wall(-13.0, WALL);
        }
        takes.renderer.prewarm(&declared());
        for behind in [false, false, true, true] {
            let a = never.render(|packet| {
                packet.fog = fog();
                every_family(packet);
            });
            let b = takes.render(|packet| {
                packet.fog = fog();
                if behind {
                    packet.fog_volumes.push(FogVolume {
                        center: Vec3::new(0.0, 0.0, 40.0),
                        shape: FogVolumeShape::Ellipsoid { radii: Vec3::splat(10.0) },
                        ..bank(0.0, 1.0, 0.5)
                    });
                }
                every_family(packet);
            });
            assert!(
                takes.renderer.stats().fog.volume_constants && !never.renderer.stats().fog.volume_constants
            );
            assert_eq!(differing(&a.pixels, &b.pixels), 0, "{path}, a volume behind: {behind}");
        }
    }
}

/// A load that declares fog volumes with the families builds all of it at its warm-up, on every tier: a camera going
/// into a volume builds nothing, nor after a shader reload, nor on the tier it changes to; the families' pipelines
/// are as many as without volumes.
#[test]
#[ignore = "needs a GPU"]
fn a_declared_load_takes_a_camera_into_a_volume_building_nothing_on_every_tier() {
    let table = TierTable::shipped();
    let inside = |packet: &mut FramePacket| {
        packet.fog = fog();
        packet.fog_volumes.push(bank(-4.0, 20.0, 0.1));
        every_family(packet);
    };
    let outside = |packet: &mut FramePacket| {
        packet.fog = fog();
        every_family(packet);
    };
    let families = |harness: &Harness| {
        let stats = harness.renderer.stats();
        (stats.vfx.pipelines, stats.precipitation.pipelines, stats.beams.pipelines)
    };
    for (id, next) in [
        (TierId::DesktopHigh, TierId::DesktopLow),
        (TierId::DesktopLow, TierId::MobileLow),
        (TierId::MobileHigh, TierId::DesktopHigh),
        (TierId::MobileLow, TierId::MobileHigh),
    ] {
        let mut harness = Harness::new(table.get(id).render_settings());
        harness.add_wall(-13.0, WALL);
        let mut plain = Harness::new(table.get(id).render_settings());
        plain.renderer.prewarm(&PipelineInventory { fog_volumes: false, ..declared() });
        let request = harness.renderer.warm(&declared());
        for _ in 0..30_000 {
            if harness.renderer.is_warm(request) {
                break;
            }
            harness.renderer.take_in_warm_up();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(harness.renderer.is_warm(request), "{id}: taken in");
        assert_eq!(families(&harness), families(&plain), "{id}: the families' pipelines without volumes");
        harness.render(outside);
        let first = harness.renderer.stats().pipelines.first_use_builds;
        let held = harness.render_pipelines();
        let quiet = |harness: &mut Harness, what: &str, first: u32, held: usize| {
            let clear = harness.render(outside);
            let fogged = harness.render(inside);
            let stats = harness.renderer.stats();
            assert_eq!(stats.fog.volumes_drawn, 1, "{what}");
            assert_eq!(stats.pipelines.first_use_builds, first, "{what}: into the volume");
            assert_eq!(harness.render_pipelines(), held, "{what}: no pipeline more");
            assert!(differing(&clear.pixels, &fogged.pixels) > 1000, "{what}: the volume shows");
            fogged
        };
        let before = quiet(&mut harness, &format!("{id}"), first, held);

        // A reload keeps what each takes: the same picture from the same scene.
        let compiled_in = harness.renderer.shader_sources().clone();
        let mut sources = compiled_in.clone();
        for file in [ShaderFile::Vfx, ShaderFile::Beams, ShaderFile::Precipitation] {
            let edited = format!("{}\n// edited\n", sources.get(file));
            sources.set(file, edited);
        }
        harness.renderer.set_shader_sources(&sources).expect("a valid edit");
        let first = harness.renderer.stats().pipelines.first_use_builds;
        let after = quiet(&mut harness, &format!("{id} reloaded"), first, held);
        // The rain falls on between them, so the frames compare where they fog: by their mean.
        let mean = |frame: &super::vfx::Frame| {
            (0..SIDE * SIDE).map(|at| frame.linear((at % SIDE, at / SIDE))).sum::<Vec3>()
                / (SIDE * SIDE) as f32
        };
        assert!((mean(&before) - mean(&after)).abs().max_element() < 0.004, "{id}: as before the reload");

        // A tier change carries them (one needs the compiled-in shaders back).
        harness.renderer.set_shader_sources(&compiled_in).expect("the shaders it had");
        harness.change_tier(table.get(next).render_settings());
        harness.render(outside);
        let first = harness.renderer.stats().pipelines.first_use_builds;
        let held = harness.render_pipelines();
        quiet(&mut harness, &format!("{id} to {next}"), first, held);
        assert_eq!(harness.renderer.stats().pipelines.first_use_builds, first);
    }
}

/// With the grid on and a volume drawn (V14b's bar, at a volume): the composite takes back the volume's light where a
/// caster shadows it, over a wall behind it, and a covering quad over the same air adds back the same, its own fog
/// holding the volume's light too; and against the same frames with the lookups' clamps edited out, rain falling
/// through it all, neither clamp changes a pixel at half the sun's share, nor at all of it more than the grid's steps.
#[test]
#[ignore = "needs a GPU"]
fn the_grid_and_the_draws_agree_in_a_shadowed_volume_and_the_clamps_hold_its_steps_alone() {
    let settings =
        RenderSettings { froxels: true, shadows: Some(ShadowSettings::default()), ..temporal_settings() };
    let shot = |froxels: Option<f32>, at: Option<f32>, rains: bool, unclamped: bool| {
        let mut harness = Harness::new(settings);
        if unclamped {
            let mut sources = harness.renderer.shader_sources().clone();
            for (file, clamped, bare) in [
                (
                    ShaderFile::Vfx,
                    "max(out.air.rgb + in_front * out.core.a, vec3<f32>(0.0))",
                    "(out.air.rgb + in_front * out.core.a)",
                ),
                (
                    ShaderFile::Precipitation,
                    "max(drop.rgb + in_front * drop.a, vec3<f32>(0.0))",
                    "(drop.rgb + in_front * drop.a)",
                ),
            ] {
                let text = sources.get(file).to_owned();
                assert_eq!(text.matches(clamped).count(), 1, "the clamp's text");
                sources.set(file, text.replace(clamped, bare));
            }
            harness.renderer.set_shader_sources(&sources).expect("a valid edit");
        }
        harness.add_wall(-40.0, Vec3::ZERO);
        // Beside the view, between it and the light from +X, along all of it.
        let corners = [[-40.0, -40.0], [40.0, -40.0], [40.0, 40.0], [-40.0, 40.0]];
        let place = Mat4::from_translation(Vec3::new(45.0, 0.0, -30.0))
            * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        harness.add_flat(&corners, vec![0, 1, 2, 0, 2, 3], place, WALL);
        let mut frame = harness.render(|_| {});
        for _ in 0..5 {
            frame = harness.render(|packet| {
                packet.fog = Fog { sun_inscatter: Vec3::new(0.3, 0.2, 0.1), ..fog() };
                packet.sun = DirectionalLight {
                    direction: Vec3::new(-1.0, -0.2, 0.0).normalize(),
                    color: Vec3::ONE,
                    intensity: 1.0,
                };
                packet.froxels = froxels.map(|sun_share| FroxelAir { sun_share, ..FroxelAir::default() });
                packet.fog_volumes.push(bank(3.0, 18.0, 0.15));
                if let Some(z) = at {
                    let black = VfxSprite { color: Vec3::ZERO, half_width: 2.0, half_length: 2.0, ..quad(z) };
                    packet.vfx.sprites.push(black);
                }
                if rains {
                    rain(packet);
                }
            });
        }
        assert_eq!(harness.renderer.stats().froxels.passes, if froxels.is_some() { 2 } else { 0 });
        frame
    };
    // Behind the volume, where the quad's air is the wall's: what the grid takes back is the same through either.
    let taken =
        |at: Option<f32>| shot(None, at, false, false).middle() - shot(Some(1.0), at, false, false).middle();
    let (wall, sprite) = (taken(None), taken(Some(-20.0)));
    assert!(wall.max_element() > 0.05, "the caster's shadow takes light from the volume: {wall}");
    assert_near(sprite, wall, "the quad adds back what the composite took");
    // And inside it, wholly in shadow, the darkest the lookup can leave a draw: at the share of the sun the goldens'
    // zones take neither clamp bites, in the dry or the rain. At all of it a draw's light is the grid's, less what the
    // grid takes back, so nothing but the grid's steps is left, which the clamps hold at none.
    for (at, rains) in [(-8.0, false), (-14.0, true), (-20.0, true)] {
        let held = |share: f32| {
            let (kept, bare) =
                (shot(Some(share), Some(at), rains, false), shot(Some(share), Some(at), rains, true));
            let light = (0..SIDE * SIDE)
                .map(|pixel| (pixel % SIDE, pixel / SIDE))
                .map(|pixel| (kept.linear(pixel) - bare.linear(pixel)).abs().max_element())
                .fold(0.0, f32::max);
            (differing(&kept.pixels, &bare.pixels), light)
        };
        assert_eq!(held(0.5), (0, 0.0), "the clamps at {at}, rain: {rains}");
        // In light, not codes, whose steps near black are small: a thousandth of white is 3.
        let (pixels, light) = held(1.0);
        assert!(light < 0.005, "the grid's steps at {at}, rain {rains}: {light} on {pixels} pixels");
    }
}

/// A tier's setting says each family on its own: one left off draws on the layers' fog alone, as with no volume,
/// whatever the others take; and beams that only dim come through a volume in front as those in full do, and thicken
/// in none.
#[test]
#[ignore = "needs a GPU"]
fn each_family_takes_the_volumes_by_its_own_setting() {
    for (path, settings) in paths() {
        let shown =
            |after_resolve: LateFogVolumes, volume: Option<FogVolume>, fill: &dyn Fn(&mut FramePacket)| {
                let fog_volumes = FogVolumeSettings { after_resolve, ..FogVolumeSettings::default() };
                let mut harness = Harness::new(RenderSettings { fog_volumes, ..settings });
                harness.add_wall(-20.0, Vec3::ZERO);
                let mut frame = harness.render(|_| {});
                for _ in 0..3 {
                    frame = harness.render(|packet| {
                        packet.fog = fog();
                        packet.fog_volumes.extend(volume);
                        fill(packet);
                    });
                }
                frame
            };
        let (effects, rains) = (
            LateFogVolumes { effects: true, ..LateFogVolumes::OFF },
            LateFogVolumes { precipitation: true, ..LateFogVolumes::OFF },
        );
        let beams = |beams| LateFogVolumes { beams, ..LateFogVolumes::OFF };
        let (full, dim) = (beams(BeamFogVolumes::Full), beams(BeamFogVolumes::Dim));
        let front = Some(bank(1.0, 3.0, 0.6));
        // Wide enough that its soft edge leaves its middle pixels whole.
        let wide = VfxSprite { half_width: 3.0, half_length: 3.0, ..quad(-10.0) };
        let sprite = |packet: &mut FramePacket| packet.vfx.sprites.push(wide);
        let clear = shown(LateFogVolumes::ALL, None, &sprite).middle();
        let taken = shown(LateFogVolumes::ALL, front, &sprite).middle();
        assert!((taken - clear).abs().max_element() > 0.1, "{path}: the volume moves a sprite: {taken}");
        for (after_resolve, expected) in [(effects, taken), (rains, clear), (full, clear), (dim, clear)] {
            let what = format!("{path}: a sprite, {after_resolve:?}");
            assert_near(shown(after_resolve, front, &sprite).middle(), expected, &what);
        }
        // Rain behind a bank that lets nothing through shows over it only where it doesn't take it.
        let thick = Some(bank(0.2, 18.0, 6.0));
        let drops = |after_resolve| {
            let (dry, wet) = (shown(after_resolve, thick, &|_| {}), shown(after_resolve, thick, &rain));
            let far = |a: &[u8; 4], b: &[u8; 4]| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 3);
            dry.pixels.iter().zip(&wet.pixels).filter(|(a, b)| far(a, b)).count()
        };
        let (held, shines) =
            (drops(rains), drops(LateFogVolumes { precipitation: false, ..LateFogVolumes::ALL }));
        assert!(shines > 100 && held * 20 < shines, "{path}: the rain: {held} of {shines}");
        // A beam behind the bank, then in a mist no wider than itself.
        let light = |after_resolve, volume: Option<FogVolume>| {
            let beam = |packet: &mut FramePacket| packet.beams.push(lamp(8.0));
            let lit = shown(after_resolve, volume, &beam).middle();
            lit - shown(after_resolve, volume, &|_| {}).middle()
        };
        let bare = light(full, None);
        let behind = bare * through(&[bank(1.0, 3.0, 0.6)], Vec3::NEG_Z, 6.0);
        for (after_resolve, expected) in [(full, behind), (dim, behind), (effects, bare), (rains, bare)] {
            let what = format!("{path}: a beam behind the bank, {after_resolve:?}");
            assert_near(light(after_resolve, front), expected, &what);
        }
        let mist = bank(4.0, 8.0, 0.01);
        assert!(light(full, Some(mist)).x > bare.x * 1.5, "{path}: in full it thickens");
        let thin = bare * through(&[mist], Vec3::NEG_Z, 6.0);
        assert_near(light(dim, Some(mist)), thin, &format!("{path}: dimmed alone"));
    }
}
