//! The scene held under modal screens (M6 F7, the `held` module): the hold's first frame is the frame drawn as
//! before it, to the bit; a held frame records no pass of the world's and shows that frame under its interface,
//! whatever the world did meanwhile; the hold's end draws the world again; and with the arm off nothing holds.
//! They need a GPU: run with `cargo test -p sapphire_render --test gpu held:: -- --ignored`.

use std::f32::consts::PI;
use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use sapphire_assets::material::{MaterialFamily, MaterialFlags};
use sapphire_assets::mesh::PositionFormat;
use sapphire_assets::texture::{Texture, TextureDesc, TextureFormat, TextureTail};
use sapphire_assets::texture_level::TextureLevel;
use sapphire_assets::{AssetId, PipelineKey};
use sapphire_render::graph::{FrameGraph, GraphExecutor, PassReport};
use sapphire_render::quality::TierTable;
use sapphire_render::texture::GpuTexture;
use sapphire_render::{
    CameraData, DirectionalLight, FramePacket, FramePacketRing, HELD_CLEAR_PASS, HELD_UPLOADS_PASS,
    HistoryReset, InstanceId, LightKind, LightPath, LocalLight, MAIN_PASS, MeshHandle, PREPASSES,
    PipelineInventory, RenderSettings, Renderer, SkyGradient, UI_PASS, UiDrawList, ViewData,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};
use sapphire_ui::{Atlas, Paint, Painter};

use super::render::{bend, colored, instance, skinned_sphere, sphere, upload};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const SIZE: (u32, u32) = (256, 144);

fn gpu() -> GpuContext {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device")
}

/// A modal screen's stand-in: a translucent panel over most of the frame and an opaque disc, so the world shows
/// through, dimmed, as under the game's pause.
fn screen() -> UiDrawList {
    let atlas = Atlas::paint();
    let mut quads = Vec::new();
    let mut painter = Painter::new(&mut quads, &atlas.sprites);
    let bar = painter.sprites().bar;
    painter.sprite(bar, Vec2::new(128.0, 72.0), Vec2::new(200.0, 100.0), 0.0, Paint::fill([6, 8, 14, 190]));
    let disc = painter.sprites().disc;
    painter.sprite(disc, Vec2::new(60.0, 40.0), Vec2::splat(30.0), 0.0, Paint::fill([64, 200, 150, 255]));
    UiDrawList {
        viewport: [SIZE.0 as f32, SIZE.1 as f32],
        atlas: Some(atlas.image),
        quads,
        ..UiDrawList::default()
    }
}

