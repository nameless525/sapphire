//! The private main callbacks in SDL's src/main/SDL_main_callbacks.h, linked statically.
//! Each mobile loop pins SDL and requires its own entry and event handling review on upgrade.

use sdl3_sys::init::{
    SDL_AppEvent_func, SDL_AppInit_func, SDL_AppIterate_func, SDL_AppQuit_func, SDL_AppResult,
};
use std::ffi::{c_char, c_int};

unsafe extern "C" {
    /// Stores the callbacks, runs `appinit`, then installs SDL's event watch, which delivers
    /// lifecycle events (backgrounding, memory warnings, termination) the moment they happen.
    pub(crate) fn SDL_InitMainCallbacks(
        argc: c_int,
        argv: *mut *mut c_char,
        appinit: SDL_AppInit_func,
        appiter: SDL_AppIterate_func,
        appevent: SDL_AppEvent_func,
        appquit: SDL_AppQuit_func,
    ) -> SDL_AppResult;
    /// Pumps and dispatches queued events, then runs `appiter` unless the app is quitting.
    pub(crate) fn SDL_IterateMainCallbacks(pump_events: bool) -> SDL_AppResult;
    /// Removes the event watch, runs `appquit` and shuts SDL down.
    pub(crate) fn SDL_QuitMainCallbacks(result: SDL_AppResult);
}
