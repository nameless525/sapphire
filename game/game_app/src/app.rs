//! The window: its surface, its clocks and the frame loop, first around the boot screen while the game builds
//! and stands under it (`game_flow::boot`, M4 H2), then around the stood game's stage.
//!
//! **The OS moving the app (spec §6.5, M4 S6)** is [`duties`]' table, in order: going down, a run someone's
//! playing pauses and what's on its way to disk gets there before the audio falls silent; coming back, the
//! pause's screen is what's drawn, and the player's tap on it is what goes on. A boot in the background draws
//! and uploads nothing, as no frame does there, and holds where it was; the warm-up pool goes on building, and
//! the boot screen is what comes back.
//!
//! **A lost device** takes the stage with it, or the boot. The show ends as a quit ends it, writing the run's
//! file and the save; the device, its surface and a boot are made again, and once that boot has stood the game
//! it goes back where the save has it, waiting at the pause if someone was playing. A boot whose device is lost
//! starts again on a new one, from where the last lost stage left the game, or from the title. A device lost
//! again before the next stage presents a frame counts toward [`Losses`]' limit; the audio, the settings and
//! the window go on through it. A boot lost as its renderer built boots again a tier lower, and none after
//! goes above it (M4 H9, `Boot::ceiling_after_loss`): on Vulkan that loss is how a driver refuses a pipeline.
//!
//! **Patches (M4 P4)** are the first boot's to fetch and install (`game_flow::update`): it checks the build's
//! host before anything else, and stands the game on what it installs. Every later boot, after a lost device,
//! stands on the release that's current then. The launch is confirmed, and earlier releases' files cleared,
//! once the stood game has presented a frame. One the player or the OS ends in order before that isn't held against its
//! release ([`GameApp::take_back_start`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use game_combat::cues::PadRumble;
use game_flow::boot::{Boot, BootUpdate, MakeShow};
use game_flow::kept::{Kept, PLAYER_SETTINGS};
use game_flow::show::{GameShow, Reload};
use game_flow::update::{Patches, Updated};
use game_ui::menus::PlayerSettings;
use sapphire_platform::raw_window_handle::HandleError;
use sapphire_platform::{
    App, AppControl, AppInitError, AppMetadata, DeviceClass, Event, GamepadEvent, Host, LifecycleEvent, Os,
    Platform, Size, SurfaceHandle, SystemInfo, Window, WindowDesc, WindowEvent, durable_replace,
};
use sapphire_render::quality::{QualitySettings, TierId};
use sapphire_rhi::{
    GpuContext, GpuContextDesc, PipelineCacheDesc, PresentPolicy, RenderSurface, SkipReason, SurfaceAcquire,
    SurfaceTarget,
};
use sapphire_save::SettingsFile;
use sapphire_stage::Stage;
use sapphire_stage::audio::{AudioPrepared, DeviceAudio, DeviceOpening, Heard, Volumes};
use sapphire_time::{FixedStepConfig, FixedStepDriver, RealClock};

use crate::options::Options;
use crate::tiers::{Pacing, TierFollower};
use crate::voice::VoiceFollow;
use crate::{LOG_TARGET, build_info};

/// Loop period while nothing can be presented (occluded, minimized, backgrounded).
const IDLE_FRAME: Duration = Duration::from_millis(33);
/// Longest real-time step presentation takes in one frame, so a hitch can't fling the camera.
const MAX_PRESENTATION_DT: Duration = Duration::from_millis(100);
/// How long a window with no surface, or a game with no device, waits before trying to make one again.
const RETRY: Duration = Duration::from_secs(1);

/// See this module.
pub struct GameApp {
    /// Before the window, whose native handle its surface holds. None from a lost device until a boot starts on
    /// the next.
    on_device: Option<OnDevice>,
    /// Where the game goes back to once a boot on the next device has stood it.
    reload: Option<Reload>,
    losses: Losses,
    /// The highest tier the next boot may build (M4 H9): below one a lost boot was building, or one a boot fell
    /// back from. None until either.
    ceiling: Option<TierId>,
    /// Made once the first boot has stood the game. Outlives a lost device: what it plays was read from the
    /// content, and nothing of it is on the GPU.
    audio: Option<DeviceAudio>,
    /// The show's sounds, decoding and the device opening for them on the warm-up pool from the frame the first
    /// boot stood the game (M4 H4, H8): no title frame waits on them.
    sounds: Option<DeviceOpening>,
    /// Whether the OS took the app's word that it plays sound, told in `init`, before the boot screen's first
    /// frame (M4 H8). `None` plays none.
    audio_prepared: Option<AudioPrepared>,
    /// Whether the first boot has stood the game, so the audio's on its way and the title's been passed or
    /// shown.
    heard: bool,
    /// The release the game stands on, and the means to look for the next. None where the options say a run
    /// patches nothing.
    patches: Option<Patches>,
    /// The bytes the player has to free for the update, if the disk had no room for it: the first boot's to find, and
    /// every show's to say, one on a new device after a lost one too.
    room_short: Option<u64>,
    /// Whether a stood game has presented a frame on its release, so the launch is confirmed.
    launched: bool,
    /// The voice language the player chose as the install has it (M6 U13b): fetched, added and deleted.
    voice: VoiceFollow,
    /// Latest settings, including changes made while the mixer was opening.
    chosen: PlayerSettings,
    settings: Kept<SettingsFile<PlayerSettings>>,
    /// Where photo mode's pictures go (M6 W18): `None` where the OS has nowhere, and photo mode takes none.
    pictures: Option<PathBuf>,
    /// The quality tier, the heat and the frame cap, frame by frame (M4 T3).
    tiers: TierFollower,
    /// Whether a pad may shake.
    rumble: bool,
    window: Window,
    /// A device whose player has more than a screen to touch.
    desktop: bool,
    options: Options,
    real: RealClock,
    driver: FixedStepDriver,
    suspended: bool,
    /// The previous iteration presented a regular frame.
    steady: bool,
    /// Whether the fight has the pointer.
    pointer_held: bool,
    /// When a missing surface or device is next tried for.
    retry_due: Duration,
    /// Frames presented, the boot screen's among them, for `--lose-device`.
    #[cfg(feature = "dev")]
    presented: u64,
    /// A playtest build's session (M4 F1): what's kept of this play.
    #[cfg(feature = "playtest")]
    playtest: Option<crate::playtest::Playtest>,
}

/// The game on one device: what a lost device takes.
struct OnDevice {
    /// Before the game: it's on the game's device, and holds the window's native handle.
    surface: Option<RenderSurface>,
    game: Game,
}

/// The game on its device: booting, then stood.
enum Game {
    /// The boot screen up, the rest building where no frame waits.
    Booting(Box<Boot>),
    Stood(StoodStage),
}

/// A stood game's stage, boxed, as the boot hands it over: it's too big to move through the app's frames.
type StoodStage = Box<Stage<GameShow>>;

impl App for GameApp {
    const METADATA: AppMetadata = AppMetadata {
        name: "Sapphire",
        organization: "Sapphire",
        identifier: build_info::BUNDLE_ID,
        version: env!("CARGO_PKG_VERSION"),
    };

