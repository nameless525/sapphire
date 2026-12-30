//! `--offscreen` (`dev` builds): the scene drawn into an offscreen target until the process is
//! told to quit (or for `--frames`), applying hot reload's changes and live link's pushes and
//! answering live link's captures (see [`crate::offscreen`]).
//!
//! It is how the desktop runs what a device runs without opening a window, which would take
//! focus from whoever uses the machine: `cargo xtask link` pushes to it at 127.0.0.1:7811 as to a
//! phone, `cargo xtask link capture <png>` writes what it draws, and A8's watcher reloads what
//! changes on disk. The M1 exit run's desktop leg runs on it (`docs/m1-exit-run.md`).
//!
//! With `--record <file> --scenario <name> --script <name>` it runs a fight beside the scene, one tick a
//! frame, which live tuning edits and whose recording is written when it quits (M2 T2).
//!
//! With `--draw-every <n>` every frame steps, animates, prepares and records and one in `n` runs its graph, so a
//! long run on a software GPU costs what its simulation and the renderer's CPU side cost. A live link capture
//! always draws.
//!
//! With `--cues` a fight's sound goes through the real mixer with no device (`OfflineAudio`), so a long
//! run holds what a fight in a window holds.
//!
//! Its stage is the capture and bench modes' ([`Stage`]), which prewarms the post variants the
//! scene may draw at startup (`Scene::effect_variants`, `Renderer::prewarm_post`), as the
//! windowed app does; replaced screen effect presets prewarm theirs as hot reload or live link
//! applies them. It follows `r.tier` as the windowed app does, with a new renderer on the same
//! device, and draws at that tier's rate (M2 Z1): Mobile-Low's frames are 1/30 s, each with two fixed
//! steps, as a phone's are. It has no device loss to rebuild after.
//!
//! It draws one frame per iteration of the platform's loop, so SDL still delivers its events:
//! Ctrl-C and `kill` (SIGINT, SIGTERM) come as a quit, which ends the run. The scene moves at its own
//! speed while frames keep up with that rate, and slower when they don't; the rest of each frame is
//! slept out, so an idle scene costs a fraction of a core rather than all of one. Every two seconds it
//! logs `frame stats` as the windowed app does: the frames drawn, their mean and the longest, which shows
//! whether anything held a frame (a shader push builds off the frame thread, M1 A8 follow-up 2), with what
//! they allocated and what the heap holds, so a long run can say whether anything grows.

use std::io::Read;
use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sapphire_platform::{AppControl, AppInitError};
use sapphire_rhi::wgpu;
use sapphire_time::{Stopwatch, TICK_HZ};

use crate::LOG_TARGET;
use crate::app::create_renderer;
use crate::fight_bench::{frame_length, steps_a_frame};
use crate::offscreen::{FORMAT, Stage, tier_changed};
use crate::options::Options;
use sapphire_stage::audio::live::LiveAudio;
use sapphire_stage::audio::{Heard, OfflineAudio, ShowSounds};

/// How often the frame stats line is logged, as the windowed app's.
const REPORT_INTERVAL: Duration = Duration::from_secs(2);

/// The offscreen stage, drawn a frame at a time.
pub(crate) struct Serving {
    // Drop order: the target before the stage's device.
    view: wgpu::TextureView,
    _target: wgpu::Texture,
    stage: Stage,
    /// What a new renderer holds and is made with.
    options: Options,
    size: (u32, u32),
    /// Frames still to draw, with `--frames`.
    remaining: Option<u64>,
    /// Frames so far, drawn or lost (`--draw-every`).
    frames: u64,
    /// The frames since the last frame stats line.
    lengths: FrameLengths,
    /// A fight's sound, with `--cues`.
    audio: Option<OfflineAudio>,
    /// Since the first frame, and when on it the next is due. A sleep overshoots by a millisecond or
    /// more, which at 30 frames a second came to 25 when each frame slept for what was left of its own.
    clock: Stopwatch,
    due: Duration,
    /// Set once standard input ends, with `--quit-on-stdin-eof`.
    input_ended: Option<Arc<AtomicBool>>,
}

