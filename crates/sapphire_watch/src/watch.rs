//! [`FileWatcher`]: directories watched for changed files, debounced.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::LOG_TARGET;
#[cfg(all(test, feature = "notify"))]
pub(crate) use backend::Script;

/// A watched directory, from [`FileWatcher::watch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WatchId(usize);

/// A file that changed in a watched directory: created, written, removed, or renamed from or to
/// its name. A directory watched again or rescanned after lost events reports all its
/// previous and current names. Whoever reads the file finds out which.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Changed {
    pub watch: WatchId,
    pub name: OsString,
}

/// What changed since the last [`FileWatcher::poll`].
#[derive(Clone, Copy, Debug)]
pub struct WatchEvents<'a> {
    /// Each changed file once, in the order first seen.
    pub changed: &'a [Changed],
    /// Directories watched again after disappearance or replacement, even when now empty.
    pub reattached: &'a [WatchId],
    /// The backend's errors: lost events, a watched directory gone.
    pub errors: &'a [String],
}

/// Why a watch couldn't start.
#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    #[error(
        "this build has no file-watching backend (sapphire_watch's `notify` feature, which apps \
         turn on for desktop targets)"
    )]
    Unsupported,
    #[error("can't watch {path:?}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("watching {path:?} failed: {message}")]
    Backend { path: PathBuf, message: String },
}

/// The longest a file written without pause waits to be reported: [`FileWatcher`] reports it
/// this long after its first change, quiet or not (DT-006). Twenty debounce times at
/// [`crate::DEBOUNCE`], several times longer than an editor's save or a cook's write of a pack.
pub(crate) const MAX_WAIT: Duration = Duration::from_secs(2);

/// How often [`FileWatcher::poll`] looks at the watched directories themselves, since a backend
/// may not say that one went.
const CHECK_DIRS_EVERY: Duration = Duration::from_secs(1);

/// Watches directories, not recursively, for files that change, through `notify` 8.2 and a
/// trailing-edge debounce per file: a file is reported once it has been quiet for the debounce
/// time, so an editor's save or a cook's write to a temporary file and rename into place comes
/// out as one change per name, and changes to other files never hold it back. A file written
/// without pause is still reported every two seconds (`MAX_WAIT`). Files that come due
/// together are reported together; a cook's packs, written one after another, may come in
/// separate reports. Errors, and the platform saying it dropped events, are reported at once.
/// The debounce runs on a thread of its own that blocks while nothing waits to be reported;
/// [`Self::poll`] collects what it reported, and allocates nothing while nothing changed.
///
/// A watched directory that goes is reported once, as an error naming it (review DV-12). Backends
/// treat that differently: inotify reports it and drops the watch, Windows' drops the watch and
/// reports nothing, and FSEvents goes on watching the path. So [`Self::poll`] looks at each
/// directory every second, and at once when an event names one. When one is back, or is another
/// directory made under the same name, it is watched again and every file in it is reported as
/// changed, since nothing watched it meanwhile.
pub struct FileWatcher {
    backend: backend::Backend,
    /// Watched directories, canonical, by [`WatchId`].
    dirs: Vec<PathBuf>,
    /// What was last found of each of `dirs`.
    states: Vec<DirState>,
    changed: Vec<Changed>,
    reattached: Vec<WatchId>,
    errors: Vec<String>,
    /// When to look at the directories next, on the backend's clock.
    next_check: Duration,
}

/// What [`FileWatcher::poll`] last found of a watched directory.
#[derive(Debug, Default)]
struct DirState {
    identity: DirIdentity,
    /// Before a rescan, the old names are the only record of files now gone.
    files: BTreeSet<OsString>,
    /// A removal or rename can invalidate a watch even if the filesystem reuses its timestamps and inode.
    replaced: bool,
    /// An event named it since the last look.
    named: bool,
    /// Why it isn't being watched, as last reported, so it is reported once.
    problem: Option<String>,
}

/// What the periodic check can compare even if the platform dropped an event.
#[derive(Debug, Default, PartialEq, Eq)]
struct DirIdentity {
    created: Option<SystemTime>,
    #[cfg(unix)]
    node: (u64, u64),
}

