//! The warm-up off the frame, drawn through (M4 H1): frames draw while it builds and build nothing
//! themselves; the frame after it finishes takes it in; requests made meanwhile wait for it and are
//! answered in order; one built from shaders replaced meanwhile starts again; a blocking prewarm after
//! the first frame counts its wait as a hitch; dropping the renderer stops it. They need a GPU: run
//! them with `cargo test -p sapphire_render --lib -- --ignored warm_up::`.
//!
//! Each test that needs frames to draw while it builds holds the warm-up's task at a gate before it
//! builds: a frame that waited on it would wait for the gate, which gives up after a while.

use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

use crate::graph::{FrameGraph, GraphExecutor};
use crate::pipeline_builds::{PipelineInventory, built_twice};
use crate::pipelines::{Drawn, MeshWarm, SurfaceWeather};
use crate::shader_builds::{Cancel, Gate};
use crate::shaders::{self, BuildOn};
use crate::{
    BuiltPipeline, CameraData, FogVolume, FogVolumeShape, FramePacket, FramePacketRing, Msaa, PostVariants,
    RenderSettings, Renderer, ShaderFile, ShaderSources, SkyGradient, Underwater, ViewData, WarmUpRequest,
};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const SIZE: u32 = 32;

/// A renderer drawing sky-only frames into a target.
struct Harness {
    gpu: GpuContext,
    renderer: Renderer,
    graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
}

impl Harness {
    /// A renderer past its first frame: from here on a frame's build is a hitch.
    fn new() -> Self {
        Self::on(RenderSettings::default())
    }

    /// [`Self::new`], of a renderer with `settings`.
    fn on(settings: RenderSettings) -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let mut harness =
            Self { gpu, renderer, graph: GraphExecutor::new(), packets: FramePacketRing::new(), target };
        harness.render();
        harness.render();
        assert_eq!(
            harness.renderer.stats().pipelines.hitches(),
            0,
            "{}",
            harness.renderer.first_use_report()
        );
        harness
    }

    /// Holds the renderer's warm-ups before they build, until the gate returned is opened.
    fn hold(&mut self) -> Arc<Gate> {
        let gate = Arc::new(Gate::default());
        self.renderer.hold_warm_ups(gate.clone());
        gate
    }

    /// Draws one frame of sky.
    fn render(&mut self) {
        self.render_with(|_| {});
    }

    /// Draws one frame of sky and what `fill` adds.
    fn render_with(&mut self, fill: impl FnOnce(&mut FramePacket)) {
        let packet = self.packets.begin();
        let camera = CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 1.2, 1.0, 0.05);
        packet.views.push(ViewData::new(camera));
        packet.sky = SkyGradient {
            zenith: Vec3::new(0.05, 0.2, 0.7),
            horizon: Vec3::new(0.6, 0.3, 0.1),
            ground: Vec3::new(0.1, 0.4, 0.1),
        };
        fill(packet);
        let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        self.renderer.prepare(&self.gpu, self.packets.current());
        let view = self.target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target).expect("a view and a target");
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        assert!(pollster::block_on(scope.pop()).is_none(), "no validation errors");
    }

    /// Draws frames until `request` is warm; says how many.
    fn until_warm(&mut self, request: WarmUpRequest) -> u32 {
        for frames in 0..20_000 {
            if self.renderer.is_warm(request) {
                return frames;
            }
            self.render();
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("never warm: {:?}", self.renderer.stats().warm_up);
    }

    /// The last frame's pixels.
    fn pixels(&self) -> Vec<u8> {
        let device = self.gpu.device();
        let row = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * SIZE),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let layout =
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout },
            wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
        );
        self.gpu.queue().submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |mapped| mapped.expect("it maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let bytes = buffer.slice(..).get_mapped_range().expect("mapped");
        bytes.chunks(row as usize).flat_map(|row| row[..(SIZE * 4) as usize].to_vec()).collect()
    }
}