/// A target of `size` to draw to and read back.
fn target(gpu: &GpuContext, size: (u32, u32)) -> wgpu::Texture {
    gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// Frames of one renderer, each with its own sky, so a frame drawn again shows.
struct Harness {
    gpu: Arc<GpuContext>,
    renderer: Renderer,
    graph: GraphExecutor,
    ring: FramePacketRing,
    target: wgpu::Texture,
    /// Whether it says the target's size before each `prepare`, as a stage does (`Renderer::set_target_size`).
    says_size: bool,
}

impl Harness {
    fn new(settings: RenderSettings) -> Self {
        let gpu = Arc::new(gpu());
        let renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
        let target = target(&gpu, SIZE);
        let mut graph = GraphExecutor::new();
        graph.set_report(true);
        Self { gpu, renderer, graph, ring: FramePacketRing::new(), target, says_size: false }
    }

    /// Draws from now on to a target of `size`, as after a window's resize or a phone's rotation.
    fn resize(&mut self, size: (u32, u32)) {
        self.target = target(&self.gpu, size);
    }

    /// Draws a frame whose sky is `shade` from the ground up to the zenith, with `ui` over it, holding the scene
    /// as `hold` asks; its pixels.
    fn draw(&mut self, shade: f32, ui: Option<&UiDrawList>, hold: bool) -> Vec<u8> {
        self.draw_with(shade, ui, hold, &|_| {})
    }

    /// [`Self::draw`], its packet finished by `says`.
    fn draw_with(
        &mut self,
        shade: f32,
        ui: Option<&UiDrawList>,
        hold: bool,
        says: &dyn Fn(&mut FramePacket),
    ) -> Vec<u8> {
        let packet = self.ring.begin();
        let size = (self.target.width(), self.target.height());
        let aspect = size.0 as f32 / size.1 as f32;
        let camera = CameraData::look_at(
            Vec3::new(0.0, 1.0, 5.0),
            Vec3::ZERO,
            Vec3::Y,
            60.0 * PI / 180.0,
            aspect,
            0.1,
        );
        packet.views.push(ViewData::new(camera));
        packet.sun = DirectionalLight { direction: Vec3::NEG_Z, color: Vec3::ONE, intensity: 1.0 };
        packet.sky = SkyGradient {
            zenith: Vec3::new(0.2, 0.5, 1.0) * shade,
            horizon: Vec3::new(1.0, 0.6, 0.3) * shade,
            ground: Vec3::new(0.05, 0.1, 0.02) * shade,
        };
        if let Some(ui) = ui {
            packet.ui.clone_from(ui);
        }
        packet.hold_scene = hold;
        says(packet);
        if self.says_size {
            self.renderer.set_target_size(size);
        }
        self.renderer.prepare(&self.gpu, self.ring.current());
        // What dynamic resolution asks of each frame before it's recorded.
        let draws = self.renderer.draws_world(size);
        let view = self.target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target);
        self.graph.execute(&self.gpu, graph).expect("a valid frame");
        let hold = self.renderer.stats().hold;
        assert_eq!(draws, !hold.held && !hold.unprepared, "{hold:?}");
        read_back(&self.gpu, &self.target)
    }

    /// The passes the last frame ran.
    fn ran(&self) -> Vec<&'static str> {
        let report = self.graph.report().expect("a frame ran");
        report.passes.iter().filter(|pass: &&PassReport| pass.order.is_some()).map(|pass| pass.name).collect()
    }
}

fn read_back(gpu: &GpuContext, texture: &wgpu::Texture) -> Vec<u8> {
    let (width, height) = (texture.width(), texture.height());
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row) * u64::from(height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        texture.size(),
    );
    gpu.queue().submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
    gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let mapped = buffer.get_mapped_range(..).expect("mapped");
    mapped.chunks_exact(row as usize).flat_map(|line| &line[..width as usize * 4]).copied().collect()
}

#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_can_arm_and_disarm_the_live_interfaces_hold() {
    let settings = RenderSettings { hold_scene: false, ..RenderSettings::default() };
    let mut harness = Harness::new(settings);
    let ui = screen();
    harness.draw(0.3, Some(&ui), true);
    let pages = harness.renderer.ui_page_state();
    for hold_scene in [true, false, true] {
        let mut build = harness
            .renderer
            .build_tier(&harness.gpu, RenderSettings { hold_scene, ..settings })
            .expect("builds");
        for _ in 0..600 {
            if build.is_ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        harness.renderer.take_tier(build, None).expect("taken");
        let before = harness.renderer.stats().pipelines.hitches();
        let first = harness.draw(0.3, Some(&ui), true);
        assert_eq!(harness.renderer.stats().hold.taken, hold_scene);
        let second = harness.draw(0.8, Some(&ui), true);
        assert_eq!(first == second, hold_scene);
        let stats = harness.renderer.stats();
        assert_eq!(stats.hold.held, hold_scene);
        assert_eq!(stats.ui.pipelines, 1 + u32::from(hold_scene));
        assert_eq!(stats.pipelines.hitches(), before);
        assert_eq!(harness.renderer.ui_page_state(), pages);
    }
}