    /// The window, the device and the boot screen with its one pipeline: everything else builds while it draws.
    fn init(platform: &mut Platform) -> Result<Self, AppInitError> {
        let options = Options::parse(platform.args()).map_err(AppInitError::msg)?.placed(platform);
        let info = *platform.system_info();
        tracing::info!(target: LOG_TARGET, build = build_info::BUILD_ID, ?info, ?options, "starting");
        let window = platform.create_window(&window_desc(Self::METADATA.name, &info))?;
        // The audio session (iOS) or cpal's context (Android) is set up on this thread, before any frame, and the
        // device is opened on the warm-up pool once the sounds are decoded (M4 H8).
        let audio_prepared = DeviceAudio::prepare(platform);
        let (settings, chosen) = Kept::load_settings(platform.user_dir(), PLAYER_SETTINGS, durable_replace);
        let tiers = TierFollower::new(&chosen, info.device_class);
        let pictures = sapphire_platform::pictures_dir(&Self::METADATA)
            .inspect_err(
                |error| tracing::warn!(target: LOG_TARGET, %error, "photo mode has nowhere to keep pictures"),
            )
            .ok();
        #[cfg(feature = "playtest")]
        let playtest = {
            let dir = options.save_dir.clone().unwrap_or_else(|| platform.user_dir().to_owned());
            crate::playtest::Playtest::begin(platform, &Self::METADATA, &dir, &chosen)
        };
        let rumble = chosen.rumble;
        let patches = options.patch_setup(platform).map(|setup| Patches::open(platform.host(), setup));
        let host = host_of(platform, patches.as_ref());
        let update = patches.as_ref().and_then(Patches::check).map(|update| BootUpdate {
            update,
            remake: options.make_show(platform.user_dir(), chosen.clone(), None),
        });
        let show = options.make_show(platform.user_dir(), chosen.clone(), None);
        let on_device = boot_on_device(platform, &host, &window, show, update, None).map_err(|failed| {
            suspect(patches.as_ref());
            failed.error
        })?;
        Ok(Self {
            on_device: Some(on_device),
            reload: None,
            losses: Losses::default(),
            ceiling: None,
            audio: None,
            sounds: None,
            voice: VoiceFollow::default(),
            audio_prepared,
            heard: false,
            patches,
            room_short: None,
            launched: false,
            chosen,
            settings,
            pictures,
            tiers,
            rumble,
            window,
            desktop: info.device_class == DeviceClass::Desktop,
            options,
            real: RealClock::new(),
            driver: FixedStepDriver::new(FixedStepConfig::default()),
            suspended: false,
            steady: false,
            pointer_held: false,
            retry_due: Duration::ZERO,
            #[cfg(feature = "dev")]
            presented: 0,
            #[cfg(feature = "playtest")]
            playtest,
        })
    }

    fn event(&mut self, platform: &mut Platform, event: &Event) -> AppControl {
        if (!self.suspended || heard_suspended(event))
            && let Some(show) = self.show_mut()
        {
            show.handle_event(event);
        }
        match event {
            Event::Quit { .. } => {
                self.take_back_start();
                return AppControl::Exit;
            }
            Event::Window { event, .. } => match *event {
                WindowEvent::CloseRequested => {
                    self.take_back_start();
                    return AppControl::Exit;
                }
                // SDL reports no 0×0 size on minimize; park the surface so nothing is acquired.
                WindowEvent::Minimized => self.resize(0, 0),
                WindowEvent::PixelSizeChanged { .. } | WindowEvent::Restored => {
                    let size = self.window.surface_size();
                    self.resize(size.width, size.height);
                }
                // Whoever's holding the pad isn't watching any more, and a desktop's fight waits for them.
                WindowEvent::FocusLost => {
                    self.stop_rumble(platform);
                    let desktop = self.desktop;
                    if let Some(show) = self.show_mut().filter(|show| desktop && show.is_played()) {
                        show.controls.set_paused(true);
                    }
                }
                _ => {}
            },
            Event::Lifecycle { event, .. } => self.lifecycle(*event, platform),
            _ => {}
        }
        AppControl::Continue
    }

