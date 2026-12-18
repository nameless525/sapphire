//! The OS's side of playing sound (M2 E1, spec §5.15): what an app does once, before its first
//! audio stream, and what the OS says afterwards.
//!
//! - **iOS:** the audio session's category and activation, and its interruptions (calls, Siri,
//!   alarms) as a flag the app polls. Without a category an app takes the default, which stops the
//!   player's music, and a media services reset takes it back to that, so a reset sets the session up
//!   anew. When the OS refuses to activate the session after an interruption, a reset or a trip to the
//!   background, it's asked again every couple of seconds for as long as the app goes on polling, so
//!   the sound isn't left silent until the next trip.
//! - **Android:** cpal's AAudio host reads the app's `JavaVM` and activity through `ndk-context`
//!   when it opens a stream, and panics if nobody set them. `cargo-apk`'s glue would; SDL's entry
//!   doesn't, so this does, from SDL's own JNI handles. The game takes no audio focus, so it mixes
//!   with the player's own audio as iOS's ambient session does (M6 U15); a call suspends it as
//!   iOS's interruption does, heard from the audio mode (`call_watch`): the activity's
//!   `watchAudioMode` registers the system's mode listener from API 31, which calls
//!   `audioModeChanged`, a native method registered here, on the main thread, which alone writes
//!   the mode; on API 29 and 30, or with no listener, its `audioMode` is read on SDL's thread about
//!   twice a second as the app polls, and SDL's thread alone writes it. Neither makes a JNI call on
//!   every frame. Each return to the foreground reads the mode once, listener or not (the
//!   activity's `reportAudioMode` with it, `audioMode` without): a change sent while the app was
//!   away, or frozen, may never have come.
//! - **Desktop:** nothing.
//!
//! Only apps that play sound come here, so an app that plays none has no session and takes no
//! audio focus.

/// The session and context for this OS, as often as asked. On the main thread (SDL's thread on
/// Android), where SDL's JNI environment and UIKit's calls are valid.
pub(crate) fn prepare() -> Result<(), String> {
    imp::prepare()
}

/// Whether the OS has taken audio away, as far as the session says. Once a frame, it's also what asks
/// again for a session the OS refused.
pub(crate) fn interrupted() -> bool {
    imp::interrupted()
}

/// Asks for audio again, coming back to the foreground. Returns whether the OS gave it.
pub(crate) fn activate() -> bool {
    imp::activate()
}

/// A successful activation may follow an interruption entirely between two app frames.
pub(crate) fn poll() -> (bool, bool) {
    #[cfg(target_os = "ios")]
    {
        imp::poll(true)
    }
    #[cfg(not(target_os = "ios"))]
    {
        (imp::interrupted(), false)
    }
}

/// No polls while away. At 30 fps, try a refused session again in two seconds.
#[cfg(any(target_os = "ios", test))]
const RETRY_POLLS: u32 = 60;

/// Session notifications can arrive during activation. Keep the lock off the OS call itself and
/// discard its result if a newer interruption or activation superseded it.
#[cfg(any(target_os = "ios", test))]
#[derive(Default)]
struct Session {
    generation: u64,
    interrupted: bool,
    retry: u32,
    restart: bool,
}

#[cfg(any(target_os = "ios", test))]
impl Session {
    fn begin(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.interrupted = true;
        self.retry = 0;
        self.restart = false;
        self.generation
    }

    fn activated(&mut self, generation: u64, success: bool) -> bool {
        if self.generation != generation {
            return false;
        }
        self.interrupted = !success;
        self.restart = success;
        self.retry = if success { 0 } else { RETRY_POLLS };
        success
    }

    fn poll(&mut self) -> Option<u64> {
        self.retry = self.retry.checked_sub(1)?;
        (self.retry == 0).then(|| self.begin())
    }
}

/// Work that must succeed exactly once: what fails runs again when next asked, so its error is never
/// mistaken for a success, and what worked never runs again.
#[cfg(any(target_os = "android", test))]
struct UntilDone(std::sync::Mutex<bool>);

#[cfg(any(target_os = "android", test))]
impl UntilDone {
    const fn new() -> Self {
        Self(std::sync::Mutex::new(false))
    }

    fn run(&self, work: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let mut done = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !*done {
            work()?;
            *done = true;
        }
        Ok(())
    }
}

#[cfg(target_os = "ios")]
mod imp {
    use std::ptr::NonNull;
    use std::sync::{LazyLock, Mutex, MutexGuard, Once};

