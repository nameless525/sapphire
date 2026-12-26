//! The viewport with the real renderer, on a real GPU and with no window: an editor in a harness asks for a pane,
//! the stage draws into it, and [`Painter`] does what the editor's window does, against a texture.
//!
//! They need a GPU and a cook: `cargo xtask content`, and `cargo xtask content --cook editor` for the zone
//! panel's, then `cargo test -p sapphire_editor --test viewport_stage -- --ignored --test-threads=1`. Costs are
//! worth reading optimized, as `cargo xtask editor` builds: `--profile tools`, with `--nocapture`.
//!
//! CI's App tests job runs the five it names on a CPU rasterizer on every PR; the rest run on a real GPU alone,
//! on Metal in CI's nightly (`nightly-metal`), and `a_screen_shows_what_its_golden_does` compares with the Metal
//! goldens, so run the whole file on a Mac when a change touches the viewport, the game's screens or what they
//! show.

#![allow(clippy::print_stdout, reason = "with --nocapture, its numbers are what it is run for")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use egui::mutex::RwLock;
use egui_kittest::kittest::Queryable as _;
use egui_kittest::{Harness, TestRenderer};
use egui_wgpu::RendererOptions;
use game_combat::combat::{Combat, CombatOption, no_bindings};
use game_combat::documents::FightDocuments;
use game_combat::fight::Fight;
use sapphire_assets::ui::UiDocument;
use sapphire_document::PropertyPath;
use sapphire_editor::browse::CookIndex;
use sapphire_editor::commands::{Command, SCRIPT_SUFFIX, Script};
use sapphire_editor::cook::{CookPlan, CookRefusal, Cooked, Cooker, Pipeline, Runner, Running};
use sapphire_editor::edits::{EntryRef, Track, set_window};
use sapphire_editor::gizmo::{Axis, Gizmo};
use sapphire_editor::look::Side;
use sapphire_editor::overlay::ZoneOverlay;
use sapphire_editor::recovery::Recovery;
use sapphire_editor::screen::{Aspect, StandIn};
use sapphire_editor::shell::Pane;
use sapphire_editor::viewport::GraphSource;
use sapphire_editor::viewport::{
    OutsideView, SETTLING_FRAMES, StageView, TimelineShown, ViewShow, ZoneMarks, controls_of, on_pixels,
    play_frames, play_timeline, stand, stand_fight, stand_zone_fight, stand_zone_stage,
};
use sapphire_editor::{Editor, Options};
use sapphire_gameplay::replay::{LiveMoves, SCENARIOS, find_scenario};
use sapphire_gameplay::targeting::TargetingTuning;
use sapphire_gameplay::{ActorId, SimConfig, Simulation};
use sapphire_platform::{Event, Host, KeyEvent, Keycode, Modifiers, Scancode, Timestamp, WindowId};
use sapphire_render::debug_view::DEBUG_VIEW;
use sapphire_render::quality::TierId;
use sapphire_render::{DebugView, FieldPreview};
use sapphire_rhi::{GpuContext, wgpu};
use sapphire_stage::lookdev::{LookDevDesc, Shot};
use sapphire_stage::scene::TownLook;
use sapphire_stage::vfx::{EffectAt, EffectPlace};
use sapphire_stage::{CaptureTextures, Content, Readback, Stage, headless_gpu, lookdev};
use sapphire_time::{FixedStepConfig, FixedStepDriver, Stopwatch};
use sapphire_tod::TodTimeline;
use sapphire_tod::light_rig::LightRigLibrary;
use sapphire_vfx::EffectLibrary;
use sapphire_world::effects::world_budget;

mod foliage_cook;

/// Moves that name no clip.
const SLICE: &str = include_str!("../../../crates/sapphire_moves/test_content/slice.moves.ron");
const TARGETING: &str = include_str!("../../../crates/sapphire_simulation/default_targeting.ron");

const PLAIN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SRGB: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace").to_owned()
}

fn cook() -> PathBuf {
    root().join("target/content/desktop")
}

fn player_path() -> PathBuf {
    root().join("content/combat/player/player.moves.ron")
}

fn host() -> Host {
    Host::with_content_at(&cook())
}

fn device() -> Arc<GpuContext> {
    Arc::new(headless_gpu().expect("a GPU"))
}

/// egui's renderer on the engine's device.
#[derive(Clone)]
struct Painter {
    renderer: Arc<RwLock<egui_wgpu::Renderer>>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
}

impl Painter {
    fn new(gpu: &GpuContext, format: wgpu::TextureFormat) -> Self {
        let renderer = egui_wgpu::Renderer::new(gpu.device(), format, RendererOptions::PREDICTABLE);
        Self {
            renderer: Arc::new(RwLock::new(renderer)),
            device: gpu.device().clone(),
            queue: gpu.queue().clone(),
            format,
        }
    }

    /// Paints the harness's last pass, as the window does, and reads it back.
    fn paint(&self, gpu: &GpuContext, harness: &Harness<'_, Editor>) -> Image {
        read_texture(gpu, &self.paint_only(harness))
    }

    /// Paints the harness's last pass.
    fn paint_only(&self, harness: &Harness<'_, Editor>) -> wgpu::Texture {
        let output = harness.output();
        let pixels_per_point = output.pixels_per_point;
        let primitives = harness.ctx.tessellate(output.shapes.clone(), pixels_per_point);
        let size = harness.ctx.content_rect().size() * pixels_per_point;
        let (width, height) = (size.x.round() as u32, size.y.round() as u32);
        let framebuffer = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shell"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = framebuffer.create_view(&wgpu::TextureViewDescriptor::default());
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [width, height], pixels_per_point };
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut renderer = self.renderer.write();
        renderer.update_buffers(&self.device, &self.queue, &mut encoder, &primitives, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("shell"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            renderer.render(&mut pass, &primitives, &screen);
        }
        drop(renderer);
        self.queue.submit([encoder.finish()]);
        framebuffer
    }
}

impl TestRenderer for Painter {
    fn handle_delta(&mut self, delta: &mut egui::TexturesDelta) {
        let mut renderer = self.renderer.write();
        for (id, deltas) in &delta.set {
            for image in deltas {
                renderer.update_texture(&self.device, &self.queue, *id, image);
            }
        }
        delta.set.clear();
        for id in delta.free.drain() {
            renderer.free_texture(&id);
        }
    }
}

struct Image {
    width: u32,
    pixels: Vec<u8>,
}

impl Image {
    /// The pixels of `rect`, at a scale of 1.
    fn cropped(&self, rect: egui::Rect) -> Self {
        let (left, top) = (rect.min.x as u32, rect.min.y as u32);
        let (width, height) = (rect.width() as u32, rect.height() as u32);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in top..top + height {
            for x in left..left + width {
                pixels.extend_from_slice(self.at(x, y));
            }
        }
        Self { width, pixels }
    }

    fn at(&self, x: u32, y: u32) -> &[u8] {
        let at = ((y * self.width + x) * 4) as usize;
        &self.pixels[at..at + 4]
    }
}

fn read_texture(gpu: &GpuContext, texture: &wgpu::Texture) -> Image {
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
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    gpu.queue().submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("maps"));
    gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("polls");
    let mapped = buffer.slice(..).get_mapped_range().expect("mapped");
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for line in mapped.chunks(row as usize) {
        pixels.extend_from_slice(&line[..(width * 4) as usize]);
    }
    Image { width, pixels }
}

/// An editor on the player's moves, with the viewport's tab in front.
fn editor_harness(painter: &Painter, size: (f32, f32), scale: f32) -> Harness<'static, Editor> {
    let options =
        Options { file: Some(player_path()), content: Some(cook()), link: None, pipeline: None, game: None };
    let mut editor = Editor::new(options);
    editor.shell_mut().open(Pane::Viewport);
    harness_on(painter, editor, size, scale)
}

/// A new egui over `editor`, as the window makes after a lost device.
fn harness_on(
    painter: &Painter,
    editor: Editor,
    (width, height): (f32, f32),
    scale: f32,
) -> Harness<'static, Editor> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(width, height))
        .with_pixels_per_point(scale)
        .with_accessibility_check(false)
        .with_step_dt(1.0 / 60.0)
        .renderer(painter.clone())
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor);
    harness.run_steps(2);
    harness
}

/// Passes and engine frames as a window runs them, until the viewport has settled. The pass after is what shows.
fn settle(harness: &mut Harness<'_, Editor>, view: &mut StageView, gpu: &Arc<GpuContext>, painter: &Painter) {
    for _ in 0..200 {
        harness.step();
        view.draw(gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        if !harness.state_mut().viewport().is_settling() {
            harness.step();
            view.draw(gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
            return;
        }
    }
    panic!("it never settled");
}

/// What a capture of the same scene draws, in the same frames: a stage of its own at `sizes` in turn, with the
/// player's moves as the file has them, and the last read back.
fn capture(
    stage: &mut Stage<ViewShow>,
    sizes: &[(u32, u32)],
    aim: impl Fn(&mut Stage<ViewShow>, usize),
) -> Image {
    let mut last = None;
    for (round, &(width, height)) in sizes.iter().enumerate() {
        aim(stage, round);
        let target = stage.target(width, height, wgpu::TextureUsages::COPY_SRC);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let readback = Readback::new(&stage.gpu, width, height);
        // As in StageView's still preview, settle the eye and run scene cleanup every frame.
        for frame in 1..=SETTLING_FRAMES {
            stage.renderer.settle_eye();
            let copy = (frame == SETTLING_FRAMES).then_some(&readback);
            stage.render_capture_frame(&view, 1.0, copy).expect("draws");
        }
        stage.check_gpu().expect("no errors");
        last = Some(Image { width, pixels: readback.read(&stage.gpu).expect("reads") });
    }
    last.expect("a size")
}

/// A stage as the viewport makes it, on the document's moves.
fn capture_stage(gpu: &Arc<GpuContext>, harness: &mut Harness<'_, Editor>) -> Stage<ViewShow> {
    let mut stage = stand(&host(), gpu).expect("stands");
    let frame = harness.state_mut().viewport_frame();
    let (name, set) = frame.moves.expect("the player's moves compile");
    let mut live = stage.show.fight.documents.live();
    live.remember(name, set.clone());
    let Stage { show, scene, content, .. } = &mut stage;
    show.fight.start_on(&sapphire_editor::viewport::the_fight(), live, scene, content).expect("starts");
    stage
}

/// Ordinary renderer regressions and the two release checks have different gates. Always
/// report all three on the original RGB samples, so a passing portable run can't certify an exit.
fn verdicts(most: u8, count: usize, portable: (u8, usize)) -> [bool; 3] {
    [most <= portable.0 && count <= portable.1, most <= 1 && count <= 3, count == 0]
}

fn agrees(most: u8, count: usize, name: &str, bound: (u8, usize)) -> bool {
    let [portable, exit9, exact] = verdicts(most, count, bound);
    println!("{name}: pixels={count} max_rgb={most} portable={portable} exit9={exit9} exact={exact}");
    match std::env::var("SAPPHIRE_VIEWPORT_EXIT") {
        Err(std::env::VarError::NotPresent) => portable,
        Ok(exit) if exit == "9" => exit9,
        Ok(exit) if exit == "14" => exact,
        _ => panic!("SAPPHIRE_VIEWPORT_EXIT must be 9 or 14"),
    }
}

#[test]
fn the_portable_and_milestone_rgb_limits_are_distinct() {
    let plain = Image { width: 10, pixels: vec![0; 400] };
    for (changed, delta, expected) in [
        (0, 0, [true, true, true]),
        (1, 1, [true, true, false]),
        (3, 1, [true, true, false]),
        (4, 1, [true, false, false]),
        (1, 2, [true, false, false]),
        (24, 4, [true, false, false]),
        (25, 4, [false, false, false]),
        (24, 5, [false, false, false]),
    ] {
        let mut edited = Image { width: 10, pixels: vec![0; 400] };
        for pixel in edited.pixels.as_chunks_mut::<4>().0.iter_mut().take(changed) {
            pixel[2] = delta;
        }
        let (most, count, all) = differences(&plain, &edited, egui::Rect::ZERO, 1.0, 0);
        assert_eq!((most, count, all), (delta, changed, 100));
        assert_eq!(verdicts(most, count, (4, 24)), expected);
    }
}

/// Two runs of the renderer on one scene agree to within what [`how_far_two_captures_agree`] sees of them.
fn assert_runs_agree(most: u8, count: usize, name: &str) {
    assert!(agrees(most, count, name, (1, 4)), "{name}: {count} pixels differ, by up to {most}");
}

/// Keeps a frame to look at, and holds it to being a picture rather than two blank frames that agree.
fn is_a_picture(frame: &Image, name: &str) {
    let mut colours: Vec<&[u8]> = frame.pixels.chunks(4).collect();
    colours.sort_unstable();
    colours.dedup();
    assert!(colours.len() > 2000, "{name}: {} colours", colours.len());
    keep(frame, name);
}

/// Keeps a frame to look at, as `viewport_<name>.png`.
fn keep(frame: &Image, name: &str) {
    let folder = std::env::var_os("SAPPHIRE_EDITOR_CAPTURES")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from);
    std::fs::create_dir_all(&folder).expect("a folder for captures");
    let file = std::fs::File::create(folder.join(format!("viewport_{name}.png"))).expect("a file");
    let height = frame.pixels.len() as u32 / 4 / frame.width;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), frame.width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("a header");
    writer.write_image_data(&frame.pixels).expect("written");
}

/// The largest difference of a channel between a capture and where the frame shows in the shell, how many pixels
/// differ at all, and how many were compared. Leaves out `rim` pixels each way.
fn differences(
    frame: &Image,
    shell: &Image,
    rect: egui::Rect,
    pixels_per_point: f32,
    rim: u32,
) -> (u8, usize, usize) {
    let (left, top) =
        ((rect.min.x * pixels_per_point).round() as u32, (rect.min.y * pixels_per_point).round() as u32);
    let height = frame.pixels.len() as u32 / 4 / frame.width;
    let (mut most, mut count, mut all) = (0, 0, 0);
    for y in rim..height - rim {
        for x in rim..frame.width - rim {
            let (at, from) = (shell.at(x + left, y + top), frame.at(x, y));
            let difference = (0..3).map(|c| from[c].abs_diff(at[c])).max().unwrap_or(0);
            most = most.max(difference);
            count += usize::from(difference > 0);
            all += 1;
        }
    }
    (most, count, all)
}

/// The renderer in a pane shows what a capture of the same scene does, with its code values: on an sRGB framebuffer
/// and a plain one, at more than one size, at more than one scale.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_pane_shows_what_a_capture_does() {
    let gpu = device();
    let mut failures = Vec::new();
    for (name, format) in [("sRGB framebuffer", SRGB), ("plain framebuffer", PLAIN)] {
        for (size, scale) in [((1200.0, 700.0), 1.0), ((1000.0, 640.0), 2.0), ((1101.0, 677.0), 1.5)] {
            let painter = Painter::new(&gpu, format);
            let mut harness = editor_harness(&painter, size, scale);
            let mut view = StageView::default();
            settle(&mut harness, &mut view, &gpu, &painter);
            assert_eq!(view.frames(), u64::from(SETTLING_FRAMES), "only what settling asks for");
            assert_eq!(harness.state_mut().viewport().note(), None);
            let shell = painter.paint(&gpu, &harness);
            let rect = harness.state_mut().viewport().rect().expect("shown");
            let (_, pixels) = on_pixels(rect, scale);
            let mut stage = capture_stage(&gpu, &mut harness);
            let frame = capture(&mut stage, &[pixels], |_, _| ());
            is_a_picture(&frame, &format!("{}x{}", pixels.0, pixels.1));
            drop(stage);
            // The pane against what the stage drew, which no other run of the renderer comes into.
            let drawn = read_texture(&gpu, view.frame().expect("drawn"));
            let (most, count, all) = differences(&drawn, &shell, rect, scale, 0);
            println!("  against its own frame: {count} of {all} differ, by at most {most}");
            assert_eq!((most, count), (0, 0), "{name}, scale {scale}, {pixels:?}");
            let mut second = capture_stage(&gpu, &mut harness);
            let again = capture(&mut second, &[pixels], |_, _| ());
            let label = format!("{name}_{scale}_{}x{}", pixels.0, pixels.1);
            failures.extend(compare_repeats(&frame, &again, &shell, rect, scale, &label));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

/// A still view's textures are whole from its first frame, as a capture's are (M5 M4), the pane's and the stage a
/// test captures it against alike: streamed, they'd rise a level at a time over the next few frames, on frames that
/// hang on when the asset server's reads finish, and two views of one scene settled for the same frames would differ
/// where temporal AA's history caught a level.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_still_view_draws_its_textures_whole_from_its_first_frame() {
    let gpu = device();
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = editor_harness(&painter, (800.0, 520.0), 1.0);
    let mut view = StageView::default();
    for _ in 0..10 {
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        if view.frames() > 0 {
            break;
        }
    }
    assert_eq!(view.frames(), 1, "a frame drawn");
    let content = &view.stage().expect("stood").content;
    assert!(content.textures_settled(), "the pane's first frame drew every texture whole");

    let mut stage = capture_stage(&gpu, &mut harness);
    let target = stage.target(64, 64, wgpu::TextureUsages::empty());
    let target = target.create_view(&wgpu::TextureViewDescriptor::default());
    stage.render(&target, 1.0, |_, _| {}).expect("draws");
    assert!(stage.content.textures_settled(), "a capture's first frame drew every texture whole");
}

/// A resize shows in its own frame, and what it shows is what a capture of those frames does. It builds no
/// pipeline, and the document that came in built none either.
#[test]
#[ignore = "needs a GPU and a cook"]
fn opening_and_resizing_build_nothing() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let stage = view.stage().expect("stood");
    let after_open = stage.renderer.stats().pipelines;
    println!("after opening a document: {after_open:?}");
    let report = stage.renderer.first_use_report();
    assert_eq!(after_open.first_use_builds, 0, "{report}");

    let mut sizes = vec![on_pixels(harness.state_mut().viewport().rect().expect("shown"), 1.0).1];
    for size in [(1400.0, 800.0), (1000.0, 600.0), (1001.0, 601.0)] {
        harness.set_size(egui::vec2(size.0, size.1));
        settle(&mut harness, &mut view, &gpu, &painter);
        sizes.push(on_pixels(harness.state_mut().viewport().rect().expect("shown"), 1.0).1);
        let stage = view.stage().expect("stood");
        let pipelines = stage.renderer.stats().pipelines;
        assert_eq!(pipelines, after_open, "a resize to {size:?} built a pipeline");
    }
    let shell = painter.paint(&gpu, &harness);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let mut stage = capture_stage(&gpu, &mut harness);
    let frame = capture(&mut stage, &sizes, |_, _| ());
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!("after {sizes:?}: {count} of {all} pixels differ, by at most {most}");
    assert_runs_agree(most, count, "after resizing");
    let drawn = read_texture(&gpu, view.frame().expect("drawn"));
    assert_eq!(differences(&drawn, &shell, rect, 1.0, 0).1, 0, "a resize shows in its own frame");
}

/// A drag and a scroll over the pane aim a camera from outside the game. The stage draws what a capture does from
/// the same view, its frames settling the lens flares on a clock no run moves (M6 V10b), and with nothing changing
/// it stops drawing.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_camera_from_outside_aims_it() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let before = painter.paint(&gpu, &harness).cropped(rect);
    let drawn = view.frames();

    let from = rect.center();
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from + egui::vec2(60.0, -20.0));
    harness.step();
    harness.drop_at(from + egui::vec2(60.0, -20.0));
    settle(&mut harness, &mut view, &gpu, &painter);
    let stage = view.stage().expect("stood");
    let aimed: OutsideView = stage.show.outside.expect("a drag takes the view over");
    let eye = stage.scene.camera().eye();
    assert!(eye.distance(aimed.eye()) < 1e-4, "{eye} against {:?}", aimed.eye());
    assert!(
        stage.renderer.stats().post.settled,
        "with no run playing, a dragged view's frames settle the flares"
    );
    assert_eq!(view.frames(), drawn + u64::from(SETTLING_FRAMES), "one change, one settling");

    let after = painter.paint(&gpu, &harness);
    let (most, count, all) = differences(&before, &after, rect, 1.0, 0);
    println!("the drag moved {count} of {all} pixels, by at most {most}");
    assert!(count > all / 10, "{count} of {all}");

    let (_, pixels) = on_pixels(rect, 1.0);
    let mut stage = capture_stage(&gpu, &mut harness);
    let aim = |stage: &mut Stage<ViewShow>, round: usize| {
        if round == 1 {
            stage.show.outside = Some(aimed);
        }
    };
    let frame = capture(&mut stage, &[pixels, pixels], aim);
    let (most, count, all) = differences(&frame, &after, rect, 1.0, 0);
    println!("from the view it was dragged to: {count} of {all} pixels differ, by at most {most}");
    assert_runs_agree(most, count, "from the same view");
    drop(stage);

    let at_rest = view.frames();
    harness.run_steps(5);
    for _ in 0..5 {
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    }
    assert_eq!(view.frames(), at_rest, "nothing changed");
}

/// A viewport a tab away makes nothing, and closing its pane lets it all go.
#[test]
#[ignore = "needs a GPU and a cook"]
fn it_costs_nothing_until_it_shows() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let options =
        Options { file: Some(player_path()), content: Some(cook()), link: None, pipeline: None, game: None };
    let mut harness = harness_on(&painter, Editor::new(options), (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    harness.step();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    assert!(view.stage().is_none(), "the preview's in front");

    harness.state_mut().shell_mut().open(Pane::Viewport);
    settle(&mut harness, &mut view, &gpu, &painter);
    assert!(view.stage().is_some());

    harness.state_mut().shell_mut().open(Pane::Preview);
    harness.step();
    let frames = view.frames();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    assert_eq!(view.frames(), frames, "a tab away, it draws nothing");
    assert!(view.stage().is_some(), "and keeps what it stood");

    harness.state_mut().shell_mut().close(Pane::Viewport);
    harness.step();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    assert!(view.stage().is_none(), "closed, it goes");
}

/// The graph pane's live state (M6 T17b) from the viewport's stock fight, which the fixed step poses (M6 A9:
/// its fighters' presentation players play nothing): the viewport reads the fixed history's current player, and
/// through a run, Space pressed every second so she jumps and lands, the pane rings the state that player is in,
/// tick for tick, across at least two changes. Stood and not yet played, nothing is live and the bar says why;
/// behind a tab, nothing is live.
#[test]
#[ignore = "needs a GPU and a cook"]
fn the_graph_pane_rings_the_stock_fighters_fixed_step_state() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1400.0, 900.0), 1.0);
    let mut view = StageView::default();
    harness.state_mut().shell_mut().open(Pane::Viewport);
    settle(&mut harness, &mut view, &gpu, &painter);
    let graph = root().join("content/lookdev/character/character.animgraph.ron");
    harness.state_mut().run(Command::Open(graph)).expect("the heroine's graph opens");
    harness.state_mut().run(Command::GraphScope(vec!["locomotion".to_owned()])).expect("its machine");
    let frame = |harness: &mut Harness<'_, Editor>, view: &mut StageView| {
        harness.run_steps(1);
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    };
    frame(&mut harness, &mut view);
    let stage = view.stage().expect("stood");
    let character = stage.scene.graph_character().expect("the heroine plays a graph");
    assert!(
        stage.show.fight.show.posed_by_fixed_step(character),
        "the stock fight's heroine is a fixed body"
    );
    assert_eq!(
        harness.state_mut().viewport().graph_source(),
        GraphSource::FixedNotStepped,
        "stood, not played"
    );
    harness.run_steps(1);
    let _ = harness.get(egui_kittest::kittest::By::new().label_contains("hasn't stepped yet"));

    harness.get_by_label("Play in viewport").click();
    let mut nanos = 1_000_000_u64;
    let mut press = |view: &mut StageView, tick: usize| {
        nanos += 16_666_667;
        let timestamp = Timestamp::from_nanos(nanos);
        // Space down for three draws each second: a jump, its air and its landing.
        if tick.is_multiple_of(60) || tick % 60 == 3 {
            view.handle_event(&Event::Key(KeyEvent {
                timestamp,
                window: WindowId::from_raw(1),
                scancode: Scancode::SPACE,
                keycode: Keycode(0),
                modifiers: Modifiers::default(),
                down: tick.is_multiple_of(60),
                repeat: false,
            }));
        }
        view.read_input(timestamp);
    };
    let machine = sapphire_core::Name::new("locomotion");
    let (mut states, mut own) = (Vec::new(), sapphire_anim::GraphSnapshot::default());
    for tick in 0..600 {
        press(&mut view, tick);
        frame(&mut harness, &mut view);
        let Some(stage) = view.stage() else { continue };
        if !stage.show.fight.fixed_graph_snapshot(character, &mut own) {
            continue;
        }
        let source = harness.state_mut().viewport().graph_source();
        assert_eq!(source, GraphSource::FixedStep);
        assert_eq!(
            harness.state_mut().viewport().graph_snapshot(),
            Some(&own),
            "the fixed history's, this draw"
        );
        // The pane rings what the snapshot it read said, a pass behind the viewport's draw.
        harness.run_steps(1);
        let editor = harness.state();
        let view_shown = editor.graph_view().expect("the pane shows the machine");
        let ringed = view_shown.live().and_then(|key| view_shown.state_of(key)).map(str::to_owned);
        let trace = own.layers().iter().find(|trace| trace.machine == machine).expect("locomotion plays");
        let ringed = ringed.expect("a state is ringed");
        assert_eq!(sapphire_core::Name::intern(&ringed), trace.state, "the ring is the fixed step's state");
        if states.last() != Some(&ringed) {
            states.push(ringed);
        }
        if states.len() >= 3 {
            break;
        }
    }
    assert!(states.len() >= 3, "two changes of state in the run: {states:?}");
    eprintln!("the states ringed: {states:?}");

    // Tabbed away while it plays: a draw with no size asked for ends the run, and it draws nothing. Two frames,
    // since the loop's last pass laid the viewport out and only a draw takes the size it asked for (`begin_pass`
    // leaves it), so the first draw after the tab-away still draws on it; the second has none.
    assert!(harness.state_mut().viewport().is_playing(), "playing when tabbed away");
    harness.state_mut().shell_mut().open(Pane::Preview);
    frame(&mut harness, &mut view);
    frame(&mut harness, &mut view);
    assert_eq!(harness.state_mut().viewport().graph_source(), GraphSource::NotDrawn, "a tab away");
    assert!(!harness.state_mut().viewport().is_playing(), "the run ended a tab away");
}

/// With nothing cooked it says so, and a click tries again rather than every frame.
#[test]
#[ignore = "needs a GPU"]
fn no_cook_says_so_in_the_pane() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let nowhere = root().join("target/no-cook-here");
    let options = Options { file: None, content: Some(nowhere), link: None, pipeline: None, game: None };
    let mut editor = Editor::new(options);
    editor.shell_mut().open(Pane::Viewport);
    let mut harness = harness_on(&painter, editor, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    for _ in 0..3 {
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    }
    assert!(view.stage().is_none());
    let note = harness.state_mut().viewport().note().expect("a reason").to_owned();
    assert!(note.contains("cargo xtask content"), "{note}");
    assert!(note.contains("Click to try again"), "{note}");
    assert!(!harness.state_mut().viewport().is_settling(), "and no more frames for it");
}

/// What the stack in a window holds of the GPU, which all goes when its device does.
struct Stack {
    view: StageView,
    painter: Painter,
    gpu: Arc<GpuContext>,
}

impl Stack {
    fn new() -> Result<Self, String> {
        let gpu = device();
        Ok(Self { view: StageView::default(), painter: Painter::new(&gpu, PLAIN), gpu })
    }
}

/// A device lost under the pane: the frame in hand does nothing and doesn't panic, everything on the GPU is made
/// again, and what's being edited is all still there, unsaved, and on the new frame. It's as far as a test
/// can go with no surface to report the loss: `Device::destroy` for the driver, and [`Recovery`] for the window.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_lost_device_takes_the_stage_and_leaves_the_documents() {
    let (size, scale) = ((800.0, 520.0), 1.5);
    let mut recovery = Recovery::new(Stack::new().expect("a stack"));
    let mut harness = {
        let stack = recovery.ready().expect("made");
        editor_harness(&stack.painter, size, scale)
    };
    {
        let Stack { view, painter, gpu } = recovery.ready().expect("made");
        settle(&mut harness, view, gpu, painter);
    }
    // An edit nobody's saved.
    let entry = EntryRef { mv: 0, track: Track::Hitboxes, index: 0 };
    harness
        .state_mut()
        .moves_document_mut()
        .expect("open")
        .together("an edit", |text| set_window(text, entry, 7, 12))
        .expect("an edit");
    harness.step();
    let edited = harness.state().current().expect("open").text().to_owned();
    assert!(harness.state().is_dirty());

    let stack = recovery.ready().expect("made");
    stack.gpu.device().destroy();
    let _ = stack.gpu.device().poll(wgpu::PollType::wait_indefinitely());
    assert!(stack.gpu.is_lost());
    // The frame in hand, which a window's only told of by its next acquire.
    harness.step();
    let Stack { view, painter, gpu } = stack;
    view.draw(gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());

    recovery.lost(0.0);
    harness.state_mut().viewport().forget_gpu();
    assert!(recovery.ready().is_none());
    assert!(harness.state_mut().viewport().note().is_some(), "the pane says why");
    let text_now = |editor: &Editor| editor.current().expect("open").text().to_owned();
    assert_eq!(text_now(harness.state()), edited, "still there");
    assert!(harness.state().is_dirty(), "and still unsaved");

    // A new context and a new egui, as the window makes on its next try.
    let stack = recovery.device(10.0, Stack::new).expect("another");
    let Stack { view, painter, gpu } = stack;
    let editor = std::mem::replace(harness.state_mut(), Editor::new(Options::default()));
    let mut harness = harness_on(painter, editor, size, scale);
    settle(&mut harness, view, gpu, painter);
    assert_eq!(view.frames(), u64::from(SETTLING_FRAMES));
    assert_eq!(harness.state_mut().viewport().note(), None);
    assert_eq!(text_now(harness.state()), edited);
    assert!(harness.state().is_dirty());

    let shell = painter.paint(gpu, &harness);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, scale);
    let drawn = read_texture(gpu, view.frame().expect("drawn"));
    assert_eq!(differences(&drawn, &shell, rect, scale, 0).1, 0, "the pane is its frame");
    let mut stage = capture_stage(gpu, &mut harness);
    let frame = capture(&mut stage, &[pixels], |_, _| ());
    let (most, count, all) = differences(&frame, &shell, rect, scale, 0);
    println!("after the loss: {count} of {all} pixels differ, by at most {most}");
    assert_runs_agree(most, count, "after the loss");
    let builds = stage.renderer.stats().pipelines;
    assert_eq!(builds.first_use_builds, 0);
}

/// What the editor's frame costs with the viewport on the arena: a pass of egui, the stage's frame and egui's paint.
#[test]
#[ignore = "needs a GPU and a cook, and prints costs"]
fn what_the_viewport_costs() {
    let stood = {
        let gpu = device();
        let started = Stopwatch::start();
        let stage = stand(&host(), &gpu).expect("stands");
        let elapsed = started.elapsed();
        let builds = stage.renderer.stats().pipelines;
        println!("a stage on the arena: {elapsed:?}, {builds:?}");
        elapsed
    };
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1500.0, 960.0), 2.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    println!("the pane: {:?} pixels (a stage took {stood:?})", on_pixels(rect, 2.0).1);
    // `editor.stand_ms`, as the viewport takes it (spec 3.10's row): its stands, in microseconds.
    println!("{}: {:?}", sapphire_editor::timing::STAND_MS, view.stand_times().summary());

    let frames = 300;
    let time = |harness: &mut Harness<'_, Editor>, turn: bool, painter: &Painter, view: &mut StageView| {
        let mut all = Vec::with_capacity(frames);
        let from = rect.center();
        if turn {
            harness.drag_at(from);
            harness.step();
            harness.hover_at(from + egui::vec2(30.0, 0.0));
            harness.step();
        }
        for at in 0..frames {
            if turn {
                harness.hover_at(from + egui::vec2(if at % 2 == 0 { 34.0 } else { 30.0 }, 0.0));
            }
            let started = Stopwatch::start();
            harness.step();
            view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
            drop(painter.paint_only(harness));
            // All of it, the GPU's share too, as a window's next frame would wait for.
            gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("polls");
            all.push(started.elapsed());
        }
        all.sort();
        (all[all.len() / 2], all[all.len() * 99 / 100], all[all.len() - 1])
    };
    let idle = time(&mut harness, false, &painter, &mut view);
    println!("nothing changing, the stage drawing nothing: median, p99, worst {idle:?}");
    let drawing = time(&mut harness, true, &painter, &mut view);
    println!("a view turning, the stage drawing every frame: median, p99, worst {drawing:?}");

    harness.state_mut().play_in_viewport(Some(SCRIPT.to_owned()));
    harness.step();
    let started = Stopwatch::start();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    let hitch = started.elapsed();
    assert!(harness.state_mut().viewport().is_playing());
    let running = time(&mut harness, false, &painter, &mut view);
    println!("Play's frame: {hitch:?}; a run: median, p99, worst {running:?}");
    println!("reached tick {}", simulated(&mut view).tick());
}

/// How far two captures of one scene agree, with no pane in it: what a pane's comparison can't beat. About one pair
/// in 60 differs, by one code in one pixel, in a different place each time. Nothing about the renderer's frame says
/// why: it's left to whoever cares for bytes across runs, and goldens compare by FLIP.
#[test]
#[ignore = "needs a GPU and a cook, and prints how they agree"]
fn how_far_two_captures_agree() {
    let gpu = device();
    let (mut differing, rounds) = (0, 60);
    for _ in 0..rounds {
        let mut one = stand(&host(), &gpu).expect("stands");
        let first = capture(&mut one, &[(725, 335)], |_, _| ());
        let mut two = stand(&host(), &gpu).expect("stands");
        let second = capture(&mut two, &[(725, 335)], |_, _| ());
        let (most, count, _) = differences(&first, &second, egui::Rect::ZERO, 1.0, 0);
        assert_runs_agree(most, count, "two captures");
        differing += usize::from(count > 0);
    }
    println!("{differing} of {rounds} pairs of captures differ");
}

// Play-in-editor (M3 E4, exit test 6).

const SCRIPT: &str = "attempts";