    fn iterate(&mut self, platform: &mut Platform) -> AppControl {
        if self.suspended {
            self.settings.poll();
            std::thread::sleep(IDLE_FRAME);
            return AppControl::Continue;
        }
        let steady = std::mem::take(&mut self.steady);
        let measured = self.real.update();
        // Where vsyncs start frames, the frame's time is its interval in whole vsyncs, so steady frames run
        // whole fixed steps whatever the scheduler's jitter.
        let frame_time = platform.frame_delta().unwrap_or(measured);
        if let Some(OnDevice { game: Game::Stood(stage), .. }) = &mut self.on_device
            && stage.show.read_input(&self.window, self.desktop, platform.now())
        {
            self.take_back_start();
            return AppControl::Exit;
        }
        if let Some(chosen) = self.show_mut().and_then(GameShow::take_changed_settings) {
            self.follow_settings(&chosen, platform);
        }
        self.settings.poll();
        self.follow_pointer();
        #[cfg(feature = "dev")]
        self.lose_device_when_asked();
        let Some(on_device) = self.on_device.as_mut().filter(|on_device| !on_device.gpu().is_lost()) else {
            if let Err(error) = self.recover(platform) {
                tracing::error!(target: LOG_TARGET, %error, "the game can't stand on a GPU device");
                suspect(self.patches.as_ref());
                return AppControl::Fail;
            }
            std::thread::sleep(IDLE_FRAME);
            return AppControl::Continue;
        };
        if on_device.surface.is_none() && self.real.elapsed() >= self.retry_due {
            self.retry_due = self.real.elapsed() + RETRY;
            on_device.surface = rebuild_surface(&self.window, on_device.gpu());
        }

        let OnDevice { surface, game } = on_device;
        let stage = match game {
            Game::Booting(boot) => {
                let dt = frame_time.min(MAX_PRESENTATION_DT).as_secs_f32();
                let rate = boot.frame_rate();
                let booted = boot_frame(surface, boot, dt).map(|(stage, presented)| {
                    #[cfg(feature = "dev")]
                    {
                        self.presented += u64::from(presented);
                    }
                    #[cfg(not(feature = "dev"))]
                    let _ = presented;
                    stage
                });
                // A renderer fallback may lower the tier while the boot screen is still up.
                if rate != boot.frame_rate() {
                    platform.set_frame_rate(boot.frame_rate());
                }
                match booted {
                    Ok(Some(mut stage)) => {
                        for event in platform.connected_gamepads() {
                            stage.show.handle_event(&event);
                        }
                        follow_release(self.patches.as_mut(), boot.report().updated.as_ref());
                        self.room_short = self.room_short.or(boot.report().room_short);
                        *game = Game::Stood(stage);
                    }
                    Ok(None) => {}
                    Err(error) if boot.gpu().is_lost() => {
                        // The next frame boots again on a new device.
                        tracing::warn!(target: LOG_TARGET, %error, "the device was lost booting");
                    }
                    Err(error) => {
                        tracing::error!(target: LOG_TARGET, %error, "the game didn't boot");
                        suspect(self.patches.as_ref());
                        return AppControl::Fail;
                    }
                }
                if matches!(game, Game::Stood(_))
                    && let Err(error) = self.stood()
                {
                    tracing::error!(target: LOG_TARGET, %error, "the game didn't boot");
                    suspect(self.patches.as_ref());
                    return AppControl::Fail;
                }
                profiling::finish_frame!();
                return AppControl::Continue;
            }
            Game::Stood(stage) => stage,
        };
        // What the wardrobe asked the character to wear (M6 W19), between frames.
        game_flow::wardrobe::follow_wardrobe(stage);

        let steps = stage.show.advance(&stage.scene, &mut self.driver, frame_time);
        for _ in 0..steps.count {
            stage.fixed_step();
        }

        // Presentation runs on the real clock, so the camera stays responsive in slow motion.
        let elapsed = frame_time.min(MAX_PRESENTATION_DT);
        let view_dt = stage.show.drive_view(elapsed);
        // Photo mode's camera, choices and picture (M6 W18), between frames, at the frame's own size.
        let size = surface.as_ref().and_then(RenderSurface::size);
        let pictures = self.pictures.as_deref().zip(size);
        game_flow::photo::follow_photo(stage, steps.alpha, pictures);
        let dt = elapsed.as_secs_f32();
        if let Some(opened) = self.sounds.as_mut().and_then(DeviceOpening::take) {
            self.sounds = None;
            match opened {
                Ok(audio) => {
                    let audio = heard_as(audio, &self.chosen);
                    self.voice.choose(&self.chosen.locale().voice, self.patches.as_ref(), Some(&audio));
                    self.audio = Some(audio);
                }
                Err(error) => {
                    tracing::error!(target: LOG_TARGET, %error, "the game's sounds didn't load");
                    suspect(self.patches.as_ref());
                    return AppControl::Fail;
                }
            }
        }
        if let Some(audio) = &mut self.audio {
            self.voice.follow(self.patches.as_mut(), audio, stage);
            // The zone on stage's ambience, loaded as it arrives: audio opens before the first zone does.
            if let Err(error) =
                audio.follow_zone(&stage.scene, &mut stage.content, &mut stage.renderer, &stage.gpu)
            {
                tracing::warn!(target: LOG_TARGET, %error, "a zone's ambience didn't load");
            }
            audio.update(dt, platform, stage.scene.sound(), stage.show.cue_sounds(&stage.scene));
        }
        // The voice's mouth, read where the mixer has the voice (M5 C6), and the lines it started, which the
        // captions last by (M6 U14): with no audio, every mouth's shut and every caption up for an unheard line.
        stage.show.hear(self.audio.as_ref().map_or(Heard::NOTHING, DeviceAudio::heard));
        let pad = stage.show.controls.input().active_gamepad().filter(|_| self.rumble);
        stage.show.shown.fight.show.end_cue_frame(
            &mut stage.scene,
            dt,
            view_dt,
            steps.alpha,
            &mut PadRumble { platform, pad },
        );

        // Between frames: the ladder's heat, a tier change while the show holds still, and the pace.
        let heat = platform.thermal();
        let tier = stage.quality.active().id;
        let pacing = self.tiers.frame(stage, heat);
        if let Some(pacing) = pacing {
            pace(platform, pacing);
        }
        let stable = steady && pacing.is_none() && tier == stage.quality.active().id;
        stage.hand_window_time(elapsed, if stable { frame_time } else { Duration::ZERO });
        let presented = match render(surface, stage, steps.alpha) {
            Ok(presented) => presented,
            Err(error) if stage.gpu.is_lost() => {
                // The next frame boots the game again on a new device.
                tracing::warn!(target: LOG_TARGET, %error, "the device was lost drawing the frame");
                false
            }
            Err(error) => {
                // The graph is built in code, so it would fail the same way every frame.
                tracing::error!(target: LOG_TARGET, %error, "the frame can't be drawn");
                return AppControl::Fail;
            }
        };
        if (self.options.choose.is_some() || self.options.script.is_some())
            && let Err(error) = stage.show.check_restart()
        {
            tracing::error!(target: LOG_TARGET, %error, "unattended run failed");
            return AppControl::Fail;
        }
        // A lost device's frame presents nothing it drew, and proves nothing.
        if presented && !stage.gpu.is_lost() {
            // Quality separately excludes frames without a world from its measurement history. The frame photo mode
            // takes a picture in is long for it, which a device that times no GPU passes would take for a load.
            let photo = stage.show.shows_photo_mode() && !stage.quality.times_gpu_passes();
            self.steady = !photo && stage.quality.pinned_render_scale().is_none();
            // Rendering works with this pipeline cache, so the next boot may trust it.
            stage.renderer.confirm_pipeline_cache(&stage.gpu);
            self.losses.presented();
            // And with this release, so what earlier ones left can go.
            if !self.launched {
                self.launched = true;
                if let Some(patches) = &mut self.patches {
                    patches.confirm_launch();
                }
            }
            #[cfg(feature = "dev")]
            {
                self.presented += 1;
            }
        } else {
            // Nothing blocked on vsync this frame, so pace the loop here instead of spinning a core.
            std::thread::sleep(IDLE_FRAME);
        }
        stage.scene.end_frame();
        if stage.content.take_failed_reads() {
            suspect(self.patches.as_ref());
        }
        #[cfg(feature = "playtest")]
        if let Some(playtest) = &mut self.playtest {
            playtest.frame(stage, frame_time, heat);
        }
        profiling::finish_frame!();
        AppControl::Continue
    }

    fn quit(&mut self, _platform: &mut Platform) {
        self.save_pipeline_cache();
        self.settings.finish_with(&self.chosen);
        // The run's file, if it keeps one, and the save's last write. A stage lost and not yet stood again
        // wrote both as it went, and a boot has neither yet.
        if let Some(show) = self.show_mut()
            && let Err(error) = show.finish()
        {
            tracing::error!(target: LOG_TARGET, %error, "the run didn't end well");
        }
        #[cfg(feature = "playtest")]
        if let Some(playtest) = self.playtest.take() {
            playtest.end(self.show_mut());
        }
        tracing::info!(target: LOG_TARGET, "quit");
    }
}

impl GameApp {
    /// The stood game's show: none while booting.
    fn show_mut(&mut self) -> Option<&mut GameShow> {
        match &mut self.on_device {
            Some(OnDevice { game: Game::Stood(stage), .. }) => Some(&mut *stage.show),
            _ => None,
        }
    }

    fn show(&self) -> Option<&GameShow> {
        match &self.on_device {
            Some(OnDevice { game: Game::Stood(stage), .. }) => Some(&stage.show),
            _ => None,
        }
    }

