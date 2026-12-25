//! The [`Platform`] handle passed to every [`App`](crate::App) callback.

use std::ffi::c_char;
use std::marker::PhantomData;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::time::Duration;

use sdl3_sys::events::SDL_Event;
use sdl3_sys::filesystem::SDL_GetBasePath;
use sdl3_sys::gamepad::{
    SDL_CloseGamepad, SDL_Gamepad, SDL_GetGamepadType, SDL_OpenGamepad, SDL_RumbleGamepad,
};
use sdl3_sys::hints::{
    SDL_HINT_IOS_HIDE_HOME_INDICATOR, SDL_HINT_MAC_BACKGROUND_APP, SDL_HINT_MOUSE_TOUCH_EVENTS,
    SDL_HINT_NO_SIGNAL_HANDLERS, SDL_HINT_ORIENTATIONS, SDL_HINT_PEN_MOUSE_EVENTS, SDL_HINT_PEN_TOUCH_EVENTS,
    SDL_HINT_TOUCH_MOUSE_EVENTS, SDL_HINT_WINDOW_ACTIVATE_WHEN_SHOWN,
};
use sdl3_sys::init::{SDL_INIT_EVENTS, SDL_INIT_GAMEPAD, SDL_INIT_VIDEO, SDL_Init, SDL_SetAppMetadata};
use sdl3_sys::joystick::SDL_JoystickID;
use sdl3_sys::keyboard::SDL_GetKeyName;
use sdl3_sys::keycode::SDL_Keycode;
use sdl3_sys::timer::SDL_GetTicksNS;
use sdl3_sys::video::SDL_GetCurrentVideoDriver;

use crate::content::{self, ContentFs};
use crate::dirs;
use crate::event::{self, Event, GamepadEvent, GamepadId, GamepadType, Keycode, LifecycleEvent, Timestamp};
use crate::frame_clock::{FrameClock, FramePacing};
use crate::host::Host;
use crate::system::SystemInfo;
use crate::thermal::{Thermal, ThermalReading};
use crate::window::{Window, WindowDesc};
use crate::{AppMetadata, LOG_TARGET, sdl};