/// Everything but meshes and the sky's materials: every owner's step but the sky's.
fn inventory() -> PipelineInventory {
    PipelineInventory {
        post: PostVariants { layers: true, lens_effects: true, ..PostVariants::NONE },
        effects: true,
        skinning: true,
        ui: true,
        insets: true,
        probe_grid: true,
        fades: true,
        debug_draw: true,
        ..PipelineInventory::default()
    }
}

#[test]
#[ignore = "needs a GPU"]
fn frames_draw_while_the_warm_up_builds_and_build_nothing_themselves() {
    let mut harness = Harness::new();
    let at_start = harness.renderer.stats().pipelines;

    // While its task is held, frames go on and nothing is taken in.
    let gate = harness.hold();
    let request = harness.renderer.warm(&inventory());
    for _ in 0..3 {
        harness.render();
        assert!(!harness.renderer.is_warm(request));
        let progress = harness.renderer.warm_up();
        assert!(progress.warming && progress.steps > 0 && progress.steps_done == 0, "{progress:?}");
    }
    assert_eq!(harness.renderer.stats().pipelines, at_start, "nothing built while it's held");

    gate.open();
    let frames = harness.until_warm(request);
    assert!(frames > 0, "taken in by a frame, not by the request");
    let stats = harness.renderer.stats();
    let built = stats.pipelines.prewarmed - at_start.prewarmed;
    assert!(built > 10, "{built} built");
    assert_eq!(
        stats.pipelines.warmed_off_frame - at_start.warmed_off_frame,
        built,
        "each on the warm-up's threads"
    );
    assert_eq!(stats.pipelines.hitches(), 0, "{}", harness.renderer.first_use_report());
    assert_eq!(stats.pipelines.first_use_builds, at_start.first_use_builds);
    assert_eq!((stats.warm_up.started, stats.warm_up.restarted, stats.warm_up.failed), (1, 0, 0));
    let progress = harness.renderer.warm_up();
    assert!(!progress.warming && progress.fraction() == 1.0, "{progress:?}");

    // What it warmed is in use: frames and asking again build nothing.
    for _ in 0..3 {
        harness.render();
    }
    assert_eq!(harness.renderer.prewarm(&inventory()), 0);
    assert_eq!(harness.renderer.stats().pipelines, stats.pipelines);
    assert_eq!(harness.renderer.stats().warm_up.started, 1, "nothing to start");
}

#[test]
#[ignore = "needs a GPU"]
fn requests_made_while_one_builds_are_answered_in_order() {
    let mut harness = Harness::new();
    let gate = harness.hold();
    let effects = PipelineInventory { effects: true, ..PipelineInventory::default() };
    let first = harness.renderer.warm(&effects);
    let second = harness.renderer.warm(&PipelineInventory { ui: true, ..PipelineInventory::default() });
    let third = harness.renderer.warm(&PipelineInventory { skinning: true, ..effects });
    harness.render();
    assert!(!harness.renderer.is_warm(first));
    gate.open();
    harness.until_warm(third);
    assert!(harness.renderer.is_warm(first) && harness.renderer.is_warm(second));
    let stats = harness.renderer.stats();
    // The first alone, then the two that waited for it, together.
    assert_eq!((stats.warm_up.requests, stats.warm_up.started), (3, 2));
    assert_eq!(stats.pipelines.hitches(), 0, "{}", harness.renderer.first_use_report());
}

#[test]
#[ignore = "needs a GPU"]
fn a_warm_up_built_from_shaders_replaced_meanwhile_starts_again() {
    let mut harness = Harness::new();
    let gate = harness.hold();
    let request = harness.renderer.warm(&inventory());
    harness.render();

    // Sources set while it builds: what it builds from the old ones is stale.
    let mut edited = ShaderSources::compiled_in();
    let post = format!("{}\n// edited while a warm-up builds\n", edited.get(ShaderFile::Post));
    edited.set(ShaderFile::Post, post);
    harness.renderer.set_shader_sources(&edited).expect("a valid edit");
    let rebuilt = harness.renderer.stats().pipelines.rebuilt;
    gate.open();
    harness.until_warm(request);
    let stats = harness.renderer.stats();
    assert_eq!((stats.warm_up.started, stats.warm_up.restarted), (2, 1));
    assert_eq!(stats.pipelines.rebuilt, rebuilt, "the warm-up's builds aren't rebuilds");
    assert_eq!(stats.pipelines.hitches(), 0, "{}", harness.renderer.first_use_report());
    assert_eq!(harness.renderer.prewarm(&inventory()), 0, "built from the edited sources, and in use");
}

