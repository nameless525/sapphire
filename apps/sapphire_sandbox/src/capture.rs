//! `--capture <png>`: renders the sandbox scene after a fixed number of simulation ticks into
//! an offscreen target and writes it as a PNG (see [`crate::offscreen`]).
//!
//! With `--capture-frames` it draws several frames and writes the last, as temporal AA needs: a
//! still scene redrawn while the history converges (`--capture-step 0`), or the scene playing at
//! 60 fps up to the capture's tick (`--capture-step 1`). The jitter follows the renderer's frame
//! count, so every run draws the same frames. With `--draw-every <n>` only one of those earlier frames in `n` runs
//! its graph, the first among them; the rest are prepared and recorded and lost, and the captured frame always
//! draws. That's for a fight beside the renderer on a software GPU: its picture's history isn't the full run's.
//!
//! With `SAPPHIRE_CAPTURE_SEQUENCE=<dir>` set, every one of those frames is read back and written to `<dir>`
//! (a folder with no PNGs, separate from the capture) as `frame-NNNNN.png`, the captured one last:
//! a sequence for `sapphire_testkit flashes` to judge (M4 A3).
//! `--capture-step 1` makes it the fight at 60 fps; frames `--draw-every` loses aren't written.
//!
//! `--capture-every <ticks>` (M6 W25) writes a sequence beside the PNG, to judge shimmer, ghosting and pops by: the
//! scene plays `--capture-frames` up to `--capture-ticks` at the tier's frame rate (a frame a tick at 60 a second,
//! one every two at Mobile-Low's 30) or at `--capture-step`'s, so temporal AA's history is the real one, and one
//! frame in `<ticks>` is written as `<name>-NNNNN.png`, numbered by its tick and counted back from the last, which is
//! the capture itself ([`Sequence`]). Frames of an earlier sequence of that name that this one wouldn't write over
//! stop it before it plays ([`Sequence::anothers_frame`]).
//!
//! Between its frames a zone's streaming settles as it does before any capture's first ([`settle_zone`]), and places
//! land in an order the machine's reads don't change (`Options::captures_a_sequence`). So nothing comes in late, as
//! it can in play, and streaming changes nothing from run to run; but a place still appears whole, in one tick, as it
//! comes within the tier's reach, as it does in play. A plain capture doesn't settle between its frames, as every
//! golden was taken: where places come in while it plays, its last frame can differ from a sequence's, as two plain
//! captures' do.
//!
//! Two runs to compare byte for byte want `--aa msaa`. With temporal AA its history carries on whatever two runs
//! differ by: a code value in a few pixels on Metal with nothing streaming, and more through a zone trip.
//!
//! Next to the PNG it writes `<name>.adapter.txt` (`backend=`, `adapter=`, `device_type=`,
//! `driver=` lines) naming the GPU that rendered it, so golden-image tests
//! (`cargo xtask golden`) compare against the right backend's reference.

use std::fs::File;
use std::io::BufWriter;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use game_flow::capture::GameCapture;
use game_flow::game::GameSetup;
use game_flow::progress::{Progress, progress_store};
use game_flow::show::GameShow;
use game_ui::hud::OffscreenDisplay;
use game_ui::menus::PlayerSettings;
use sapphire_platform::{AppInitError, Platform};
use sapphire_render::quality::QualitySettings;
use sapphire_render::{CascadeCache, LocalAir};
use sapphire_rhi::{GpuContext, wgpu};
use sapphire_save::ProgressStore;

use crate::LOG_TARGET;
use crate::offscreen::Stage;
use crate::options::GameStart;
use game_combat::combat::CaptureFrames;
use sapphire_stage::gpu_failure;
use sapphire_stage::{CaptureTextures, Readback};

/// Frames drawn before a capture with the debug overlay shown: egui sizes its windows over its
/// first frames, and the frame graph's report and GPU timings come back a frame or two late.
const OVERLAY_WARMUP_FRAMES: u32 = 8;

/// A same-executable reference path for validating capture warmup dead-pass elimination.
const HISTORY_ONLY_ENV: &str = "SAPPHIRE_CAPTURE_HISTORY_ONLY";

/// The directory a capture writes each of its frames to, for a flash analysis (M4 A3).
const SEQUENCE_ENV: &str = "SAPPHIRE_CAPTURE_SEQUENCE";

/// The analyser reads every PNG in the directory, including old frames and an extra copy of the last
/// frame if the ordinary capture is written there too.
fn prepare_flash_sequence(dir: &Path, capture: &Path) -> Result<(), AppInitError> {
    std::fs::create_dir_all(dir)?;
    let output = sapphire_core::path::resolve_existing_prefix(capture)?;
    if output.parent() == Some(dir.canonicalize()?.as_path()) {
        return Err(AppInitError::msg(format!("write --capture outside {SEQUENCE_ENV}")));
    }
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png")) {
            return Err(AppInitError::msg(format!(
                "{SEQUENCE_ENV} found {}. Choose a folder without PNGs to avoid mixing sequences",
                path.display()
            )));
        }
    }
    Ok(())
}

/// A replay can first disagree on its last tick. Stream sequence PNGs to sibling files until the
/// fight and GPU checks pass, leaving any previous sequence untouched on a rejected run.
#[derive(Default)]
struct PendingFrames {
    files: Vec<(PathBuf, PathBuf)>,
}

impl PendingFrames {
    fn stage(
        &mut self,
        paths: [Option<PathBuf>; 2],
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), AppInitError> {
        use std::io::Write as _;

        for path in paths.into_iter().flatten() {
            let pending = path.with_extension(format!("{}.pending", std::process::id()));
            let file = File::create_new(&pending)
                .map_err(|e| AppInitError::msg(format!("{}: {e}", pending.display())))?;
            self.files.push((pending, path));
            let mut writer = BufWriter::new(file);
            encode_png(&mut writer, width, height, pixels).map_err(AppInitError::msg)?;
            writer.flush()?;
        }
        Ok(())
    }