/// Passes and frames, as a window runs them, until the run's simulation has reached `tick`. Returns its checksum and
/// the tick it reached, since a frame can take more than one step.
fn play_to(
    harness: &mut Harness<'_, Editor>,
    view: &mut StageView,
    gpu: &Arc<GpuContext>,
    painter: &Painter,
    tick: u64,
) -> (u64, u64) {
    for _ in 0..tick * 4 + 100 {
        harness.step();
        view.draw(gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        assert_eq!(harness.state_mut().viewport().note(), None);
        let simulation = simulated(view);
        if simulation.tick() >= tick {
            return (simulation.checksum(), simulation.tick());
        }
    }
    panic!("it never reached tick {tick}");
}

fn simulated(view: &mut StageView) -> &Simulation {
    let stage = view.stage().expect("stood");
    stage.show.fight.combat.as_ref().expect("a fight").simulation()
}

/// The fight with no renderer, editor or anything else: what `moves` and the script come to by themselves, set up
/// from the cook's CPU content as the game's is.
fn headless(moves: &LiveMoves, ticks: u64) -> u64 {
    headless_on(&host(), moves, Some(SCRIPT), ticks).simulation().checksum()
}

/// The fight on `host`'s cook played by `script`, or by nobody, after `ticks`.
fn headless_on(host: &Host, moves: &LiveMoves, script: Option<&str>, ticks: u64) -> Combat {
    let mut content = Content::new(host, game_combat::playable::KIND, lookdev::SKY).expect("the cook");
    let option = CombatOption::Fight { script: script.map(str::to_owned), party: false };
    let mut fight = Fight::default();
    fight.documents = FightDocuments::read(host.content()).expect("the cook's documents");
    let mut combat = fight.prepare_stock_fight_on(&option, moves.clone(), &mut content).expect("sets up");
    for _ in 0..ticks {
        combat.step(&mut no_bindings);
    }
    combat
}

/// Asks for a run by the script, and starts it with a frame.
fn play(
    harness: &mut Harness<'_, Editor>,
    view: &mut StageView,
    gpu: &Arc<GpuContext>,
    painter: &Painter,
) -> LiveMoves {
    harness.state_mut().play_in_viewport(Some(SCRIPT.to_owned()));
    let moves = {
        let note = harness.state_mut().viewport().note().map(str::to_owned);
        let asked = harness.state_mut().viewport().asked_for();
        let asked = asked.unwrap_or_else(|| panic!("refused: {note:?}")).snapshot.moves().clone();
        harness.step();
        view.draw(gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        asked
    };
    assert!(harness.state_mut().viewport().is_playing(), "{:?}", harness.state_mut().viewport().note());
    moves
}

fn stop(harness: &mut Harness<'_, Editor>, view: &mut StageView, gpu: &Arc<GpuContext>, painter: &Painter) {
    harness.state_mut().viewport().stop_playing();
    settle(harness, view, gpu, painter);
    assert!(!harness.state_mut().viewport().is_playing());
    assert!(view.snapshot().is_none());
}

/// All of a document that could change, and the file behind it.
fn documents_as_they_are(editor: &Editor) -> (String, bool, Option<String>, Option<String>, Vec<u8>) {
    let current = editor.current().expect("open");
    (
        current.text().to_owned(),
        current.is_dirty(),
        current.undo_label().map(str::to_owned),
        current.redo_label().map(str::to_owned),
        std::fs::read(player_path()).expect("the file"),
    )
}

/// The runtime borrows nothing, so no borrow of a document can be in it. A shared handle would pass this: what keeps
/// one out is that the runtime's crates don't have `sapphire_document` in their dependency graph.
#[test]
fn a_stage_holds_no_borrow_of_anything() {
    fn owns_all_it_holds<T: 'static>() {}
    owns_all_it_holds::<Stage<ViewShow>>();
    owns_all_it_holds::<StageView>();
}

/// A snapshot is copies, with no GPU in it: an edit after it doesn't reach it, and it changes nothing itself. Its
/// moves name no clip, so they compile with no cook, as the test job has none.
#[test]
fn a_snapshot_is_copies() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("snapshot_copies");
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("slice.moves.ron");
    std::fs::write(&path, SLICE).expect("written");
    let mut editor =
        Editor::new(Options { file: Some(path), content: None, link: None, pipeline: None, game: None });
    let before = documents_as_they_are(&editor);
    editor.play_in_viewport(None);
    assert_eq!(documents_as_they_are(&editor), before, "taking it touched nothing");

    let entry = EntryRef { mv: 0, track: Track::Hitboxes, index: 0 };
    let document = editor.moves_document_mut().expect("open");
    document.together("an edit", |text| set_window(text, entry, 7, 12)).expect("an edit");
    let edited = editor.current().expect("open").text().to_owned();
    assert_ne!(edited, before.0);
    let request = editor.viewport().asked_for().expect("asked");
    assert_eq!(request.snapshot.text_of("slice.moves.ron"), Some(before.0.as_str()), "it stayed");
    assert!(request.snapshot.moves().latest("slice.moves.ron").is_some());
}

#[test]
fn stop_cancels_only_earlier_viewport_requests_between_draws() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("queued_play");
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("slice.moves.ron");
    std::fs::write(&path, SLICE).expect("written");
    let mut editor =
        Editor::new(Options { file: Some(path), content: None, link: None, pipeline: None, game: None });
    editor.run(Command::PlayInViewport(None)).expect("first");
    editor.run(Command::StopViewport).expect("stop");
    assert!(editor.viewport().asked_for().is_none());
    editor.run(Command::PlayInViewport(Some("attempts".to_owned()))).expect("second");
    let request = editor.viewport().asked_for().expect("a new request");
    assert_eq!(request.script.as_deref(), Some("attempts"));
}

/// A cook's folder of `documents/` alone, as a cook ships a game's: its manifest naming `targeting`, if it's given.
fn a_games_documents(name: &str, targeting: Option<&str>) -> PathBuf {
    let cook = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name).join("cook");
    let _ = std::fs::remove_dir_all(&cook);
    std::fs::create_dir_all(cook.join("documents/tuning")).expect("a cook");
    if let Some(text) = targeting {
        std::fs::write(cook.join("documents/tuning/my_targeting.ron"), text).expect("written");
        let manifest = "(type: \"sapphire::assets::GameDocuments\", version: 1, \
                        data: (targeting: Some(\"tuning/my_targeting.ron\")))";
        std::fs::write(cook.join("documents/game.documents.ron"), manifest).expect("written");
    }
    cook
}

/// Play starts where the game's fight does: on the targeting weights its cook ships, not Sapphire's, with the moves
/// open here over them. The run's simulation holds the game's weights.
#[test]
fn a_run_starts_on_the_games_own_numbers() {
    let own = TARGETING.replacen("range: 12.0", "range: 20.0", 1).replacen(
        "keep_range: 16.0",
        "keep_range: 24.0",
        1,
    );
    let cook = a_games_documents("play_game_documents", Some(&own));
    let path = cook.parent().expect("its folder").join("slice.moves.ron");
    std::fs::write(&path, SLICE).expect("written");
    let mut editor = Editor::new(Options {
        file: Some(path),
        content: Some(cook),
        link: None,
        pipeline: None,
        game: None,
    });
    editor.play_in_viewport(None);
    let note = editor.viewport().note().map(str::to_owned);
    let request = editor.viewport().asked_for().unwrap_or_else(|| panic!("refused: {note:?}"));
    let own = TargetingTuning::from_ron(&own).expect("reads");
    assert_ne!(own, TargetingTuning::shipped(), "the game's own weights");
    assert_eq!(request.snapshot.fight().targeting, own);
    let duel = find_scenario(&SCENARIOS, "duel").expect("listed");
    let (simulation, _) = request.snapshot.moves().start(duel, SimConfig::default()).expect("starts");
    assert_eq!(simulation.targeting(), own, "the run's simulation holds them");
    assert!(
        request.snapshot.moves().latest("slice.moves.ron").is_some(),
        "with the moves open here over them"
    );
}

/// A cook from before a game's documents shipped can't say what its fight starts on, so Play says so, as the game
/// would, rather than playing Sapphire's numbers as if they were the game's.
#[test]
fn a_cook_with_no_manifest_refuses_a_run() {
    let cook = a_games_documents("play_no_manifest", None);
    let path = cook.parent().expect("its folder").join("slice.moves.ron");
    std::fs::write(&path, SLICE).expect("written");
    let mut editor = Editor::new(Options {
        file: Some(path),
        content: Some(cook),
        link: None,
        pipeline: None,
        game: None,
    });
    let script = Script::new(vec![Command::PlayInViewport(None), Command::Close]);
    let error = editor.run_script(&script).expect_err("no manifest");
    assert_eq!(error.index, 1);
    assert!(editor.current().is_some(), "never ran Close");
    assert!(editor.viewport().asked_for().is_none());
    let note = editor.viewport().note().expect("why").to_owned();
    assert_eq!(error.why, note);
    assert!(note.contains("cook again"), "{note}");
}

/// What doesn't compile can't be played, and the pane says which and why.
#[test]
fn moves_that_do_not_compile_refuse_a_run() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("play_refused");
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("broken.moves.ron");
    std::fs::write(&path, "(version: 1, moves: not this)").expect("written");
    let mut editor =
        Editor::new(Options { file: Some(path), content: None, link: None, pipeline: None, game: None });
    let error = editor.run(Command::PlayInViewport(None)).expect_err("bad moves");
    assert!(editor.viewport().asked_for().is_none());
    let note = editor.viewport().note().expect("why").to_owned();
    assert_eq!(error, note);
    assert!(note.contains("broken.moves.ron"), "{note}");
}

/// Exit test 6: a run reads a snapshot and leaves the documents alone. With nothing edited, 600 ticks of a fight
/// change no byte of a document, of its history or of its file, and it's the run a headless fight has.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_run_leaves_the_documents_alone() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let before = documents_as_they_are(harness.state());

    let moves = play(&mut harness, &mut view, &gpu, &painter);
    let (checksum, tick) = play_to(&mut harness, &mut view, &gpu, &painter, 600);
    println!("a run reached tick {tick}, checksum {checksum:016x}");
    assert_eq!(checksum, headless(&moves, tick), "what a fight with no editor reaches");
    assert_eq!(documents_as_they_are(harness.state()), before, "during the run");

    stop(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(documents_as_they_are(harness.state()), before, "after it");
    assert!(!harness.state().is_dirty());
}

/// The same in few frames with one stage, for where a frame costs a second or more: CI's lavapipe lane.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_short_run_leaves_the_documents_alone() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (800.0, 520.0), 1.0);
    let mut view = StageView::default();
    harness.step();
    let before = documents_as_they_are(harness.state());

    let moves = play(&mut harness, &mut view, &gpu, &painter);
    let (checksum, tick) = play_to(&mut harness, &mut view, &gpu, &painter, 40);
    assert_eq!(checksum, headless(&moves, tick), "what a fight with no editor reaches");
    let stage = view.stage().expect("stood");
    assert_eq!(stage.renderer.stats().pipelines.first_use_builds, 0, "{}", stage.renderer.first_use_report());
    assert_eq!(documents_as_they_are(harness.state()), before, "during the run");

    harness.state_mut().shell_mut().close(Pane::Viewport);
    harness.step();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    assert!(!harness.state_mut().viewport().is_playing());
    assert!(view.stage().is_none());
    assert_eq!(documents_as_they_are(harness.state()), before, "after it");
}

/// A run plays what stood when it started. An edit during it reaches only the next, which starts fresh, and undo
/// takes the document back to its bytes with runs in between.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_run_plays_its_snapshot_and_the_next_plays_the_edit() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let original = harness.state().current().expect("open").text().to_owned();
    // The script presses every 30 ticks, so whether the string's next hit is open at 30 sends the fight elsewhere,
    // where a hit's window can't with nobody in reach of it.
    let next_hit = EntryRef { mv: 0, track: Track::Cancels, index: 1 };
    let edit = |harness: &mut Harness<'_, Editor>, to: u32| {
        let document = harness.state_mut().moves_document_mut().expect("open");
        set_window(document, next_hit, 14, to).expect("an edit");
        harness.step();
    };

    edit(&mut harness, 31);
    let first = play(&mut harness, &mut view, &gpu, &painter);
    let (.., early) = play_to(&mut harness, &mut view, &gpu, &painter, 120);
    edit(&mut harness, 29);
    let edited = harness.state().current().expect("open").text().to_owned();
    assert_eq!(
        view.snapshot().expect("a run").text_of("player.moves.ron").map(|text| text != edited),
        Some(true)
    );
    let (checksum, tick) = play_to(&mut harness, &mut view, &gpu, &painter, 600);
    println!("from tick {early}, an edit in the run: at {tick}, {checksum:016x}");
    assert_eq!(checksum, headless(&first, tick), "the snapshot's");
    stop(&mut harness, &mut view, &gpu, &painter);

    let second = play(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(simulated(&mut view).tick(), 0, "it starts fresh");
    let (again, tick) = play_to(&mut harness, &mut view, &gpu, &painter, 600);
    assert_eq!(again, headless(&second, tick), "the edit's");
    println!("the next run: at {tick}, {again:016x}");
    assert_ne!(checksum, again, "the edit shows");
    stop(&mut harness, &mut view, &gpu, &painter);

    // A run's cost nothing of history.
    harness.state_mut().undo();
    harness.state_mut().undo();
    harness.step();
    assert_eq!(harness.state().current().expect("open").text(), original, "the same bytes");
    assert!(!harness.state().is_dirty());
}

/// Two runs from one snapshot are one run, whatever came before them, since nothing's carried from it. And a stage
/// after a run shows what it showed before.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_run_starts_from_nothing_of_the_last() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);

    let moves = play(&mut harness, &mut view, &gpu, &painter);
    let tick = 300;
    let (one, reached) = play_to(&mut harness, &mut view, &gpu, &painter, tick);
    stop(&mut harness, &mut view, &gpu, &painter);
    let shell = painter.paint(&gpu, &harness);
    let rect_after = harness.state_mut().viewport().rect().expect("shown");
    assert_eq!(rect_after, rect);
    let mut stage = capture_stage(&gpu, &mut harness);
    let frame = capture(&mut stage, &[pixels], |_, _| ());
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!("back at rest: {count} of {all} pixels differ, by at most {most}");
    assert_runs_agree(most, count, "back at rest");
    drop(stage);

    let _ = play(&mut harness, &mut view, &gpu, &painter);
    let (two, reached_again) = play_to(&mut harness, &mut view, &gpu, &painter, tick);
    assert_eq!(one, headless(&moves, reached));
    assert_eq!(two, headless(&moves, reached_again));
    stop(&mut harness, &mut view, &gpu, &painter);
}

/// A run that can't start says why for as long as nothing else has something to say: the stage that stands in its
/// place, in the same frame, leaves it.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_run_refused_says_why_over_the_stage_that_stands_next() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (900.0, 600.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    harness.state_mut().play_in_viewport(Some("no such script".to_owned()));
    settle(&mut harness, &mut view, &gpu, &painter);
    assert!(!harness.state_mut().viewport().is_playing());
    let note = harness.state_mut().viewport().note().map(str::to_owned);
    assert!(note.as_deref().is_some_and(|note| note.starts_with("Can't play: ")), "{note:?}");
    assert!(view.stage().is_some(), "the document's stage stood again");
    let _ = play(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "a run that starts clears it");
}

/// What a fight plays builds nothing a load didn't: its hits and effects, over a long run.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_run_builds_no_pipeline() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    harness.state_mut().play_in_viewport(Some("fight-back".to_owned()));
    harness.step();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    play_to(&mut harness, &mut view, &gpu, &painter, 1200);
    let stage = view.stage().expect("stood");
    let (values, _) = stage.show.fight.show.hud_values().expect("the fight says how it's going");
    let enemy = values.enemy.expect("an enemy stands there");
    assert!(values.player.hp < 1.0 || enemy.hp < 1.0, "someone's been hit");
    let report = stage.renderer.first_use_report();
    let builds = stage.renderer.stats().pipelines;
    println!("after 1200 ticks of a run: {builds:?}");
    assert_eq!(builds.first_use_builds, 0, "{report}");
    stage.check_gpu().expect("no errors");
}

/// The keys reach the fight through the game's own bindings, and the editor's shortcuts wait.
#[test]
#[ignore = "needs a GPU and a cook"]
fn the_keys_play_a_run() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    harness.state_mut().play_in_viewport(None);
    harness.step();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    assert!(harness.state_mut().viewport().is_playing());
    let player = ActorId::from_raw(1).expect("not zero");

    let mut nanos = 1_000_000_u64;
    let mut frame = |harness: &mut Harness<'_, Editor>, view: &mut StageView, down: Option<bool>| {
        nanos += 16_666_667;
        let timestamp = Timestamp::from_nanos(nanos);
        if let Some(down) = down {
            view.handle_event(&Event::Key(KeyEvent {
                timestamp,
                window: WindowId::from_raw(1),
                scancode: Scancode::J,
                keycode: Keycode(0),
                modifiers: Modifiers::default(),
                down,
                repeat: false,
            }));
        }
        view.read_input(timestamp);
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    };
    for _ in 0..10 {
        frame(&mut harness, &mut view, None);
    }
    let simulation = simulated(&mut view);
    assert!(simulation.actor(player).expect("there").moves.current.is_none(), "nobody's pressed anything");

    frame(&mut harness, &mut view, Some(true));
    frame(&mut harness, &mut view, Some(false));
    for _ in 0..6 {
        frame(&mut harness, &mut view, None);
    }
    let simulation = simulated(&mut view);
    assert!(simulation.actor(player).expect("there").moves.current.is_some(), "a press starts a move");

    // The timeline's Space is the fight's now: it doesn't start the timeline's playback.
    harness.key_press(egui::Key::Space);
    harness.step();
    assert!(!harness.state().is_playing());
}

/// The buttons start and stop a run, and the keys a fight takes don't press them.
#[test]
#[ignore = "needs a GPU and a cook"]
fn the_buttons_start_and_stop_a_run() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let frame = |harness: &mut Harness<'_, Editor>, view: &mut StageView| {
        harness.run_steps(2);
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    };

    harness.get_by_label("Play in viewport").click();
    frame(&mut harness, &mut view);
    frame(&mut harness, &mut view);
    assert!(harness.state_mut().viewport().is_playing(), "{:?}", harness.state_mut().viewport().note());

    for key in [egui::Key::Space, egui::Key::Enter] {
        harness.key_press(key);
        frame(&mut harness, &mut view);
        assert!(harness.state_mut().viewport().is_playing(), "{key:?} is the fight's");
    }

    harness.get_by_label("Stop playing").click();
    frame(&mut harness, &mut view);
    frame(&mut harness, &mut view);
    assert!(!harness.state_mut().viewport().is_playing());
    settle(&mut harness, &mut view, &gpu, &painter);
    assert!(view.stage().is_some(), "the viewport stands again");
}

/// Nobody can see or stop a run behind another tab, and it would hold the keys, so a tab away ends it: the keys
/// are the editor's again and what comes back is the viewport at rest.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_tab_away_ends_a_run() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let before = documents_as_they_are(harness.state());
    let _ = play(&mut harness, &mut view, &gpu, &painter);
    play_to(&mut harness, &mut view, &gpu, &painter, 30);

    harness.key_press(egui::Key::Space);
    harness.step();
    assert!(!harness.state().is_playing(), "the fight's");
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());

    harness.state_mut().shell_mut().open(Pane::Preview);
    harness.step();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    assert!(!harness.state_mut().viewport().is_playing());
    assert!(view.snapshot().is_none());
    assert_eq!(documents_as_they_are(harness.state()), before);

    harness.key_press(egui::Key::Space);
    harness.step();
    assert!(harness.state().is_playing(), "the editor's again");
    harness.key_press(egui::Key::Space);
    harness.step();

    harness.state_mut().shell_mut().open(Pane::Viewport);
    settle(&mut harness, &mut view, &gpu, &painter);
    assert!(view.stage().expect("stood").show.controls.is_none(), "at rest");
}

/// A device lost in a run ends it, and the documents go on.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_lost_device_ends_a_run() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = editor_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let before = documents_as_they_are(harness.state());
    let _ = play(&mut harness, &mut view, &gpu, &painter);
    play_to(&mut harness, &mut view, &gpu, &painter, 60);
    gpu.device().destroy();
    let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
    harness.step();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    harness.state_mut().viewport().forget_gpu();
    drop(view);
    assert!(!harness.state_mut().viewport().is_playing());
    assert_eq!(documents_as_they_are(harness.state()), before);
}

// The zone panel and the gizmo (M3 E5).

/// The editor's cook: the desktop one, and each zone's shapes.
fn editor_cook() -> PathBuf {
    root().join("target/content/editor")
}