    /// The game a boot has just stood, in the window that booted it: sized to the window and named in its
    /// language, then, the first time, heard and on its title or past it as the arguments say; after a lost
    /// device, back where the save has it.
    fn stood(&mut self) -> Result<(), AppInitError> {
        let Some(OnDevice { game: Game::Stood(stage), .. }) = &mut self.on_device else {
            unreachable!("a boot has just stood the game");
        };
        let window_size = self.window.size();
        stage.show.controls.input_mut().set_window_size(window_size.width as f32, window_size.height as f32);
        name_window(&self.window, &stage.show);
        // The content stood every kind in its own look: the save may keep another (M6 W19).
        game_flow::wardrobe::wear_saved_look(stage);
        stage.show.set_room_short(self.room_short);
        // The boot paced its own frames: the game's first tells the platform again.
        self.tiers.stood();
        let Stage { show, content, renderer, gpu, .. } = &mut **stage;
        // The base language's pack mounts, and the chosen one's if the install holds it (M6 U13b): one it lacks,
        // deleted before, is fetched only once its row is pressed.
        let voice = show.settings().locale().voice;
        self.voice.stood(&voice, self.patches.as_ref());
        if self.audio.is_some() {
            // The mixer survived the lost stage, but a pending load belonged to that stage.
            self.voice.choose(&voice, self.patches.as_ref(), self.audio.as_ref());
        }
        content.set_voice_language(self.voice.mounted());
        if !self.heard {
            self.heard = true;
            self.sounds = match (show.shown.fight.show.cue_show(), self.audio_prepared) {
                // The zone on stage's ambience is `follow_zone`'s to load once the device is open (M6 U7), so a cue of
                // it that doesn't load costs only itself.
                (Some(cues), Some(prepared)) => {
                    Some(DeviceOpening::begin(&cues.sounds_to_load(), prepared, content, renderer, gpu)?)
                }
                _ => None,
            };
        }
        if let Some(reload) = self.reload.take() {
            show.reload_from(&reload);
            tracing::info!(target: LOG_TARGET, "the game stands on a new GPU device");
        } else if let Some(command) = self.options.choose {
            // Only the first show starts past its title: a reload goes back where the game was.
            show.choose_unattended(command)?;
        } else {
            let notice = show.offer_flash_notice();
            tracing::info!(target: LOG_TARGET, notice, "the title is up");
        }
        Ok(())
    }

    /// Gives a run someone's playing at a desktop the pointer or takes it back, as [`GameShow::holds_pointer`]
    /// says, once for each change.
    fn follow_pointer(&mut self) {
        let holds = self.show().is_some_and(GameShow::holds_pointer);
        let held = !self.suspended && self.desktop && holds && self.window.has_keyboard_focus();
        if let Some(show) = self.show_mut() {
            show.controls.input_mut().set_relative_mouse(held);
        }
        if held != self.pointer_held {
            self.pointer_held = held;
            self.window.set_relative_mouse(held);
        }
    }

    /// What the player has just chosen: heard now, the window named in its language, and kept for the next
    /// run. The language and size have reached the screens already.
    fn follow_settings(&mut self, chosen: &PlayerSettings, platform: &mut Platform) {
        if let Some(show) = self.show() {
            name_window(&self.window, show);
        }
        self.chosen.clone_from(chosen);
        let voice = chosen.locale().voice;
        self.voice.choose(&voice, self.patches.as_ref(), self.audio.as_ref());
        if let Some(audio) = &mut self.audio {
            audio.set_volumes(volumes_of(chosen));
            audio.set_mono(chosen.mono);
            audio.set_dynamic_range(chosen.dynamic_range.heard());
            audio.set_output_delay(audio_delay_of(chosen));
            speak_in(audio, &voice);
        }
        if self.rumble && !chosen.rumble {
            self.stop_rumble(platform);
        }
        self.rumble = chosen.rumble;
        if let Some(OnDevice { game: Game::Stood(stage), .. }) = &mut self.on_device {
            self.tiers.follow_settings(chosen, stage);
        }
        self.settings.keep(chosen);
        #[cfg(feature = "playtest")]
        if let Some(playtest) = &mut self.playtest {
            playtest.settings(chosen);
        }
    }

    fn stop_rumble(&mut self, platform: &mut Platform) {
        let Some(show) = self.show_mut() else { return };
        let pad = show.controls.input().active_gamepad();
        show.shown.fight.show.stop_rumble(&mut PadRumble { platform, pad });
    }

    fn resize(&mut self, width: u32, height: u32) {
        if let Some(surface) = self.on_device.as_mut().and_then(|on_device| on_device.surface.as_mut()) {
            surface.resize(width, height);
        }
    }

    /// Spec §6.5, as [`duties`] orders it. A boot has no show to pause or keep, and no audio yet unless a lost
    /// device's boot follows a stood game.
    fn lifecycle(&mut self, event: LifecycleEvent, platform: &mut Platform) {
        tracing::info!(target: LOG_TARGET, ?event, "lifecycle");
        for &duty in duties(event) {
            match duty {
                Duty::StopDrawing => {
                    self.suspended = true;
                    self.follow_pointer();
                }
                Duty::StopRumble => self.stop_rumble(platform),
                Duty::PauseAndKeep => {
                    if let Some(show) = self.show_mut() {
                        show.leave_foreground();
                    }
                    #[cfg(feature = "playtest")]
                    if let Some(playtest) = &mut self.playtest {
                        let show = match &mut self.on_device {
                            Some(OnDevice { game: Game::Stood(stage), .. }) => Some(&mut *stage.show),
                            _ => None,
                        };
                        if event == LifecycleEvent::WillEnterBackground {
                            playtest.left_foreground(show);
                        } else {
                            playtest.flush(show);
                        }
                    }
                }
                Duty::FlushSettings => self.settings.finish_with(&self.chosen),
                Duty::SuspendAudio | Duty::ResumeAudio => {
                    if let Some(audio) = &mut self.audio {
                        audio.set_background(duty == Duty::SuspendAudio, platform);
                    } else if duty == Duty::ResumeAudio && self.audio_prepared.is_some() {
                        // A call may have ended while the mixer was still opening.
                        platform.activate_audio();
                    }
                }
                Duty::DropSurface => {
                    if !Os::CURRENT.keeps_surface_in_background()
                        && let Some(on_device) = &mut self.on_device
                    {
                        on_device.surface = None;
                    }
                }
                Duty::SavePipelineCache => self.save_pipeline_cache(),
                Duty::TakeBackStart => self.take_back_start(),
                // `iterate` doesn't run while suspended on Android (or after a real iOS background), so the
                // next frame would otherwise see the whole pause as one frame.
                Duty::RestartClock => {
                    self.steady = false;
                    self.real.update();
                    if let Some(OnDevice { game: Game::Booting(boot), .. }) = &mut self.on_device {
                        boot.restart_clock();
                    }
                }
                Duty::Draw => self.suspended = false,
                Duty::TrimMemory => self.trim_memory(),
                Duty::RebuildSurface => {
                    if let Some(on_device) =
                        self.on_device.as_mut().filter(|on_device| on_device.surface.is_none())
                    {
                        self.retry_due = self.real.elapsed() + RETRY;
                        on_device.surface = rebuild_surface(&self.window, on_device.gpu());
                    }
                }
            }
        }
    }

