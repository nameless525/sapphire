//! The job system's workers and the audio-IO worker as the OS sees them (M6 J3): the class each kind is scheduled
//! in, and which of them Android's hint session names beside the frame thread.
//!
//! `sapphire_jobs` sits beside this crate, not above it, so it can't call here: it runs a start hook an app
//! gives it first on each worker, and the app's hook calls [`start_worker`] with the worker's kind. That sets the
//! kind's class ([`WorkerKind::class`], through [`set_thread_class`]: where the OS has classes, macOS and iOS),
//! counts it, and records a frame worker's thread for the hint session (`hint.rs`: Android, where a thread is
//! named by its ID). The record is a fixed table, so a worker's start allocates nothing; a session started on
//! the first frame with a budget, after the job system has started every worker, names them all.
//!
//! | Kind | Pool | Class | Hint session |
//! |---|---|---|---|
//! | [`WorkerKind::Frame`] | compute: work a frame waits on | user-interactive, as the frame thread of an app the user started | named |
//! | [`WorkerKind::Io`] | async compute: decodes, IO and other long-running tasks | default | not named |
//! | [`WorkerKind::Compile`] | warm-up: pipeline compiles no frame waits on | default | not named |
//! | [`WorkerKind::Stream`] | none: `sapphire_audio`'s audio-IO worker, refilling streamed sounds' rings (M6 U8a) | default | not named |
//!
//! On macOS a thread nothing classed runs at the default class whatever the class of the thread that started it
//! (M5 X3), so before this a frame's encoders recorded on threads the scheduler ranks below the frame thread it
//! waits on, and moves to an efficiency core sooner. The IO and compile workers stay at the default class, where
//! they ran before: at utility (the M6 plan's first choice) a busy machine starved them behind its other work,
//! and a load screen, a boot and a texture's stream wait on them. On this Mac at a load of about 20, M6 J3's
//! `zero_hitches` decoded its title's sounds in 3.0 s with them at utility, failing the lane, and in 88 ms at
//! default; M5 X3 measured a warm-up pool at utility booting slower on a quieter machine. The audio-IO worker
//! stays at default for the same reason: its rings hold 171 ms. It counts as its own kind, apart from the pools.

use std::sync::atomic::{AtomicI32, AtomicU32, AtomicUsize, Ordering};

use crate::cores::{ThreadClass, set_thread_class};

/// What a worker does, which decides its class and whether the hint session hears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkerKind {
    /// The compute pool's: the frame's own work (animation, culling, its encoders), which a frame waits on.
    Frame,
    /// The async compute pool's: decodes the IO thread starts, and other work spanning frames.
    Io,
    /// The warm-up pool's: pipeline compiles that no frame waits on.
    Compile,
    /// The audio-IO worker's (`sapphire_audio`, M6 U8a), which the stage starts through `set_stream_start`: no
    /// pool's, so its count stands apart from theirs.
    Stream,
}

/// How many kinds of worker there are.
const KINDS: usize = 4;

impl WorkerKind {
    pub const ALL: [Self; KINDS] = [Self::Frame, Self::Io, Self::Compile, Self::Stream];

    /// The class a worker of this kind asks for.
    #[must_use]
    pub fn class(self) -> ThreadClass {
        match self {
            Self::Frame => ThreadClass::UserInteractive,
            Self::Io | Self::Compile | Self::Stream => ThreadClass::Default,
        }
    }

    /// The kind's name in a log.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Frame => "frame",
            Self::Io => "io",
            Self::Compile => "compile",
            Self::Stream => "stream",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Workers that started through [`start_worker`] by kind, and those whose class took (rule R9): what an app logs
/// once the job system has started, and the dev overlay shows. Where the OS has no classes none take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkerClasses {
    /// By [`WorkerKind`], in [`WorkerKind::ALL`]'s order.
    pub started: [u32; KINDS],
    pub classed: [u32; KINDS],
}

impl WorkerClasses {
    /// Workers of `kind` that started, and those whose class took.
    #[must_use]
    pub fn of(&self, kind: WorkerKind) -> (u32, u32) {
        (self.started[kind.index()], self.classed[kind.index()])
    }
}

impl std::fmt::Display for WorkerClasses {
    /// `frame 9 of 9 user-interactive, io 2 of 2 default, compile 9 of 9 default, stream 1 of 1 default`: the
    /// workers whose class took of those that started, by kind.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (at, kind) in WorkerKind::ALL.into_iter().enumerate() {
            let (started, classed) = self.of(kind);
            let comma = if at == 0 { "" } else { ", " };
            write!(f, "{comma}{} {classed} of {started} {}", kind.name(), kind.class().name())?;
        }
        Ok(())
    }
}

static STARTED: [AtomicU32; KINDS] = [const { AtomicU32::new(0) }; KINDS];
static CLASSED: [AtomicU32; KINDS] = [const { AtomicU32::new(0) }; KINDS];

/// Run first on each of a job system's workers as it starts, from an app's start hook, and on the audio-IO
/// worker: asks for `kind`'s class, counts the worker, and records a frame worker's thread for Android's hint
/// session. Allocates nothing.
pub fn start_worker(kind: WorkerKind) {
    STARTED[kind.index()].fetch_add(1, Ordering::Relaxed);
    if set_thread_class(kind.class()) {
        CLASSED[kind.index()].fetch_add(1, Ordering::Relaxed);
    }
    if kind == WorkerKind::Frame {
        os::record_frame_worker();
    }
}

/// The workers started so far by kind, and those whose class took.
#[must_use]
pub fn worker_classes() -> WorkerClasses {
    let read = |counts: &[AtomicU32; KINDS]| counts.each_ref().map(|count| count.load(Ordering::Relaxed));
    WorkerClasses { started: read(&STARTED), classed: read(&CLASSED) }
}