    fn publish(mut self) -> Result<(), AppInitError> {
        for (pending, path) in &self.files {
            std::fs::rename(pending, path)
                .map_err(|e| AppInitError::msg(format!("{}: {e}", path.display())))?;
        }
        self.files.clear();
        Ok(())
    }
}

impl Drop for PendingFrames {
    fn drop(&mut self) {
        for (pending, _) in &self.files {
            let _ = std::fs::remove_file(pending);
        }
    }
}

/// The paired lightning controls for exit 15. The stage normally gets no flash rule in a
/// capture without fight cues. Ask the same admission callback explicitly before extraction.
const LIGHTNING_ENV: &str = "SAPPHIRE_CAPTURE_LIGHTNING";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LightningTrace {
    Observe,
    Allow,
    Hold,
}

impl LightningTrace {
    fn requested(value: Option<&std::ffi::OsStr>) -> Result<Option<Self>, AppInitError> {
        match value.and_then(std::ffi::OsStr::to_str) {
            None if value.is_none() => Ok(None),
            Some("observe") => Ok(Some(Self::Observe)),
            Some("allow") => Ok(Some(Self::Allow)),
            Some("hold") => Ok(Some(Self::Hold)),
            _ => Err(AppInitError::msg(format!("{LIGHTNING_ENV} must be observe, allow or hold"))),
        }
    }

    fn rule(self, scene: &mut sapphire_stage::scene::Scene) -> u32 {
        let mut attempts = 0;
        if self != Self::Observe {
            scene.rule_lightning(sapphire_world::weather::lightning::ScreenRule { reduced: false }, |_| {
                attempts += 1;
                self == Self::Allow
            });
        }
        attempts
    }

    fn report(self, stage: &Stage, frame: u32, attempts: u32) {
        let stats = stage.scene.lightning_stats();
        let packet = stage.scene.packet();
        tracing::info!(target: LOG_TARGET,
            frame, seconds = packet.time_seconds, rule = ?self, attempts,
            strikes = stats.strikes, held = stats.held, global = stats.flash, deck = packet.storm.flash,
            "capture lightning");
    }
}

/// Where frame `index` of [`SEQUENCE_ENV`]'s sequence goes in `dir`: names that sort in the frames' order.
fn sequence_frame(dir: &Path, index: u32, last: u32) -> PathBuf {
    dir.join(format!("frame-{index:0width$}.png", width = digits(last)))
}

/// Keep five places for short sequences and pad every number to the width of the last.
fn digits(last: u32) -> usize {
    last.max(10_000).ilog10() as usize + 1
}

/// The frames `--capture-every` keeps of a capture that plays (M6 W25).
#[derive(Clone, Copy, Debug)]
struct Sequence<'a> {
    /// The capture's own PNG, which the frames are written beside.
    path: &'a Path,
    /// A frame is kept every this many ticks, a multiple of `step`.
    every: NonZeroU32,
    /// The ticks between the frames that play.
    step: u32,
    /// The capture's tick, the last frame's.
    ticks: u32,
    /// How many frames play, the last among them.
    count: u32,
}

impl Sequence<'_> {
    /// Where the frame drawn `before` frames before the last is written, if it's kept: counted back from the last,
    /// so the last always is, and the frames are evenly apart. A frame before the first that plays (the overlay's
    /// warm-up) isn't.
    fn kept(&self, before: u32) -> Option<PathBuf> {
        if before >= self.count {
            return None;
        }
        let back = before.checked_mul(self.step)?;
        let tick = self.ticks.checked_sub(back)?;
        back.is_multiple_of(self.every.get()).then(|| self.frame(tick))
    }

    /// A frame beside the capture, numbered as this sequence's are, that it won't write over: another run's, which a
    /// look at the folder would take for this one's. The first by name, if there is one.
    fn anothers_frame(&self) -> std::io::Result<Option<PathBuf>> {
        let dir = match self.path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        let name = self.path.file_stem().unwrap_or_default().to_string_lossy();
        let numbered = |file: &str| {
            let number = file.strip_prefix(&*name)?.strip_prefix('-')?.strip_suffix(".png")?;
            (number.len() >= 5 && number.bytes().all(|byte| byte.is_ascii_digit())).then_some(())
        };
        let entries = match std::fs::read_dir(dir) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            entries => entries?,
        };
        let own: Vec<PathBuf> = (0..self.count).filter_map(|before| self.kept(before)).collect();
        let mut others = Vec::new();
        for entry in entries {
            let file = entry?.file_name();
            let path = self.path.with_file_name(&file);
            if numbered(&file.to_string_lossy()).is_some() && !own.contains(&path) {
                others.push(path);
            }
        }
        Ok(others.into_iter().min())
    }

    /// `<name>-NNNNN.png`, the frame at `tick`: names that sort in the frames' order.
    fn frame(&self, tick: u32) -> PathBuf {
        let mut name = self.path.file_stem().unwrap_or_default().to_owned();
        name.push(format!("-{tick:0width$}.png", width = digits(self.ticks)));
        self.path.with_file_name(name)
    }
}

fn history_only_requested(value: Option<&std::ffi::OsStr>) -> Result<bool, AppInitError> {
    match value.and_then(std::ffi::OsStr::to_str) {
        None if value.is_none() => Ok(true),
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        _ => Err(AppInitError::msg(format!("{HISTORY_ONLY_ENV} must be on or off"))),
    }
}

/// What a capture's steps ask of its stage: a seam, so that a test can play a trip whose load takes as long as
/// it likes.
trait Steps {
    /// One step of the stage, and whether a trip or a timeline held it, running no tick of the fight.
    fn step_held(&mut self) -> bool;
    /// Whether a zone trip is under way.
    fn tripping(&self) -> bool;
    /// Whether the trip under way waits on its load (`FightShow::trip_loading`).
    fn trip_loading(&self) -> bool;
    /// A frame prepared and recorded and never run (`Stage::lose_frames`): the content's update, the trip's
    /// frame and the streaming run, and the renderer takes nothing from it.
    fn lose_frame(&mut self) -> Result<(), AppInitError>;
}

/// The capture's stage, and the target its lost frames record into.
struct Capturing<'a> {
    stage: &'a mut Stage,
    view: &'a wgpu::TextureView,
}

