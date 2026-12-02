//! The scene held under modal screens (M6 F7, the `held` module): the hold's first frame is the frame drawn as
//! before it, to the bit; a held frame records no pass of the world's and shows that frame under its interface,
//! whatever the world did meanwhile; the hold's end draws the world again; and with the arm off nothing holds.
//! They need a GPU: run with `cargo test -p sapphire_render --test gpu held:: -- --ignored`.

use std::f32::consts::PI;

use glam::{Vec2, Vec3};
use sapphire_render::graph::{FrameGraph, GraphExecutor, PassReport};
use sapphire_render::quality::TierTable;
use sapphire_render::{
    CameraData, DirectionalLight, FramePacketRing, HELD_CLEAR_PASS, HELD_UPLOADS_PASS, MAIN_PASS, PREPASSES,
    RenderSettings, Renderer, SkyGradient, UI_PASS, UiDrawList, ViewData,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};
use sapphire_ui::{Atlas, Paint, Painter};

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
    gpu: GpuContext,
    renderer: Renderer,
    graph: GraphExecutor,
    ring: FramePacketRing,
    target: wgpu::Texture,
    /// Whether it says the target's size before each `prepare`, as a stage does (`Renderer::set_target_size`).
    says_size: bool,
}

impl Harness {
    fn new(settings: RenderSettings) -> Self {
        let gpu = gpu();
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
        if self.says_size {
            self.renderer.set_target_size(size);
        }
        self.renderer.prepare(&self.gpu, self.ring.current());
        let view = self.target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target);
        self.graph.execute(&self.gpu, graph).expect("a valid frame");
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
/// folded into its sharpen on frames that don't take (F7-R3): the hold's first frame is the frame a renderer that
/// never holds draws, to the bit, and each held frame is that first frame.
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

/// A hold longer than the transient pool keeps an unused texture (60 frames) ages none of the pool's (F7-R2):
/// a held frame's graph doesn't age the pool (`FrameGraph::mark_held`), so the frame that ends the hold finds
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
