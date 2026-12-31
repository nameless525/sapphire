//! [`Stage`]: a GPU, a renderer, content and a scene, stepped and drawn as one.
//!
//! This is what any app does around [`Scene`] and [`Content`] once it's chosen what to show: make them
//! on one device, run a fixed step, load what's ready, animate, extract, prepare and record. What a frame
//! draws into is the caller's: a texture it owns, or a window's image, since [`Stage::render`] takes a
//! view and nothing else. The frame's order is the one spec §4.5 reads clocks by.
//!
//! [`FrameHooks`] are what a development build adds without this crate knowing it: the sandbox's overlay,
//! hot reload and live link all come through them. `()` adds nothing, and costs nothing.

use std::sync::Arc;
use std::time::Duration;

use crate::LOG_TARGET;
use crate::content::{self, Content, LaidWeather, UploadWatcher};
use crate::material_overrides::MaterialOverrides;
use crate::readback::Readback;
use crate::scene::Scene;
use crate::show::SceneShow;
use sapphire_assets::AssetId;
use sapphire_audio::AudioStats;
use sapphire_core::alloc::{AllocCounts, AllocScope};
use sapphire_core::thermal::ThermalReading;
use sapphire_platform::{AppInitError, Host, Os};
use sapphire_render::color_vision::ColorVision;
use sapphire_render::debug_view::DebugView;
use sapphire_render::graph::{FrameGraph, GraphExecutor, TextureId};
use sapphire_render::quality::{
    DeviceProfile, FrameTiming, GpuTable, Quality, QualitySettings, TierId, TierTable,
};
use sapphire_render::{
    CullPose, MemoryLedger, MeshHandle, PipelineWarmup, RenderSettings, Renderer, TierBuild, TierRefused,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuDebug, GpuInstance, GpuInstanceDesc, TransientDesc, wgpu};
use sapphire_time::Stopwatch;

/// CPU stage measurements, for a caller that reads and resets them each frame. These are
/// scoped observations, not an end-to-end frame or presentation latency: caller input/events,
/// surface acquisition/presentation and explicit GPU waits lie outside them. Hooks are included
/// in their owning stage, except `FrameHooks::tools` when `FrameHooks::TOOLS` is true.
/// Physics is within simulation; camera/HUD and other presentation work are within packet.
/// Duration fields accumulate until reset; allocation fields describe the latest measured call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameLaps {
    /// The before-fixed-step hook and the scene's fixed-step systems.
    pub scene_step: Duration,
    /// The simulation's steps.
    pub simulation: Duration,
    /// Of those, the character controllers with the physics they ask for: `SimStats::controllers_last`.
    pub physics: Duration,
    /// The arena following the steps, and their cues fired: effects spawned and moved.
    pub cues: Duration,
    /// Loading, following content, graph setup and the hooks through `FrameHooks::after_steps`.
    pub content: Duration,
    /// `Scene::animate`.
    pub(crate) animation: Duration,
    /// `Scene::frame_packet`: presentation, the camera, extraction and the HUD.
    pub packet: Duration,
    /// `Renderer::prepare`.
    pub prepare: Duration,
    /// Work after prepare through graph submission, including pass callbacks, excluding the
    /// tools hook when `FrameHooks::TOOLS` is true.
    pub record: Duration,
    /// The thread's CPU time over [`Self::record`] (`sapphire_platform::thread_cpu_time`, M6 B3): beside its wall
    /// time, what of it the thread spent off its core, waiting on the encoders' workers or the driver. `None`
    /// where the OS doesn't say.
    pub record_on_core: Option<Duration>,
    /// What each drew on the heap, on this thread: the workers that record passes count apart.
    pub animation_allocations: AllocCounts,
    pub packet_allocations: AllocCounts,
    pub prepare_allocations: AllocCounts,
    pub record_allocations: AllocCounts,
}

/// What's been allocated on this thread since `scope` began, and a scope from now on.
fn next_scope(scope: &mut AllocScope) -> AllocCounts {
    let counts = scope.counts();
    *scope = AllocScope::begin();
    counts
}

/// What a caller adds to a stage's frames, whose show is an `S`. Every method defaults to nothing, in the
/// frame's order.
pub trait FrameHooks<S = ()> {
    /// Whether [`Self::tools`] does work of its own, whose time and allocations [`FrameLaps`] leaves out.
    const TOOLS: bool = false;

    /// Before each fixed step, on the scene it'll step.
    fn before_fixed_step(&mut self, _scene: &mut Scene) {}

    /// First in a frame, before loading runs: the place to swap in what changed on disk.
    fn before_loading(&mut self, _frame: LoadingFrame<'_, S>) {}

    /// Whether something draws over the frame, so a capture's warmup can't discard its output.
    fn overlay_visible(&self) -> bool {
        false
    }

    /// Once the frame's fixed steps are over and loading has run.
    fn after_steps(&mut self, _show: &S, _scene: &Scene) {}

    /// Before recording, with the frame prepared: what asks the graph for GPU timing or not has to,
    /// which is all this does by default. A frame graph's GPU timing comes from one owner.
    fn tools(&mut self, frame: ToolFrame<'_, S>, executor: &mut GraphExecutor) {
        executor.set_gpu_timing(frame.gpu, frame.gpu_timing);
    }

    /// After the renderer's passes, on the same target.
    fn record<'f>(&'f mut self, _graph: &mut FrameGraph<'f>, _target: TextureId) {}
}

impl<S> FrameHooks<S> for () {}

/// What [`FrameHooks::before_loading`] can change.
pub struct LoadingFrame<'a, S = ()> {
    pub content: &'a mut Content,
    pub renderer: &'a mut Renderer,
    pub gpu: &'a GpuContext,
    pub scene: &'a mut Scene,
    pub show: &'a mut S,
}

/// How long the last frame's stages took, measured while [`FrameHooks::overlay_visible`] says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StageTimes {
    /// From the end of the frame's steps to its packet.
    pub extract: Duration,
    /// From there to its submit, less what [`FrameHooks::tools`] took.
    pub render: Duration,
}

/// What [`FrameHooks::tools`] can read of a prepared frame.
pub struct ToolFrame<'a, S = ()> {
    pub width: u32,
    pub height: u32,
    /// The last frame's stages, if they were measured.
    pub last_times: Option<StageTimes>,
    pub renderer: &'a Renderer,
    pub quality: &'a Quality,
    pub gpu_timing: bool,
    pub gpu: &'a GpuContext,
    pub scene: &'a Scene,
    pub content: &'a Content,
    pub show: &'a S,
}

