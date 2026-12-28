//! Android's ADPF performance hint session for the frame thread (spec §6.3, M4 T1): each frame tells
//! the OS how long its work took against the frame's budget, so the OS can raise the thread's clocks
//! before a frame misses, and lower them when frames finish early, which costs less heat than racing
//! and idling.
//!
//! The frame clock owns the session, since it owns frame pacing: it reports every frame it starts,
//! from the moment it lets the tick through to the end of the app's iteration, against the pacer's
//! budget (the target interval, else a refresh). That is wall time on the frame thread, as Google's
//! samples measure it, less the swapchain's waits (M4 T7): a frame bound by the GPU spends most of its
//! time waiting for a free swapchain image, and told that time, the session would read the frame as
//! long and raise the CPU's clocks for nothing, which is heat on a device that may be trying to cool.
//! `sapphire_rhi`'s surface times its acquire and present into `sapphire_core::frame_waits`, and the
//! frame clock leaves them out.
//!
//! The session names the frame thread and the job system's compute workers (M6 J3): the frame thread's
//! wall time covers the work it waits for on them (its encoders, animation, culling), and the OS raises
//! only the threads a session names, so a worker left out records its share of a frame at whatever its
//! core idles at. Each compute worker records its thread as it starts (`workers.rs`), and the job system
//! starts every worker before the app's platform runs, so a session started on the first frame names them
//! all, with no later `setThreads` (API 34) to keep up with. Where no worker recorded one (an app that
//! gave the pools no start hooks, or the sandbox's `--worker-class off`) the session names the frame
//! thread alone, as before. The IO and compile workers stay out: no frame waits on them, and raising
//! their clocks is heat.
//!
//! `APerformanceHint_*` came in Android 13 (API 33), past the app's minimum (29), so it is resolved
//! at run time, as the thermal manager and the choreographer's newer calls are. The session starts
//! on the first frame with a budget, for the thread that runs it and the workers; a session the OS
//! refuses (one naming a thread it won't take, say) is tried once more for the frame thread alone, both
//! logged, and only a refusal of that fails for the run, as before. Elsewhere there is none to start. Some devices
//! have the calls and no sessions behind them: a Galaxy S10e on Android 12, whose OS has them a version before the
//! NDK does, refuses every session and answers -1 for the update rate it prefers. Asked for when a
//! session is refused, such a rate says that the device has none, which is no failure.

use std::time::Duration;

/// The frame thread's hint session, where the OS has them.
#[derive(Debug)]
pub(crate) struct HintSession(imp::Session);

impl HintSession {
    pub fn new() -> Self {
        Self(imp::Session::new())
    }

    /// One frame's work took `actual` against `budget`. The first call starts the session, for the
    /// calling thread, which must be the frame thread.
    pub fn report(&mut self, budget: Duration, actual: Duration) {
        self.0.report(nanos(budget), nanos(actual));
    }

    /// Whether the session is live: `None` where the OS or the device has no hint sessions.
    pub fn live(&self) -> Option<bool> {
        self.0.live()
    }

    /// The threads the live session names, the frame thread among them: 0 while none is live.
    pub fn threads(&self) -> u32 {
        self.0.threads()
    }
}

/// A duration in the NDK's nanoseconds, which must be positive: at least 1.
fn nanos(duration: Duration) -> i64 {
    i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX).max(1)
}

#[cfg(target_os = "android")]
mod imp {
    use std::ffi::{CStr, c_int, c_void};
    use std::mem;
    use std::ptr::NonNull;
    use std::sync::OnceLock;

    use crate::LOG_TARGET;
    use crate::workers::{MOST_FRAME_WORKERS, frame_workers};

    type GetManager = unsafe extern "C" fn() -> *mut c_void;
    type PreferredRate = unsafe extern "C" fn(manager: *mut c_void) -> i64;
    type CreateSession =
        unsafe extern "C" fn(manager: *mut c_void, tids: *const i32, size: usize, target: i64) -> *mut c_void;
    type UpdateTarget = unsafe extern "C" fn(session: *mut c_void, nanos: i64) -> c_int;
    type ReportActual = unsafe extern "C" fn(session: *mut c_void, nanos: i64) -> c_int;
    type CloseSession = unsafe extern "C" fn(session: *mut c_void);

