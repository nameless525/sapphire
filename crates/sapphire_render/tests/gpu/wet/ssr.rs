//! Screen-space reflections' tests that need a GPU (M6 W10), on the wet surfaces' harness: a flooded floor
//! mirrors a lit wall standing on it, which the probe can't; a ray that leaves the screen reads the probe as a
//! renderer that traces nothing does; a dry frame traces nothing, dispatches no pass and draws to the byte as a
//! renderer without the trace; the trace is one compute pipeline, and the phones' tiers (and a desktop without
//! temporal AA's resolve) build none. Run with
//! `cargo test -p sapphire_render --test gpu ssr:: -- --ignored --test-threads=1`.

use sapphire_render::ScreenReflections;

use super::*;

/// A key from the camera's side and above, so the wall's face toward the camera is lit and the floor too.
const SLANT: Light = Light { lit_sky: false, key: 2.0, key_direction: Vec3::new(0.0, -0.6, -0.8) };

/// Where the floor mirrors the wall, seen from [`Harness::new`]'s camera: its reflected ray meets the wall about
/// 0.3 m up.
const UNDER_THE_WALL: [Vec3; 2] = [Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.3, 0.0, -1.0)];

/// Where the floor's reflected ray leaves the screen at its top before it meets anything.
const TOWARD_THE_EDGE: [Vec3; 2] = [Vec3::new(0.0, 0.0, 1.0), Vec3::new(-0.3, 0.0, 0.9)];

/// Desktop's wet surfaces under temporal AA's resolve, tracing at `resolution`.
fn tracing(resolution: ScreenReflections) -> RenderSettings {
    RenderSettings { temporal: true, screen_reflections: resolution, ..settings(EnvironmentSpecular::Full) }
}

/// A wall 2 m wide and 1.5 m tall standing on the floor 1.5 m behind its middle, facing the camera.
fn wall() -> Mesh {
    let vertex = |position: Vec3| Vertex {
        position: position.to_array(),
        normal: Vec3::Z.to_array(),
        outline_normal: Vec3::Z.to_array(),
        uv: [0.0, 0.0],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    };
    let corners = [
        Vec3::new(-1.0, 0.0, -1.5),
        Vec3::new(1.0, 0.0, -1.5),
        Vec3::new(1.0, 1.5, -1.5),
        Vec3::new(-1.0, 1.5, -1.5),
    ];
    let vertices: Vec<Vertex> = corners.into_iter().map(vertex).collect();
    let document = EnvironmentMaterial::default();
    let swizzles = vec![Swizzle::IDENTITY; document.textures().len()];
    let placeholder = Material::from_document(&document, &swizzles).expect("valid");
    let submeshes = vec![Submesh { first_index: 0, index_count: 6, material: 0 }];
    Mesh::from_vertices(
        &vertices,
        vec![0, 1, 2, 0, 2, 3],
        submeshes,
        vec![MaterialSlot::embedded("wall", placeholder)],
        PositionFormat::Float32,
    )
}

/// A black floor that floods into a mirror, the red room's probe about it, and a pale wall standing on it, on a
/// renderer tracing at `resolution`.
fn walled(resolution: ScreenReflections) -> Harness {
    let mut harness = Harness::new(tracing(resolution), &surface(0.0, 0.9, 0.0, None), 3.0, SLANT);
    harness.show(&red_room());
    let pale = upload_material(&mut harness.renderer, &surface(0.9, 0.9, 0.0, None));
    let bytes = wall().to_cooked().expect("cook");
    let mesh = harness.renderer.upload_mesh(Mesh::read(&bytes).expect("valid"), &[pale]).expect("upload");
    harness.added.push(MeshInstance { id: InstanceId(1), mesh, transform: Mat4::IDENTITY });
    harness
}

