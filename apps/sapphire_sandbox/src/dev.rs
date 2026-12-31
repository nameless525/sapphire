//! Development tools, in `dev` builds only (rule R8): the debug overlay and the cvar registry it
//! edits (spec §5.20), hot reload (spec §5.10, M1 A8; `reload.rs`) and live link (spec §5.29, M1
//! A9; `link.rs`).
//!
//! Everything the windowed app and the offscreen modes do for them is here, so they hold one
//! `dev` field and make a few calls, all compiled away without the feature. Hidden, the overlay
//! costs a frame-time store and a copy of the window's metrics per frame (its two-finger toggle
//! measures with them), allocating nothing, and a comparison per fixed step; idle, hot reload and
//! live link one empty channel read per frame each.

use std::path::Path;
use std::time::Duration;

use sapphire_assets::AssetStats;
use sapphire_core::alloc::{self, AllocCounts};
use sapphire_core::cvar::CvarRegistry;
use sapphire_debug::{
    CombatSnapshot, CountRowView, CpuStages, DebugOverlay, OverlayConfig, OverlayFrame, OverlayOutput,
    Panels, RecorderRequest, WindowMetrics,
};
use sapphire_gameplay::TickActions;
use sapphire_platform::{
    AppInitError, Event, FramePacing, Platform, TextInputKind, Timestamp, Window, WindowEvent,
};
use sapphire_render::graph::{FrameGraph, GraphExecutor, TextureId};
use sapphire_render::quality::Quality;
use sapphire_render::{RenderStats, Renderer};
use sapphire_rhi::{GpuContext, wgpu};

use crate::LOG_TARGET;
use crate::input::SandboxInput;
use crate::link::{CaptureRequest, Link, LinkFrame};
use crate::options::Options;
use crate::reload::Reload;
use crate::shader_edits::ShaderEdits;
use crate::stats::Stages;
use game_combat::combat::{Combat, SessionRecorder};
use game_combat::fight::Fight;
use game_combat::tuning::{DocumentFrame, DocumentHost, LiveFight, LiveTuning};
use sapphire_stage::TextureStreamingStats;
use sapphire_stage::audio::live::LiveAudio;
use sapphire_stage::content::Content;
use sapphire_stage::scene::Scene;

use crate::fight_bench::counts::{Counted, live_rows};

pub(crate) struct DevTools {
    overlay: DebugOverlay,
    cvars: CvarRegistry,
    reload: Reload,
    link: Link,
    /// A fight's documents, as they're edited (M2 T2).
    tuning: LiveTuning,
    /// Shader sources asked of the renderer by hot reload and live link, answered as they are
    /// swapped in.
    shaders: ShaderEdits,
    /// Frames begun, and the last one's length, for live link's status.
    frames: u64,
    frame_time: Duration,
    /// The frame's pacing, for the stats panel.
    pacing: Option<FramePacing>,
    /// Process-wide allocation totals when the current frame began.
    allocations_at: AllocCounts,
    /// The previous frame's allocations.
    last_frame: AllocCounts,
    /// The frame's time on the platform clock, from [`Self::poll`].
    now: Timestamp,
    focused: bool,
    /// The latest tick's input, to log when it changes.
    tick: TickActions,
    /// The combat panel's replay recorder (M2 T1).
    recorder: SessionRecorder,
    /// What the combat panel shows, built while it does.
    combat: CombatSnapshot,
    /// The counts panel's rows (M5 X1), evaluated from `COUNT_ROWS` while it shows, and the asset
    /// server's counters at the frame before, for what a frame admitted.
    count_rows: Vec<CountRowView>,
    counted_assets: Option<AssetStats>,
}