#[test]
#[ignore = "needs a GPU"]
fn a_blocking_prewarm_after_the_first_frame_is_a_hitch() {
    let mut harness = Harness::new();
    let built = harness.renderer.prewarm(&PipelineInventory { ui: true, ..PipelineInventory::default() });
    // The quads' pipeline and the held frame's (M6 F7), which the interface builds with its own wherever the
    // renderer may hold the scene (`RenderSettings::hold_scene`, on by default): two builds, one wait.
    assert_eq!(built, 2);
    let pipelines = harness.renderer.stats().pipelines;
    assert_eq!((pipelines.frame_waits, pipelines.frame_thread_builds, pipelines.hitches()), (1, 0, 1));
    assert_eq!(pipelines.warmed_off_frame, 2, "built off the frame, though the frame waited");
}

#[test]
#[ignore = "needs a GPU"]
fn dropping_the_renderer_stops_its_warm_up() {
    let mut harness = Harness::new();
    let _gate = harness.hold();
    let request = harness.renderer.warm(&inventory());
    harness.render();
    assert!(!harness.renderer.is_warm(request));
    drop(harness);
}

/// A bank of fog ahead, which no load declared.
fn in_fog(packet: &mut FramePacket) {
    packet.fog_volumes.push(FogVolume {
        center: Vec3::new(0.0, 0.0, -20.0),
        shape: FogVolumeShape::Box { half_extents: Vec3::new(60.0, 60.0, 15.0) },
        yaw: 0.0,
        density: 0.12,
        color: None,
        falloff: 0.0,
        edge: 0.0,
        darkness: 0.0,
    });
}

/// The view under water no load declared.
fn under_water(packet: &mut FramePacket) {
    packet.underwater =
        Some(Underwater { surface_y: 10.0, tint: Vec3::new(0.05, 0.2, 0.25), density: 0.4, frozen: false });
}