/// Errors from platform calls.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PlatformError {
    /// An SDL call failed; `message` is SDL's error string.
    #[error("{call} failed: {message}")]
    Sdl { call: &'static str, message: String },
    /// The OS wouldn't set up the app's audio; it can run on without sound.
    #[error("the audio session: {0}")]
    AudioSession(String),
    /// Linux has no absolute data directory or home to put the user's files in.
    #[error("neither XDG_DATA_HOME nor HOME names an absolute directory")]
    NoUserDirectory,
    /// A platform directory couldn't be created.
    #[error("cannot create {}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Access to the OS, handed to every [`App`](crate::App) callback.
///
/// SDL's window and event APIs must be called from the main thread, so `Platform` (like
/// [`Window`]) is neither `Send` nor `Sync`. Things that are safe off the main thread,
/// such as [`ContentFs`] and [`sdl_log`](crate::sdl_log), are separate types.
#[derive(Debug)]
pub struct Platform {
    args: Vec<String>,
    user_dir: PathBuf,
    cache_dir: PathBuf,
    host: Host,
    /// Gamepads opened on `GAMEPAD_ADDED`; SDL only reports input for open gamepads.
    gamepads: Vec<(GamepadId, NonNull<SDL_Gamepad>)>,
    last_background_transition: Option<LifecycleEvent>,
    frame_clock: FrameClock,
    thermal: Thermal,
    _main_thread_only: PhantomData<*mut ()>,
}

impl Platform {
    /// A plain callback-test fixture. It initializes no SDL subsystem or directories; tests
    /// using it must dispatch only events whose translation needs no native resource.
    #[cfg(test)]
    pub(crate) fn for_callback_test() -> Self {
        Self {
            args: Vec::new(),
            user_dir: PathBuf::new(),
            cache_dir: PathBuf::new(),
            host: Host::new(
                ContentFs::new(String::new()),
                SystemInfo {
                    os: crate::system::Os::CURRENT,
                    device_class: crate::system::Os::CURRENT.device_class(),
                    ram_mib: 0,
                    logical_cores: 1,
                    is_emulator: false,
                    handheld: false,
                },
            ),
            gamepads: Vec::new(),
            last_background_transition: None,
            frame_clock: FrameClock::new(),
            thermal: Thermal::new(),
            _main_thread_only: PhantomData,
        }
    }

    /// Configures and initializes SDL. Runs inside `SDL_AppInit` on the main thread.
    pub(crate) fn new(metadata: &AppMetadata, args: Vec<String>) -> Result<Self, PlatformError> {
        apply_hints();

        let name = sdl::c_string_lossy(metadata.name);
        let version = sdl::c_string_lossy(metadata.version);
        let identifier = sdl::c_string_lossy(metadata.identifier);
        // SAFETY: all three are valid C strings, which SDL copies.
        if !unsafe { SDL_SetAppMetadata(name.as_ptr(), version.as_ptr(), identifier.as_ptr()) } {
            tracing::warn!(target: LOG_TARGET, error = %sdl::last_error(), "SDL_SetAppMetadata failed");
        }

        // Video brings in events, keyboard, mouse and touch; gamepad brings in joystick.
        // Haptic and sensor are compiled in but not initialized until their APIs exist.
        // Headless runs (`RunOptions::headless`) need only the event loop.
        let headless =
            crate::app::headless_requested() && !cfg!(any(target_os = "ios", target_os = "android"));
        let subsystems = if headless { SDL_INIT_EVENTS } else { SDL_INIT_VIDEO | SDL_INIT_GAMEPAD };
        // SAFETY: called once, on the main thread, from SDL_AppInit.
        if !unsafe { SDL_Init(subsystems) } {
            return Err(sdl::error("SDL_Init"));
        }

        let user_dir = dirs::user_dir(metadata)?;
        let cache_dir = dirs::cache_dir(metadata)?;
        // SAFETY: SDL_GetBasePath returns null or a string SDL caches for the process.
        let base = unsafe { SDL_GetBasePath() };
        let base_path = if base.is_null() {
            None
        } else {
            // SAFETY: the non-null base path is NUL-terminated and valid for the process.
            let path = unsafe { std::ffi::CStr::from_ptr(base) };
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                Some(PathBuf::from(std::ffi::OsStr::from_bytes(path.to_bytes())))
            }
            #[cfg(not(unix))]
            path.to_str().ok().map(PathBuf::from)
        };
        let content = ContentFs::new(content::default_root(base_path));
        content::warm_up();
        let system_info = SystemInfo::query();

        // SAFETY: returns null or a static driver name.
        let video_driver = unsafe { sdl::borrowed_string(SDL_GetCurrentVideoDriver()) };
        tracing::info!(
            target: LOG_TARGET,
            video_driver = video_driver.as_deref().unwrap_or("none"),
            content_root = content.root(),
            user_dir = %user_dir.display(),
            cache_dir = %cache_dir.display(),
            ?system_info,
            "platform initialized",
        );

        Ok(Self {
            args,
            user_dir,
            cache_dir,
            host: Host::new(content, system_info),
            gamepads: Vec::new(),
            last_background_transition: None,
            frame_clock: FrameClock::new(),
            thermal: Thermal::new(),
            _main_thread_only: PhantomData,
        })
    }

    /// Command-line arguments, including the program name. On Android these come from
    /// `SDLActivity.getArguments()`, since the process has no command line of its own.
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// Creates an OS window. On mobile it is always fullscreen.
    pub fn create_window(&self, desc: &WindowDesc) -> Result<Window, PlatformError> {
        Window::create(desc)
    }

    /// The writable directory for settings and saves; the same path as
    /// [`crate::user_dir`], which documents where it lives.
    pub fn user_dir(&self) -> &Path {
        &self.user_dir
    }

    /// The writable, never-backed-up directory for pipeline caches, logs and crash
    /// dumps; the same path as [`crate::cache_dir`], which documents where it lives.
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// The read-only packaged content.
    pub fn content(&self) -> &ContentFs {
        self.host.content()
    }

    pub fn system_info(&self) -> &SystemInfo {
        self.host.system_info()
    }

    /// The part of this that isn't the loop's: what a stage draws with, and all a program with no loop has.
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// The current time on the clock event timestamps use.
    pub fn now(&self) -> Timestamp {
        // SAFETY: SDL_GetTicksNS has no preconditions.
        Timestamp::from_nanos(unsafe { SDL_GetTicksNS() })
    }

    /// Sets the frame rate the app is built for (spec §6.2), normally its quality tier's; `None`
    /// for the display's own rate. Takes effect from the next frame.
    ///
    /// On iOS the engine's display link asks the display for exactly this rate, so a ProMotion
    /// panel can run at it rather than 120 Hz, and starts each frame on a vsync, holding back any
    /// vsync that comes before the frame is due (ADR 0003). On Android the engine's frame limiter
    /// does the same with the choreographer's vsyncs, and the windows the app renders to ask the
    /// display for this rate (`ANativeWindow_setFrameRate`, Android 11 and later), so a 120 Hz
    /// panel can drop to one the rate divides (ADR 0004). On desktop, where presentation paces
    /// frames, it is what [`Self::frame_pacing`] measures against.
    pub fn set_frame_rate(&mut self, rate: Option<NonZeroU32>) {
        self.frame_clock.set_frame_rate(rate);
    }

    /// Caps the desktop's frames at `cap` a second, or lifts the cap with `None` (spec §6.2, M4 T3): the player's
    /// frame cap, under the thermal ladder's. Each frame sleeps, on the clock, until it's due, a cap interval
    /// after the last was, and FIFO's present keeps frames on vsyncs. Ignored on iOS and Android, where
    /// [`Self::set_frame_rate`] paces frames to vsyncs and is the cap. Takes effect from the next frame.
    pub fn set_frame_cap(&mut self, cap: Option<NonZeroU32>) {
        self.frame_clock.set_frame_cap(cap);
    }

    /// The desktop's frame cap, if one is set ([`Self::set_frame_cap`]).
    pub fn frame_cap(&self) -> Option<NonZeroU32> {
        self.frame_clock.frame_cap()
    }

    /// How frames are paced and how evenly they have come (rule R9).
    pub fn frame_pacing(&self) -> FramePacing {
        self.frame_clock.pacing()
    }

    /// The current frame's interval since the frame before where vsyncs start frames: the time
    /// between the vsyncs the two are shown at on iOS (the display link's), and between the vsyncs
    /// they start on on Android (the choreographer's), so steady frames advance the simulation and
    /// animation by exactly the target interval. In the background it is at most one target
    /// interval. `None` where presentation paces frames (desktop); measure with `sapphire_time`'s
    /// `RealClock` there.
    pub fn frame_delta(&self) -> Option<Duration> {
        self.frame_clock.display_interval()
    }

    /// Runs before each [`App::iterate`](crate::App::iterate): whether this tick becomes a frame.
    pub(crate) fn begin_frame(&mut self) -> bool {
        self.frame_clock.begin_frame()
    }

    /// Runs after each [`App::iterate`](crate::App::iterate) that [`Self::begin_frame`] let through.
    pub(crate) fn end_frame(&mut self) {
        self.frame_clock.end_frame();
    }

    /// Tells the OS the app plays sound, before its first audio stream, once or more: iOS's audio
    /// session takes its category (`Ambient`: the player's music plays on under the game, and the
    /// silent switch is obeyed) and goes active, and on Android cpal is given the app's VM and
    /// activity, which it needs to open a stream and which SDL's entry doesn't set. An app that
    /// plays no sound never calls this, and pays nothing.
    pub fn prepare_audio(&mut self) -> Result<(), PlatformError> {
        crate::audio_session::prepare().map_err(PlatformError::AudioSession)
    }

    /// Whether the OS has taken audio away (iOS: a call, Siri, an alarm; Android since M6 U15: a
    /// call, from its ring to its end, as the audio mode says). The mixer should stop until this is
    /// false. Always false elsewhere.
    pub fn audio_interrupted(&self) -> bool {
        crate::audio_session::interrupted()
    }

    /// Returns whether audio is interrupted and whether iOS reactivated it since the last poll. An interruption
    /// between polls can leave the stream stopped. Consume this once per mixer update.
    pub fn poll_audio_session(&self) -> (bool, bool) {
        crate::audio_session::poll()
    }

    /// Asks for audio again, coming back to the foreground: an interruption that ended while the
    /// app was away may never have said so. Returns whether the OS gave it.
    pub fn activate_audio(&mut self) -> bool {
        crate::audio_session::activate()
    }

    /// What the OS says about heat and power now (spec §6.3), with whatever the `thermal.*` cvars
    /// force: read it once a frame. It asks the OS only for what's due (the state once a second,
    /// Android's headroom once every ten), so between those it costs a clock read.
    pub fn thermal(&mut self) -> ThermalReading {
        // SAFETY: SDL_GetTicksNS has no preconditions.
        let now = unsafe { SDL_GetTicksNS() };
        self.thermal.read(now, self.frame_clock.hint_session())
    }

    /// A human-readable name for a key under the current layout (for rebinding UI and
    /// prompts), or an empty string if it has none.
    pub fn key_name(&self, key: Keycode) -> String {
        // SAFETY: SDL_GetKeyName reads static tables and SDL's global keyboard state, which
        // falls back to the default keymap without video (headless runs); the returned string
        // is copied before any other SDL call.
        unsafe { sdl::borrowed_string(SDL_GetKeyName(SDL_Keycode(key.0))) }.unwrap_or_default()
    }

    /// Translates an SDL event and keeps platform-owned state in step with it.
    pub(crate) fn translate_event(&mut self, raw: &SDL_Event) -> Option<Event> {
        self.frame_clock.observe(raw);
        let event = event::translate(raw)?;
        match event {
            // A gamepad that fails to open sends no input, so it isn't announced.
            Event::Gamepad { timestamp, gamepad, event: GamepadEvent::Added { .. } } => {
                let kind = self.open_gamepad(gamepad)?;
                return Some(Event::Gamepad { timestamp, gamepad, event: GamepadEvent::Added { kind } });
            }
            Event::Gamepad { gamepad, event: GamepadEvent::Removed, .. } => self.close_gamepad(gamepad),
            Event::Lifecycle { event: transition, .. } if self.repeats_last_transition(transition) => {
                return None;
            }
            // SDL reports every trim, including routine hiding of the UI. Only forward pressure.
            #[cfg(target_os = "android")]
            Event::Lifecycle { event: LifecycleEvent::LowMemory, .. }
                if !crate::android_activity::take_memory_pressure() =>
            {
                return None;
            }
            // Frames between leaving the foreground and coming back may stall or sleep, so their
            // intervals aren't measured.
            Event::Lifecycle { event: LifecycleEvent::WillEnterBackground, .. } => self.frame_clock.pause(),
            Event::Lifecycle { event: LifecycleEvent::DidEnterForeground, .. } => self.frame_clock.resume(),
            _ => {}
        }
        Some(event)
    }

    /// Records a background / foreground transition and reports whether it repeats the
    /// previous one. SDL's UIKit backend sends some transitions twice (from both the app
    /// delegate and its lifecycle observer); apps see each change once.
    fn repeats_last_transition(&mut self, transition: LifecycleEvent) -> bool {
        transition.is_background_transition()
            && self.last_background_transition.replace(transition) == Some(transition)
    }

    /// The connections a new input system missed, e.g. while loading or replacing the GPU.
    /// Seed it before forwarding live events. No held buttons or motion are replayed.
    pub fn connected_gamepads(&self) -> impl Iterator<Item = Event> + '_ {
        self.gamepads.iter().map(|&(gamepad, handle)| {
            // SAFETY: the shared borrow keeps every gamepad open until the iterator is dropped.
            let kind = GamepadType::from_sdl(unsafe { SDL_GetGamepadType(handle.as_ptr()) });
            Event::Gamepad {
                // Live events already waiting in SDL must sort after this initial state.
                timestamp: Timestamp::default(),
                gamepad,
                event: GamepadEvent::Added { kind },
            }
        })
    }

    /// Runs `gamepad`'s two motors, each at a strength from 0 to 1, for `duration` or until the next call,
    /// which replaces this one: zeros stop them. `low` is the heavy motor and `high` the sharp one. Returns
    /// whether it could: a pad with no motors, or one that's gone, says no, and neither is an error.
    ///
    /// SDL may write to the device here, so call it from a frame, never a fixed step, and only when
    /// something changes. It keeps a run going on its own, and stops it when `duration` is up.
    pub fn rumble_gamepad(&mut self, gamepad: GamepadId, low: f32, high: f32, duration: Duration) -> bool {
        let Some(&(_, pad)) = self.gamepads.iter().find(|&&(open, _)| open == gamepad) else {
            return false;
        };
        let (low, high, milliseconds) = rumble_arguments(low, high, duration);
        // SAFETY: every gamepad in the list is open until its removal closes it.
        unsafe { SDL_RumbleGamepad(pad.as_ptr(), low, high, milliseconds) }
    }

    /// Opens the gamepad, once, and returns its type; `None` if it can't be opened.
    fn open_gamepad(&mut self, id: GamepadId) -> Option<GamepadType> {
        let gamepad = match self.gamepads.iter().find(|&&(open, _)| open == id) {
            Some(&(_, gamepad)) => gamepad,
            // SAFETY: the gamepad subsystem is initialized and `id` came from SDL.
            None => match NonNull::new(unsafe { SDL_OpenGamepad(SDL_JoystickID(id.0)) }) {
                Some(gamepad) => {
                    self.gamepads.push((id, gamepad));
                    gamepad
                }
                None => {
                    tracing::warn!(target: LOG_TARGET, ?id, error = %sdl::last_error(), "failed to open gamepad");
                    return None;
                }
            },
        };
        // SAFETY: every gamepad in the list is open until its removal closes it.
        let kind = GamepadType::from_sdl(unsafe { SDL_GetGamepadType(gamepad.as_ptr()) });
        tracing::info!(target: LOG_TARGET, ?id, ?kind, "gamepad connected");
        Some(kind)
    }

    fn close_gamepad(&mut self, id: GamepadId) {
        if let Some(index) = self.gamepads.iter().position(|&(open, _)| open == id) {
            let (_, gamepad) = self.gamepads.swap_remove(index);
            // SAFETY: opened by `open_gamepad` and removed from the list, so closed once.
            unsafe { SDL_CloseGamepad(gamepad.as_ptr()) };
        }
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        // Runs in SDL_AppQuit, before SDL_Quit.
        for (_, gamepad) in self.gamepads.drain(..) {
            // SAFETY: each gamepad in the list is open and is closed exactly once here.
            unsafe { SDL_CloseGamepad(gamepad.as_ptr()) };
        }
    }
}