    /// `performance_hint.h`'s calls (API 33), where the device has them all.
    struct Api {
        get_manager: GetManager,
        preferred_rate: PreferredRate,
        create_session: CreateSession,
        update_target: UpdateTarget,
        report_actual: ReportActual,
        close_session: CloseSession,
    }

    fn api() -> Option<&'static Api> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(|| {
            // SAFETY: libandroid.so is a system library the app already links against (dlopen only
            // takes another reference to it), and the handle is never closed.
            let library = NonNull::new(unsafe { libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW) })?;
            // SAFETY: `library` is a live handle and `name` a C string.
            let symbol = |name: &CStr| NonNull::new(unsafe { libc::dlsym(library.as_ptr(), name.as_ptr()) });
            let get_manager = symbol(c"APerformanceHint_getManager")?;
            let preferred_rate = symbol(c"APerformanceHint_getPreferredUpdateRateNanos")?;
            let create_session = symbol(c"APerformanceHint_createSession")?;
            let update_target = symbol(c"APerformanceHint_updateTargetWorkDuration")?;
            let report_actual = symbol(c"APerformanceHint_reportActualWorkDuration")?;
            let close_session = symbol(c"APerformanceHint_closeSession")?;
            // SAFETY: a function symbol's address is the function, and the NDK declares these six
            // with exactly these signatures (`performance_hint.h`; `size_t` is `usize`), which
            // Android 12's own library, a version before the NDK's, has too.
            Some(unsafe {
                Api {
                    get_manager: mem::transmute::<*mut c_void, GetManager>(get_manager.as_ptr()),
                    preferred_rate: mem::transmute::<*mut c_void, PreferredRate>(preferred_rate.as_ptr()),
                    create_session: mem::transmute::<*mut c_void, CreateSession>(create_session.as_ptr()),
                    update_target: mem::transmute::<*mut c_void, UpdateTarget>(update_target.as_ptr()),
                    report_actual: mem::transmute::<*mut c_void, ReportActual>(report_actual.as_ptr()),
                    close_session: mem::transmute::<*mut c_void, CloseSession>(close_session.as_ptr()),
                }
            })
        })
        .as_ref()
    }

    #[derive(Debug)]
    pub(super) enum Session {
        /// The OS has no hint sessions (before Android 13), or the device none behind its calls.
        Absent,
        /// Not started: no frame has been reported yet.
        Idle,
        Live {
            session: NonNull<c_void>,
            /// The budget the session was last given, in nanoseconds.
            budget: i64,
            /// The threads it names: the frame thread and the compute workers.
            threads: u32,
        },
        /// The OS refused a session or a call: no more are tried this run.
        Failed,
    }

    impl Session {
        pub fn new() -> Self {
            if api().is_some() { Self::Idle } else { Self::Absent }
        }

        pub fn report(&mut self, budget: i64, actual: i64) {
            let Some(api) = api() else { return };
            match *self {
                Self::Absent | Self::Failed => {}
                Self::Idle => *self = start(api, budget),
                Self::Live { session, budget: ref mut given, .. } => {
                    if *given != budget {
                        // SAFETY: the session is live (only dropping this state closes it), and only
                        // its thread calls it, as `performance_hint.h` asks.
                        let status = unsafe { (api.update_target)(session.as_ptr(), budget) };
                        if status != 0 {
                            return self.fail("APerformanceHint_updateTargetWorkDuration", status);
                        }
                        *given = budget;
                    }
                    // SAFETY: as above; `actual` is positive.
                    let status = unsafe { (api.report_actual)(session.as_ptr(), actual) };
                    if status != 0 {
                        self.fail("APerformanceHint_reportActualWorkDuration", status);
                    }
                }
            }
        }

        pub fn live(&self) -> Option<bool> {
            match self {
                Self::Absent => None,
                Self::Live { .. } => Some(true),
                Self::Idle | Self::Failed => Some(false),
            }
        }

        pub fn threads(&self) -> u32 {
            match *self {
                Self::Live { threads, .. } => threads,
                Self::Absent | Self::Idle | Self::Failed => 0,
            }
        }

        /// A call failed (EPIPE: the system service went away): closes the session (dropping the live
        /// state does) for the rest of the run.
        fn fail(&mut self, call: &str, status: c_int) {
            tracing::warn!(target: LOG_TARGET, call, status, "the ADPF hint session failed; closing it");
            *self = Self::Failed;
        }
    }

    /// A session for the calling thread and the compute workers that recorded theirs, at `budget`.
    fn start(api: &Api, budget: i64) -> Session {
        // SAFETY: no arguments and no preconditions; null on failure.
        let Some(manager) = NonNull::new(unsafe { (api.get_manager)() }) else {
            tracing::warn!(target: LOG_TARGET, "no ADPF hint manager");
            return Session::Failed;
        };
        // SAFETY: no preconditions; Android's thread IDs fit `pid_t`, which is `i32`.
        let frame = unsafe { libc::gettid() };
        let mut workers = [0; MOST_FRAME_WORKERS];
        let worker_count = frame_workers(&mut workers);
        let mut threads = [0; 1 + MOST_FRAME_WORKERS];
        threads[0] = frame;
        threads[1..=worker_count].copy_from_slice(&workers[..worker_count]);
        // A session naming the workers that the OS refuses (one over its size, or a thread it won't take) is
        // tried once more for the frame thread alone, the session M4 T7 proved, so the frame keeps its clocks.
        let tries = [1 + worker_count, 1];
        // With no workers recorded, the first try is the frame thread alone.
        for &named in &tries[usize::from(worker_count == 0)..] {
            // SAFETY: the manager is the process's, never released; `threads` holds at least `named` thread IDs,
            // each this process's (the frame thread's and its own workers'), and the budget is positive.
            let made = unsafe { (api.create_session)(manager.as_ptr(), threads.as_ptr(), named, budget) };
            let Some(session) = NonNull::new(made) else {
                // SAFETY: the manager is the process's, never released.
                let rate = unsafe { (api.preferred_rate)(manager.as_ptr()) };
                if rate <= 0 {
                    tracing::info!(target: LOG_TARGET, rate, "the device has no ADPF hint sessions");
                    return Session::Absent;
                }
                tracing::warn!(
                    target: LOG_TARGET,
                    thread = frame,
                    threads = named,
                    "the OS refused an ADPF hint session"
                );
                continue;
            };
            let threads = u32::try_from(named).unwrap_or(u32::MAX);
            tracing::info!(
                target: LOG_TARGET,
                thread = frame,
                threads,
                workers = named - 1,
                budget_ns = budget,
                "ADPF hint session started for the frame thread and its compute workers"
            );
            return Session::Live { session, budget, threads };
        }
        Session::Failed
    }

    impl Drop for Session {
        fn drop(&mut self) {
            if let (Self::Live { session, .. }, Some(api)) = (&*self, api()) {
                // SAFETY: the session is live, and the frame clock that owns it is dropped on the frame
                // thread (the platform never leaves it).
                unsafe { (api.close_session)(session.as_ptr()) };
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    /// No OS here has hint sessions.
    #[derive(Debug)]
    pub(super) struct Session;

    impl Session {
        pub fn new() -> Self {
            Self
        }

        pub fn report(&mut self, _budget: i64, _actual: i64) {}

        pub fn live(&self) -> Option<bool> {
            None
        }

        pub fn threads(&self) -> u32 {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_reach_the_ndk_positive() {
        assert_eq!(nanos(Duration::ZERO), 1, "the NDK refuses a duration that isn't positive");
        assert_eq!(nanos(Duration::from_micros(16_667)), 16_667_000);
        assert_eq!(nanos(Duration::MAX), i64::MAX);
    }

    #[test]
    fn hint_sessions_are_absent_where_the_os_has_none() {
        let mut session = HintSession::new();
        session.report(Duration::from_millis(16), Duration::from_millis(9));
        if cfg!(target_os = "android") {
            // Whether there is one depends on the device.
            assert_eq!(session.threads() > 0, session.live() == Some(true));
        } else {
            assert_eq!(session.live(), None);
            assert_eq!(session.threads(), 0);
        }
    }
}