/// The most frame workers the hint session names: the desktop pool's most (`sapphire_jobs`), far past a phone's.
/// One started past them is counted, and left out of the session.
pub(crate) const MOST_FRAME_WORKERS: usize = 16;

/// Thread IDs recorded as threads start, in a fixed table: what Android's hint session names. Its logic is the
/// same everywhere, so it is tested everywhere; only Android records into its table of compute workers.
#[cfg_attr(
    not(any(target_os = "android", test)),
    expect(dead_code, reason = "only Android's hint session names threads; the table is tested everywhere")
)]
pub(crate) struct ThreadTable {
    tids: [AtomicI32; MOST_FRAME_WORKERS],
    /// Slots taken: past the table's length, a thread that found it full.
    taken: AtomicUsize,
}

#[cfg_attr(
    not(any(target_os = "android", test)),
    expect(dead_code, reason = "only Android's hint session names threads; the table is tested everywhere")
)]
impl ThreadTable {
    pub(crate) const fn new() -> Self {
        Self { tids: [const { AtomicI32::new(0) }; MOST_FRAME_WORKERS], taken: AtomicUsize::new(0) }
    }

    /// Takes the next slot for `tid` (positive), or none once the table is full.
    pub(crate) fn record(&self, tid: i32) {
        let slot = self.taken.fetch_add(1, Ordering::AcqRel);
        if let Some(at) = self.tids.get(slot) {
            at.store(tid, Ordering::Release);
        }
    }

    /// Fills `into` with the thread IDs recorded, and says how many: a slot taken but not yet written (a thread
    /// starting this moment) is left out.
    pub(crate) fn read(&self, into: &mut [i32; MOST_FRAME_WORKERS]) -> usize {
        let taken = self.taken.load(Ordering::Acquire).min(MOST_FRAME_WORKERS);
        let mut count = 0;
        for tid in &self.tids[..taken] {
            let tid = tid.load(Ordering::Acquire);
            if tid > 0 {
                into[count] = tid;
                count += 1;
            }
        }
        count
    }
}

/// The compute workers' thread IDs, for Android's hint session.
#[cfg(target_os = "android")]
static FRAME_WORKERS: ThreadTable = ThreadTable::new();

/// Fills `into` with the compute workers recorded so far, and says how many.
#[cfg(target_os = "android")]
pub(crate) fn frame_workers(into: &mut [i32; MOST_FRAME_WORKERS]) -> usize {
    FRAME_WORKERS.read(into)
}

#[cfg(target_os = "android")]
mod os {
    pub(super) fn record_frame_worker() {
        // SAFETY: no preconditions; Android's thread IDs fit `pid_t`, which is `i32`.
        super::FRAME_WORKERS.record(unsafe { libc::gettid() });
    }
}

#[cfg(not(target_os = "android"))]
mod os {
    /// No hint session here names threads.
    pub(super) fn record_frame_worker() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worker's start counts it by kind and asks for the kind's class, which it then has where the OS has
    /// classes (macOS and iOS); elsewhere it counts it unclassed. On Android a frame worker's start would leave
    /// this test's thread, gone once it ends, in the hint session's table, so the frame kind is left out there.
    #[test]
    fn a_workers_start_takes_its_kinds_class_and_counts_it() {
        let kinds = WorkerKind::ALL.into_iter();
        for kind in kinds.filter(|kind| !(cfg!(target_os = "android") && *kind == WorkerKind::Frame)) {
            let before = worker_classes().of(kind);
            let class = std::thread::spawn(move || {
                start_worker(kind);
                crate::cores::thread_class()
            })
            .join()
            .unwrap();
            let after = worker_classes().of(kind);
            assert!(after.0 > before.0, "{kind:?} counted no start");
            if class.is_some() {
                assert_eq!(class, Some(kind.class()), "{kind:?}");
                assert!(after.1 > before.1, "{kind:?} counted no class");
            } else {
                assert_eq!(after.1, before.1, "{kind:?} counted a class where the OS has none");
            }
        }
        assert_eq!(WorkerKind::Frame.class(), ThreadClass::UserInteractive);
        assert_eq!(WorkerKind::Io.class(), ThreadClass::Default);
        assert_eq!(WorkerKind::Compile.class(), ThreadClass::Default);
        assert_eq!(WorkerKind::Stream.class(), ThreadClass::Default);
    }

    /// The thread table keeps what it's given in order, skips a slot taken but not yet written, and drops what
    /// comes past its length.
    #[test]
    fn the_thread_table_reads_what_was_recorded() {
        let table = ThreadTable::new();
        let mut into = [0; MOST_FRAME_WORKERS];
        assert_eq!(table.read(&mut into), 0);
        table.record(101);
        table.record(102);
        // A thread that has taken its slot and not yet written it.
        table.taken.fetch_add(1, Ordering::AcqRel);
        table.record(104);
        assert_eq!(table.read(&mut into), 3);
        assert_eq!(into[..3], [101, 102, 104]);
        for tid in 200..230 {
            table.record(tid);
        }
        assert_eq!(
            table.read(&mut into),
            MOST_FRAME_WORKERS - 1,
            "the unwritten slot stays out, the rest fill"
        );
        assert_eq!(into[MOST_FRAME_WORKERS - 2], 200 + 11);
    }

    #[test]
    fn the_counts_read_by_kind() {
        let classes = WorkerClasses { started: [9, 2, 9, 1], classed: [9, 2, 0, 1] };
        assert_eq!(
            classes.to_string(),
            "frame 9 of 9 user-interactive, io 2 of 2 default, compile 0 of 9 default, stream 1 of 1 default"
        );
    }
}