#[test]
#[ignore = "needs a GPU"]
fn a_flooded_floor_mirrors_the_wall_standing_on_it() {
    let mut traced = walled(ScreenReflections::Half);
    let mut probed = walled(ScreenReflections::Off);
    // Enough frames for the resolve's history to hold the wall: the first wet frame has no history to trace into.
    let traced = traced.settle(FLOODED, 8);
    let probed = probed.settle(FLOODED, 8);
    assert!(traced.stats.screen_reflections.ran && !probed.stats.screen_reflections.enabled);
    for point in UNDER_THE_WALL {
        let (mirror, probe) = (traced.at(point), probed.at(point));
        // The probe's red alone without the trace; the pale wall's light with it, in every channel.
        assert!(probe.x > 3.0 * probe.y, "the probe's red where nothing traces: {probe}");
        assert!(
            mirror.y > probe.y + 0.02 && mirror.z > probe.z + 0.02,
            "the wall in the puddle: {mirror} against {probe}"
        );
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_ray_that_leaves_the_screen_reads_the_probe() {
    let traced = walled(ScreenReflections::Half).settle(FLOODED, 8);
    let probed = walled(ScreenReflections::Off).settle(FLOODED, 8);
    for point in TOWARD_THE_EDGE {
        let (edge, probe) = (traced.at(point), probed.at(point));
        // The red room's probe, faded in where the trace faded out, as a renderer without it reads it.
        assert!(probe.x > 3.0 * probe.y, "the probe's red: {probe}");
        assert!(
            (edge - probe).abs().max_element() < 0.01,
            "the probe at the screen's edge: {edge} against {probe}"
        );
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_dry_frame_traces_nothing_and_draws_as_without_the_trace() {
    let mut traced = walled(ScreenReflections::Half);
    let mut probed = walled(ScreenReflections::Off);
    let dry = traced.settle(Weather::DRY, 4);
    let plain = probed.settle(Weather::DRY, 4);
    let stats = dry.stats.screen_reflections;
    assert!(stats.enabled && !stats.ran && stats.pixels == 0, "{stats:?}");
    assert_eq!(dry.differs_from(&plain), 0, "a dry frame draws to the byte as one without the trace");

    // Wet, the pass runs over every traced pixel, half the scene's width and height.
    let half = SIDE / 2;
    let wet = traced.settle(FLOODED, 2).stats.screen_reflections;
    assert!(wet.ran && wet.size == (half, half) && wet.pixels == u64::from(half * half), "{wet:?}");
    // And dry again traces nothing.
    assert!(!traced.settle(Weather::DRY, 1).stats.screen_reflections.ran);
}

#[test]
#[ignore = "needs a GPU"]
fn the_trace_is_one_compute_pipeline_and_the_phones_build_none() {
    let traced = walled(ScreenReflections::Quarter);
    let plain = walled(ScreenReflections::Off);
    let [traced_render, traced_compute] = traced.pipelines();
    let [plain_render, plain_compute] = plain.pipelines();
    assert_eq!(traced_compute, plain_compute + 1, "the march");
    assert_eq!(traced_render, plain_render, "the reads are the wet surfaces' own pipelines");

    // Without temporal AA's resolve there is no history to trace into, so nothing is built.
    let unresolved = Harness::new(
        RenderSettings { temporal: false, ..tracing(ScreenReflections::Half) },
        &surface(0.0, 0.9, 0.0, None),
        3.0,
        SLANT,
    );
    assert!(!unresolved.renderer.stats().screen_reflections.enabled);

    let tiers = TierTable::shipped();
    for id in [TierId::MobileHigh, TierId::MobileLow] {
        let settings = tiers.get(id).render_settings();
        assert_eq!(settings.screen_reflections, ScreenReflections::Off, "{id}");
    }
    for (id, resolution) in
        [(TierId::DesktopHigh, ScreenReflections::Half), (TierId::DesktopLow, ScreenReflections::Quarter)]
    {
        assert_eq!(tiers.get(id).render_settings().screen_reflections, resolution, "{id}");
    }
}
