//! A game drawn with no window (M3 G1): what the game's `--capture` and the sandbox's `--game` draw. The show
//! stands on a headless GPU, the title chooses what it's told to, and each tick is a frame: stepped, its view
//! driven and drawn, as the window's loop would, small until [`GameCapture::draw_from`]. The last frame is read
//! back. With [`GameCapture::boot`] it boots as the game's window does first (`crate::boot`), its boot screen
//! drawn at the tier's pace until the title's warm, and logs what that took.

use std::sync::Arc;
use std::time::Duration;

use game_combat::combat::CombatOption;
use game_combat::fight::{StandPlan, fight_stage};
use game_ui::hud::OffscreenDisplay;
use sapphire_platform::{
    AppInitError, Event, Host, KeyEvent, Keycode, Modifiers, Scancode, Timestamp, WindowId,
};
use sapphire_render::quality::QualitySettings;
use sapphire_render::{CascadeCache, LocalAir};
use sapphire_rhi::wgpu;
use sapphire_stage::{Content, Readback, Stage, StageDesc, headless_gpu};
use sapphire_time::{Stopwatch, TICK_HZ};

use crate::LOG_TARGET;
use crate::boot::{Boot, BootReport, BootUpdate};
use crate::flow::{FlowCommand, FlowState};
use crate::show::GameShow;

/// The capture's target, sRGB like a window's swapchain.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// How many times smaller each side of the frames before [`GameCapture::draw_from`] is.
const SMALL: u32 = 10;

/// How many ticks before [`GameCapture::at_tick`] its frames are drawn whole, for what the renderer carries
/// from frame to frame.
pub const AT_TICK_LEAD: u64 = 30;

/// What a capture draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameCapture {
    /// What the title's chosen at once, as its row would: a new game or a continue. `None` stays on it.
    pub choose: Option<FlowCommand>,
    /// The frame's size in pixels.
    pub size: (u32, u32),
    /// Frames drawn, a tick each: with [`at_tick`](Self::at_tick), the most it may take.
    pub ticks: u32,
    /// Draws until the run stands at this tick, its frame the last, rather than for [`ticks`](Self::ticks)
    /// frames: a moment of a replayed run, which a cutscene holding the run's steps may put more frames than ticks before
    /// (M4 F2, a playtest's mark). Frames more than [`AT_TICK_LEAD`] ticks before it are drawn small, as those
    /// before [`draw_from`](Self::draw_from) are. An error if the run doesn't get there in `ticks` frames.
    pub at_tick: Option<u64>,
    /// The player's quality settings: the defaults, so the device's tier, for the game's own; a golden pins
    /// its tier, since a device chooses its own (CI's Metal runner a lower one than a Mac's).
    pub quality: QualitySettings,
    /// Whether the keyboard holds the stick forward from the first frame until a timeline plays: a continue
    /// facing a gate walks through it into its cutscene, as a player would (M3 Q4's subtitles).
    pub forward: bool,
    /// The first frame drawn at [`size`](Self::size); 0 or 1 draws them all so. A frame before it is drawn
    /// whole, but into a target a tenth as wide and high, so a golden on a software rasterizer, which pays by
    /// the pixel, pays for few. Skipping those frames (`Stage::skip_frame`) wouldn't keep the picture: what
    /// the renderer carries from one drawn frame to the next would then have run fewer times, the ambient
    /// relight's quarters and the sky cube's faces a frame, the shadows, and the jitter's and the proximity
    /// fade's turns. Drawn small, all of that runs every frame as it would, and the size changing drops only
    /// TAA's history, as a camera cut does. So a capture draws full size from its last cut or a few frames
    /// before, and its last frame is byte for byte the one drawing them all would give.
    pub draw_from: u32,
    /// Whether it boots as the game's window does (M4 H2), its boot screen's frames paced at the tier's rate
    /// while the pipelines build off them, and says how it went ([`BootReport`]); else it stands the game at
    /// once and prewarms, as a golden needs nothing more.
    pub boot: bool,
    /// The screen the frames stand for: a phone's pixels per point and touch controls, or a desktop's
    /// (M4 S5's store screenshots). The default draws as captures always have.
    pub display: OffscreenDisplay,
    /// How the shadow cascades are kept, if not as the tier says (M5 D8): a golden from before kept cascades
    /// pins drawing in turns, as the sandbox's `--shadow-cache` does for its own scenes. Only a capture that
    /// stands the game at once takes it: one that boots ([`boot`](Self::boot)) refuses it.
    pub shadow_cache: Option<CascadeCache>,
    /// Where foliage takes the wind field's local air, if not as the tier says (M6 Y1): a golden from before
    /// the field pins it off, as the sandbox's `--local-air` does for its own scenes. As with
    /// [`shadow_cache`](Self::shadow_cache), a capture that boots refuses it.
    pub local_air: Option<LocalAir>,
    /// Whether hair and cloth lean into the wind field's air, if not as they do (M6 Y3): a golden from before
    /// the springs' wind pins it off, as the sandbox's `--spring-wind` does for its own scenes. As with
    /// [`shadow_cache`](Self::shadow_cache), a capture that boots refuses it.
    pub spring_wind: Option<bool>,
    /// Whether photo mode opens over the fight [`PHOTO_LEAD`] frames before the last, as the pause's row opens
    /// it (M6 W18). With [`at_tick`](Self::at_tick) those extra frames run paused at the marked tick.
    /// A capture saves no picture itself. A caller can take one via [`capture_with`].
    pub photo: bool,
}