/// What [`Stage::new`] makes. [`Self::new`] takes the device's own tier and the mannequin under the
/// shipped sky; change what's different before making the stage.
pub struct StageDesc {
    /// What frames draw into: an offscreen target's format, or a window surface's.
    pub format: wgpu::TextureFormat,
    /// The quality tier the renderer's made for, and each frame's render scale.
    pub quality: Quality,
    /// What the renderer's made with: the tier's, or more than it says.
    pub settings: RenderSettings,
    /// The character, loaded before this returns: a mesh, or a playable kind, whose mesh it is (M5 C8).
    pub character: AssetId,
    /// The zone's sky material.
    pub sky: AssetId,
    /// Keep a copy of the character's mesh, for meshes derived from it ([`Content::keep_character_mesh`]).
    pub keep_character_mesh: bool,
    /// What hears of uploads as they happen, from before the character's ([`Content::watch_uploads`]).
    pub uploads: Option<Box<dyn UploadWatcher>>,
    /// What every matching material takes as it loads.
    pub material_overrides: MaterialOverrides,
    /// Give the scene its compute-skinning stalk's systems.
    pub skinned: bool,
    /// Build what the packs' meshes draw through before the character's uploaded (M3 K1), as a game does. A
    /// capture doesn't, for the same reason a renderer builds nothing a frame can't run: a software GPU's run would
    /// pay for the whole pack. It builds what its uploads draw through, under [`Self::warm_load`].
    pub prewarm_packs: bool,
    /// The zone the load opens first, by its source's stem, which `prewarm_packs` builds for too
    /// ([`Content::expect_zone`]): what the packs' meshes draw through takes constants the zone decides, and would be
    /// built again when it opens (M6 Z1c). `None` for a load that opens none.
    pub first_zone: Option<String>,
    /// The weather a tool lays over that zone's, and the surfaces' shares it sets, which the load declares with it
    /// ([`Content::expect_weather`]).
    pub first_weather: Option<LaidWeather>,
    /// The entry of [`Content::pipeline_inventory`] left out of `prewarm_packs`, by its name: what proves a miss
    /// fails.
    pub inventory_without: Option<String>,
    /// Count what the load builds, from the renderer's making to the first frame, as prewarmed (M3 K1;
    /// [`Renderer::warm_load`]): a capture's, which declares no inventory, so that what its log calls a first use
    /// is what a frame built. A bench is held to the packs' inventory instead, and never sets this.
    pub warm_load: bool,
}

impl StageDesc {
    /// The shipped tier for this device, with `settings` as the player would have them.
    pub fn new(
        host: &Host,
        gpu: &GpuContext,
        format: wgpu::TextureFormat,
        settings: QualitySettings,
    ) -> Self {
        let device = host.system_info();
        let profile =
            DeviceProfile::new(device.device_class, gpu.caps(), device.ram_mib).handheld(device.handheld);
        let quality = Quality::new(TierTable::shipped(), &GpuTable::shipped(), &profile, settings);
        let settings = quality.render_settings();
        Self {
            format,
            quality,
            settings,
            character: content::CHARACTER,
            sky: content::SKY,
            keep_character_mesh: false,
            uploads: None,
            material_overrides: MaterialOverrides::default(),
            skinned: false,
            prewarm_packs: false,
            first_zone: None,
            first_weather: None,
            inventory_without: None,
            warm_load: false,
        }
    }
}

/// The instance for windows and captures alike, including device recovery. Use the actual
/// platform even when a capture simulates another device's quality tier. Debug overrides
/// still apply in [`GpuInstance::new`].
pub fn gpu_instance() -> Result<GpuInstance, AppInitError> {
    let debug = gpu_debug(GpuDebug::default(), Os::CURRENT, sapphire_platform::is_emulator());
    Ok(GpuInstance::new(&GpuInstanceDesc { debug, ..GpuInstanceDesc::default() })?)
}

// The Android emulator's Vulkan driver (gfxstream) crashes naming objects during device
// creation. Keep validation, and never turn on anything the build left off.
fn gpu_debug(base: GpuDebug, os: Os, emulator: bool) -> GpuDebug {
    if os == Os::Android && emulator { GpuDebug { object_labels: false, ..base } } else { base }
}

#[test]
fn only_the_android_emulator_drops_debug_labels() {
    assert_eq!(gpu_debug(GpuDebug::ALL, Os::Android, true), GpuDebug::VALIDATION);
    assert_eq!(gpu_debug(GpuDebug::NONE, Os::Android, true), GpuDebug::NONE);
    for (os, emulator) in [(Os::Android, false), (Os::Ios, true), (Os::Linux, false)] {
        for base in [GpuDebug::ALL, GpuDebug::NONE] {
            assert_eq!(gpu_debug(base, os, emulator), base);
        }
    }
}

/// A device with no window: for a stage that draws into textures, where no one's watching, so an error
/// fails the run ([`gpu_failure`]) in every build rather than logging and going on.
pub fn headless_gpu() -> Result<GpuContext, AppInitError> {
    let instance = gpu_instance()?;
    let desc = GpuContextDesc { hold_errors: true, ..GpuContextDesc::default() };
    Ok(GpuContext::new(&instance, &desc, None)?)
}

/// Why a run on `gpu`, made with `GpuContextDesc::hold_errors`, can't stand: the first error it held, or
/// a device lost, whose frames since did nothing. What it drew can't be trusted, whatever its pixels look
/// like, so a capture writes no picture past this and a bench no result.
pub fn gpu_failure(gpu: &GpuContext) -> Result<(), String> {
    if let Some(error) = gpu.first_error() {
        return Err(format!("the GPU reported an error: {error}"));
    }
    if gpu.is_lost() {
        return Err("the GPU device was lost".to_owned());
    }
    Ok(())
}

/// How a stage's textures reach its frames ([`Stage::capture_textures`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureTextures {
    /// Their levels load and raise within each frame's budgets, by the streamer if it's on (M5 M5), as a
    /// bench's and a game's do.
    #[default]
    Stream,
    /// Every texture is brought whole before each frame draws, waiting for its levels
    /// ([`Content::finish_texture_levels`], M5 M4): a capture's, which must see textures whole, as loads left
    /// them before textures streamed. It turns the streamer off ([`Content::set_texture_streaming`]).
    Whole,
    /// Every texture is brought to the top the streamer plans for it before each frame draws, without the
    /// frame's budgets: a capture that streams (M5 M5), which shows what a player sees once streaming has
    /// settled, the pool binding where it does. The streamer's plan is from the frame drawn before, so such
    /// a capture draws one at its tick first.
    Settled,
}

/// How far ahead the cull pose's outline cuts its frustum, meters ([`Stage::cull_pose`], M5 X1).
pub const CULL_POSE_OUTLINE: f32 = 60.0;