/// The proving ground in a folder of its own, with its sidecar, so nothing a test does reaches the repository's. It's
/// outside the repository, whose roots would otherwise hold two files of one ID.
fn proving_ground(name: &str) -> PathBuf {
    let from = root().join("content/zones/proving_ground");
    let dir = std::env::temp_dir().join(format!("sapphire_editor_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    for file in ["proving_ground.zone.ron", "proving_ground.zone.ron.meta"] {
        std::fs::copy(from.join(file), dir.join(file)).expect("copied");
    }
    dir.join("proving_ground.zone.ron")
}

/// An editor on a copy of the proving ground, with the viewport's tab in front.
fn zone_harness(
    painter: &Painter,
    name: &str,
    size: (f32, f32),
    scale: f32,
) -> (Harness<'static, Editor>, PathBuf) {
    let path = proving_ground(name);
    let options = Options {
        file: Some(path.clone()),
        content: Some(editor_cook()),
        link: None,
        pipeline: None,
        game: None,
    };
    let mut editor = Editor::new(options);
    editor.shell_mut().open(Pane::Viewport);
    (harness_on(painter, editor, size, scale), path)
}

/// The cart the tests move, turned 30 degrees, and where the file has it.
const CART: usize = 2;
const CART_ID: &str = "placement-2";
const CART_AT: &str = "at: (9.0, 0.0, 10.0)";

/// Where on the screen the gizmo's arrow along `axis` is, `along` metres past where the selection stands: a point
/// of the pane, in points.
fn on_arrow(
    harness: &mut Harness<'_, Editor>,
    origin: sapphire_math::Vec3,
    axis: Axis,
    along: f32,
) -> egui::Pos2 {
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let camera = *harness.state_mut().viewport().camera().expect("a frame's camera");
    let gizmo = Gizmo::at(origin, &camera);
    let point = origin + axis.direction() * (gizmo.length * 0.6 + along);
    camera.to_screen(point, rect).expect("in front")
}

/// A drag of the gizmo's arrow along `axis` from the selection at `origin`, moved `metres` along it, as a person's
/// hand does it: a press, ten moves, a release. No frame's drawn while the hand moves.
fn drag_arrow(harness: &mut Harness<'_, Editor>, origin: sapphire_math::Vec3, axis: Axis, metres: f32) {
    let from = on_arrow(harness, origin, axis, 0.0);
    let to = on_arrow(harness, origin, axis, metres);
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    for step in 1..=10 {
        harness.hover_at(from.lerp(to, step as f32 / 10.0));
        harness.step();
    }
    harness.drop_at(to);
    harness.step();
}

/// A stage of its own laying out the zone the editor shows, the one cooked to pack `zone` (its file's stem), through
/// the layouts in `rounds` in turn, each drawn as many frames as a change settles for: what a capture of the
/// viewport's frames draws.
fn capture_zone(
    gpu: &Arc<GpuContext>,
    cook: &Path,
    zone: &str,
    size: (u32, u32),
    outside: Option<OutsideView>,
    rounds: &[ZoneRound],
) -> (Stage<ViewShow>, Image) {
    let mut stage = stand_zone_stage(&Host::with_content_at(cook), gpu).expect("stands");
    stage.show.outside = outside;
    capture_zone_rounds(stage, zone, size, rounds, false)
}

/// [`capture_zone`] on a stage of `cook`'s, its last round laid out anew, as the viewport lays a zone out again after a
/// cook lands: a layout anew is a cut (M6 W14c), so the last round's frames keep nothing of the rounds before.
fn capture_zone_after_cook(
    gpu: &Arc<GpuContext>,
    cook: &Path,
    zone: &str,
    size: (u32, u32),
    outside: Option<OutsideView>,
    rounds: &[ZoneRound],
) -> (Stage<ViewShow>, Image) {
    let mut stage = stand_zone_stage(&Host::with_content_at(cook), gpu).expect("stands");
    stage.show.outside = outside;
    capture_zone_rounds(stage, zone, size, rounds, true)
}

/// Draws `rounds` of `zone` on `stage` in turn, the last laid out anew if `anew`, and reads the last back.
fn capture_zone_rounds(
    mut stage: Stage<ViewShow>,
    zone: &str,
    size: (u32, u32),
    rounds: &[ZoneRound],
    anew: bool,
) -> (Stage<ViewShow>, Image) {
    let pack = sapphire_zone::pack_name(zone);
    let last = rounds.len() - 1;
    let frame = capture(&mut stage, &vec![size; rounds.len()], |stage, round| {
        let (laid, gizmo, marks) = &rounds[round];
        let Stage { scene, content, renderer, gpu, show, .. } = stage;
        if anew && round == last {
            scene.close_layout();
        }
        let layout = scene.lay_out_whole_zone(content, &pack, laid, renderer, gpu).expect("laid out");
        assert!(layout.missing.is_empty(), "{layout:?}");
        show.gizmo = gizmo.clone();
        show.marks.clone_from(marks);
    });
    (stage, frame)
}

/// What a viewport shows of a zone: what it's laid out, the gizmo and the objects' marks (M6 T9a).
type ZoneRound = (Vec<sapphire_stage::scene::LaidOut>, Option<Gizmo>, Option<ZoneMarks>);

/// What the viewport has laid out, the gizmo it draws and the marks, from the editor's documents as they are.
fn zone_as_shown(harness: &mut Harness<'_, Editor>) -> ZoneRound {
    let frame = harness.state_mut().viewport_frame();
    let zone = frame.zone.expect("a zone shown");
    (zone.laid_out(), zone.gizmo, zone.marks)
}

/// A drag of the gizmo moves the selected placement in the zone document by exactly the bytes of that one number,
/// as one step of undo, which takes it back to the file's bytes. The viewport shows it where a capture of the same
/// layouts does, and nothing's built: opening the zone built what its pack draws through, and a drag moves an
/// instance.
#[test]
#[ignore = "needs a GPU and an editor's cook"]
fn a_drag_of_the_gizmo_moves_one_number() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (mut harness, path) = zone_harness(&painter, "gizmo_drag", (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "every placement's shape is in the cook");
    let opened = zone_as_shown(&mut harness);
    let after_open = view.stage().expect("stood").renderer.stats().pipelines;
    println!("after opening the zone: {after_open:?}");
    assert_eq!(
        after_open.first_use_builds,
        0,
        "{}",
        view.stage().expect("stood").renderer.first_use_report()
    );
    let outside = view.stage().expect("stood").show.outside;
    assert!(outside.is_some(), "a zone's view is from outside");

    harness.state_mut().select_placement(Some(CART_ID));
    settle(&mut harness, &mut view, &gpu, &painter);
    let selected = zone_as_shown(&mut harness);
    assert!(selected.1.is_some(), "the gizmo's on the cart");
    let before = painter.paint(&gpu, &harness);

    let file = std::fs::read_to_string(&path).expect("the file");
    let cart = sapphire_math::Vec3::new(9.0, 0.0, 10.0);
    drag_arrow(&mut harness, cart, Axis::X, 1.0);
    let text = harness.state().current().expect("open").text().to_owned();
    assert_eq!(text, file.replacen(CART_AT, "at: (10.0, 0.0, 10.0)", 1), "one number's bytes");
    let current = harness.state().current().expect("open");
    assert!(!current.in_gesture(), "the release ended it");
    assert_eq!(current.undo_label(), Some("move a placement"));

    settle(&mut harness, &mut view, &gpu, &painter);
    let moved = zone_as_shown(&mut harness);
    assert_ne!(moved.0[CART], selected.0[CART], "the cart's moved");
    assert_eq!(
        moved.0.iter().zip(&selected.0).filter(|(now, was)| now != was).count(),
        1,
        "and only the cart"
    );
    let pipelines = view.stage().expect("stood").renderer.stats().pipelines;
    assert_eq!(pipelines, after_open, "a drag built nothing");

    let shell = painter.paint(&gpu, &harness);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let drawn = read_texture(&gpu, view.frame().expect("drawn"));
    assert_eq!(differences(&drawn, &shell, rect, 1.0, 0).1, 0, "the pane is its frame");
    let (_, moved_from, _) = differences(&before, &shell, egui::Rect::ZERO, 1.0, 0);
    assert!(moved_from > 500, "the move shows: {moved_from} pixels differ");
    let (capture_stage, frame) =
        capture_zone(&gpu, &editor_cook(), "proving_ground", pixels, outside, &[opened, selected, moved]);
    is_a_picture(&frame, "zone_moved");
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!("after a drag: {count} of {all} pixels differ from a capture, by at most {most}");
    assert_runs_agree(most, count, "after a drag");
    assert_eq!(capture_stage.renderer.stats().pipelines.first_use_builds, 0);

    harness.state_mut().undo();
    harness.step();
    let current = harness.state().current().expect("open");
    assert_eq!(current.text().as_bytes(), file.as_bytes(), "undo is the file's bytes");
    assert!(!current.is_dirty());
}

/// The water garden in a folder of its own, with its sidecar, as [`proving_ground`] is: its pond and its brook, each
/// with its own water material, in the editor's cook.
fn water_garden(name: &str) -> PathBuf {
    let from = root().join("content/zones/water_garden");
    let dir = std::env::temp_dir().join(format!("sapphire_editor_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    for file in ["water_garden.zone.ron", "water_garden.zone.ron.meta"] {
        std::fs::copy(from.join(file), dir.join(file)).expect("copied");
    }
    dir.join("water_garden.zone.ron")
}

/// Sets the renderer's debug view back to off when dropped, an assertion's unwinding too: the cvar is the process's,
/// and every stage in it reads the view each frame.
struct ViewOff;

impl Drop for ViewOff {
    fn drop(&mut self) {
        // Off is always a view; a panic here, while unwinding, would abort the run.
        let _ = DEBUG_VIEW.set(DebugView::Off);
    }
}

/// How many pixels of `one` differ from `other` above the bottom 48 rows, where the views' legends sit.
fn apart_above_legend(one: &Image, other: &Image) -> usize {
    let height = one.pixels.len() as u32 / 4 / one.width;
    (0..height.saturating_sub(48))
        .flat_map(|y| (0..one.width).map(move |x| (x, y)))
        .filter(|&(x, y)| one.at(x, y)[..3] != other.at(x, y)[..3])
        .count()
}

/// What the pane draws over the zone beside its marks (the rivers' marks among it).
fn overlay_shown(harness: &mut Harness<'_, Editor>) -> ZoneOverlay {
    harness.state_mut().viewport_frame().zone.expect("a zone shown").overlay
}

/// A capture of the water garden as the pane shows it, `shown` with `overlay` over it, through the debug views in
/// `views` in turn, each drawn as many frames as a change settles for: the pane's own history of views, which
/// temporal AA carries. With `water`, laid out as the viewport lays a zone out, its water on the stage; without, as
/// a layout of its placements alone.
fn capture_water(
    gpu: &Arc<GpuContext>,
    size: (u32, u32),
    outside: Option<OutsideView>,
    (shown, overlay): (&ZoneRound, &ZoneOverlay),
    views: &[DebugView],
    water: bool,
) -> Image {
    let mut stage = stand_zone_stage(&Host::with_content_at(&editor_cook()), gpu).expect("stands");
    stage.show.outside = outside;
    let pack = sapphire_zone::pack_name("water_garden");
    capture(&mut stage, &vec![size; views.len()], |stage, round| {
        DEBUG_VIEW.set(views[round]).expect("a view");
        let (laid, gizmo, marks) = shown;
        let Stage { scene, content, renderer, gpu, show, .. } = stage;
        let layout = if water {
            scene.lay_out_whole_zone(content, &pack, laid, renderer, gpu)
        } else {
            scene.lay_out_zone(content, &pack, laid, renderer, gpu)
        };
        assert!(layout.expect("laid out").missing.is_empty());
        show.gizmo = gizmo.clone();
        show.marks.clone_from(marks);
        show.overlay = overlay.clone();
    })
}

/// The water views on the pane (M6 H7): the viewport stands the water garden's pond and brook as a zone's load does
/// (`Scene::lay_out_whole_zone`), and each of `water-depth`, `water-shore` and `water-flow`, set as a script
/// sets it, draws on them: over 20,000 pixels above its legend differ from the same view of the garden laid out
/// without its water. The pane is 0 pixels from a capture of the same layout through the same views, its rivers'
/// marks on too. A zone laid out next that mounts nothing (one never cooked) leaves none of the garden's water.
#[test]
#[ignore = "needs a GPU and an editor's cook"]
fn the_water_views_on_the_pane_draw_what_a_capture_does() {
    let _off = ViewOff;
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let options = Options {
        file: Some(water_garden("water_views")),
        content: Some(editor_cook()),
        link: None,
        pipeline: None,
        game: None,
    };
    let mut editor = Editor::new(options);
    editor.shell_mut().open(Pane::Viewport);
    let mut harness = harness_on(&painter, editor, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "every placement's shape is in the cook");
    let water = view.stage().expect("stood").renderer.stats().water;
    assert_eq!(water.shown, 2, "the pond and the brook are on the stage: {water:?}");
    let outside = view.stage().expect("stood").show.outside;
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);

    let mut views = vec![DebugView::Off];
    for (name, debug_view) in [
        ("water-depth", DebugView::WaterDepth),
        ("water-shore", DebugView::WaterShore),
        ("water-flow", DebugView::WaterFlow),
    ] {
        harness.state_mut().run(Command::WaterView(name.to_owned())).expect("a water view");
        settle(&mut harness, &mut view, &gpu, &painter);
        let drawn = read_texture(&gpu, view.frame().expect("drawn"));
        let shell = painter.paint(&gpu, &harness);
        assert_eq!(differences(&drawn, &shell, rect, 1.0, 0).1, 0, "{name}: the pane is its frame");
        views.push(debug_view);
        let (shown, overlay) = (zone_as_shown(&mut harness), overlay_shown(&mut harness));
        let dry = capture_water(&gpu, pixels, outside, (&shown, &overlay), &views, false);
        let on_water = apart_above_legend(&dry, &drawn);
        assert!(
            on_water > 20_000,
            "{name} draws on the water: {on_water} pixels differ from the view without it"
        );
        let frame = capture_water(&gpu, pixels, outside, (&shown, &overlay), &views, true);
        is_a_picture(&frame, &format!("zone_{}", name.replace('-', "_")));
        assert_zone_frames_agree(&frame, &shell, rect, name);
        DEBUG_VIEW.set(debug_view).expect("the pane's");
    }

    // The rivers' marks: the brook's cooked stretches, drawn on the stage's frame as the zone's other marks are,
    // and as a capture with the same marks draws them.
    harness.state_mut().run(Command::ShowRivers(true)).expect("on");
    settle(&mut harness, &mut view, &gpu, &painter);
    let marks = harness.state().river_marks().expect("on").unwrap_or_else(|why| panic!("{why}"));
    assert!(marks.rivers.iter().any(|river| !river.stretches.is_empty()), "the brook's stretches are read");
    let (shown, overlay) = (zone_as_shown(&mut harness), overlay_shown(&mut harness));
    assert!(overlay.rivers.is_some(), "the marks are over the zone");
    let shell = painter.paint(&gpu, &harness);
    views.push(DebugView::WaterFlow);
    let frame = capture_water(&gpu, pixels, outside, (&shown, &overlay), &views, true);
    assert_zone_frames_agree(&frame, &shell, rect, "the rivers' marks");
    DEBUG_VIEW.set(DebugView::WaterFlow).expect("the pane's");

    // Another zone on the same stage, one never cooked, so its layout mounts nothing: the garden's water goes with
    // the garden's layout all the same.
    let uncooked = proving_ground("water_left").with_file_name("never_cooked.zone.ron");
    std::fs::rename(proving_ground("water_left"), &uncooked).expect("renamed");
    let meta = uncooked.with_file_name("proving_ground.zone.ron.meta");
    std::fs::rename(meta, uncooked.with_file_name("never_cooked.zone.ron.meta")).expect("renamed");
    harness.state_mut().run(Command::Open(uncooked)).expect("opens");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert!(harness.state_mut().viewport().note().is_some(), "a zone never cooked can't be laid out");
    let stage = view.stage().expect("stood");
    assert!(stage.content.water_bodies().is_empty(), "the garden's bodies are let go");
    let water = stage.renderer.stats().water;
    assert_eq!(water.shown, 0, "no water is on the stage: {water:?}");
}

/// Every object of a zone is marked through the stage's debug draws (M6 T9a): the pane is 0 pixels from a capture
/// with the same marks (a stage of its own, stood as the viewport stands one, laying out the same placements with the
/// same marks, through the same rounds, read back at the pane's size), before a click and after it, which picks the
/// spawner under it; and marking builds no pipeline, the warm-up's count the same as a capture with no marks.
#[test]
#[ignore = "needs a GPU and an editor's cook"]
fn every_object_is_marked_and_a_click_picks_one() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (mut harness, _path) = zone_harness(&painter, "marks", (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "every placement's shape is in the cook");
    let opened = zone_as_shown(&mut harness);
    let marks = opened.2.clone().expect("the zone's marks");
    let kinds: std::collections::BTreeSet<_> =
        marks.objects.objects.iter().map(|object| object.kind).collect();
    println!(
        "{} objects of {} kinds, {} marks",
        marks.objects.objects.len(),
        kinds.len(),
        marks.objects.shapes()
    );
    assert!(marks.selected.is_empty());
    let outside = view.stage().expect("stood").show.outside;

    // A click where the yard's north spawner shows.
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let camera = *harness.state_mut().viewport().camera().expect("a frame's camera");
    let at = camera.to_screen(sapphire_math::Vec3::new(9.0, 0.0, 17.0), rect).expect("in front");
    assert!(rect.contains(at), "{at:?} in {rect:?}");
    harness.hover_at(at);
    harness.step();
    harness.drag_at(at);
    harness.step();
    harness.drop_at(at);
    harness.step();
    let selected: Vec<String> =
        harness.state().selection().iter().map(|object| object.path.to_string()).collect();
    assert_eq!(selected, [r#"spawners["yard_north"]"#]);
    settle(&mut harness, &mut view, &gpu, &painter);
    let picked = zone_as_shown(&mut harness);
    assert_eq!(picked.2.as_ref().expect("marks").selected.len(), 1, "drawn as selected");
    assert!(Arc::ptr_eq(&marks.objects, &picked.2.as_ref().expect("marks").objects), "made once");

    let shell = painter.paint(&gpu, &harness);
    let (_, pixels) = on_pixels(rect, 1.0);
    let (capture_stage, frame) = capture_zone(
        &gpu,
        &editor_cook(),
        "proving_ground",
        pixels,
        outside,
        &[opened.clone(), picked.clone()],
    );
    is_a_picture(&frame, "zone_marked");
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!("marked, a spawner picked: {count} of {all} pixels differ from a capture, by at most {most}");
    assert_eq!((most, count), (0, 0), "the pane is the capture");

    // The same rounds with no marks: the marks built nothing, and show.
    let bare: Vec<ZoneRound> =
        [opened, picked].into_iter().map(|(laid, gizmo, _)| (laid, gizmo, None)).collect();
    let (bare_stage, bare_frame) =
        capture_zone(&gpu, &editor_cook(), "proving_ground", pixels, outside, &bare);
    let (marked, bare) = (capture_stage.renderer.stats().pipelines, bare_stage.renderer.stats().pipelines);
    println!("pipelines marked {marked:?}, bare {bare:?}");
    assert_eq!(marked.first_use_builds, 0);
    assert_eq!(marked, bare, "the warm-up built every pipeline the marks draw with");
    let (_, shown, _) = differences(&bare_frame, &shell, rect, 1.0, 0);
    assert!(shown > 200, "the marks show: {shown} pixels");

    // A Shift-drag across the middle of the view selects what shows inside it, every handle of each.
    let (from, to) = (rect.center() - egui::vec2(150.0, 100.0), rect.center() + egui::vec2(150.0, 100.0));
    let inside = egui::Rect::from_two_pos(from, to);
    let expected: Vec<String> = (marks.objects.objects.iter())
        .filter(|object| {
            // An object with no place (its exit, which has no door) shows nowhere, so no box holds it.
            !object.handles.is_empty()
                && object
                    .handles
                    .iter()
                    .all(|at| camera.to_screen(*at, rect).is_some_and(|shown| inside.contains(shown)))
        })
        .map(|object| object.path.to_string())
        .collect();
    assert!(expected.len() > 1, "{expected:?}");
    harness.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    for step in 1..=10 {
        harness.hover_at(from.lerp(to, step as f32 / 10.0));
        harness.step();
    }
    harness.drop_at(to);
    harness.step();
    harness.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    harness.step();
    let mut selected: Vec<String> =
        harness.state().selection().iter().map(|object| object.path.to_string()).collect();
    selected.sort();
    let mut expected = expected;
    expected.sort();
    assert_eq!(selected, expected, "what the box holds");
}

/// A cook that lands as soon as it's asked for, writing nothing: what a fight's viewport does when one lands.
#[derive(Debug)]
struct LandsAtOnce;

impl Runner for LandsAtOnce {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        Ok(Some(Box::new(LandsAtOnce)))
    }
}

impl Running for LandsAtOnce {
    fn finish(&mut self, _: bool) -> Option<Result<Cooked, CookRefusal>> {
        Some(Ok(Cooked::default()))
    }
}

/// A fight's stage stands again when a cook lands, rather than reading packs again under a simulation that holds
/// the old cook's bodies; it draws again on the new stage.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_fights_viewport_stands_again_when_a_cook_lands() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fight_takes_a_cook");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    // A material's document, which the viewport stands a fight for, saved as it is.
    let path = dir.join("swatch.material.ron");
    let swatch = root().join("content/samples/swatch_bands.material.ron");
    std::fs::copy(&swatch, &path).expect("copied");
    // An ID of its own, so the copy isn't the content's swatch under another path.
    let meta = std::fs::read_to_string(swatch.with_extension("ron.meta")).expect("its sidecar");
    let meta = meta.replace("8b6875d6-81eb-47a7-bded-495a2ca02352", "3f9a6c2e-7d41-4b8e-a5c0-1e2d3c4b5a69");
    std::fs::write(path.with_extension("ron.meta"), meta).expect("its sidecar");
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut editor = Editor::new(Options {
        file: Some(path),
        content: Some(editor_cook()),
        link: None,
        pipeline: None,
        game: None,
    });
    editor.cook_with(Box::new(LandsAtOnce));
    editor.shell_mut().open(Pane::Viewport);
    let mut harness = harness_on(&painter, editor, (900.0, 600.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(view.stands(), 1);
    let frames = view.frames();

    let script = dir.join(format!("save{SCRIPT_SUFFIX}"));
    // A script's commands name their document: a property set makes the material the one `Save` writes.
    let commands = r#"SetProperty(path: "base_color_map", value: "Some(\"5e1f0c2a-6b7d-4f1e-9a3c-2d8e4b6f0a17\")"), Save"#;
    std::fs::write(&script, format!("(version: 1, commands: [{commands}])")).expect("a script");
    harness.state_mut().run_script(&Script::read(&script).expect("reads")).expect("runs");
    harness.state_mut().finish_cooks();
    assert_eq!(
        harness.state().cooks_landed(),
        1,
        "{:?} {:?}",
        harness.state().cook_stats(),
        harness.state().cook_refusal()
    );
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(view.stands(), 2, "the fight stood again on the new cook");
    assert_eq!(harness.state_mut().viewport().note(), None);
    assert!(view.frames() > frames, "and drew");
    drop((harness, view));
    let _ = std::fs::remove_dir_all(dir);
}

/// A cook that lands while the next one holds the packs, or whose lock can't be opened, waits to be taken, and what's
/// edited meanwhile still draws, over the cook the stage has.
#[test]
#[ignore = "needs a GPU and an editor's cook"]
fn edits_draw_while_a_landed_cook_waits_for_its_lock() {
    let dir = std::env::temp_dir().join(format!("sapphire_editor_held_cook_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let packs = dir.join("editor");
    copy_tree(&editor_cook(), &packs);
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut editor = Editor::new(Options {
        file: Some(proving_ground("held_cook")),
        content: Some(packs.clone()),
        link: None,
        pipeline: None,
        game: None,
    });
    editor.cook_with(Box::new(LandsAtOnce));
    editor.shell_mut().open(Pane::Viewport);
    let mut harness = harness_on(&painter, editor, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);

    let lock = packs.with_added_extension("lock");
    let _ = std::fs::remove_file(&lock);
    for (landed, held) in [(1, true), (2, false)] {
        let writer = held.then(|| {
            let writer = std::fs::File::create(&lock).expect("the lock");
            writer.lock().expect("held, as a cook holds it");
            writer
        });
        if !held {
            std::fs::create_dir(&lock).expect("a lock nothing opens");
        }
        let script = dir.join(format!("move_{landed}{SCRIPT_SUFFIX}"));
        let commands =
            format!(r#"SetProperty(path: "placements[{CART}].at", value: "({landed}.0, 0.0, 10.0)"), Save"#);
        std::fs::write(&script, format!("(version: 1, commands: [{commands}])")).expect("a script");
        harness.state_mut().run_script(&Script::read(&script).expect("reads")).expect("runs");
        harness.state_mut().finish_cooks();
        assert_eq!(harness.state().cooks_landed(), landed, "{:?}", harness.state().cook_refusal());

        let frames = view.frames();
        for _ in 0..SETTLING_FRAMES + 2 {
            harness.step();
            view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        }
        assert!(view.frames() > frames, "the cart's move draws, held: {held}");
        let note = harness.state_mut().viewport().note().map(ToOwned::to_owned);
        if held {
            assert_eq!(note, None);
            assert!(harness.state_mut().viewport().is_settling(), "it looks again for the packs");
        } else {
            assert!(note.as_deref().is_some_and(|note| note.starts_with("Cannot lock")), "{note:?}");
        }

        // Once the packs can be read, the cook is taken and the zone laid out again on it.
        drop(writer);
        let gone = if held { std::fs::remove_file(&lock) } else { std::fs::remove_dir(&lock) };
        gone.expect("free");
        let frames = view.frames();
        settle(&mut harness, &mut view, &gpu, &painter);
        assert!(view.frames() > frames, "the cook is taken, held: {held}");
        assert_eq!(harness.state_mut().viewport().note(), None);
        assert_eq!(view.stands(), 1, "on the stage it had");
        let _ = std::fs::remove_file(&lock);
    }
    drop((harness, view));
    let _ = std::fs::remove_dir_all(dir);
}

/// A prefab nothing has cooked: a lantern from the kit, which takes the place of the pillar at (2, 0, 2).
const BEACON: &str = r#"// A prefab no cook has seen until a test's placement names it (M6 T5).
(
    type: "sapphire::pipeline::Assembly",
    version: 1,
    data: (
        kits: {"kenney": "../../../third_party/kenney_fantasy_town_kit/glb"},
        slots: [(name: "iron", tile: (1.0, 1.0))],
        surfaces: [],
        place: [(piece: "kenney/lantern", slot: Some("iron"))],
    ),
)
"#;
const BEACON_ID: &str = "7d3b5c1e-2f4a-4c8b-9e6d-0a1b2c3d4e5f";

/// A copy of `content/` in a folder of the test's own, laid out as a repository is, cooked by this tree's pipeline
/// into an editor's cook of its own through the repository's cache: a tree a test can change and cook. The folder,
/// and the plan its saves cook by.
fn cooked_copy(name: &str) -> (PathBuf, CookPlan) {
    let dir = std::env::temp_dir().join(format!("sapphire_editor_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_tree(&root().join("content"), &dir.join("content"));
    let packs = dir.join("target/content/editor");
    std::fs::create_dir_all(&packs).expect("its cook's folder");
    let mut plan = CookPlan::for_cook(&packs, None).expect("a plan");
    plan.pipeline = root().join(format!("target/tools/sapphire_pipeline{}", std::env::consts::EXE_SUFFIX));
    plan.cache = root().join("target/content/cache");
    plan.code = Some(root());
    let mut cooker = Cooker::new(Box::new(Pipeline::new(plan.clone())));
    cooker.ask(0.0);
    let first = cooker.settle().expect("a cook ran");
    assert!(first.is_ok(), "the copy cooks: {first:?}");
    (dir, plan)
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a folder");
    for entry in std::fs::read_dir(from).expect("a folder") {
        let entry = entry.expect("an entry");
        let (path, name) = (entry.path(), entry.file_name());
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            copy_tree(&path, &to.join(&name));
        } else {
            std::fs::copy(&path, to.join(&name)).expect("copied");
        }
    }
}

/// The beacon beside the proving ground's prefabs in the copy at `dir`, with a sidecar of its own: the pillar's,
/// with the beacon's ID and iron for stone.
fn add_beacon(dir: &Path) {
    let prefabs = dir.join("content/zones/proving_ground/prefabs");
    std::fs::write(prefabs.join("beacon.assembly.ron"), BEACON).expect("the prefab");
    let pillar = std::fs::read_to_string(prefabs.join("pillar.assembly.ron.meta")).expect("a sidecar");
    let beacon_meta = pillar.replace("2c0ce8b4-10c6-4cdd-b546-4249a9601188", BEACON_ID).replace(
        r#""stone": "30ccc7f0-62ba-410e-9d3d-1d3e77ee1d1e""#,
        r#""iron": "c532189a-26a8-424b-81a8-edc34f3b8440""#,
    );
    assert!(beacon_meta.contains(BEACON_ID) && beacon_meta.contains("iron"), "{beacon_meta}");
    std::fs::write(prefabs.join("beacon.assembly.ron.meta"), beacon_meta).expect("its sidecar");
}

/// A prefab no cook has seen, named by a placement and saved, draws with no step but the save: a script saves, the
/// editor's passes go on as a window's do, the cook its save asked for lands after its quiet, and the viewport
/// remounts the zone's pack and lays the zone out again. It then shows what a stage stood on the new cook captures,
/// the beacon's pipelines were built when its pack was read again rather than on first use, and the counters say
/// one cook, none refused.
#[test]
#[ignore = "needs a GPU, this tree's pipeline and its cache: cargo xtask content --cook editor"]
fn a_prefab_never_cooked_draws_once_its_placement_is_saved() {
    let (dir, plan) = cooked_copy("new_prefab");
    add_beacon(&dir);
    let zone = dir.join("content/zones/proving_ground/proving_ground.zone.ron");

    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let options = Options {
        file: Some(zone),
        content: Some(plan.packs.clone()),
        link: None,
        pipeline: None,
        game: None,
    };
    let mut editor = Editor::new(options);
    editor.cook_with(Box::new(Pipeline::new(plan.clone())));
    editor.shell_mut().open(Pane::Viewport);
    let mut harness = harness_on(&painter, editor, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "every placement's shape is in the copy's cook");
    let before = painter.paint(&gpu, &harness);
    let opened = zone_as_shown(&mut harness);

    let script = dir.join(format!("beacon{SCRIPT_SUFFIX}"));
    let commands = format!(r#"SetProperty(path: "placements[0].prefab", value: "\"{BEACON_ID}\""), Save"#);
    std::fs::write(&script, format!("(version: 1, commands: [{commands}])")).expect("a script");
    let script = Script::read(&script).expect("reads");
    harness.state_mut().run_script(&script).expect("runs");
    settle(&mut harness, &mut view, &gpu, &painter);
    let note = harness.state_mut().viewport().note().map(ToOwned::to_owned);
    assert!(note.as_deref().is_some_and(|note| note.starts_with("1 placements aren't drawn")), "{note:?}");

    // A window's passes, until the cook its save asked for lands.
    let waited = Stopwatch::start();
    while harness.state().cooks_landed() == 0 {
        assert!(
            waited.elapsed().as_secs() < 300,
            "the cook never landed: {:?}",
            harness.state().cook_refusal()
        );
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        std::thread::sleep(Duration::from_millis(10));
    }
    let stats = harness.state().cook_stats().expect("a cook ran");
    println!("save to a landed cook: {:?} ({stats:?})", waited.elapsed());
    assert_eq!((stats.started, stats.cooks, stats.cooks_failed), (1, 1, 0));
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "the beacon draws");
    let pipelines = view.stage().expect("stood").renderer.stats().pipelines;
    assert_eq!(pipelines.first_use_builds, 0, "{}", view.stage().expect("stood").renderer.first_use_report());
    assert_eq!(view.stands(), 1, "a zone's stage took the cook, rather than standing again");

    let shell = painter.paint(&gpu, &harness);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let (_, changed, _) = differences(&before, &shell, egui::Rect::ZERO, 1.0, 0);
    assert!(changed > 100, "the beacon shows where the pillar stood: {changed} pixels differ");
    let outside = view.stage().expect("stood").show.outside;
    let shown = zone_as_shown(&mut harness);
    let (_, frame) =
        capture_zone_after_cook(&gpu, &plan.packs, "proving_ground", pixels, outside, &[opened, shown]);
    // The zone with nothing selected has fewer colours than `is_a_picture` asks of a gizmo's frames: 1,589 here.
    let mut colours: Vec<&[u8]> = frame.pixels.chunks(4).collect();
    colours.sort_unstable();
    colours.dedup();
    assert!(colours.len() > 1000, "zone_beacon: {} colours", colours.len());
    keep(&frame, "zone_beacon");
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!("after the cook: {count} of {all} pixels differ from a capture on it, by at most {most}");
    // Not to the pixel, as a capture of the same rounds is: the cook's layout anew is a cut, as the capture's last
    // round is, but the pane drew the frames of a cook's wait first, so temporal AA's jitter stands elsewhere in its
    // turn (4,856 pixels by at most 18 of 226,200 here, on an Apple M5; 7,394 by 29 before a layout was a cut, its
    // history kept). That the beacon is drawn is the note gone and the pane's own change above.
    assert!(
        most <= 40 && count < all / 20,
        "after the cook: {count} of {all} pixels differ, by up to {most}"
    );
    drop((harness, view));
    let _ = std::fs::remove_dir_all(dir);
}

/// A save while the gizmo's arrow is held ends the drag's gesture there, and the rest of the drag is one step of its
/// own, not a step a frame: one undo after the release gives back the bytes the save wrote.
#[test]
#[ignore = "needs a GPU and an editor's cook"]
fn a_drag_of_the_gizmo_held_through_a_save_goes_on_as_one_step() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (mut harness, path) = zone_harness(&painter, "gizmo_save", (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    harness.state_mut().select_placement(Some(CART_ID));
    settle(&mut harness, &mut view, &gpu, &painter);
    let original = std::fs::read_to_string(&path).expect("the file");

    let cart = sapphire_math::Vec3::new(9.0, 0.0, 10.0);
    let (from, to) = (on_arrow(&mut harness, cart, Axis::X, 0.0), on_arrow(&mut harness, cart, Axis::X, 1.0));
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    for step in 1..=10 {
        harness.hover_at(from.lerp(to, step as f32 / 10.0));
        harness.step();
        if step == 5 {
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
            harness.step();
        }
    }
    harness.drop_at(to);
    harness.step();
    let saved = std::fs::read_to_string(&path).expect("the file");
    assert_ne!(saved, original, "the save wrote the drag so far");
    // The save's notice moves the pane down a line, so where the drag ends isn't where a drag with no save would.
    let text = harness.state().current().expect("open").text().to_owned();
    assert_ne!(text, saved, "the drag went on past the save");
    harness.state_mut().undo();
    harness.step();
    assert_eq!(harness.state().current().expect("open").text(), saved, "one undo for the rest of the drag");
}

/// What the zone panel and a drag of the gizmo cost against the editor's frame: a pass of egui, the stage's frame
/// and egui's paint, with the GPU's share waited for.
#[test]
#[ignore = "needs a GPU and an editor's cook, and prints costs"]
fn what_the_zone_panel_costs() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (mut harness, _) = zone_harness(&painter, "zone_costs", (1500.0, 960.0), 2.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    harness.state_mut().select_placement(Some(CART_ID));
    settle(&mut harness, &mut view, &gpu, &painter);
    let frames = 300;
    let cart = sapphire_math::Vec3::new(9.0, 0.0, 10.0);
    let time = |harness: &mut Harness<'_, Editor>, view: &mut StageView, drag: bool| {
        let (mut passes, mut all) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
        let (from, past) = (on_arrow(harness, cart, Axis::X, 0.0), on_arrow(harness, cart, Axis::X, 0.5));
        if drag {
            harness.hover_at(from);
            harness.step();
            harness.drag_at(from);
            harness.step();
        }
        for at in 0..frames {
            if drag {
                harness.hover_at(if at % 2 == 0 { past } else { from });
            }
            let started = Stopwatch::start();
            harness.step();
            passes.push(started.elapsed());
            view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
            drop(painter.paint_only(harness));
            gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("polls");
            all.push(started.elapsed());
        }
        if drag {
            harness.drop_at(from);
            harness.step();
        }
        passes.sort();
        all.sort();
        let pick = |times: &[Duration]| (times[frames / 2], times[frames * 99 / 100], times[frames - 1]);
        (pick(&passes), pick(&all))
    };
    harness.state_mut().shell_mut().open(Pane::Moves);
    let (pass, idle) = time(&mut harness, &mut view, false);
    println!(
        "a zone, nothing changing, its pane behind a tab: the pass {pass:?}, the frame {idle:?} (median, p99, worst)"
    );
    harness.state_mut().shell_mut().open(Pane::Zone);
    let (pass, listed) = time(&mut harness, &mut view, false);
    println!("with the zone pane in front: the pass {pass:?}, the frame {listed:?}");
    harness.state_mut().shell_mut().open(Pane::Viewport);
    let (pass, dragging) = time(&mut harness, &mut view, true);
    println!("dragging the gizmo, an edit and a frame each: the pass {pass:?}, the frame {dragging:?}");
    let pipelines = view.stage().expect("stood").renderer.stats().pipelines;
    assert_eq!(pipelines.first_use_builds, 0);
}

// The sequencer panel (M3 E5).

fn square_look_path() -> PathBuf {
    root().join("content/sequences/square_look.timeline.ron")
}

/// An editor on the square's look, with the viewport's tab in front.
fn timeline_harness(painter: &Painter, size: (f32, f32), scale: f32) -> Harness<'static, Editor> {
    let options = Options {
        file: Some(square_look_path()),
        content: Some(cook()),
        link: None,
        pipeline: None,
        game: None,
    };
    let mut editor = Editor::new(options);
    editor.shell_mut().open(Pane::Viewport);
    harness_on(painter, editor, size, scale)
}

/// The timeline as the editor cooked it.
fn timeline_shown(harness: &mut Harness<'_, Editor>) -> TimelineShown {
    harness.state_mut().viewport_frame().timeline.expect("the timeline cooks")
}

/// A fresh stage playing the timeline the editor has, through `frames` in turn, each round drawn as many frames as a
/// change settles for and the frames between played with nothing drawn: what a capture at those times draws.
fn capture_timeline(
    gpu: &Arc<GpuContext>,
    timeline: &Arc<sapphire_timeline::Timeline>,
    size: (u32, u32),
    frames: &[u32],
) -> (Stage<ViewShow>, Image) {
    let mut stage = stand(&host(), gpu).expect("stands");
    play_timeline(&mut stage, Arc::clone(timeline));
    let at = std::cell::Cell::new(0);
    let image = capture(&mut stage, &vec![size; frames.len()], |stage, round| {
        play_frames(stage, frames[round] - at.get(), size);
        at.set(frames[round]);
    });
    (stage, image)
}

/// Scrubbing shows the frame a capture at that time does, forward and back, and the timeline's camera at a playhead
/// is the camera of a stage that drew every frame to it. Nothing's built.
#[test]
#[ignore = "needs a GPU and a cook"]
fn scrubbing_shows_what_a_capture_at_that_time_does() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = timeline_harness(&painter, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state().playhead(), Some(0));
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let timeline = timeline_shown(&mut harness).timeline;
    let at_start = painter.paint(&gpu, &harness);

    // Forward: it plays on from where it was.
    harness.state_mut().scrub_to(150);
    settle(&mut harness, &mut view, &gpu, &painter);
    let shell = painter.paint(&gpu, &harness);
    let drawn = read_texture(&gpu, view.frame().expect("drawn"));
    assert_eq!(differences(&drawn, &shell, rect, 1.0, 0).1, 0, "the pane is its frame");
    let (_, moved, _) = differences(&at_start, &shell, egui::Rect::ZERO, 1.0, 0);
    assert!(moved > 10_000, "2.5 s in is another shot: {moved} pixels differ");
    let (capture_stage, frame) = capture_timeline(&gpu, &timeline, pixels, &[0, 150]);
    is_a_picture(&frame, "timeline_150");
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!("at frame 150: {count} of {all} pixels differ from a capture, by at most {most}");
    assert_runs_agree(most, count, "scrubbed forward");
    assert_eq!(capture_stage.renderer.stats().pipelines.first_use_builds, 0);

    // Back: it starts over on a fresh stage.
    harness.state_mut().scrub_to(60);
    settle(&mut harness, &mut view, &gpu, &painter);
    let shell = painter.paint(&gpu, &harness);
    let (_, frame) = capture_timeline(&gpu, &timeline, pixels, &[60]);
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!("back at frame 60: {count} of {all} pixels differ from a capture, by at most {most}");
    assert_runs_agree(most, count, "scrubbed back");
    let stage = view.stage().expect("stood");
    assert_eq!(stage.renderer.stats().pipelines.first_use_builds, 0, "{}", stage.renderer.first_use_report());

    // The frames played with nothing drawn leave the camera where drawing every one of them does.
    let aspect = pixels.0 as f32 / pixels.1 as f32;
    let seen = view.stage().expect("stood").scene.camera().camera_data(aspect);
    let mut every = stand(&host(), &gpu).expect("stands");
    play_timeline(&mut every, Arc::clone(&timeline));
    let target = every.target(pixels.0, pixels.1, wgpu::TextureUsages::empty());
    let target = target.create_view(&wgpu::TextureViewDescriptor::default());
    for _ in 0..60 {
        every.show.fight.show.drive_camera(1.0 / sapphire_editor::app::RATE, sapphire_math::Vec2::ZERO, 0.0);
        every.render(&target, 1.0, |_, _| {}).expect("draws");
        every.scene.end_frame();
    }
    let drew = every.scene.camera().camera_data(aspect);
    assert_eq!((seen.position, seen.view, seen.proj), (drew.position, drew.view, drew.proj));
}

/// M6 T16a: keys dragged (the exposure's last but one, to lift sooner), added at the playhead (the camera's, the
/// vignette's and a focus) and saved, and the pane
/// at the playhead, which the edits stood again on a fresh stage and played to it, is the frame a capture of the
/// saved timeline draws there: 0 pixels apart. Nothing's built on first use.
#[test]
#[ignore = "needs a GPU and a cook"]
fn an_edited_timeline_shows_what_a_capture_of_it_saved_does() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let dir = std::env::temp_dir().join(format!("sapphire_editor_keys_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("square_look.timeline.ron");
    std::fs::copy(square_look_path(), &path).expect("a copy of the square's look");
    let options =
        Options { file: Some(path.clone()), content: Some(cook()), link: None, pipeline: None, game: None };
    let mut editor = Editor::new(options);
    editor.shell_mut().open(Pane::Viewport);
    let mut harness = harness_on(&painter, editor, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    harness.state_mut().scrub_to(150);
    settle(&mut harness, &mut view, &gpu, &painter);
    let before = painter.paint(&gpu, &harness);

    let script = Script::parse(
        r#"(version: 1, commands: [
            Begin("move a key"), MoveKey(key: (lane: Post(Exposure), index: 2), to: 120), End,
            AddKey(lane: Camera, name: None, at: 150), AddKey(lane: Post(Vignette), name: None, at: 150),
            AddKey(lane: Focus, name: None, at: 150),
            MoveKey(key: (lane: Camera, index: 2), to: 220), Save,
        ])"#,
    )
    .expect("a script");
    harness.state_mut().run_script(&script).expect("the edits land");
    settle(&mut harness, &mut view, &gpu, &painter);
    let shell = painter.paint(&gpu, &harness);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let (_, moved, _) = differences(&before.cropped(rect), &shell, rect, 1.0, 0);
    assert!(moved > 10_000, "the exposure lifting sooner shows: {moved} pixels differ");

    let saved = std::fs::read_to_string(&path).expect("saved");
    let _ = std::fs::remove_dir_all(&dir);
    let timeline = Arc::new(
        sapphire_timeline::TimelineDocument::from_ron(&saved).expect("reads").cook().expect("cooks"),
    );
    let (capture_stage, frame) = capture_timeline(&gpu, &timeline, pixels, &[150]);
    is_a_picture(&frame, "timeline_keys_150");
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!(
        "edited, at frame 150: {count} of {all} pixels differ from a capture of the saved timeline, by at most {most}"
    );
    assert_eq!(count, 0, "the pane is the capture's frame, by up to {most}");
    assert_eq!(capture_stage.renderer.stats().pipelines.first_use_builds, 0);
    let stage = view.stage().expect("stood");
    assert_eq!(stage.renderer.stats().pipelines.first_use_builds, 0, "{}", stage.renderer.first_use_report());
}

// A zone's cutscene in its zone, and camera piloting (M6 T16b).

/// Where a zone's scenario lists the Lantern Ward's court gate.
const COURT_GATE: &str = "content/zones/lantern_ward/court_gate.timeline.ron";

/// The court gate copied into a folder of its own, at the path its scenarios list it by, so an edit and a save
/// leave the tree's alone.
fn court_gate_copy(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("sapphire_editor_{name}_{}", std::process::id()));
    let path = dir.join(COURT_GATE);
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
    std::fs::copy(root().join(COURT_GATE), &path).expect("a copy of the court gate");
    (dir, path)
}

/// An editor on the timeline at `path`, with the viewport's tab in front, on the editor's cook (`cargo xtask
/// content --cook editor`).
fn timeline_harness_on(painter: &Painter, path: &Path) -> Harness<'static, Editor> {
    let options = Options {
        file: Some(path.to_owned()),
        content: Some(editor_cook()),
        link: None,
        pipeline: None,
        game: None,
    };
    let mut editor = Editor::new(options);
    editor.shell_mut().open(Pane::Viewport);
    harness_on(painter, editor, (1200.0, 700.0), 1.0)
}

/// What a stage built on a frame, built there on first use, and waited on there.
fn fight_builds_on_frames(stage: &Stage<ViewShow>) -> (u32, u32, u32) {
    let pipelines = stage.renderer.stats().pipelines;
    (pipelines.first_use_builds, pipelines.frame_thread_builds, pipelines.frame_waits)
}

/// A fresh stage of the ward's court fight, `ward-court`, standing in the Lantern Ward as the game stands it, playing
/// `timeline` through `frames` in turn as [`capture_timeline`] does on the square, from the editor's cook as the pane's.
fn capture_zone_timeline(
    gpu: &Arc<GpuContext>,
    timeline: &Arc<sapphire_timeline::Timeline>,
    size: (u32, u32),
    frames: &[u32],
) -> (Stage<ViewShow>, Image) {
    let mut stage =
        stand_zone_fight(&Host::with_content_at(&editor_cook()), gpu, "ward-court").expect("the ward stands");
    play_timeline(&mut stage, Arc::clone(timeline));
    let at = std::cell::Cell::new(0);
    let image = capture(&mut stage, &vec![size; frames.len()], |stage, round| {
        play_frames(stage, frames[round] - at.get(), size);
        at.set(frames[round]);
    });
    (stage, image)
}

/// The pane against a capture in the zone: 0 pixels apart, or temporal AA's one-code flicker within the bound two
/// stands of the ward were measured to keep (4 codes in 24 pixels).
#[track_caller]
fn assert_zone_frames_agree(frame: &Image, shell: &Image, rect: egui::Rect, name: &str) {
    let (most, count, all) = differences(frame, shell, rect, 1.0, 0);
    println!("{name}: {count} of {all} pixels differ from a capture in the ward, by at most {most}");
    if count > 0 {
        let slug: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        keep(&shell.cropped(rect), &format!("zone_pane_{slug}"));
    }
    assert_look_runs_agree(most, count, name);
}

/// The court gate plays in the Lantern Ward, in `ward-court`'s fight, the hero and the warden standing there: the
/// pane at the warden's shot (frame 200) and on into the hero's (frame 360) is what a capture by the same route on a
/// fresh stage draws, and nothing's built on a frame. Safe frames drawn over it move nothing of the stage's frame.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_zones_cutscene_plays_in_its_zone_as_a_capture_does() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = timeline_harness_on(&painter, &root().join(COURT_GATE));
    let mut view = StageView::default();
    harness.state_mut().scrub_to(200);
    settle(&mut harness, &mut view, &gpu, &painter);
    let shown = timeline_shown(&mut harness);
    assert_eq!(shown.fight, Some("ward-court"), "the first zone scenario that lists it");
    let stage = view.stage().expect("stood");
    assert_eq!(fight_builds_on_frames(stage), (0, 0, 0), "{}", stage.renderer.first_use_report());
    // The hero at the court's checkpoint and the warden, the scenario's warrior, at its far end.
    let heads =
        ["hero", "foe"].map(|role| stage.show.fight.show.role_head(role).expect("stands in the ward"));
    assert!(heads.iter().all(|head| (-95.0..-55.0).contains(&head.z)), "{heads:?}");
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let at_200 = painter.paint(&gpu, &harness);

    harness.state_mut().scrub_to(360);
    settle(&mut harness, &mut view, &gpu, &painter);
    let at_360 = painter.paint(&gpu, &harness);
    let (_, moved, _) = differences(&at_200.cropped(rect), &at_360, rect, 1.0, 0);
    assert!(moved > 10_000, "the hero's shot is another: {moved} pixels differ");
    let (capture_stage, frame) = capture_zone_timeline(&gpu, &shown.timeline, pixels, &[200]);
    is_a_picture(&frame, "zone_timeline_200");
    assert_zone_frames_agree(&frame, &at_200, rect, "at frame 200, the warden's shot");
    assert_eq!(fight_builds_on_frames(&capture_stage), (0, 0, 0));
    drop(capture_stage);
    let (_, frame) = capture_zone_timeline(&gpu, &shown.timeline, pixels, &[200, 360]);
    is_a_picture(&frame, "zone_timeline_360");
    assert_zone_frames_agree(&frame, &at_360, rect, "at frame 360, the hero's shot");
    let stage = view.stage().expect("stood");
    assert_eq!(fight_builds_on_frames(stage), (0, 0, 0), "{}", stage.renderer.first_use_report());

    // Safe frames are the pane's drawing over the stage's frame: the frame doesn't move, or draw again.
    let drawn = read_texture(&gpu, view.frame().expect("drawn"));
    let frames = view.frames();
    harness.state_mut().run(Command::SafeFrames(true)).expect("safe frames");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(view.frames(), frames, "nothing drew again");
    let again = read_texture(&gpu, view.frame().expect("drawn"));
    assert_eq!(differences(&drawn, &again, egui::Rect::ZERO, 1.0, 0).1, 0, "the stage's frame is the same");
    let framed = painter.paint(&gpu, &harness);
    let (_, lines, _) = differences(&drawn, &framed, rect, 1.0, 0);
    assert!(lines > 1_000, "the safe frames show over it: {lines} pixels");
    harness.state_mut().run(Command::SafeFrames(false)).expect("no safe frames");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(view.frames(), frames, "nothing drew again");
    let plain = painter.paint(&gpu, &harness);
    assert_eq!(differences(&drawn, &plain, rect, 1.0, 0).1, 0, "and gone");
}

/// Exit test 9's clause (M6 T16b): a key moved and a key from view, saved, and the pane in the ward at the
/// playhead is what a capture of the saved timeline in the ward draws; undo gives back the bytes and the frame.
/// Nothing's built on a frame after the stand or after each edit.
#[test]
#[ignore = "needs a GPU and a cook"]
fn an_edited_zone_cutscene_shows_what_a_capture_of_it_saved_does() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (dir, path) = court_gate_copy("zone_keys");
    let mut harness = timeline_harness_on(&painter, &path);
    let mut view = StageView::default();
    harness.state_mut().scrub_to(200);
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(fight_builds_on_frames(view.stage().expect("stood")), (0, 0, 0), "after the stand");
    let original = std::fs::read_to_string(&path).expect("the copy");
    let first = timeline_shown(&mut harness).timeline;
    // A save's notice can move the pane: each frame is read where the pane is when it's painted.
    let pane = |harness: &mut Harness<'_, Editor>| {
        let rect = harness.state_mut().viewport().rect().expect("shown");
        (rect, on_pixels(rect, 1.0).1)
    };
    let (rect, _) = pane(&mut harness);
    let before = painter.paint(&gpu, &harness).cropped(rect);

    let edits = [
        r#"Begin("move a key"), MoveKey(key: (lane: Camera, index: 3), to: 290), End"#,
        "KeyFromView(view: (eye: (1.0, 1.6, -82.0), look_at: (0.0, 1.85, -89.5), fov_degrees: 38.0), at: 200), Save",
    ];
    for edit in edits {
        let script = Script::parse(&format!("(version: 1, commands: [{edit}])")).expect("a script");
        harness.state_mut().run_script(&script).expect("the edit lands");
        settle(&mut harness, &mut view, &gpu, &painter);
        let stage = view.stage().expect("stood");
        assert_eq!(
            fight_builds_on_frames(stage),
            (0, 0, 0),
            "after {edit}: {}",
            stage.renderer.first_use_report()
        );
    }
    let shell = painter.paint(&gpu, &harness);
    let (rect, pixels) = pane(&mut harness);
    let saved = std::fs::read_to_string(&path).expect("saved");
    assert_ne!(saved, original);
    let timeline = Arc::new(
        sapphire_timeline::TimelineDocument::from_ron(&saved).expect("reads").cook().expect("cooks"),
    );
    let (capture_stage, frame) = capture_zone_timeline(&gpu, &timeline, pixels, &[200]);
    is_a_picture(&frame, "zone_timeline_keys_200");
    assert_zone_frames_agree(&frame, &shell, rect, "edited, at frame 200");
    assert_eq!(fight_builds_on_frames(&capture_stage), (0, 0, 0));
    drop(capture_stage);
    let (_, unedited) = capture_zone_timeline(&gpu, &first, pixels, &[200]);
    let (_, moved, _) = differences(&frame, &unedited, egui::Rect::ZERO, 1.0, 0);
    assert!(moved > 10_000, "the key from view shows: {moved} pixels differ from the file as it was");

    let script = Script::parse("(version: 1, commands: [Undo, Undo, Save])").expect("a script");
    harness.state_mut().run_script(&script).expect("the undos land");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(std::fs::read_to_string(&path).expect("saved"), original, "undo gives back the bytes");
    let undone = painter.paint(&gpu, &harness);
    let (rect, pixels) = pane(&mut harness);
    let (_, frame) = capture_zone_timeline(&gpu, &first, pixels, &[200]);
    assert_zone_frames_agree(
        &frame,
        &undone,
        rect,
        "undone, at frame 200, against a capture of the file as it was",
    );
    if (before.width, before.pixels.len()) == (frame.width, frame.pixels.len()) {
        let (_, count, _) = differences(&frame, &before, egui::Rect::ZERO, 1.0, 0);
        println!("undone, against the pane before the edits: {count} pixels differ");
    }
    assert_eq!(fight_builds_on_frames(view.stage().expect("stood")), (0, 0, 0), "after the undo");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The pilot's camera on the timeline's frame: its matrices and place.
fn pilot_frame_camera(view: &mut StageView, pixels: (u32, u32)) -> sapphire_render::CameraData {
    let aspect = pixels.0 as f32 / pixels.1 as f32;
    view.stage().expect("stood").scene.camera().camera_data(aspect)
}

/// Piloting (M6 T16b): the view turned off the timeline's camera at frame 200, in the warden's shot, keyed by Camera
/// key from view, and the timeline played to that key's time with piloting off on a fresh stage, frames a camera
/// whose view and projection and place are the pilot's to 1e-4. The key lies past the camera's blend in.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_camera_key_from_the_pilots_view_frames_what_the_pilot_saw() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (dir, path) = court_gate_copy("pilot_key");
    let mut harness = timeline_harness_on(&painter, &path);
    let mut view = StageView::default();
    harness.state_mut().scrub_to(200);
    harness.state_mut().run(Command::PilotCamera(true)).expect("piloting");
    settle(&mut harness, &mut view, &gpu, &painter);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let from = rect.center() + egui::vec2(-150.0, 80.0);
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from + egui::vec2(120.0, -30.0));
    harness.step();
    harness.drop_at(from + egui::vec2(120.0, -30.0));
    settle(&mut harness, &mut view, &gpu, &painter);
    let pilot = harness.state_mut().viewport().pilot().expect("the pilot's view");
    let seen = pilot_frame_camera(&mut view, pixels);
    assert!(seen.position.distance(pilot.eye()) < 1e-4, "the frame's is the pilot's");

    harness.get_by_label("Camera key from view").click();
    harness.step();
    harness.state_mut().run(Command::Save).expect("saved");
    let saved = std::fs::read_to_string(&path).expect("saved");
    let value = sapphire_timeline::TimelineDocument::from_ron(&saved).expect("reads");
    let camera = value.camera.as_ref().expect("a camera");
    let key = camera.keys.iter().find(|key| key.at == 200.0 / 60.0).expect("a key at frame 200");
    assert!(key.at > camera.blend_in, "past the blend in");
    harness.state_mut().run(Command::PilotCamera(false)).expect("not piloting");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert!(view.stage().expect("stood").show.outside.is_none(), "the timeline's camera is the view");
    let played = pilot_frame_camera(&mut view, pixels);
    let player = view.stage().expect("stood").show.fight.show.timeline_player().expect("the timeline");
    assert_eq!(player.playhead(), key.at, "pilot hands back at the key's time");
    println!("pilot {:?} {:?}\nplayed {:?} {:?}", seen.position, seen.view, played.position, played.view);
    assert!(
        played.position.abs_diff_eq(seen.position, 1e-4),
        "{} against {}",
        played.position,
        seen.position
    );
    assert!(played.view.abs_diff_eq(seen.view, 1e-4), "{} against {}", played.view, seen.view);
    assert!(played.proj.abs_diff_eq(seen.proj, 1e-4), "{} against {}", played.proj, seen.proj);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A drag of a selected camera key's target in the pilot's view, as a hand does it: a press, ten moves, a release,