    /// The launch ends in order: a start whose game hasn't shown a frame yet isn't held against its release
    /// (`Patches::take_back_start`), or a player who quits three boots would lose a good update. One that already
    /// failed still counts, and so does one that hangs with its window alive: a lost device, a boot that's stuck.
    fn take_back_start(&mut self) {
        let Some(on_device) = &self.on_device else { return };
        if self.losses.in_a_row > 0 || on_device.gpu().is_lost() {
            return;
        }
        if let Game::Booting(boot) = &on_device.game {
            if boot.is_stuck() {
                return;
            }
            follow_release(self.patches.as_mut(), boot.taken_on());
        }
        if let Some(patches) = &mut self.patches {
            patches.take_back_start();
        }
    }

    /// On a memory pressure warning from iOS or Android, the stood stage's content unloads what nothing holds
    /// or pins, through the path the sandbox takes too (`Content::memory_warning`, review PA-004, M6 X2), and
    /// logs what that freed. A boot trims nothing: what it loads, it's about to hold, and dropping it would
    /// read it again under the boot screen.
    fn trim_memory(&mut self) {
        if let Some(OnDevice { game: Game::Stood(stage), .. }) = &mut self.on_device {
            stage.content.memory_warning(Os::CURRENT);
        }
    }

    /// Boots the game again on a new device after the last was lost. The first call ends the lost stage's
    /// show, which writes the run's file and the save (a lost boot has neither); then each try, a second apart,
    /// makes a device and starts a boot on it, which takes the game back where the save has it once it's stood
    /// ([`Self::stood`]). A failed try leaves the app running with no device. An error when [`Losses`] says to
    /// stop, or if loading the game on a healthy replacement fails.
    fn recover(&mut self, platform: &mut Platform) -> Result<(), String> {
        if let Some(mut lost) = self.on_device.take() {
            match &mut lost.game {
                Game::Stood(stage) => {
                    tracing::warn!(target: LOG_TARGET, "the GPU device was lost; the game boots again on a new one");
                    self.ceiling = stage.quality.settings().ceiling;
                    self.reload = Some(stage.show.end_for_reload());
                    #[cfg(feature = "playtest")]
                    if let Some(playtest) = &mut self.playtest {
                        playtest.take_runs(&mut stage.show);
                    }
                }
                // Where an earlier loss left the game is still where the next boot takes it.
                Game::Booting(boot) => {
                    // Lost building its renderer, the next boot builds the tier below (M4 H9).
                    self.ceiling = boot.ceiling_after_loss();
                    // The release it installed is on disk, and no later boot looks for an update.
                    follow_release(self.patches.as_mut(), boot.report().updated.as_ref());
                    self.room_short = self.room_short.or(boot.report().room_short);
                    tracing::warn!(
                        target: LOG_TARGET,
                        step = boot.step().name(),
                        tier = boot.tier().name(),
                        ceiling = self.ceiling.map(TierId::name),
                        "the GPU device was lost booting; the game boots again on a new one"
                    );
                }
            }
            // Everything on the old device, the surface first, before a new surface is made for the window.
            drop(lost);
            self.losses.lost()?;
            self.retry_due = Duration::ZERO;
        }
        if self.real.elapsed() < self.retry_due {
            return Ok(());
        }
        self.retry_due = self.real.elapsed() + RETRY;
        let show = show_again(&self.options, platform.user_dir(), &self.chosen, self.reload.as_ref());
        let host = host_of(platform, self.patches.as_ref());
        match boot_on_device(platform, &host, &self.window, show, None, self.ceiling) {
            Ok(on_device) => {
                self.on_device = Some(on_device);
                tracing::info!(target: LOG_TARGET, "the game boots on a new GPU device");
            }
            Err(Failed { error, reason: Failure::Lost }) => {
                tracing::warn!(target: LOG_TARGET, %error, "the new GPU device was lost as the game booted");
                self.losses.lost()?;
            }
            Err(Failed { error, reason: Failure::Game }) => {
                return Err(format!("the game couldn't load on a replacement device: {error}"));
            }
            Err(Failed { error, reason: Failure::Device }) => {
                tracing::warn!(target: LOG_TARGET, %error, retry_in = ?RETRY, "the game didn't boot on a new GPU device");
            }
        }
        Ok(())
    }

    /// `--lose-device`: destroys the device once, after the frames it says.
    #[cfg(feature = "dev")]
    fn lose_device_when_asked(&mut self) {
        if self.options.lose_device.is_some_and(|after| self.presented >= after)
            && let Some(on_device) = &self.on_device
        {
            self.options.lose_device = None;
            tracing::warn!(target: LOG_TARGET, presented = self.presented, "losing the GPU device, as --lose-device asks");
            let gpu = on_device.gpu();
            gpu.device().destroy();
            // wgpu reports a destroyed device once its queue drains, during a poll: this frame's checks see it.
            let _ = gpu.device().poll(sapphire_rhi::wgpu::PollType::wait_indefinitely());
        }
    }

    fn save_pipeline_cache(&self) {
        let Some(on_device) = &self.on_device else { return };
        if let Err(error) = on_device.gpu().save_pipeline_cache() {
            tracing::warn!(target: LOG_TARGET, %error, "pipeline cache not saved");
        }
    }
}

impl OnDevice {
    fn gpu(&self) -> &GpuContext {
        match &self.game {
            Game::Booting(boot) => boot.gpu(),
            Game::Stood(stage) => &stage.gpu,
        }
    }
}

/// A boot frame: moved on, and its screen drawn and presented if the surface gave an image. Returns the stage
/// once it's stood and warm, and whether the frame was presented.
fn boot_frame(
    surface: &mut Option<RenderSurface>,
    boot: &mut Boot,
    dt: f32,
) -> Result<(Option<StoodStage>, bool), AppInitError> {
    // The image, if any, goes with this statement, before a lost surface is let go of.
    let (stage, presented, lost) = match surface.as_mut().map(RenderSurface::acquire) {
        Some(SurfaceAcquire::Frame(frame)) => {
            let stage = boot.frame(Some(frame.view()), dt)?;
            frame.present();
            (stage, true, false)
        }
        Some(SurfaceAcquire::Skip(reason)) => (boot.frame(None, dt)?, false, reason == SkipReason::Lost),
        None => (boot.frame(None, dt)?, false, false),
    };
    // `Lost` is sticky until the surface is rebuilt from a fresh native handle.
    if lost {
        *surface = None;
    }
    if !presented && stage.is_none() {
        // Nothing blocked on vsync this frame, so pace the loop here instead of spinning a core.
        std::thread::sleep(IDLE_FRAME);
    }
    Ok((stage, presented))
}