/// The GPU, renderer, content and scene a frame draws with, and what plays on them.
///
/// The renderer, the content, the scene, the show and the hooks are boxed, so a stage is about 2 KiB wherever it
/// moves, whatever its show: it is made and moved through `Result`s deep in an app's start, where every frame on
/// the way holds copies of what moves, on threads with 1 MiB (iOS's main thread and Android's SDL thread). With
/// them by value, the sandbox's stage was 73 KiB, and a bench's start held 1 MiB of frames before its first
/// shader and overflowed the Android emulator's SDL thread. A size test holds it.
pub struct Stage<S: SceneShow = (), H: FrameHooks<S> = ()> {
    // Drop order: everything on the device before the context.
    /// What the caller adds to its frames.
    pub hooks: Box<H>,
    pub renderer: Box<Renderer>,
    /// What plays on the scene, which is the caller's.
    pub show: Box<S>,
    /// The asset server and what it uploaded, driven every frame.
    pub content: Box<Content>,
    pub graph: GraphExecutor,
    pub scene: Box<Scene>,
    /// The quality tier the renderer was made for, and each frame's render scale.
    pub quality: Quality,
    /// The character's mesh on the renderer.
    pub character: MeshHandle,
    /// Keeps the frame graph's GPU timing on whatever the quality tier wants.
    pub measure_gpu: bool,
    /// Only TAA captures without instrumentation can discard their warmup's display output.
    pub history_only_capture: bool,
    /// How textures reach a frame: streaming in over frames, as a bench's and a game's do (the default);
    /// brought whole before each frame draws, as a capture's are; or brought to what the streamer plans
    /// before each frame draws, as a capture that streams is ([`CaptureTextures`]).
    pub capture_textures: CaptureTextures,
    /// The pose the renderer's scale debug views cull from in the camera's place (M5 X1, the sandbox's
    /// `--debug-cull-from`), passed on every frame: `None` culls from the camera.
    pub cull_pose: Option<CullPose>,
    /// Prepare and record the next frames but run none of it, as a frame whose surface was lost (M3 K1). A
    /// load's inventory is checked this way where drawing is what costs: everything but the graph's passes runs.
    pub lose_frames: bool,
    /// Where the frames' CPU time went since it was last reset.
    pub laps: FrameLaps,
    /// Shared with whatever else draws on the device, such as a window's interface over a stage it can make and
    /// drop as it likes. Everything on it above goes first.
    pub gpu: Arc<GpuContext>,
    /// The last frame's stage times, measured while something draws over the frames.
    last_times: Option<StageTimes>,
    /// The platform's thermal reading the quality tier's thermal ladder follows (M4 T2): whoever runs the
    /// stage sets it each frame from `Platform::thermal`. Unknown until then, so only dynamic resolution's
    /// pressure and `r.rung` move the ladder.
    pub thermal: ThermalReading,
    /// The ladder's clock: the frame time the window hands it ([`Self::hand_frame_time`]), else the tier's
    /// interval a frame drawn (M4 H4).
    ladder_clock: LadderClock,
    /// A tier's renderer building off the frame (M4 T3, [`Self::prepare_tier_change`]).
    tier_change: TierChange,
    /// A dev build's encoder cap in place of every tier's ([`Self::override_max_encoders`], M6 J3).
    max_encoders_override: Option<u32>,
    /// Held from the renderer's making to the first frame, with [`StageDesc::warm_load`].
    load_warmup: Option<PipelineWarmup>,
    format: wgpu::TextureFormat,
}

impl Stage {
    /// The renderer, the content and a scene with the character in it, on a device the caller made. The
    /// character and the sky have loaded by the time this returns. The scene holds nothing more: place
    /// what it should show on [`Self::scene`].
    ///
    /// A device that's lost takes the stage with it: drop it, and make another on a new context. Nothing it
    /// holds outlives the device, so nothing's carried over.
    pub fn new(host: &Host, gpu: impl Into<Arc<GpuContext>>, desc: StageDesc) -> Result<Self, AppInitError> {
        let content = Content::new(host, desc.character, desc.sky)?;
        Self::new_with_content(gpu, desc, content)
    }

    /// Builds the renderer over already mounted Content, after any CPU-only combat bootstrap.
    pub fn new_with_content(
        gpu: impl Into<Arc<GpuContext>>,
        desc: StageDesc,
        content: Content,
    ) -> Result<Self, AppInitError> {
        let gpu = gpu.into();
        let renderer = Box::new(Renderer::new(&gpu, desc.format, desc.settings)?);
        Self::new_with_renderer(gpu, desc, Box::new(content), renderer)
    }

    /// As [`Self::new_with_content`], on `renderer`, made for `desc`'s format and settings elsewhere, as [`Self::new_with_content`] makes it: a game's
    /// boot makes it on the warm-up pool while its screen draws, and warms the packs on it first (M4 H2), so
    /// that [`StageDesc::prewarm_packs`] finds them built. Both come boxed, as the stage holds them, so a caller that
    /// keeps them boxed hands them over without their bytes passing through this frame.
    pub fn new_with_renderer(
        gpu: impl Into<Arc<GpuContext>>,
        desc: StageDesc,
        mut content: Box<Content>,
        mut renderer: Box<Renderer>,
    ) -> Result<Self, AppInitError> {
        if content.selection() != (desc.character, desc.sky) {
            return Err(AppInitError::msg("preloaded content differs from the stage character or sky"));
        }
        let gpu = gpu.into();
        let StageDesc {
            format,
            quality,
            settings: _,
            character: _,
            sky: _,
            keep_character_mesh,
            uploads,
            material_overrides,
            skinned,
            prewarm_packs,
            first_zone,
            first_weather,
            inventory_without,
            warm_load,
        } = desc;
        content.set_tier(quality.tier());
        let load_warmup = warm_load.then(|| renderer.warm_load());
        if prewarm_packs {
            if let Some(laid) = first_weather {
                content.expect_weather(laid);
            }
            if let Some(stem) = &first_zone {
                content.expect_zone(stem)?;
            }
            let mut inventory = content.pipeline_inventory();
            if let Some(entry) = &inventory_without
                && !inventory.remove(entry)
                && entry.starts_with("mesh ")
            {
                let listed = inventory.entries().join(", ");
                return Err(AppInitError::msg(format!("the packs list no {entry:?}, only: {listed}")));
            }
            let stopwatch = Stopwatch::start();
            let built = renderer.prewarm(&inventory);
            tracing::info!(
                target: LOG_TARGET,
                keys = inventory.meshes.len(),
                built,
                elapsed_ms = format_args!("{:.1}", stopwatch.elapsed().as_secs_f64() * 1e3),
                "the packs' pipelines prewarmed"
            );
        }
        content.leave_out_of_zones(inventory_without);
        if keep_character_mesh {
            content.keep_character_mesh();
        }
        if let Some(uploads) = uploads {
            content.watch_uploads(uploads);
        }
        content.override_materials(material_overrides);
        let (character, bounds) = content.character(&mut renderer, &gpu)?;
        let mut scene = Box::new(Scene::with_character(character, bounds, skinned));
        scene.set_sky_material(content.sky_material(&mut renderer, &gpu)?);
        // The tier’s motion, voice limits and world effects apply from the first step since a capture
        // steps before it draws (M6 V9). The render settings the scene follows wait for the first frame,
        // as the older goldens were captured.
        scene.set_motion_tier(quality.tier().id);
        Ok(Self {
            hooks: Box::new(()),
            renderer,
            show: Box::new(()),
            content,
            // The tier's most encoders a frame records into (M6 J3).
            graph: GraphExecutor::new().with_max_encoders(quality.tier().max_encoders),
            scene,
            quality,
            character,
            measure_gpu: false,
            history_only_capture: false,
            cull_pose: None,
            capture_textures: CaptureTextures::Stream,
            lose_frames: false,
            laps: FrameLaps::default(),
            gpu,
            last_times: None,
            thermal: ThermalReading::default(),
            ladder_clock: LadderClock::default(),
            tier_change: TierChange::default(),
            max_encoders_override: None,
            load_warmup,
            format,
        })
    }