/// from where `from` is on screen to where `to` is.
fn drag_between(harness: &mut Harness<'_, Editor>, from: egui::Pos2, to: egui::Pos2) {
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    for step in 1..=10 {
        harness.hover_at(from.lerp(to, step as f32 / 10.0));
        harness.step();
    }
    harness.drop_at(to);
    harness.step();
}

/// The gizmo on a camera key's targets in the pilot's view (M6 T16b): a drag of its look-at's arrow, of its focus
/// point's and of its focus distance's ball is each one undo step and writes only its field, on the bytes.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_camera_keys_targets_drag_one_field_each_as_one_undo() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (dir, path) = court_gate_copy("pilot_targets");
    let mut harness = timeline_harness_on(&painter, &path);
    let mut view = StageView::default();
    // The warden's shot at frame 200, a camera key added there focused 3 m out, selected; the pilot's view turned off
    // to its side.
    let script = Script::parse(
        r#"(version: 1, commands: [
            Scrub(200), AddKey(lane: Focus, name: None, at: 200),
            SetProperty(path: "camera?.keys[3].focus?.on[0]", value: "3.0"), PilotCamera(true),
        ])"#,
    )
    .expect("a script");
    harness.state_mut().run_script(&script).expect("it lands");
    settle(&mut harness, &mut view, &gpu, &painter);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let from = rect.left_center() + egui::vec2(40.0, 0.0);
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from + egui::vec2(280.0, 40.0));
    harness.step();
    harness.drop_at(from + egui::vec2(280.0, 40.0));
    settle(&mut harness, &mut view, &gpu, &painter);
    let text = |harness: &Harness<'_, Editor>| harness.state().current().expect("a file").text().to_owned();
    let focused = text(&harness);
    assert!(focused.contains("on: Distance(3.0)"), "{focused}");
    let key = |harness: &Harness<'_, Editor>| {
        let value = sapphire_timeline::TimelineDocument::from_ron(&text(harness)).expect("reads");
        value.camera.expect("a camera").keys.swap_remove(3)
    };
    let changed = |before: &str, after: &str| -> Vec<(String, String)> {
        let (before, after): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
        assert_eq!(before.len(), after.len(), "the same lines");
        before
            .iter()
            .zip(&after)
            .filter(|(a, b)| a != b)
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    };
    let one_undo = |harness: &mut Harness<'_, Editor>, view: &mut StageView, then: &str| {
        harness.state_mut().run(Command::Undo).expect("undone");
        settle(harness, view, &gpu, &painter);
        assert_eq!(text(harness), then, "one undo");
    };

    // The look-at, up its arrow.
    let look_at = sapphire_math::Vec3::from(key(&harness).look_at);
    drag_arrow(&mut harness, look_at, Axis::Y, 0.4);
    settle(&mut harness, &mut view, &gpu, &painter);
    let moved = key(&harness);
    assert!((moved.look_at[1] - look_at.y - 0.4).abs() < 0.05, "{:?}", moved.look_at);
    assert_eq!((moved.look_at[0], moved.look_at[2]), (look_at.x, look_at.z), "only its height");
    let lines = changed(&focused, &text(&harness));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].0.contains("look_at:"), "{lines:?}");
    one_undo(&mut harness, &mut view, &focused);

    // The focus's distance, its ball pulled a metre further out along the key's view.
    let (eye, ahead) =
        (sapphire_math::Vec3::from(moved.eye), (look_at - sapphire_math::Vec3::from(moved.eye)).normalize());
    let camera = *harness.state_mut().viewport().camera().expect("a frame's camera");
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let at = |metres: f32| camera.to_screen(eye + ahead * metres, rect).expect("in front");
    drag_between(&mut harness, at(3.0), at(4.0));
    settle(&mut harness, &mut view, &gpu, &painter);
    let Some(sapphire_timeline::FocusOn::Distance(far)) = key(&harness).focus.map(|focus| focus.on) else {
        panic!("a distance")
    };
    assert!((far - 4.0).abs() < 0.1, "{far}");
    let lines = changed(&focused, &text(&harness));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].1, lines[0].0.replacen("Distance(3.0)", &format!("Distance({far:?})"), 1), "only it");
    one_undo(&mut harness, &mut view, &focused);

    // A focus on a point, up its arrow.
    harness
        .state_mut()
        .run(Command::SetProperty {
            path: "camera?.keys[3].focus?.on".to_owned(),
            value: "Point((0.5, 1.5, -87.0))".to_owned(),
        })
        .expect("a point");
    settle(&mut harness, &mut view, &gpu, &painter);
    let pointed = text(&harness);
    drag_arrow(&mut harness, sapphire_math::Vec3::new(0.5, 1.5, -87.0), Axis::Y, 0.3);
    settle(&mut harness, &mut view, &gpu, &painter);
    let Some(sapphire_timeline::FocusOn::Point(point)) = key(&harness).focus.map(|focus| focus.on) else {
        panic!("a point")
    };
    assert!((point[1] - 1.8).abs() < 0.05 && point[0] == 0.5 && point[2] == -87.0, "{point:?}");
    let lines = changed(&pointed, &text(&harness));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(key(&harness).look_at, moved_back(&focused), "the look-at stays");
    one_undo(&mut harness, &mut view, &pointed);
    let stage = view.stage().expect("stood");
    assert!(stage.show.shot.is_some(), "the key's marks are drawn");
    assert_eq!(fight_builds_on_frames(stage), (0, 0, 0), "{}", stage.renderer.first_use_report());

    // Piloting stopped in the middle of a drag ends its gesture: the next edit is an undo step of its own.
    let look_at = sapphire_math::Vec3::from(key(&harness).look_at);
    let (from, to) =
        (on_arrow(&mut harness, look_at, Axis::Y, 0.0), on_arrow(&mut harness, look_at, Axis::Y, 0.4));
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    for step in 1..=5 {
        harness.hover_at(from.lerp(to, step as f32 / 10.0));
        harness.step();
    }
    harness.state_mut().run(Command::PilotCamera(false)).expect("not piloting");
    harness.hover_at(to);
    harness.step();
    harness.drop_at(to);
    harness.step();
    let dragged = text(&harness);
    assert_ne!(dragged, pointed, "the drag wrote before piloting stopped");
    harness
        .state_mut()
        .run(Command::SetProperty {
            path: "camera?.keys[3].roll_degrees".to_owned(),
            value: "7.0".to_owned(),
        })
        .expect("a roll");
    one_undo(&mut harness, &mut view, &dragged);
    one_undo(&mut harness, &mut view, &pointed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// At a cut key's own frame (M6 T16b): the court gate cuts to the warden at 2.5 s, frame 150. The pane
/// shows the previous shot through frame 149. Pilot turned on at the cut with no input starts
/// from the key the camera lane holds at the frame, the cut: its eye, look-at, field of view and roll, which the
/// frame shows. Camera key from view then writes that key, at its time, with nothing changed of it past 1e-4 (its
/// field of view to the bit), and played back with piloting off the frame's camera is the pilot's to 1e-4.
#[test]
#[ignore = "needs a GPU and a cook"]
fn at_a_cut_keys_own_frame_the_pilot_starts_from_its_shot() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (dir, path) = court_gate_copy("pilot_cut");
    let mut harness = timeline_harness_on(&painter, &path);
    let mut view = StageView::default();
    harness.state_mut().scrub_to(149);
    settle(&mut harness, &mut view, &gpu, &painter);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let original = std::fs::read_to_string(&path).expect("the copy");
    let keys = sapphire_timeline::TimelineDocument::from_ron(&original)
        .expect("reads")
        .camera
        .expect("a camera")
        .keys;
    let cut = keys.iter().position(|key| key.at == 2.5).expect("the cut at 2.5 s");
    let held = keys[cut].clone();
    assert_eq!(held.ease, sapphire_timeline::Ease::Cut);
    let before = pilot_frame_camera(&mut view, pixels);
    assert!(
        before.position.distance(sapphire_math::Vec3::from(held.eye)) > 1.0,
        "frame 149 still shows the shot before the cut"
    );
    harness.state_mut().scrub_to(150);
    settle(&mut harness, &mut view, &gpu, &painter);
    let at_cut = pilot_frame_camera(&mut view, pixels);
    assert!(at_cut.position.distance(sapphire_math::Vec3::from(held.eye)) < 1e-4, "frame 150 lands the cut");

    harness.state_mut().run(Command::PilotCamera(true)).expect("piloting");
    settle(&mut harness, &mut view, &gpu, &painter);
    let (eye, look_at) = (sapphire_math::Vec3::from(held.eye), sapphire_math::Vec3::from(held.look_at));
    let pilot = harness.state_mut().viewport().pilot().expect("the pilot's view");
    assert!(pilot.eye().distance(eye) < 1e-4, "{} against {eye}", pilot.eye());
    assert!(pilot.focus.distance(look_at) < 1e-4, "{} against {look_at}", pilot.focus);
    assert!((pilot.fov_y - held.fov_degrees.to_radians()).abs() < 1e-6);
    let seen = pilot_frame_camera(&mut view, pixels);
    assert!(seen.position.distance(eye) < 1e-4, "the frame's is the key's");
    let up = seen.view.inverse().transform_vector3(sapphire_math::Vec3::Y);
    let rolled = sapphire_sequencer::looking(eye, look_at, held.roll_degrees) * sapphire_math::Vec3::Y;
    assert!(up.distance(rolled) < 1e-4, "turned by the key's roll: {up} against {rolled}");

    harness.get_by_label("Camera key from view").click();
    harness.step();
    harness.state_mut().run(Command::Save).expect("saved");
    let saved = std::fs::read_to_string(&path).expect("saved");
    let after =
        sapphire_timeline::TimelineDocument::from_ron(&saved).expect("reads").camera.expect("a camera").keys;
    assert_eq!(after.len(), keys.len(), "the cut's key is replaced, none added");
    let key = &after[cut];
    assert_eq!((key.at, key.roll_degrees, key.ease), (held.at, held.roll_degrees, held.ease));
    assert_eq!(key.fov_degrees.to_bits(), held.fov_degrees.to_bits(), "its field of view's bytes");
    assert!(sapphire_math::Vec3::from(key.eye).distance(eye) < 1e-4, "{:?}", key.eye);
    assert!(sapphire_math::Vec3::from(key.look_at).distance(look_at) < 1e-4, "{:?}", key.look_at);

    harness.state_mut().run(Command::PilotCamera(false)).expect("not piloting");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert!(view.stage().expect("stood").show.outside.is_none(), "the timeline's camera is the view");
    let played = pilot_frame_camera(&mut view, pixels);
    assert!(
        played.position.abs_diff_eq(seen.position, 1e-4),
        "{} against {}",
        played.position,
        seen.position
    );
    assert!(played.view.abs_diff_eq(seen.view, 1e-4), "{} against {}", played.view, seen.view);
    assert!(played.proj.abs_diff_eq(seen.proj, 1e-4), "{} against {}", played.proj, seen.proj);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A camera key's target held as its timeline goes (M6 T16b): with Pilot on over the court gate, the look-at of the
/// key added at frame 200, its fourth, dragged half way up its arrow, then another copy of the gate opened with the
/// button still down and the drag carried on. That copy has a fourth camera key too, whose look-at the drag would
/// otherwise write: nothing of it reaches the copy's text, the rest of the press doesn't turn the copy's pilot from
/// its own key, and the first's gesture closed as it went, one undo taking it back to before the drag.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_pilots_target_held_as_its_timeline_goes_ends_its_drag() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (dir, path) = court_gate_copy("pilot_target_away");
    let other = dir.join("other/court_gate.timeline.ron");
    std::fs::create_dir_all(other.parent().expect("a folder")).expect("a folder");
    std::fs::copy(&path, &other).expect("another copy of the court gate");
    let mut harness = timeline_harness_on(&painter, &path);
    let mut view = StageView::default();
    let script = Script::parse(
        "(version: 1, commands: [Scrub(200), AddKey(lane: Focus, name: None, at: 200), PilotCamera(true)])",
    )
    .expect("a script");
    harness.state_mut().run_script(&script).expect("it lands");
    settle(&mut harness, &mut view, &gpu, &painter);
    let text = |harness: &Harness<'_, Editor>| harness.state().current().expect("a file").text().to_owned();
    let added = text(&harness);
    let look_at = sapphire_math::Vec3::from(moved_back(&added));
    let (from, to) =
        (on_arrow(&mut harness, look_at, Axis::Y, 0.0), on_arrow(&mut harness, look_at, Axis::Y, 0.4));
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    for step in 1..=5 {
        harness.hover_at(from.lerp(to, step as f32 / 10.0));
        harness.step();
    }
    assert!(harness.state().current().expect("the gate").in_gesture(), "the drag under way");
    let dragged = text(&harness);
    assert_ne!(dragged, added, "the drag wrote");

    harness.state_mut().open(&other);
    settle(&mut harness, &mut view, &gpu, &painter);
    for step in 6..=10 {
        harness.hover_at(from.lerp(to, step as f32 / 10.0));
        harness.step();
    }
    harness.drop_at(to);
    harness.step();
    let original = std::fs::read_to_string(&other).expect("the other copy");
    assert_eq!(text(&harness), original, "nothing of the drag reaches the other timeline");
    // Nor does it turn the copy's pilot, which still starts from its own key at its playhead, frame 0.
    settle(&mut harness, &mut view, &gpu, &painter);
    let start = sapphire_timeline::TimelineDocument::from_ron(&original)
        .expect("reads")
        .camera
        .expect("a camera")
        .keys
        .swap_remove(0);
    assert_eq!(start.at, 0.0);
    let (eye, look_at) = (sapphire_math::Vec3::from(start.eye), sapphire_math::Vec3::from(start.look_at));
    let pilot = harness.state_mut().viewport().pilot().expect("the pilot's view over the copy");
    assert!(
        pilot.eye().distance(eye) < 1e-4,
        "the rest of the press turned it: {} against {eye}",
        pilot.eye()
    );
    assert!(pilot.focus.distance(look_at) < 1e-4, "{} against {look_at}", pilot.focus);
    harness.state_mut().open(&path);
    harness.run_steps(1);
    assert!(!harness.state().current().expect("the gate").in_gesture(), "its gesture closed as it went");
    assert_eq!(text(&harness), dragged, "what it moved stays");
    harness.state_mut().run(Command::Undo).expect("undone");
    assert_eq!(text(&harness), added, "one undo for the drag");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Another timeline shown while piloting (M6 T16b): with Pilot on over the court gate's warden at frame 200, opening
/// the square's look starts the pilot again from that timeline's own key at its playhead (frame 0, its first), not
/// from the ward's view, and the frame shows it.
#[test]
#[ignore = "needs a GPU and a cook"]
fn another_timeline_opened_while_piloting_starts_from_its_own_key() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (dir, path) = court_gate_copy("pilot_switch");
    let mut harness = timeline_harness_on(&painter, &path);
    let mut view = StageView::default();
    harness.state_mut().scrub_to(200);
    harness.state_mut().run(Command::PilotCamera(true)).expect("piloting");
    settle(&mut harness, &mut view, &gpu, &painter);
    let ward = harness.state_mut().viewport().pilot().expect("the pilot's view over the gate");

    harness.state_mut().run(Command::Open(square_look_path())).expect("the square's look opens");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert!(harness.state().piloting(), "still piloting");
    let text = std::fs::read_to_string(square_look_path()).expect("the square's look");
    let keys =
        sapphire_timeline::TimelineDocument::from_ron(&text).expect("reads").camera.expect("a camera").keys;
    let held = &keys[0];
    assert_eq!(held.at, 0.0, "its first key is on frame 0");
    let (eye, look_at) = (sapphire_math::Vec3::from(held.eye), sapphire_math::Vec3::from(held.look_at));
    assert!(ward.eye().distance(eye) > 10.0, "the ward's view is elsewhere: {}", ward.eye());
    let pilot = harness.state_mut().viewport().pilot().expect("the pilot's view over the square");
    assert!(pilot.eye().distance(eye) < 1e-4, "{} against {eye}", pilot.eye());
    assert!(pilot.focus.distance(look_at) < 1e-4, "{} against {look_at}", pilot.focus);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let seen = pilot_frame_camera(&mut view, pixels);
    assert!(seen.position.distance(eye) < 1e-4, "the frame's is the key's: {}", seen.position);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The look-at of the camera key the test added to the court gate, its fourth, in `text`.
fn moved_back(text: &str) -> [f32; 3] {
    let value = sapphire_timeline::TimelineDocument::from_ron(text).expect("reads");
    value.camera.expect("a camera").keys[3].look_at
}

/// What the sequencer costs against the editor's frame: a pass with its pane in front, Play's frames, and a scrub
/// back, which stands a fresh stage and plays to the playhead.
#[test]
#[ignore = "needs a GPU and a cook, and prints costs"]
fn what_the_sequencer_costs() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = timeline_harness(&painter, (1500.0, 960.0), 2.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let frames = 120;
    let time = |harness: &mut Harness<'_, Editor>, view: &mut StageView, act: &dyn Fn(&mut Editor, usize)| {
        let (mut passes, mut all) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
        for at in 0..frames {
            act(harness.state_mut(), at);
            let started = Stopwatch::start();
            harness.step();
            passes.push(started.elapsed());
            view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
            drop(painter.paint_only(harness));
            gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("polls");
            all.push(started.elapsed());
        }
        passes.sort();
        all.sort();
        let pick = |times: &[Duration]| (times[frames / 2], times[frames * 99 / 100], times[frames - 1]);
        (pick(&passes), pick(&all))
    };
    let (pass, idle) = time(&mut harness, &mut view, &|_, _| {});
    println!("a timeline, nothing changing: the pass {pass:?}, the frame {idle:?} (median, p99, worst)");
    let (pass, forward) = time(&mut harness, &mut view, &|editor, at| editor.scrub_to(at as u32 + 1));
    println!("scrubbing forward a frame a pass: the pass {pass:?}, the frame {forward:?}");
    harness.state_mut().scrub_to(239);
    harness.step();
    view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    for back in [200, 120, 0] {
        harness.state_mut().scrub_to(back);
        harness.step();
        let started = Stopwatch::start();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        println!("a scrub back to frame {back}, a fresh stage and the frames to it: {:?}", started.elapsed());
    }
}

// The screen panel (M3 E5).

/// An editor on the game's screen `content/ui/<stem>.ui.ron`, with the viewport's tab in front, its paths reading
/// the screen's sample model, which its goldens show.
fn screen_harness(painter: &Painter, stem: &str, size: (f32, f32), scale: f32) -> Harness<'static, Editor> {
    let file = root().join(format!("content/ui/{stem}.ui.ron"));
    let options = Options { file: Some(file), content: Some(cook()), link: None, pipeline: None, game: None };
    let mut editor = Editor::new(options);
    editor.shell_mut().open(Pane::Viewport);
    harness_on(painter, editor, size, scale)
}

/// A committed golden, as RGBA.
fn golden(name: &str) -> Image {
    let path = root().join(format!("tests/golden/{name}.metal.png"));
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).expect("the golden")));
    let mut reader = decoder.read_info().expect("a png");
    let mut buffer = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut buffer).expect("its pixels");
    let pixels = match info.color_type {
        png::ColorType::Rgba => buffer[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => {
            buffer[..info.buffer_size()].chunks(3).flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255]).collect()
        }
        other => panic!("{name}: {other:?}"),
    };
    Image { width: info.width, pixels }
}

/// The largest difference of a channel between two frames of one size, and how many pixels differ at all.
fn against(frame: &Image, other: &Image) -> (u8, usize) {
    assert_eq!((frame.width, frame.pixels.len()), (other.width, other.pixels.len()), "one size");
    let (mut most, mut count) = (0, 0);
    for (a, b) in frame.pixels.chunks(4).zip(other.pixels.chunks(4)) {
        let difference = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
        most = most.max(difference);
        count += usize::from(difference > 0);
    }
    (most, count)
}

/// What a golden of the game's screens calls an aspect.
fn golden_aspect(aspect: Aspect) -> &'static str {
    match aspect {
        Aspect::Standard => "tablet",
        Aspect::Wide => "wide",
        Aspect::Ultrawide => "ultrawide",
    }
}

/// How far a screen's preview may stand from its committed Metal golden, which an M5 took, inside a 3D inset (M3
/// U6): the largest difference of a channel and how many pixels may differ. Outside an inset nothing may: a screen's
/// text and panels draw to the pixel on every Metal device seen. An inset shades the character in 3D, which another
/// GPU draws a code value apart on a few pixels: on CI's Apple Paravirtual device (the nightly run 49481128722,
/// 2026-12-15) the pane's previews of all six character screens differed from these goldens by 3 pixels at 1 code
/// value, as its log says, and the sandbox's own captures of them by the same: the sandbox's 18, each in the inset, on
/// the character's skin and hair. All 24 flat screens matched to the pixel there, the sandbox's and the pane's. So
/// that spread is allowed in an inset, with room for a few pixels more, and nowhere else.
const INSET_SPREAD: (u8, usize) = (1, 8);

/// Where the insets the screens over `view`'s stage last showed lie in its frame, `width` pixels wide: left, top,
/// right and bottom in pixels, each widened to whole pixels.
fn inset_pixels(view: &mut StageView, width: u32) -> Vec<[u32; 4]> {
    let stage = view.stage().expect("stood");
    let Some(stack) = &stage.show.screen else { return Vec::new() };
    (0..stack.len())
        .map(|index| stack.tree(index))
        .flat_map(|tree| {
            let per_point = width as f32 / tree.size().x;
            tree.insets().map(move |shot| {
                let rect = tree.screen_rect(shot.node);
                let (min, max) = (rect.min * per_point, rect.max * per_point);
                [min.x.floor() as u32, min.y.floor() as u32, max.x.ceil() as u32, max.y.ceil() as u32]
            })
        })
        .collect()
}

/// [`against`] each side of `insets`: the largest difference of a channel and how many pixels differ outside them,
/// then the same within them.
fn against_beside(frame: &Image, other: &Image, insets: &[[u32; 4]]) -> ((u8, usize), (u8, usize)) {
    assert_eq!((frame.width, frame.pixels.len()), (other.width, other.pixels.len()), "one size");
    let (mut outside, mut inside) = ((0, 0), (0, 0));
    for (at, (a, b)) in frame.pixels.chunks(4).zip(other.pixels.chunks(4)).enumerate() {
        let (x, y) = (at as u32 % frame.width, at as u32 / frame.width);
        let within = insets
            .iter()
            .any(|&[left, top, right, bottom]| (left..right).contains(&x) && (top..bottom).contains(&y));
        let side: &mut (u8, usize) = if within { &mut inside } else { &mut outside };
        let difference = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
        side.0 = side.0.max(difference);
        side.1 += usize::from(difference > 0);
    }
    (outside, inside)
}

/// Each of the game's screens at each of the pane's three aspects, in English and in Japanese, is what the sandbox's
/// capture of it at that size is (`--ui-plain --ui-game <screen>`): the committed Metal golden, to the pixel outside
/// the character's inset and within the devices' spread in it ([`INSET_SPREAD`]). The title draws its name from the
/// display face's field (M3 U8), and the character screen shows the character in its inset (M3 U6). The pane shows
/// the frame whole, its shape kept. Opening a screen built what it draws through, and changing aspect or language
/// builds nothing more.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_screen_shows_what_its_golden_does() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut differing = Vec::new();
    for stem in ["title", "pause", "settings", "character", "dialogue"] {
        let mut harness = screen_harness(&painter, stem, (1200.0, 700.0), 1.0);
        let mut view = StageView::default();
        let mut built = None;
        for language in ["en", "ja"] {
            for aspect in Aspect::ALL {
                let name = format!("game-{stem}-{}-{language}", golden_aspect(aspect));
                harness.state_mut().preview_at(aspect);
                harness.state_mut().preview_in(language);
                settle(&mut harness, &mut view, &gpu, &painter);
                assert_eq!(harness.state_mut().viewport().note(), None, "{name}");
                let frame = read_texture(&gpu, view.frame().expect("drawn"));
                // A screen on a flat color has few colours: the golden says what it is.
                keep(&frame, &name);
                let insets = inset_pixels(&mut view, frame.width);
                assert!(stem != "character" || !insets.is_empty(), "{name}: the character shows in an inset");
                let (outside, inside) = against_beside(&frame, &golden(&name), &insets);
                let all = frame.pixels.len() / 4;
                println!(
                    "{name}: {} of {all} pixels differ from the golden outside its insets {insets:?}, by at most {}; {} \
                     within, by at most {}",
                    outside.1, outside.0, inside.1, inside.0
                );
                if outside != (0, 0) || inside.0 > INSET_SPREAD.0 || inside.1 > INSET_SPREAD.1 {
                    differing.push(name.clone());
                }
                let shown = harness.state_mut().viewport().frame_rect().expect("shown");
                let (width, height) = aspect.size();
                let ratio = (shown.width() / shown.height()) / (width as f32 / height as f32);
                assert!((ratio - 1.0).abs() < 0.01, "{name}: shown whole, its shape kept ({shown:?})");
                let stage = view.stage().expect("stood");
                let pipelines = stage.renderer.stats().pipelines;
                assert_eq!(pipelines.first_use_builds, 0, "{name}: {}", stage.renderer.first_use_report());
                assert_eq!(*built.get_or_insert(pipelines), pipelines, "{name}: nothing more's built");
            }
        }
    }
    assert_eq!(differing, Vec::<String>::new(), "each preview is its capture, within the device's spread");
}

/// An edit of the screen's document shows in the preview as the document reads, with nothing loaded or built, and
/// undo shows what was there to the pixel. A value typed in for a path the screen reads shows too: the language
/// row's key, which names the language in its own words.
#[test]
#[ignore = "needs a GPU and a cook"]
fn an_edit_shows_in_the_preview() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = screen_harness(&painter, "settings", (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let before = read_texture(&gpu, view.frame().expect("drawn"));
    let opened = view.stage().expect("stood").renderer.stats().pipelines;

    let id = harness.state().current().expect("open").id();
    let gap: PropertyPath = "nodes[1].layout.gap".parse().expect("a path");
    let document = harness.state_mut().documents_mut().get_mut::<UiDocument>(id).expect("a screen");
    document.set_text("an edit", &gap, "24.0").expect("taken");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None);
    let edited = read_texture(&gpu, view.frame().expect("drawn"));
    let (_, moved) = against(&edited, &before);
    println!("a wider gap moves {moved} pixels");
    assert!(moved > 1000, "the edit shows: {moved} pixels differ");
    assert_eq!(view.stage().expect("stood").renderer.stats().pipelines, opened, "an edit built nothing");

    harness.state_mut().undo();
    settle(&mut harness, &mut view, &gpu, &painter);
    let undone = read_texture(&gpu, view.frame().expect("drawn"));
    assert_eq!(against(&undone, &before), (0, 0), "undo shows what was there");

    assert!(harness.state_mut().set_stand_in("language", StandIn::Text("settings-language-ja".to_owned())));
    settle(&mut harness, &mut view, &gpu, &painter);
    let typed = read_texture(&gpu, view.frame().expect("drawn"));
    let (_, changed) = against(&typed, &before);
    assert!(changed > 0, "a typed value shows");
    assert_eq!(view.stage().expect("stood").renderer.stats().pipelines, opened, "and builds nothing");
}