/// How many frames before a capture's last photo mode opens ([`GameCapture::photo`]): past its screen's way in.
pub const PHOTO_LEAD: u32 = 20;

/// A capture's last frame.
#[derive(Clone, Debug)]
pub struct Captured {
    /// Tightly packed RGBA8 rows.
    pub pixels: Vec<u8>,
    /// The GPU that drew it, for a golden to compare against its own backend's.
    pub adapter: wgpu::AdapterInfo,
    /// Cumulative pipeline builds on first use through the captured frame.
    pub first_use: u32,
    /// What its boot took, if it booted.
    pub boot: Option<BootReport>,
}

/// Stands `show` with `first`, its first run, on `host`'s content, draws [`GameCapture::ticks`] frames and returns
/// the last one, unless the GPU reported an error. The run's file, if it keeps one, is written and the save's
/// writes waited for. A boot ([`GameCapture::boot`]) runs `update` first, if given (M4 P4).
pub fn capture(
    host: &Host,
    show: GameShow,
    first: &CombatOption,
    capture: &GameCapture,
    update: Option<BootUpdate>,
) -> Result<Captured, AppInitError> {
    capture_with(host, show, first, capture, update, |_| {})
}

/// [`capture`], with `after` called on the stage after each frame's drawn, and once more after the show's
/// finished, with its run ended: what a playtest's session hears of a capture (M4 F1).
pub fn capture_with(
    host: &Host,
    show: GameShow,
    first: &CombatOption,
    capture: &GameCapture,
    update: Option<BootUpdate>,
    mut after: impl FnMut(&mut Stage<GameShow>),
) -> Result<Captured, AppInitError> {
    capture_timed(host, show, first, capture, update, |stage, _| after(stage))
}