/// A hold's first frame is the frame drawn without one, to the bit, the interface over it; each held frame after
/// shows that frame under its interface whatever the sky did, recording the interface's uploads and pass and
/// no pass of the world's; the hold's end draws the world again, as a renderer that never held draws it.
#[test]
#[ignore = "needs a GPU"]
fn a_held_frame_is_the_holds_first_under_the_interface_and_records_nothing_of_the_world() {
    let ui = screen();
    let mut held = Harness::new(RenderSettings::default());
    let mut drawn = Harness::new(RenderSettings { hold_scene: false, ..RenderSettings::default() });
    for harness in [&mut held, &mut drawn] {
        harness.draw(0.5, None, false);
    }
    // The hold's first frame takes the picture, drawn whole: the same bytes as the renderer that never holds.
    let first = held.draw(0.8, Some(&ui), true);
    assert_eq!(first, drawn.draw(0.8, Some(&ui), true), "the hold's first frame is the frame as drawn");
    let stats = held.renderer.stats().hold;
    assert!(stats.taken && !stats.held, "{stats:?}");
    assert_eq!(stats.bytes, u64::from(SIZE.0 * SIZE.1 * 4));
    assert!(held.ran().contains(&MAIN_PASS));
    // Held: the sky moves on, the picture doesn't; nothing of the world's is recorded.
    for shade in [1.2, 0.3] {
        let frame = held.draw(shade, Some(&ui), true);
        assert_eq!(frame, first, "a held frame shows the hold's first");
        assert_ne!(frame, drawn.draw(shade, Some(&ui), true), "the world it would have drawn has moved");
        let ran = held.ran();
        assert_eq!(ran, [HELD_UPLOADS_PASS, UI_PASS], "a held frame records the interface alone");
        assert!(!ran.iter().any(|pass| *pass == MAIN_PASS || PREPASSES.contains(pass)));
        let stats = held.renderer.stats().hold;
        assert!(stats.held && !stats.taken && stats.passes == 2 && stats.unprepared, "{stats:?}");
    }
    assert_eq!(held.renderer.stats().hold.frames, 2);
    // The hold's end: drawn again, as the renderer that never held draws it, and the picture let go.
    assert_eq!(held.draw(0.6, Some(&ui), false), drawn.draw(0.6, Some(&ui), false));
    assert_eq!(held.renderer.stats().hold, sapphire_render::HoldStats::default());
}

/// On every shipped tier's settings, temporal AA on the desktops, the phones' edge upscaler with the interface
/// folded into its sharpen on frames that don't take (a fix after F7's review): the hold's first frame is the frame a
/// renderer that never holds draws, to the bit, and each held frame is that first frame.
#[test]
#[ignore = "needs a GPU"]
fn every_tiers_first_held_frame_is_its_frame_as_drawn_and_its_held_frames_are_the_first() {
    let ui = screen();
    for tier in TierTable::shipped().tiers() {
        let settings = tier.render_settings();
        // Below 1 where the tier upscales along edges, so a frame that doesn't take folds the interface in.
        let scale = if settings.upscaler.edge() { 0.75 } else { 1.0 };
        let mut held = Harness::new(settings);
        let mut drawn = Harness::new(RenderSettings { hold_scene: false, ..settings });
        for harness in [&mut held, &mut drawn] {
            harness.renderer.set_render_scale(scale);
            harness.draw(0.5, Some(&ui), false);
            harness.draw(0.6, Some(&ui), false);
        }
        let first = held.draw(0.8, Some(&ui), true);
        assert_eq!(first, drawn.draw(0.8, Some(&ui), true), "{:?}: the first is the frame as drawn", tier.id);
        assert!(held.renderer.stats().hold.taken, "{:?}", tier.id);
        for shade in [1.2, 0.3] {
            assert_eq!(held.draw(shade, Some(&ui), true), first, "{:?}: a held frame is the first", tier.id);
            assert_eq!(held.ran(), [HELD_UPLOADS_PASS, UI_PASS], "{:?}", tier.id);
            assert!(held.renderer.stats().hold.unprepared, "{:?}: nothing of the world prepared", tier.id);
        }
        // The hold's end: the frame a renderer that never held draws after the take, the held frames having
        // prepared and recorded nothing of the world, temporal AA's history and jitter included.
        let resumed = held.draw(0.6, Some(&ui), false);
        assert_eq!(resumed, drawn.draw(0.6, Some(&ui), false), "{:?}: the frame after the hold", tier.id);
    }
}