    /// The same stage, with `show` playing on it.
    pub fn with_show<S: SceneShow>(self, show: S) -> Stage<S> {
        self.with_boxed_show(Box::new(show))
    }

    /// As [`Self::with_show`], for a caller that holds its show boxed, as the stage does.
    pub fn with_boxed_show<S: SceneShow>(self, show: Box<S>) -> Stage<S> {
        let Self {
            hooks,
            renderer,
            show: _,
            content,
            graph,
            scene,
            quality,
            character,
            measure_gpu,
            history_only_capture,
            capture_textures,
            lose_frames,
            laps,
            gpu,
            last_times,
            thermal,
            ladder_clock,
            tier_change,
            max_encoders_override,
            load_warmup,
            format,
            cull_pose,
        } = self;
        Stage {
            hooks,
            renderer,
            show,
            content,
            graph,
            scene,
            quality,
            character,
            measure_gpu,
            history_only_capture,
            capture_textures,
            lose_frames,
            laps,
            gpu,
            last_times,
            thermal,
            ladder_clock,
            tier_change,
            max_encoders_override,
            load_warmup,
            format,
            cull_pose,
        }
    }
}

/// A tier's renderer building off the frame, and a tier whose renderer failed ([`Stage::prepare_tier_change`]).
#[derive(Debug, Default)]
struct TierChange {
    build: Option<(TierId, TierBuild)>,
    failed: Option<TierId>,
    /// The device's errors when the build started ([`GpuContext::errors`]): one since, a pipeline its driver
    /// refused or memory it couldn't give, and the build isn't taken (M4 H9).
    errors_at_build: u32,
    /// The frames the build has been asked after since it started, and how many a lane makes it wait before it
    /// counts as built ([`Stage::slow_tier_builds`]).
    frames: u32,
    slow_by: u32,
}

impl<S: SceneShow> Stage<S> {
    /// The same stage, with `hooks` on its frames.
    pub fn with_hooks<H: FrameHooks<S>>(self, hooks: H) -> Stage<S, H> {
        let Self {
            hooks: _,
            renderer,
            show,
            content,
            graph,
            scene,
            quality,
            character,
            measure_gpu,
            history_only_capture,
            capture_textures,
            lose_frames,
            laps,
            gpu,
            last_times,
            thermal,
            ladder_clock,
            tier_change,
            max_encoders_override,
            load_warmup,
            format,
            cull_pose,
        } = self;
        Stage {
            hooks: Box::new(hooks),
            renderer,
            show,
            content,
            graph,
            scene,
            quality,
            character,
            measure_gpu,
            history_only_capture,
            capture_textures,
            lose_frames,
            laps,
            gpu,
            last_times,
            thermal,
            ladder_clock,
            tier_change,
            max_encoders_override,
            load_warmup,
            format,
            cull_pose,
        }
    }
}

impl<S: SceneShow, H: FrameHooks<S>> Stage<S, H> {
    /// Outlines the scale debug views' cull pose (M5 X1, [`Self::cull_pose`]) while one shows: its frustum
    /// through the scene camera's projection at a target of `size`, cut [`CULL_POSE_OUTLINE`] meters ahead,
    /// in debug draw's lines over everything. Debug draw must be on.
    fn outline_cull_pose(&self, (width, height): (u32, u32)) {
        let scale = sapphire_render::debug_view::DEBUG_VIEW.get().is_scale();
        let Some(pose) = self.cull_pose.filter(|_| scale) else { return };
        let proj = self.scene.camera().camera_data(width as f32 / height.max(1) as f32).proj;
        let style = sapphire_core::debug_draw::Style::new(sapphire_core::debug_draw::Color::MAGENTA).on_top();
        for (from, to) in pose.frustum_lines(proj, CULL_POSE_OUTLINE) {
            sapphire_core::debug_draw::line(from, to, style);
        }
    }

    /// Dresses the playable kind `kind` in `look`, a variant its document lists, or `None` for its own (M6 W19,
    /// [`Content::wear`]), and draws the scene's character in it from the next frame if it draws as `kind`, with
    /// the parts it attaches on their joints (M6 W19b). A look the packs hold builds no pipeline when a stage
    /// prewarmed them, and nothing the simulation reads changes.
    ///
    /// # Errors
    ///
    /// As [`Content::wear`]'s: the character wears what it wore.
    pub fn wear(&mut self, kind: AssetId, look: Option<AssetId>) -> Result<(), AppInitError> {
        let before = self.content.playable_mesh_on_renderer(kind);
        self.content.wear(kind, look, &mut self.renderer, &self.gpu)?;
        self.scene.follow_wear(&self.content, kind, before);
        Ok(())
    }

    /// One fixed step and the end of a frame's: each step here is a frame's worth, as it is on any tier
    /// that draws every tick.
    pub fn step(&mut self) {
        self.fixed_step();
        self.show.end_steps(&mut self.scene, 1.0 / sapphire_time::TICK_HZ as f32);
    }

    /// One fixed step and nothing of the frame's: for a frame that takes several, or asks what the steps
    /// asked of the audio system before the frame's steps end.
    pub fn fixed_step(&mut self) {
        let mut stopwatch = Stopwatch::start();
        self.hooks.before_fixed_step(&mut self.scene);
        self.scene.step();
        self.laps.scene_step += stopwatch.lap();
        self.show.step(&mut self.scene, &mut self.laps);
    }

    /// An error if the GPU has reported one since the stage was made: see [`gpu_failure`].
    pub fn check_gpu(&self) -> Result<(), AppInitError> {
        gpu_failure(&self.gpu).map_err(AppInitError::msg)
    }

    /// Follows [`Self::thermal`] and dynamic resolution's pressure along the tier's thermal ladder (M4 T2),
    /// a frame's length on, and sheds on the renderer what the ladder's rung sheds and takes its levels of
    /// detail's bias (M5 D4): in place, so nothing builds. The scale follows in the frame's render scale.
    /// The frame-rate cap ([`Quality::frame_rate`])
    /// and a tier the ladder asks for ([`Quality::take_tier_request`], at a pause or a wipe) are the
    /// caller's.
    fn follow_heat(&mut self) -> Result<(), AppInitError> {
        let now = self.ladder_clock.advance(self.quality.frame_rate());
        if let Some(step) = self.quality.follow_heat(now, &self.thermal) {
            step.to.apply_to(&mut self.renderer).map_err(AppInitError::msg)?;
        }
        Ok(())
    }