impl DirIdentity {
    fn of(metadata: &std::fs::Metadata) -> Self {
        Self {
            created: metadata.created().ok(),
            #[cfg(unix)]
            node: {
                use std::os::unix::fs::MetadataExt;
                (metadata.dev(), metadata.ino())
            },
        }
    }
}

fn file_names(dir: &Path) -> std::io::Result<BTreeSet<OsString>> {
    std::fs::read_dir(dir)?.map(|entry| entry.map(|entry| entry.file_name())).collect()
}

impl DirState {
    /// Reports `problem`, unless it is the one reported last.
    fn report(&mut self, problem: String, errors: &mut Vec<String>) {
        if self.problem.as_ref() != Some(&problem) {
            errors.push(problem.clone());
            self.problem = Some(problem);
        }
    }
}

impl std::fmt::Debug for FileWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileWatcher").field("dirs", &self.dirs).finish_non_exhaustive()
    }
}

impl FileWatcher {
    /// A watcher that reports a file once it has been quiet for `debounce`, or two seconds (or
    /// `debounce`, if longer) after it first changed if it never is. Fails with
    /// [`WatchError::Unsupported`] in builds without the backend.
    pub fn new(debounce: Duration) -> Result<Self, WatchError> {
        Ok(Self::with_backend(backend::Backend::new(debounce, MAX_WAIT.max(debounce))?))
    }

    /// A watcher whose events and time are a test's [`Script`], with another longest wait.
    #[cfg(all(test, feature = "notify"))]
    pub(crate) fn scripted(debounce: Duration, max_wait: Duration) -> (Self, Script) {
        let script = Script::new(debounce, max_wait.max(debounce));
        (Self::with_backend(backend::Backend::Scripted(script.clone())), script)
    }

    fn with_backend(backend: backend::Backend) -> Self {
        Self {
            backend,
            dirs: Vec::new(),
            states: Vec::new(),
            changed: Vec::new(),
            reattached: Vec::new(),
            errors: Vec::new(),
            next_check: CHECK_DIRS_EVERY,
        }
    }

    /// Watches the files in directory `dir`, not its subdirectories. A directory watched already
    /// keeps its ID.
    pub fn watch(&mut self, dir: &Path) -> Result<WatchId, WatchError> {
        // Events name canonical paths on some platforms (FSEvents resolves symbolic links such
        // as macOS's /var), so directories are compared canonical.
        let dir =
            std::fs::canonicalize(dir).map_err(|source| WatchError::Io { path: dir.to_owned(), source })?;
        if let Some(index) = self.dirs.iter().position(|watched| *watched == dir) {
            return Ok(WatchId(index));
        }
        let metadata =
            std::fs::metadata(&dir).map_err(|source| WatchError::Io { path: dir.clone(), source })?;
        self.backend.watch(&dir).map_err(|message| WatchError::Backend { path: dir.clone(), message })?;
        tracing::debug!(target: LOG_TARGET, dir = %dir.display(), "watching");
        let files = file_names(&dir).map_err(|source| {
            self.backend.unwatch(&dir);
            WatchError::Io { path: dir.clone(), source }
        })?;
        let state = DirState { identity: DirIdentity::of(&metadata), files, ..DirState::default() };
        if let Some(index) = self.dirs.iter().position(|dir| dir.as_os_str().is_empty()) {
            self.dirs[index] = dir;
            self.states[index] = state;
            return Ok(WatchId(index));
        }
        self.states.push(state);
        self.dirs.push(dir);
        Ok(WatchId(self.dirs.len() - 1))
    }

    /// Stop watching directories no longer used. Discarded IDs are invalid and may be
    /// reused. IDs retained by another subscriber stay unchanged.
    pub fn retain(&mut self, mut keep: impl FnMut(WatchId) -> bool) {
        for (index, dir) in self.dirs.iter_mut().enumerate() {
            if !dir.as_os_str().is_empty() && !keep(WatchId(index)) {
                self.backend.unwatch(dir);
                // Canonical paths are never empty. Stale backend events still name
                // their old path, so they cannot target a different replacement.
                *dir = PathBuf::new();
                self.states[index] = DirState::default();
            }
        }
    }