/// A copy of the game's screen `stem` in a folder of the test's own with its model file `model` beside it, its text as
/// `written` makes it, and an editor on it over the cook at `content`, the viewport's tab in front.
fn screen_copy(
    painter: &Painter,
    (stem, model): (&str, &str),
    content: PathBuf,
    written: impl Fn(String) -> String,
) -> (PathBuf, Harness<'static, Editor>) {
    // Outside the repository, whose own screen has the copy's ID.
    let dir = std::env::temp_dir().join(format!("sapphire_editor_{stem}_copy_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let screen = format!("{stem}.ui.ron");
    for file in [screen.as_str(), &format!("{screen}.meta"), model] {
        std::fs::copy(root().join("content/ui").join(file), dir.join(file)).expect("copied");
    }
    let file = dir.join(screen);
    let text = std::fs::read_to_string(&file).expect("the copy");
    std::fs::write(&file, written(text)).expect("written");
    let mut editor = Editor::new(Options {
        file: Some(file),
        content: Some(content),
        link: None,
        pipeline: None,
        game: None,
    });
    editor.shell_mut().open(Pane::Viewport);
    (dir, harness_on(painter, editor, (1200.0, 700.0), 1.0))
}

/// Sets `field` of the current screen's node called `name`.
fn set_in_node(harness: &mut Harness<'_, Editor>, name: &str, field: &str, value: &str) {
    let id = harness.state().current().expect("open").id();
    let document = harness.state_mut().documents_mut().get_mut::<UiDocument>(id).expect("a screen");
    let nodes = &document.value().expect("reads").nodes;
    let node = nodes.iter().position(|node| node.name == name).expect("the node");
    let path: PropertyPath = format!("nodes[{node}].{field}").parse().expect("a path");
    document.set_text("an edit", &path, value).expect("taken");
}

/// A screen that reads a path its model file doesn't have is refused, and shows once the file has it, with no other
/// edit of the document.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_screen_its_model_refused_shows_once_the_model_has_the_path() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let (dir, mut harness) = screen_copy(&painter, ("settings", "menu.model.ron"), cook(), |text| text);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None);
    let before = read_texture(&gpu, view.frame().expect("drawn"));

    // The preview has no value for the path, so the row says its own key's words, which change with it.
    set_in_node(&mut harness, "language-value", "text?.key", "\"settings-language-ja\"");
    set_in_node(&mut harness, "language-value", "text?.key_from?.path", "\"tongue\"");
    settle(&mut harness, &mut view, &gpu, &painter);
    let note = harness.state_mut().viewport().note().map(str::to_owned);
    assert!(note.as_deref().is_some_and(|note| note.contains("tongue")), "{note:?}");

    let model = dir.join("menu.model.ron");
    let had = std::fs::read_to_string(&model).expect("the model");
    let field = "(path: \"language\", kind: Text),";
    let has = had.replacen(field, &format!("{field} (path: \"tongue\", kind: Text),"), 1);
    assert_ne!(has, had);
    std::fs::write(&model, has).expect("an outside edit");
    harness.state_mut().poll(10.0);
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "the model has the path now");
    let after = read_texture(&gpu, view.frame().expect("drawn"));
    let (_, moved) = against(&after, &before);
    assert!(moved > 0, "the screen shows as it is now");
    drop((harness, view));
    let _ = std::fs::remove_dir_all(dir);
}

/// An inset given to a screen that opened with none shows the character, as the same screen opened with it does.
#[test]
#[ignore = "needs a GPU and a cook"]
fn an_inset_added_to_a_screen_shows_the_character() {
    const INSET: &str = "(inset: 0, look_at: 1.0, distance: 4.4, backdrop: (0.06, 0.08, 0.2))";

    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let without = |text: String| {
        let cut = text.replacen(&format!("inset: {INSET},"), "", 1);
        assert_ne!(cut, text, "the character screen has an inset");
        cut
    };
    let (dir, mut harness) = screen_copy(&painter, ("character", "character.model.ron"), cook(), without);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None);

    set_in_node(&mut harness, "showcase", "inset", &format!("Some({INSET})"));
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None);
    let edited = read_texture(&gpu, view.frame().expect("drawn"));
    let insets = inset_pixels(&mut view, edited.width);
    assert_eq!(insets.len(), 1);
    let pipelines = view.stage().expect("stood").renderer.stats().pipelines;
    assert_eq!(pipelines.first_use_builds, 0, "{}", view.stage().expect("stood").renderer.first_use_report());

    let mut fresh = StageView::default();
    settle(&mut harness, &mut fresh, &gpu, &painter);
    let opened = read_texture(&gpu, fresh.frame().expect("drawn"));
    let (outside, inside) = against_beside(&edited, &opened, &insets);
    println!("an inset added: {outside:?} differ outside it, {inside:?} within");
    assert_eq!(outside, (0, 0));
    assert!(inside.0 <= INSET_SPREAD.0 && inside.1 <= INSET_SPREAD.1, "{inside:?}");
    drop((harness, view, fresh));
    let _ = std::fs::remove_dir_all(dir);
}

/// Cooks the English strings of the cook at `cook` again with `old` as `new`, of the same length.
fn recook_english(cook: &Path, old: &str, new: &str) {
    use sapphire_assets::pack::{self, Codec, PackAsset, PackReader};
    assert_eq!(old.len(), new.len(), "a table's spans are bytes");
    let path = cook.join(pack::file_name("loc"));
    let bytes = std::fs::read(&path).expect("the strings");
    let reader = PackReader::new(&bytes).expect("a pack");
    let mut changed = 0;
    let assets = reader.toc().entries().iter().map(|entry| {
        let mut table = reader.read(entry.id).expect("a table").to_vec();
        if entry.id == sapphire_stage::content::LOCALES[0] {
            while let Some(at) = table.windows(old.len()).position(|window| window == old.as_bytes()) {
                table[at..at + old.len()].copy_from_slice(new.as_bytes());
                changed += 1;
            }
        }
        let needs = reader.toc().dependencies(entry).to_vec();
        PackAsset::encode(entry.id, entry.kind, Codec::Lz4, &table, needs, 1).expect("an asset")
    });
    let packed = pack::write_pack(assets.collect()).expect("a pack");
    assert!(changed > 0, "the strings say `{old}`");
    std::fs::write(&path, packed).expect("written");
    release_too(cook, "loc");
}

/// A cook that lands with a string changed shows it in the screen's preview. One that lands while the document is
/// refused leaves the strings that showed, and the document mended brings the cook's in.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_cooks_new_strings_show_on_the_screen() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    // In a folder of its own, since the viewport keeps a lock beside the cook.
    let cooks = std::env::temp_dir().join(format!("sapphire_editor_strings_cook_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cooks);
    let content = cooks.join("desktop");
    copy_folder(&cook(), &content);
    let of = ("settings", "menu.model.ron");
    let (dir, mut harness) = screen_copy(&painter, of, content.clone(), |text| text);
    harness.state_mut().cook_with(Box::new(LandsAtOnce));
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let says = |view: &mut StageView| {
        let screen = view.stage().expect("stood").show.screen.as_ref().expect("a screen");
        screen.text("settings-title").to_owned()
    };
    assert_eq!(says(&mut view), "Settings");
    let before = read_texture(&gpu, view.frame().expect("drawn"));

    recook_english(&content, "Settings", "Adjusted");
    save_gap(&mut harness, "8.5");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state().cooks_landed(), 1);
    assert_eq!(harness.state_mut().viewport().note(), None);
    assert_eq!(says(&mut view), "Adjusted");
    assert_eq!(view.stands(), 1, "the stage took the cook");
    let after = read_texture(&gpu, view.frame().expect("drawn"));
    assert!(against(&after, &before).1 > 100, "the title draws the new string");

    // The document reads a path the model lacks when the next cook lands: the old strings stay under the note until
    // the document's mended, and then the cook's show.
    recook_english(&content, "Adjusted", "Selected");
    set_in_node(&mut harness, "language-value", "text?.key_from?.path", "\"tongue\"");
    save_gap(&mut harness, "8.0");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state().cooks_landed(), 2);
    let note = harness.state_mut().viewport().note().map(str::to_owned);
    assert!(note.as_deref().is_some_and(|note| note.contains("tongue")), "{note:?}");
    assert_eq!(says(&mut view), "Adjusted");
    set_in_node(&mut harness, "language-value", "text?.key_from?.path", "\"language\"");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None);
    assert_eq!(says(&mut view), "Selected");
    drop((harness, view));
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(cooks);
}

/// Sets the settings panel's gap and saves, which asks for a cook, and lands it.
fn save_gap(harness: &mut Harness<'_, Editor>, gap: &str) {
    set_in_node(harness, "panel", "layout.gap", gap);
    let save = Script::parse("(version: 1, commands: [Save])").expect("a script");
    harness.state_mut().run_script(&save).expect("saves");
    harness.state_mut().finish_cooks();
}

/// What the screen pane and its preview cost against the editor's frame: a pass of egui, the stage's frame and
/// egui's paint, with the GPU's share waited for; at rest, and with the document edited every frame.
#[test]
#[ignore = "needs a GPU and a cook, and prints costs"]
fn what_the_screen_panel_costs() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = screen_harness(&painter, "settings", (1500.0, 960.0), 2.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let id = harness.state().current().expect("open").id();
    let gap: PropertyPath = "nodes[1].layout.gap".parse().expect("a path");
    let frames = 300;
    let time = |harness: &mut Harness<'_, Editor>, view: &mut StageView, edit: bool| {
        let (mut passes, mut all) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
        for at in 0..frames {
            if edit {
                let document =
                    harness.state_mut().documents_mut().get_mut::<UiDocument>(id).expect("a screen");
                let gap_now = if at % 2 == 0 { "24.0" } else { "8.0" };
                document.set_text("an edit", &gap, gap_now).expect("taken");
            }
            let started = Stopwatch::start();
            harness.step();
            passes.push(started.elapsed());
            view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
            drop(painter.paint_only(harness));
            gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("polls");
            all.push(started.elapsed());
        }
        passes.sort();
        all.sort();
        let pick = |times: &[Duration]| (times[frames / 2], times[frames * 99 / 100], times[frames - 1]);
        (pick(&passes), pick(&all))
    };
    harness.state_mut().shell_mut().open(Pane::Screen);
    let (pass, idle) = time(&mut harness, &mut view, false);
    println!(
        "a screen at rest, its pane in front: the pass {pass:?}, the frame {idle:?} (median, p99, worst)"
    );
    let (pass, editing) = time(&mut harness, &mut view, true);
    println!("an edit every frame, a new tree and a frame each: the pass {pass:?}, the frame {editing:?}");
    assert_eq!(view.stage().expect("stood").renderer.stats().pipelines.first_use_builds, 0);
}

const LOOKDEV_DAY: &str = include_str!("../../../content/lookdev/lookdev_day.ron");
/// Between the afternoon's key and the golden hour's (`keys[6]`), so an edit of the golden hour's key shows in the
/// blend.
const LOOK_HOUR: f32 = 17.5;
/// Longer than the look-dev stage's renderer takes to build off the frame from a cold pipeline cache, at any tier:
/// the look pane's tests settle until what's building lands, never for a count of passes.
const MOST_SETTLE: Duration = Duration::from_secs(600);

/// An editor on `day`, with the viewport's tab in front: the look pane's.
fn look_harness(painter: &Painter, day: &Path) -> Harness<'static, Editor> {
    let options =
        Options { file: Some(day.to_owned()), content: Some(cook()), link: None, pipeline: None, game: None };
    let mut editor = Editor::new(options);
    editor.shell_mut().open(Pane::Viewport);
    harness_on(painter, editor, (1200.0, 700.0), 1.0)
}

/// A folder of its own for a look pane test, with `text` in it as `town_day.ron`.
fn look_day(name: &str, text: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let day = dir.join("town_day.ron");
    std::fs::write(&day, text).expect("a day");
    day
}

/// The town's look with `text` as its day, as the pane lays a complete day over the look-dev town.
fn day_look(text: &str) -> TownLook {
    TownLook { day: TodTimeline::from_ron(text).expect("a day"), ..TownLook::default() }
}

/// The frames the editor's window lets the CPU draw ahead of the GPU: its FIFO surface asks for a frame latency of 2
/// (`sapphire_rhi`'s `surface.rs`), so taking a third frame waits for the first to finish.
const FRAMES_AHEAD: usize = 2;

/// A run of the window's frames with no window: after each frame, the GPU is waited for down to [`FRAMES_AHEAD`]
/// frames, as the window's surface holds it. Without it a test's frames run as far ahead of the GPU as the CPU
/// outpaces it, which no window does, and what the pane reads back a few frames late (eye adaptation's reading) may
/// not have landed when its sixteen still frames end: on CI's Apple Paravirtual GPU (the nightly run 49481128722,
/// 2026-12-15) `the_weather_panes_switch_turns_eye_adaptation_on` found no reading with the switch on. A GPU kept
/// about two seconds a frame behind on an M5 does the same without this pace, and reads frame 13 of 16 with it.
#[derive(Default)]
struct WindowPace {
    in_flight: std::collections::VecDeque<wgpu::SubmissionIndex>,
}

impl WindowPace {
    /// After a frame: everything submitted so far is its, and the oldest frame past [`FRAMES_AHEAD`] is waited for.
    fn frame(&mut self, gpu: &GpuContext) {
        self.in_flight.push_back(gpu.queue().submit([]));
        while self.in_flight.len() > FRAMES_AHEAD {
            let index = self.in_flight.pop_front().expect("a frame in flight");
            gpu.device()
                .poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: None })
                .expect("the GPU finishes a frame");
        }
    }
}

/// Passes and engine frames as a window runs them, at its pace ([`WindowPace`]), until the look pane has settled:
/// until whatever builds off the frame (a tier's renderer, its history's new start, what a new look draws) has landed
/// and the frames after it have drawn, however many passes that takes, within [`MOST_SETTLE`]. The pass after is what
/// shows.
fn settle_look(
    harness: &mut Harness<'_, Editor>,
    view: &mut StageView,
    gpu: &Arc<GpuContext>,
    painter: &Painter,
) {
    let waited = Stopwatch::start();
    let mut pace = WindowPace::default();
    loop {
        harness.step();
        view.draw(gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        pace.frame(gpu);
        if !harness.state_mut().viewport().is_settling() {
            harness.step();
            view.draw(gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
            pace.frame(gpu);
            return;
        }
        assert!(
            waited.elapsed() < MOST_SETTLE,
            "the look pane never settled: {:?}",
            harness.state_mut().viewport().look_status()
        );
    }
}

/// What `stage` built on a frame's thread at first use, built on it at all after its first frame, and waited on:
/// none of them, for a stage that builds everything off the frame.
fn builds_on_frames(stage: &Stage) -> (u32, u32, u32) {
    let pipelines = stage.renderer.stats().pipelines;
    (pipelines.first_use_builds, pipelines.frame_thread_builds, pipelines.frame_waits)
}

/// What a plain look-dev capture of `look` draws at `tier` and `hour`, at `size`: the hero shot of the typed stand
/// ([`lookdev::stand`]), which `sapphire_sandbox --look-dev hero --day <file> --capture` stands too, to the pixel
/// (the sandbox's `look_dev` test). It builds nothing on a frame.
fn look_capture(
    gpu: &Arc<GpuContext>,
    look: &TownLook,
    (tier, hour): (TierId, f32),
    size: (u32, u32),
) -> Image {
    let host = host();
    let desc =
        LookDevDesc::new(&host, gpu, (Shot::Hero, tier, hour), look.clone(), game_combat::playable::KIND);
    let mut stage = lookdev::stand(&host, Arc::clone(gpu), desc).expect("the typed stand");
    assert_eq!(stage.quality.active().id, tier);
    let pixels = lookdev::capture(&mut stage, size, SETTLING_FRAMES).expect("its capture");
    assert_eq!(builds_on_frames(&stage), (0, 0, 0), "a capture: {}", stage.renderer.first_use_report());
    Image { width: size.0, pixels }
}

/// Two plain look-dev captures of one day agree to within this at any tier: of 24 pairs at each over two runs
/// ([`how_far_two_look_dev_captures_agree`]), 8 differed at Desktop-High, by up to two codes in up to 6 pixels, 6
/// at Desktop-Low, by up to two codes in up to 4, and none at either mobile tier; more often than the viewport's
/// fight stage, which [`assert_runs_agree`] holds. They did before the pane: on the stage with no look handed, as it
/// stood before, 2 of 12 pairs differed at Desktop-High, by one code in up to 12 pixels, and 2 at Desktop-Low, by up
/// to two codes in up to 6; with a single frame, none at any tier, so temporal AA's history carries what lands
/// during a capture's frames. The look pane's comparisons are held to it: twice the most codes and twice the most
/// pixels seen on either path (a run under load has since shown 3 codes in 9 pixels).
fn assert_look_runs_agree(most: u8, count: usize, name: &str) {
    assert!(look_runs_agree(most, count, name), "{name}: {count} pixels differ, by up to {most}");
}

/// Whether two look-dev captures that differ by `most` codes in `count` pixels agree ([`assert_look_runs_agree`]).
fn look_runs_agree(most: u8, count: usize, name: &str) -> bool {
    agrees(most, count, name, (4, 24))
}

/// The look pane, settled, against a plain look-dev capture of `look` at its tier and hour and its size: the
/// largest difference of a channel and how many pixels differ, held to what two look-dev captures of one day agree
/// to ([`assert_look_runs_agree`]: most often none). Its stage built nothing on a frame, at the tier asked for, with
/// nothing in the pane to say.
fn look_against(
    parts: (&mut Harness<'_, Editor>, &mut StageView, &Arc<GpuContext>, &Painter),
    look: &TownLook,
    name: &str,
) -> (u8, usize) {
    let at = parts.0.state().look_view();
    stage_against(parts, (at.tier, at.hour), look, name)
}

/// A look-dev pane, settled, against a plain look-dev capture of `look` at `tier` and `hour`, the pane's: what
/// [`look_against`] holds the look pane to, and the weather pane (M6 Y8).
fn stage_against(
    (harness, view, gpu, painter): (&mut Harness<'_, Editor>, &mut StageView, &Arc<GpuContext>, &Painter),
    (tier, hour): (TierId, f32),
    look: &TownLook,
    name: &str,
) -> (u8, usize) {
    settle_look(harness, view, gpu, painter);
    let status = harness.state_mut().viewport().look_status().map(str::to_owned);
    let stage = view.look_stage().expect("the look-dev stage");
    assert_eq!(stage.quality.active().id, tier, "{name}: {status:?}");
    // The world's effects play at the tier's row, as stood and as the tier picker changes it (M6 N10).
    assert_eq!(stage.scene.world_effects_mut().budget(), world_budget(tier), "{name}");
    assert_eq!(builds_on_frames(stage), (0, 0, 0), "{name}: {}", stage.renderer.first_use_report());
    // A still preview settles eye adaptation and the lens flares on each frame it draws, on every tier, with eye
    // adaptation's preview or without (M6 V10b).
    assert!(stage.renderer.stats().post.settled, "{name}: its last frame didn't settle");
    assert_eq!(harness.state_mut().viewport().note(), None, "{name}");
    let shell = painter.paint(gpu, harness);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, size) = on_pixels(rect, 1.0);
    let frame = look_capture(gpu, look, (tier, hour), size);
    is_a_picture(&frame, &format!("look_{name}"));
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!(
        "{name} ({status:?}): {count} of {all} pixels differ from a look-dev capture, by at most {most}"
    );
    assert_look_runs_agree(most, count, name);
    (most, count)
}

/// The look pane stood on a day as saved and settled, then changed with its stage up (M6 T15a): another hour, an
/// edit saved, and an unsaved edit's two sides, B and then A. Each, settled, draws what a plain look-dev capture of
/// that day at that hour does, to the pixel, and so does each of the other tiers after them, each a change in place
/// built off the frame. The pane stands the capture's stage by its one path ([`lookdev::stand`]), hands it each
/// change as a value, and once it holds still starts its history again as a capture's does. Nothing in it builds a
/// pipeline on a frame or waits on one, its history's new starts and tier changes included (their builds count in
/// its renderer's). To the pixel means as two look-dev captures of one day agree: most often exactly, and now and
/// then by a code or two in a few pixels ([`assert_look_runs_agree`]), which a pane's comparison can't beat; so two
/// captures of the day are held to that too, and the counts are printed.
#[test]
#[ignore = "needs a GPU and a cook"]
fn the_look_pane_draws_a_look_dev_capture_after_each_live_change_at_every_tier() {
    let gpu = device();
    let day = look_day("look_pane", LOOKDEV_DAY);
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &day);
    let mut view = StageView::default();
    let shipped = day_look(LOOKDEV_DAY);
    let mut apart = Vec::new();
    let mut against =
        |harness: &mut Harness<'_, Editor>, view: &mut StageView, look: &TownLook, name: &str| {
            apart.push((name.to_owned(), look_against((harness, view, &gpu, &painter), look, name)));
        };
    // Stood on the day as saved, at the pane's own hour, and settled before anything changes.
    assert_eq!(harness.state().look_view().hour, 13.0);
    against(&mut harness, &mut view, &shipped, "stood");
    assert_eq!(view.stands(), 1);
    harness.state_mut().run(Command::LookHour(LOOK_HOUR)).expect("an hour");
    against(&mut harness, &mut view, &shipped, "an_hour");
    // A key edited and saved with the stage up: the golden hour's exposure, which the blend at 17.5 shows.
    let edit = r#"(version: 1, commands: [Begin("edit a key"),
        SetProperty(path: "keys[6].exposure?", value: "0.6"), End, Save])"#;
    harness.state_mut().run_script(&Script::parse(edit).expect("a script")).expect("runs");
    let saved_text = std::fs::read_to_string(&day).expect("saved");
    assert!(saved_text.contains("exposure: 0.6,"), "saved");
    let saved = day_look(&saved_text);
    against(&mut harness, &mut view, &saved, "saved");
    // An edit left unsaved: B is the document as edited, A as saved.
    let unsaved = r#"(version: 1, commands: [Begin("edit a key"),
        SetProperty(path: "keys[6].exposure?", value: "1.2"), End])"#;
    harness.state_mut().run_script(&Script::parse(unsaved).expect("a script")).expect("runs");
    let edited = day_look(&saved_text.replace("exposure: 0.6,", "exposure: 1.2,"));
    assert_eq!(harness.state().look_view().side, Side::Edited);
    against(&mut harness, &mut view, &edited, "edited_b");
    harness.state_mut().run(Command::Compare(Side::Saved)).expect("A");
    against(&mut harness, &mut view, &saved, "saved_a");
    // The saved day at every other tier, each a change in place, built off the frame; then at each, another hour,
    // a live change whose history starts again at that tier, as at Desktop-High.
    for (tier, hour) in
        [(TierId::DesktopLow, 16.0), (TierId::MobileHigh, LOOK_HOUR), (TierId::MobileLow, 16.0)]
    {
        harness.state_mut().run(Command::LookTier(tier)).expect("a tier");
        against(&mut harness, &mut view, &saved, tier.key());
        harness.state_mut().run(Command::LookHour(hour)).expect("an hour");
        against(&mut harness, &mut view, &saved, &format!("{}_at_{hour}", tier.key()));
    }
    assert_eq!(view.stands(), 1, "every change was handed to the stage it stood");
    // Two captures of one day agree as two captures of any scene do, or a pane's agreeing with one proves nothing.
    let (one, two) = (
        look_capture(&gpu, &saved, (TierId::DesktopHigh, LOOK_HOUR), (480, 270)),
        look_capture(&gpu, &saved, (TierId::DesktopHigh, LOOK_HOUR), (480, 270)),
    );
    let (most, count, _) = differences(&one, &two, egui::Rect::ZERO, 1.0, 0);
    println!("{apart:?}; two captures differ in {count} pixels, by at most {most}");
    assert_look_runs_agree(most, count, "two captures of one day");
}

/// A plain look-dev capture at `tier` and [`LOOK_HOUR`], its town on `look` or, with `None`, on its own as the
/// stage stood before the look pane (`--look-dev hero` with no `--day`), drawn over `frames` frames.
fn plain_capture(gpu: &Arc<GpuContext>, look: Option<&TownLook>, tier: TierId, frames: u32) -> Image {
    let host = host();
    let mut desc = LookDevDesc::new(
        &host,
        gpu,
        (Shot::Hero, tier, LOOK_HOUR),
        look.cloned().unwrap_or_default(),
        game_combat::playable::KIND,
    );
    desc.look = look.cloned();
    let mut stage = lookdev::stand(&host, Arc::clone(gpu), desc).expect("the typed stand");
    let pixels = lookdev::capture(&mut stage, (725, 335), frames).expect("its capture");
    assert_eq!(builds_on_frames(&stage), (0, 0, 0), "a capture: {}", stage.renderer.first_use_report());
    Image { width: 725, pixels }
}

/// How far two plain look-dev captures of one day agree at each tier, with no pane in it: what the look pane's
/// comparisons can't beat (each pair is held to [`look_runs_agree`] once every pair is taken, and the counts are
/// printed, with the box any pair over it differs in). Three ways: on the look-dev day handed as a look, as
/// the pane hands it; on the town's own, with no look handed, the stage as it stood before this pane; and that with
/// a single frame, no history under it.
///
/// On CI's paravirtual Metal device, its passes waited on in turn (M6 line 76), one pair of 864 differed in six runs
/// of it (2026-12-22): a Desktop-Low pair, 274 pixels by up to 3 codes, in a run of the whole file. The four runs
/// of it alone, 576 pairs, drew every pair alike. What lands during a capture's frames, which temporal AA's history
/// carries, is the likely cause, as before the pane; the box says where the next one lands.
#[test]
#[ignore = "needs a GPU and a cook, and prints how they agree"]
fn how_far_two_look_dev_captures_agree() {
    let gpu = device();
    let day = day_look(LOOKDEV_DAY);
    let rounds = 12;
    let (mut seen, mut over) = (Vec::new(), Vec::new());
    for (way, look, frames) in
        [("a look", Some(&day), SETTLING_FRAMES), ("its own", None, SETTLING_FRAMES), ("one frame", None, 1)]
    {
        for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
            let (mut differing, mut most, mut count) = (0, 0, 0);
            for _ in 0..rounds {
                let one = plain_capture(&gpu, look, tier, frames);
                let two = plain_capture(&gpu, look, tier, frames);
                let (by, pixels, _) = differences(&one, &two, egui::Rect::ZERO, 1.0, 0);
                if !look_runs_agree(by, pixels, tier.key()) {
                    over.push((way, tier.key(), by, pixels, differing_box(&one, &two)));
                }
                differing += usize::from(pixels > 0);
                (most, count) = (most.max(by), count.max(pixels));
            }
            seen.push((way, tier.key(), differing, most, count));
        }
    }
    println!("of {rounds} pairs at each, (way, tier, pairs differing, most by, most pixels): {seen:?}");
    assert!(
        over.is_empty(),
        "pairs over the bound, (way, tier, by, pixels, box (left, top, right, bottom)): {over:?}"
    );
}

/// The smallest box, inclusive, holding every pixel where two images of one size differ, if any does.
fn differing_box(one: &Image, two: &Image) -> Option<(u32, u32, u32, u32)> {
    let height = one.pixels.len() as u32 / 4 / one.width;
    let mut held: Option<(u32, u32, u32, u32)> = None;
    for y in 0..height {
        for x in 0..one.width {
            if one.at(x, y)[..3] != two.at(x, y)[..3] {
                held =
                    Some(held.map_or((x, y, x, y), |(l, t, r, b)| (l.min(x), t.min(y), r.max(x), b.max(y))));
            }
        }
    }
    held
}

/// The look pane on a light rig library, its gameplay rig edited and saved with the stage up, and on a partial
/// day, a biome's, laid over the look-dev day (M6 T15a): each, settled, draws what a plain look-dev capture of that
/// look does, as two captures of one day agree, and what each changes shows: neither is the town's own.
#[test]
#[ignore = "needs a GPU and a cook"]
fn the_look_pane_draws_a_capture_after_a_rig_edit_and_over_a_partial_day() {
    let gpu = device();
    let painter = Painter::new(&gpu, SRGB);
    let own = look_capture(&gpu, &TownLook::default(), (TierId::DesktopHigh, 13.0), (480, 270));
    // A library, its gameplay rig's light from the probes held to less colour, saved with the stage up.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("look_rigs");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let rigs_path = dir.join("town_rigs.ron");
    std::fs::write(&rigs_path, include_str!("../../../content/lookdev/lookdev_light_rigs.ron"))
        .expect("rigs");
    let mut harness = look_harness(&painter, &rigs_path);
    let mut view = StageView::default();
    look_against((&mut harness, &mut view, &gpu, &painter), &TownLook::default(), "rigs");
    let edit = r#"(version: 1, commands: [Begin("edit a rig"),
        SetProperty(path: "rigs[0].rig.gi.max_saturation", value: "0.05"), End, Save])"#;
    harness.state_mut().run_script(&Script::parse(edit).expect("a script")).expect("runs");
    let text = std::fs::read_to_string(&rigs_path).expect("saved");
    let edited = TownLook { rigs: LightRigLibrary::from_ron(&text).expect("rigs"), ..TownLook::default() };
    look_against((&mut harness, &mut view, &gpu, &painter), &edited, "rigs_edited");
    let shown = look_capture(&gpu, &edited, (TierId::DesktopHigh, 13.0), (480, 270));
    let (_, count, _) = differences(&own, &shown, egui::Rect::ZERO, 1.0, 0);
    assert!(count > 24, "the rig edit shows: {count} pixels");
    drop(harness);
    // A cave's partial day, over the look-dev day.
    let cave_text = include_str!("../../../content/looks/biomes/cave_day.ron");
    let cave = look_day("look_cave", cave_text);
    let mut harness = look_harness(&painter, &cave);
    let mut view = StageView::default();
    let partial = TodTimeline::from_ron(cave_text).expect("a day");
    assert!(!partial.is_complete(), "a partial day");
    let over = TownLook { over: Some(partial), ..TownLook::default() };
    look_against((&mut harness, &mut view, &gpu, &painter), &over, "partial");
    let shown = look_capture(&gpu, &over, (TierId::DesktopHigh, 13.0), (480, 270));
    let (_, count, _) = differences(&own, &shown, egui::Rect::ZERO, 1.0, 0);
    assert!(count > 24, "the partial day shows: {count} pixels");
}

/// A live edit that draws what the look before it didn't (M6 T15a): a dry day keyed wet with the stage up. What the
/// wet day draws is declared from the new look and built off the frame, and no frame draws until it's in, so the
/// pane builds no pipeline on a frame and waits on none, and once settled draws what a look-dev capture of the wet
/// day does, as two captures of it agree.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_day_gone_wet_builds_what_it_draws_off_the_frame() {
    let gpu = device();
    assert_eq!(LOOKDEV_DAY.matches("                day_night: ").count(), 10, "a line in each key");
    let dry = LOOKDEV_DAY.replace(
        "                day_night: ",
        "                weather: (wetness: 0.0),\n                day_night: ",
    );
    assert!(!TodTimeline::from_ron(&dry).expect("a day").may_be_wet(), "keyed dry");
    let day = look_day("look_pane_wet", &dry);
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &day);
    let mut view = StageView::default();
    harness.state_mut().run(Command::LookHour(LOOK_HOUR)).expect("an hour");
    settle_look(&mut harness, &mut view, &gpu, &painter);
    let before = view.look_stage().expect("the look-dev stage").renderer.stats().pipelines;
    let wet = r#"(version: 1, commands: [Begin("a shower"),
        SetProperty(path: "keys[6].weather?.wetness", value: "0.8"),
        SetProperty(path: "keys[6].weather?.puddles", value: "0.5"), End])"#;
    harness.state_mut().run_script(&Script::parse(wet).expect("a script")).expect("runs");
    let text =
        harness.state().documents().ids().find_map(|id| {
            harness.state().documents().get::<TodTimeline>(id).map(|day| day.text().to_owned())
        });
    let look = day_look(&text.expect("the day"));
    assert!(look.day.may_be_wet(), "keyed wet");
    let (most, count) = look_against((&mut harness, &mut view, &gpu, &painter), &look, "wet");
    let after = view.look_stage().expect("the look-dev stage").renderer.stats().pipelines;
    println!("what the wet day drew: {before:?} to {after:?}");
    assert!(after.warmed_off_frame > before.warmed_off_frame, "the wet day's pipelines built off the frame");
    println!("wet: {count} pixels differ, by at most {most}");
}

/// A new size starts the look pane's history again (M6 T15a): settled at one size and then another, it draws what
/// a look-dev capture at the new size does, as two captures agree, since a capture at that size starts from nothing.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_new_size_settles_the_look_pane_anew() {
    let gpu = device();
    let day = look_day("look_pane_size", LOOKDEV_DAY);
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &day);
    let mut view = StageView::default();
    settle_look(&mut harness, &mut view, &gpu, &painter);
    let first = harness.state_mut().viewport().rect().expect("shown");
    harness.set_size(egui::vec2(1000.0, 640.0));
    let (most, count) =
        look_against((&mut harness, &mut view, &gpu, &painter), &day_look(LOOKDEV_DAY), "resized");
    assert_ne!(harness.state_mut().viewport().rect().expect("shown").size(), first.size(), "a new size");
    println!("resized: {count} pixels differ, by at most {most}");
}

/// The look pane's tier picker (M6 T15a): a tier picked back before the one asked for lands lets that build go and
/// leaves quality on the tier that draws; a tier whose renderer the device reported an error under while it built
/// is refused, the picker goes back to the tier that draws, and the pane says why.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_tier_picked_back_or_refused_leaves_the_one_that_draws() {
    let gpu = device();
    let day = look_day("look_pane_tiers", LOOKDEV_DAY);
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &day);
    let mut view = StageView::default();
    settle_look(&mut harness, &mut view, &gpu, &painter);
    let pass = |harness: &mut Harness<'_, Editor>, view: &mut StageView| {
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    };
    // Its build never counts as built, so it's in flight whenever it's picked back.
    view.look_stage().expect("the look-dev stage").slow_tier_builds(u32::MAX);
    harness.state_mut().run(Command::LookTier(TierId::MobileLow)).expect("a tier");
    for _ in 0..3 {
        pass(&mut harness, &mut view);
    }
    let status = harness.state_mut().viewport().look_status().map(str::to_owned);
    assert!(status.as_deref().is_some_and(|status| status.starts_with("Building Mobile")), "{status:?}");
    assert!(view.look_stage().expect("the look-dev stage").tier_change_coming());
    harness.state_mut().run(Command::LookTier(TierId::DesktopHigh)).expect("back");
    pass(&mut harness, &mut view);
    let stage = view.look_stage().expect("the look-dev stage");
    assert_eq!(
        stage.quality.settings().tier,
        Some(TierId::DesktopHigh),
        "quality stays with the tier that draws"
    );
    assert_eq!((stage.quality.active().id, stage.quality.wanted_tier()), (TierId::DesktopHigh, None));
    assert!(!stage.tier_change_coming(), "the build went");
    // It settles with the slowed build never landing: nothing waits on it.
    settle_look(&mut harness, &mut view, &gpu, &painter);
    let status = harness.state_mut().viewport().look_status().map(str::to_owned);
    assert!(!status.as_deref().is_some_and(|status| status.starts_with("Building")), "{status:?}");

    // A build the device reports an error under: the stage takes the live renderer as the one it has.
    harness.state_mut().run(Command::LookTier(TierId::MobileHigh)).expect("a tier");
    pass(&mut harness, &mut view);
    assert!(view.look_stage().expect("the look-dev stage").tier_change_coming(), "building");
    let errors = gpu.errors();
    // A validation error, as a device that refused what the build made would report: a buffer with no use.
    drop(gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 4,
        usage: wgpu::BufferUsages::empty(),
        mapped_at_creation: false,
    }));
    assert!(gpu.errors() > errors, "the device reported it");
    view.look_stage().expect("the look-dev stage").slow_tier_builds(0);
    settle_look(&mut harness, &mut view, &gpu, &painter);
    pass(&mut harness, &mut view);
    assert_eq!(harness.state().look_view().tier, TierId::DesktopHigh, "the picker went back");
    let stage = view.look_stage().expect("the look-dev stage");
    assert_eq!(
        (stage.quality.active().id, stage.quality.settings().tier),
        (TierId::DesktopHigh, Some(TierId::DesktopHigh))
    );
    let status = harness.state_mut().viewport().look_status().map(str::to_owned);
    assert_eq!(status.as_deref(), Some("Mobile-High can't be built here: Desktop-High draws on"));
}