    /// Hands the ladder this frame's real length, `dt`, from the window's clock: its holds count real time, so a
    /// game at 30 frames a second climbs as fast as one at 60 (M4 H4). Frames skipped for want of an image count
    /// too, toward the next drawn. A stage nobody hands a time to counts the tier's interval a frame.
    pub fn hand_frame_time(&mut self, dt: Duration) {
        self.hand_window_time(dt, dt);
    }

    /// Hands the ladder its elapsed time, including skips, but only the preceding steady presentation
    /// interval to dynamic resolution. Pass zero for that interval after an interruption.
    pub fn hand_window_time(&mut self, elapsed: Duration, previous: Duration) {
        self.ladder_clock.hand(elapsed, previous);
    }

    /// Starts building the renderer of the tier [`Quality::wanted_tier`] names on the warm-up's threads, which no
    /// frame waits on, with every pipeline the live renderer has (M4 T3): once a frame, so that
    /// [`Self::take_tier_change`] finds it built at the next pause or wipe. Lets a build go when its tier isn't
    /// wanted any more. A tier whose renderer failed isn't built again until another is wanted.
    pub fn prepare_tier_change(&mut self) {
        let wanted = self.quality.wanted_tier();
        let change = &mut self.tier_change;
        if change.build.as_ref().map(|(id, _)| *id) != wanted {
            change.build = None;
            self.content.prepare_tier_pool(None);
        }
        if change.failed != wanted {
            change.failed = None;
        }
        let Some(id) = wanted else { return };
        if change.build.is_some() {
            change.frames = change.frames.saturating_add(1);
            return;
        }
        if change.failed == Some(id) {
            return;
        }
        let errors = self.gpu.errors();
        match self.renderer.build_tier(&self.gpu, self.quality.render_settings_of(id)) {
            Ok(build) => {
                change.build = Some((id, build));
                change.errors_at_build = errors;
                change.frames = 0;
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, tier = id.name(), %error, "a tier's renderer can't be built");
                change.failed = Some(id);
            }
        }
    }

    /// Whether a tier's renderer is built, for [`Self::take_tier_change`] to take. Never waits.
    pub fn tier_change_ready(&mut self) -> bool {
        let change = &mut self.tier_change;
        change.frames >= change.slow_by && change.build.as_mut().is_some_and(|(_, build)| build.is_ready())
    }

    /// Makes every tier's renderer count as built only once `frames` frames have asked after it since its build
    /// started ([`Self::prepare_tier_change`]), however soon its pipelines are: a slow device's build, for a lane
    /// that proves what waits for one holds on any machine. Zero, the default, is none.
    pub fn slow_tier_builds(&mut self, frames: u32) {
        self.tier_change.slow_by = frames;
    }

    /// Whether a tier change is on its way: quality wants another tier, whose renderer is building, or built and
    /// waiting, or due to be built again, and hasn't failed. What a game's wipe waits for, so that the change lands
    /// while it covers ([`Self::take_tier_change`]): a renderer built before a zone's trip is always stale after
    /// it, and is built again under the wipe. Never waits.
    #[must_use]
    pub fn tier_change_coming(&self) -> bool {
        self.quality.wanted_tier().is_some_and(|id| self.tier_change.failed != Some(id))
    }

    /// Hands the active tier's settings to what the stage keeps beside the renderer: the content's budgets
    /// ([`Content::set_tier`]) and the most encoders a frame records into
    /// ([`GraphExecutor::set_max_encoders`], M6 J3). Every path that takes a tier calls it: the stage's own
    /// ([`Self::take_tier_change`]), and a caller that rebuilds the renderer for a tier itself (the sandbox's
    /// `--offscreen`).
    pub fn take_tier_settings(&mut self) {
        self.content.set_tier(self.quality.tier());
        self.graph.set_max_encoders(self.max_encoders());
    }

    /// Records every frame into at most `most` encoders from now on, on every tier, in place of each tier's
    /// `max_encoders`, or each tier's again with `None` (M6 J3): a dev build's `--max-encoders`, for a probe to
    /// price the cap. The stage keeps it, so a tier change it takes itself ([`Self::take_tier_change`], a
    /// governor's step down) keeps it too.
    pub fn override_max_encoders(&mut self, most: Option<u32>) {
        self.max_encoders_override = most;
        self.graph.set_max_encoders(self.max_encoders());
    }

    /// The most encoders a frame records into: [`Self::override_max_encoders`]'s, else the active tier's.
    #[must_use]
    pub fn max_encoders(&self) -> u32 {
        self.max_encoders_override.unwrap_or(self.quality.tier().max_encoders)
    }

    /// Changes to the tier quality wants, if [`Self::prepare_tier_change`] has its renderer built: the game
    /// calls it at a pause or a wipe, never while a fight moves (M4 T3). The renderer changes in place, keeping
    /// every mesh, material and instance, and builds nothing on the frame; the content loads within the
    /// tier's budgets ([`Content::set_tier`]); the scene takes its motion and world, the world's effects' row and
    /// ambient motes among it ([`Scene::set_motion_tier`], M6 V9), before the show hears of it ([`SceneShow::tier_changed`]).
    /// Returns the tier it changed to. The cap may have changed with it ([`Quality::frame_rate`]), which is the
    /// caller's to pace. If the renderer can't be taken, quality goes back to the tier it had, and the live renderer
    /// goes on; a build that failed, or that the device reported an error during (M4 H9), isn't tried again until
    /// another tier is wanted.
    pub fn take_tier_change(&mut self) -> Option<TierId> {
        if !self.tier_change_ready() || self.renderer.is_warming() {
            return None;
        }
        let id = self.tier_change.build.as_ref().expect("ready").0;
        if self.quality.wanted_tier() != Some(id) {
            self.tier_change.build = None;
            self.content.prepare_tier_pool(None);
            return None;
        }
        let errors = self.gpu.errors().saturating_sub(self.tier_change.errors_at_build);
        if errors > 0 {
            // What it built may be what the device refused: the live renderer is the one it has.
            tracing::warn!(target: LOG_TARGET, tier = id.name(), errors, "the device reported errors as a tier's renderer built; the tier stays");
            self.tier_change.failed = Some(id);
            self.tier_change.build = None;
            self.content.prepare_tier_pool(None);
            return None;
        }
        if !self.content.prepare_tier_pool(Some(self.quality.table().get(id))) {
            return None;
        }
        let (_, build) = self.tier_change.build.take().expect("ready");
        let previous = self.quality.change_tier(self.ladder_clock.now)?;
        let grid = self.content.zone_probe_grid();
        match self.renderer.take_tier(build, grid) {
            Ok(()) => {
                self.ladder_clock.previous = Duration::ZERO;
                self.take_tier_settings();
                // The tier's motion and world, its effects' row and ambient motes together, which ends the world's
                // effects as the sandbox's tier change does, so copies a drop trims don't draw on past the new cap
                // for a mote's life (M6 V9).
                self.scene.set_motion_tier(id);
                let streaming = crate::scene::stream_settings(id, self.renderer.settings());
                self.show.tier_changed(&mut self.scene, id, streaming);
                tracing::info!(target: LOG_TARGET, tier = id.name(), from = previous.id.name(), "tier changed");
                Some(id)
            }
            Err(refused) => {
                self.quality.restore(previous);
                self.content.prepare_tier_pool(None);
                if matches!(refused, TierRefused::Stale | TierRefused::Warming) {
                    // Built before the live renderer's latest pipelines: the next frame builds it again.
                    tracing::debug!(target: LOG_TARGET, tier = id.name(), "a tier's renderer was stale");
                } else {
                    tracing::warn!(target: LOG_TARGET, tier = id.name(), error = %refused, "a tier's renderer failed");
                    self.tier_change.failed = Some(id);
                }
                None
            }
        }
    }

    /// Whether something draws over the frames: see [`FrameHooks::overlay_visible`].
    pub fn overlay_visible(&self) -> bool {
        self.hooks.overlay_visible()
    }

    /// What the stage holds after its last frame, by the engine's accounting and the OS's (M6 X2): the memory
    /// ledger a bench logs and the overlay shows, with the decoded sound of `audio`, the app's mixer's counters,
    /// if it plays any (M6 U1), and the ground's layers its scene holds within the terrain's CPU row (M6 W13c,
    /// `Scene::ground_layer_bytes`).
    pub fn memory_ledger(&self, audio: Option<&AudioStats>) -> MemoryLedger {
        self.memory_ledger_from(&self.renderer.stats(), &self.content.stats(), audio)
    }

    /// Like [`Self::memory_ledger`], reusing renderer and asset counters read for the same frame.
    pub fn memory_ledger_from(
        &self,
        render: &sapphire_render::RenderStats,
        assets: &sapphire_assets::AssetStats,
        audio: Option<&AudioStats>,
    ) -> MemoryLedger {
        memory_ledger(
            render,
            &self.graph.stats().pool,
            assets,
            self.content.texture_bytes(),
            audio,
            sapphire_platform::process_memory().map_or(0, |memory| memory.now),
        )
        .with_ground_layers(self.scene.ground_layer_bytes())
    }

    /// The format the stage draws into: its window's, or a capture's.
    #[must_use]
    pub const fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// A 2D render target in the stage's format with `usage` on top of `RENDER_ATTACHMENT`.
    pub fn target(&self, width: u32, height: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: self.gpu.label("offscreen target"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
            view_formats: &[],
        })
    }

    /// Runs `draw` with the render scale pinned at `scale` ([`Quality::pin_render_scale`]), and puts the pin back
    /// as it was whatever `draw` returns. The frames it renders leave the ladder and dynamic resolution where
    /// they stood (M6 W18: a picture drawn aside from the window's frames).
    pub fn draw_aside<T>(&mut self, scale: f32, draw: impl FnOnce(&mut Self) -> T) -> T {
        let was = self.quality.pinned_render_scale();
        self.quality.pin_render_scale(Some(scale));
        let drawn = draw(self);
        self.quality.pin_render_scale(was);
        drawn
    }

    /// Renders the scene as it stands into `view` and submits it. `after` adds passes that
    /// run after the renderer's, given the target (a readback, say). `alpha` interpolates
    /// between the last two fixed steps, as in the windowed app. Call [`Scene::end_frame`] after
    /// the window's frame, or use [`Self::render_capture_frame`] for a standalone capture.
    pub fn render<'f>(
        &'f mut self,
        view: &'f wgpu::TextureView,
        alpha: f32,
        after: impl FnOnce(&mut FrameGraph<'f>, TextureId),
    ) -> Result<(), AppInitError> {
        self.render_frame(view, false, alpha, after).map(|_| ())
    }

    /// Render one complete offscreen frame, optionally copying its pixels for readback. This also
    /// ends the scene frame on a failed copy or submission. Window subframes use [`Self::render`].
    pub fn render_capture_frame(
        &mut self,
        view: &wgpu::TextureView,
        alpha: f32,
        readback: Option<&Readback>,
    ) -> Result<(), AppInitError> {
        let mut copy = Ok(());
        let rendered = self.render(view, alpha, |graph, target| {
            if let Some(readback) = readback {
                copy = readback.try_record(graph, target).map_err(AppInitError::msg);
            }
        });
        self.scene.end_frame();
        rendered.and(copy)
    }

    /// Prepare one complete offscreen frame without drawing, including scene cleanup.
    pub fn skip_capture_frame(&mut self, alpha: f32) {
        self.skip_frame(alpha);
        self.scene.end_frame();
    }

    /// Tells the content which meshes' textures are held whole this frame (the character's and those the
    /// scene's show holds whole, [`Scene::keep_textures_whole`]), and keeps a capture's stage from streaming.
    fn follow_whole_textures(&mut self) {
        if self.capture_textures == CaptureTextures::Whole {
            self.content.set_texture_streaming(false);
        }
        let held = self.scene.textures_kept_whole().iter().copied();
        // A look the character wears (M6 W19) is a mesh of its own over the base, whose slots it re-materials:
        // its textures are held whole with the base's, which draws the rest of her.
        // Only a worn look: a kind in its own look is held as it was before W19.
        let worn = (self.content.character_kind())
            .filter(|&kind| self.content.worn(kind).is_some())
            .and_then(|kind| self.content.playable_mesh_on_renderer(kind))
            .filter(|&mesh| mesh != self.character);
        self.content.keep_textures_whole(std::iter::once(self.character).chain(worn).chain(held));
    }

    /// A frame with nothing to draw into, for a window whose surface gave no image: still loaded, animated
    /// and prepared, so the renderer's persistent scene sees every packet's deltas.
    pub fn skip_frame(&mut self, alpha: f32) {
        self.ladder_clock.previous = Duration::ZERO;
        self.load_warmup = None;
        self.follow_whole_textures();
        self.content.update(&mut self.renderer, &self.gpu);
        self.scene.follow_content(&mut self.content, &mut *self.show);
        self.scene.animate(&self.content, alpha, &mut *self.show);
        self.scene.follow_render_settings(self.renderer.settings());
        let packet = self.scene.frame_packet(alpha, None, &mut *self.show);
        self.renderer.prepare(&self.gpu, packet);
        self.renderer.finish_skipped_frame(&self.gpu);
    }

    /// A pass of streaming with no frame drawn (M6 G2b): the content's update, which brings loads in and hands
    /// the foliage field its cells, then the zone's streaming at the camera's focus. What a capture settles a
    /// zone's streaming by, since a frame, even a lost one, turns the springs, the interface and the cascades'
    /// turns on. A pass stands in for a frame, so it ends the load's warm-up as a frame does: what it builds is
    /// a first use, as it would be in the first frame.
    pub fn stream_without_frame(&mut self) {
        self.load_warmup = None;
        // A settle waits for the grass on the pool (M6 W15a), so it ends the same whatever the pool's timing.
        let waits = self.content.grass_waits();
        self.content.set_grass_waits(true);
        self.content.update(&mut self.renderer, &self.gpu);
        self.content.set_grass_waits(waits);
        self.scene.place_zone(&mut self.content);
    }

    /// Draws every persistent history update but can discard an unused display result. The
    /// graph keeps imported TAA history/depth, shadows and other persistent writes alive;
    /// only unconsumed transient passes (bloom and the final composite) may be culled.
    /// Instrumented frames use the ordinary path so their timings/reports stay representative.
    pub fn render_capture_warmup(
        &mut self,
        view: &wgpu::TextureView,
        requested: bool,
    ) -> Result<bool, AppInitError> {
        self.render_frame(view, requested, 1.0, |_, _| {})
    }

    fn render_frame<'f>(
        &'f mut self,
        view: &'f wgpu::TextureView,
        discard_output: bool,
        alpha: f32,
        after: impl FnOnce(&mut FrameGraph<'f>, TextureId),
    ) -> Result<bool, AppInitError> {
        // The load is over: what this frame builds stalls it.
        self.load_warmup = None;
        let mut laps = Stopwatch::start();
        // Hot reload and loading run every frame, as in the windowed app, so a bench measures them.
        self.hooks.before_loading(LoadingFrame {
            content: &mut self.content,
            renderer: &mut self.renderer,
            gpu: &self.gpu,
            scene: &mut self.scene,
            show: &mut *self.show,
        });
        self.follow_whole_textures();
        self.content.update(&mut self.renderer, &self.gpu);
        self.scene.follow_content(&mut self.content, &mut *self.show);
        // Reload/live link can change debug CVars, so inspect them after applying it.
        let discard_output = discard_output
            && self.history_only_capture
            && !self.hooks.overlay_visible()
            && !self.measure_gpu
            && !self.quality.wants_gpu_timing()
            && sapphire_render::debug_view::DEBUG_VIEW.get() == DebugView::Off
            && sapphire_render::color_vision::COLOR_VISION.get() == ColorVision::Off;
        let mut graph = FrameGraph::new();
        let target = if discard_output {
            let texture = view.texture();
            graph.create_texture(
                "discarded capture output",
                TransientDesc {
                    width: texture.width(),
                    height: texture.height(),
                    format: self.format,
                    sample_count: 1,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                },
            )
        } else {
            graph.import_texture("offscreen target", view)
        };
        let (width, height) = graph.size(target);
        // While something draws over the frame, it gets the extract and render stages' times (a bench
        // measures its own way, and fixed steps are run outside this).
        let mut stopwatch = (H::TOOLS && self.hooks.overlay_visible()).then(Stopwatch::start);
        self.hooks.after_steps(&*self.show, &self.scene);
        self.laps.content += laps.lap();
        let mut scope = AllocScope::begin();
        self.scene.animate(&self.content, alpha, &mut *self.show);
        self.laps.animation += laps.lap();
        self.laps.animation_allocations = next_scope(&mut scope);
        self.show.begin_interface(self.renderer.ui_page_state());
        self.outline_cull_pose((width, height));
        self.scene.follow_render_settings(self.renderer.settings());
        let packet = self.scene.frame_packet(alpha, Some((width, height)), &mut *self.show);
        self.laps.packet += laps.lap();
        self.laps.packet_allocations = next_scope(&mut scope);
        let extract = stopwatch.as_mut().map(Stopwatch::lap).unwrap_or_default();
        // Before `prepare`, which culls hulls by it, and readies the debug view.
        self.renderer.set_outline_distance(self.quality.outline_distance());
        let debug_view = sapphire_render::debug_view::DEBUG_VIEW.get();
        self.renderer.set_debug_view(debug_view);
        self.renderer.set_cull_pose(self.cull_pose);
        self.renderer.set_color_vision(sapphire_render::color_vision::COLOR_VISION.get());
        // So a frame held under a modal screen after a resize or a rotation draws whole (M6 F7).
        self.renderer.set_target_size((width, height));
        if self.capture_textures != CaptureTextures::Stream {
            // It waits for reads by design, as no game frame does: aside from play (exit test 2's count).
            let _aside = sapphire_core::frame_loads::Aside::begin();
            self.content.finish_texture_levels(&mut self.renderer, &self.gpu);
            // And every reflection probe composed whole, not one a frame (M5 L3).
            self.renderer.finish_reflection_probes();
        }
        // The texture view's states (M5 X1), gathered only while it shows.
        if debug_view == DebugView::Textures {
            self.renderer.set_texture_tops(self.content.streamed_tops());
        }
        self.quality.prepare_rung(&mut self.renderer).map_err(AppInitError::msg)?;
        self.renderer.prepare(&self.gpu, packet);
        self.laps.prepare += laps.lap();
        self.laps.prepare_allocations = next_scope(&mut scope);
        let mut on_core = sapphire_platform::thread_cpu_time();
        let timing = FrameTiming::new(&self.graph, std::mem::take(&mut self.ladder_clock.previous));
        self.quality.follow_renderer(&self.renderer);
        self.quality.follow_world(self.renderer.draws_world((width, height)));
        // A pinned scale (a picture's) leaves the ladder and dynamic resolution where they stood.
        if self.quality.pinned_render_scale().is_none() {
            self.follow_heat()?;
        }
        self.renderer.set_render_scale(self.quality.render_scale((width, height), &timing));
        let gpu_timing = self.quality.wants_gpu_timing() || self.measure_gpu;
        if H::TOOLS {
            laps.lap();
        }
        let started = H::TOOLS.then(Stopwatch::start);
        let frame = ToolFrame {
            width,
            height,
            last_times: self.last_times,
            renderer: &self.renderer,
            quality: &self.quality,
            gpu_timing,
            gpu: &self.gpu,
            scene: &self.scene,
            content: &self.content,
            show: &*self.show,
        };
        self.hooks.tools(frame, &mut self.graph);
        let tools = started.map(|started| started.elapsed()).unwrap_or_default();
        if H::TOOLS {
            laps.lap();
            scope = AllocScope::begin();
            on_core = sapphire_platform::thread_cpu_time();
        }
        self.renderer.record(&mut graph, target);
        self.hooks.record(&mut graph, target);
        after(&mut graph, target);
        if self.lose_frames {
            drop(graph);
            // What `prepare` wrote goes on its way, as a frame's submit would take it.
            self.gpu.queue().submit([]);
        } else {
            self.graph.execute(&self.gpu, graph).map_err(AppInitError::msg)?;
        }
        self.laps.record += laps.lap();
        if let Some(on_core) =
            on_core.zip(sapphire_platform::thread_cpu_time()).map(|(from, to)| to.saturating_sub(from))
        {
            self.laps.record_on_core = Some(self.laps.record_on_core.unwrap_or_default() + on_core);
        }
        self.laps.record_allocations = scope.counts();
        if let Some(mut stopwatch) = stopwatch {
            let render = stopwatch.lap().saturating_sub(tools);
            self.last_times = Some(StageTimes { extract, render });
        }
        Ok(discard_output)
    }
}