impl Steps for Capturing<'_> {
    fn step_held(&mut self) -> bool {
        let held = self.stage.show.fight.held_steps();
        self.stage.step();
        self.stage.show.fight.held_steps() != held
    }

    fn tripping(&self) -> bool {
        self.stage.show.fight.show.trip_phase().is_some()
    }

    fn trip_loading(&self) -> bool {
        self.stage.show.fight.show.trip_loading(&self.stage.scene, &self.stage.content)
    }

    fn lose_frame(&mut self) -> Result<(), AppInitError> {
        let stage = &mut *self.stage;
        stage.lose_frames = true;
        let lost = stage.render_capture_warmup(self.view, false);
        stage.lose_frames = false;
        lost?;
        stage.scene.end_frame();
        stage.gpu.device().poll(wgpu::PollType::wait_indefinitely()).map_err(AppInitError::msg)?;
        Ok(())
    }
}

/// A tick of a capture: a stage's step, a frame's worth. A frame a cutscene holds the fight for is a frame,
/// so `--capture-ticks` counts it; `through`, for a capture of a replay's end or `--capture-through-trips`
/// (M5 M6), steps on through it, since the end is the replay's last tick (M3 Q3).
///
/// A zone trip holds the fight until its zone has loaded, its first cells are in and its wipe has covered and
/// cleared, and only a frame moves those on (M3 W4): without frames, a capture of `zone-trip`'s end never ended
/// (M3 Z2). So a step a trip holds is followed by a frame, and then by more with no step between for as long
/// as the trip waits on its load. The wipe goes by the steps' time and the load by nobody's, so the steps a
/// trip holds, and the scene's clock under its wipe with them, are the same however long the load took. Each of
/// those frames is lost, so the renderer takes nothing from them, neither the jitter's phase nor a history: the
/// frames after the trip draw on from where the frames before it left the renderer, as if the trip had cost
/// none. A capture through a trip is the replay's ticks and the content's, never the load's (the M5 fix: drawn
/// frames, a step after each, made `zone-trip-hub` follow how long its load took).
fn step(stage: &mut impl Steps, through: bool) -> Result<(), AppInitError> {
    loop {
        if !stage.step_held() || !through {
            return Ok(());
        }
        if stage.tripping() {
            stage.lose_frame()?;
            while stage.trip_loading() {
                stage.lose_frame()?;
            }
        }
    }
}

/// `--game`: the game's own show on the content's flow, from `start`, over `progress`'s save if there is one,
/// drawn `ticks` frames with no window on the player's `quality` settings (`--tier` and the rest of the
/// command line's), its cascades kept as `shadow_cache` says (`--shadow-cache`, M5 D8), its foliage taking
/// the wind field's local air as `local_air` says (`--local-air`, M6 Y1), its springs leaning into the air
/// unless `spring_wind` says not (`--spring-wind`, M6 Y3), and written as
/// any capture is (M3 G1). In `language` if one's given, and walking forward
/// into a cutscene if `forward` (M3 Q4), drawing from frame `draw_from` (`GameCapture::draw_from`), its menus
/// and HUD as `display` shows them (M4 S5), photo mode opened before the last frame if `photo` (M6 W18), and the title's version labelled `version` (0.1.0). It keeps no run's file, and the save only in a scratch directory it
/// takes away after.
pub(crate) fn game(
    platform: &Platform,
    path: &Path,
    (start, progress, forward, language, draw_from, version): (
        GameStart,
        Option<&Path>,
        bool,
        Option<&str>,
        u32,
        String,
    ),
    (ticks, size, display, photo): (u32, (u32, u32), OffscreenDisplay, bool),
    (quality, shadow_cache, local_air, spring_wind): (
        QualitySettings,
        Option<CascadeCache>,
        Option<LocalAir>,
        Option<bool>,
    ),
) -> Result<(), AppInitError> {
    let scratch = progress.map(Scratch::holding).transpose()?;
    let setup =
        GameSetup { store: scratch.as_ref().map(|scratch| scratch.store.clone()), ..GameSetup::default() };
    let mut settings = PlayerSettings::default();
    if let Some(language) = language {
        language.clone_into(&mut settings.language);
    }
    let (mut show, first) = GameShow::from_content(platform.content(), settings, setup)?;
    show.show_version(version);
    let capture = GameCapture {
        choose: start.command(),
        size,
        ticks,
        at_tick: None,
        quality,
        forward,
        draw_from,
        boot: false,
        display,
        shadow_cache,
        local_air,
        spring_wind,
        photo,
    };
    let captured = game_flow::capture::capture(platform.host(), show, &first, &capture, None)?;
    write_png(path, size.0, size.1, &captured.pixels)?;
    write_adapter_info(path, &captured.adapter)?;
    tracing::info!(target: LOG_TARGET, path = %path.display(), ?start, first_use = captured.first_use, "the game captured");
    Ok(())
}

/// A save of `--progress`'s, in a directory of its own for as long as this lives.
struct Scratch {
    dir: PathBuf,
    store: ProgressStore<Progress>,
}