// The browser's thumbnails and a placement from it (M6 T10).

/// Every assembly under `content/` with its sidecar's ID, from what the editor's set found under the roots.
fn shipped_assemblies(editor: &Editor) -> Vec<(PathBuf, sapphire_assets::AssetId)> {
    let content = root().join("content").canonicalize().expect("the content tree");
    let sidecars = editor.documents().sidecars();
    let mut assemblies: Vec<_> = sidecars
        .documents()
        .filter(|(path, kind)| {
            *kind == sapphire_document::Kind::Assembly
                && path.canonicalize().is_ok_and(|path| path.starts_with(&content))
        })
        .filter_map(|(path, _)| {
            Some((path.to_owned(), sidecars.assets().find(|(source, _)| source == path)?.1))
        })
        .collect();
    assemblies.sort();
    assemblies
}

/// Every shipped assembly has a thumbnail, drawn on a stage that builds every pipeline it draws through at its load
/// and none after: each drawn by the stage itself, then through the browser's queue as a window draws them, a few
/// a frame, to PNGs read back as the rows' pictures. A texture's thumbnail is its index's tail level, uploaded.
#[test]
#[ignore = "needs a GPU and an editor's cook"]
fn every_shipped_assembly_has_a_thumbnail_with_no_first_use_pipeline() {
    use sapphire_editor::browse::Subject;
    use sapphire_editor::thumbs;

    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let options = Options {
        file: Some(root().join("content/zones/proving_ground/proving_ground.zone.ron")),
        content: Some(editor_cook()),
        link: None,
        pipeline: None,
        game: None,
    };
    let mut editor = Editor::new(options.clone());
    let ctx = egui::Context::default();
    let assemblies = shipped_assemblies(&editor);
    assert!(assemblies.len() >= 40, "the shipped assemblies: {}", assemblies.len());
    // None kept from an earlier run: a thumbnail asked for below would be read back, never drawn.
    let thumbs = root().join("target").join(sapphire_editor::browse::THUMBS_FOLDER);
    let _ = std::fs::remove_dir_all(&thumbs);
    let _ = editor.ask_thumbnail(assemblies[0].1, &ctx);
    let thumbnailing = editor.thumbnails().thumbnailing().expect("an editor's cook and its index").clone();
    // Two have none, and say why: the town, which its zone splits into cells, and a planter no zone places, whose
    // sidecar cooks no mesh of its own.
    let (drawable, none): (Vec<_>, Vec<_>) =
        assemblies.iter().partition(|(_, id)| thumbnailing.subject(*id).is_ok());
    let none: Vec<(String, String)> = (none.iter())
        .map(|(path, id)| {
            let name = path.file_name().expect("a file").to_string_lossy().into_owned();
            let missing = thumbnailing.subject(*id).expect_err("none");
            assert!(
                matches!(missing, sapphire_editor::browse::Missing::None(_)),
                "{missing:?}: none, not failed"
            );
            (name, missing.why().to_owned())
        })
        .collect();
    let names: Vec<&str> = none.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["town.assembly.ron", "planter_long.assembly.ron"], "by path: {none:?}");
    assert!(none[0].1.starts_with("split into its zone's cells"), "{none:?}");
    assert!(none[1].1.starts_with("no zone places it as it stands"), "{none:?}");
    println!("{} of {} shipped assemblies drawn; none for {none:?}", drawable.len(), assemblies.len());

    // By the stage alone: what its load built is all any thumbnail draws through.
    let packs = thumbnailing.packs();
    let standing = Stopwatch::start();
    let mut stage = thumbs::stand_thumbnail_stage(&editor_cook(), &gpu, &packs).expect("stands");
    let stood_in = standing.elapsed();
    let loaded = stage.renderer.stats().pipelines;
    let thumbnail_time = Stopwatch::start();
    for (path, id) in &drawable {
        let subject = thumbnailing.subject(*id).unwrap_or_else(|why| panic!("{}: {why:?}", path.display()));
        let Subject::Mesh { pack, mesh, .. } = subject else { panic!("{}: not a mesh", path.display()) };
        let capture = thumbs::draw_thumbnail(&mut stage, &pack, mesh)
            .unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        let mut colours: Vec<&[u8]> = capture.pixels.chunks(4).collect();
        colours.sort_unstable();
        colours.dedup();
        assert!(colours.len() > 50, "{}: {} colours", path.display(), colours.len());
    }
    println!("{} thumbnails drawn in {:?}", drawable.len(), thumbnail_time.elapsed());
    let drawn = stage.renderer.stats().pipelines;
    assert_eq!(
        (drawn.built(), drawn.first_use_builds, drawn.frame_thread_builds),
        (loaded.built(), 0, 0),
        "{} assemblies drawn over {} packs: {}",
        drawable.len(),
        packs.len(),
        stage.renderer.first_use_report()
    );
    drop(stage);

    // As a window draws them: the browser's rows ask, frames draw a few each, the PNGs are read back. Once with busy
    // frames after the make starts, by which it has most likely made and warmed, then again with none, so that idle
    // frames find what was made before its packs' warm-up is in and hold it (M6 Z1c).
    let texture = (thumbnailing.index().assets.iter())
        .find(|(_, entry)| entry.texture.is_some() && !entry.part)
        .map(|(id, _)| *id)
        .expect("a texture in the cook");
    let window = Window { gpu: &gpu, painter: &painter, ctx: &ctx, drawable: &drawable, texture, stood_in };
    window.draw_all(&mut editor, true);
    let _ = std::fs::remove_dir_all(&thumbs);
    window.draw_all(&mut Editor::new(options), false);
}

/// What [`every_shipped_assembly_has_a_thumbnail_with_no_first_use_pipeline`] draws as a window does.
struct Window<'a> {
    gpu: &'a Arc<GpuContext>,
    painter: &'a Painter,
    ctx: &'a egui::Context,
    drawable: &'a [&'a (PathBuf, sapphire_assets::AssetId)],
    texture: sapphire_assets::AssetId,
    stood_in: Duration,
}

impl Window<'_> {
    /// Every drawable assembly's thumbnail and the texture's through a [`ThumbnailView`] of its own, frames asking
    /// until none waits; with busy frames for twice the stand's time after the make starts where `busy_after_make`.
    fn draw_all(&self, editor: &mut Editor, busy_after_make: bool) {
        use sapphire_editor::thumbs::{self, State, ThumbnailView};

        let Self { gpu, painter, ctx, drawable, texture, stood_in } = *self;
        let mut view = ThumbnailView::default();
        let ask = |editor: &mut Editor| {
            for (_, id) in drawable {
                let _ = editor.ask_thumbnail(*id, ctx);
            }
            let _ = editor.ask_thumbnail(texture, ctx);
        };
        let waited = Stopwatch::start();
        let (mut first, mut first_idle, mut busy_now) = (true, true, busy_after_make);
        let mut held = 0;
        loop {
            ask(editor);
            let counts = editor.thumbnails().counts();
            if counts.waiting == 0 {
                break;
            }
            assert!(waited.elapsed().as_secs() < 600, "the queue never emptied: {counts:?}");
            // A frame that isn't idle draws nothing, and stands nothing.
            let mut busy = editor.thumbnail_frame();
            busy.idle = false;
            view.draw(gpu, &mut painter.renderer.write(), busy);
            assert_eq!(editor.thumbnails().counts().drawn, counts.drawn, "nothing drawn while not idle");
            if first {
                assert!(view.stage().is_none() && !view.is_making(), "nothing stood or made while not idle");
                first = false;
            }
            // An idle one draws at most two, and one while input moves.
            let mut frame = editor.thumbnail_frame();
            frame.per_frame = if counts.drawn.is_multiple_of(2) { 2 } else { 1 };
            let most = frame.per_frame as u32;
            view.draw(gpu, &mut painter.renderer.write(), frame);
            held += u32::from(view.is_holding());
            if first_idle {
                // The first idle frame starts the make on the warm-up pool and stands nothing itself.
                assert!(view.is_making() && view.stage().is_none(), "the stage is made off the frame");
                first_idle = false;
            }
            if std::mem::take(&mut busy_now) {
                // Busy frames for twice as long as the stand took above, by which the make has most likely finished:
                // none takes it, since taking it uploads the character and the sky's material.
                let busy_for = Stopwatch::start();
                while busy_for.elapsed() < (stood_in * 2).min(Duration::from_secs(120)) {
                    let mut busy = editor.thumbnail_frame();
                    busy.idle = false;
                    view.draw(gpu, &mut painter.renderer.write(), busy);
                    assert!(view.stage().is_none(), "a busy frame takes no made stage");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            let drawn = editor.thumbnails().counts().drawn - counts.drawn;
            assert!(drawn <= most, "{drawn} drawn in a frame that may draw {most}");
            if !view.is_warm() {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        // What was made is held on at least the idle frame that takes its packs' warm-up in, and stood on the next.
        println!(
            "made and held through {held} idle frames, with busy frames after the make: {busy_after_make}"
        );
        assert!(held >= 1, "held before it stood");
        let counts = editor.thumbnails().counts();
        let failed: Vec<String> = (drawable.iter())
            .filter_map(|(path, id)| match editor.thumbnails().state(*id) {
                Some(State::Shown(_)) => None,
                other => Some(format!("{}: {other:?}", path.display())),
            })
            .collect();
        assert!(failed.is_empty(), "{failed:?}");
        let shown = editor.thumbnails().state(texture);
        assert!(matches!(shown, Some(State::Shown(thumbs::Shown::Native(_)))), "{texture}: {shown:?}");
        assert_eq!(counts.shown as usize, drawable.len() + 1, "{counts:?}");
        assert_eq!(counts.drawn as usize, drawable.len(), "each drawn once: {counts:?}");
        let pipelines = view.stage().expect("stood").renderer.stats().pipelines;
        assert_eq!(pipelines.first_use_builds, 0);
        // Every build of the stage's renderer ran on the warm-up pool, its base pipelines among them, and the
        // character's upload on the frame built nothing.
        assert_eq!(pipelines.frame_thread_builds, 0, "{pipelines:?}");
        assert_eq!(pipelines.prewarmed, pipelines.warmed_off_frame, "{pipelines:?}");
    }
}

/// A script places the beacon, a prefab no cook has seen, where a ray through the viewport's middle meets the
/// proving ground, and saves; the cook the save asks for lands, and the viewport's stage draws it, building nothing
/// on first use and showing what a capture of the same layout on the new cook does. One undo gives back the zone's
/// bytes.
#[test]
#[ignore = "needs a GPU, this tree's pipeline and its cache: cargo xtask content --cook editor"]
fn a_scripted_placement_from_the_browser_draws_after_its_cook() {
    let (dir, plan) = cooked_copy("place_from_browser");
    add_beacon(&dir);
    let zone = dir.join("content/zones/proving_ground/proving_ground.zone.ron");
    let original = std::fs::read_to_string(&zone).expect("the zone");
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let options = Options {
        file: Some(zone.clone()),
        content: Some(plan.packs.clone()),
        link: None,
        pipeline: None,
        game: None,
    };
    let mut editor = Editor::new(options);
    editor.cook_with(Box::new(Pipeline::new(plan.clone())));
    editor.shell_mut().open(Pane::Viewport);
    let mut harness = harness_on(&painter, editor, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None);
    let opened = zone_as_shown(&mut harness);

    let rect = harness.state_mut().viewport().rect().expect("shown");
    let camera = *harness.state_mut().viewport().camera().expect("a frame's camera");
    let ray = camera.ray(rect.center(), rect);
    let script = dir.join(format!("place{SCRIPT_SUFFIX}"));
    let commands = format!(
        "PlaceAt(prefab: \"{BEACON_ID}\", from: {:?}, toward: {:?}), Save",
        ray.origin.to_array(),
        ray.direction.to_array()
    )
    .replace('[', "(")
    .replace(']', ")");
    std::fs::write(&script, format!("(version: 1, commands: [{commands}])")).expect("a script");
    harness.state_mut().run_script(&Script::read(&script).expect("reads")).expect("runs");
    let placed = sapphire_zone::ZoneDocument::from_ron(&std::fs::read_to_string(&zone).expect("saved"))
        .expect("reads")
        .placements
        .last()
        .cloned()
        .expect("placed");
    assert_eq!(placed.prefab.to_string(), BEACON_ID);
    settle(&mut harness, &mut view, &gpu, &painter);
    let note = harness.state_mut().viewport().note().map(ToOwned::to_owned);
    assert!(note.as_deref().is_some_and(|note| note.starts_with("1 placements aren't drawn")), "{note:?}");

    let waited = Stopwatch::start();
    while harness.state().cooks_landed() == 0 {
        assert!(
            waited.elapsed().as_secs() < 300,
            "the cook never landed: {:?}",
            harness.state().cook_refusal()
        );
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        std::thread::sleep(Duration::from_millis(10));
    }
    let stats = harness.state().cook_stats().expect("a cook ran");
    assert_eq!((stats.started, stats.cooks, stats.cooks_failed), (1, 1, 0));
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "the beacon draws, at {:?}", placed.at);
    let draws = view.stage().expect("stood").renderer.stats();
    assert_eq!(
        draws.pipelines.first_use_builds,
        0,
        "{}",
        view.stage().expect("stood").renderer.first_use_report()
    );
    let shell = painter.paint(&gpu, &harness);
    // Where the pane is now: the top bar's cook and thumbnail counts can wrap it lower than before the cook.
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let outside = view.stage().expect("stood").show.outside;
    let shown = zone_as_shown(&mut harness);
    assert_eq!(shown.0.len(), opened.0.len() + 1, "one more laid out");
    let (_, frame) =
        capture_zone_after_cook(&gpu, &plan.packs, "proving_ground", pixels, outside, &[opened, shown]);
    keep(&frame, "zone_placed_beacon");
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    // As the beacon's other test: the pane drew the cook's wait, so temporal AA's jitter stands elsewhere.
    assert!(
        most <= 40 && count < all / 20,
        "after the cook: {count} of {all} pixels differ, by up to {most}"
    );

    harness.state_mut().run(Command::Undo).expect("undoes");
    assert_eq!(harness.state().current().expect("the zone").text(), original, "one undo is the file's bytes");
    drop((harness, view));
    let _ = std::fs::remove_dir_all(dir);
}

/// The shipped effects library, which the effects pane's tests edit a copy of (M6 T14).
const EFFECTS: &str = include_str!("../../../crates/sapphire_vfx/default_effects.ron");

/// What a plain look-dev capture of `library`'s `effect` at `ticks` draws at `tier`, at `size`: the hero shot of the
/// typed stand with that effect ([`LookDevDesc::effect`]), which `sapphire_sandbox --look-dev hero --effect
/// <name>@<seconds> --effect-library <file> --capture` stands too. It builds nothing on a frame.
fn effect_capture(
    gpu: &Arc<GpuContext>,
    library: &str,
    (effect, ticks): (&str, u32),
    tier: TierId,
    size: (u32, u32),
) -> Image {
    let at = EffectAt {
        library: Arc::new(EffectLibrary::from_ron(library).expect("a library")),
        effect: effect.to_owned(),
        place: EffectPlace::Ground,
        ticks,
    };
    look_dev_capture(gpu, Some(at), tier, size)
}

/// The same capture with no effect playing, or with `effect`.
fn look_dev_capture(
    gpu: &Arc<GpuContext>,
    effect: Option<EffectAt>,
    tier: TierId,
    size: (u32, u32),
) -> Image {
    let host = host();
    let mut desc = LookDevDesc::new(
        &host,
        gpu,
        (Shot::Hero, tier, sapphire_editor::effects::HOUR),
        TownLook::default(),
        game_combat::playable::KIND,
    );
    desc.effect = effect;
    let mut stage = lookdev::stand(&host, Arc::clone(gpu), desc).expect("the typed stand");
    assert_eq!(stage.quality.active().id, tier);
    let pixels = lookdev::capture(&mut stage, size, SETTLING_FRAMES).expect("its capture");
    assert_eq!(builds_on_frames(&stage), (0, 0, 0), "a capture: {}", stage.renderer.first_use_report());
    Image { width: size.0, pixels }
}

/// The effects pane, settled, against a plain capture of `library` with its effect at its playhead, at its tier:
/// held to what two look-dev captures agree to ([`assert_look_runs_agree`]). Its stage built nothing on a frame, at
/// the tier asked for, and counted what the effect draws. And the effect shows: its capture differs from the same
/// capture with no effect playing by more than the 24 pixels two captures may differ in, or the pane's agreeing
/// with it proves nothing of the effect (one off the frame, behind the camera or dropped by the budget would agree).
fn effect_against(
    (harness, view, gpu, painter): (&mut Harness<'_, Editor>, &mut StageView, &Arc<GpuContext>, &Painter),
    library: &str,
    name: &str,
) -> (u8, usize) {
    settle_look(harness, view, gpu, painter);
    let at = harness.state().effects_view().clone();
    let status = harness.state_mut().viewport().look_status().map(str::to_owned);
    let stage = view.look_stage().expect("the look-dev stage");
    assert_eq!(stage.quality.active().id, at.tier, "{name}: {status:?}");
    assert_eq!(builds_on_frames(stage), (0, 0, 0), "{name}: {}", stage.renderer.first_use_report());
    assert_eq!(harness.state_mut().viewport().note(), None, "{name}");
    let drawn = harness.state_mut().viewport().effect_counts().expect("counted");
    let things =
        drawn.sprites + drawn.ribbon_points + drawn.meshes + drawn.decals + drawn.stateless_instances;
    assert!(things > 0, "{name}: {drawn:?}");
    let shell = painter.paint(gpu, harness);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, size) = on_pixels(rect, 1.0);
    let effect = at.effect.clone().unwrap_or_else(|| "hit_spark".to_owned());
    let frame = effect_capture(gpu, library, (&effect, at.ticks), at.tier, size);
    is_a_picture(&frame, &format!("effect_{name}"));
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    let none = look_dev_capture(gpu, None, at.tier, size);
    let (_, shows, _) = differences(&none, &frame, egui::Rect::ZERO, 1.0, 0);
    println!(
        "{name} ({status:?}): {count} of {all} pixels differ from an effect's capture, by at most {most}; the \
         effect moves {shows}"
    );
    assert!(shows > 24, "{name}: the effect moves {shows} pixels of a capture with none");
    (most, count)
}

/// Report every edit and tier, including those after the first mismatch.
fn check_effects(apart: &[(String, (u8, usize))]) {
    let failed: Vec<_> =
        apart.iter().filter(|(name, (most, count))| !agrees(*most, *count, name, (4, 24))).collect();
    assert!(failed.is_empty(), "effects comparisons failed: {failed:?}");
}

/// The effects pane on a library (M6 T14): stood on an effect at a time, then a curve key moved by a script and
/// saved, each tier after it a change in place built off the frame, and a scrub forward and back. Each, settled,
/// draws what a plain capture of the saved library with that effect at that time does, as two captures agree; so a
/// scrub back, which steps the effect again from its start, draws what playing forward to that time does. Nothing
/// builds a pipeline on a frame or waits on one, and undo gives the bytes back.
#[test]
#[ignore = "needs a GPU and a cook"]
fn the_effects_pane_draws_a_capture_of_the_saved_library_at_every_tier() {
    let gpu = device();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("effects_pane");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("default_effects.ron");
    std::fs::write(&path, EFFECTS).expect("a library");
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &path);
    let mut view = StageView::default();
    let mut apart = Vec::new();
    let mut against = |harness: &mut Harness<'_, Editor>, view: &mut StageView, library: &str, name: &str| {
        apart.push((name.to_owned(), effect_against((harness, view, &gpu, &painter), library, name)));
    };
    harness.state_mut().run(Command::PickEffect("hit_spark".to_owned())).expect("an effect");
    harness.state_mut().run(Command::EffectTime(4)).expect("a time");
    against(&mut harness, &mut view, EFFECTS, "stood");
    let edit = r#"(version: 1, commands: [Begin("move a curve's key"),
        MoveCurveKey(curve: "effects[0].emitters[0].size", key: 1, at: 0.4, value: [0.4]), End, Save])"#;
    harness.state_mut().run_script(&Script::parse(edit).expect("a script")).expect("runs");
    let saved = std::fs::read_to_string(&path).expect("saved");
    assert_ne!(saved, EFFECTS);
    against(&mut harness, &mut view, &saved, "saved");
    for tier in [TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow, TierId::DesktopHigh] {
        harness.state_mut().run(Command::EffectsTier(tier)).expect("a tier");
        against(&mut harness, &mut view, &saved, tier.key());
    }
    // Forward to a later time, and back: the stage steps again from the effect's start.
    harness.state_mut().run(Command::EffectTime(9)).expect("a time");
    against(&mut harness, &mut view, &saved, "forward");
    harness.state_mut().run(Command::EffectTime(4)).expect("a time");
    against(&mut harness, &mut view, &saved, "back");
    harness.state_mut().run(Command::Undo).expect("undo");
    assert_eq!(harness.state().current().expect("the library").text(), EFFECTS, "undo gives the bytes back");
    // And the frame: what stood before the edit, a capture of the library as shipped.
    against(&mut harness, &mut view, EFFECTS, "undone");
    // Every other kind of layer, at every tier: the scorch's ring bend, column haze and decal a quarter second in,
    // and the sword's trail mid-swing. Mobile-Low draws no bend, and shortens the decal's life.
    for (effect, ticks) in [("scorch_mark", 15), ("sword_trail", 6)] {
        harness.state_mut().run(Command::PickEffect(effect.to_owned())).expect("an effect");
        harness.state_mut().run(Command::EffectTime(ticks)).expect("a time");
        for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
            harness.state_mut().run(Command::EffectsTier(tier)).expect("a tier");
            against(&mut harness, &mut view, EFFECTS, &format!("{effect}_{}", tier.key()));
        }
    }
    harness.state_mut().run(Command::EffectsTier(TierId::DesktopHigh)).expect("a tier");
    assert_eq!(view.stands(), 1, "every change was handed to the stage it stood");
    // The edit and the time each show, or a pane's agreeing with a capture proves nothing of them: by more than
    // the 24 pixels two captures may differ in.
    let size = (480, 270);
    let at = |library: &str, ticks: u32| {
        effect_capture(&gpu, library, ("hit_spark", ticks), TierId::DesktopHigh, size)
    };
    let (shipped, edited, later) = (at(EFFECTS, 4), at(&saved, 4), at(&saved, 9));
    let (_, edit_shows, _) = differences(&shipped, &edited, egui::Rect::ZERO, 1.0, 0);
    let (_, time_shows, _) = differences(&edited, &later, egui::Rect::ZERO, 1.0, 0);
    println!("{apart:?}; the edit moves {edit_shows} pixels, five ticks on {time_shows}");
    assert!(edit_shows > 24 && time_shows > 24, "{edit_shows}, {time_shows}");
    // The scorch's decal shows on its own at every tier, or the bends' pixels would stand for it: a copy of the
    // library whose scorch has no mesh layer (Mobile-Low draws no bend anyway), against no effect.
    let mut effects = EffectLibrary::from_ron(EFFECTS).expect("shipped").effects().to_vec();
    let scorch = effects.iter_mut().find(|effect| effect.name == "scorch_mark").expect("the scorch");
    scorch.meshes.clear();
    let decal_only = EffectLibrary::new(effects).expect("a library").to_ron().expect("its text");
    for tier in TierId::ALL {
        let decal = effect_capture(&gpu, &decal_only, ("scorch_mark", 15), tier, size);
        let none = look_dev_capture(&gpu, None, tier, size);
        let (_, shows, _) = differences(&none, &decal, egui::Rect::ZERO, 1.0, 0);
        println!("the scorch's decal alone on {}: it moves {shows} pixels", tier.name());
        assert!(shows > 24, "{}: the decal moves {shows}", tier.name());
    }
    check_effects(&apart);
}

/// The effects pane after a scripted edit of each of schema 5's kinds (M6 N12, exit test 14's pane clause): the
/// dust's puff given forces, a ground, a step on twos, banded light and a painted sheet, each in turn at
/// Desktop-High and again at Mobile-Low, then all five at the other two tiers; the hit spark's sparks given an event
/// firing its motes, the puff made stateless in a wrap box, the sparks given a light and the flash made a bend (M6
/// N13), each at all four. The light and the bend each move more than 24 pixels on Desktop-High and Mobile-High
/// and none on Mobile-Low (Desktop-Low's caps are Desktop-High's). Each, settled, draws what a plain capture of the
/// library as edited does at its effect, playhead and tier, as two captures agree; no edit or tier
/// change builds a pipeline on a frame (banded light's and the stateless path's variants build off it). The edits
/// show: the puff's terms and its stateless form each move more than 24 pixels of the shipped puff's capture. The
/// stand loads no effects atlas, so a picked sheet draws its shape here as on the capture: the sheet's step proves
/// the pane and the capture agree, not the sheet's look.
#[test]
#[ignore = "needs a GPU and a cook"]
fn the_effects_pane_draws_a_capture_after_each_v5_edit_at_every_tier() {
    let gpu = device();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("effects_pane_v5");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("default_effects.ron");
    std::fs::write(&path, EFFECTS).expect("a library");
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &path);
    let mut view = StageView::default();
    let mut apart = Vec::new();
    let mut against = |harness: &mut Harness<'_, Editor>, view: &mut StageView, name: &str| {
        let library = harness.state().current().expect("the library").text().to_owned();
        EffectLibrary::from_ron(&library).unwrap_or_else(|error| panic!("{name}: {error}"));
        apart.push((name.to_owned(), effect_against((harness, view, &gpu, &painter), &library, name)));
    };
    let edit = |harness: &mut Harness<'_, Editor>, commands: &str| {
        let script = Script::parse(&format!("(version: 1, commands: [{commands}])")).expect("a script");
        harness.state_mut().run_script(&script).unwrap_or_else(|error| panic!("{commands}: {error}"));
    };
    let puff = "effects[2].emitters[0]";
    let forces = "[Noise(strength: 2.0, frequency: 1.5, octaves: 2, drift: 0.5), Wind(response: 1.0)]";
    harness.state_mut().run(Command::PickEffect("dust_puff".to_owned())).expect("an effect");
    harness.state_mut().run(Command::EffectTime(24)).expect("a time");
    let kinds = [
        ("forces", format!(r#"SetProperty(path: "{puff}.forces", value: "{forces}")"#)),
        (
            "ground",
            format!(
                r#"SetOption(path: "{puff}.collide", on: true),
                SetProperty(path: "{puff}.collide?.bounce", value: "0.5")"#
            ),
        ),
        ("step", format!(r#"SetProperty(path: "{puff}.step", value: "Some(Twos)")"#)),
        ("banded", format!(r#"PickVariant(path: "{puff}.light", variant: "Banded")"#)),
        (
            "sheet",
            format!(
                r#"SetProperty(path: "{puff}.sheet", value: "Some(\"9a7b0e25-8891-4931-a16a-f9fc723da1d9\")")"#
            ),
        ),
    ];
    // Each kind as it's added, on top of the ones before, at the top tier and the bottom; the six steps taken
    // back between.
    for (pass, tier) in [TierId::DesktopHigh, TierId::MobileLow].into_iter().enumerate() {
        harness.state_mut().run(Command::EffectsTier(tier)).expect("a tier");
        if pass > 0 {
            for _ in 0..6 {
                harness.state_mut().run(Command::Undo).expect("undo");
            }
            assert_eq!(harness.state().current().expect("the library").text(), EFFECTS, "taken back");
        }
        for (kind, commands) in &kinds {
            edit(&mut harness, commands);
            against(&mut harness, &mut view, &format!("{kind}_{}", tier.key()));
        }
    }
    let terms = harness.state().current().expect("the library").text().to_owned();
    for tier in [TierId::DesktopLow, TierId::MobileHigh] {
        harness.state_mut().run(Command::EffectsTier(tier)).expect("a tier");
        against(&mut harness, &mut view, &format!("terms_{}", tier.key()));
    }
    // The sparks' deaths fire the motes, on the tier it's at and back up.
    edit(
        &mut harness,
        r#"SetProperty(path: "effects[0].emitters[2].events", value: "[(on: Death, emitter: \"motes\", inherit: 0.5)]")"#,
    );
    harness.state_mut().run(Command::PickEffect("hit_spark".to_owned())).expect("an effect");
    harness.state_mut().run(Command::EffectTime(16)).expect("a time");
    for tier in [TierId::MobileLow, TierId::MobileHigh, TierId::DesktopLow, TierId::DesktopHigh] {
        harness.state_mut().run(Command::EffectsTier(tier)).expect("a tier");
        against(&mut harness, &mut view, &format!("event_{}", tier.key()));
    }
    // Every term but the forces taken back, and the puff on the stateless path in a wrap box about where it plays.
    for _ in 0..6 {
        harness.state_mut().run(Command::Undo).expect("undo");
    }
    edit(
        &mut harness,
        &format!(
            r#"PickVariant(path: "{puff}.sim", variant: "Stateless"),
            SetProperty(path: "{puff}.wrap", value: "Some((1.5, 1.0, 1.5))")"#
        ),
    );
    let stateless = harness.state().current().expect("the library").text().to_owned();
    assert!(EffectLibrary::from_ron(&stateless).expect("reads").has_stateless());
    harness.state_mut().run(Command::PickEffect("dust_puff".to_owned())).expect("an effect");
    harness.state_mut().run(Command::EffectTime(24)).expect("a time");
    for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
        harness.state_mut().run(Command::EffectsTier(tier)).expect("a tier");
        against(&mut harness, &mut view, &format!("stateless_{}", tier.key()));
    }
    let drawn = harness.state_mut().viewport().effect_counts().expect("counted");
    assert!(drawn.stateless_instances > 0, "the stateless path draws it: {drawn:?}");
    // The hit spark's sparks cast a light (M6 N13), at all four: Mobile-Low's cap of effects' lights is 0.
    let unlit = harness.state().current().expect("the library").text().to_owned();
    edit(
        &mut harness,
        r#"SetProperty(path: "effects[0].emitters[2].point_light",
            value: "Some((color: (1.0, 0.6, 0.3), intensity: 8.0, radius: 4.0))")"#,
    );
    let lit = harness.state().current().expect("the library").text().to_owned();
    assert!(EffectLibrary::from_ron(&lit).expect("reads").has_lights());
    harness.state_mut().run(Command::PickEffect("hit_spark".to_owned())).expect("an effect");
    harness.state_mut().run(Command::EffectTime(16)).expect("a time");
    for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
        harness.state_mut().run(Command::EffectsTier(tier)).expect("a tier");
        against(&mut harness, &mut view, &format!("light_{}", tier.key()));
    }
    // The flash's particles bend the picture instead (M6 N13), at all four: Mobile-Low draws no bend.
    edit(
        &mut harness,
        r#"SetProperty(path: "effects[0].emitters[0].render",
            value: "Bend((bend: Outward, strength: [(0.0, 0.05)]))")"#,
    );
    let bent = harness.state().current().expect("the library").text().to_owned();
    harness.state_mut().run(Command::PickEffect("hit_spark".to_owned())).expect("an effect");
    harness.state_mut().run(Command::EffectTime(4)).expect("a time");
    for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
        harness.state_mut().run(Command::EffectsTier(tier)).expect("a tier");
        against(&mut harness, &mut view, &format!("bend_{}", tier.key()));
    }
    assert_eq!(view.stands(), 1, "every edit and tier was handed to the stage it stood");
    // The flash bending nothing: what the bend is measured against, the flash's own sprite gone from both.
    edit(
        &mut harness,
        r#"SetProperty(path: "effects[0].emitters[0].render",
            value: "Bend((bend: Outward, strength: [(0.0, 0.0)]))")"#,
    );
    let still = harness.state().current().expect("the library").text().to_owned();
    // The edits show, or the pane's agreeing with a capture proves nothing of them.
    let size = (480, 270);
    let at = |library: &str| effect_capture(&gpu, library, ("dust_puff", 24), TierId::DesktopHigh, size);
    let shipped = at(EFFECTS);
    for (name, library) in [("terms", &terms), ("stateless", &stateless)] {
        let (_, shows, _) = differences(&shipped, &at(library), egui::Rect::ZERO, 1.0, 0);
        println!("the puff's {name} move {shows} pixels of the shipped puff's");
        assert!(shows > 24, "{name}: {shows}");
    }
    // The sparks' light shows on the character and the paving where a tier casts it, and nowhere on Mobile-Low.
    for tier in [TierId::DesktopHigh, TierId::MobileHigh, TierId::MobileLow] {
        let at = |library: &str| effect_capture(&gpu, library, ("hit_spark", 16), tier, size);
        let (_, shows, _) = differences(&at(&unlit), &at(&lit), egui::Rect::ZERO, 1.0, 0);
        println!("the sparks' light moves {shows} pixels on {}", tier.name());
        if tier == TierId::MobileLow {
            assert_eq!(shows, 0, "no light on Mobile-Low");
        } else {
            assert!(shows > 24, "{}: {shows}", tier.name());
        }
    }
    // The flash's bend moves the picture behind it where a tier has bends, against the same flash bending nothing,
    // and nothing on Mobile-Low.
    for tier in [TierId::DesktopHigh, TierId::MobileHigh, TierId::MobileLow] {
        let at = |library: &str| effect_capture(&gpu, library, ("hit_spark", 4), tier, size);
        let (_, shows, _) = differences(&at(&still), &at(&bent), egui::Rect::ZERO, 1.0, 0);
        println!("the flash's bend moves {shows} pixels on {}", tier.name());
        if tier == TierId::MobileLow {
            assert_eq!(shows, 0, "no bend on Mobile-Low");
        } else {
            assert!(shows > 24, "{}: {shows}", tier.name());
        }
    }
    check_effects(&apart);
}