    /// The directory `watch` is, canonical.
    pub fn dir(&self, watch: WatchId) -> &Path {
        &self.dirs[watch.0]
    }

    /// What changed since the last poll.
    pub fn poll(&mut self) -> WatchEvents<'_> {
        self.changed.clear();
        self.reattached.clear();
        self.errors.clear();
        let (dirs, states) = (&self.dirs, &mut self.states);
        let (changed, errors) = (&mut self.changed, &mut self.errors);
        let mut named = false;
        let mut seen = BTreeSet::new();
        self.backend.drain(
            |(path, replaced)| {
                if let Some(index) = dirs.iter().position(|dir| *dir == path) {
                    states[index].named = true;
                    states[index].replaced |= replaced;
                    named = true;
                } else if let Some(path) = locate(dirs, &path)
                    && seen.insert(path.clone())
                {
                    let index = path.watch.0;
                    if matches!(dirs[index].join(&path.name).try_exists(), Ok(false)) {
                        states[index].files.remove(&path.name);
                    } else {
                        states[index].files.insert(path.name.clone());
                    }
                    changed.push(path);
                }
            },
            |error| errors.push(error),
        );
        let now = self.backend.now();
        // A backend error can mean events were lost, including an overflow with
        // no path. Recover all subscriptions before the next ordinary poll.
        let rescan = !errors.is_empty();
        if named || rescan || now >= self.next_check {
            self.next_check = now.saturating_add(CHECK_DIRS_EVERY);
            self.check_dirs(rescan, &mut seen);
        }
        WatchEvents { changed: &self.changed, reattached: &self.reattached, errors: &self.errors }
    }

    /// Looks at each watched directory: reports those gone, and watches again those back or made
    /// again, reporting every file in them.
    fn check_dirs(&mut self, rescan: bool, seen: &mut BTreeSet<Changed>) {
        for (index, (dir, state)) in self.dirs.iter().zip(&mut self.states).enumerate() {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let named = std::mem::take(&mut state.named);
            let Some(metadata) = std::fs::metadata(dir).ok().filter(std::fs::Metadata::is_dir) else {
                let problem = format!("the watched directory {} is gone", dir.display());
                state.report(problem, &mut self.errors);
                continue;
            };
            let identity = DirIdentity::of(&metadata);
            let uncertain = named && identity.created.is_none() && !cfg!(unix);
            let watch = WatchId(index);
            if state.replaced || uncertain || identity != state.identity || state.problem.is_some() {
                self.backend.unwatch(dir);
                if let Err(message) = self.backend.watch(dir) {
                    let problem = format!("can't watch {} again: {message}", dir.display());
                    state.report(problem, &mut self.errors);
                    continue;
                }
                tracing::info!(target: LOG_TARGET, dir = %dir.display(), "watching again");
                state.identity = identity;
                state.replaced = false;
                self.reattached.push(watch);
            } else if !rescan {
                continue;
            }
            // Even same-size writes can keep the timestamp. Reconcile the union
            // of the previous and current names so deletions are reported too.
            match file_names(dir) {
                Ok(files) => {
                    for name in state.files.union(&files) {
                        let file = Changed { watch, name: name.clone() };
                        if seen.insert(file.clone()) {
                            self.changed.push(file);
                        }
                    }
                    state.files = files;
                    state.problem = None;
                }
                Err(error) => {
                    state.report(format!("can't read {}: {error}", dir.display()), &mut self.errors)
                }
            }
        }
    }
}

/// The directory of `dirs` that `path` is directly in, and its name there.
fn locate(dirs: &[PathBuf], path: &Path) -> Option<Changed> {
    let (parent, name) = (path.parent()?, path.file_name()?);
    // A file's directory is still there when the file is gone; canonical, as `watch` keeps them.
    let parent = std::fs::canonicalize(parent).ok()?;
    let index = dirs.iter().position(|dir| *dir == parent)?;
    Some(Changed { watch: WatchId(index), name: name.to_owned() })
}