/// A target resized under a hold (a window's resize, a phone's rotation under the pause) draws its next frame
/// whole where the caller said the size before `prepare`, as a stage does: the frame a renderer that never held
/// draws at the new size, the interface over it, its picture taken again for the held frames after it (F7-2).
/// A caller that didn't say finds the size changed only at `record`, with nothing of the world prepared: that
/// frame draws its interface over black, never leaving the target unwritten, and the next draws whole.
#[test]
#[ignore = "needs a GPU"]
fn a_target_resized_under_a_hold_draws_whole() {
    const RESIZED: (u32, u32) = (200, 160);
    let ui = screen();
    for says_size in [true, false] {
        let mut held = Harness { says_size, ..Harness::new(RenderSettings::default()) };
        let mut drawn = Harness::new(RenderSettings { hold_scene: false, ..RenderSettings::default() });
        for harness in [&mut held, &mut drawn] {
            harness.draw(0.5, Some(&ui), false);
            harness.draw(0.8, Some(&ui), true);
        }
        held.draw(1.2, Some(&ui), true);
        assert!(held.renderer.stats().hold.held, "says the size: {says_size}");
        for harness in [&mut held, &mut drawn] {
            harness.resize(RESIZED);
        }
        if !says_size {
            let over_black = held.draw(0.3, Some(&ui), true);
            assert_eq!(held.ran(), [HELD_UPLOADS_PASS, HELD_CLEAR_PASS, UI_PASS], "nothing of the world's");
            assert!(
                !held.renderer.stats().hold.held,
                "the picture isn't put back on a target of another size"
            );
            assert_eq!(over_black[..4], [0, 0, 0, 255], "black outside the panel");
            assert!(
                over_black.as_chunks::<4>().0.iter().any(|texel| texel[1] > 100),
                "the interface's disc drew"
            );
        }
        let whole = held.draw(0.3, Some(&ui), true);
        let says = format!("says the size: {says_size}");
        assert_eq!(whole, drawn.draw(0.3, Some(&ui), true), "{says}: drawn whole at the new size");
        assert!(held.ran().contains(&MAIN_PASS), "{says}");
        let stats = held.renderer.stats().hold;
        assert!(stats.taken && !stats.held, "{says}: {stats:?}");
        assert_eq!(stats.bytes, u64::from(RESIZED.0 * RESIZED.1 * 4), "{says}");
        assert_eq!(held.draw(0.9, Some(&ui), true), whole, "{says}: the frames after hold the new picture");
        assert_eq!(held.ran(), [HELD_UPLOADS_PASS, UI_PASS], "{says}");
    }
}

/// A hold longer than the transient pool keeps an unused texture (60 frames) ages none of the pool's (a fix after F7's
/// review): a held frame's graph doesn't age the pool (`FrameGraph::mark_held`), so the frame that ends the hold finds
/// every one it drew with still there.
#[test]
#[ignore = "needs a GPU"]
fn a_long_hold_evicts_nothing_from_the_transient_pool() {
    let ui = screen();
    let mut held = Harness::new(RenderSettings::default());
    held.draw(0.5, Some(&ui), false);
    held.draw(0.8, Some(&ui), true);
    let before = held.graph.stats().pool;
    for _ in 0..90 {
        held.draw(1.2, Some(&ui), true);
        assert!(held.renderer.stats().hold.held);
    }
    held.draw(0.6, Some(&ui), false);
    let after = held.graph.stats().pool;
    assert_eq!(after.evicted, before.evicted, "nothing expired under the hold");
    assert_eq!(after.textures, before.textures, "and the frame after it made none");
}