/// Draws and presents the stage's frame if the surface gave an image. Every frame is prepared, drawn or not, so
/// the renderer's persistent scene sees every packet's deltas. Returns whether one was presented.
fn render(
    surface: &mut Option<RenderSurface>,
    stage: &mut Stage<GameShow>,
    alpha: f32,
) -> Result<bool, AppInitError> {
    profiling::scope!("render");
    let skipped = match surface.as_mut().map(RenderSurface::acquire) {
        Some(SurfaceAcquire::Frame(frame)) => {
            stage.render(frame.view(), alpha, |_, _| {})?;
            frame.present();
            stage.show.say_first_uses(&stage.renderer);
            return Ok(true);
        }
        Some(SurfaceAcquire::Skip(reason)) => Some(reason),
        None => None,
    };
    stage.skip_frame(alpha);
    // `Lost` is sticky until the surface is rebuilt from a fresh native handle. `DeviceLost` is the next
    // frame's to boot the game again on.
    if skipped == Some(SkipReason::Lost) {
        *surface = None;
    }
    Ok(false)
}

/// What the app does as the OS moves it (spec §6.5), each in [`duties`]' order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Duty {
    /// Submit nothing more to the GPU: iOS ends an app that does in the background.
    StopDrawing,
    /// Whoever holds the pad isn't watching.
    StopRumble,
    /// A run someone's playing pauses, and its file and the save are written ([`GameShow::leave_foreground`]).
    PauseAndKeep,
    /// The settings' writes finish.
    FlushSettings,
    SuspendAudio,
    /// Where the OS takes the window behind it (Android): made again coming back.
    DropSurface,
    /// What the driver built this run, for the next boot.
    SavePipelineCache,
    /// The app ends in order ([`GameApp::take_back_start`]).
    TakeBackStart,
    /// The time away counts as no frame's.
    RestartClock,
    Draw,
    ResumeAudio,
    /// A surface dropped going down, made again from the window's new handle.
    RebuildSurface,
    /// A memory warning: what nothing holds goes, as the sandbox's does (M6 X2, [`GameApp::trim_memory`]).
    TrimMemory,
}

/// Whether the show hears `event` while suspended: which pads there are, and the window's size, which Android sends
/// on the way back before the app is in the foreground. Never a press, which would wait for the first frame back.
fn heard_suspended(event: &Event) -> bool {
    matches!(
        event,
        Event::Gamepad { event: GamepadEvent::Added { .. } | GamepadEvent::Removed, .. }
            | Event::Window { event: WindowEvent::Resized { .. }, .. }
    )
}

/// What `event` asks of the app, in order. Going down, the pause comes before the writes, so what's kept is
/// what the player comes back to, and the writes before the audio falls silent and the window goes, so a
/// process the OS kills there has lost nothing kept. Coming back, the pause's screen is what's drawn first:
/// the player's tap on it is what goes on, so nothing here resumes the run.
fn duties(event: LifecycleEvent) -> &'static [Duty] {
    use Duty::*;
    match event {
        LifecycleEvent::WillEnterBackground => &[
            StopDrawing,
            StopRumble,
            PauseAndKeep,
            FlushSettings,
            SuspendAudio,
            DropSurface,
            SavePipelineCache,
        ],
        LifecycleEvent::DidEnterForeground => &[RestartClock, Draw, ResumeAudio, RebuildSurface],
        // The app may never quit: what a quit writes, written now.
        LifecycleEvent::Terminating => &[PauseAndKeep, FlushSettings, TakeBackStart, SavePipelineCache],
        LifecycleEvent::LowMemory => &[TrimMemory],
        LifecycleEvent::DidEnterBackground | LifecycleEvent::WillEnterForeground => &[],
    }
}

/// Devices lost in a row with no frame presented between: a device lost while the game boots, or before it
/// draws, would be lost again on every try (the sandbox's `CreationLosses` has the emulator's case), so the
/// [`Self::LIMIT`]th stops the app. A presented frame, which only a stood stage on a live device draws (the
/// boot screen's don't count), ends the run of losses.
#[derive(Debug, Default)]
struct Losses {
    in_a_row: u32,
}

impl Losses {
    const LIMIT: u32 = 3;

    /// A device was lost: the one in use, or one the game was booting on.
    fn lost(&mut self) -> Result<(), String> {
        self.in_a_row += 1;
        if self.in_a_row >= Self::LIMIT {
            return Err(format!(
                "the GPU device was lost {} times in a row with no frame presented between",
                self.in_a_row
            ));
        }
        Ok(())
    }

    /// A frame was presented: the stage in use works.
    fn presented(&mut self) {
        self.in_a_row = 0;
    }
}

/// Retry device setup, count a loss, or stop if the game itself failed to load.
enum Failure {
    Device,
    Lost,
    Game,
}

struct Failed {
    error: AppInitError,
    reason: Failure,
}

/// A boot that installed a release stands on it, and so does every boot after, even if this one's device was
/// lost before it stood the game. It confirms nothing: a stood game's first frame does. One lost while it still
/// made its show again on the release isn't followed, and the session stays on the release before: nothing says
/// yet that the new one's content loads, and a boot whose content doesn't ends the game.
fn follow_release(patches: Option<&mut Patches>, updated: Option<&Updated>) {
    if let Some(running) = updated
        && let Some(patches) = patches
        && let Err(error) = patches.reopen(running)
    {
        tracing::warn!(target: LOG_TARGET, %error, "deferring release confirmation and optional packs");
    }
}

/// A start or a load failed: what's installed may be damaged, so the next launch checks it.
fn suspect(patches: Option<&Patches>) {
    if let Some(patches) = patches {
        patches.suspect();
    }
}

/// The device with the release the game stands on: `patches`', else what the app shipped.
fn host_of(platform: &Platform, patches: Option<&Patches>) -> Host {
    patches.map_or(platform.host(), Patches::host).clone()
}

/// What makes the show of a boot after a lost device: as the show it took ended, by `reload`, or as `chosen` where
/// it took none, a boot's.
fn show_again(
    options: &Options,
    user_dir: &Path,
    chosen: &PlayerSettings,
    reload: Option<&Reload>,
) -> MakeShow {
    let settings = reload.map_or(chosen, |reload| &reload.settings).clone();
    options.make_show(user_dir, settings, reload.and_then(|reload| reload.unsaved.clone()))
}