#[cfg(feature = "notify")]
mod backend {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
    use std::time::Duration;

    use notify::event::{AccessKind, AccessMode};
    use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
    use sapphire_time::Stopwatch;

    use super::WatchError;

    // Never stall a platform callback. If edits outrun the bounded queues,
    // recover by scanning rather than storing every event until the next frame.
    const MAX_PENDING: usize = 8192;
    const MAX_REPORTS: usize = 8;

    /// What the debounce thread sends: paths that came due together, or errors.
    pub(super) enum Report {
        Changed(Vec<(PathBuf, bool)>),
        Errors(Vec<String>),
    }

    impl Report {
        fn deliver(self, changed: &mut impl FnMut((PathBuf, bool)), error: &mut impl FnMut(String)) {
            match self {
                Self::Changed(paths) => paths.into_iter().for_each(changed),
                Self::Errors(errors) => errors.into_iter().for_each(error),
            }
        }
    }

    pub(super) enum Backend {
        /// `notify`'s recommended watcher for the platform (FSEvents, inotify,
        /// ReadDirectoryChangesW), whose events a thread of its own debounces into reports, and
        /// the clock [`super::FileWatcher`] looks at its directories by.
        Notify {
            watcher: RecommendedWatcher,
            reports: Receiver<Report>,
            clock: Stopwatch,
            overflow: Arc<AtomicBool>,
        },
        /// A test's events, at a test's times.
        #[cfg(test)]
        Scripted(Script),
    }

    impl Backend {
        pub(super) fn new(debounce: Duration, max_wait: Duration) -> Result<Self, WatchError> {
            let backend_error = |message: String| WatchError::Backend { path: PathBuf::new(), message };
            let (events, received) = mpsc::sync_channel(MAX_PENDING);
            let (sender, reports) = mpsc::sync_channel(MAX_REPORTS);
            let overflow = Arc::new(AtomicBool::new(false));
            let dropped = overflow.clone();
            let watcher = notify::recommended_watcher(move |event| {
                if let Err(TrySendError::Full(_)) = events.try_send(event) {
                    dropped.store(true, Ordering::Release);
                }
            })
            .map_err(|error| backend_error(error.to_string()))?;
            let debounce = Debounce::new(debounce, max_wait);
            std::thread::Builder::new()
                .name("sapphire-hot-reload".into())
                .spawn(move || debounce_events(&received, debounce, &sender))
                .map_err(|error| backend_error(error.to_string()))?;
            Ok(Self::Notify { watcher, reports, clock: Stopwatch::start(), overflow })
        }

        /// The time since the backend began.
        pub(super) fn now(&self) -> Duration {
            match self {
                Self::Notify { clock, .. } => clock.elapsed(),
                #[cfg(test)]
                Self::Scripted(script) => script.now(),
            }
        }

        pub(super) fn watch(&mut self, dir: &Path) -> Result<(), String> {
            match self {
                Self::Notify { watcher, .. } => {
                    watcher.watch(dir, RecursiveMode::NonRecursive).map_err(|error| error.to_string())
                }
                #[cfg(test)]
                Self::Scripted(script) => {
                    script.lock().calls.push((dir.to_owned(), true));
                    Ok(())
                }
            }
        }

        /// Stops watching `dir`, if it still is: a backend may have stopped by itself when the
        /// directory went, which is the only way this fails.
        pub(super) fn unwatch(&mut self, dir: &Path) {
            match self {
                Self::Notify { watcher, .. } => {
                    let _ = watcher.unwatch(dir);
                }
                #[cfg(test)]
                Self::Scripted(script) => script.lock().calls.push((dir.to_owned(), false)),
            }
        }