/// What the overlay reads from the app in one frame.
pub(crate) struct FrameState<'a> {
    pub window: WindowMetrics,
    pub render: RenderStats,
    /// The quality tier and render scale, after this frame's [`Quality::render_scale`].
    pub quality: &'a Quality,
    /// Whether the app reads the frame graph's GPU timings this frame (dynamic resolution, the
    /// bench's GPU-timing phase), so they stay on whatever the overlay shows.
    pub gpu_timing: bool,
    pub gpu: &'a GpuContext,
    /// The windowed app's input; offscreen modes have none.
    pub input: Option<&'a SandboxInput>,
    pub scene: &'a Scene,
    pub assets: AssetStats,
    pub zone_field: sapphire_world::field::FieldCellStats,
    /// The bytes of the textures the content uploaded (`Content::texture_bytes`), for the memory ledger.
    pub texture_bytes: u64,
    /// The texture streamer's counters, for the counts panel (M5 X1).
    pub streaming: TextureStreamingStats,
    /// The audio system's counters, with `--cue`.
    pub audio: Option<sapphire_audio::AudioStats>,
    /// The fight, if one is running.
    pub combat: Option<&'a Combat>,
}

impl DevTools {
    /// Starts a fight from what a cook made of its documents, where that's newer than the build's copy
    /// (`LiveTuning::start_fight_from_cooks`). Before its first step.
    pub fn start_fight_from_cooks(&self, combat: &mut Combat, content: &Content) {
        self.tuning.start_fight_from_cooks(combat, content);
    }

    /// The overlay, drawing into `format` targets, shown from the start if `--debug-overlay`
    /// asked for it (with its panel list); hot reload of the packs in the platform's content
    /// root and the engine's sources, unless `--no-hot-reload` turned it off; and live link,
    /// serving pushed packs through `content`'s source, as `Options::live_link_choice` says: none
    /// in a capture, a bench or a contact sheet unless `--live-link` asks.
    pub fn new(
        gpu: &GpuContext,
        format: wgpu::TextureFormat,
        options: &Options,
        platform: &Platform,
        content: &mut Content,
    ) -> Result<Self, AppInitError> {
        let show = options.debug_overlay.as_deref();
        let panels = match show {
            None | Some("") => Panels::default(),
            Some(list) => Panels::parse(list).map_err(AppInitError::msg)?,
        };
        let config = OverlayConfig { visible: show.is_some(), panels, ..OverlayConfig::default() };
        let mut cvars = CvarRegistry::new();
        cvars
            .register_all(&sapphire_stage::cvars::CVARS)
            .and_then(|()| cvars.register_all(&sapphire_render::quality::CVARS))
            .and_then(|()| cvars.register_all(&sapphire_render::debug_view::CVARS))
            .and_then(|()| cvars.register_all(&sapphire_render::color_vision::CVARS))
            .and_then(|()| cvars.register_all(&sapphire_debug::CVARS))
            .and_then(|()| cvars.register_all(&game_combat::combat_views::CVARS))
            .and_then(|()| cvars.register_all(&game_combat::traversal_views::CVARS))
            .and_then(|()| cvars.register_all(&sapphire_platform::CVARS))
            .map_err(AppInitError::msg)?;
        let content_root = Path::new(platform.content().root());
        let tuning = LiveTuning::new(&options.tuned_run(), content);
        Ok(Self {
            overlay: DebugOverlay::new(gpu, format, config),
            cvars,
            reload: Reload::start(
                !options.no_hot_reload,
                content_root,
                &crate::reload::day_source(options),
                &crate::reload::light_rigs_source(options),
                tuning.watched(&options.watch_documents),
            ),
            link: Link::start(
                options.live_link_choice(),
                options.live_link_address.as_deref(),
                content.live_packs(),
                platform.system_info(),
            )
            .map_err(AppInitError::msg)?,
            tuning,
            shaders: ShaderEdits::default(),
            frames: 0,
            frame_time: Duration::ZERO,
            pacing: None,
            allocations_at: process_allocations(),
            last_frame: AllocCounts::default(),
            now: Timestamp::default(),
            focused: true,
            tick: TickActions::NEUTRAL,
            recorder: SessionRecorder::new(platform.user_dir().join("replays")),
            combat: CombatSnapshot::default(),
            count_rows: Vec::new(),
            counted_assets: None,
        })
    }