/// Watches `input` on a thread of its own until it ends, and sets the flag returned then: the end of a parent's
/// pipe, when the parent goes (`--quit-on-stdin-eof`, M6 T19). What's read is thrown away. `None` if the thread
/// can't start, which leaves the run to its other ends.
fn watch_until_ended(mut input: impl Read + Send + 'static) -> Option<Arc<AtomicBool>> {
    let ended = Arc::new(AtomicBool::new(false));
    let set = Arc::clone(&ended);
    let spawned = std::thread::Builder::new().name("stdin watch".to_owned()).spawn(move || {
        // copy retries Interrupted reads. An unrecoverable error also ends the watch.
        if let Err(error) = std::io::copy(&mut input, &mut std::io::sink()) {
            tracing::warn!(target: LOG_TARGET, %error, "standard input failed");
        }
        set.store(true, Ordering::Release);
    });
    match spawned {
        Ok(_) => Some(ended),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "can't watch standard input: --quit-on-stdin-eof does nothing");
            None
        }
    }
}

/// Frames drawn over a window of about [`REPORT_INTERVAL`], for the frame stats line.
struct FrameLengths {
    /// Since the window started.
    window: Stopwatch,
    /// The time they took to draw, summed.
    drawn: Duration,
    frames: u32,
    /// The longest time a frame took to draw.
    longest: Duration,
    /// The process's allocations when the window started.
    allocations: u64,
}

impl FrameLengths {
    fn new() -> Self {
        Self {
            window: Stopwatch::start(),
            drawn: Duration::ZERO,
            frames: 0,
            longest: Duration::ZERO,
            allocations: sapphire_core::alloc::stats().total_allocations,
        }
    }

    /// Counts a frame that took `drawn` to draw, and logs the window's once it is long enough.
    fn record(&mut self, drawn: Duration) {
        self.drawn += drawn;
        self.frames += 1;
        self.longest = self.longest.max(drawn);
        let window = self.window.elapsed();
        if window < REPORT_INTERVAL {
            return;
        }
        let heap = sapphire_core::alloc::stats();
        tracing::info!(
            target: LOG_TARGET,
            frames = self.frames,
            fps = format_args!("{:.1}", f64::from(self.frames) / window.as_secs_f64()),
            mean_ms = format_args!("{:.2}", self.drawn.as_secs_f64() * 1e3 / f64::from(self.frames)),
            longest_ms = format_args!("{:.2}", self.longest.as_secs_f64() * 1e3),
            allocs_per_frame = (heap.total_allocations - self.allocations) / u64::from(self.frames),
            live_bytes = heap.live_bytes,
            "frame stats"
        );
        *self = Self::new();
    }
}

impl Serving {
    /// Draws `stage`'s scene, made as `options` say, at `width` by `height`, `--frames` frames or
    /// until the process quits.
    pub fn new(mut stage: Stage, options: Options, width: u32, height: u32) -> Result<Self, AppInitError> {
        // The zone's ambience plays beside the fight's cues (M6 U7), and without them, for a zone with sounds or a
        // weather that may strike (its thunder, M6 W8b): its cues are `follow_zone`'s to load, on the first frame,
        // so one that doesn't load costs only itself.
        let ambience = !stage.scene.ambience_cues().is_empty();
        let show = stage.show.fight.show.cue_show().map(game_combat::cues::CueShow::sounds_to_load);
        let audio = match (show, &options.cue) {
            (Some(sounds), _) => {
                Some(OfflineAudio::for_show(&sounds, &mut stage.content, &mut stage.renderer, &stage.gpu)?)
            }
            // `--offline-audio`'s cue (M6 U12b): the mixer runs, and nothing is heard. Asked before a zone's
            // ambience alone, which `follow_zone` brings to it all the same (fixed after line 29's review: the
            // ambience's arm came first, and a zone with sounds played no cue).
            (None, Some(cue)) if options.offline_audio => {
                Some(OfflineAudio::for_cue(cue, &mut stage.content, &mut stage.renderer, &stage.gpu)?)
            }
            (None, _) if ambience => Some(OfflineAudio::for_show(
                &ShowSounds::default(),
                &mut stage.content,
                &mut stage.renderer,
                &stage.gpu,
            )?),
            (None, _) => None,
        };
        let target = stage.target(width, height, wgpu::TextureUsages::empty());
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let frame_limit = options.frame_limit;
        tracing::info!(target: LOG_TARGET, width, height, ?frame_limit, "drawing offscreen until told to quit");
        let lengths = FrameLengths::new();
        let input_ended = if options.quit_on_stdin_eof { watch_until_ended(std::io::stdin()) } else { None };
        Ok(Self {
            view,
            _target: target,
            stage,
            options,
            size: (width, height),
            remaining: frame_limit,
            frames: 0,
            lengths,
            audio,
            clock: Stopwatch::start(),
            due: Duration::ZERO,
            input_ended,
        })
    }