        /// Hands each path and error reported since the last call to `changed` and `error`, in
        /// the order they came.
        pub(super) fn drain(
            &mut self,
            mut changed: impl FnMut((PathBuf, bool)),
            mut error: impl FnMut(String),
        ) {
            match self {
                Self::Notify { reports, overflow, .. } => {
                    if overflow.swap(false, Ordering::AcqRel) {
                        error("watch queue full, dropped file events: rescanning".to_owned());
                    }
                    for report in reports.try_iter().take(MAX_REPORTS) {
                        report.deliver(&mut changed, &mut error);
                    }
                }
                #[cfg(test)]
                Self::Scripted(script) => {
                    let mut script = script.lock();
                    let Scripted { now, debounce, reports, .. } = &mut *script;
                    reports.extend(debounce.wake(None, *now));
                    for report in reports.drain(..) {
                        report.deliver(&mut changed, &mut error);
                    }
                }
            }
        }
    }

    /// Feeds the watcher's events to `debounce` and sends what comes due. Blocks while nothing
    /// waits to be reported, and otherwise wakes when the next path is due. Returns once the
    /// watcher is dropped, which closes `events`, or the [`super::FileWatcher`], which closes
    /// `reports`.
    fn debounce_events(
        events: &Receiver<notify::Result<Event>>,
        mut debounce: Debounce,
        reports: &SyncSender<Report>,
    ) {
        // The thread's own clock: only the debounce's waits are measured with it (rule R2).
        let clock = Stopwatch::start();
        loop {
            let event = match debounce.next_due() {
                None => match events.recv() {
                    Ok(event) => Some(event),
                    Err(_) => return,
                },
                Some(due) => match events
                    .recv_timeout(due.saturating_sub(clock.elapsed()).min(Duration::from_secs(60)))
                {
                    Ok(event) => Some(event),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };
            for report in debounce.wake(event, clock.elapsed()) {
                if reports.send(report).is_err() {
                    return;
                }
            }
        }
    }

    /// A test's file events and time for a [`super::FileWatcher`], in place of the platform's and
    /// a clock: an event sent is taken at the time set, and the debounce runs as its thread would,
    /// waking when an event comes and at each poll, with no thread to wait for. What the watcher
    /// asks the backend to watch is kept for the test to read.
    #[cfg(test)]
    #[derive(Clone)]
    pub(crate) struct Script(std::sync::Arc<std::sync::Mutex<Scripted>>);

    #[cfg(test)]
    struct Scripted {
        now: Duration,
        debounce: Debounce,
        /// What the debounce reported that the watcher hasn't polled yet.
        reports: Vec<Report>,
        /// Each directory the watcher asked to watch (`true`) or to stop watching (`false`).
        calls: Vec<(PathBuf, bool)>,
    }

    #[cfg(test)]
    impl Script {
        pub(super) fn new(debounce: Duration, max_wait: Duration) -> Self {
            let debounce = Debounce::new(debounce, max_wait);
            Self(std::sync::Arc::new(std::sync::Mutex::new(Scripted {
                now: Duration::ZERO,
                debounce,
                reports: Vec::new(),
                calls: Vec::new(),
            })))
        }

        fn lock(&self) -> std::sync::MutexGuard<'_, Scripted> {
            self.0.lock().expect("the script's lock")
        }

        /// The time, from zero when the watcher was made.
        pub(crate) fn now(&self) -> Duration {
            self.lock().now
        }

        /// Sets the time, which never goes back.
        pub(crate) fn set_time(&self, now: Duration) {
            let mut script = self.lock();
            assert!(now >= script.now, "time goes back from {:?} to {now:?}", script.now);
            script.now = now;
        }

        /// The platform reports `event` now.
        pub(crate) fn send(&self, event: notify::Result<Event>) {
            let mut script = self.lock();
            let Scripted { now, debounce, reports, .. } = &mut *script;
            // What came due before it, which the thread would have woken for.
            reports.extend(debounce.wake(None, *now));
            reports.extend(debounce.wake(Some(event), *now));
        }

        /// What the watcher asked the backend since the last call: each directory to watch
        /// (`true`) or to stop watching (`false`), in order.
        pub(crate) fn take_calls(&self) -> Vec<(PathBuf, bool)> {
            std::mem::take(&mut self.lock().calls)
        }
    }