/// The game on a new device for `window`: the device, the window's surface sized to it, and the show `make_show`
/// makes on `host`'s content booting on it, its screen's pipeline built and the rest building
/// (`game_flow::boot`), the update first if given, at no tier above `ceiling`. At startup and after a lost one.
fn boot_on_device(
    platform: &mut Platform,
    host: &Host,
    window: &Window,
    mut make_show: MakeShow,
    update: Option<BootUpdate>,
    ceiling: Option<TierId>,
) -> Result<OnDevice, Failed> {
    let info = *platform.system_info();
    let failed = |error: AppInitError| Failed { error, reason: Failure::Device };
    let instance = sapphire_stage::gpu_instance().map_err(failed)?;
    let handle = window.surface_handle().map_err(|error| failed(error.into()))?;
    let target = surface_target(&handle).map_err(|error| failed(error.into()))?;
    // SAFETY: this app owns the surface and drops it before SDL ends the run. The surface owns `handle`, which
    // keeps the native window alive within that run, and drops it right after itself.
    let mut surface =
        unsafe { RenderSurface::new(&instance, target, handle) }.map_err(|error| failed(error.into()))?;
    let pipeline_cache = PipelineCacheDesc {
        dir: platform.cache_dir().join("pipeline_cache"),
        // A new build may compile its pipelines differently, so it starts the driver's cache afresh.
        build_id: build_info::BUILD_ID.to_owned(),
    };
    let desc = GpuContextDesc { pipeline_cache: Some(pipeline_cache), ..GpuContextDesc::default() };
    let gpu = GpuContext::new(&instance, &desc, Some(&surface)).map_err(|error| failed(error.into()))?;
    tracing::info!(target: LOG_TARGET, caps = ?gpu.caps(), "GPU ready");
    let lost = gpu.lost_flag();
    let failure = move |error: AppInitError, reason| Failed {
        error,
        reason: if lost.load(std::sync::atomic::Ordering::Acquire) { Failure::Lost } else { reason },
    };
    let device = |error| failure(error, Failure::Device);
    let game = |error| failure(error, Failure::Game);
    let size = window.surface_size();
    surface
        .configure(&gpu, size.width, size.height, PresentPolicy::Fifo)
        .map_err(|error| device(error.into()))?;
    let format = surface
        .format()
        .ok_or_else(|| AppInitError::msg("configured surface reports no format"))
        .map_err(device)?;
    let (show, first) = make_show(host.content()).map_err(game)?;
    // The player's tier and dynamic resolution from the start, so a held tier's renderer is the first made.
    let quality = crate::tiers::starting_quality(&show, info.device_class);
    let quality = QualitySettings { ceiling, ..quality };
    let mut boot = Boot::start(host, Arc::new(gpu), format, quality, show, &first).map_err(game)?;
    if let Some(update) = update {
        boot = boot.with_update(update);
    }
    // Frames are paced to the tier's rate (spec §6.2), the boot screen's from its first, until the stood game's
    // first frame paces them as the player's cap and the ladder say (`tiers`).
    platform.set_frame_rate(boot.frame_rate());
    Ok(OnDevice { surface: Some(surface), game: Game::Booting(Box::new(boot)) })
}

/// Tells the platform how to pace frames (`tiers`).
fn pace(platform: &mut Platform, pacing: Pacing) {
    platform.set_frame_rate(pacing.rate);
    platform.set_frame_cap(pacing.cap);
}

/// The game's window on a device `info` describes: a Steam Deck's fills its 1280 × 800 panel (M4 T3).
fn window_desc(title: &str, info: &SystemInfo) -> WindowDesc {
    let desc = WindowDesc { title: title.to_owned(), ..WindowDesc::default() };
    if info.handheld {
        return WindowDesc { size: Size { width: 1280, height: 800 }, fullscreen: true, ..desc };
    }
    desc
}

/// Makes the surface again from a freshly fetched native handle, or none, logged, for another try later.
fn rebuild_surface(window: &Window, gpu: &GpuContext) -> Option<RenderSurface> {
    let size = window.surface_size();
    let result = window.surface_handle().map_err(|error| error.to_string()).and_then(|handle| {
        let target = surface_target(&handle).map_err(|error| error.to_string())?;
        // SAFETY: this app owns the surface and drops it before SDL ends the run. The surface owns `handle`,
        // which keeps the native window alive within that run, and drops it right after itself.
        let mut surface = unsafe { RenderSurface::new(gpu.instance(), target, handle) }
            .map_err(|error| error.to_string())?;
        surface
            .configure(gpu, size.width, size.height, PresentPolicy::Fifo)
            .map_err(|error| error.to_string())?;
        Ok(surface)
    });
    match result {
        Ok(surface) => {
            tracing::info!(target: LOG_TARGET, width = size.width, height = size.height, "surface rebuilt");
            Some(surface)
        }
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "surface rebuild failed");
            None
        }
    }
}

/// Names the window in the player's language, from the game's strings; until they load it has the app's name.
fn name_window(window: &Window, show: &GameShow) {
    if let Some(title) = show.window_title() {
        window.set_title(title);
    }
}

/// The player's volumes (M4 A2): every sound's, and the music's, the effects' and the voices' under it.
fn volumes_of(chosen: &PlayerSettings) -> Volumes {
    let share = PlayerSettings::share;
    Volumes {
        all: chosen.volume(),
        music: share(chosen.music),
        effects: share(chosen.effects),
        voice: share(chosen.voice),
    }
}

/// `audio`, made: at the volumes, the mix and in the voice language the player has chosen.
fn heard_as(mut audio: DeviceAudio, chosen: &PlayerSettings) -> DeviceAudio {
    audio.set_volumes(volumes_of(chosen));
    audio.set_mono(chosen.mono);
    audio.set_dynamic_range(chosen.dynamic_range.heard());
    audio.set_output_delay(audio_delay_of(chosen));
    speak_in(&mut audio, &chosen.locale().voice);
    audio
}

/// The player's audio delay (M6 U15), which a face's mouth waits for on top of the device's latency.
fn audio_delay_of(chosen: &PlayerSettings) -> Duration {
    Duration::from_millis(u64::from(chosen.audio_delay))
}

/// Speaks the fight's lines in `language`, the player's, from the next line on: a line it lacks is the base
/// language's (M6 U13a), and a language the fight has no lines in is said so here, with what speaks instead.
fn speak_in(audio: &mut DeviceAudio, language: &str) {
    if !audio.set_voice_language(language) {
        match audio.voice_base_language() {
            Some(base) => tracing::info!(
                target: LOG_TARGET,
                language,
                base,
                "no voice lines in the chosen language: the base language speaks them"
            ),
            None => tracing::info!(
                target: LOG_TARGET,
                language,
                "no voice lines in the chosen language, nor in a base: lines are their captions alone"
            ),
        }
    }
}