    /// Ends the fight, if there is one, and says how the app should leave.
    pub fn finish(&mut self) -> AppControl {
        if let Err(error) = self.stage.check_gpu() {
            tracing::error!(target: LOG_TARGET, %error, "offscreen frame failed");
            return AppControl::Fail;
        }
        match self.stage.show.fight.finish() {
            Ok(()) => AppControl::Exit,
            Err(error) => {
                tracing::error!(target: LOG_TARGET, %error, "the fight didn't end cleanly");
                AppControl::Fail
            }
        }
    }

    /// Draws the next frame, then sleeps out the rest of its time.
    pub fn frame(&mut self) -> AppControl {
        if self.remaining == Some(0) {
            return self.finish();
        }
        if self.input_ended.as_ref().is_some_and(|ended| ended.load(Ordering::Acquire)) {
            tracing::info!(target: LOG_TARGET, "standard input ended: quitting");
            return self.finish();
        }
        let stopwatch = Stopwatch::start();
        if let Err(error) = self.draw() {
            tracing::error!(target: LOG_TARGET, %error, "offscreen frame failed");
            return AppControl::Fail;
        }
        self.remaining = self.remaining.map(|remaining| remaining - 1);
        self.lengths.record(stopwatch.elapsed());
        if self.remaining == Some(0) {
            return self.finish();
        }
        // A frame after the last was due, or now if this one ran late.
        let frame = frame_length(self.stage.quality.frame_rate().map_or(TICK_HZ, NonZero::get));
        self.due = (self.due + frame).max(self.clock.elapsed());
        if let Some(rest) = self.due.checked_sub(self.clock.elapsed()) {
            std::thread::sleep(rest);
        }
        AppControl::Continue
    }

    /// Follows `r.tier`: a new tier gets a new renderer with its settings, on the same device, as
    /// in the windowed app. If that fails the old tier and renderer stay.
    fn follow_tier(&mut self) {
        let stage = &mut self.stage;
        let Some(previous) = stage.quality.update_tier() else { return };
        let settings = stage.quality.fixed_size(self.options.render_settings(stage.quality.tier_settings()));
        match create_renderer(
            &mut stage.content,
            &mut stage.show.fight.show,
            &stage.gpu,
            FORMAT,
            settings,
            &self.options,
            Some((&mut stage.scene, stage.quality.active().id)),
        ) {
            Ok(mut renderer) => {
                crate::app::set_meshes(
                    &mut stage.scene,
                    &mut stage.show,
                    &mut renderer,
                    &mut stage.content,
                    &stage.gpu,
                );
                stage.renderer = renderer.renderer;
                stage.hooks.dev.renderer_created(&mut stage.renderer);
                stage.scene.prewarm(&*stage.show, &mut stage.renderer);
                // The new renderer's scene starts empty.
                stage.scene.resend_instances();
                tracing::info!(target: LOG_TARGET, tier = %stage.quality.active().id, "renderer rebuilt for the quality tier");
            }
            Err(error) => {
                tracing::error!(target: LOG_TARGET, %error, tier = %stage.quality.active().id, "no renderer for the quality tier; keeping the last one");
                stage.quality.restore(previous);
                return;
            }
        }
        tier_changed(
            &mut stage.scene,
            &mut stage.show,
            stage.quality.active().id,
            stage.renderer.settings(),
            &self.options,
        );
        stage.take_tier_settings();
    }