    /// The debounce per path (DT-006): changed paths waiting to be reported, each due once it
    /// has been quiet for the debounce time, or the longest wait after its first change if it
    /// never is. Times are on the debounce thread's clock. Each path waits on its own, so
    /// changes to other files, however many, never hold one back.
    pub(super) struct Debounce {
        debounce: Duration,
        max_wait: Duration,
        pending: BTreeMap<PathBuf, Pending>,
        /// One deadline per path. Its sequence number preserves the order first seen.
        deadlines: BTreeMap<(Duration, u64), PathBuf>,
        sequence: u64,
    }

    struct Pending {
        replaced: bool,
        latest: Duration,
        due: (Duration, u64),
    }

    impl Debounce {
        pub(super) fn new(debounce: Duration, max_wait: Duration) -> Self {
            Self { debounce, max_wait, pending: BTreeMap::new(), deadlines: BTreeMap::new(), sequence: 0 }
        }

        /// Takes an event that came at `now`: each path a change names waits again for the
        /// debounce time. Reading a file isn't a change (the IO thread reads packs all the time),
        /// and moves no deadline, but closing one written is. Returns what to report at once:
        /// the backend's errors, and the platform saying it dropped events (which may have been
        /// changes nothing will report).
        pub(super) fn add(&mut self, event: notify::Result<Event>, now: Duration) -> Option<Vec<String>> {
            let event = match event {
                Ok(event) => event,
                Err(error) => return Some(vec![error.to_string()]),
            };
            if event.need_rescan() {
                let paths: Vec<String> = event.paths.iter().map(|path| path.display().to_string()).collect();
                return Some(vec![format!(
                    "the platform dropped file events{}{}: rescanning",
                    if paths.is_empty() { "" } else { " in " },
                    paths.join(", ")
                )]);
            }
            let write = !matches!(event.kind, EventKind::Access(kind) if kind != AccessKind::Close(AccessMode::Write));
            // inotify drops a directory's watch on deletion. Keep that signal even if a metadata
            // change to the replacement is the last event of the burst.
            let replaced = matches!(
                event.kind,
                EventKind::Remove(_) | EventKind::Modify(notify::event::ModifyKind::Name(_))
            ) || (matches!(event.kind, EventKind::Create(notify::event::CreateKind::Folder))
                // FSEvents also announces directories created just before the watch began.
                && RecommendedWatcher::kind() != notify::WatcherKind::Fsevent);
            for path in event.paths.into_iter().filter(|_| write) {
                let quiet = now.saturating_add(self.debounce);
                if let Some(pending) = self.pending.get_mut(&path) {
                    pending.replaced |= replaced;
                    let due = quiet.min(pending.latest);
                    if due != pending.due.0 {
                        self.deadlines.remove(&pending.due);
                        pending.due.0 = due;
                        self.deadlines.insert(pending.due, path);
                    }
                } else {
                    if self.pending.len() >= MAX_PENDING {
                        self.pending.clear();
                        self.deadlines.clear();
                        return Some(vec![
                            "too many pending files, dropped file events: rescanning".to_owned(),
                        ]);
                    }
                    let latest = now.saturating_add(self.max_wait);
                    let due = (quiet.min(latest), self.sequence);
                    self.sequence += 1;
                    self.deadlines.insert(due, path.clone());
                    self.pending.insert(path, Pending { replaced, latest, due });
                }
            }
            None
        }

        /// When the next path is due, if any is waiting.
        pub(super) fn next_due(&self) -> Option<Duration> {
            self.deadlines.first_key_value().map(|(&(due, _), _)| due)
        }

        /// The paths due at `now`, in the order first seen, if any are.
        pub(super) fn take_due(&mut self, now: Duration) -> Option<Vec<(PathBuf, bool)>> {
            let mut due = Vec::new();
            while self.next_due().is_some_and(|deadline| deadline <= now) {
                let ((_, sequence), path) = self.deadlines.pop_first().expect("due deadline");
                let pending = self.pending.remove(&path).expect("pending deadline");
                due.push((sequence, path, pending.replaced));
            }
            if due.is_empty() {
                return None;
            }
            due.sort_unstable_by_key(|(sequence, _, _)| *sequence);
            Some(due.into_iter().map(|(_, path, replaced)| (path, replaced)).collect())
        }