/// The ladder's default interval for untimed, uncapped captures. These supply no CPU timing sample.
pub const FRAME: Duration = Duration::from_micros(16_667);

/// The thermal ladder's clock (M4 H4): what the window hands it of real time, else a frame at the tier's rate
/// ([`FRAME`] uncapped) for each frame drawn.
#[derive(Clone, Copy, Debug, Default)]
struct LadderClock {
    now: Duration,
    /// Real time handed since the last frame that followed the heat.
    handed: Option<Duration>,
    /// A single sample for dynamic resolution, consumed once. Zero means there was no steady presentation.
    previous: Duration,
}

impl LadderClock {
    fn hand(&mut self, dt: Duration, previous: Duration) {
        self.previous = previous;
        self.handed = Some(self.handed.unwrap_or_default() + dt);
    }

    /// Moves on by a frame drawn at `rate` (`None` uncapped), or by what was handed since, and says when it is.
    fn advance(&mut self, rate: Option<std::num::NonZeroU32>) -> Duration {
        let interval = rate.map_or(FRAME, |rate| Duration::from_secs(1) / rate.get());
        self.now += self.handed.take().unwrap_or(interval);
        self.now
    }
}

/// The memory ledger (M6 X2) from the counters that keep it, as [`MemoryLedger::of`] reads them, with the decoded
/// sound the app's mixer holds from `audio`'s [`AudioStats::decoded_bytes`] (M6 U1) and the cooked sound it streams
/// from (its `streams.encoded_bytes`, M6 U8b), none where nothing plays
/// sound: what [`Stage::memory_ledger`] and an app's overlay both fill it with, since the renderer knows nothing
/// of audio.
pub fn memory_ledger(
    render: &sapphire_render::RenderStats,
    transients: &sapphire_rhi::TransientStats,
    assets: &sapphire_assets::AssetStats,
    textures: u64,
    audio: Option<&AudioStats>,
    process: u64,
) -> MemoryLedger {
    let audio_decoded = audio.map_or(0, |stats| stats.decoded_bytes);
    let audio_encoded = audio.map_or(0, |stats| stats.streams.encoded_bytes);
    MemoryLedger::of(render, transients, assets, textures, audio_decoded, audio_encoded, process)
}