/// A held frame's GPU work is timed whole where a bench asks (M6 Z2b, `GraphExecutor::set_time_held`): every held
/// frame's timings come back with its interface's pass decoded and a span, where without the wait Apple GPUs bring
/// many held frames' lone pair back with a stale end and drop it (Z2's `hold-under-menus`: most of them).
/// A device without timestamp queries times nothing, and the test says so and passes.
#[test]
#[ignore = "needs a GPU"]
fn a_held_frames_gpu_work_is_timed_whole_where_a_bench_asks() {
    let ui = screen();
    let mut held = Harness::new(RenderSettings::default());
    if !held.graph.set_gpu_timing(&held.gpu, true) {
        eprintln!("no timestamp queries on this device: nothing to time");
        return;
    }
    held.graph.set_time_held(true);
    held.draw(0.5, Some(&ui), false);
    held.draw(0.8, Some(&ui), true);
    let mut frames = Vec::new();
    let mut timed = std::collections::BTreeMap::new();
    for _ in 0..60 {
        held.draw(1.2, Some(&ui), true);
        assert!(held.renderer.stats().hold.held);
        frames.push(held.graph.frames());
        for timings in held.graph.gpu_timings_read() {
            timed.insert(timings.frame, timings.clone());
        }
    }
    // The last frame's come back at the next frame's begin.
    frames.pop();
    for frame in frames {
        let timings = timed.get(&frame).unwrap_or_else(|| panic!("held frame {frame}'s timings came back"));
        assert!(timings.every_timed_pass, "held frame {frame} has a span: {timings:?}");
        let interface =
            timings.get(UI_PASS).unwrap_or_else(|| panic!("its interface's pass is timed: {timings:?}"));
        assert!(timings.span() >= interface.duration, "the span holds it: {timings:?}");
        assert!(timings.get(MAIN_PASS).is_none(), "and nothing of the world's: {timings:?}");
    }
}

/// A packet that asks with no interface to put the picture back through holds nothing until one draws; the arm
/// off holds nothing at all, and builds nothing for it.
#[test]
#[ignore = "needs a GPU"]
fn the_arm_off_holds_nothing_and_builds_no_pipeline_for_it() {
    let ui = screen();
    let mut off = Harness::new(RenderSettings { hold_scene: false, ..RenderSettings::default() });
    for shade in [0.5, 0.9, 0.4] {
        off.draw(shade, Some(&ui), true);
        assert!(off.ran().contains(&MAIN_PASS));
        assert_eq!(off.renderer.stats().hold, sapphire_render::HoldStats::default());
    }
    assert_eq!(off.renderer.stats().ui.pipelines, 1, "no held frame's pipeline");
    let mut on = Harness::new(RenderSettings::default());
    on.draw(0.5, None, true);
    assert!(!on.renderer.stats().hold.taken, "nothing to put the picture back with");
    on.draw(0.5, Some(&ui), true);
    assert!(on.renderer.stats().hold.taken);
    assert_eq!(on.renderer.stats().ui.pipelines, 2, "the held frame's beside the quads'");
}

/// The meshes the frames of [`what_packets_say_once_under_a_hold_is_drawn_after_it`] stand.
#[derive(Clone, Copy)]
struct Stood {
    still: MeshHandle,
    skinned: MeshHandle,
}

/// What a case's packets say once under the hold, a packet each.
type Says = fn(&mut FramePacket, Stood);

/// A lamp by the instances, so the per-object path's lists follow where each stands.
fn lamp(packet: &mut FramePacket) {
    packet.lights.push(LocalLight {
        position: Vec3::new(1.5, 1.0, 1.5),
        color: Vec3::new(1.0, 0.4, 0.2),
        intensity: 6.0,
        range: 2.5,
        kind: LightKind::Point,
    });
}

fn at(x: f32, y: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, 0.0)) * Mat4::from_scale(Vec3::splat(0.6))
}

/// Another place to look from, cut to.
fn cut(packet: &mut FramePacket) {
    let aspect = SIZE.0 as f32 / SIZE.1 as f32;
    let eye = Vec3::new(2.0, 2.0, 4.0);
    let camera = CameraData::look_at(eye, Vec3::ZERO, Vec3::Y, 50.0 * PI / 180.0, aspect, 0.1);
    packet.views[0] = ViewData { cut: true, ..ViewData::new(camera) };
}