fn surface_target(handle: &SurfaceHandle) -> Result<SurfaceTarget, HandleError> {
    if let Some(layer) = handle.metal_layer() {
        return Ok(SurfaceTarget::CoreAnimationLayer(layer));
    }
    Ok(SurfaceTarget::Raw { window: handle.raw_window_handle()?, display: handle.raw_display_handle()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_matches_the_identity_file() {
        // xtask bundles and packages the app from platform/identity.toml; the identity SDL sees at runtime
        // (user directories, iOS bundle checks, Linux's window class) must be the same one.
        let identities = include_str!("../../../platform/identity.toml");
        let table = identities.split("\n[").find(|table| table.starts_with("game_app]")).expect("[game_app]");
        let field = |key: &str| {
            table
                .lines()
                .find_map(|line| {
                    let value = line.split_once(key)?.1.trim_start().strip_prefix('=')?.trim_start();
                    value.strip_prefix('"')?.split('"').next()
                })
                .unwrap_or_else(|| panic!("`{key}` missing from [game_app]"))
        };
        assert_eq!(GameApp::METADATA.identifier, field("bundle-id"));
        assert_eq!(GameApp::METADATA.name, field("{ en"), "the English display name");
    }

    /// M4 T3: a Steam Deck starts fullscreen at its panel's size, on Desktop-Low (`sapphire_render`'s
    /// selection test holds the tier); any other desktop in the window it had.
    #[test]
    fn a_steam_deck_starts_at_1280_by_800() {
        use sapphire_platform::Os;
        let info = |handheld| SystemInfo {
            os: Os::Linux,
            device_class: DeviceClass::Desktop,
            ram_mib: 16 * 1024,
            logical_cores: 8,
            is_emulator: false,
            handheld,
        };
        let deck = window_desc("Sapphire", &info(true));
        assert_eq!((deck.size.width, deck.size.height, deck.fullscreen), (1280, 800, true));
        let desk = window_desc("Sapphire", &info(false));
        assert_eq!(desk, WindowDesc { title: "Sapphire".to_owned(), ..WindowDesc::default() });
    }

    fn at(duties: &[Duty], duty: Duty) -> usize {
        duties.iter().position(|&held| held == duty).unwrap_or_else(|| panic!("{duty:?} isn't in {duties:?}"))
    }

    /// Going down: nothing more is drawn, then the run pauses, then what's on its way to disk gets there, and
    /// only then does the audio fall silent and the window go, so a process killed in the background has lost
    /// nothing kept and comes back, if it does, to the pause.
    #[test]
    fn the_background_pauses_then_writes_then_suspends() {
        let down = duties(LifecycleEvent::WillEnterBackground);
        assert_eq!(at(down, Duty::StopDrawing), 0, "no GPU work from the first moment");
        assert!(at(down, Duty::PauseAndKeep) < at(down, Duty::FlushSettings));
        assert!(at(down, Duty::FlushSettings) < at(down, Duty::SuspendAudio));
        assert!(at(down, Duty::SuspendAudio) < at(down, Duty::DropSurface));
        assert!(!down.contains(&Duty::Draw) && !down.contains(&Duty::ResumeAudio));

        // Where the OS may end the app without a quit, what a quit writes is written.
        let end = duties(LifecycleEvent::Terminating);
        assert!(at(end, Duty::PauseAndKeep) < at(end, Duty::FlushSettings));
        assert!(end.contains(&Duty::SavePipelineCache) && end.contains(&Duty::TakeBackStart));
        // Away in the background, the game may be killed for a boot that hangs: that start still counts.
        assert!(!down.contains(&Duty::TakeBackStart));
    }

    /// Coming back: the time away is no frame's, the audio and the surface return, and the run stays at the
    /// pause, for the player's tap: nothing here resumes it.
    #[test]
    fn the_return_draws_the_pause_and_waits_for_a_tap() {
        let up = duties(LifecycleEvent::DidEnterForeground);
        assert!(at(up, Duty::RestartClock) < at(up, Duty::Draw), "the time away isn't a frame's");
        assert!(up.contains(&Duty::ResumeAudio) && up.contains(&Duty::RebuildSurface));
        assert!(!up.contains(&Duty::PauseAndKeep), "the pause it comes back to is the one it left in");
        for between in [LifecycleEvent::DidEnterBackground, LifecycleEvent::WillEnterForeground] {
            assert_eq!(duties(between), [], "{between:?}");
        }
    }

    /// Android sends the window's new size on the way back, before the app is in the foreground: a phone folded
    /// meanwhile. A finger's place is a share of that size, so the bindings need it.
    #[test]
    fn a_suspended_show_still_hears_of_pads_and_of_its_size() {
        use sapphire_platform::{GamepadId, Timestamp, WindowId};
        let timestamp = Timestamp::from_nanos(0);
        let window = |event| Event::Window { timestamp, window: WindowId::from_raw(1), event };
        let pad = |event| Event::Gamepad { timestamp, gamepad: GamepadId::from_raw(1), event };
        assert!(heard_suspended(&pad(GamepadEvent::Removed)));
        assert!(heard_suspended(&window(WindowEvent::Resized { width: 700, height: 840 })));
        assert!(!heard_suspended(&window(WindowEvent::FocusLost)));
        assert!(!heard_suspended(&Event::Quit { timestamp }));
    }

    /// A memory warning trims, and does nothing else: no pause, no write, nothing stops drawing (M6 X2). Whether
    /// it trims on this OS is `Content::memory_warning`'s, which the sandbox shares.
    #[test]
    fn a_memory_warning_only_trims() {
        assert_eq!(duties(LifecycleEvent::LowMemory), [Duty::TrimMemory]);
    }

    /// The third device lost with no frame presented between stops the app: one lost in play, then one lost as
    /// the game stood again, then the stage it stood lost before it drew. A frame presented starts the count again.
    #[test]
    fn three_devices_lost_with_nothing_drawn_stop_the_app() {
        let mut losses = Losses::default();
        assert!(losses.lost().is_ok());
        assert!(losses.lost().is_ok());
        assert!(losses.lost().is_err(), "a third in a row");

        let mut losses = Losses::default();
        for _ in 0..10 {
            assert!(losses.lost().is_ok());
            assert!(losses.lost().is_ok());
            losses.presented();
        }
    }

    /// The show a new device gets goes on as the one the lost device took ended: with the player's settings, and
    /// with progress that a save the game can't read kept off the disk.
    #[test]
    fn a_new_devices_show_goes_on_from_what_the_lost_ones_never_saved() {
        use std::fs;

        use game_flow::flow::FlowCommand;
        use game_flow::progress::progress_store;
        use sapphire_assets::AssetId;
        use sapphire_save::Slot;

        let dir = std::env::temp_dir().join(format!("game_app-unsaved-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let documents = dir.join("content/documents");
        fs::create_dir_all(documents.join("ui")).unwrap();
        for file in ["game.documents.ron", "game.flow.ron", "flags.ron", "ui/menus.ron"] {
            let authored = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content").join(file);
            fs::copy(authored, documents.join(file)).unwrap();
        }
        let host = Host::with_content_at(&dir.join("content"));
        let saves = dir.join("saves");
        fs::create_dir_all(progress_store(&saves, durable_replace).slot_path(Slot::A)).unwrap();
        let options = Options { save_dir: Some(saves), ..Options::default() };

        let read = PlayerSettings { flash_notice_read: true, ..PlayerSettings::default() };
        let (mut lost, _) = show_again(&options, &dir, &read, None)(host.content()).unwrap();
        lost.choose(FlowCommand::NewGame);
        lost.keep_look(AssetId::from_bytes([1; 16]), Some(AssetId::from_bytes([2; 16])));
        let progress = lost.game().unwrap().progress().cloned().expect("a new game's");
        let reload = lost.end_for_reload();

        let chosen = PlayerSettings::default();
        let (next, _) = show_again(&options, &dir, &chosen, Some(&reload))(host.content()).unwrap();
        assert_eq!(next.game().unwrap().progress(), Some(&progress));
        assert_eq!(next.settings(), &read);
        fs::remove_dir_all(dir).unwrap();
    }
}