/// A library that draws no mesh, decal or bend, then someone else's save that does, taken (M6 T14): the pane
/// declares what the new text draws and builds it off the frame before it draws a frame of it, so the scorch's
/// layers, and the ice shards' particles drawn as banded meshes (M6 N7), draw what a capture of the new library
/// does, with nothing built on a frame.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_library_that_comes_to_draw_meshes_builds_them_off_the_frame() {
    let gpu = device();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("effects_pane_declares");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let shipped = EffectLibrary::from_ron(EFFECTS).expect("shipped");
    let plain: Vec<_> = shipped
        .effects()
        .iter()
        // No mesh layers, no decals and no emitter whose particles draw as meshes (M6 N7), so nothing in it
        // declares the mesh family.
        .filter(|effect| {
            effect.meshes.is_empty()
                && effect.decals.is_empty()
                && effect.emitters.iter().all(|emitter| !emitter.render.is_mesh())
        })
        .cloned()
        .collect();
    let plain = EffectLibrary::new(plain).expect("a library").to_ron().expect("its text");
    assert!(!EffectLibrary::from_ron(&plain).expect("reads").has_meshes());
    let path = dir.join("plain.effects.ron");
    std::fs::write(&path, &plain).expect("a library");
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &path);
    let mut view = StageView::default();
    harness.state_mut().run(Command::EffectTime(4)).expect("a time");
    let (most, count) = effect_against((&mut harness, &mut view, &gpu, &painter), &plain, "plain");
    assert_look_runs_agree(most, count, "plain");
    std::fs::write(&path, EFFECTS).expect("someone else's save");
    let waited = Stopwatch::start();
    while harness.state().current().expect("the library").text() != EFFECTS {
        assert!(waited.elapsed() < Duration::from_secs(60), "never took the save");
        harness.step();
        let _ = harness.state_mut().run(Command::TakeFile);
    }
    harness.state_mut().run(Command::PickEffect("scorch_mark".to_owned())).expect("an effect");
    harness.state_mut().run(Command::EffectTime(15)).expect("a time");
    let (most, count) = effect_against((&mut harness, &mut view, &gpu, &painter), EFFECTS, "meshes");
    assert_look_runs_agree(most, count, "meshes");
    let drawn = harness.state_mut().viewport().effect_counts().expect("counted");
    // The scorch's two meshes only bend what's behind them, with no colour, so they count as distortions.
    assert!(drawn.decals > 0 && drawn.distortions == 2, "{drawn:?}");
    // And an emitter's particles drawn as meshes, in banded light (M6 N7): their instanced runs, declared with the
    // scorch's.
    harness.state_mut().run(Command::PickEffect("ice_shards".to_owned())).expect("an effect");
    harness.state_mut().run(Command::EffectTime(15)).expect("a time");
    let (most, count) = effect_against((&mut harness, &mut view, &gpu, &painter), EFFECTS, "mesh_particles");
    assert_look_runs_agree(most, count, "mesh_particles");
    let drawn = harness.state_mut().viewport().effect_counts().expect("counted");
    assert!(drawn.mesh_particles > 0 && drawn.mesh_runs > 0, "{drawn:?}");
    assert_eq!(view.stands(), 1);
}

/// A tier the effects pane picks that can't be built (M6 T14): the effects pane's picker goes back to the tier that
/// draws, and the look pane's is left as it was.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_tier_refused_on_the_effects_pane_goes_back_there() {
    let gpu = device();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("effects_pane_refused");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("default_effects.ron");
    std::fs::write(&path, EFFECTS).expect("a library");
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &path);
    let mut view = StageView::default();
    settle_look(&mut harness, &mut view, &gpu, &painter);
    harness.state_mut().run(Command::LookTier(TierId::MobileLow)).expect("the look pane's tier");
    let pass = |harness: &mut Harness<'_, Editor>, view: &mut StageView| {
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    };
    view.look_stage().expect("the look-dev stage").slow_tier_builds(u32::MAX);
    harness.state_mut().run(Command::EffectsTier(TierId::MobileHigh)).expect("a tier");
    pass(&mut harness, &mut view);
    assert!(view.look_stage().expect("the look-dev stage").tier_change_coming(), "building");
    let errors = gpu.errors();
    // A validation error, as a device that refused what the build made would report: a buffer with no use.
    drop(gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 4,
        usage: wgpu::BufferUsages::empty(),
        mapped_at_creation: false,
    }));
    assert!(gpu.errors() > errors, "the device reported it");
    view.look_stage().expect("the look-dev stage").slow_tier_builds(0);
    settle_look(&mut harness, &mut view, &gpu, &painter);
    pass(&mut harness, &mut view);
    assert_eq!(harness.state().effects_view().tier, TierId::DesktopHigh, "the effects picker went back");
    assert_eq!(harness.state().look_view().tier, TierId::MobileLow, "the look pane's is its own");
    let stage = view.look_stage().expect("the look-dev stage");
    assert_eq!(stage.quality.active().id, TierId::DesktopHigh);
    // The budget line and the stage agree: the tier that draws, with its budget.
    let status = harness.state_mut().viewport().look_status().map(str::to_owned);
    assert_eq!(status.as_deref(), Some("Mobile-High can't be built here: Desktop-High draws on"));
}

/// M6 T11: each overlay of the zone pane, turned on in turn over the proving ground (its navmesh from the editor's
/// cook, its colliders as their document reads, a mark at each point a stand-in cook refuses), draws through debug
/// draw, which the zone's stage declared to the warm-up: none builds a pipeline, on first use or on the frame's
/// thread. The navmesh draws every polygon of the cook's `.snav` the default view may show, none past debug draw's
/// room, and culls the rest (M6 T12); `tests/cook.rs` draws with no view, and holds every polygon drawn.
#[test]
#[ignore = "needs a GPU and an editor's cook"]
fn the_zones_overlays_build_no_pipeline() {
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    // Its colliders beside it, as `proving_ground` lays the zone out, so the editor finds them by their ID.
    let dir = std::env::temp_dir().join(format!("sapphire_editor_overlays_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    for file in ["proving_ground.colliders.ron", "proving_ground.colliders.ron.meta"] {
        std::fs::copy(root().join("content/zones/proving_ground").join(file), dir.join(file))
            .expect("copied");
    }
    let (mut harness, path) = zone_harness(&painter, "overlays", (1200.0, 700.0), 1.0);
    harness.state_mut().cook_with(Box::new(RefusesPastX { zone: path.clone(), edge: 0.0 }));
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    let builds = |view: &mut StageView| {
        let pipelines = view.stage().expect("stood").renderer.stats().pipelines;
        (pipelines.first_use_builds, pipelines.frame_thread_builds)
    };
    assert_eq!(builds(&mut view), (0, 0), "opening the zone");
    // A save the stand-in refuses, so there are refusals to mark.
    let save = Script::parse("(version: 1, commands: [Save])").expect("a script");
    harness.state_mut().run_script(&save).expect("saves");
    harness.state_mut().finish_cooks();
    for toggle in ["ShowNavigation(true)", "ShowColliders(true)", "ShowRefusals(true)"] {
        harness.state_mut().run(Command::parse(toggle).expect("a command")).expect("runs");
        settle(&mut harness, &mut view, &gpu, &painter);
        assert_eq!(builds(&mut view), (0, 0), "with {toggle}");
    }
    let overlay = harness.state_mut().zone_overlay().expect("a zone");
    let trouble = harness.state().navigation_trouble().map(str::to_owned);
    let outline = overlay.navigation.as_ref().unwrap_or_else(|| panic!("the cook's navmesh: {trouble:?}"));
    let trouble = harness.state().colliders_trouble().map(str::to_owned);
    assert!(
        overlay.colliders.as_ref().is_some_and(|colliders| colliders.count() > 0),
        "colliders: {trouble:?}"
    );
    assert!(!overlay.refused.is_empty(), "the stand-in refused its spawners");
    let drawn = harness.state_mut().viewport().overlay_drawn().expect("a zone's frame");
    // Each refusal's label, painted over the pane's image where its post shows: the proving ground's spawners are
    // all in the default view.
    assert_eq!(harness.state().refusal_labels_painted(), overlay.refused.len(), "a label at each mark");
    // Every polygon, collider and refusal is drawn, or culled because the view's frustum shows none of it (M6 T12):
    // the proving ground's navmesh runs past the default view, its refusals don't.
    let colliders = overlay.colliders.as_ref().map_or(0, |colliders| colliders.count());
    assert_eq!(
        drawn.polygons + drawn.colliders + drawn.refusals + drawn.culled,
        outline.polygon_count() + colliders + overlay.refused.len(),
        "{drawn:?}"
    );
    // The default view's split, which moves only with the proving ground or the default camera: of its 240
    // polygons, the 14 past the view's edge are culled.
    assert_eq!((drawn.polygons, drawn.polygons_dropped, drawn.culled), (226, 0, 14), "{drawn:?}");
    assert_eq!((drawn.colliders_dropped, drawn.refusals), (0, overlay.refused.len()), "{drawn:?}");
    // A run played from the zone draws none of its marks, so no label paints over it: not on the pass it's asked
    // for, whose frame is the run's first, nor after.
    harness.state_mut().play_in_viewport(None);
    for _ in 0..3 {
        harness.step();
        assert_eq!(harness.state().refusal_labels_painted(), 0, "none over a run's first frames");
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
    }
    assert!(harness.state_mut().viewport().is_playing(), "{:?}", harness.state_mut().viewport().note());
    harness.step();
    assert_eq!(harness.state().refusal_labels_painted(), 0, "none over a run");
    // And not for want of a place: a label would show through the run's camera, so the 0 is the check's.
    let viewport = harness.state_mut().viewport();
    let (camera, rect) =
        (viewport.camera().expect("the run's camera"), viewport.frame_rect().expect("laid out"));
    assert!(
        overlay
            .refused
            .iter()
            .any(|mark| camera.to_screen(mark.label_at(), rect).is_some_and(|at| rect.contains(at))),
        "a label at a mark the run's camera sees"
    );
    drop((harness, view));
    let _ = std::fs::remove_dir_all(dir);
}

/// A cook that refuses every spawner of a zone past `edge` along X, at its place, and writes nothing.
#[derive(Debug)]
struct RefusesPastX {
    zone: PathBuf,
    edge: f32,
}

impl Runner for RefusesPastX {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        let text = std::fs::read_to_string(&self.zone).expect("saved");
        let zone = sapphire_zone::ZoneDocument::from_ron(&text).expect("reads");
        let mut refused: Vec<sapphire_editor::cook::Refused> = (zone.spawners.iter().enumerate())
            .filter(|(_, spawner)| spawner.position[0] > self.edge)
            .map(|(index, spawner)| sapphire_editor::cook::Refused {
                source: Some(self.zone.clone()),
                field: Some(format!("spawners[{index}]")),
                message: "past the stand-in's edge".to_owned(),
                place: Some(spawner.position),
            })
            .collect();
        let first = refused.remove(0);
        let refusal = CookRefusal {
            source: first.source,
            field: first.field,
            message: first.message,
            place: first.place,
            further: refused,
        };
        Ok(Some(Box::new(Refuses(refusal))))
    }
}

#[derive(Debug)]
struct Refuses(CookRefusal);

impl Running for Refuses {
    fn finish(&mut self, _: bool) -> Option<Result<Cooked, CookRefusal>> {
        Some(Err(self.0.clone()))
    }
}

/// The look-dev character's ramp, by its sidecar's ID.
const CHARACTER_RAMP_ID: &str = "7f3ff017-6e48-4d56-a9de-0f90453658dc";

/// The bytes the cook in `packs` wrote for the asset `id`, by its loose folder's index.
fn cooked_bytes(packs: &Path, id: &str) -> Vec<u8> {
    let loose = CookIndex::loose_of(packs).expect("a loose folder");
    let index = CookIndex::read(&loose).expect("its index");
    let entry = &index.assets[&id.parse().expect("an ID")];
    std::fs::read(loose.join(&entry.output)).expect("its cooked file")
}

/// The tiers the ramp's edit is held at (M6 T15b).
const RAMP_TIERS: [TierId; 2] = [TierId::DesktopHigh, TierId::MobileLow];

/// The fewest pixels the edit must move in the Hero shot's viewport: the heroine's shadowed skin, which the edited
/// stop shades, measured 947 pixels at Desktop-High and 633 at Mobile-Low, and the floor is four times the look
/// bound (`assert_look_runs_agree`'s 24 pixels), so a change of a few stray pixels can't pass for it.
const SKIN_FLOOR: usize = 96;

/// Where an edit moved two pairs of same-size images: `(worn, moved, disagree)`, the pixels where the captures
/// `plain` and `edited` differ, where the panes `before` and `after` do, and where one pair moved and the other didn't.
fn moved_where(plain: &Image, edited: &Image, before: &Image, after: &Image) -> (usize, usize, usize) {
    assert_eq!((plain.pixels.len(), before.pixels.len()), (edited.pixels.len(), after.pixels.len()));
    assert_eq!(plain.pixels.len(), before.pixels.len(), "captures and panes of one size");
    let differs = |a: &[u8], b: &[u8]| a.iter().zip(b).take(3).any(|(x, y)| x != y);
    let (mut worn, mut moved, mut disagree) = (0, 0, 0);
    for at in (0..plain.pixels.len()).step_by(4) {
        let cooks = differs(&plain.pixels[at..at + 4], &edited.pixels[at..at + 4]);
        let panes = differs(&before.pixels[at..at + 4], &after.pixels[at..at + 4]);
        worn += usize::from(cooks);
        moved += usize::from(panes);
        disagree += usize::from(cooks != panes);
    }
    (worn, moved, disagree)
}

/// A ramp's stop edited by a script and saved shows on the look pane once the save's cook lands (M6 T15b): the
/// pane, open on the look-dev character's ramp, stands the playable kind that wears it (the heroine) on the
/// look-dev stage; the save cooks; the landed cook stands the stage again on it, with nothing built on a frame. A
/// `cargo xtask content` cook of the same edit (its own command line, into the copy's `target/content/desktop`)
/// writes the same ramp, byte for byte, and at Desktop-High and Mobile-Low the pane draws what a plain look-dev
/// capture on that cook draws, within the look bound ([`assert_look_runs_agree`]), and not what one on the unedited
/// cook does; against the pane once the edit is undone, saved and cooked, at the same tier, it moved where the two
/// cooks' captures differ (the skin the ramp shades), the two sets disagreeing in at most 48 pixels (twice the look
/// bound; the measured runs had none).
#[test]
#[ignore = "needs a GPU, this tree's pipeline and its cache: cargo xtask content and cargo xtask content --cook editor"]
#[allow(clippy::print_stdout, reason = "the counts are for a person reading --nocapture")]
fn a_ramps_stop_shows_on_the_look_pane_after_its_cook_as_a_capture_of_that_cook() {
    let (dir, plan) = cooked_copy("ramp_stop");
    let ramp = dir.join("content/lookdev/character/character.ramp.ron");
    let gpu = device();
    let painter = Painter::new(&gpu, SRGB);
    let options = Options {
        file: Some(ramp.clone()),
        content: Some(plan.packs.clone()),
        link: None,
        pipeline: None,
        game: None,
    };
    let mut editor = Editor::new(options);
    // The copy's own content is what the heroine's document is found in, as a repository's is.
    editor.documents_mut().set_roots(vec![dir.join("content")]);
    editor.documents_mut().rescan().expect("a look");
    editor.cook_with(Box::new(Pipeline::new(plan.clone())));
    editor.shell_mut().open(Pane::Viewport);
    let mut harness = harness_on(&painter, editor, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle_look(&mut harness, &mut view, &gpu, &painter);
    assert!(
        view.look_stage().is_some(),
        "the heroine wears the ramp: {:?}",
        harness.state_mut().viewport().note()
    );

    // The skin's deepest daylight shadow, recoloured warmer and darker, and saved.
    let edit = r##"(version: 1, commands: [
        SetProperty(path: "materials[\"skin\"].day[0].stops[0].color", value: "\"#a07060\""), Save])"##;
    harness.state_mut().run_script(&Script::parse(edit).expect("a script")).expect("runs");
    assert!(std::fs::read_to_string(&ramp).expect("saved").contains("#a07060"), "saved");
    let waited = Stopwatch::start();
    while harness.state().cooks_landed() == 0 {
        assert!(
            waited.elapsed().as_secs() < 300,
            "the cook never landed: {:?}",
            harness.state().cook_refusal()
        );
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        std::thread::sleep(Duration::from_millis(10));
    }
    let stats = harness.state().cook_stats().expect("a cook ran");
    println!("save to a landed cook: {:?} ({stats:?})", waited.elapsed());
    assert_eq!((stats.started, stats.cooks, stats.cooks_failed), (1, 1, 0));

    // `cargo xtask content`'s cook of the same copy, by its own command line, through the repository's cache.
    let mut desktop =
        CookPlan::for_cook(&dir.join("target/content/desktop"), Some(&plan.pipeline)).expect("a plan");
    (desktop.cache, desktop.code) = (plan.cache.clone(), plan.code.clone());
    std::fs::create_dir_all(&desktop.packs).expect("its folder");
    let mut cooker = Cooker::new(Box::new(Pipeline::new(desktop.clone())));
    cooker.ask(0.0);
    let cooked = cooker.settle().expect("a cook ran");
    assert!(cooked.is_ok(), "the copy cooks: {cooked:?}");
    let (ours, theirs) =
        (cooked_bytes(&plan.packs, CHARACTER_RAMP_ID), cooked_bytes(&desktop.packs, CHARACTER_RAMP_ID));
    assert!(
        ours == theirs,
        "the editor's cook of the ramp is `cargo xtask content`'s: {} and {} bytes",
        ours.len(),
        theirs.len()
    );
    assert_ne!(ours, cooked_bytes(&cook(), CHARACTER_RAMP_ID), "the edit is in the cooked ramp");
    // Both cooks above share the repository's cache, and the editor's cooks for the desktop, so the second most
    // likely took the first's ramp from it. The edited ramp alone, cooked by the same command line into a cache
    // of its own, is a bake of its own.
    let alone = dir.join("alone");
    let folder = alone.join("content/lookdev/character");
    std::fs::create_dir_all(&folder).expect("its folder");
    for name in ["character.ramp.ron", "character.ramp.ron.meta"] {
        std::fs::copy(ramp.with_file_name(name), folder.join(name)).expect("the edited ramp");
    }
    let own = CookPlan {
        pipeline: plan.pipeline.clone(),
        source: alone.join("content"),
        loose: alone.join("target/content/loose/desktop"),
        packs: alone.join("target/content/desktop"),
        cache: alone.join("target/content/cache"),
        code: None,
        target: "desktop",
        editor: false,
    };
    std::fs::create_dir_all(&own.packs).expect("its folder");
    let mut cooker = Cooker::new(Box::new(Pipeline::new(own.clone())));
    cooker.ask(0.0);
    let baked = cooker.settle().expect("a cook ran");
    assert!(baked.is_ok(), "the ramp alone cooks: {baked:?}");
    assert!(cooked_bytes(&own.packs, CHARACTER_RAMP_ID) == ours, "a bake of its own, in a cache of its own");

    let (edited_host, unedited_host) =
        (Host::with_content_at(&desktop.packs), Host::with_content_at(&cook()));
    let mut edited = Vec::new();
    for tier in RAMP_TIERS {
        harness.state_mut().run(Command::LookTier(tier)).expect("a tier");
        settle_look(&mut harness, &mut view, &gpu, &painter);
        let stage = view.look_stage().expect("the look-dev stage");
        assert_eq!(stage.quality.active().id, tier);
        assert_eq!(builds_on_frames(stage), (0, 0, 0), "{tier:?}: {}", stage.renderer.first_use_report());
        let shell = painter.paint(&gpu, &harness);
        let rect = harness.state_mut().viewport().rect().expect("shown");
        let (_, size) = on_pixels(rect, 1.0);
        let at = harness.state().look_view();
        let capture = |host: &Host| {
            let desc = LookDevDesc::new(
                host,
                &gpu,
                (Shot::Hero, tier, at.hour),
                TownLook::default(),
                game_combat::playable::KIND,
            );
            let mut stage = lookdev::stand(host, Arc::clone(&gpu), desc).expect("the typed stand");
            Image {
                width: size.0,
                pixels: lookdev::capture(&mut stage, size, SETTLING_FRAMES).expect("its capture"),
            }
        };
        let (frame, plain) = (capture(&edited_host), capture(&unedited_host));
        is_a_picture(&frame, &format!("ramp_stop_{}", tier.key()));
        let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
        println!(
            "{tier:?}: {count} of {all} pixels differ from a capture of `cargo xtask content`'s cook, by at most {most}"
        );
        assert_look_runs_agree(most, count, &format!("the edited ramp at {tier:?}"));
        // It discriminates: the edited pane is not what the unedited cook draws.
        let (most, count, _) = differences(&plain, &shell, rect, 1.0, 0);
        println!("{tier:?}: {count} pixels differ from a capture of the unedited cook, by at most {most}");
        assert!(
            most > 4 || count > 24,
            "{tier:?}: the edited pane is out of the look bound of the unedited cook"
        );
        edited.push((tier, rect, shell.cropped(rect), plain, frame, all));
    }
    // The pane without the edit, at each tier: its undo saved and cooked as the edit was, so the viewport's bar, and
    // with it the viewport's size, reads as it did with the edit.
    let undone = r##"(version: 1, commands: [Undo, Save])"##;
    harness.state_mut().run_script(&Script::parse(undone).expect("a script")).expect("runs");
    let waited = Stopwatch::start();
    while harness.state().cooks_landed() < 2 {
        assert!(waited.elapsed().as_secs() < 300, "the undo's cook never landed");
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        std::thread::sleep(Duration::from_millis(10));
    }
    for (tier, rect, pane, plain, frame, all) in edited {
        harness.state_mut().run(Command::LookTier(tier)).expect("a tier");
        settle_look(&mut harness, &mut view, &gpu, &painter);
        assert_eq!(view.look_stage().expect("the look-dev stage").quality.active().id, tier);
        let shell = painter.paint(&gpu, &harness);
        assert_eq!(
            harness.state_mut().viewport().rect(),
            Some(rect),
            "{tier:?}: the same viewport on both sides"
        );
        let (most, count, _) = differences(&plain, &shell, rect, 1.0, 0);
        assert_look_runs_agree(most, count, &format!("the undone ramp at {tier:?}"));
        // The edit shows, where the ramp is worn: the pane moved where the two cooks' captures differ, which is the
        // skin the ramp shades, and nowhere else but for noise. At most 48 pixels may disagree, twice the look bound
        // (`assert_look_runs_agree`'s 24, one for each pair); the measured runs had none.
        let (worn, moved, disagree) = moved_where(&plain, &frame, &shell.cropped(rect), &pane);
        println!(
            "{tier:?}: the edit moved {moved} of the viewport's {all} pixels; the cooks' captures differ in {worn}, \
             and the two disagree in {disagree}"
        );
        assert!(worn > SKIN_FLOOR && worn < all / 2, "{tier:?}: the skin the ramp shades is {worn} pixels");
        assert!(moved > SKIN_FLOOR && moved < all / 2, "{tier:?}: the edit moved {moved} pixels");
        assert!(disagree <= 48, "{tier:?}: the pane moved where the ramp isn't worn: {disagree} pixels");
    }
    assert_eq!(view.stands(), 3, "stood once, and again on each landed cook");
    drop((harness, view));
    let _ = std::fs::remove_dir_all(dir);
}

/// The look-dev character's graph, by its sidecar's ID.
const CHARACTER_GRAPH_ID: &str = "b7f2c9a4-6e13-4d8a-a5c0-1e94d7b23f68";

/// Passes and frames, as a window runs them, until the editor has landed `count` cooks.
fn land_cooks(
    harness: &mut Harness<'_, Editor>,
    view: &mut StageView,
    gpu: &Arc<GpuContext>,
    painter: &Painter,
    count: u64,
) {
    let waited = Stopwatch::start();
    while harness.state().cooks_landed() < count {
        assert!(
            waited.elapsed().as_secs() < 300,
            "cook {count} never landed: {:?}",
            harness.state().cook_refusal()
        );
        harness.step();
        view.draw(gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A run the viewport played with no key held, for a stage of its own to play again: its moves and documents, and
/// each frame's time and size. Its textures were whole from its first frame ([`StageView::set_run_textures`]): a run
/// streams them as the game does, a level landing on whichever frame its read and raise finish, and the frame's
/// histories carry the difference to the run's end. Two captures of one streamed run differed in up to 3,435 pixels
/// by up to 8 codes; with only the first frame streamed, a run of 151 frames still ended 4,879 pixels up to 29 codes
/// from one whole throughout, and under load the pane and a capture of its run ended 11 or 21 pixels apart, as the
/// levels the first frames drew differed (M6 line 51).
struct Ran {
    moves: LiveMoves,
    documents: FightDocuments,
    frames: Vec<(f64, (u32, u32))>,
}

/// The frame `ran` ended on, as a stage stood on `host`'s cook draws it: the run from its first step, a frame for
/// each of its frames, over the same times and at the same sizes, its textures whole from its first frame, as the
/// run's are ([`Ran`]).
fn capture_run(host: &Host, gpu: &Arc<GpuContext>, ran: &Ran) -> Image {
    let option = CombatOption::Fight { script: None, party: false };
    let mut stage =
        stand_fight(host, gpu, &option, ran.documents.clone(), ran.moves.clone()).expect("the run stands");
    stage.show.controls = Some(controls_of(&ran.documents).expect("the game's bindings"));
    stage.capture_textures = CaptureTextures::Whole;
    let mut driver = FixedStepDriver::new(FixedStepConfig::default());
    let mut last = ran.frames[0].0;
    let mut image = None;
    for (index, &(now, (width, height))) in ran.frames.iter().enumerate() {
        let frame_time = Duration::from_secs_f64(now - std::mem::replace(&mut last, now));
        let steps = driver.advance(frame_time);
        for _ in 0..steps.count {
            stage.fixed_step();
        }
        let dt = frame_time.as_secs_f32();
        let show = &mut stage.show.fight.show;
        show.drive_camera(dt, sapphire_math::Vec2::ZERO, 0.0);
        show.end_cue_frame(&mut stage.scene, dt, dt, steps.alpha, &mut ());
        let target = stage.target(width, height, wgpu::TextureUsages::COPY_SRC);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        if index + 1 == ran.frames.len() {
            let readback = Readback::new(&stage.gpu, width, height);
            stage.render(&view, steps.alpha, |graph, target| readback.record(graph, target)).expect("draws");
            stage.check_gpu().expect("no errors");
            image = Some(Image { width, pixels: readback.read(&stage.gpu).expect("reads") });
        } else {
            stage.render(&view, steps.alpha, |_, _| {}).expect("draws");
        }
        stage.scene.end_frame();
    }
    image.expect("a frame")
}

/// An independent capture must be repeatable before it can judge the pane. Never
/// substitute a closer second reference for the first.
fn compare_repeats(
    frame: &Image,
    again: &Image,
    shell: &Image,
    rect: egui::Rect,
    scale: f32,
    name: &str,
) -> Option<String> {
    let (most, count, _) = differences(frame, again, egui::Rect::ZERO, 1.0, 0);
    let stable = agrees(most, count, &format!("{name}_references"), (1, 4));
    let (most, count, _) = differences(frame, shell, rect, scale, 0);
    let first = agrees(most, count, &format!("{name}_pane"), (1, 4));
    let (most, count, _) = differences(again, shell, rect, scale, 0);
    let second = agrees(most, count, &format!("{name}_pane_again"), (1, 4));
    let reason = failure_of(stable, first, second)?;
    for (image, which) in [(frame, "capture"), (again, "again"), (shell, "shell")] {
        keep(image, &format!("{name}_{which}"));
    }
    Some(format!("{name}: {reason}"))
}

fn failure_of(stable: bool, first: bool, second: bool) -> Option<&'static str> {
    if !stable {
        Some("renderer repeatability failed, pane parity unresolved")
    } else if !first || !second {
        Some("pane differs from repeatable captures")
    } else {
        None
    }
}

#[test]
fn independent_capture_failure_is_distinct_from_a_stale_pane() {
    let plain = Image { width: 10, pixels: vec![0; 400] };
    let wrong = Image { width: 10, pixels: vec![5; 400] };
    let matches = |a, b| {
        let (most, count, _) = differences(a, b, egui::Rect::ZERO, 1.0, 0);
        verdicts(most, count, (1, 4))[0]
    };
    let compare =
        |again, pane| failure_of(matches(&plain, again), matches(&plain, pane), matches(again, pane));
    assert_eq!(compare(&plain, &plain), None);
    assert!(compare(&wrong, &plain).unwrap().contains("parity unresolved"));
    assert!(compare(&plain, &wrong).unwrap().contains("pane differs"));
}

/// Exit test 9's graph clause (M6 T17b, Z1). The graph pane draws no stage, so its half is its live state, by value,
/// and the viewport beside it has the pixels. A script moves the heroine's standing sample off the ground blend's
/// rest point, so standing plays a share of the slow walk, and saves; once the save's cook lands, a run in the
/// viewport (a fighter the fixed step poses takes her graph's pose only once it has stepped):
///
/// - draws the frame a stage stood on a `cargo xtask content` cook of the same edit does after the same frames, to
///   the bound two runs of the renderer agree to ([`assert_runs_agree`]), and not the one the unedited cook gives,
///   with no pipeline built on first use;
/// - shows on the pane the live state a fight with no renderer comes to on that cook at the same tick, value for
///   value, and not the unedited cook's.
///
/// Its undo, saved and cooked, gives back the document's bytes, the pixels and the live state.
#[test]
#[ignore = "needs a GPU, the desktop cook and this tree's pipeline (cargo xtask content makes both); its cooks fill the cache"]
fn a_graphs_edit_shows_on_its_pane_and_the_stage_after_its_cook() {
    // How far each run plays, a step a frame. Each of its frames draws its textures whole, the first too ([`Ran`]):
    // 150 ticks didn't wear out a streamed first frame in the frame's histories (M6 line 51).
    const TICK: u64 = 150;
    let (dir, plan) = cooked_copy("graph_edit");
    let graph = dir.join("content/lookdev/character/character.animgraph.ron");
    let before = std::fs::read(&graph).expect("the graph");
    let cooked_before = cooked_bytes(&plan.packs, CHARACTER_GRAPH_ID);
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut editor = Editor::new(Options {
        file: Some(dir.join("content/combat/player/player.moves.ron")),
        content: Some(plan.packs.clone()),
        link: None,
        pipeline: None,
        game: None,
    });
    editor.documents_mut().set_roots(vec![dir.join("content")]);
    editor.documents_mut().rescan().expect("a look");
    editor.cook_with(Box::new(Pipeline::new(plan.clone())));
    editor.shell_mut().open(Pane::Viewport);
    let mut harness = harness_on(&painter, editor, (1400.0, 900.0), 1.0);
    let mut view = StageView::default();
    view.set_run_textures(CaptureTextures::Whole);
    harness.state_mut().run(Command::Open(graph.clone())).expect("the heroine's graph opens");
    harness.state_mut().run(Command::GraphScope(vec!["locomotion".to_owned()])).expect("its machine");
    settle(&mut harness, &mut view, &gpu, &painter);

    // A run in the viewport to [`TICK`] with no key held, so she stands: the shell then, the viewport's rectangle in it, the live state and the run.
    let run = |harness: &mut Harness<'_, Editor>, view: &mut StageView| {
        harness.state_mut().play_in_viewport(None);
        assert!(harness.state_mut().viewport().asked_for().is_some(), "refused");
        let mut frames = Vec::new();
        loop {
            harness.step();
            let frame = harness.state_mut().viewport_frame();
            let now = frame.now;
            view.draw(&gpu, &mut painter.renderer.write(), frame);
            assert_eq!(harness.state_mut().viewport().note(), None);
            let drawn = view.frame().expect("drawn").size();
            frames.push((now, (drawn.width, drawn.height)));
            let content = &view.stage().expect("stood").content;
            assert!(content.textures_settled(), "frame {} drew every texture whole", frames.len());
            let tick = simulated(view).tick();
            assert!(tick <= TICK, "a step a frame");
            if tick == TICK {
                break;
            }
        }
        let shell = painter.paint(&gpu, harness);
        let rect = harness.state_mut().viewport().rect().expect("shown");
        let live = *harness.state_mut().viewport().graph_snapshot().expect("a run's graph is live");
        let snapshot = view.snapshot().expect("a run");
        let ran = Ran { moves: snapshot.moves().clone(), documents: snapshot.fight().clone(), frames };
        // The pane reads it a pass behind the viewport's draw.
        harness.run_steps(1);
        let editor = harness.state();
        let pane = editor.graph_view().expect("the pane shows the machine");
        let ringed = pane.live().and_then(|key| pane.state_of(key)).expect("a state is ringed");
        let machine = sapphire_core::Name::new("locomotion");
        let trace = live.layers().iter().find(|trace| trace.machine == machine).expect("locomotion plays");
        assert_eq!(sapphire_core::Name::intern(ringed), trace.state, "the pane rings the live state");
        let stage = view.stage().expect("stood");
        assert_eq!(fight_builds_on_frames(stage), (0, 0, 0), "{}", stage.renderer.first_use_report());
        stop(harness, view, &gpu, &painter);
        (shell, rect, live, ran)
    };
    // The same live state with no renderer, on `host`'s cook.
    let alone = |host: &Host, ran: &Ran| {
        let combat = headless_on(host, &ran.moves, None, TICK);
        let [player, _] = combat.simulation().overhead_presentation_pair().expect("two bodies");
        let mut live = sapphire_anim::GraphSnapshot::default();
        assert!(combat.simulation().body_graph_snapshot(player, &mut live), "the heroine's graph");
        live
    };

    let edit = r##"(version: 1, commands: [
        SetProperty(path: "machines[\"locomotion\"].states[\"ground\"].plays[0].samples[0].at[1]", value: "-0.4"),
        Save])"##;
    harness.state_mut().run_script(&Script::parse(edit).expect("a script")).expect("runs");
    assert_ne!(std::fs::read(&graph).expect("saved"), before, "saved");
    land_cooks(&mut harness, &mut view, &gpu, &painter, 1);
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None);

    // `cargo xtask content`'s cook of the same copy, by its own command line, through the repository's cache.
    let mut desktop =
        CookPlan::for_cook(&dir.join("target/content/desktop"), Some(&plan.pipeline)).expect("a plan");
    (desktop.cache, desktop.code) = (plan.cache.clone(), plan.code.clone());
    std::fs::create_dir_all(&desktop.packs).expect("its folder");
    let mut cooker = Cooker::new(Box::new(Pipeline::new(desktop.clone())));
    cooker.ask(0.0);
    let cooked = cooker.settle().expect("a cook ran");
    assert!(cooked.is_ok(), "the copy cooks: {cooked:?}");
    let ours = cooked_bytes(&plan.packs, CHARACTER_GRAPH_ID);
    assert!(ours == cooked_bytes(&desktop.packs, CHARACTER_GRAPH_ID), "one graph from both cooks");
    assert_ne!(ours, cooked_before, "the edit is in the cooked graph");

    let (edited_host, unedited_host) = (Host::with_content_at(&desktop.packs), host());
    let (shell, rect, live, ran) = run(&mut harness, &mut view);
    assert_eq!(live, alone(&edited_host, &ran), "the live state is that cook's");
    assert_ne!(live.layers(), alone(&unedited_host, &ran).layers(), "and not the unedited cook's");
    let frame = capture_run(&edited_host, &gpu, &ran);
    is_a_picture(&frame, "graph_edit");
    let (most, count, _) = differences(&capture_run(&unedited_host, &gpu, &ran), &shell, rect, 1.0, 0);
    println!("graph_edit: {count} pixels differ from a capture of the unedited cook, by at most {most}");
    let again = capture_run(&edited_host, &gpu, &ran);
    let edited = compare_repeats(&frame, &again, &shell, rect, 1.0, "graph_edit");
    assert!(most > 4 && count > 100, "the edit shows: {count} pixels, by at most {most}");

    let undone = r##"(version: 1, commands: [Undo, Save])"##;
    harness.state_mut().run_script(&Script::parse(undone).expect("a script")).expect("runs");
    assert_eq!(std::fs::read(&graph).expect("saved"), before, "the document's bytes again");
    land_cooks(&mut harness, &mut view, &gpu, &painter, 2);
    settle(&mut harness, &mut view, &gpu, &painter);
    let (shell, rect, live, ran) = run(&mut harness, &mut view);
    assert_eq!(live, alone(&unedited_host, &ran), "the live state undone");
    let frame = capture_run(&unedited_host, &gpu, &ran);
    let again = capture_run(&unedited_host, &gpu, &ran);
    let undone = compare_repeats(&frame, &again, &shell, rect, 1.0, "graph_undone");
    drop((harness, view));
    let _ = std::fs::remove_dir_all(dir);
    let failures: Vec<_> = edited.into_iter().chain(undone).collect();
    assert!(failures.is_empty(), "{failures:?}");
}