#[cfg(test)]
mod ledger_tests {
    use sapphire_assets::AssetStats;
    use sapphire_assets::sound::DecodedSound;
    use sapphire_audio::{AudioSystem, MockBackend};
    use sapphire_render::{LEDGER_ROWS, RenderStats};
    use sapphire_rhi::TransientStats;

    /// The ledger's decoded audio is the mixer's own count of what it holds, and nothing without a mixer (M6 U1,
    /// fixed after its review).
    #[test]
    fn the_ledger_reads_the_mixers_decoded_sound() {
        let mut audio = AudioSystem::new(MockBackend::new());
        let sound = DecodedSound { sample_rate: 48_000, channels: 1, samples: vec![0.0; 4_800] };
        audio.add_sound("5c0e0000-0000-4000-8000-0000000000e1".parse().unwrap(), &sound);
        let stats = audio.stats();
        assert_eq!(stats.decoded_bytes, 4 * 4_800, "the mock holds what it was given, as f32");
        let (render, transients, assets) =
            (RenderStats::default(), TransientStats::default(), AssetStats::default());
        let ledger = super::memory_ledger(&render, &transients, &assets, 0, Some(&stats), 0);
        let row = LEDGER_ROWS.iter().find(|row| row.field == "audio_decoded_mib").expect("a row of its own");
        assert_eq!((row.read)(&ledger), stats.decoded_bytes);
        let silent = super::memory_ledger(&render, &transients, &assets, 0, None, 0);
        assert_eq!((row.read)(&silent), 0);
    }
}