/// What a packet says only once, said under a hold, is drawn by the frame that ends it as a renderer that never
/// holds draws it: an instance added, given another mesh, moved or removed, a pose, a cut, and a zone's swap, which
/// is all of them. The frames that say nothing prepare nothing of the world, before it and after.
#[test]
#[ignore = "needs a GPU"]
fn what_packets_say_once_under_a_hold_is_drawn_after_it() {
    let cases: [(&str, &[Says]); 7] = [
        (
            "a skinned instance added, and posed in the next packet",
            &[
                |packet, stood| packet.instances.changed.push(instance(3, stood.skinned, at(0.0, 1.4))),
                |packet, _| packet.push_skinned(InstanceId(3), bend(0.9, 0.3), [0.5]),
            ],
        ),
        (
            "a still instance given a skinned mesh, posed with it",
            &[|packet, stood| {
                packet.instances.changed.push(instance(1, stood.skinned, at(-1.2, 0.0)));
                packet.push_skinned(InstanceId(1), bend(-0.8, 0.2), [0.0]);
            }],
        ),
        ("a pose", &[|packet, _| packet.push_skinned(InstanceId(2), bend(-1.0, 0.4), [0.8])]),
        ("a caster removed", &[|packet, _| packet.instances.removed.push(InstanceId(1))]),
        ("a skinned instance removed", &[|packet, _| packet.instances.removed.push(InstanceId(2))]),
        (
            "an instance moved into the lamp's reach",
            &[|packet, stood| packet.instances.changed.push(instance(1, stood.still, at(1.2, 1.2)))],
        ),
        (
            "a zone's swap",
            &[
                |packet, stood| {
                    packet.instances.removed.extend([InstanceId(1), InstanceId(2)]);
                    packet.instances.changed.push(instance(7, stood.skinned, at(-0.7, 0.3)));
                    cut(packet);
                },
                |packet, stood| {
                    packet.push_skinned(InstanceId(7), bend(0.6, 0.0), [0.2]);
                    packet.instances.changed.push(instance(8, stood.still, at(0.9, 0.5)));
                },
            ],
        ),
    ];
    let ui = screen();
    for light_path in [LightPath::Clustered, LightPath::PerObject] {
        for (case, packets) in cases {
            let case = format!("{case}, {light_path:?}");
            let settings = RenderSettings { light_path, ..RenderSettings::default() };
            let mut held = Harness::new(settings);
            let mut drawn = Harness::new(RenderSettings { hold_scene: false, ..settings });
            let mut ends = Vec::new();
            for harness in [&mut held, &mut drawn] {
                let holding = harness.renderer.settings().hold_scene;
                let renderer = &mut harness.renderer;
                let stood = Stood {
                    still: upload(renderer, &sphere(colored([0.2, 0.7, 0.9]))),
                    skinned: upload(renderer, &skinned_sphere(colored([0.9, 0.5, 0.3]))),
                };
                let swapped = case.starts_with("a zone");
                // The moved instance starts out of the lamp's reach, so its per-object light list must change.
                let start = if case.starts_with("an instance moved") { at(-6.0, 0.0) } else { at(-1.2, 0.0) };
                harness.draw_with(0.5, Some(&ui), false, &|packet| {
                    lamp(packet);
                    packet.instances.changed.push(instance(1, stood.still, start));
                    packet.instances.changed.push(instance(2, stood.skinned, at(1.0, 0.0)));
                    packet.push_skinned(InstanceId(2), bend(0.5, 0.1), [0.3]);
                });
                let before = harness.draw_with(0.5, Some(&ui), true, &lamp);
                // A still frame, what's said once, and a still frame again.
                harness.draw_with(0.5, Some(&ui), true, &lamp);
                assert_eq!(harness.renderer.stats().hold.unprepared, holding, "{case}: nothing said");
                for says in packets {
                    let shown = harness.draw_with(0.5, Some(&ui), true, &|packet| {
                        lamp(packet);
                        says(packet, stood);
                    });
                    let stats = harness.renderer.stats();
                    assert_eq!(stats.hold.held, holding, "{case}");
                    assert_eq!(shown == before, holding, "{case}: a held frame shows the hold's first");
                    assert_eq!(stats.skinning.ignored_poses, 0, "{case}");
                }
                let after = |packet: &mut FramePacket| {
                    lamp(packet);
                    if swapped {
                        cut(packet);
                        packet.views[0].cut = false;
                    }
                };
                harness.draw_with(0.5, Some(&ui), true, &after);
                assert_eq!(harness.renderer.stats().hold.unprepared, holding, "{case}: nothing said again");
                let end = harness.draw_with(0.5, Some(&ui), false, &after);
                assert!(end != before, "{case}: it shows");
                let stats = harness.renderer.stats();
                ends.push((end, (stats.instances, stats.draws, stats.skinning.instances)));
            }
            let [(held, held_stats), (drawn, drawn_stats)] = &ends[..] else { unreachable!() };
            assert_eq!(held_stats, drawn_stats, "{case}: instances, draws and skinned instances");
            let differ = held.iter().zip(drawn).filter(|(a, b)| a != b).count();
            assert_eq!(differ, 0, "{case}: the frame after the hold is the never-holding renderer's");
        }
    }
}