/// Holds a warm-up of `load` while frames of `fill` draw, the first of which gives the fogged pipelines constants the
/// warm-up was made without, then takes it in: each family after the resolve has them as the meshes do (M6 V17),
/// and the next frame builds nothing.
fn warmed_past(harness: &mut Harness, load: &PipelineInventory, fill: fn(&mut FramePacket), what: &str) {
    let gate = harness.hold();
    let request = harness.renderer.warm(load);
    harness.render_with(fill);
    harness.render_with(fill);
    gate.open();
    harness.until_warm(request);
    harness.render_with(fill);
    let built = harness.renderer.stats().pipelines.first_use_builds;
    harness.render_with(fill);
    assert_eq!(harness.renderer.stats().pipelines.first_use_builds, built, "{what}: a later frame");
    let [meshes, rain, lookups, beams] = harness.renderer.fogs_taken();
    let meshes = meshes.expect("always made");
    assert!(!meshes.is_empty(), "{what}: the fogged pipelines have the constants");
    assert_eq!(rain.as_ref(), Some(&meshes), "{what}: the rain");
    assert_eq!(lookups.is_some(), load.froxels, "{what}: the rain over the grid is built");
    assert!(lookups.is_none_or(|lookups| lookups == meshes), "{what}: the rain over the grid");
    if load.beams {
        let full = crate::fog::beam_constants(&meshes, crate::BeamFogVolumes::Full);
        assert_eq!(beams, Some(full), "{what}: the beams");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn rain_and_beams_warmed_past_the_first_undeclared_fog_take_it() {
    let load = PipelineInventory { precipitation: true, beams: true, ..PipelineInventory::default() };
    for (what, fill) in [("a volume", in_fog as fn(&mut FramePacket)), ("a dive", under_water)] {
        warmed_past(&mut Harness::new(), &load, fill, what);
        // Where the load declares the one and the frames show the other.
        let declared = PipelineInventory { fog_volumes: true, ..load.clone() };
        warmed_past(&mut Harness::new(), &declared, fill, &format!("{what}, in a load with volumes"));
    }
}

#[test]
#[ignore = "needs a GPU"]
fn the_rains_lookup_warmed_past_the_first_undeclared_fog_takes_it() {
    let settings =
        RenderSettings { msaa: Msaa::Off, temporal: true, froxels: true, ..RenderSettings::default() };
    for (what, fill) in [("a volume", in_fog as fn(&mut FramePacket)), ("a dive", under_water)] {
        let mut harness = Harness::on(settings);
        // The pass is made before the load that brings the grid, so the warm-up builds its lookup alone.
        harness.renderer.prewarm(&PipelineInventory { precipitation: true, ..PipelineInventory::default() });
        harness.render();
        let load = PipelineInventory { precipitation: true, froxels: true, ..PipelineInventory::default() };
        warmed_past(&mut harness, &load, fill, what);
    }
}

/// A bank of fog before the camera: a frame's first volume, which no load declared.
fn banked(packet: &mut FramePacket) {
    packet.fog_volumes.push(FogVolume {
        center: Vec3::new(0.0, 0.0, -20.0),
        shape: FogVolumeShape::Box { half_extents: Vec3::new(60.0, 60.0, 15.0) },
        yaw: 0.0,
        density: 0.12,
        color: Some(Vec3::new(0.2, 0.55, 0.9)),
        falloff: 0.0,
        edge: 0.0,
        darkness: 0.0,
    });
}

/// The last of four frames `draw` fills, on a renderer that warmed `inventory` up while the first frame with a
/// volume came (`raced`), undeclared, or prewarmed it after that frame, its constants known.
fn past_the_first_volume(
    inventory: &PipelineInventory,
    raced: bool,
    prepare: impl FnOnce(&mut Renderer),
    draw: impl Fn(&mut FramePacket),
) -> Vec<u8> {
    let mut harness = Harness::new();
    if raced {
        let gate = harness.hold();
        let request = harness.renderer.warm(inventory);
        harness.render_with(banked);
        gate.open();
        harness.until_warm(request);
    } else {
        harness.render_with(banked);
        harness.renderer.prewarm(inventory);
    }
    prepare(&mut harness.renderer);
    for _ in 0..4 {
        harness.render_with(&draw);
    }
    harness.pixels()
}

/// What a warm-up built of the sky without the fog volumes' constants is let go where an undeclared frame brought
/// them while it built (M6 Z1c, from V17's review): taken in, a storm's sky drew clear through the bank for good,
/// since the sky's constants said it held them.
#[test]
#[ignore = "needs a GPU"]
fn a_sky_warmed_past_the_first_volume_draws_the_storm_through_it() {
    let deck = sapphire_look::StormDeck { cover: 1.0, base: 400.0, darkness: 0.5, drift: 0.0 };
    let deck = sapphire_look::StormSky::new(deck, 7, 12.0, Vec3::ZERO);
    let storm = PipelineInventory { storm_sky: true, ..PipelineInventory::default() };
    let stormy = |packet: &mut FramePacket| {
        banked(packet);
        packet.storm = deck;
    };
    let [raced, known] = [true, false].map(|raced| past_the_first_volume(&storm, raced, |_| {}, stormy));
    assert!(raced == known, "the bank lies over the storm's sky either way");
    let clear = past_the_first_volume(&storm, false, |_| {}, |packet| packet.storm = deck);
    assert!(clear != known, "and it's seen there");
}

/// The water's pairs, as the sky's variants: a warm-up's built without the volumes' constants are let go.
#[test]
#[ignore = "needs a GPU"]
fn water_warmed_past_the_first_volume_takes_the_fog() {
    let ocean = PipelineInventory { ocean: true, ..PipelineInventory::default() };
    let sea = |renderer: &mut Renderer| {
        let look = crate::WaterLook { shown: true, ..crate::WaterLook::default() };
        renderer.upload_sea(-2.0, None, look).expect("a sea");
    };
    let [raced, known] = [true, false].map(|raced| past_the_first_volume(&ocean, raced, sea, banked));
    assert!(raced == known, "the bank lies over the sea either way");
    let clear = past_the_first_volume(&ocean, false, sea, |_| {});
    let dry = past_the_first_volume(&ocean, false, |_| {}, |_| {});
    assert!(clear != known && clear != dry, "and both are seen there");
}

/// A renderer's making builds nothing that takes a constant a load decides (M6 Z1c): its load's one warm-up builds
/// it with them, so nothing is built twice, and one given no load builds it at its first frame, as prewarmed.
#[test]
#[ignore = "needs a GPU"]
fn what_takes_a_loads_constants_is_built_once_with_them() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let shadows = crate::ShadowSettings { clouds: true, ..crate::ShadowSettings::default() };
    let settings = RenderSettings { shadows: Some(shadows), ..RenderSettings::default() };
    let mut renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
    let made = renderer.built_pipelines();
    let load = PipelineInventory {
        fog_volumes: true,
        ocean: true,
        storm_sky: true,
        probe_grid: true,
        precipitation: true,
        beams: true,
        ..PipelineInventory::default()
    };
    renderer.prewarm(&load);
    let built = renderer.built_pipelines();
    assert_eq!(built_twice(&built), Vec::<&BuiltPipeline>::new());
    assert_eq!(renderer.prewarm(&load), 0, "declared again, it builds nothing");
    let fogged = |built: &[BuiltPipeline]| {
        built.iter().filter(|built| built.pipeline.contains(crate::fog::override_constant::VOLUMES)).count()
    };
    assert_eq!(fogged(&made), 0, "a renderer's making leaves them");
    assert!(fogged(&built) > 0, "the load builds them");

    // None declared: what's left is the first frame's, as the making's, so no first use.
    let harness = Harness::new();
    let stats = harness.renderer.stats().pipelines;
    assert_eq!(stats.first_use_builds, 0, "{}", harness.renderer.first_use_report());
    assert_eq!(built_twice(&harness.renderer.built_pipelines()), Vec::<&BuiltPipeline>::new());
}

/// An undeclared frame that's the first to draw a beam and a volume at once (M6 Z1c): it takes the
/// constants before it builds what it's the first to draw, so each of those is built once, as a first use.
#[test]
#[ignore = "needs a GPU"]
fn a_frame_first_to_draw_a_beam_and_a_volume_builds_the_beams_once() {
    let mut harness = Harness::new();
    let before = harness.renderer.built_pipelines().len();
    harness.render_with(|packet| {
        banked(packet);
        packet.beams.push(crate::Beam {
            position: Vec3::new(0.0, 1.5, -4.0),
            direction: Vec3::NEG_Y,
            half_angle: 0.5,
            radius: 0.1,
            length: 3.0,
            softness: 0.6,
            light: Vec3::splat(8.0),
        });
    });
    let built = harness.renderer.built_pipelines();
    let beams: Vec<&BuiltPipeline> =
        built[before..].iter().filter(|built| built.pipeline.contains("beam")).collect();
    assert_eq!(beams.len(), 1, "{beams:?}");
    assert!(beams[0].pipeline.contains(crate::fog::override_constant::BEAM_VOLUMES), "{beams:?}");
}

/// A fog change during a warm-up leaves each key one key (M6 Z1c): what the first undeclared volume has built again
/// differs from its first build by a load's constants alone, the beams' own of them too, so the inventory counted by
/// row is the one a load that knew them builds.
#[test]
#[ignore = "needs a GPU"]
fn a_fog_change_during_a_warm_up_adds_no_key() {
    let load =
        PipelineInventory { precipitation: true, beams: true, ocean: true, ..PipelineInventory::default() };
    let keys = |raced: bool| {
        let mut harness = Harness::new();
        if raced {
            let gate = harness.hold();
            let request = harness.renderer.warm(&load);
            harness.render_with(banked);
            gate.open();
            harness.until_warm(request);
        } else {
            harness.renderer.prewarm(&PipelineInventory { fog_volumes: true, ..load.clone() });
        }
        harness.render_with(banked);
        let built = harness.renderer.built_pipelines();
        let mut keys: Vec<String> =
            built.iter().map(|built| built.without_load_constants().to_string()).collect();
        keys.sort_unstable();
        keys.dedup();
        keys
    };
    assert_eq!(keys(true), keys(false));
}

/// A fresh renderer's mesh warm-up of keys in both position formats is one batch (M6 Z1d): what every renderer
/// starts with (M6 Z1c), the f32 format's own, what the keys draw through, a fading character's and the kept
/// weathers' twins all start at once, and they are the pipelines the prepares and keeps build one batch after
/// another. Cancelled, it keeps none of them.
#[test]
#[ignore = "needs a GPU"]
fn a_fresh_renderers_mesh_warm_up_builds_in_one_batch() {
    use sapphire_assets::PipelineKey;
    use sapphire_assets::material::{MaterialFamily, MaterialFlags};
    use sapphire_assets::mesh::PositionFormat;

    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let device = gpu.device();
    let renderer = Renderer::new(&gpu, FORMAT, RenderSettings::default()).expect("renderer");
    let key = |family, flags, format| PipelineKey { family, flags, format, reflection: false };
    let (u16, f32) = (PositionFormat::Unorm16, PositionFormat::Float32);
    let face = MaterialFlags::FACE | MaterialFlags::THROUGH_HAIR | MaterialFlags::OUTLINE;
    let hair = MaterialFlags::HAIR | MaterialFlags::ALPHA_TEST | MaterialFlags::OUTLINE;
    let keys = vec![
        key(MaterialFamily::Environment, MaterialFlags::empty(), u16),
        key(MaterialFamily::AnimeCharacter, face, u16),
        key(MaterialFamily::AnimeCharacter, hair, f32),
        key(MaterialFamily::Foliage, MaterialFlags::ALPHA_TEST, f32),
        key(MaterialFamily::Environment, MaterialFlags::ALPHA_TEST, f32),
    ];
    let warm =
        MeshWarm { keys, fades: true, wet_surfaces: true, cover_surfaces: true, ..MeshWarm::default() };
    let made = renderer.mesh_pipelines();
    assert!(made.owes_start(), "a fresh renderer leaves its start to its first warm-up");

    let step = made.warm(device, warm.clone(), BuildOn::Jobs).expect("something to build");
    let before = shaders::batches_run();
    let warmed = step(&ShaderSources::default(), &Cancel::default());
    assert_eq!(shaders::batches_run() - before, 1, "one batch");

    // The prepares and keeps one after another, as before M6 Z1d.
    let mut serial = made.clone();
    let before = shaders::batches_run();
    let on = BuildOn::Jobs;
    serial.keep_weathers(device, SurfaceWeather { wet: true, covered: true }, on);
    serial.prepare_format(device, u16, on);
    for format in [u16, f32] {
        let draws: Vec<Drawn> =
            warm.keys.iter().filter(|key| key.format == format).copied().filter_map(Drawn::of_key).collect();
        serial.prepare_format(device, format, on);
        serial.prepare_draws(device, format, &draws, on);
    }
    serial.prepare_fades(device, on);
    assert!(shaders::batches_run() - before > 3, "a batch after another");
    assert_eq!(warmed.shape(), serial.shape());
    assert_eq!(warmed.count(), serial.count(), "the same pipelines, the weathers' twins among them");
    assert!(warmed.count() > made.count() + 20, "{} built", warmed.count() - made.count());

    let cancel = Cancel::default();
    cancel.set();
    let built = renderer.built_pipelines().len();
    let step = made.warm(device, warm, BuildOn::Jobs).expect("something to build");
    let cancelled = step(&ShaderSources::default(), &cancel);
    assert_eq!(cancelled.count(), made.count(), "cancelled, it keeps nothing");
    assert_eq!(renderer.built_pipelines().len(), built, "and builds nothing");
}