    /// After GPU device loss: the overlay's GPU half on the new device.
    pub fn recreate_gpu(&mut self, gpu: &GpuContext, format: wgpu::TextureFormat) {
        self.overlay.recreate_gpu(gpu, format);
    }

    /// Applies what hot reload found changed and what live link received, before the frame's
    /// loading: once a frame. First answers the shader edits the renderer swapped in (or
    /// refused) since the last frame.
    pub fn reload(
        &mut self,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        scene: &mut Scene,
        fight: &mut Fight,
        host: &mut dyn DocumentHost,
    ) {
        let mut answered = self.shaders.answer(renderer);
        self.reload.shaders_answered(&mut answered);
        self.link.shaders_refused(&mut answered.link_errors);
        // Taken once for both: hot reload lists failed reloads, live link answers pushes with them.
        let changes = content.take_changes();
        let live = LiveFight { combat: fight.combat.as_mut(), scene: &mut *scene };
        let pack_errors = self.tuning.follow_packs(&changes, content, live);
        let frame = DocumentFrame {
            content: &mut *content,
            renderer: &mut *renderer,
            gpu,
            scene: &mut *scene,
            fight: &mut *fight,
            tuning: &mut self.tuning,
            host: &mut *host,
        };
        if self.reload.update(&changes, frame, &mut self.shaders) {
            self.link.disk_pack_changed();
        }
        if !pack_errors.is_empty() {
            self.reload.add_errors(pack_errors);
        }
        let frame = LinkFrame {
            content,
            renderer,
            gpu,
            scene,
            fight,
            tuning: &mut self.tuning,
            host,
            cvars: &self.cvars,
            shaders: &mut self.shaders,
            frame: self.frames,
            frame_time: self.frame_time,
        };
        self.link.update(&changes, frame);
    }

    /// After the frame's fixed steps, before it draws: reports an attempt that plays a live edit.
    pub fn after_steps(&mut self, combat: Option<&Combat>, scene: &Scene) {
        self.tuning.after_steps(combat, scene);
    }

    /// The frame's audio after its update (M6 U12b): live link's audio reports answered, and a pushed pack's
    /// changed cues and sounds added to the mixer again ([`Link::serve_audio`]).
    pub fn serve_audio(
        &mut self,
        audio: Option<&mut dyn LiveAudio>,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) {
        self.link.serve_audio(audio, content, renderer, gpu);
    }

    /// The captures live link asked for, if any: the frame about to be drawn answers them
    /// ([`crate::link::FrameCapture`]).
    pub fn take_capture(&mut self) -> Option<CaptureRequest> {
        self.link.take_capture()
    }

    /// Frames begun since the app started, as live link's status counts them.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// A new renderer (a tier change, device loss) builds the shaders hot reload and live link
    /// gave the last, answering the edits it left building.
    pub fn renderer_created(&mut self, renderer: &mut Renderer) {
        self.shaders.renderer_created(renderer);
    }

    /// The overlay sees each event first; the game gets what it doesn't use.
    pub fn handle_event(&mut self, event: &Event, game: &mut dyn FnMut(&Event)) {
        match event {
            Event::Window { event: WindowEvent::FocusGained, .. } => self.focused = true,
            Event::Window { event: WindowEvent::FocusLost, .. } => self.focused = false,
            _ => {}
        }
        self.overlay.handle_event(event, &mut |event| game(event));
    }

    /// The HUD's stick or a button holds this finger: the overlay's two-finger hold doesn't count it.
    pub fn claim_touch(&mut self, finger: sapphire_platform::FingerId, now: Timestamp) {
        self.overlay.claim_touch(finger, now);
    }

