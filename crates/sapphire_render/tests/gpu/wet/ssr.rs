//! Screen-space reflections' tests that need a GPU (M6 W10), on the wet surfaces' harness: a flooded floor
//! mirrors a lit wall standing on it, which the probe can't; a ray that leaves the screen reads the probe as a
//! renderer that traces nothing does; the scene prepass's asks, read back through the counted march, are the
//! flooded floor's pixels and none of the wall's, and on a dry frame none; a dry frame (nothing asking) traces
//! nothing, adds no pass and draws to the byte as a renderer without the trace; the trace is one compute pipeline,
//! and the phones' tiers (and a desktop without temporal AA's resolve) build none. Water's read is
//! `water::a_lake_mirrors_the_wall_standing_in_it`, the character's `layers::a_metal_mirrors_the_floor_under_it`.
//! Run with `cargo test -p sapphire_render --test gpu ssr:: -- --ignored --test-threads=1`.

use sapphire_assets::material::{AlphaMode, AnimeCharacterMaterial, CharacterRegion, Outline, Rim};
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
    upright(-1.5, 0.0, 1.5)
}

/// An upright sheet 2 m wide from `low` to `high` at depth `z`, facing the camera.
fn upright(z: f32, low: f32, high: f32) -> Mesh {
    let vertex = |position: Vec3| Vertex {
        position: position.to_array(),
        normal: Vec3::Z.to_array(),
        outline_normal: Vec3::Z.to_array(),
        uv: [0.0, 0.0],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    };
    let corners =
        [Vec3::new(-1.0, low, z), Vec3::new(1.0, low, z), Vec3::new(1.0, high, z), Vec3::new(-1.0, high, z)];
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

/// [`walled`]'s flooded floor behind a pane of `polished` that hides [`UNDER_THE_WALL`], once it settles.
fn paned(resolution: ScreenReflections, polished: &impl MaterialDocument) -> Frame {
    let mut harness = walled(resolution);
    let polished = upload_material(&mut harness.renderer, polished);
    let bytes = upright(0.0, 0.3, 0.9).to_cooked().expect("cook");
    let mesh = harness.renderer.upload_mesh(Mesh::read(&bytes).expect("valid"), &[polished]).expect("upload");
    harness.added.push(MeshInstance { id: InstanceId(2), mesh, transform: Mat4::IDENTITY });
    harness.settle(FLOODED, 8)
}

/// Where the looks at [`UNDER_THE_WALL`] cross [`paned`]'s pane, at depth 0.
fn on_the_pane(eye: Vec3) -> [Vec3; 2] {
    UNDER_THE_WALL.map(|behind| eye.lerp(behind, eye.z / (eye.z - behind.z)))
}

/// A transparent surface isn't in the prepass, so the trace at its pixels is the puddle's behind it: a polished pane
/// over the puddle that mirrors the wall keeps its own probe's reflection, as where nothing traces.
#[test]
#[ignore = "needs a GPU"]
fn a_transparent_pane_leaves_the_puddles_trace_behind_it() {
    let polished = EnvironmentMaterial { alpha: AlphaMode::Blend, ..surface(0.9, 0.1, 1.0, None) };
    let traced = paned(ScreenReflections::Half, &polished);
    let probed = paned(ScreenReflections::Off, &polished);
    assert!(traced.stats.screen_reflections.ran, "the puddle behind the pane asks");
    for point in on_the_pane(traced.camera.position) {
        let (pane, probe) = (traced.at(point), probed.at(point));
        assert!(probe.x > 3.0 * probe.y, "the pane reflects its probe: {probe}");
        assert!(
            (pane - probe).abs().max_element() < 0.01,
            "the pane's own reflection: {pane} against {probe}"
        );
    }
}

/// The same of a character's transparent metal: its reflection add keeps the sky's (black here), so the pane shows its
/// own light alone, as where nothing traces.
#[test]
#[ignore = "needs a GPU"]
fn a_transparent_character_metal_leaves_the_puddles_trace_behind_it() {
    let region = CharacterRegion { metallic: 1.0, roughness: 0.1, ..CharacterRegion::default() };
    let polished = AnimeCharacterMaterial {
        base_color: [0.3, 0.3, 0.3, 1.0],
        alpha: AlphaMode::Blend,
        regions: vec![region],
        rim: Rim { strength: 0.0, ..Rim::default() },
        outline: Outline { width: 0.0, ..Outline::default() },
        ..AnimeCharacterMaterial::default()
    };
    let traced = paned(ScreenReflections::Half, &polished);
    let probed = paned(ScreenReflections::Off, &polished);
    assert!(traced.stats.screen_reflections.ran, "the puddle behind the pane asks");
    for point in on_the_pane(traced.camera.position) {
        let (pane, plain) = (traced.at(point), probed.at(point));
        assert!(plain.max_element() < 0.9, "room for the wall's light: {plain}");
        assert!((pane - plain).abs().max_element() < 0.01, "the pane's own light: {pane} against {plain}");
    }
}

/// The scene prepass's asks read back (M6 W10): the counted march marches exactly the traced pixels whose scene
/// pixel is the flooded floor's (its mask's G above 0), within the rasterizer's edges, none of the wall's (its
/// normal faces the camera, not up) and none of the sky's; each march is a hit or a fallback; and a dry frame asks
/// nothing.
#[test]
#[ignore = "needs a GPU"]
fn the_masks_asks_are_the_flooded_floors_pixels_alone() {
    let counted = RenderSettings { measure_pixels: true, ..tracing(ScreenReflections::Half) };
    let mut harness = Harness::new(counted, &surface(0.0, 0.9, 0.0, None), 3.0, SLANT);
    harness.show(&red_room());
    let pale = upload_material(&mut harness.renderer, &surface(0.9, 0.9, 0.0, None));
    let bytes = wall().to_cooked().expect("cook");
    let mesh = harness.renderer.upload_mesh(Mesh::read(&bytes).expect("valid"), &[pale]).expect("upload");
    harness.added.push(MeshInstance { id: InstanceId(1), mesh, transform: Mat4::IDENTITY });
    // The counters read back a few frames late, mapped as the device is polled (each settle's read back does).
    harness.settle(FLOODED, 8);
    let frame = harness.settle(FLOODED, 2);
    let counted = frame.stats.screen_reflections.counted;
    assert!(counted.frame > 0, "a reading: {counted:?}");
    // Each traced pixel's scene pixel, at the centre of its 2 × 2 block, cast against the floor and the wall.
    let world_from_clip = (frame.camera.proj * frame.camera.view).inverse();
    let eye = frame.camera.position;
    let (mut floor, mut edges) = (0, 0);
    let half = SIDE / 2;
    for y in 0..half {
        for x in 0..half {
            let ndc = |dx: f32, dy: f32| {
                let px = Vec3::new(
                    ((2 * x + 1) as f32 + dx) / SIDE as f32 * 2.0 - 1.0,
                    1.0 - ((2 * y + 1) as f32 + dy) / SIDE as f32 * 2.0,
                    0.5,
                );
                let dir = (world_from_clip.project_point3(px) - eye).normalize();
                let on_floor = eye + dir * (-eye.y / dir.y);
                let inside = dir.y < 0.0 && on_floor.x.abs() < 3.0 && on_floor.z.abs() < 3.0;
                // Behind the wall's plane, the wall covers it where the ray crosses the wall.
                let on_wall = eye + dir * ((-1.5 - eye.z) / dir.z);
                let walled = on_floor.z < -1.5 && on_wall.x.abs() < 1.0 && (0.0..1.5).contains(&on_wall.y);
                inside && !walled
            };
            let corners = [ndc(0.5, 0.5), ndc(-0.5, -0.5), ndc(0.5, -0.5), ndc(-0.5, 0.5), ndc(0.0, 0.0)];
            if corners.iter().all(|&floor| floor) {
                floor += 1;
            } else if corners.iter().any(|&floor| floor) {
                edges += 1;
            }
        }
    }
    let marched = counted.marched;
    assert!(
        (floor..=floor + edges).contains(&marched),
        "{marched} pixels marched; the floor holds {floor} and {edges} more along its edges"
    );
    assert_eq!(counted.hits + counted.fallbacks, marched, "{counted:?}");
    assert!(counted.hits > 0 && counted.fallbacks > 0, "the wall's reflection and the probe's: {counted:?}");
    // Dry, nothing asks: the pass doesn't run.
    let dry = harness.settle(Weather::DRY, 2).stats.screen_reflections;
    assert!(!dry.ran && dry.pixels == 0, "{dry:?}");
}

/// A listed character's part with an environment material asks as the world's surfaces do: its material isn't in the
/// characters' table, which the prepass binds. So too where the characters have a prepass of their own.
#[test]
#[ignore = "needs a GPU"]
fn a_characters_environment_part_asks_as_the_worlds_does() {
    let marched = |listed: bool, separate: bool| {
        let counted = RenderSettings {
            measure_pixels: true,
            measure_separate_prepasses: separate,
            ..tracing(ScreenReflections::Half)
        };
        let mut harness = Harness::new(counted, &surface(0.0, 0.9, 0.0, None), 3.0, SLANT);
        if listed {
            // The floor's instance is the harness's first body.
            harness.added[0].id = InstanceId(1_000_000);
            harness.bodies.push(CharacterBody::default());
        }
        harness.settle(FLOODED, 8);
        harness.settle(FLOODED, 2).stats.screen_reflections.counted.marched
    };
    let world = marched(false, false);
    assert!(world > 0, "the flooded floor asks");
    for separate in [false, true] {
        assert_eq!(marched(true, separate), world, "a listed character's floor, separate: {separate}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_dry_frame_traces_nothing_and_draws_as_without_the_trace() {
    let mut traced = walled(ScreenReflections::Half);
    let mut probed = walled(ScreenReflections::Off);
    traced.graph.set_report(true);
    let dry = traced.settle(Weather::DRY, 4);
    let plain = probed.settle(Weather::DRY, 4);
    let stats = dry.stats.screen_reflections;
    // Nothing asks (no wet surface, no water, no reflective character): no pass in the frame's graph.
    assert!(stats.enabled && !stats.ran && stats.pixels == 0, "{stats:?}");
    let has_pass = |harness: &Harness| {
        let report = harness.graph.report().expect("a report");
        report.passes.iter().any(|pass| pass.name == sapphire_render::screen_reflections::PASS)
    };
    assert!(!has_pass(&traced), "a dry frame adds no trace");
    assert_eq!(dry.differs_from(&plain), 0, "a dry frame draws to the byte as one without the trace");

    // Wet, the pass runs over every traced pixel, half the scene's width and height.
    let half = SIDE / 2;
    let wet = traced.settle(FLOODED, 2).stats.screen_reflections;
    assert!(wet.ran && wet.size == (half, half) && wet.pixels == u64::from(half * half), "{wet:?}");
    assert!(has_pass(&traced), "a wet frame traces");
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

/// Run the march through the point where it would sample a normal. Feed it a synthetic depth buffer
/// so a single foreground strip lies between the confirmed hit and the preceding step.
#[test]
#[ignore = "needs a GPU"]
fn reflection_refinement_keeps_the_wall_hit_behind_a_foreground_bar() {
    use sapphire_render::ShaderFile;
    let source = ShaderFile::ScreenReflections.compiled_in();
    let between = |a: &str, b: &str| &source[source.find(a).unwrap()..source.find(b).unwrap()];
    let march =
        between("fn trace(", "let hit_normal =").replace("textureLoad(reflection_depth,", "read_fixture(");
    assert_eq!(march.matches("read_fixture(").count(), 2);
    let fixture = [
        between("struct ScreenReflectionUniforms", "// Group 2,"),
        between("const REFLECTION_GROUP", "fn rest_point("),
        r#"
struct Camera {
    clip_from_view: mat4x4<f32>, world_from_clip: mat4x4<f32>, view_from_world: mat4x4<f32>
}
const x = vec4f(1,0,0,0);
const y = vec4f(0,1,0,0);
const z = vec4f(0,0,1,0);
const w = vec4f(0,0,0,1);
var<private> view: Camera = Camera(mat4x4f(x,y,-w,0.1*z),mat4x4f(x,y,10.*w,-z),mat4x4f(x,y,z,w));
var<private> reflections: ScreenReflectionUniforms = ScreenReflectionUniforms(vec4f(256,256,512,512),vec4f(2,1,0,0),
                                               vec4f(60,0.15,0.02,0.08),vec4f(0));
var<private> occluder: bool;
var<private> close_wall: bool;
fn read_fixture(pixel: vec2u, level: i32) -> f32 {
    if close_wall { return 0.1 / 10.001; }
    // A 12 m wall and a thin horizontal bar 3 m in front of the lens.
    let bar = occluder && pixel.y >= 340u && pixel.y <= 344u;
    return 0.1 / select(12.,3.,bar);
}
"#,
        &march,
        r#"
    let refined = mix(depth_k.x, depth_k.y, high) / mix(near_end.z, far_end.z, high);
    let scene_depth = -view_depth(read_fixture(hit_pixel,0));
    return vec4f(length(at - near_end.xy), -refined, scene_depth, reflections.march.y + reflections.march.z * scene_depth);
}
@group(0) @binding(0) var<storage, read_write> result: array<vec4f,4>;
@compute @workgroup_size(1)
fn probe(@builtin(global_invocation_id) id: vec3u) {
    // Choose the jitter so both settings march past the bar and refine back across it.
    if REFLECTION_STEPS == 16u { reflections.frame.z = 7.0 / 64.0; }
    // Reflect toward a wall only 1 mm beyond the origin, with a clipped and an unclipped ray.
    if id.x >= 2u {
        close_wall = true;
        reflections.march.x = select(3.0, 60.0, id.x == 3u);
        let normal = normalize(vec3f(-1., 0., -0.95));
        result[id.x] = trace(vec2u(256), ReflectionStart(vec2f(0.5),0.01,normal,true));
        return;
    }
    occluder = id.x == 1;
    result[id.x] = trace(vec2u(257,385), ReflectionStart(vec2f(257,385)/512.,0.01,vec3f(0,1,0),true));
}
"#].join("\n");

    let instance = GpuInstance::new(&GpuInstanceDesc::default()).unwrap();
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).unwrap();
    let d = gpu.device();
    let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(fixture.into()),
    });
    for steps in [16, 24] {
        let pipe = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &shader,
            entry_point: Some("probe"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("REFLECTION_STEPS", f64::from(steps))],
                ..Default::default()
            },
            cache: None,
        });
        let buf = |usage| {
            d.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 64,
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as U;
        let output = buf(U::STORAGE | U::COPY_SRC);
        let read = buf(U::MAP_READ | U::COPY_DST);
        let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipe.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: output.as_entire_binding() }],
        });
        let mut encoder = d.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(4, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &read, 0, 64);
        gpu.queue().submit([encoder.finish()]);
        read.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
        d.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = read.get_mapped_range(..).unwrap();
        for (case, b) in data.as_chunks::<16>().0.iter().enumerate() {
            let f = |i: usize| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
            let wall = if case < 2 { 12.0 } else { 10.001 };
            assert!((f(2) - wall).abs() < 0.001, "{steps} steps, case {case}: depth {}", f(2));
            assert!(f(0) >= 1.5, "{steps} steps, case {case}: just {} pixels away", f(0));
            assert!((0.0..f(3)).contains(&(f(1) - f(2))), "{steps} steps, case {case}: outside thickness");
        }
    }
}
