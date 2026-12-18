//! Process setup shared by the game and the sandbox, before SDL starts.

use std::sync::{Mutex, Once};

use sapphire_core::log::{LogConfig, LogSink};
use sapphire_platform::{DeviceClass, Os, PlatformLogSink};

/// Runs logging, crash capture and the app's worker setup once, in that order. The app supplies
/// its own crash guard `G` so the stage has no dependency on the crash monitor.
///
/// ```
/// use std::rc::Rc;
/// use sapphire_stage::AppStartup;
///
/// let startup = AppStartup::new();
/// let guard = Rc::new(());
/// startup.start(|| Some(guard.clone()), || assert_eq!(Rc::strong_count(&guard), 2));
/// startup.start(|| unreachable!(), || unreachable!());
/// assert_eq!(startup.guard_status(Rc::strong_count), Some(2));
/// startup.shutdown();
/// assert_eq!(startup.guard_status(Rc::strong_count), None);
/// assert_eq!(Rc::strong_count(&guard), 1);
/// ```
pub struct AppStartup<G> {
    once: Once,
    guard: Mutex<Option<G>>,
}

impl<G> Default for AppStartup<G> {
    fn default() -> Self {
        Self::new()
    }
}

impl<G> AppStartup<G> {
    /// One per process, held by the application.
    #[must_use]
    pub const fn new() -> Self {
        Self { once: Once::new(), guard: Mutex::new(None) }
    }

    /// Logging goes to the native sink on mobile and stderr elsewhere. A failed installation
    /// of logging or crash capture still lets the app start its workers.
    pub fn start(&self, install: impl FnOnce() -> Option<G>, start_workers: impl FnOnce()) {
        self.once.call_once(|| {
            let mobile = Os::CURRENT.device_class() == DeviceClass::Mobile;
            let config = LogConfig { stderr: !mobile, ..LogConfig::default() };
            let sink = mobile.then(|| Box::new(PlatformLogSink) as Box<dyn LogSink>);
            if let Err(error) = sapphire_core::log::init(config, sink) {
                sapphire_platform::sdl_log(tracing::Level::WARN, &format!("logging setup failed: {error}"));
            }
            let guard = install();
            *self.guard.lock().unwrap_or_else(|error| error.into_inner()) = guard;
            start_workers();
        });
    }

    /// Read a diagnostic from the installed guard without transferring ownership.
    pub fn guard_status<T>(&self, read: impl FnOnce(&G) -> T) -> Option<T> {
        self.guard.lock().unwrap_or_else(|error| error.into_inner()).as_ref().map(read)
    }

    /// Release crash capture after the desktop loop returns.
    pub fn shutdown(&self) {
        let guard = self.guard.lock().unwrap_or_else(|error| error.into_inner()).take();
        drop(guard);
    }
}