/// [`capture_with`], giving the time spent on each frame through its draw. The final notification
/// after the show ends has no duration, so collecting ended runs never counts as a frame.
pub fn capture_timed(
    host: &Host,
    mut show: GameShow,
    first: &CombatOption,
    capture: &GameCapture,
    update: Option<BootUpdate>,
    mut after: impl FnMut(&mut Stage<GameShow>, Option<Duration>),
) -> Result<Captured, AppInitError> {
    show.stand_for(capture.display);
    let gpu = headless_gpu()?;
    // Before anything draws at the size: a boot at one the device can't draw blames each quality tier in turn.
    let (width, height) = capture.size;
    let readback = Readback::try_new(&gpu, width, height).map_err(AppInitError::msg)?;
    let (mut stage, boot) = if capture.boot {
        if capture.shadow_cache.is_some() || capture.local_air.is_some() || capture.spring_wind.is_some() {
            return Err(AppInitError::msg(
                "a capture that boots takes the tier's shadow cascades, local air and springs' wind as they are",
            ));
        }
        let mut boot = Boot::start(host, Arc::new(gpu), FORMAT, capture.quality, show, first)?;
        if let Some(update) = update {
            boot = boot.with_update(update);
        }
        let (mut stage, report) = boot.run_offscreen(capture.size, true)?;
        stage.show.set_room_short(report.room_short);
        (stage, Some(report))
    } else {
        let mut desc = fight_stage(StageDesc::new(host, &gpu, FORMAT, capture.quality));
        if let (Some(cache), Some(shadows)) = (capture.shadow_cache, desc.settings.shadows.as_mut()) {
            shadows.cache = cache;
        }
        if let Some(local_air) = capture.local_air {
            desc.settings.foliage.local_air = local_air;
        }
        let mut content = Content::new(host, desc.character, desc.sky)?;
        let combat = show.shown.fight.prepare_stock_combat(first, &mut content)?;
        desc.first_zone =
            Some(StandPlan::of_combat(&combat).map_err(AppInitError::msg)?.zone_stem().to_owned());
        let mut stage = Stage::new_with_content(gpu, desc, content)?.with_show(show);
        let Stage { show, scene, content, renderer, gpu, quality, .. } = &mut stage;
        if let Some(wind) = capture.spring_wind {
            scene.set_spring_wind(wind);
        }
        show.stand(combat, scene, content, renderer, gpu, quality.active().id)?;
        (Box::new(stage), None)
    };
    // A capture sees every texture whole, as its load left it before textures streamed (M5 M4).
    stage.capture_textures = sapphire_stage::CaptureTextures::Whole;
    // In the look its save keeps (M6 W19), as a game standing does.
    crate::wardrobe::wear_saved_look(&mut stage);
    if let Some(command) = capture.choose {
        // A booted game's play waits on its title for what its fades draw through (M4 C7), as a player's does.
        while stage.show.play_waits() {
            stage.skip_capture_frame(1.0);
            stage.check_gpu()?;
            if stage.show.play_waits() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        stage.show.choose_unattended(command)?;
    }

    let target = stage.target(width, height, wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let small = stage.target(
        width.div_ceil(SMALL).max(1),
        height.div_ceil(SMALL).max(1),
        wgpu::TextureUsages::empty(),
    );
    let small = small.create_view(&wgpu::TextureViewDescriptor::default());
    let frame = Duration::from_secs(1) / TICK_HZ;
    let mut now = Duration::ZERO;
    // Whether it still walks, until a timeline plays, and whether forward's pressed yet.
    let (mut forward, mut held) = (capture.forward, false);
    let reached = |stage: &Stage<GameShow>| {
        capture.at_tick.is_some_and(|tick| run_tick(stage).is_some_and(|now| now >= tick))
    };
    // Fixed-length captures step their last frame at readback. A marked run may take every
    // allowed step to reach its tick, then holds there for the photo screen's entrance.
    let ticks = u64::from(capture.ticks);
    let mut paused_frames = 0;
    for frame_at in 1_u64.. {
        if let Some((tick, end)) = capture.at_tick.zip(replay_end(&stage))
            && tick > end
        {
            return Err(AppInitError::msg(format!("tick {tick} is past the run's end, tick {end}")));
        }
        let at_mark = reached(&stage);
        let open_photo = if at_mark {
            if !capture.photo || paused_frames == PHOTO_LEAD {
                break;
            }
            paused_frames += 1;
            paused_frames == 1
        } else if capture.at_tick.is_some() {
            if frame_at > ticks {
                break;
            }
            false
        } else {
            if frame_at >= ticks {
                break;
            }
            capture.photo && ticks - frame_at == u64::from(PHOTO_LEAD)
        };
        let timer = Stopwatch::start();
        now += frame;
        let at = Timestamp::from_nanos(now.as_nanos() as u64);
        stage.show.update_menus(at);
        let playing = stage.show.game().is_some_and(|game| game.flow().state() == FlowState::Playing);
        if forward && !held && playing {
            // Once the title's gone, so its rows don't take the press.
            stage.show.handle_event(&forward_key(now, true));
            held = true;
        }
        if open_photo {
            stage.show.open_photo_mode();
        }
        // What a window's `read_input` does after the menus and the press: the HUD follows the fight.
        stage.show.follow_input(at);
        if forward && held && stage.show.shown.fight.show.timeline_player().is_some() {
            stage.show.handle_event(&forward_key(now, false));
            forward = false;
            // Where a golden pins its frame from: the timeline's first.
            tracing::info!(target: LOG_TARGET, frame = frame_at, "walked into a timeline");
        }
        // A pause steps nothing, as a window's frame advances no steps in one: photo mode's is (M6 W18).
        if !at_mark && !stage.show.controls.is_paused() {
            stage.step();
        }
        stage.show.drive_view(frame);
        let whole = match capture.at_tick {
            Some(tick) => run_tick(&stage).is_some_and(|now| now.saturating_add(AT_TICK_LEAD) >= tick),
            None => frame_at >= u64::from(capture.draw_from),
        };
        let into = if whole { &view } else { &small };
        crate::photo::follow_photo(&mut stage, 1.0, None);
        stage.render_capture_frame(into, 1.0, None)?;
        stage.show.check_restart()?;
        stage.show.say_first_uses(&stage.renderer);
        after(&mut stage, Some(timer.elapsed()));
    }
    let timer = Stopwatch::start();
    match capture.at_tick {
        // The frame that tick drew is the one to read back.
        Some(tick) => {
            if !reached(&stage) {
                return Err(AppInitError::msg(format!(
                    "the run stood at tick {} after {} frames, short of tick {tick}: held there",
                    run_tick(&stage).unwrap_or_default(),
                    capture.ticks
                )));
            }
        }
        None => {
            now += frame;
            let at = Timestamp::from_nanos(now.as_nanos() as u64);
            stage.show.update_menus(at);
            stage.show.follow_input(at);
            if capture.ticks > 0 && !stage.show.controls.is_paused() {
                stage.step();
                stage.show.drive_view(frame);
            }
        }
    }
    crate::photo::follow_photo(&mut stage, 1.0, None);
    if capture.photo && !(stage.show.shows_photo_mode() && stage.show.controls.is_paused()) {
        let state = stage.show.game().map(|game| game.flow().state());
        return Err(AppInitError::msg(format!(
            "photo mode unavailable at frame {} (state {state:?}). It needs an open fight {PHOTO_LEAD} frames before capture",
            capture.ticks
        )));
    }
    stage.render_capture_frame(&view, 1.0, Some(&readback))?;
    let drawn_in = timer.elapsed();
    stage.check_gpu()?;
    stage.show.check_restart()?;
    stage.show.say_first_uses(&stage.renderer);
    let pixels = readback.read(&stage.gpu).map_err(AppInitError::msg)?;
    if let Some(boot) = &boot {
        let pipelines = stage.renderer.stats().pipelines;
        tracing::info!(
            target: LOG_TARGET,
            ticks = capture.ticks,
            frame_thread = pipelines.frame_thread_builds - boot.pipelines.frame_thread_builds,
            frame_waits = pipelines.frame_waits - boot.pipelines.frame_waits,
            "the title and the game's frames after the boot"
        );
    }
    after(&mut stage, Some(drawn_in));
    // The tick the picture shows, before the finish puts the run away.
    let drawn = run_tick(&stage);
    stage.show.finish().map_err(AppInitError::msg)?;
    after(&mut stage, None);
    tracing::info!(target: LOG_TARGET, ticks = capture.ticks, run_tick = ?drawn, "a game drawn with no window");
    let first_use = stage.renderer.stats().pipelines.first_use_builds;
    Ok(Captured { pixels, adapter: stage.gpu.caps().adapter.clone(), first_use, boot })
}

/// The standing run's tick, if one stands.
fn run_tick(stage: &Stage<GameShow>) -> Option<u64> {
    Some(stage.show.shown.fight.combat.as_ref()?.simulation().tick())
}

/// The last tick of the file the standing run plays, if it plays one: past it the run's tick stays.
fn replay_end(stage: &Stage<GameShow>) -> Option<u64> {
    let combat = stage.show.shown.fight.combat.as_ref()?;
    Some(combat.simulation().tick() + combat.ticks_left()?)
}

/// The keyboard's forward, down or up, at `now`, as a window would send it.
fn forward_key(now: Duration, down: bool) -> Event {
    Event::Key(KeyEvent {
        timestamp: Timestamp::from_nanos(now.as_nanos() as u64),
        window: WindowId::from_raw(1),
        scancode: Scancode::W,
        keycode: Keycode(0),
        modifiers: Modifiers::default(),
        down,
        repeat: false,
    })
}