    /// Starts the frame at `now` on the platform clock: the overlay's time-driven toggle
    /// gesture, before the input update.
    pub fn poll(&mut self, now: Timestamp, game: &mut dyn FnMut(&Event)) {
        self.now = now;
        self.overlay.poll_gestures(now, &mut |event| game(event));
    }

    /// Advances the overlay's clock without a platform: offscreen frames are `frame` long.
    pub fn advance_offscreen(&mut self, frame: Duration) {
        self.now = Timestamp::from_nanos(self.now.as_nanos() + frame.as_nanos() as u64);
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    pub fn overlay_visible(&self) -> bool {
        self.overlay.is_visible()
    }

    /// Starts a frame of real length `frame_time` (and the CPU stages measured for it), paced as
    /// `pacing` says where a display paces frames.
    pub fn begin_frame(
        &mut self,
        frame_time: Duration,
        stages: Option<&Stages>,
        pacing: Option<FramePacing>,
    ) {
        self.frames += 1;
        self.frame_time = frame_time;
        self.pacing = pacing;
        let now = process_allocations();
        self.last_frame = AllocCounts {
            allocations: now.allocations - self.allocations_at.allocations,
            bytes: now.bytes - self.allocations_at.bytes,
        };
        self.allocations_at = now;
        let stages = stages.map(|stages| CpuStages {
            input: stages.input,
            simulation: stages.simulation,
            fixed_steps: stages.fixed_steps,
            audio: stages.audio,
            extract: stages.extract,
            secondary_motion: stages.secondary_motion,
            render: stages.render,
        });
        self.overlay.record_frame(frame_time, stages.as_ref());
    }

    /// Logs a tick's input when it differs from the last: how to see a pad or a keyboard reach the
    /// simulation's input while nothing plays it.
    pub fn log_tick_actions(&mut self, tick: &TickActions) {
        if *tick == self.tick {
            return;
        }
        self.tick = *tick;
        for (actor, actions) in tick.iter() {
            tracing::info!(
                target: LOG_TARGET,
                actor = actor.raw(),
                buttons = format_args!("{:#04x}", actions.buttons.bits()),
                stick_x = actions.stick.x(),
                stick_y = actions.stick.y(),
                "tick actions"
            );
        }
        if tick.is_empty() {
            tracing::info!(target: LOG_TARGET, "tick actions: neutral");
        }
    }

    /// Does what the combat panel asked of the recorder. Between frames, so no step sees a fight half
    /// started, and each still reads the bindings exactly once ([`SessionRecorder`]).
    pub fn apply_recorder(&mut self, fight: &mut Fight, scene: &mut Scene, content: &Content) {
        match self.overlay.recorder_controls().take() {
            Some(RecorderRequest::Start { scenario }) => {
                fight.start_recording_session(
                    scene,
                    content,
                    &mut self.recorder,
                    &scenario,
                    self.tuning.moves(),
                );
            }
            Some(RecorderRequest::Save) => fight.finish_recording_session(scene, &mut self.recorder, true),
            Some(RecorderRequest::Discard) => {
                fight.finish_recording_session(scene, &mut self.recorder, false)
            }
            None => {}
        }
    }

    /// The time controls' hook, before each fixed step: the world clock's, time of day's and the
    /// screen effects'. Allocation-free (rule R6).
    pub fn before_fixed_step(&mut self, scene: &mut Scene) {
        self.overlay.time_controls().before_fixed_step(&mut scene.world_clock_mut().0);
        self.overlay.tod_controls().apply(&mut scene.time_of_day_mut());
        let effects = self.overlay.effect_controls();
        scene.with_screen_effects(|stack, library| effects.apply(stack, library));
    }

    /// Builds the overlay's frame, after `Renderer::prepare` and before the frame graph is
    /// recorded, and sets the executor up for what it shows and for dynamic resolution, which
    /// needs GPU timings whether the overlay shows or not.
    pub fn update(&mut self, frame: FrameState<'_>, executor: &mut GraphExecutor) -> OverlayOutput {
        self.overlay.configure_graph(executor, frame.gpu, frame.gpu_timing);
        // Only a window has someone to play.
        let combat = self.overlay.shows_combat().then(|| {
            let refused = frame.scene.ground().props_refused();
            self.combat =
                crate::combat_panel::snapshot(frame.combat, refused, &self.recorder, frame.input.is_some());
            &self.combat
        });
        // The bench's count rows against their budgets (M5 X1), evaluated only while their panel shows.
        let shows_counts = self.overlay.shows_counts();
        self.count_rows.clear();
        if shows_counts {
            let before = self.counted_assets.unwrap_or(frame.assets);
            let counted = Counted::of(&frame.render, &frame.assets, &before, &frame.streaming)
                .with_scene(frame.scene)
                .with_field(frame.zone_field);
            let budgets = crate::fight_bench::counts::RunBudgets {
                column: crate::fight_bench::tier_column(frame.quality.stats().tier.id),
                assets: frame.assets.budgets,
            };
            self.count_rows.extend(live_rows().map(|row| CountRowView {
                group: row.group,
                name: row.name,
                value: (row.read)(&counted),
                budget: row.budget.on(&budgets),
            }));
        }
        self.counted_assets = shows_counts.then_some(frame.assets);
        self.overlay.update(&OverlayFrame {
            now: self.now,
            window: frame.window,
            allocations: self.last_frame,
            render: frame.render,
            quality: Some(frame.quality.stats()),
            pacing: self.pacing,
            workers: Some(sapphire_platform::worker_classes()),
            graph: executor,
            gpu: frame.gpu,
            input_device: frame.input.and_then(SandboxInput::last_device),
            gamepads: frame.input.map_or(0, SandboxInput::gamepads),
            cvars: &self.cvars,
            world_clock: frame.scene.world_clock(),
            time_of_day: Some(frame.scene.time_of_day()),
            characters: frame.scene.characters(),
            camera: frame.scene.packet().main_view().map(|view| view.camera),
            debug_labels: &frame.scene.packet().debug.labels,
            screen_effects: Some(frame.scene.screen_effects()),
            world_vfx: frame.scene.world_effect_stats().vfx,
            combat,
            assets: Some(frame.assets),
            // The process's footprint is a system call (a file's read on Linux): only while something shows.
            memory: self.overlay.is_visible().then(|| {
                sapphire_stage::memory_ledger(
                    &frame.render,
                    &executor.stats().pool,
                    &frame.assets,
                    frame.texture_bytes,
                    frame.audio.as_ref(),
                    sapphire_platform::process_memory().map_or(0, |memory| memory.now),
                )
                .with_ground_layers(frame.scene.ground_layer_bytes())
            }),
            audio: frame.audio,
            streaming: frame.scene.stream_stats(),
            hot_reload: Some(self.reload.status()),
            live_link: Some(self.link.status()),
            counts: &self.count_rows,
        })
    }

    /// Adds the overlay's pass, after the renderer's.
    pub fn record<'f>(&'f mut self, graph: &mut FrameGraph<'f>, target: TextureId) {
        self.overlay.record(graph, target);
    }

    /// Takes text input on `window` while an overlay text field has focus.
    pub fn sync_text_input(window: &Window, output: &OverlayOutput) {
        let active = window.is_text_input_active();
        if output.text_input && !active {
            // The console takes commands and cvar names: no automatic capitals or corrections.
            window.start_text_input(TextInputKind::Verbatim);
        } else if !output.text_input && active {
            window.stop_text_input();
        }
        if let Some(area) = output.text_area {
            window.set_text_input_area(area.area, area.cursor_x);
        }
    }
}

fn process_allocations() -> AllocCounts {
    let stats = alloc::stats();
    AllocCounts { allocations: stats.total_allocations, bytes: stats.total_bytes }
}