#[cfg(test)]
mod size_tests {
    use super::{FrameHooks, SceneShow, Stage};

    /// A show as large as an app's might be.
    struct Wide(#[expect(dead_code, reason = "only its size matters")] [u8; 64 * 1024]);

    impl SceneShow for Wide {
        fn place_props(
            &mut self,
            _: f32,
            _: Option<sapphire_assets::AssetId>,
            _: &mut sapphire_ground::Placing<'_>,
        ) -> bool {
            false
        }
    }

    /// Hooks as large as an app's tools might be.
    struct WideHooks(#[expect(dead_code, reason = "only its size matters")] [u8; 64 * 1024]);

    impl FrameHooks<Wide> for WideHooks {}

    /// A stage is made and moved through `Result`s from an app's start down to its renderer's first shader, and
    /// every frame on the way holds copies of it, on threads that have 1 MiB: by value it was 73 KiB with the
    /// sandbox's show and hooks, and a bench's start overflowed the Android emulator's SDL thread. What it
    /// holds that is large is boxed, whatever the show: box the next one rather than raise this.
    #[test]
    fn a_stage_is_small_enough_to_move_on_the_main_thread() {
        let size = size_of::<Stage>();
        assert!(size <= 4 * 1024, "a stage takes {size} bytes");
        assert_eq!(size_of::<Stage<Wide>>(), size, "a show is boxed");
        assert_eq!(size_of::<Stage<Wide, WideHooks>>(), size, "hooks are boxed");
    }
}

#[cfg(test)]
mod ladder_clock_tests {
    use std::num::NonZeroU32;
    use std::time::Duration;

    use super::LadderClock;

    /// Frames until the clock passes `hold`, at `rate` frames a second, handed the window's time or not.
    fn frames_to(hold: Duration, rate: u32, handed: bool) -> u32 {
        let mut clock = LadderClock::default();
        let mut frames = 0;
        while clock.now < hold {
            if handed {
                clock.hand(Duration::from_secs(1) / rate, Duration::ZERO);
            }
            clock.advance(NonZeroU32::new(rate));
            frames += 1;
        }
        frames
    }

    /// A ten-second hold is ten seconds at 30 frames a second as at 60, whether the window hands the clock
    /// its time or the tier's interval stands in for it: it once took 600 frames at either rate.
    #[test]
    fn the_ladder_holds_real_time_at_30_and_60_frames_a_second() {
        // A millisecond short of ten seconds: a thirtieth of a second in nanoseconds rounds down.
        let hold = Duration::from_secs(10) - Duration::from_millis(1);
        for handed in [false, true] {
            assert_eq!(frames_to(hold, 30, handed), 300, "handed: {handed}");
            assert_eq!(frames_to(hold, 60, handed), 600, "handed: {handed}");
        }
        // Frames the window skipped count toward the next one drawn.
        let mut clock = LadderClock::default();
        for _ in 0..3 {
            clock.hand(Duration::from_millis(20), Duration::from_millis(20));
        }
        assert_eq!(clock.advance(NonZeroU32::new(60)), Duration::from_millis(60));
        assert_eq!(clock.previous, Duration::from_millis(20));
        clock.hand(Duration::from_millis(20), Duration::ZERO);
        assert!(clock.previous.is_zero());
    }
}