/// Hints that must be set before SDL initializes.
fn apply_hints() {
    // Each input device is reported once, through one event family (see `TouchEvent`):
    // touches don't fake mouse clicks, the mouse doesn't fake touches, and the pen is a
    // finger on its own touch device rather than a mouse.
    sdl::set_hint(SDL_HINT_TOUCH_MOUSE_EVENTS, c"0");
    sdl::set_hint(SDL_HINT_MOUSE_TOUCH_EVENTS, c"0");
    sdl::set_hint(SDL_HINT_PEN_MOUSE_EVENTS, c"0");
    sdl::set_hint(SDL_HINT_PEN_TOUCH_EVENTS, c"1");

    if crate::app::background_requested() {
        // Never take focus: no foreground launch on macOS, and windows don't activate when
        // shown (see `RunOptions::background`).
        sdl::set_hint(SDL_HINT_MAC_BACKGROUND_APP, c"1");
        sdl::set_hint(SDL_HINT_WINDOW_ACTIVATE_WHEN_SHOWN, c"0");
    }
    if crate::app::signals_end_requested() {
        sdl::set_hint(SDL_HINT_NO_SIGNAL_HANDLERS, c"1");
    }
    if cfg!(any(target_os = "ios", target_os = "android")) {
        // Landscape only (spec §5.1). The Info.plist / AndroidManifest must allow these
        // orientations too, or the OS overrides the hint.
        sdl::set_hint(SDL_HINT_ORIENTATIONS, c"LandscapeLeft LandscapeRight");
    }
    if cfg!(target_os = "ios") {
        // "2": the home indicator is dimmed and the first swipe only reveals it, so
        // edge swipes during combat don't leave the game.
        sdl::set_hint(SDL_HINT_IOS_HIDE_HOME_INDICATOR, c"2");
    }
}