/// A camera cut sent under a hold waits for the frame that ends it, whichever held frame says it: temporal AA
/// drops its history there rather than reproject the old view.
#[test]
#[ignore = "needs a GPU"]
fn a_cut_under_a_hold_waits_for_the_next_frame_that_draws() {
    let ui = screen();
    let table = TierTable::shipped();
    let tier = table.tiers().iter().find(|tier| tier.render_settings().temporal);
    let mut held = Harness::new(tier.expect("a desktop tier").render_settings());
    for hold in [false, false, true, true] {
        held.draw(0.5, Some(&ui), hold);
    }
    let before = held.renderer.stats().temporal.resets;
    held.draw_with(0.5, Some(&ui), true, &cut);
    held.draw(0.5, Some(&ui), true);
    assert_eq!(held.renderer.stats().temporal.resets, before, "no held frame resolves");
    held.draw(0.5, Some(&ui), false);
    let temporal = held.renderer.stats().temporal;
    assert_eq!((temporal.resets, temporal.reset), (before + 1, Some(HistoryReset::Cut)));
    held.draw(0.5, Some(&ui), false);
    assert_eq!(held.renderer.stats().temporal.reset, None, "and once");
}

/// Grass's interaction buffer and deep snow's press go on after a hold from the hold's first frame, the last that
/// wrote them: the ground that frame's move brought in isn't brought in again by the frame that ends the hold.
#[test]
#[ignore = "needs a GPU"]
fn the_trail_and_the_press_go_on_after_a_hold_from_the_holds_first_frame() {
    let ui = screen();
    let mut held = Harness::new(RenderSettings::default());
    // The trail's refill is built with the foliage that reads it.
    let foliage = PipelineKey {
        family: MaterialFamily::Foliage,
        flags: MaterialFlags::empty(),
        format: PositionFormat::Float32,
        reflection: false,
    };
    held.renderer.prewarm(&PipelineInventory {
        meshes: [foliage].into_iter().collect(),
        foliage_field: true,
        grass_trail: true,
        cover_surfaces: true,
        ..PipelineInventory::default()
    });
    let aspect = SIZE.0 as f32 / SIZE.1 as f32;
    let mut frame = |x: f32, hold: bool| {
        let eye = Vec3::new(x, 1.0, 5.0);
        let camera = CameraData::look_at(eye, Vec3::ZERO, Vec3::Y, 60.0 * PI / 180.0, aspect, 0.1);
        held.draw_with(0.5, Some(&ui), hold, &|packet| packet.views[0] = ViewData::new(camera));
        let (hold, trail) = (held.renderer.stats().hold, held.renderer.stats().grass_trail);
        (hold.unprepared, trail.texels_brought_in, trail.press.texels_brought_in)
    };
    frame(0.0, false);
    // Half a metre: four columns of the trail's 256 texels over 32 m, eight of the press's 512.
    assert_eq!(frame(0.5, true), (false, 4 * 256, 8 * 512), "the hold's first frame, drawn whole");
    for _ in 0..3 {
        assert!(frame(0.5, true).0, "held, nothing of the world prepared");
    }
    assert_eq!(frame(0.5, false), (false, 0, 0), "the eye stood still since");
}