    use block2::RcBlock;
    use objc2_avf_audio::{
        AVAudioSession, AVAudioSessionCategoryAmbient, AVAudioSessionInterruptionNotification,
        AVAudioSessionInterruptionType, AVAudioSessionInterruptionTypeKey,
        AVAudioSessionMediaServicesWereResetNotification,
    };
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSNumber};

    use super::Session;
    use crate::LOG_TARGET;

    /// The hardware buffer to ask for, in seconds: a hit should be heard within a frame or two, and
    /// iOS's default is about 23 ms. It is only a request, and costs a little more battery.
    const PREFERRED_IO_BUFFER_SECONDS: f64 = 0.010;

    static SESSION: LazyLock<Mutex<Session>> = LazyLock::new(Mutex::default);

    fn session() -> MutexGuard<'static, Session> {
        SESSION.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    static OBSERVE: Once = Once::new();

    pub(super) fn prepare() -> Result<(), String> {
        set_up_session()?;
        OBSERVE.call_once(observe_session);
        Ok(())
    }

    /// The session as this app plays on it. Only an activation, unless the category's gone (it's the
    /// first time, or media services were reset): setting one on a stream that's playing can reach cpal
    /// as a route change.
    fn set_up_session() -> Result<(), String> {
        // SAFETY: the shared session may be used from any thread; `Ambient` is a valid category,
        // which lets the player's music play on under the game and follows the silent switch.
        unsafe {
            let session = AVAudioSession::sharedInstance();
            let category = AVAudioSessionCategoryAmbient.ok_or("iOS has no ambient audio category")?;
            if *session.category() != *category {
                session
                    .setCategory_error(category)
                    .map_err(|error| format!("setting the category: {error}"))?;
                if let Err(error) = session.setPreferredIOBufferDuration_error(PREFERRED_IO_BUFFER_SECONDS) {
                    tracing::warn!(target: LOG_TARGET, %error, "the audio session refused a smaller buffer");
                }
            }
            session.setActive_error(true).map_err(|error| format!("activating: {error}"))?;
        }
        Ok(())
    }

    pub(super) fn interrupted() -> bool {
        poll(false).0
    }

    pub(super) fn poll(consume: bool) -> (bool, bool) {
        let retry = session().poll();
        if let Some(generation) = retry {
            try_activate(generation);
        }
        let mut current = session();
        (current.interrupted, consume && std::mem::take(&mut current.restart))
    }

    pub(super) fn activate() -> bool {
        let generation = session().begin();
        try_activate(generation)
    }

    fn try_activate(generation: u64) -> bool {
        let result = set_up_session();
        if let Err(error) = &result {
            tracing::warn!(target: LOG_TARGET, %error, "the audio session stays inactive");
        }
        session().activated(generation, result.is_ok())
    }

    /// Follows the session's notifications, for the rest of the process.
    ///
    /// **Interruptions** block playback. cpal has its own observer, which stops and restarts its
    /// audio unit, but only when the OS suggests a restart. An interruption's end without that suggestion
    /// is an app's to answer, so the flag clears either way, once the session reactivates, however many
    /// tries that takes; the app asks the mixer to go on.
    ///
    /// **A media services reset** leaves the session as if nothing had set it up, and cpal's observer
    /// rebuilds the stream on it through `sapphire_audio`. This one puts the category back. Whichever runs
    /// first, the stream ends up on it: one opened before the category hears of the change as a route
    /// change.
    fn observe_session() {
        let block = RcBlock::new(|notification: NonNull<NSNotification>| {
            // SAFETY: the center passes a valid notification for the block's duration.
            let notification = unsafe { notification.as_ref() };
            // SAFETY: a constant AVFAudio exports.
            let key = unsafe { AVAudioSessionInterruptionTypeKey };
            let kind = notification
                .userInfo()
                .zip(key)
                .and_then(|(info, key)| info.objectForKey(key))
                .and_then(|value| value.downcast::<NSNumber>().ok())
                .map(|number| number.unsignedIntegerValue());
            let Some(kind) = kind else { return };
            let began = AVAudioSessionInterruptionType(kind) == AVAudioSessionInterruptionType::Began;
            tracing::info!(target: LOG_TARGET, began, "audio session interruption");
            if began {
                session().begin();
            } else {
                activate();
            }
        });
        let reset = RcBlock::new(|_: NonNull<NSNotification>| {
            tracing::warn!(target: LOG_TARGET, "media services were reset; setting the audio session up again");
            activate();
        });
        // SAFETY: constants AVFAudio exports. The center copies the blocks; the observer tokens are
        // kept for the life of the process, so they are never removed.
        unsafe {
            let center = NSNotificationCenter::defaultCenter();
            if let Some(name) = AVAudioSessionInterruptionNotification {
                std::mem::forget(center.addObserverForName_object_queue_usingBlock(
                    Some(name),
                    None,
                    None,
                    &block,
                ));
            }
            if let Some(name) = AVAudioSessionMediaServicesWereResetNotification {
                std::mem::forget(center.addObserverForName_object_queue_usingBlock(
                    Some(name),
                    None,
                    None,
                    &reset,
                ));
            }
        }
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::ffi::{CStr, c_void};

    use jni_sys::{JNI_OK, JNIEnv, JNINativeMethod, JavaVM, jclass, jint, jmethodID, jobject};
    use sdl3_sys::system::{SDL_GetAndroidActivity, SDL_GetAndroidJNIEnv};
    use sdl3_sys::timer::SDL_GetTicksNS;

    use super::UntilDone;
    use crate::call_watch::CallWatch;

    /// `tracing` target for what the OS says of the app's audio.
    const LOG_TARGET: &str = "sapphire::platform";

    static CONTEXT: UntilDone = UntilDone::new();
    /// The call watch, started once with the context (M6 U15).
    static WATCH_STARTED: UntilDone = UntilDone::new();
    static CALLS: CallWatch = CallWatch::new();

    pub(super) fn prepare() -> Result<(), String> {
        CONTEXT.run(set_context)?;
        if let Err(error) = WATCH_STARTED.run(watch_calls) {
            tracing::warn!(target: LOG_TARGET, %error, "can't hear the audio mode; reading it instead");
        }
        Ok(())
    }

    /// Registers [`audio_mode_changed`] and asks the activity to watch the audio mode: the system's listener from
    /// API 31, with the mode now reported after it on the main thread; else the mode is polled.
    fn watch_calls() -> Result<(), String> {
        let method = JNINativeMethod {
            name: c"audioModeChanged".as_ptr().cast_mut(),
            signature: c"(I)V".as_ptr().cast_mut(),
            fnPtr: audio_mode_changed as *mut c_void,
        };
        // SAFETY: on SDL's thread; the name and signature are static, and the function has the signature the Java
        // declaration names, `static native void audioModeChanged(int)`. The references are released here.
        unsafe {
            let (env, activity) = env_and_activity()?;
            let table = *env;
            let class = ((*table).v1_1.GetObjectClass)(env, activity);
            let registered = ((*table).v1_1.RegisterNatives)(env, class, &raw const method, 1);
            let threw = caught(env);
            ((*table).v1_1.DeleteLocalRef)(env, class);
            ((*table).v1_1.DeleteLocalRef)(env, activity);
            if registered != JNI_OK || threw {
                return Err("the activity has no audioModeChanged to register".to_owned());
            }
        }
        // SAFETY: on SDL's thread; `watchAudioMode()Z` returns a boolean and takes no arguments.
        let listened = unsafe {
            on_activity(c"watchAudioMode", c"()Z", |env, activity, method| {
                ((*(*env)).v1_1.CallBooleanMethodA)(env, activity, method, std::ptr::null())
            })
        }?;
        if listened {
            CALLS.listening();
        }
        tracing::info!(target: LOG_TARGET, listened, "watching the audio mode for calls");
        Ok(())
    }

    /// Each audio mode the activity reports on its main thread (M6 U15, API 31 and later, while the listener is
    /// added): the system's listener's changes, and the mode as it is when the watch starts and on each return to the
    /// foreground, which the activity's `reportAudioMode` posts there. With the listener only this writes the mode,
    /// so the writes keep the main thread's order; without it, only [`read_mode`] does, on SDL's thread.
    extern "system" fn audio_mode_changed(_env: *mut JNIEnv, _class: jclass, mode: jint) {
        if CALLS.heard(mode) {
            tracing::info!(target: LOG_TARGET, mode, in_call = CALLS.in_call(), "audio mode changed");
        }
    }

    /// Polls the mode where nothing listens (API 29 and 30), when it's due: whether anything listens is asked
    /// before any clock is read.
    fn poll_mode() {
        if CALLS.listened() {
            return;
        }
        // SAFETY: SDL_GetTicksNS has no preconditions.
        if CALLS.read_due(unsafe { SDL_GetTicksNS() }) {
            read_mode();
        }
    }

    /// Reads the mode now where nothing listens, one JNI call on SDL's thread, the one writer there: as the app
    /// polls, and on each return to the foreground.
    fn read_mode() {
        // SAFETY: on SDL's thread; `audioMode()I` returns `getMode()` and takes no arguments.
        let read = unsafe {
            on_activity(c"audioMode", c"()I", |env, activity, method| {
                ((*(*env)).v1_1.CallIntMethodA)(env, activity, method, std::ptr::null())
            })
        };
        match read {
            Ok(mode) => {
                if CALLS.heard(mode) {
                    tracing::info!(target: LOG_TARGET, mode, in_call = CALLS.in_call(), "audio mode read");
                }
            }
            Err(error) => tracing::warn!(target: LOG_TARGET, %error, "can't read the audio mode"),
        }
    }

    /// Asks the activity to report the mode on its main thread, the one writer while the listener is added: one JNI
    /// call, on each return to the foreground.
    fn report_mode() {
        // SAFETY: on SDL's thread; `reportAudioMode()V` takes no arguments and returns nothing.
        let asked = unsafe {
            on_activity(c"reportAudioMode", c"()V", |env, activity, method| {
                ((*(*env)).v1_1.CallVoidMethodA)(env, activity, method, std::ptr::null());
            })
        };
        match asked {
            Ok(()) => {
                tracing::info!(target: LOG_TARGET, "audio mode asked for on a return; the main thread reports it")
            }
            Err(error) => tracing::warn!(target: LOG_TARGET, %error, "can't ask for the audio mode"),
        }
    }

    /// SDL's JNI environment and a new local reference to the activity, which the caller releases.
    ///
    /// # Safety
    ///
    /// On SDL's thread.
    unsafe fn env_and_activity() -> Result<(*mut JNIEnv, jobject), String> {
        // SAFETY: on SDL's thread, as the caller promises.
        let env = unsafe { SDL_GetAndroidJNIEnv() }.cast::<JNIEnv>();
        if env.is_null() {
            return Err(format!("SDL has no JNI environment: {}", crate::sdl::last_error()));
        }
        // SAFETY: as above.
        let activity: jobject = unsafe { SDL_GetAndroidActivity() }.cast();
        if activity.is_null() {
            return Err(format!("SDL has no activity: {}", crate::sdl::last_error()));
        }
        Ok((env, activity))
    }

    /// Clears a pending Java exception, which the JVM's log describes: whether there was one.
    ///
    /// # Safety
    ///
    /// `env` is valid on this thread.
    unsafe fn caught(env: *mut JNIEnv) -> bool {
        // SAFETY: as the caller promises; the throwable is a local reference, released here.
        unsafe {
            let table = *env;
            let thrown = ((*table).v1_1.ExceptionOccurred)(env);
            if thrown.is_null() {
                return false;
            }
            ((*table).v1_1.ExceptionDescribe)(env);
            ((*table).v1_1.ExceptionClear)(env);
            ((*table).v1_1.DeleteLocalRef)(env, thrown);
            true
        }
    }

    /// Calls the activity's method `name` of `signature` through `call`, with its class's local references made
    /// and released here.
    ///
    /// # Safety
    ///
    /// On SDL's thread; `call` makes the call JNI documents for the method's signature.
    unsafe fn on_activity<T>(
        name: &CStr,
        signature: &CStr,
        call: impl FnOnce(*mut JNIEnv, jobject, jmethodID) -> T,
    ) -> Result<T, String> {
        // SAFETY: on SDL's thread, as the caller promises; the method ID is the activity's class's own, used on the
        // activity before either reference goes.
        unsafe {
            let (env, activity) = env_and_activity()?;
            let table = *env;
            let class = ((*table).v1_1.GetObjectClass)(env, activity);
            let method = ((*table).v1_1.GetMethodID)(env, class, name.as_ptr(), signature.as_ptr());
            let result = if caught(env) || method.is_null() {
                Err(format!("the activity has no {}", name.to_string_lossy()))
            } else {
                let result = call(env, activity, method);
                if caught(env) { Err(format!("{} threw", name.to_string_lossy())) } else { Ok(result) }
            };
            ((*table).v1_1.DeleteLocalRef)(env, class);
            ((*table).v1_1.DeleteLocalRef)(env, activity);
            result
        }
    }

    /// Gives `ndk-context` the app's VM and activity, as a global reference it keeps for the life
    /// of the process.
    fn set_context() -> Result<(), String> {
        // SAFETY: called on SDL's thread, where SDL's JNI environment is valid. The activity is a
        // new local reference, released here; the function table is the JVM's, and the calls below
        // are made as JNI documents them. `initialize_android_context` asserts it runs once, which
        // [`CONTEXT`] holds: it's the last thing here, so nothing that failed has called it.
        unsafe {
            let env = SDL_GetAndroidJNIEnv().cast::<JNIEnv>();
            if env.is_null() {
                return Err(format!("SDL has no JNI environment: {}", crate::sdl::last_error()));
            }
            let activity: jobject = SDL_GetAndroidActivity().cast();
            if activity.is_null() {
                return Err(format!("SDL has no activity: {}", crate::sdl::last_error()));
            }
            let table = *env;
            let mut vm: *mut JavaVM = std::ptr::null_mut();
            let got_vm = ((*table).v1_1.GetJavaVM)(env, &raw mut vm);
            let global = ((*table).v1_1.NewGlobalRef)(env, activity);
            ((*table).v1_1.DeleteLocalRef)(env, activity);
            if got_vm != JNI_OK || vm.is_null() || global.is_null() {
                return Err("the JVM gave no VM or reference for the activity".to_owned());
            }
            ndk_context::initialize_android_context(vm.cast(), global.cast());
        }
        Ok(())
    }

    pub(super) fn interrupted() -> bool {
        // No audio focus is taken (M6 U15): only a call interrupts, as on iOS.
        poll_mode();
        CALLS.in_call()
    }

    pub(super) fn activate() -> bool {
        // A call may have come and gone while the app was away, unheard: the mode is read once. With the listener the
        // main thread reports it, so a call the listener never heard (a callback dropped while the app was frozen)
        // can let the mix sound for a moment on a return, until that report lands and suspends it. Without, it's read
        // here, and counted as the poll's read, so the overdue poll doesn't read it again.
        if CALLS.listened() {
            report_mode();
        } else {
            // SAFETY: SDL_GetTicksNS has no preconditions.
            CALLS.read_made(unsafe { SDL_GetTicksNS() });
            read_mode();
        }
        true
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod imp {
    pub(super) fn prepare() -> Result<(), String> {
        Ok(())
    }

    pub(super) fn interrupted() -> bool {
        false
    }

    pub(super) fn activate() -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{RETRY_POLLS, Session, UntilDone};

    #[test]
    fn a_refused_session_remains_suspended_until_a_current_activation_succeeds() {
        let mut session = Session::default();
        let first = session.begin();
        assert!(!session.activated(first, false));
        for _ in 0..2 {
            for _ in 1..RETRY_POLLS {
                assert!(session.poll().is_none());
                assert!(session.interrupted && !session.restart);
            }
            let retry = session.poll().expect("try again");
            assert!(!session.activated(retry, false));
        }
        let attempt = session.begin();
        session.begin(); // A new interruption arrives during the OS call.
        assert!(!session.activated(attempt, true));
        assert!(session.interrupted && !session.restart);
        assert!((0..=RETRY_POLLS).all(|_| session.poll().is_none()));
        let end = session.begin();
        assert!(session.activated(end, true));
        assert!(!session.interrupted && session.restart);
        session.begin();
        assert!(!session.restart, "a later interruption takes precedence");
    }

    /// Android's context: a failure must stay one, since cpal panics opening a stream without it, and
    /// `ndk-context` asserts it's given once.
    #[test]
    fn work_that_failed_runs_again_and_says_so_and_work_that_worked_doesnt() {
        let work = UntilDone::new();
        let mut runs = 0;
        assert!(
            work.run(|| {
                runs += 1;
                Err("no activity".to_owned())
            })
            .is_err()
        );
        assert_eq!(
            work.run(|| {
                runs += 1;
                Err("still none".to_owned())
            }),
            Err("still none".to_owned())
        );
        assert_eq!(
            work.run(|| {
                runs += 1;
                Ok(())
            }),
            Ok(())
        );
        assert_eq!(
            work.run(|| {
                runs += 1;
                Err("never runs".to_owned())
            }),
            Ok(())
        );
        assert_eq!(runs, 3);
    }
}