const WEATHER_DAY: &str = include_str!("zones/weather_day.zone.ron");

/// A folder of its own for a weather pane test: the weather fixture's zone, the presets and the cave biome's look
/// beside it. The zone's path, and the library's.
fn weather_day(name: &str) -> (PathBuf, PathBuf) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let content = root().join("content");
    for (from, to) in [
        ("weather/presets.weather.ron", "presets.weather.ron"),
        ("looks/biomes/cave_day.ron", "cave_day.ron"),
    ] {
        std::fs::copy(content.join(from), dir.join(to)).expect("a copy");
    }
    let zone = dir.join("weather_day.zone.ron");
    std::fs::write(&zone, WEATHER_DAY).expect("the zone");
    (zone, dir.join("presets.weather.ron"))
}

/// The weather pane at each point of a scripted walk through the fixture's day (M6 Y8), at Desktop-High and
/// Mobile-Low: the morning's slot settled, halfway through the change into the rain at 10:00, the storm, the peak's
/// region of snow and the cave's volume, its look over the rain. Each, settled, draws what a plain look-dev capture of
/// the town with the scrub's weather does ([`Scrubbed::town_look`](sapphire_editor::weather::Scrubbed::town_look)):
/// the states, their blend and the shares the day leaves, and the volume's look over the town. The sandbox's
/// `look_dev` test holds the flags the pane prints for each to that capture, so the pane draws a sandbox capture.
#[test]
#[ignore = "needs a GPU and a cook"]
fn the_weather_pane_draws_a_look_dev_capture_at_each_point_of_a_scrub() {
    let gpu = device();
    let (zone, library) = weather_day("weather_pane");
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &zone);
    harness.state_mut().run(Command::Open(library)).expect("the library");
    let mut view = StageView::default();
    let mut apart = Vec::new();
    for tier in [TierId::DesktopHigh, TierId::MobileLow] {
        harness.state_mut().run(Command::WeatherTier(tier)).expect("a tier");
        for (name, commands) in [
            ("morning", "WeatherStand(None), WeatherScrub(8.0)"),
            ("into_rain", "WeatherScrub(10.25)"),
            ("storm", "WeatherScrub(17.0)"),
            ("peak", r#"WeatherStand(Some("peak")), WeatherScrub(13.0)"#),
            ("cave", r#"WeatherStand(Some("cave"))"#),
        ] {
            let script = format!("(version: 1, commands: [{commands}])");
            harness.state_mut().run_script(&Script::parse(&script).expect("a script")).expect("runs");
            let scrubbed = harness.state_mut().weather_scrub().expect("a scrub").expect("it reads");
            let at = harness.state().weather_view().clone();
            if name == "into_rain" {
                assert_eq!(scrubbed.blend.live().count(), 2, "mid-change: {:?}", scrubbed.blend);
            }
            assert_eq!(scrubbed.over.is_some(), name == "cave", "{name}: the volume's look");
            println!(
                "{name} {}: sapphire_sandbox {}",
                tier.name(),
                scrubbed.sandbox_args(&at).expect("the presets").join(" ")
            );
            let name = format!("weather_{name}_{}", tier.key());
            let measured = stage_against(
                (&mut harness, &mut view, &gpu, &painter),
                (tier, at.hour),
                &scrubbed.town_look(),
                &name,
            );
            apart.push((name, measured));
        }
    }
    println!("{apart:?}");
}

/// Eye adaptation's preview on the weather pane (M6 V4): its stage keeps adaptation off by default, as the capture
/// whose flags the pane prints does, so the pass doesn't run and the pane reads nothing; `WeatherAdaptation(true)`
/// stands the stage again with the pass running on Desktop-High and its reading read back; off again, none. Switched
/// on, and after each scrub, the pane holds its capture command until a reading of what the stage draws now lands,
/// since till then it can't know the offset: before the stage draws the change, and on its first frame, whose reading
/// comes back a few frames late while the old one's is in. A tier picked and picked back holds it only meanwhile.
#[test]
#[ignore = "needs a GPU and a cook"]
fn the_weather_panes_switch_turns_eye_adaptation_on() {
    let gpu = device();
    let (zone, library) = weather_day("weather_adaptation");
    // The cave volume's look lifted 2 EV over its own key, so its stand reads past the dead band's bright edge and
    // the eye has an offset to settle at: the town alone reads inside the band at every hour.
    let cave = library.with_file_name("cave_day.ron");
    let look = std::fs::read_to_string(&cave).expect("the cave's look");
    assert_eq!(look.matches("exposure: 1.2,").count(), 1, "the cave's one exposure key");
    std::fs::write(&cave, look.replace("exposure: 1.2,", "exposure: 3.2,")).expect("lifted");
    let painter = Painter::new(&gpu, SRGB);
    let mut harness = look_harness(&painter, &zone);
    harness.state_mut().run(Command::Open(library)).expect("the library");
    let mut view = StageView::default();
    for on in [false, true, false] {
        harness.state_mut().run(Command::WeatherAdaptation(on)).expect("the switch");
        if on {
            // The stage still stands without the preview: no reading says what it will draw.
            let why = harness.state_mut().weather_capture().expect("a scrub").expect_err("no reading yet");
            assert!(why.contains("hasn't read"), "{why}");
        }
        settle_look(&mut harness, &mut view, &gpu, &painter);
        // At noon in the town the eye draws no offset, so with its reading landed the pane prints a command.
        harness.state_mut().weather_capture().expect("a scrub").expect("the authored exposure drawn");
        let stage = view.look_stage().expect("the look-dev stage");
        assert_eq!(stage.quality.active().id, TierId::DesktopHigh);
        assert_eq!(stage.renderer.stats().post.adaptation, on, "the pass runs only with the switch on");
        assert_eq!(stage.renderer.settings().adaptation, on);
        assert_eq!(harness.state_mut().viewport().adaptation().is_some(), on, "a reading only with it on");
    }
    // A still preview's clock never moves, so the eye settles at once at what each scrub point wants, and the stage
    // draws that offset. The town's points read inside the dead band (-2.36 to -3.55 EV exposed, the key -3.0 and the
    // band ±1.25), as its key was tuned to, so they draw none; the lifted cave reads past it, so without the pane's
    // settle its held clock would leave the offset at 0 while the frame wants one.
    harness.state_mut().run(Command::WeatherAdaptation(true)).expect("the switch");
    let mut read = Vec::new();
    for (name, commands) in [
        ("noon", "WeatherStand(None), WeatherScrub(13.0)"),
        ("night", "WeatherScrub(23.5)"),
        ("before_dawn", "WeatherScrub(3.0)"),
        ("storm", "WeatherScrub(17.0)"),
        ("cave_night", r#"WeatherStand(Some("cave")), WeatherScrub(23.5)"#),
    ] {
        let script = format!("(version: 1, commands: [{commands}])");
        harness.state_mut().run_script(&Script::parse(&script).expect("a script")).expect("runs");
        for drawn in ["before a frame", "on the first frame"] {
            let why =
                harness.state_mut().weather_capture().expect("a scrub").expect_err("no reading of it yet");
            assert!(why.contains("hasn't read"), "{name}, {drawn}: {why}");
            harness.step();
            view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        }
        settle_look(&mut harness, &mut view, &gpu, &painter);
        let reading = harness.state_mut().viewport().adaptation().expect("a reading");
        assert!(!reading.non_finite && reading.dropped == 0 && reading.resets == 0, "{name}: {reading:?}");
        assert_eq!(reading.offset_milli_ev, reading.wanted_milli_ev, "{name}: settled at once: {reading:?}");
        read.push((name, reading.exposed_milli_ev, reading.offset_milli_ev));
    }
    println!("{read:?}");
    let (_, exposed, offset) = read.last().copied().expect("the cave");
    assert!(exposed > -3_000 + 1_250 && offset < 0, "the lifted cave closes the eye: {read:?}");
    // There the pane prints no capture, whose flags would draw the authored exposure; with the preview off, it does.
    let why = harness.state_mut().weather_capture().expect("a scrub").expect_err("an offset drawn");
    assert!(why.contains("Eye adaptation's preview draws"), "{why}");
    harness.state_mut().run(Command::WeatherAdaptation(false)).expect("the switch");
    harness.state_mut().weather_capture().expect("a scrub").expect("the preview off");

    // A tier picked and picked back before it lands (M6 T15a) draws no frame of its own: the frames drawn meanwhile
    // are the tier's that draws, so once it's picked back their reading stands for the view, with no frame more.
    settle_look(&mut harness, &mut view, &gpu, &painter);
    let script = "(version: 1, commands: [WeatherStand(None), WeatherScrub(13.0), WeatherAdaptation(true)])";
    harness.state_mut().run_script(&Script::parse(script).expect("a script")).expect("runs");
    let mut pace = WindowPace::default();
    let mut pass = |harness: &mut Harness<'_, Editor>, view: &mut StageView| {
        harness.step();
        view.draw(&gpu, &mut painter.renderer.write(), harness.state_mut().viewport_frame());
        pace.frame(&gpu);
    };
    // Stood again with the preview, it settles on while a build that never lands is in flight.
    pass(&mut harness, &mut view);
    view.look_stage().expect("the look-dev stage").slow_tier_builds(u32::MAX);
    harness.state_mut().run(Command::WeatherTier(TierId::MobileHigh)).expect("a tier");
    for _ in 0..2 * SETTLING_FRAMES + 8 {
        pass(&mut harness, &mut view);
    }
    assert!(view.look_stage().expect("the look-dev stage").tier_change_coming(), "building");
    let why = harness.state_mut().weather_capture().expect("a scrub").expect_err("a tier not drawn");
    assert!(why.contains("hasn't read"), "{why}");
    harness.state_mut().run(Command::WeatherTier(TierId::DesktopHigh)).expect("back");
    pass(&mut harness, &mut view);
    assert!(!harness.state_mut().viewport().is_settling(), "nothing more to draw");
    harness.state_mut().weather_capture().expect("a scrub").expect("the reading of the tier that drew");
}

/// The grove's document with the shipped foliage samples' meshes for its kinds (`sapphire_stage::foliage`'s
/// levelled tree, bush and grass): its oaks the levelled tree (`tree_levels.glb`, four levels and a canopy
/// proxy, which the pane previews), its ferns the bush and its grass clumps the grass.
fn sampled_grove() -> String {
    foliage_cook::GROVE
        .replace("2b0f0d43-6d4e-4b59-9b1f-5f3c6f0b8e21", "b06d6054-811b-4bcb-b585-028c1b892d11")
        .replace("8f5a7c1e-0c3d-4e1b-a2f6-3d9e4b7c5a10", "a24406d9-3d40-4468-b165-d8eaa06d10bf")
        .replace("4d2c6b8a-1e3f-4a5b-9c7d-0e1f2a3b4c5d", "14d8adcb-6683-4cdd-babd-a3433d3dac33")
}

/// Copies the folder `from` into `to`, file by file.
fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a folder");
    for entry in std::fs::read_dir(from).expect("the folder") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copied");
        }
    }
}

/// Names the pack `name` in the release of the cook at `cook`, as a cook of it would have.
fn release_too(cook: &Path, name: &str) {
    use sapphire_assets::manifest::{Manifest, ReleasedPack};
    let path = cook.join("release.smanifest");
    let mut release = Manifest::read(&std::fs::read(&path).expect("the release")).expect("it reads");
    let pack = std::fs::read(cook.join(sapphire_assets::pack::file_name(name))).expect("the pack");
    let header = sapphire_assets::pack::PackHeader::read(&pack).expect("a header");
    release.packs.retain(|released| released.name != name);
    let released = ReleasedPack {
        name: name.to_owned(),
        size: pack.len() as u64,
        header_hash: header.hash(),
        group: None,
    };
    release.packs.push(released);
    release.packs.sort_by(|a, b| a.name.cmp(&b.name));
    std::fs::write(&path, release.encode(&[]).expect("encodes")).expect("written");
}

/// The foliage pane's cell drawn in the viewport (M6 G2c, G7's 3D preview) is what a capture of the same
/// draws: a zone's stage with the cook's set of the cell in the foliage field, through the same
/// `Content::preview_zone_field` the foliage pane's viewport calls, every grass chunk placed. It proves the
/// pane draws what a stage given the same preview does, not what a zone's streamer places there (`scripts.rs`
/// holds the preview's set and meshes to the cook's). The grove's kinds are the shipped samples' meshes, its
/// cook the shipped one with the grove's pack beside it (its zone, its `.sfoliage` and its sets), so the
/// plants are real meshes the field draws: the pane shows plants a stage without the field doesn't, and the
/// field drew them. The pane's Viewport row (G3's levels and proxies previewed) shows what a capture with the
/// same renderer preview does too: every plant at its coarsest level, the trees drawing their canopy proxies.
///
/// The grove stands on a terrain (M6 G8), so its grass shows with its plants: the clumps the preview holds are the
/// plan's, which `foliage_grass.rs` holds to the ring's placement by stable ID, and `sapphire_stage`'s `grass_ring`
/// tests the ring to the same.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_foliage_cell_shows_what_a_capture_of_its_field_does() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("foliage_cell");
    let _ = std::fs::remove_dir_all(&dir);
    let grove = foliage_cook::Grove::on_terrain_with(&dir, &sampled_grove());
    copy_folder(&cook(), &grove.cook);
    grove.cook();
    release_too(&grove.cook, "grove");
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut editor = foliage_cook::editor(&grove);
    editor.shell_mut().open(Pane::Viewport);
    let script = Script::parse("(version: 1, commands: [OpenPane(Foliage), FoliageCell(Some((-1, -1)))])")
        .expect("a script");
    editor.run_script(&script).expect("runs");
    let mut harness = harness_on(&painter, editor, (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "the cell's plants are drawn");
    let field = view.stage().expect("stood").renderer.stats().foliage_field;
    println!("the field: {field:?}");
    assert!(field.kinds == 3 && field.plants > 0 && field.draws > 0, "the field drew the cell: {field:?}");

    let shell = painter.paint(&gpu, &harness);
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let drawn = read_texture(&gpu, view.frame().expect("drawn"));
    assert_eq!(differences(&drawn, &shell, rect, 1.0, 0).1, 0, "the pane is its frame");
    let outside = view.stage().expect("stood").show.outside;
    assert!(outside.is_some(), "a cell's view is from outside");
    let preview = harness.state_mut().foliage_preview().expect("a foliage document").expect("a preview");
    let (foliage, pack, cell) = (preview.foliage, preview.pack.clone(), preview.cell);
    let (laid, set, grass) = (preview.laid.clone(), preview.set.clone(), preview.grass.clone());
    assert!(grass.len() > 100, "the cell's grass: {} clumps", grass.len());

    // A capture: a zone's stage, the cell laid out, and its set and `grass` placed in the field.
    let capture_with =
        |placed: bool, grass: &[sapphire_zone::foliage::Placed], view: Option<FieldPreview>| {
            let mut stage = stand_zone_stage(&Host::with_content_at(&grove.cook), &gpu).expect("stands");
            stage.show.outside = outside;
            capture(&mut stage, &[pixels], |stage, _| {
                let Stage { scene, content, renderer, gpu, .. } = stage;
                renderer.set_field_preview(view);
                let layout = scene.lay_out_zone(content, &pack, &laid, renderer, gpu).expect("laid out");
                assert!(layout.missing.is_empty(), "{layout:?}");
                if placed {
                    let set = sapphire_zone::ScatterSet::read(&set).expect("a set");
                    content
                        .preview_zone_field(foliage, &[([cell.x, cell.z], set, grass)], renderer, gpu)
                        .expect("placed");
                }
            })
        };
    let capture_cell = |placed: bool, view: Option<FieldPreview>| capture_with(placed, &grass, view);
    let frame = capture_cell(true, None);
    is_a_picture(&frame, "foliage_cell");
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!("the cell: {count} of {all} pixels differ, by at most {most}");
    assert_runs_agree(most, count, "the foliage cell");
    let bare = capture_cell(false, None);
    let (_, plants, _) = differences(&bare, &shell, rect, 1.0, 0);
    assert!(plants > 5000, "the plants show: {plants} pixels differ from the cell without them");
    let mown = capture_with(true, &[], None);
    let (_, blades, _) = differences(&mown, &shell, rect, 1.0, 0);
    println!("the cell's grass is {blades} pixels");
    assert!(blades > 1000, "the grass shows: {blades} pixels differ from the cell without it");

    // The pane's preview of G3's bake: every plant at LOD3 (each kind at its last), the trees' proxies drawn.
    let coarse = FieldPreview { level: Some(3), proxies: true, ..FieldPreview::default() };
    harness
        .state_mut()
        .run(Command::FoliageView { level: coarse.level, proxies: coarse.proxies })
        .expect("a view");
    settle(&mut harness, &mut view, &gpu, &painter);
    let field = view.stage().expect("stood").renderer.stats().foliage_field;
    println!("the field previewed: {field:?}");
    // The trees at LOD3; the bush and the grass, of one level each, at theirs.
    let [single, middle, more, last] = field.plants_by_level;
    assert!(last > 0 && single > 0 && middle + more == 0, "each kind at its last level: {field:?}");
    let shell = painter.paint(&gpu, &harness);
    let previewed = capture_cell(true, Some(coarse));
    let (most, count, all) = differences(&previewed, &shell, rect, 1.0, 0);
    println!("the cell previewed: {count} of {all} pixels differ, by at most {most}");
    assert_runs_agree(most, count, "the foliage cell previewed");
    let (_, apart, _) = differences(&frame, &shell, rect, 1.0, 0);
    println!("the preview moves {apart} pixels from the cell as the tier draws it");
    assert!(apart > 1000, "the preview shows another level and the proxies: {apart} pixels");
    // The cook's copy is large: gone once it has proved what it's for.
    drop(harness);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Cooks the grove into `cook` as its zone's pack, `zone_grove`, which the zone pane lays out by the zone's stem, and
/// names it in the cook's release.
fn cook_grove_zone(grove: &foliage_cook::Grove, cook: &Path) {
    cook_grove_zone_with(grove, cook, None);
}

/// [`cook_grove_zone`], with `sets` in place of the grove's own if given: plants where an older cook stood them.
fn cook_grove_zone_with(
    grove: &foliage_cook::Grove,
    cook: &Path,
    sets: Option<std::collections::BTreeMap<sapphire_zone::grid::CellCoord, Vec<u8>>>,
) {
    let grove_there = foliage_cook::Grove { cook: cook.to_owned(), ..grove.clone() };
    match sets {
        Some(sets) => grove_there.cook_with_sets(sets),
        None => grove_there.cook(),
    };
    let pack = sapphire_zone::pack_name("grove");
    let file = |name: &str| cook.join(sapphire_assets::pack::file_name(name));
    std::fs::rename(file("grove"), file(&pack)).expect("named as the zone's pack");
    release_too(cook, &pack);
}

/// The editor's cooker for the grove's zone: each cook it asks for (a save's) is [`cook_grove_zone`] of the files as
/// saved, landed at once.
#[derive(Debug)]
struct GroveZoneCook(foliage_cook::Grove);

impl Runner for GroveZoneCook {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        cook_grove_zone(&self.0, &self.0.cook);
        Ok(Some(Box::new(GroveZoneCooked)))
    }
}

/// [`GroveZoneCook`]'s cook, landed.
#[derive(Debug)]
struct GroveZoneCooked;

impl Running for GroveZoneCooked {
    fn finish(&mut self, _: bool) -> Option<Result<Cooked, CookRefusal>> {
        Some(Ok(Cooked { packs: vec![sapphire_zone::pack_name("grove")], files: Vec::new() }))
    }
}

/// An editor on the grove's zone (`foliage_cook`'s grove on its terrain), as `--run` starts one, its cook the grove's
/// and its roots the grove's content, the viewport's tab in front.
fn grove_zone_editor(grove: &foliage_cook::Grove) -> Editor {
    let mut editor = Editor::new(Options {
        file: Some(grove.foliage.with_file_name("grove.zone.ron")),
        content: Some(grove.cook.clone()),
        link: None,
        pipeline: None,
        game: None,
    });
    editor.documents_mut().set_roots(vec![grove.root.clone()]);
    editor.documents_mut().rescan().expect("a look");
    editor.shell_mut().open(Pane::Viewport);
    editor
}

/// The zone pane draws the zone's terrain, foliage and grass (M6 W14c), and a brush's stroke on the terrain as it
/// goes, before any cook: what a capture stage draws of the same zone laid out from a cook of the stroke's tiles once
/// they're saved, from the same camera, at the same tier and hour, through the same history (the zone as cooked
/// before the stroke, then the cook after it, taken as the viewport takes a cook that lands), but for the plants: a
/// cook stands them on the new heights, the pane where the last cook stood them, until a cook lands in the viewport,
/// which lays the zone out again and draws what a fresh stage stood on that cook draws.
///
/// The zone is the grove on its terrain (`foliage_cook`, a scratch zone the test cooks with its stand-in: 4 by 4
/// cells of 32 m, flat, its plants cooked on its tiles' heights, its meadow's cover growing the grass clumps), its
/// kinds the shipped foliage samples' meshes, beside a copy of the desktop cook, whose character every zone stage
/// holds. The stroke raises the ground about the zone's origin, under the view, by up to 2 m: its tiles reach the
/// pane's stage as the editor's documents hold them (`Content::lay_layout_terrain`), and the grass the ring placed
/// there stands again on the raised ground. A script's stroke runs between two frames, so the pane takes it as a
/// stroke's end: the zone laid out again, its tiles laid on it. A second stroke, held over a settle, shows as it
/// goes, and its end's cook lands in the viewport.
#[test]
#[ignore = "needs a GPU and a cook"]
fn a_stroke_on_the_zone_pane_draws_what_a_capture_of_its_cook_does() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("zone_stroke");
    let _ = std::fs::remove_dir_all(&dir);
    let grove = foliage_cook::Grove::on_terrain_with(&dir, &sampled_grove());
    copy_folder(&cook(), &grove.cook);
    cook_grove_zone(&grove, &grove.cook);
    let sets_before = grove.sets();
    let gpu = device();
    let painter = Painter::new(&gpu, PLAIN);
    let mut harness = harness_on(&painter, grove_zone_editor(&grove), (1200.0, 700.0), 1.0);
    let mut view = StageView::default();
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "the zone is laid out whole");
    let stage = view.stage().expect("stood");
    assert!(stage.renderer.has_terrain(), "the zone's terrain is on the stage");
    let field = stage.renderer.stats().foliage_field;
    let cells = stage.content.zone_field_stats();
    println!("the field: {field:?}; its cells: {cells:?}");
    assert!(
        field.kinds == 3 && field.plants > 0 && field.draws > 0,
        "the field drew the zone's plants: {field:?}"
    );
    assert!(cells.grass_chunks > 0, "the grass ring placed the meadow's grass about the camera: {cells:?}");
    let outside = stage.show.outside;
    assert!(outside.is_some(), "a zone's view is from outside");
    let rect = harness.state_mut().viewport().rect().expect("shown");
    let (_, pixels) = on_pixels(rect, 1.0);
    let before = painter.paint(&gpu, &harness);

    let stroke = r#"(version: 1, commands: [
        Brush(Some((paints: Terrain(Raise(2.0)), radius: 4.0, strength: 1.0, falloff: 0.5))),
        BrushDown(from: (-3.0, 50.0, 0.0), toward: (0.0, -1.0, 0.0), pressure: 1.0),
        BrushTo(from: (0.0, 50.0, 0.0), toward: (0.0, -1.0, 0.0), pressure: 1.0),
        BrushTo(from: (3.0, 50.0, 0.0), toward: (0.0, -1.0, 0.0), pressure: 1.0),
        BrushUp])"#;
    harness.state_mut().run_script(&Script::parse(stroke).expect("a script")).expect("stroked");
    assert_eq!(harness.state().cooks_landed(), 0, "no cook: the pane draws the stroke from the documents");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "the stroke's tiles are drawn");
    let shell = painter.paint(&gpu, &harness);
    let drawn = read_texture(&gpu, view.frame().expect("drawn"));
    assert_eq!(differences(&drawn, &shell, rect, 1.0, 0).1, 0, "the pane is its frame");
    let (_, raised, _) = differences(&before, &shell, egui::Rect::ZERO, 1.0, 0);
    println!("the stroke moves {raised} pixels of the pane");
    assert!(raised > 5000, "the stroke shows on the pane: {raised} pixels");
    let tile = grove.tile(sapphire_zone::grid::CellCoord { x: -1, z: -1 });
    assert!(tile.heights.iter().any(|&height| height > 0), "the stroke's end saved its tiles");

    // A capture: a zone stage of its own laying the zone out whole from the cook before the stroke, then from a
    // cook of the stroke as saved, taken as a cook landing in the viewport is: with `sets`, the plants stand where
    // the cook before the stroke stood them, as the pane's do.
    // Its rounds draw as many frames as the pane has, a settle each, so temporal AA's jitter is at the pane's.
    let pack = sapphire_zone::pack_name("grove");
    let rounds = |view: &StageView| {
        let frames = view.frames();
        assert_eq!(frames % u64::from(SETTLING_FRAMES), 0, "the pane drew whole settles: {frames} frames");
        println!("the pane has drawn {frames} frames");
        vec![pixels; (frames / u64::from(SETTLING_FRAMES)) as usize]
    };
    let sizes = rounds(&view);
    let capture_with = |name: &str, whole: bool, sets: Option<&std::collections::BTreeMap<_, _>>| {
        let cook_dir = dir.join(name);
        let _ = std::fs::remove_dir_all(&cook_dir);
        copy_folder(&grove.cook, &cook_dir);
        let mut stage = stand_zone_stage(&Host::with_content_at(&cook_dir), &gpu).expect("stands");
        stage.show.outside = outside;
        capture(&mut stage, &sizes, |stage, round| {
            let Stage { scene, content, renderer, gpu, .. } = stage;
            if round == 1 {
                cook_grove_zone_with(&grove, &cook_dir, sets.cloned());
                let release = sapphire_assets::manifest::Manifest::read(
                    &std::fs::read(cook_dir.join("release.smanifest")).expect("the release"),
                )
                .expect("it reads");
                let taken = content.take_cook(&release);
                assert!(taken.refused.is_empty(), "the stroke's cook is taken");
                scene.close_layout();
            }
            let layout = if whole {
                scene.lay_out_whole_zone(content, &pack, &[], renderer, gpu)
            } else {
                scene.lay_out_zone(content, &pack, &[], renderer, gpu)
            };
            assert!(layout.expect("laid out").missing.is_empty());
        })
    };
    let frame = capture_with("capture", true, Some(&sets_before));
    is_a_picture(&frame, "zone_stroke");
    keep(&shell, "zone_stroke_pane");
    let (most, count, all) = differences(&frame, &shell, rect, 1.0, 0);
    println!("after a stroke: {count} of {all} pixels differ from a capture of its cook, by at most {most}");
    assert_runs_agree(most, count, "after a stroke");
    // The stroke's own cook stands the plants on the raised ground, which the pane doesn't until a cook lands.
    let cooked = capture_with("capture_cooked", true, None);
    let (_, moved_plants, _) = differences(&cooked, &shell, rect, 1.0, 0);
    println!("the stroke's cook moves {moved_plants} pixels of plants");
    assert!(moved_plants > 4, "the stroke's cook stands plants on the raised ground: {moved_plants} pixels");
    // Without its world, the zone's layout is the sky and nothing: the terrain, the plants and the grass were drawn.
    let bare = capture_with("capture_bare", false, None);
    let (_, ground, _) = differences(&bare, &shell, rect, 1.0, 0);
    println!("the zone's world is {ground} pixels");
    assert!(ground > all / 2, "the terrain and its plants fill the view: {ground} of {all} pixels");

    // A stroke under way shows as it goes, its tiles written into the terrain a frame at a time. Its end is saved
    // and cooked, and the cook lands in the viewport, which lays the zone (no placements) out again on it.
    let held = r#"(version: 1, commands: [
        BrushDown(from: (-3.0, 50.0, 0.0), toward: (0.0, -1.0, 0.0), pressure: 1.0),
        BrushTo(from: (3.0, 50.0, 0.0), toward: (0.0, -1.0, 0.0), pressure: 1.0)])"#;
    harness.state_mut().run_script(&Script::parse(held).expect("a script")).expect("held");
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "the stroke's tiles are drawn as it goes");
    let going = painter.paint(&gpu, &harness);
    let (_, moved, _) = differences(&shell, &going, egui::Rect::ZERO, 1.0, 0);
    println!("a stroke under way moves {moved} pixels of the pane");
    assert!(moved > 1000, "the stroke shows as it goes: {moved} pixels");
    harness.state_mut().cook_with(Box::new(GroveZoneCook(grove.clone())));
    let up = "(version: 1, commands: [BrushUp])";
    harness.state_mut().run_script(&Script::parse(up).expect("a script")).expect("up");
    land_cooks(&mut harness, &mut view, &gpu, &painter, 1);
    settle(&mut harness, &mut view, &gpu, &painter);
    assert_eq!(harness.state_mut().viewport().note(), None, "the cook is laid out");
    let stage = view.stage().expect("stood");
    assert!(stage.renderer.has_terrain(), "the zone is laid out again on the cook that landed");
    let landed = painter.paint(&gpu, &harness);
    // A fresh stage stood on that cook, drawing as many frames as the pane has.
    let fresh_dir = dir.join("capture_fresh");
    let _ = std::fs::remove_dir_all(&fresh_dir);
    copy_folder(&grove.cook, &fresh_dir);
    let mut fresh = stand_zone_stage(&Host::with_content_at(&fresh_dir), &gpu).expect("stands");
    fresh.show.outside = outside;
    let sizes = rounds(&view);
    let last = sizes.len() - 1;
    let frame = capture(&mut fresh, &sizes, |stage, round| {
        let Stage { scene, content, renderer, gpu, .. } = stage;
        // Laid out again for the last settle, as the pane's last one was: a layout is a cut, so its frames from
        // there are a fresh layout's.
        if round == last {
            scene.close_layout();
        }
        let layout = scene.lay_out_whole_zone(content, &pack, &[], renderer, gpu);
        assert!(layout.expect("laid out").missing.is_empty());
    });
    let (most, count, all) = differences(&frame, &landed, rect, 1.0, 0);
    println!(
        "after a cook lands: {count} of {all} pixels differ from a fresh stage on it, by at most {most}"
    );
    assert_runs_agree(most, count, "after a cook lands");
    drop(harness);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the zone pane's layout of a whole zone does again, as a stroke's end and a landed cook lay it out (M6 W14c's
/// review), on the benchmark's nature zone (`cargo xtask bench-content --preset ci --with-content`): the zone laid
/// out whole, then taken down and laid out again from nothing three times, each settled. Counted for each: the bytes
/// the asset server read and decoded, the cells' sets and plants the field took, the terrain's tiles given and the
/// grass chunks the ring placed. A layout again reads nothing: it takes the sets the last one held, as loaded, and
/// the rest is still resident. With `--nocapture` it
/// prints each layout's stand and settle times too, which only a quiet window's run reads (the orchestrator's).
#[test]
#[ignore = "needs a GPU and the benchmark's cook with content"]
fn a_whole_layout_of_the_nature_zone_again_reads_nothing_again() {
    let dir = root().join("target/bench/ci/with-content/desktop");
    assert!(
        dir.join(sapphire_assets::pack::file_name("zone_nature")).exists(),
        "no benchmark cook: `cargo xtask bench-content --preset ci --with-content` makes it"
    );
    let gpu = device();
    let mut stage = stand_zone_stage(&Host::with_content_at(&dir), &gpu).expect("stands");
    let mut read = Vec::new();
    // What the stage stood with before any zone: its character and sky, which the zone's water then builds again with
    // its constant (`FOG_UNDER_WATER`), as a trip to a zone bringing a constant does (M6 Z1c).
    let stood = stage.renderer.built_pipelines().len();
    for round in 0..4 {
        let admitted = stage.content.stats().admitted_total;
        let stopwatch = Stopwatch::start();
        stage.scene.close_layout();
        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        let layout = scene.lay_out_whole_zone(content, "zone_nature", &[], renderer, gpu).expect("laid out");
        assert!(layout.missing.is_empty());
        let stood = stopwatch.elapsed();
        let settled = Stopwatch::start();
        let _ = capture(&mut stage, &[(320, 180)], |_, _| {});
        let settled = settled.elapsed();
        let bytes = stage.content.stats().admitted_total - admitted;
        let shape = stage.renderer.terrain_shape().expect("the nature zone's terrain");
        let field = stage.renderer.stats().foliage_field;
        let cells = stage.content.zone_field_stats();
        println!(
            "layout {round}: {bytes} bytes read; {} tiles given; field {} cells, {} plants; grass {} chunks, {} \
             clumps; stood in {stood:?}, settled in {settled:?} (16 frames)",
            shape.cells[0] * shape.cells[1],
            field.cells,
            field.plants,
            cells.grass_chunks,
            cells.grass_plants,
        );
        assert!(
            field.plants > 0 && cells.grass_chunks > 0,
            "the zone's plants and grass: {field:?} {cells:?}"
        );
        read.push(bytes);
    }
    assert!(
        read[0] > 0 && read[1..].iter().all(|&bytes| bytes == 0),
        "a layout again reads nothing: {read:?}"
    );
    // The layouts build what they draw once, through the pipelines the first declared (exit test 7's "built once"):
    // the grass trail's constant among them, or the field's every piece is built again (M6 W14c's line review).
    let built = stage.renderer.built_pipelines();
    let twice = sapphire_render::built_twice(&built[stood..]);
    assert!(
        twice.is_empty(),
        "built again: {}",
        twice.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
    );
}