    fn draw(&mut self) -> Result<(), AppInitError> {
        self.follow_tier();
        let stage = &mut self.stage;
        let rate = stage.quality.frame_rate().map_or(TICK_HZ, NonZero::get);
        let steps = steps_a_frame(rate);
        for _ in 0..steps {
            stage.fixed_step();
        }
        let dt = steps as f32 / TICK_HZ as f32;
        if let Some(audio) = &mut self.audio {
            if let Err(error) =
                audio.follow_zone(&stage.scene, &mut stage.content, &mut stage.renderer, &stage.gpu)
            {
                tracing::warn!(target: LOG_TARGET, %error, "a zone's ambience didn't load");
            }
            audio.update(dt, stage.scene.sound(), stage.show.fight.cue_sounds(false, &stage.scene));
            audio.mix(dt);
        }
        let live = self.audio.as_mut().map(|audio| audio as &mut dyn LiveAudio);
        stage.hooks.dev.serve_audio(live, &mut stage.content, &mut stage.renderer, &stage.gpu);
        // A conversation's voice moves its role's mouth, and a heard line keeps its caption, as in the game (M5 C6,
        // M6 U14).
        stage.show.fight.hear(self.audio.as_ref().map_or(Heard::NOTHING, OfflineAudio::heard));
        stage.show.fight.show.end_cue_frame(&mut stage.scene, dt, dt, 1.0, &mut ());
        // Captures asked for while the last frame was drawn: this one answers them, drawn into a
        // target that can be read back.
        match stage.hooks.dev.take_capture().and_then(|request| request.start(&stage.gpu, self.size, FORMAT))
        {
            Some(capture) => {
                // No picture past a graph or GPU error: the error's the answer, and it ends the run.
                if let Err(error) = stage
                    .render(capture.view(), 1.0, |graph, target| capture.record(graph, target))
                    .and_then(|()| stage.check_gpu())
                {
                    capture.refuse(&error);
                    return Err(error);
                }
                capture.finish(&stage.gpu, stage.hooks.dev.frames());
            }
            None => {
                let every = self.options.draw_every.map(|every| u64::from(every.get()));
                stage.lose_frames = every.is_some_and(|every| !self.frames.is_multiple_of(every));
                let rendered = stage.render(&self.view, 1.0, |_, _| {});
                stage.lose_frames = false;
                rendered?;
                // One frame in flight at most, as on a display.
                stage.gpu.device().poll(wgpu::PollType::wait_indefinitely()).map_err(AppInitError::msg)?;
            }
        }
        stage.scene.end_frame();
        self.frames += 1;
        stage.check_gpu()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interruption_is_not_the_end_of_the_parent_pipe() {
        struct Input(std::sync::mpsc::Receiver<std::io::Result<u8>>, std::sync::mpsc::Sender<()>);
        impl Read for Input {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                self.1.send(()).unwrap();
                let Ok(byte) = self.0.recv() else { return Ok(0) };
                bytes[0] = byte?;
                Ok(1)
            }
        }
        let (send, input) = std::sync::mpsc::channel();
        let (signal, reading) = std::sync::mpsc::channel();
        let ended = watch_until_ended(Input(input, signal)).unwrap();
        send.send(Err(std::io::ErrorKind::Interrupted.into())).unwrap();
        send.send(Ok(42)).unwrap();
        for _ in 0..3 {
            reading.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        assert!(!ended.load(Ordering::Acquire));
        drop(send);
    }

    /// The end of a parent's pipe is seen: what ends the run with `--quit-on-stdin-eof`.
    #[test]
    fn input_that_ends_is_seen_to_end() {
        let ended =
            watch_until_ended(std::io::Cursor::new(b"anything a parent wrote".to_vec())).expect("watching");
        let waited = Stopwatch::start();
        while !ended.load(Ordering::Acquire) {
            assert!(waited.elapsed() < Duration::from_secs(10), "the end wasn't seen");
            std::thread::yield_now();
        }
    }
}
