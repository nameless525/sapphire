//! What a hold leaves as it stood inside the renderer, where no picture shows it. The holds themselves are drawn and
//! read back in `tests/gpu/held.rs`. They need a GPU: run them with
//! `cargo test -p sapphire_render --lib -- --ignored held::`.

use glam::{Vec2, Vec3};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

use crate::graph::{FrameGraph, GraphExecutor};
use crate::levels::RUNG_BIAS_STEP;
use crate::{CameraData, FramePacketRing, RenderSettings, Renderer, UiDrawList, ViewData};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const SIDE: u32 = 32;

/// The heat ladder's level-of-detail rung, taken under a menu: the ramp that spreads its switches over frames waits
/// for frames that draw, or the first one after the hold would switch half the view at once.
#[test]
#[ignore = "needs a GPU"]
fn a_rungs_bias_ramps_only_through_frames_that_draw() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let mut renderer = Renderer::new(&gpu, FORMAT, RenderSettings::default()).expect("renderer");
    let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let atlas = sapphire_ui::Atlas::paint();
    let mut ui =
        UiDrawList { viewport: [SIDE as f32; 2], atlas: Some(atlas.image.clone()), ..UiDrawList::default() };
    let mut painter = sapphire_ui::Painter::new(&mut ui.quads, &atlas.sprites);
    let (disc, fill) = (painter.sprites().disc, sapphire_ui::Paint::fill([255; 4]));
    painter.sprite(disc, Vec2::splat(16.0), Vec2::splat(8.0), 0.0, fill);

    let (mut packets, mut graph) = (FramePacketRing::new(), GraphExecutor::new());
    // The bias each frame chooses its levels by.
    let mut frame = |renderer: &mut Renderer, hold: bool| {
        let packet = packets.begin();
        let camera = CameraData::look_at(Vec3::Z * 4.0, Vec3::ZERO, Vec3::Y, 1.0, 1.0, 0.1);
        packet.views.push(ViewData::new(camera));
        packet.ui.clone_from(&ui);
        packet.hold_scene = hold;
        renderer.prepare(&gpu, packets.current());
        let mut frame = FrameGraph::new();
        let output = frame.import_texture("target", &view);
        renderer.record(&mut frame, output);
        graph.execute(&gpu, frame).expect("a valid graph");
        (renderer.stats().hold.held, renderer.rung_lod_bias())
    };
    for _ in 0..2 {
        assert_eq!(frame(&mut renderer, false), (false, 0.0));
    }
    assert_eq!(frame(&mut renderer, true), (false, 0.0), "the hold's first is drawn");
    renderer.set_rung_lod_bias(1.0).expect("in range");
    for _ in 0..40 {
        assert!(frame(&mut renderer, true).0);
    }
    for step in 1..=3u8 {
        let drawn = frame(&mut renderer, false);
        assert_eq!(drawn, (false, f32::from(step) * RUNG_BIAS_STEP), "drawn frame {step} after it");
    }
}