impl Scratch {
    /// The save `path` holds, a `Progress` document, written to a new scratch directory's store.
    fn holding(path: &Path) -> Result<Self, AppInitError> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| AppInitError::msg(format!("--progress {}: {error}", path.display())))?;
        let progress: Progress = sapphire_serialize::from_ron(&text)
            .map_err(|error| AppInitError::msg(format!("--progress {}: {error}", path.display())))?;
        let dir = std::env::temp_dir().join(format!("sapphire-sandbox-progress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let store = progress_store(&dir, |path, bytes| std::fs::write(path, bytes));
        let snapshot = store.snapshot(&progress).map_err(AppInitError::msg)?;
        store.write(&snapshot).map_err(AppInitError::msg)?;
        Ok(Self { dir, store })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The most passes a capture waits for a zone's streaming to settle over. Each sleeps a millisecond and runs the
/// content's update, its uploads among it, so at least ten seconds of sleeps: a bound on a capture that would
/// never settle, not a budget a scene should come near.
const ZONE_SETTLE_PASSES: u32 = 10_000;

/// Streams the zone on stage, with no frame drawn, until nothing in reach is left to stream, and returns the passes
/// it took: see [`run`], which settles before a capture's first frame, and between a sequence's frames.
fn settle_zone(stage: &mut Stage) -> Result<u32, AppInitError> {
    let mut passes = 0;
    while let Some((why, stats)) = stage.scene.zone_streaming_unsettled(&stage.content) {
        passes += 1;
        if passes > ZONE_SETTLE_PASSES {
            return Err(AppInitError::msg(format!(
                "the zone's streaming didn't settle for the capture in {ZONE_SETTLE_PASSES} passes: {why} ({} \
                 places in reach with entities to come, {} pending, {} loading, {} grass chunks queued)",
                stats.unready,
                stats.pending,
                stats.loading,
                stage.content.zone_field_stats().grass_queued
            )));
        }
        stage.stream_without_frame();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    Ok(passes)
}

pub(crate) fn run(
    stage: &mut Stage,
    path: &Path,
    (ticks, through): (u32, bool),
    (frames, draw_every, every): (CaptureFrames, Option<NonZeroU32>, Option<NonZeroU32>),
    width: u32,
    height: u32,
) -> Result<(), AppInitError> {
    let trace = LightningTrace::requested(std::env::var_os(LIGHTNING_ENV).as_deref())?;
    let history_only = history_only_requested(std::env::var_os(HISTORY_ONLY_ENV).as_deref())?;
    let every_frame = std::env::var_os(SEQUENCE_ENV).map(PathBuf::from);
    if let Some(dir) = &every_frame {
        prepare_flash_sequence(dir, path)?;
    }
    let sequence = every.map(|every| Sequence { path, every, step: frames.step, ticks, count: frames.count });
    let mut pending = PendingFrames::default();
    let (mut kept, mut settled_between) = (0_u32, 0_u32);
    let mut history_only_frames = 0_u32;
    // Frames whose graph ran, the captured one among them.
    let mut drawn = 1_u32;
    let first = frames.first_tick(ticks).ok_or_else(|| {
        AppInitError::msg(format!(
            "--capture-frames {}, {} ticks apart, start before tick 0 for a capture at tick {ticks}",
            frames.count, frames.step
        ))
    })?;
    if let Some(other) = sequence.as_ref().map(Sequence::anothers_frame).transpose()?.flatten() {
        return Err(AppInitError::msg(format!(
            "--capture-every found {}, a frame of another sequence this one wouldn't write over: the two would mix. \
             Give an empty folder or another name, or move its frames",
            other.display()
        )));
    }
    let target = stage.target(width, height, wgpu::TextureUsages::empty());
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    for _ in 0..first {
        step(&mut Capturing { stage, view: &view }, through)?;
    }
    // A zone walked into settles first (M6 G2b): its places' loads finish on the asset server's threads and the
    // streamer's budget is wall-clock time, so the frames kept would draw whatever had come by then. It streams
    // with no frame drawn (`Stage::stream_without_frame`: a frame, even a lost one, turns the springs, the
    // interface and the cascades' turns on) until nothing in reach is left to place and every cell's plants are in
    // the field. The streamer's counts are of the focus it last streamed, so once the steps have moved the camera
    // it streams once from where the camera is first, which often leaves it settled with no pass; a zone opened or
    // arrived in with no steps hasn't streamed yet, so even one standing where its load placed everything takes one. A frame's `follow_content` sets an encounter's hold,
    // which neither the steps nor these passes run, so mid-encounter the zone settles at the camera's focus unheld,
    // as the frame after a hold let go would; only a hold set by a trip's lost frames stands.
    if first > 0 {
        stage.scene.place_zone(&mut stage.content);
    }
    let settling = settle_zone(stage)?;
    if settling > 0 {
        tracing::info!(target: LOG_TARGET, passes = settling, "the zone's streaming settled before the capture");
    }
    // A capture that streams settles on the streamer's plan for the frame drawn before (M5 M5): one frame
    // here for the views' estimate, prepared and recorded but lost, never run. The renderer takes back what
    // it took from the frames to come (temporal AA's jitter, its fade dither, its history), so the frames
    // that follow run the phases a whole capture's do, from the same fresh history, at the plan.
    if stage.capture_textures == CaptureTextures::Settled {
        Capturing { stage, view: &view }.lose_frame()?;
    }
    // Frames before the captured one, `step` ticks apart, ending at `ticks`; with the overlay
    // shown, at least its warm-up, redrawing the same scene state at the end. With no ticks, this is
    // `sapphire_stage::lookdev::capture`'s loop, which the look pane draws by: `tests/look_dev.rs` holds them
    // to agree, so a change to one is a change to the other.
    let earlier = (frames.count - 1).max(if stage.overlay_visible() { OVERLAY_WARMUP_FRAMES } else { 0 });
    if earlier > 0 {
        let draw_every = draw_every.map(NonZeroU32::get);
        for frame in 0..earlier {
            stage.lose_frames = draw_every.is_some_and(|every| frame % every != 0);
            drawn += u32::from(!stage.lose_frames);
            let written = match stage.lose_frames {
                true => [None, None],
                false => [
                    every_frame.as_deref().map(|dir| sequence_frame(dir, frame, earlier)),
                    sequence.and_then(|sequence| sequence.kept(earlier - frame)),
                ],
            };
            kept += u32::from(written[1].is_some());
            let attempts = trace.map(|trace| trace.rule(&mut stage.scene));
            let drawn = match written.iter().any(Option::is_some) {
                true => render(stage, width, height).and_then(|pixels| {
                    pending.stage(written, width, height, &pixels)?;
                    Ok(false)
                }),
                false => stage.render_capture_warmup(&view, history_only),
            };
            stage.lose_frames = false;
            history_only_frames += u32::from(drawn?);
            if let Some((trace, attempts)) = trace.zip(attempts) {
                trace.report(stage, frame, attempts);
            }
            stage.scene.end_frame();
            stage.gpu.device().poll(wgpu::PollType::wait_indefinitely()).map_err(AppInitError::msg)?;
            // The frames still to come, the captured one included, each this many ticks later.
            if earlier - frame < frames.count {
                for _ in 0..frames.step {
                    step(&mut Capturing { stage, view: &view }, through)?;
                }
                // A sequence's next frame draws what its tick reaches, whatever the machine's reads took; a trip
                // is the one load a settle can't wait for, since its wipe goes by frames.
                if sequence.is_some() {
                    if !through && stage.show.fight.show.trip_phase().is_some() {
                        return Err(AppInitError::msg(
                            "--capture-every met a zone trip, whose frames follow how long its load takes: add \
                             --capture-through-trips",
                        ));
                    }
                    settled_between += settle_zone(stage)?;
                }
            }
        }
    }
    // Every step has run: a world that isn't the recorded one doesn't become a picture.
    stage.show.fight.check().map_err(AppInitError::msg)?;
    let attempts = trace.map(|trace| trace.rule(&mut stage.scene));
    let pixels = render(stage, width, height)?;
    if let Some((trace, attempts)) = trace.zip(attempts) {
        trace.report(stage, earlier, attempts);
        if trace == LightningTrace::Hold && stage.scene.lightning_stats().held == 0 {
            return Err(AppInitError::msg("the lightning capture held no strike"));
        }
    }
    let last = [
        every_frame.as_deref().map(|dir| sequence_frame(dir, earlier, earlier)),
        sequence.and_then(|sequence| sequence.kept(0)),
    ];
    pending.stage(last, width, height, &pixels)?;
    stage.show.fight.finish().map_err(AppInitError::msg)?;
    write_capture(&stage.gpu, path, (width, height), &pixels)?;
    pending.publish()?;
    if let Some(sequence) = &sequence {
        tracing::info!(
            target: LOG_TARGET,
            every = sequence.every,
            step = sequence.step,
            frames = kept + 1,
            settle_passes = settled_between,
            "the capture's sequence written beside it"
        );
    }
    // What the load built counts as prewarmed (`StageDesc::warm_load`): a first use here is what a frame built.
    let builds = stage.renderer.stats().pipelines;
    tracing::info!(
        target: LOG_TARGET,
        path = %path.display(),
        width,
        height,
        ticks,
        frames = frames.count,
        step = frames.step,
        drawn,
        history_only_frames,
        prewarmed = builds.prewarmed,
        first_use = builds.first_use_builds,
        "captured frame"
    );
    // The world's own effects (M6 N9), where a zone placed some or a system started one: what a golden of them shows.
    let world = stage.scene.world_effect_stats();
    if world.resident > 0 || world.vfx.effects > 0 {
        tracing::debug!(
            target: LOG_TARGET,
            resident = world.resident,
            missing = world.missing,
            playing = world.vfx.effects,
            particles = world.vfx.particles,
            spawned = world.total_spawned,
            "the world's own effects at the capture"
        );
    }
    // The zone's ambient life (M6 V9), where it lays motes or a kind is missing: what a golden of them shows.
    let life = stage.scene.ambient_life_stats();
    if life.kinds() > 0 || life.missing > 0 {
        tracing::debug!(
            target: LOG_TARGET,
            kinds = life.kinds(),
            motes = life.motes,
            fading = life.fading,
            left_out = life.left_out,
            waiting = life.waiting,
            missing = life.missing,
            "the zone's ambient life at the capture"
        );
    }
    // Falling leaves and petals (M6 G5), where trees shed near the eye: what a golden of them shows.
    let shed = stage.scene.shed_stats();
    if shed.chunks > 0 || shed.shed > 0 {
        tracing::debug!(
            target: LOG_TARGET,
            chunks = shed.chunks,
            leaves = shed.leaves,
            shed = shed.shed,
            bursts = shed.bursts,
            dropped = shed.dropped,
            "the leaves falling at the capture"
        );
    }
    // The weather's lightning (M6 W8b), where it struck: what a golden of a strike shows, and the strikes whose flash
    // the fight's flash limiter held (M6 Z3), which the arena's flashes test prints.
    let lightning = stage.scene.lightning_stats();
    if lightning.strikes > 0 {
        tracing::info!(
            target: LOG_TARGET,
            per_minute = lightning.per_minute,
            strikes = lightning.strikes,
            held = lightning.held,
            flash = lightning.flash,
            thunders = lightning.thunders,
            "the weather's lightning at the capture"
        );
    }
    Ok(())
}

/// Writes `pixels` and the adapter's note beside them, unless the GPU has reported an error: then there's
/// no picture, whatever the pixels look like, and a golden can't take one on trust.
fn write_capture(
    gpu: &GpuContext,
    path: &Path,
    (width, height): (u32, u32),
    pixels: &[u8],
) -> Result<(), AppInitError> {
    gpu_failure(gpu).map_err(AppInitError::msg)?;
    write_png(path, width, height, pixels)?;
    write_adapter_info(path, &gpu.caps().adapter)
}

/// Renders one frame of the scene and reads it back as tightly packed RGBA8 rows.
fn render(stage: &mut Stage, width: u32, height: u32) -> Result<Vec<u8>, AppInitError> {
    let target = stage.target(width, height, wgpu::TextureUsages::COPY_SRC);
    let readback = Readback::new(&stage.gpu, width, height);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    stage.render(&view, 1.0, |graph, target| readback.record(graph, target))?;
    readback.read(&stage.gpu).map_err(AppInitError::msg)
}

/// Whether a `width` by `height` frame can be read back, where a buffer holds at most `largest` bytes.
/// It has to be said before the frame is drawn: past `largest` wgpu only reports a validation error,
/// which says less about why.
pub(crate) fn readback_fits(width: u32, height: u32, largest: u64) -> Result<(), String> {
    let bytes = u128::from(Readback::padded_row_bytes(width)) * u128::from(height);
    if bytes > u128::from(largest) {
        return Err(format!(
            "a {width}x{height} frame takes {bytes} bytes to read back: this device's largest buffer is {largest}"
        ));
    }
    Ok(())
}

/// `<capture>.adapter.txt`: which GPU rendered the capture.
fn write_adapter_info(path: &Path, adapter: &wgpu::AdapterInfo) -> Result<(), AppInitError> {
    let info_path = path.with_extension("adapter.txt");
    let info = format!(
        "backend={}\nadapter={}\ndevice_type={:?}\ndriver={} {}\n",
        adapter.backend.to_str(),
        adapter.name,
        adapter.device_type,
        adapter.driver,
        adapter.driver_info,
    );
    std::fs::write(&info_path, info)
        .map_err(|error| AppInitError::msg(format!("{}: {error}", info_path.display())))
}

pub(crate) fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), AppInitError> {
    let file =
        File::create(path).map_err(|error| AppInitError::msg(format!("{}: {error}", path.display())))?;
    encode_png(BufWriter::new(file), width, height, rgba).map_err(AppInitError::msg)
}

/// Writes `rgba`, tightly packed 8-bit sRGB RGBA rows, as a PNG.
pub(crate) fn encode_png(
    out: impl std::io::Write,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), png::EncodingError> {
    let mut encoder = png::Encoder::new(out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()
}

/// `rgba` (tightly packed 8-bit sRGB rows) as a PNG of at most `max_bytes`, halved as many times
/// as that takes, and how many: live link's captures (`link.rs`), which must fit a frame.
#[cfg(any(test, feature = "dev"))]
pub(crate) fn compress(
    mut width: u32,
    mut height: u32,
    mut rgba: Vec<u8>,
    max_bytes: usize,
) -> Result<(u32, Vec<u8>), String> {
    let mut halved = 0;
    loop {
        let mut png = Vec::new();
        encode_png(&mut png, width, height, &rgba).map_err(|error| error.to_string())?;
        if png.len() <= max_bytes {
            return Ok((halved, png));
        }
        if width < 2 || height < 2 {
            return Err(format!("a {width}x{height} PNG takes {} bytes, more than {max_bytes}", png.len()));
        }
        (width, height, rgba) = halve(width, height, &rgba);
        halved += 1;
    }
}

/// `rgba` at half its size, each pixel the mean of the four it covers (of their encoded values:
/// an image to look at, not to measure); an odd last row or column is dropped.
#[cfg(any(test, feature = "dev"))]
fn halve(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let (half_width, half_height) = (width / 2, height / 2);
    let row = width as usize * 4;
    let mut half = Vec::with_capacity(half_width as usize * half_height as usize * 4);
    for y in 0..half_height as usize {
        for x in 0..half_width as usize {
            let at = 2 * y * row + 2 * x * 4;
            for channel in 0..4 {
                let sum: u32 = [at, at + 4, at + row, at + row + 4]
                    .into_iter()
                    .map(|index| u32::from(rgba[index + channel]))
                    .sum();
                half.push(((sum + 2) / 4) as u8);
            }
        }
    }
    (half_width, half_height, half)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device that holds its errors, as a stage's does.
    fn holding_gpu() -> GpuContext {
        use sapphire_rhi::{GpuContextDesc, GpuInstance, GpuInstanceDesc};
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let desc = GpuContextDesc { hold_errors: true, ..GpuContextDesc::default() };
        GpuContext::new(&instance, &desc, None).expect("device")
    }

    /// A frame whose pixels look fine isn't a picture once the GPU has reported an error, in a build of
    /// any kind. Needs a GPU. Run with `cargo test -p sapphire_sandbox --lib capture -- --ignored`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_capture_past_a_gpu_error_fails_with_its_text_and_writes_nothing() {
        let gpu = holding_gpu();
        let dir = std::env::temp_dir().join(format!("sapphire_gpu_error_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let (clean, failed) = (dir.join("clean.png"), dir.join("failed.png"));
        let pixels = [255_u8; 16];

        write_capture(&gpu, &clean, (2, 2), &pixels).expect("no error yet");
        assert!(clean.exists() && clean.with_extension("adapter.txt").exists());

        let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("too small"),
            size: 4,
            usage: wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue().write_buffer(&buffer, 0, &[0; 8]);
        let error = write_capture(&gpu, &failed, (2, 2), &pixels).expect_err("past an error");
        let held = gpu.first_error().expect("held");
        assert!(error.to_string().contains(held), "{error}");
        assert!(!failed.exists() && !failed.with_extension("adapter.txt").exists(), "no picture");
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    /// A lost device's frames did nothing, and the errors that follow from it aren't held. Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_capture_past_a_lost_device_fails() {
        let gpu = holding_gpu();
        assert_eq!(gpu_failure(&gpu), Ok(()));
        gpu.device().destroy();
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(gpu_failure(&gpu), Err("the GPU device was lost".to_owned()));
    }

    /// Where [`Replay`]'s trip has got.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Phase {
        Covering,
        Loading,
        Arriving,
        Uncovering,
    }

    /// A replay whose zone entry is due at tick `due`, whose trip's wipe covers in `cover` steps (the steps'
    /// time) and whose zone loads in `load` frames (nobody's), arriving on the frame after, as a trip goes.
    struct Replay {
        due: u32,
        cover: u32,
        load: u32,
        tick: u32,
        held: u32,
        frames: u32,
        phase: Option<Phase>,
        covered_for: u32,
        loaded_for: u32,
    }

    impl Replay {
        fn new(load: u32) -> Self {
            let (due, cover) = (120, 34);
            Self { due, cover, load, tick: 0, held: 0, frames: 0, phase: None, covered_for: 0, loaded_for: 0 }
        }
    }

    impl Steps for Replay {
        fn step_held(&mut self) -> bool {
            assert!(!self.trip_loading(), "a step while the trip loads");
            if self.tick == self.due && self.phase.is_none() {
                self.phase = Some(Phase::Covering);
            }
            match self.phase {
                Some(Phase::Covering | Phase::Loading | Phase::Arriving) => {
                    self.held += 1;
                    self.covered_for += 1;
                    true
                }
                None | Some(Phase::Uncovering) => {
                    self.tick += 1;
                    false
                }
            }
        }

        fn tripping(&self) -> bool {
            self.phase.is_some()
        }

        fn trip_loading(&self) -> bool {
            matches!(self.phase, Some(Phase::Loading | Phase::Arriving))
        }

        fn lose_frame(&mut self) -> Result<(), AppInitError> {
            self.frames += 1;
            self.phase = match self.phase {
                Some(Phase::Covering) if self.covered_for >= self.cover => Some(Phase::Loading),
                Some(Phase::Loading) if self.loaded_for >= self.load => Some(Phase::Arriving),
                Some(Phase::Loading) => {
                    self.loaded_for += 1;
                    Some(Phase::Loading)
                }
                Some(Phase::Arriving) => Some(Phase::Uncovering),
                phase => phase,
            };
            Ok(())
        }
    }

    /// A capture through a trip takes no step while the trip's load is owed, so the steps the trip holds, and the
    /// capture's first frame's tick, are the same however many frames the load takes; and nothing is owed when the
    /// capture's first frame comes. Before the M5 fix a step followed every frame, and a load that outlasted the
    /// wipe held a step for each frame it took.
    #[test]
    fn a_capture_through_a_trip_holds_the_same_steps_however_long_its_load_takes() {
        let first = 200;
        let captured: Vec<(u32, u32, bool)> = [0, 1, 7, 33, 34, 400]
            .into_iter()
            .map(|load| {
                let mut replay = Replay::new(load);
                for _ in 0..first {
                    step(&mut replay, true).expect("steps");
                }
                assert_eq!(replay.phase, Some(Phase::Uncovering), "arrived, load {load}");
                assert!(replay.frames > load, "the load's frames were drawn: {}", replay.frames);
                (replay.tick, replay.held, replay.trip_loading())
            })
            .collect();
        assert!(captured.iter().all(|&shown| shown == (first, captured[0].1, false)), "{captured:?}");
        assert_eq!(captured[0].1, 34, "the wipe's steps alone");
    }

    /// Without `through`, a step a trip holds is a tick of the capture, and draws nothing.
    #[test]
    fn a_capture_by_steps_draws_nothing_through_a_trip() {
        let mut replay = Replay::new(7);
        for _ in 0..200 {
            step(&mut replay, false).expect("steps");
        }
        assert_eq!((replay.tick + replay.held, replay.frames), (200, 0));
    }

    #[test]
    fn a_frame_past_the_largest_buffer_is_refused_by_size() {
        const LARGEST: u64 = 256 << 20;
        assert_eq!(readback_fits(8192, 8192, LARGEST), Ok(()), "exactly the largest");
        let refused = readback_fits(8200, 8200, LARGEST).expect_err("past it");
        assert!(refused.contains("8200x8200") && refused.contains("268435456"), "{refused}");
        assert!(readback_fits(8193, 8187, LARGEST).is_err(), "its rows' padding counts");
        assert!(readback_fits(u32::MAX, u32::MAX, LARGEST).is_err(), "and no overflow on the way");
    }

    /// `--capture-every` (M6 W25): the frames kept are counted back from the last, which always is, evenly apart and
    /// named by their ticks beside the capture, whatever the ticks a frame takes, and none before the first that
    /// plays is.
    #[test]
    fn a_sequence_keeps_one_frame_in_n_back_from_its_last() {
        let kept = |count, ticks, (step, every), earlier: u32| -> Vec<PathBuf> {
            let every = NonZeroU32::new(every).expect("at least 1");
            let sequence = Sequence { path: Path::new("shots/walk.day.png"), every, step, ticks, count };
            (0..=earlier).rev().filter_map(|before| sequence.kept(before)).collect()
        };
        let named = |ticks: &[u32]| -> Vec<PathBuf> {
            ticks.iter().map(|tick| PathBuf::from(format!("shots/walk.day-{tick:05}.png"))).collect()
        };
        assert_eq!(kept(13, 90, (1, 6), 12), named(&[78, 84, 90]), "the first and the last");
        assert_eq!(kept(12, 90, (1, 6), 11), named(&[84, 90]), "the first that plays, 79, isn't a sixth one");
        assert_eq!(kept(600, 600, (1, 6), 599).len(), 100, "ten seconds, ten a second");
        assert_eq!(kept(300, 600, (2, 6), 299).len(), 100, "and at 30 frames a second");
        assert_eq!(kept(7, 90, (2, 6), 6), named(&[78, 84, 90]), "by tick, not by frame");
        assert_eq!(kept(4, 90, (1, 1), 3), named(&[87, 88, 89, 90]), "every frame");
        assert_eq!(kept(4, 90, (1, 2), 8), named(&[88, 90]), "none of the overlay's warm-up");
        let step = 1 << 29;
        assert_eq!(kept(2, step, (step, step), OVERLAY_WARMUP_FRAMES), named(&[0, step]));
    }

    #[test]
    fn a_sequence_sorts_by_name_across_six_digits() {
        let dir = Path::new("shots");
        let path = dir.join("walk.day.png");
        let sequence =
            Sequence { path: &path, ticks: 100_001, every: NonZeroU32::new(2).unwrap(), step: 1, count: 3 };
        assert_eq!(sequence.kept(2), Some(dir.join("walk.day-099999.png")));
        assert!(sequence.kept(2) < sequence.kept(0));
        assert_eq!(sequence_frame(dir, 99_999, 100_000), dir.join("frame-099999.png"));
        assert!(sequence_frame(dir, 99_999, 100_000) < sequence_frame(dir, 100_000, 100_000));
        assert_eq!(sequence_frame(dir, 1, 59), dir.join("frame-00001.png"));
    }

    #[test]
    fn only_an_accepted_sequence_replaces_its_frames() {
        let root = std::env::temp_dir().join(format!("sapphire-pending-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let old = root.join("walk-00001.png");
        let new = root.join("frame-00000.png");
        std::fs::write(&old, "original").unwrap();
        let stage = || {
            let mut frames = PendingFrames::default();
            frames.stage([Some(old.clone()), Some(new.clone())], 1, 1, &[0; 4]).unwrap();
            frames
        };
        drop(stage());
        assert_eq!(std::fs::read(&old).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        stage().publish().unwrap();
        assert_eq!(std::fs::read(&old).unwrap(), std::fs::read(&new).unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn flash_frames_never_mix_with_the_capture_or_a_previous_run() {
        let root = std::env::temp_dir().join(format!("sapphire-flash-sequence-{}", std::process::id()));
        let dir = root.join("frames");
        let capture = root.join("last.png");
        prepare_flash_sequence(&dir, &capture).unwrap();
        assert!(prepare_flash_sequence(&dir, &dir.join("../frames/last.png")).is_err());
        std::fs::write(dir.join("readme.txt"), "notes").unwrap();
        prepare_flash_sequence(&dir, &capture).unwrap();
        for index in 0..60 {
            std::fs::write(sequence_frame(&dir, index, 59), [index as u8]).unwrap();
            assert!(prepare_flash_sequence(&dir, &capture).is_err());
        }
        for index in 0..60 {
            assert_eq!(std::fs::read(sequence_frame(&dir, index, 59)).unwrap(), [index as u8]);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A folder that holds frames of this name that a sequence wouldn't write over stops it, naming the first (M6
    /// W25): an earlier run's of other ticks. Its own frames, other names and other files are no reason to.
    #[test]
    fn another_runs_frames_are_found_and_left() {
        let dir = std::env::temp_dir().join(format!("sapphire-sequence-{}", std::process::id()));
        let path = dir.join("walk.png");
        let every = NonZeroU32::new(6).expect("six");
        let sequence = Sequence { path: &path, every, step: 1, ticks: 90, count: 13 };
        assert_eq!(sequence.anothers_frame().expect("no folder"), None);
        std::fs::create_dir_all(&dir).expect("a folder");
        let put = |name: &str| std::fs::write(dir.join(name), name).expect("a file");
        let fine = ["walk.png", "walk-00078.png", "walk-00090.png", "walk-0001.png", "walk-00001.txt"];
        fine.into_iter().chain(["walk-day-00001.png", "walks-00001.png", "walk-0000a.png"]).for_each(put);
        assert_eq!(sequence.anothers_frame().expect("a folder"), None);
        ["walk-00085.png", "walk-00080.png", "walk-100000.png"].into_iter().for_each(put);
        assert_eq!(sequence.anothers_frame().expect("a folder"), Some(dir.join("walk-00080.png")));
        assert_eq!(std::fs::read(dir.join("walk-00080.png")).expect("still there"), b"walk-00080.png");
        std::fs::remove_dir_all(&dir).expect("the test's own folder");
    }

    #[test]
    fn lightning_capture_records_a_real_refusal_and_a_single_deck_swell() {
        use sapphire_world::weather::lightning::{HELD_FLASH, Strike};
        assert_eq!(LightningTrace::requested(None).unwrap(), None);
        assert!(LightningTrace::requested(Some("deny".as_ref())).is_err());
        for (name, held) in [("hold", true), ("allow", false)] {
            let trace = LightningTrace::requested(Some(name.as_ref())).unwrap().unwrap();
            let mut scene = sapphire_stage::scene::Scene::with_character(
                sapphire_render::MeshHandle::from_raw(0),
                [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]],
                false,
            );
            let storm = scene.weather_system().document().state("storm").unwrap();
            scene
                .set_weather_state(Some(sapphire_world::tod::weather::WeatherBlend::settled(storm)))
                .unwrap();
            scene.camera_mut().look_from(0.0, (-60.0_f32).to_radians());
            scene.strike(Strike { at: 5.0, bearing: 0.0, distance: 600.0 });
            let mut attempts = 0;
            let mut deck = [0.0; 600];
            let mut peak = 0.0_f32;
            for weight in &mut deck {
                scene.step();
                attempts += trace.rule(&mut scene);
                *weight = scene.frame_packet(1.0, Some((640, 360)), &mut ()).storm.flash;
                peak = peak.max(scene.lightning().flash());
                scene.end_frame();
            }
            assert_eq!(attempts, 1);
            assert_eq!(scene.lightning_stats().held, u64::from(held));
            assert_eq!(peak <= HELD_FLASH, held);
            assert!(deck[304] > 0.0);
            assert_eq!(deck[304] >= deck[307], held);
        }
    }

    #[test]
    fn history_only_switch_is_explicit_and_rejects_mistakes() {
        use std::ffi::OsStr;
        assert!(history_only_requested(None).unwrap());
        assert!(history_only_requested(Some(OsStr::new("on"))).unwrap());
        assert!(!history_only_requested(Some(OsStr::new("off"))).unwrap());
        for value in ["", "ON", "false", "1"] {
            assert!(history_only_requested(Some(OsStr::new(value))).is_err());
        }
    }

    #[test]
    fn halving_averages_each_block_and_drops_an_odd_edge() {
        // 3x2: the third column is dropped.
        let rgba = [
            [0, 0, 0, 255],
            [4, 8, 12, 255],
            [99, 99, 99, 99],
            [8, 16, 24, 255],
            [12, 24, 36, 255],
            [99, 99, 99, 99],
        ]
        .concat();
        assert_eq!(halve(3, 2, &rgba), (1, 1, vec![6, 12, 18, 255]));
    }

    #[test]
    fn captures_too_large_are_halved_until_they_fit() {
        // Noise barely compresses: 512x512 of it takes more than its 1 MiB of pixels as a PNG.
        let mut state = 0x2545_f491_u32;
        let noise: Vec<u8> = (0..512 * 512 * 4)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        let (halved, png) = compress(512, 512, noise, 1 << 19).expect("compressed");
        assert_eq!(halved, 1, "256x256 of noise fits half a megabyte");
        assert!(png.len() <= 1 << 19);
        let mut decoder = png::Decoder::new(std::io::Cursor::new(png)).read_info().expect("a PNG");
        let mut pixels = vec![0; decoder.output_buffer_size().expect("a size")];
        let info = decoder.next_frame(&mut pixels).expect("its pixels");
        assert_eq!((info.width, info.height), (256, 256));

        let (halved, _) = compress(4, 4, vec![128; 64], 1 << 19).expect("compressed");
        assert_eq!(halved, 0, "frames that fit are sent whole");
        assert!(compress(1, 1, vec![1; 4], 8).is_err(), "nothing smaller than a pixel");
    }
}