/// A held frame is a frame for what isn't drawn (a pause's trip still arrives): each starts the budget for raising
/// textures over and counts its own raises, and the meshes freed under the hold go back to the device, the pool at
/// its floor, while it lasts.
#[test]
#[ignore = "needs a GPU"]
fn a_held_frame_gives_memory_back_and_lets_texture_raises_go_on() {
    let ui = screen();
    let mut held = Harness::new(RenderSettings::default());
    let meshes: Vec<_> =
        (0..24).map(|_| upload(&mut held.renderer, &sphere(colored([0.2, 0.7, 0.9])))).collect();
    let stand = |packet: &mut FramePacket| {
        packet.instances.changed.push(instance(0, meshes[0], at(0.0, 0.0)));
    };
    held.draw_with(0.5, Some(&ui), false, &stand);
    for _ in 0..2 {
        held.draw(0.5, Some(&ui), true);
    }
    let full = held.renderer.stats();

    // Every mesh but the one that stands, freed under the hold.
    for &mesh in &meshes[1..] {
        held.renderer.free_mesh(mesh);
    }
    held.renderer.compact_meshes();
    // And a texture raised a level a frame, each the whole of a frame's budget.
    let id = AssetId::from_bytes([9; 16]);
    let desc = TextureDesc {
        format: TextureFormat::Rgba8UnormSrgb,
        width: 64,
        height: 64,
        mip_level_count: 7,
        swizzle: Default::default(),
    };
    let data = |level: u32| vec![level as u8; desc.level_byte_len(level) as usize];
    let levels: Vec<Vec<u8>> = (0..7).map(data).collect();
    let tail = TextureTail {
        texture: Texture {
            desc: TextureDesc { width: 8, height: 8, mip_level_count: 4, ..desc },
            levels: levels[3..].iter().map(Vec::as_slice).collect(),
        },
        above: 3,
    };
    let mut texture = GpuTexture::upload_tail(&held.gpu, &tail, "raised under a hold").expect("the tail");
    held.renderer.set_mip_budget(1);
    for level in (0..3u32).rev() {
        assert!(held.renderer.may_raise(1 << 20), "level {level}: a frame's first raise always fits");
        let cooked = TextureLevel {
            texture: id,
            level,
            format: desc.format.vk_format(),
            width: 64 >> level,
            height: 64 >> level,
            data: levels[level as usize].clone(),
        }
        .to_cooked()
        .expect("cooked");
        let raise = [TextureLevel::read(&cooked).expect("a valid level")];
        held.renderer.raise_texture(id, &mut texture, &raise).expect("raised");
        assert!(!held.renderer.may_raise(1), "level {level}: and spends it");
        held.draw(0.5, Some(&ui), true);
        let stats = held.renderer.stats();
        assert!(stats.hold.unprepared, "{:?}", stats.hold);
        assert_eq!(stats.mip_streaming.raises, 1, "level {level}: the frame's own count");
    }
    for _ in 0..12 {
        held.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        held.draw(0.5, Some(&ui), true);
        assert!(held.renderer.stats().hold.unprepared);
    }
    let stats = held.renderer.stats();
    assert_eq!((stats.mip_streaming.raises, stats.mip_streaming.retiring), (0, 0), "the old textures went");
    assert!(stats.mesh_pool_bytes < full.mesh_pool_bytes / 8, "the freed meshes' room came back");
    assert!(held.renderer.meshes_at_floor() && !stats.mesh_pool.compacting, "{:?}", stats.mesh_pool);
    assert_eq!(stats.mesh_pool.retired, 0);

    // The frame that ends it draws what stands from where it now lies.
    let mut never = Harness::new(RenderSettings::default());
    let alone = upload(&mut never.renderer, &sphere(colored([0.2, 0.7, 0.9])));
    never.draw_with(0.5, Some(&ui), false, &|packet| {
        packet.instances.changed.push(instance(0, alone, at(0.0, 0.0)));
    });
    assert_eq!(held.draw(0.5, Some(&ui), false), never.draw(0.5, Some(&ui), false));
}