        /// A wake of the debounce thread at `now`, with the event that woke it, if one did:
        /// what to report, the errors first, then the paths due.
        fn wake(
            &mut self,
            event: Option<notify::Result<Event>>,
            now: Duration,
        ) -> impl Iterator<Item = Report> + use<> {
            let errors = event.and_then(|event| self.add(event, now)).map(Report::Errors);
            let due = self.take_due(now).map(Report::Changed);
            errors.into_iter().chain(due)
        }
    }

    #[cfg(test)]
    mod tests {
        use notify::event::{CreateKind, DataChange, Flag, ModifyKind};

        use super::*;

        const DEBOUNCE: Duration = Duration::from_millis(100);
        const MAX_WAIT: Duration = Duration::from_secs(2);

        fn ms(ms: u64) -> Duration {
            Duration::from_millis(ms)
        }

        fn write(path: &str) -> notify::Result<Event> {
            Ok(Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content))).add_path(path.into()))
        }

        fn read(path: &str) -> notify::Result<Event> {
            Ok(Event::new(EventKind::Access(AccessKind::Read)).add_path(path.into()))
        }

        fn paths(names: &[&str]) -> Option<Vec<(PathBuf, bool)>> {
            Some(names.iter().map(|name| (PathBuf::from(name), false)).collect())
        }

        #[test]
        fn maximum_debounce_survives_a_late_event() {
            let mut debounce = Debounce::new(Duration::MAX, Duration::MAX);
            debounce.add(write("/w/late"), ms(1));
            assert_eq!(debounce.next_due(), Some(Duration::MAX));
            assert_eq!(debounce.take_due(ms(2)), None);
            assert_eq!(debounce.take_due(Duration::MAX), paths(&["/w/late"]));
        }

        #[test]
        fn a_large_burst_keeps_one_deadline_per_name_and_first_seen_order() {
            let mut debounce = Debounce::new(DEBOUNCE, MAX_WAIT);
            let names: Vec<_> = (0..4096).map(|i| format!("/w/{i}")).collect();
            for name in &names {
                debounce.add(write(name), ms(1));
            }
            for name in names.iter().rev().step_by(2) {
                debounce.add(write(name), ms(5));
            }
            assert_eq!(debounce.deadlines.len(), names.len());
            let due = debounce.take_due(ms(105)).unwrap();
            assert!(due.iter().map(|(path, _)| path).eq(names.iter().map(Path::new)));
            assert_eq!(debounce.next_due(), None);
        }

        #[test]
        fn a_full_pending_set_requests_a_rescan_and_starts_fresh() {
            let mut debounce = Debounce::new(DEBOUNCE, MAX_WAIT);
            for i in 0..MAX_PENDING {
                assert!(debounce.add(write(&format!("/w/{i}")), ms(1)).is_none());
            }
            let error = debounce.add(write("/w/overflow"), ms(2)).unwrap();
            assert!(error[0].contains("rescanning"));
            assert_eq!(debounce.next_due(), None);
            debounce.add(write("/w/new"), ms(3));
            assert_eq!(debounce.take_due(ms(103)), paths(&["/w/new"]));
        }

        #[test]
        fn each_path_is_due_once_it_is_quiet() {
            // DT-006: a file written every 5 ms next to one written once. The quiet one is due a
            // debounce time after its change, not once the other stops.
            let mut debounce = Debounce::new(DEBOUNCE, MAX_WAIT);
            assert_eq!(debounce.next_due(), None, "nothing waits: the thread blocks");
            for t in (0..1000).step_by(5) {
                if t == 300 {
                    assert_eq!(debounce.add(write("/w/target.ron"), ms(t)), None);
                }
                debounce.add(write("/w/noise.tmp"), ms(t));
                debounce.add(read("/w/other.spack"), ms(t));
                let due = debounce.take_due(ms(t));
                assert_eq!(due, (t == 400).then(|| paths(&["/w/target.ron"])).flatten(), "at {t} ms");
            }
            // The noise stops, and is due a debounce time after its last write.
            assert_eq!(debounce.next_due(), Some(ms(995 + 100)));
            assert_eq!(debounce.take_due(ms(1094)), None);
            assert_eq!(debounce.take_due(ms(1095)), paths(&["/w/noise.tmp"]));
            assert_eq!(debounce.next_due(), None);
        }

        #[test]
        fn a_burst_of_one_file_is_one_report_and_reads_change_nothing() {
            let mut debounce = Debounce::new(DEBOUNCE, MAX_WAIT);
            // A write to a temporary file renamed into place: both names, once.
            debounce.add(
                Ok(Event::new(EventKind::Create(CreateKind::File)).add_path("/w/a.spack.tmp".into())),
                ms(0),
            );
            debounce.add(write("/w/a.spack.tmp"), ms(20));
            let rename = Event::new(EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Both)))
                .add_path("/w/a.spack.tmp".into())
                .add_path("/w/a.spack".into());
            debounce.add(Ok(rename), ms(40));
            // Reads, which the IO thread does all the time, move no deadline and wait for nothing.
            debounce.add(read("/w/a.spack"), ms(100));
            debounce.add(read("/w/b.spack"), ms(130));
            assert_eq!(debounce.take_due(ms(139)), None);
            assert_eq!(
                debounce.take_due(ms(140)),
                Some(vec![("/w/a.spack.tmp".into(), true), ("/w/a.spack".into(), true)])
            );
            assert_eq!(debounce.next_due(), None, "reads wait for nothing");
            // Closing a file written is a change.
            let closed = Event::new(EventKind::Access(AccessKind::Close(AccessMode::Write)))
                .add_path("/w/b.spack".into());
            debounce.add(Ok(closed), ms(200));
            assert_eq!(debounce.take_due(ms(300)), paths(&["/w/b.spack"]));
        }

        #[test]
        fn a_file_written_without_pause_is_reported_every_longest_wait() {
            let mut debounce = Debounce::new(DEBOUNCE, MAX_WAIT);
            let mut reported = Vec::new();
            for t in (0..5000).step_by(10) {
                debounce.add(write("/w/log.txt"), ms(t));
                if debounce.take_due(ms(t)).is_some() {
                    reported.push(t);
                }
            }
            assert_eq!(reported, [2000, 4010], "two seconds after its first change each time");
        }

        #[test]
        fn errors_and_dropped_events_are_reported_at_once() {
            let mut debounce = Debounce::new(DEBOUNCE, MAX_WAIT);
            let error = notify::Error::generic("gone");
            assert_eq!(debounce.add(Err(error), ms(0)), Some(vec!["gone".to_owned()]));
            let dropped = Event::new(EventKind::Other).set_flag(Flag::Rescan);
            let report = debounce.add(Ok(dropped), ms(0)).expect("reported");
            assert!(report[0].contains("dropped file events"), "{report:?}");
            let dropped = Event::new(EventKind::Other).set_flag(Flag::Rescan).add_path("/w".into());
            let report = debounce.add(Ok(dropped), ms(0)).expect("reported");
            assert!(report[0].contains("events in /w:"), "{report:?}");
            assert_eq!(debounce.next_due(), None, "no path waits for them");
        }
    }
}

#[cfg(not(feature = "notify"))]
mod backend {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::WatchError;

    /// No backend: builds without the `notify` feature (phones) watch nothing. It is
    /// uninhabited, so no [`super::FileWatcher`] exists in them and nothing is ever reported.
    pub(super) enum Backend {}

    impl Backend {
        pub(super) fn new(_debounce: Duration, _max_wait: Duration) -> Result<Self, WatchError> {
            Err(WatchError::Unsupported)
        }

        pub(super) fn watch(&mut self, _dir: &Path) -> Result<(), String> {
            match *self {}
        }

        pub(super) fn unwatch(&mut self, _dir: &Path) {
            match *self {}
        }

        pub(super) fn drain(&mut self, _changed: impl FnMut((PathBuf, bool)), _error: impl FnMut(String)) {
            match *self {}
        }

        pub(super) fn now(&self) -> Duration {
            match *self {}
        }
    }
}