/// Copies `argc` / `argv` as SDL hands them to `SDL_AppInit`.
///
/// # Safety
///
/// `argv` must be null or point to at least `argc` pointers, each null or a valid
/// NUL-terminated string.
pub(crate) unsafe fn collect_args(argc: i32, argv: *mut *mut c_char) -> Vec<String> {
    if argv.is_null() {
        return Vec::new();
    }
    (0..usize::try_from(argc).unwrap_or(0))
        .filter_map(|i| {
            // SAFETY: the caller guarantees `argv` has at least `argc` entries, each a
            // valid C string or null.
            unsafe { sdl::borrowed_string(*argv.add(i)) }
        })
        .collect()
}

/// SDL's arguments for a rumble: each motor's speed, and its length in milliseconds. A strength that
/// isn't a number is off. A run that's short of a millisecond is 1, since SDL reads 0 as no end.
fn rumble_arguments(low: f32, high: f32, duration: Duration) -> (u16, u16, u32) {
    let speed = |strength: f32| {
        let strength = if strength.is_finite() { strength.clamp(0.0, 1.0) } else { 0.0 };
        (strength * f32::from(u16::MAX)).round() as u16
    };
    let (low, high) = (speed(low), speed(high));
    let milliseconds = duration.as_nanos().div_ceil(1_000_000).min(u128::from(u32::MAX)) as u32;
    let running = low != 0 || high != 0;
    (low, high, if running { milliseconds.max(1) } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rumble_arguments_hold_to_what_sdl_takes() {
        let second = Duration::from_secs(1);
        assert_eq!(rumble_arguments(1.0, 0.0, second), (u16::MAX, 0, 1000));
        assert_eq!(rumble_arguments(0.0, 0.5, second), (0, 32768, 1000));
        assert_eq!(rumble_arguments(2.0, -1.0, second), (u16::MAX, 0, 1000), "held to the range");
        assert_eq!(rumble_arguments(f32::NAN, f32::INFINITY, second), (0, 0, 0), "nonsense is off");
    }

    /// SDL reads a length of 0 on a running motor as no end, so nothing short rounds down to it.
    #[test]
    fn a_rumble_always_has_an_end() {
        assert_eq!(rumble_arguments(0.5, 0.5, Duration::ZERO).2, 1);
        assert_eq!(rumble_arguments(0.5, 0.5, Duration::from_nanos(1)).2, 1);
        assert_eq!(rumble_arguments(0.5, 0.5, Duration::from_micros(1500)).2, 2);
        assert_eq!(rumble_arguments(0.0, 0.0, Duration::ZERO), (0, 0, 0), "a stop");
        assert_eq!(rumble_arguments(0.5, 0.0, Duration::MAX).2, u32::MAX);
    }
}
