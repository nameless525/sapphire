//! The engine's single task pool (spec §4.3, §5.5).
//!
//! Owns the worker threads: `bevy_tasks`' `ComputeTaskPool`, sized for the device's cores, an
//! `AsyncComputeTaskPool` for work that may span frames, and a warm-up pool that no frame waits on. bevy_ecs's executor uses the same
//! compute pool, so the engine never runs two pools that fight over cores (rayon is for tools
//! only). Waiting on a scope or a [`join`] runs other tasks on the waiting thread instead of
//! blocking it.
//!
//! [`spawn_async`] runs detached work on the async compute pool: asset decode jobs, which the IO
//! thread starts as its reads complete (M1 A4).
//!
//! # The warm-up pool
//!
//! [`spawn_warm_up`] runs detached work on a third pool, sized like the compute pool, that no frame
//! waits on: the renderer's pipeline warm-up (M4 H1). A thread waiting on a scope runs the waited
//! pool's queued tasks, whatever they are, so a build queued on the compute pool lands on a frame
//! that waits there for its own work: H0 measured frames of 0.4 to 1.5 s that way on a cold Metal
//! cache, against a worst of 13 ms with the builds on threads of their own. So a [`scope`], [`join`]
//! or parallel loop opened on a warm-up thread runs on the warm-up pool, and its tasks never queue
//! where a frame helps; one opened anywhere else runs on the compute pool, and never runs a warm-up
//! task.
//!
//! One frame does wait on it: a counting walk's restart (`game_combat`'s `NextRun::wait`, M6 line 50), which
//! parks until the pool has prepared the next fight, so its counts follow the fight alone. It times nothing; never
//! a timed or shipped frame.
//!
//! # Starting the workers
//!
//! [`init_with_starts`] runs an app's start hook for each pool ([`ThreadStarts`]) first on each of its
//! workers, before any task: how the app sets each pool's scheduling class and puts the compute workers in
//! Android's hint session (`sapphire_platform::start_worker`, M6 J3), which this crate can't name, since
//! the platform sits beside it, not under it. [`init`] returns once every worker it started has run its
//! hook, so what the hooks count is whole when the app reads it, and a hint session started on the first
//! frame finds every worker. A pool made before this crate started (bevy's own, say) runs none.
//!
//! Does not own: the IO thread (`sapphire_platform`, spec §4.3). `bevy_tasks`' `IoTaskPool` is
//! left uninitialized. Named Tracy zones per task arrive with the profiling integration.
//!
//! # Allocation
//!
//! Every call allocates: [`scope_each`], [`join`] and the parallel loops cost about 3 heap
//! allocations plus 1 per spawned task or chunk (measured with bevy_tasks 0.20: `join` 4,
//! `par_for_each_chunk` over 4 chunks 7, `scope_each` with 4 tasks 7). [`scope`] costs 1 more,
//! for its results, where they have a niche or are of zero size; a result without a niche can
//! cost more as they are collected (no per-frame caller has one), and tasks that return nothing
//! go through `scope_each`. Rule R6 forbids allocation on the simulation thread inside the
//! fixed step, so none of these belong there; combat systems run single-threaded in
//! that region by design (spec §4.4), and the wide parallel passes (animation, culling, extract)
//! run outside it. Pooled task storage that would lift this restriction is future work.
//!
//! While a thread waits for a scope or a `join`, it runs other pool tasks, including ones
//! unrelated to its own work; their allocations count against that thread in
//! `sapphire_core::alloc::AllocScope`.
//!
//! # Nesting
//!
//! Those tasks run on the waiting thread's stack and may wait in turn, so stack depth follows
//! how much work is queued, not the caller's recursion. Unbounded, a recursive `join` sum over
//! 100 000 items, 11 levels deep, nested 1 087 waits (3.9 MB of stack, dev build) on one
//! thread of a one-worker pool; a Windows main thread has 1 MB. So once a thread has
//! [`MAX_NESTED_WAITS`] waits from this crate on its stack, further calls on it run their work
//! inline instead of waiting. The pool is saturated by then, so little parallelism is lost.
//! Waits inside bevy_ecs's executor and parallel queries go straight to bevy_tasks and are not
//! counted.

pub mod topology;

use std::any::Any;
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

use bevy_tasks::{AsyncComputeTaskPool, ComputeTaskPool, TaskPool, TaskPoolBuilder};

use sapphire_core::target::FormFactor;

pub use topology::CpuTopology;

/// How [`init`] sizes the pools. `None` fields use the defaults from [`CpuTopology`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JobConfig {
    /// Compute workers. Default: physical cores − 1 on desktop (at most 16), performance
    /// cores − 1 on mobile; at least 1.
    pub compute_threads: Option<usize>,
    /// Workers for long-running tasks. Default: 2 on mobile, physical cores / 4 (1–4) on desktop.
    pub async_compute_threads: Option<usize>,
    /// Workers for the warm-up, which no frame waits on (see the crate docs). Default: as many as
    /// the compute pool has, so a warm-up behind a cheap screen builds at the pool's rate.
    pub warm_up_threads: Option<usize>,
}

/// What each pool's workers run first as they start, before any task (the crate docs' "Starting the
/// workers"): `None` runs nothing. Plain function pointers, so a hook holds no state of its own, and kept out
/// of [`JobConfig`], which a second [`init`] compares. [`init`] waits for every hook, so a hook never calls
/// this crate, whose system isn't up until they've all run. Scheduling hooks are best effort.
/// In unwind builds a panic is reported and the worker still enters the executor.
#[derive(Clone, Copy, Debug, Default)]
pub struct ThreadStarts {
    /// The compute pool's workers: the frame's work.
    pub compute: Option<fn()>,
    /// The async compute pool's: decodes, IO and other long-running tasks.
    pub async_compute: Option<fn()>,
    /// The warm-up pool's: pipeline compiles.
    pub warm_up: Option<fn()>,
}

/// The running job system. Lives for the rest of the process once created.
#[derive(Debug)]
pub struct JobSystem {
    config: JobConfig,
    topology: CpuTopology,
    compute: &'static TaskPool,
    async_compute: &'static TaskPool,
    warm_up: &'static TaskPool,
}

impl JobSystem {
    /// The configuration the system was created with.
    #[must_use]
    pub fn config(&self) -> JobConfig {
        self.config
    }

    /// The CPU topology detected at startup.
    #[must_use]
    pub fn topology(&self) -> CpuTopology {
        self.topology
    }

    /// The pool used by [`scope`], [`join`] and the parallel loops (and by bevy_ecs).
    #[must_use]
    pub fn compute_pool(&self) -> &'static TaskPool {
        self.compute
    }

    /// The pool for tasks that may run across frames, such as decoding or navmesh queries.
    #[must_use]
    pub fn async_compute_pool(&self) -> &'static TaskPool {
        self.async_compute
    }

    /// The pool [`spawn_warm_up`] runs on, which no frame waits on.
    #[must_use]
    pub fn warm_up_pool(&self) -> &'static TaskPool {
        self.warm_up
    }

    /// The pool a scope opened on this thread runs on: the warm-up pool on one of its threads, the
    /// compute pool anywhere else.
    fn pool_here(&self) -> &'static TaskPool {
        if on_warm_up_thread() { self.warm_up } else { self.compute }
    }

    fn start(config: JobConfig, starts: ThreadStarts) -> Self {
        let topology = CpuTopology::detect();
        let form_factor = FormFactor::CURRENT;
        let compute_threads =
            config.compute_threads.unwrap_or_else(|| topology.default_compute_workers(form_factor)).max(1);
        let async_threads = config
            .async_compute_threads
            .unwrap_or_else(|| topology.default_async_compute_workers(form_factor))
            .max(1);
        let warm_up_threads = config.warm_up_threads.unwrap_or(compute_threads).max(1);

        let starting = Arc::new(Starting::default());
        let mut created = [false; 2];
        let compute: &'static TaskPool = ComputeTaskPool::get_or_init(|| {
            created[0] = true;
            build_pool("sapphire-worker", compute_threads, starts.compute, &starting, false)
        });
        let async_compute: &'static TaskPool = AsyncComputeTaskPool::get_or_init(|| {
            created[1] = true;
            build_pool("sapphire-async", async_threads, starts.async_compute, &starting, false)
        });
        for (created, name, pool) in
            [(created[0], "ComputeTaskPool", compute), (created[1], "AsyncComputeTaskPool", async_compute)]
        {
            if !created {
                tracing::warn!(
                    target: "sapphire::jobs",
                    pool = name,
                    threads = pool.thread_num(),
                    "pool was created before sapphire_jobs started; using it as is"
                );
            }
        }
        // Not one of bevy's globals: nothing but this crate spawns on it.
        let warm_up: &'static TaskPool = Box::leak(Box::new(build_pool(
            "sapphire-warm-up",
            warm_up_threads,
            starts.warm_up,
            &starting,
            true,
        )));
        let made = [(created[0], compute), (created[1], async_compute), (true, warm_up)];
        starting
            .wait_for(made.iter().filter(|(created, _)| *created).map(|(_, pool)| pool.thread_num()).sum());
        tracing::info!(
            target: "sapphire::jobs",
            ?topology,
            ?form_factor,
            compute_threads = compute.thread_num(),
            async_compute_threads = async_compute.thread_num(),
            warm_up_threads = warm_up.thread_num(),
            "job system started"
        );
        Self { config, topology, compute, async_compute, warm_up }
    }
}

/// Each worker's stack, twice Rust's default. Workers build pipelines, and a driver's shader compiler
/// can recurse deep on a large shader: d3dcompiler_47 overflowed a 1 MiB main thread on the anime
/// character shader, so 2 MiB leaves too little room for a shader that grows. It's address space
/// until touched.
const WORKER_STACK: usize = 4 * 1024 * 1024;

/// A pool of `threads` workers, each running `start` first and then counting itself started in `starting`.
/// Threads are named `<prefix> (<index>)` so they are recognizable in debuggers and profilers.
fn build_pool(
    thread_prefix: &str,
    threads: usize,
    start: Option<fn()>,
    starting: &Arc<Starting>,
    warm_up: bool,
) -> TaskPool {
    let starting = Arc::clone(starting);
    TaskPoolBuilder::new()
        .num_threads(threads)
        .stack_size(WORKER_STACK)
        .thread_name(thread_prefix.to_owned())
        .on_thread_spawn(move || {
            let _started = Started(&starting);
            WARM_UP_THREAD.set(warm_up);
            // The executor catches task panics only after this callback returns.
            if let Some(start) = start
                && catch_unwind(start).is_err()
            {
                tracing::warn!(
                    target: "sapphire::jobs",
                    worker = std::thread::current().name(),
                    "worker scheduling hook panicked, continuing with current scheduling"
                );
            }
        })
        .build()
}

/// The workers that have run their start, which [`JobSystem::start`] waits on.
#[derive(Default)]
struct Starting {
    started: Mutex<usize>,
    one_more: Condvar,
}

impl Starting {
    /// Returns once `workers` have started.
    fn wait_for(&self, workers: usize) {
        let started = self.started.lock().unwrap_or_else(PoisonError::into_inner);
        drop(
            self.one_more
                .wait_while(started, |started| *started < workers)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}

/// One worker started, when dropped.
struct Started<'a>(&'a Starting);

impl Drop for Started<'_> {
    fn drop(&mut self) {
        *self.0.started.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.0.one_more.notify_all();
    }
}

static SYSTEM: OnceLock<JobSystem> = OnceLock::new();

/// Starts the job system, or returns the one already running.
///
/// Call once at startup, before anything spawns work. A later call (or one made after a job
/// API has started the system with [`JobConfig::default`]) returns the existing system
/// unchanged, logging a warning if `config` differs. Returns once every worker has started.
pub fn init(config: JobConfig) -> &'static JobSystem {
    init_with_starts(config, ThreadStarts::default())
}

/// As [`init`], with each pool's workers running its hook in `starts` first, as each starts (the crate docs'
/// "Starting the workers"). A system already running keeps its threads as they were.
pub fn init_with_starts(config: JobConfig, starts: ThreadStarts) -> &'static JobSystem {
    let mut created = false;
    let system = SYSTEM.get_or_init(|| {
        created = true;
        JobSystem::start(config, starts)
    });
    if !created && system.config != config {
        tracing::warn!(
            target: "sapphire::jobs",
            requested = ?config,
            running = ?system.config,
            "sapphire_jobs::init called again with a different config; keeping the running system"
        );
    }
    system
}

/// The running job system, started with [`JobConfig::default`] if [`init`] has not run yet.
pub fn system() -> &'static JobSystem {
    SYSTEM.get_or_init(|| JobSystem::start(JobConfig::default(), ThreadStarts::default()))
}

/// How many waits from [`scope`], [`join`] and the parallel loops one thread may nest before
/// further calls on it run their work inline (see the crate docs). At about 3.5 KB of stack
/// per wait in a dev build, the limit costs tens of kilobytes, not megabytes.
pub const MAX_NESTED_WAITS: u32 = 16;

thread_local! {
    /// The waits from this crate active on this thread's stack.
    static NESTED_WAITS: Cell<u32> = const { Cell::new(0) };
    /// This thread is one of the warm-up pool's.
    static WARM_UP_THREAD: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is one of the warm-up pool's ([`spawn_warm_up`]): what it runs, no frame waits on.
#[must_use]
pub fn on_warm_up_thread() -> bool {
    WARM_UP_THREAD.get()
}

/// One more wait on this thread's stack, until dropped (unwinding included).
struct NestedWait {
    outer: u32,
}

impl NestedWait {
    /// `None` when the thread is already [`MAX_NESTED_WAITS`] deep: run the work inline.
    fn enter() -> Option<Self> {
        let outer = NESTED_WAITS.get();
        (outer < MAX_NESTED_WAITS).then(|| {
            NESTED_WAITS.set(outer + 1);
            Self { outer }
        })
    }
}

impl Drop for NestedWait {
    fn drop(&mut self) {
        NESTED_WAITS.set(self.outer);
    }
}

/// Spawns tasks that run on the compute pool (the warm-up pool on its own threads), from inside a
/// [`scope`] call.
///
/// Tasks may borrow anything that outlives the `scope` call. Results come back in spawn order
/// for tasks spawned directly by the closure passed to [`scope`].
pub struct Scope<'scope, 'env, T> {
    inner: ScopeInner<'scope, 'env, T>,
    id: ScopeId,
}

/// The panics tasks raised, each by the [`ScopeId`] it ran in, until that scope re-raises the first of its own (M6
/// Z1d). Process-wide: a task may borrow only what outlives the caller's `'env`, which `scope`'s own frame doesn't,
/// and a slot of its own would cost every call an allocation. Never locked while no task has panicked.
static RAISED: Mutex<Vec<(u64, Box<dyn Any + Send>)>> = Mutex::new(Vec::new());
/// How many panics [`RAISED`] holds.
static RAISED_HELD: AtomicUsize = AtomicUsize::new(0);

/// A [`scope`], [`scope_each`] or parallel loop, whose tasks keep their panics in [`RAISED`] by it.
#[derive(Clone, Copy)]
struct ScopeId(u64);

impl ScopeId {
    /// Runs `task`, keeping its panic for this scope: `None` if it panicked.
    fn caught<T>(self, task: impl FnOnce() -> T) -> Option<T> {
        catch_unwind(AssertUnwindSafe(task))
            .map_err(|payload| {
                RAISED.lock().unwrap_or_else(PoisonError::into_inner).push((self.0, payload));
                RAISED_HELD.fetch_add(1, Ordering::Release);
            })
            .ok()
    }
}

/// A scope's panics kept in [`RAISED`]; [`Self::reraise`] re-raises the first once every task has finished.
/// Dropped, it lets go of any left, should the scope itself unwind before [`Self::reraise`]: one left would keep
/// [`RAISED_HELD`] above 0, and every later call would take the lock.
struct Kept(ScopeId);

impl Kept {
    fn new() -> Self {
        static SCOPES: AtomicU64 = AtomicU64::new(0);
        Self(ScopeId(SCOPES.fetch_add(1, Ordering::Relaxed)))
    }

    /// Once every task has finished: re-raises `first` (the scope closure's panic) if given, else the first panic
    /// this scope's tasks raised, if one did, and lets go of the rest.
    fn reraise(self, first: Option<Box<dyn Any + Send>>) {
        // `or`, not `or_else`: the tasks' payloads are dropped here, before the unwind, not in `Drop` during it.
        let raised = first.or(self.take());
        if let Some(payload) = raised {
            resume_unwind(payload);
        }
    }

    /// Takes this scope's tasks' panics out of [`RAISED`]: the first, letting go of the rest.
    fn take(&self) -> Option<Box<dyn Any + Send>> {
        if RAISED_HELD.load(Ordering::Acquire) == 0 {
            return None;
        }
        let mut held = RAISED.lock().unwrap_or_else(PoisonError::into_inner);
        let (mine, others): (Vec<_>, Vec<_>) =
            std::mem::take(&mut *held).into_iter().partition(|(id, _)| *id == self.0.0);
        *held = others;
        RAISED_HELD.fetch_sub(mine.len(), Ordering::Relaxed);
        drop(held);
        mine.into_iter().next().map(|(_, payload)| payload)
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        drop(self.take());
    }
}

// `bevy_tasks::Scope` is invariant in both lifetimes, and so is this wrapper. A task's result is `None` where it
// panicked: for a result with a niche (a `Vec`, a `Box`), as large as the result, so its `Vec` is collected in place.
enum ScopeInner<'scope, 'env, T> {
    Pool(&'scope bevy_tasks::Scope<'scope, 'env, Option<T>>),
    /// The calling thread was [`MAX_NESTED_WAITS`] deep: tasks run as they are spawned.
    Inline(&'scope Mutex<Vec<Option<T>>>),
}

impl<'scope, 'env, T: Send + 'scope> Scope<'scope, 'env, T> {
    /// Runs `task` on a worker or on the thread waiting for the scope. On a thread already
    /// [`MAX_NESTED_WAITS`] deep, it runs before `spawn` returns, so don't hold a lock across
    /// `spawn` that `task` takes.
    pub fn spawn(&self, task: impl FnOnce() -> T + Send + 'scope) {
        // Its panic is caught where it runs, and re-raised once every task has finished ([`scope`]).
        let id = self.id;
        let task = move || id.caught(task);
        match self.inner {
            ScopeInner::Pool(scope) => scope.spawn(async move { task() }),
            ScopeInner::Inline(results) => {
                // Run before locking: `task` may spawn too.
                let result = task();
                results.lock().unwrap_or_else(PoisonError::into_inner).push(result);
            }
        }
    }
}

impl<T> Clone for Scope<'_, '_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Scope<'_, '_, T> {}

impl<T> Clone for ScopeInner<'_, '_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for ScopeInner<'_, '_, T> {}

/// Runs `f`, which spawns tasks through the [`Scope`] it is given, and returns once every
/// task has finished, with their results. The calling thread runs tasks while it waits.
/// Allocates per call and per task (see the crate docs), so keep it out of the fixed step. For
/// tasks that return nothing, [`scope_each`] collects nothing.
///
/// ```
/// let data = [1, 2, 3, 4];
/// let sums = sapphire_jobs::scope(|s| {
///     for half in data.chunks(2) {
///         s.spawn(move || half.iter().sum::<i32>());
///     }
/// });
/// assert_eq!(sums, [3, 7]);
/// ```
///
/// # Panics
///
/// Re-raises the panic of `f`, or else the first a task raised, once every task has finished.
/// Neither unwinds out of the scope while a task still runs: `bevy_tasks` drops its queue of
/// tasks as the panic passes, and a task still running on another thread would go on with what
/// it borrows from the frame unwound (M6 Z1d).
pub fn scope<'env, F, T>(f: F) -> Vec<T>
where
    F: for<'scope> FnOnce(Scope<'scope, 'env, T>),
    T: Send + 'static,
{
    let (kept, mut closure) = (Kept::new(), None);
    let id = kept.0;
    let results = match NestedWait::enter() {
        None => {
            let results = Mutex::new(Vec::new());
            let scope = Scope { inner: ScopeInner::Inline(&results), id };
            closure = catch_unwind(AssertUnwindSafe(|| f(scope))).err();
            results.into_inner().unwrap_or_else(PoisonError::into_inner)
        }
        Some(_wait) => system().pool_here().scope(|inner| {
            let scope = Scope { inner: ScopeInner::Pool(inner), id };
            closure = catch_unwind(AssertUnwindSafe(|| f(scope))).err();
        }),
    };
    kept.reraise(closure);
    results.into_iter().map(|result| result.expect("no task panicked")).collect()
}

/// Spawns tasks that return nothing from inside a [`scope_each`] call, as [`Scope`] does.
#[derive(Clone, Copy)]
pub struct ScopeEach<'scope, 'env> {
    inner: Option<&'scope bevy_tasks::Scope<'scope, 'env, ()>>,
    id: ScopeId,
}

impl<'scope> ScopeEach<'scope, '_> {
    /// Runs `task` on a worker or on the thread waiting for the scope, or before `spawn` returns
    /// on a thread already [`MAX_NESTED_WAITS`] deep, as [`Scope::spawn`] does.
    pub fn spawn(&self, task: impl FnOnce() + Send + 'scope) {
        let id = self.id;
        let task = move || {
            id.caught(task);
        };
        match self.inner {
            Some(scope) => scope.spawn(async move { task() }),
            None => task(),
        }
    }
}

/// [`scope`] for tasks that return nothing: it collects no results, so it allocates no more
/// than the pool's own scope does (see the crate docs). Panics as [`scope`] does.
pub fn scope_each<'env, F>(f: F)
where
    F: for<'scope> FnOnce(ScopeEach<'scope, 'env>),
{
    let (kept, mut closure) = (Kept::new(), None);
    let id = kept.0;
    match NestedWait::enter() {
        None => {
            let scope = ScopeEach { inner: None, id };
            closure = catch_unwind(AssertUnwindSafe(|| f(scope))).err();
        }
        Some(_wait) => {
            system().pool_here().scope(|inner| {
                let scope = ScopeEach { inner: Some(inner), id };
                closure = catch_unwind(AssertUnwindSafe(|| f(scope))).err();
            });
        }
    }
    kept.reraise(closure);
}

/// The threads of the pool a [`scope`] opened on this thread runs on: the warm-up pool's on one of its threads, the
/// compute pool's anywhere else. For work that keeps no more of its tasks queued than the pool can run at once.
pub fn threads_here() -> usize {
    system().pool_here().thread_num()
}

/// Runs `a` on the calling thread and `b` on the pool, potentially in parallel, and returns
/// both results. On a thread already [`MAX_NESTED_WAITS`] deep, runs `a` then `b` inline. Either's
/// panic is caught and re-raised once both have finished, so `b` never outlives the data it
/// borrows. Allocates per call (see the crate docs).
///
/// # Panics
///
/// Re-raises a panic from `a`, or else from `b`.
pub fn join<A, B, RA, RB>(a: A, b: B) -> (RA, RB)
where
    A: FnOnce() -> RA,
    B: FnOnce() -> RB + Send,
    RB: Send,
{
    let a = || catch_unwind(AssertUnwindSafe(a));
    let b = || catch_unwind(AssertUnwindSafe(b));
    let (result_a, result_b) = match NestedWait::enter() {
        None => (a(), b()),
        Some(_wait) => {
            let mut result_a = None;
            let mut result_b = None;
            system().pool_here().scope(|s| {
                s.spawn(async { result_b = Some(b()) });
                result_a = Some(a());
            });
            (
                result_a.expect("`a` ran on the calling thread"),
                result_b.expect("scope waits for every spawned task"),
            )
        }
    };
    let a = result_a.unwrap_or_else(|payload| resume_unwind(payload));
    (a, result_b.unwrap_or_else(|payload| resume_unwind(payload)))
}

/// Runs `task` on the async compute pool, detached: for work that may finish frames after it
/// starts and that nothing waits on, such as decoding loaded assets (spec §4.3). `task` reports
/// its result itself, through a channel say. Allocates per call (see the crate docs).
///
/// A panic in `task` unwinds out of it and is caught by the pool, whose worker keeps running;
/// the panic hook still sees it. A task that must always report back catches its own panics.
pub fn spawn_async(task: impl FnOnce() + Send + 'static) {
    system().async_compute.spawn(async move { task() }).detach();
}

/// Runs `task` on the warm-up pool, detached: work that may take seconds while frames draw, and that no
/// frame waits on (the crate docs). A [`scope`], [`join`] or parallel loop it opens stays on the warm-up
/// pool. `task` reports its result itself. Allocates per call (see the crate docs).
///
/// A panic in `task` unwinds out of it and is caught by the pool, as [`spawn_async`]'s is.
pub fn spawn_warm_up(task: impl FnOnce() + Send + 'static) {
    system().warm_up.spawn(async move { task() }).detach();
}

/// Calls `f(start, chunk)` for consecutive chunks of `slice` in parallel, where `start` is the
/// index of the chunk's first element. Every element is visited exactly once; chunk order is
/// unspecified. A slice that fits in one chunk runs inline without allocating, as does every
/// call on a thread already [`MAX_NESTED_WAITS`] deep; otherwise each call allocates about 3
/// times plus once per chunk (see the crate docs).
///
/// # Panics
///
/// If `chunk_size` is 0, or re-raises a panic from `f`.
pub fn par_for_each_chunk<T, F>(slice: &[T], chunk_size: usize, f: F)
where
    T: Sync,
    F: Fn(usize, &[T]) + Sync,
{
    assert!(chunk_size > 0, "chunk_size must be positive");
    let wait = if slice.len() > chunk_size { NestedWait::enter() } else { None };
    let Some(_wait) = wait else {
        for (index, chunk) in slice.chunks(chunk_size).enumerate() {
            f(index * chunk_size, chunk);
        }
        return;
    };
    let f = &f;
    // Caught where they run, and the first re-raised once every chunk has finished ([`scope`]); kept rather than
    // returned, so the scope collects nothing.
    let kept = Kept::new();
    let id = kept.0;
    system().pool_here().scope(|s| {
        for (index, chunk) in slice.chunks(chunk_size).enumerate() {
            s.spawn(async move {
                id.caught(|| f(index * chunk_size, chunk));
            });
        }
    });
    kept.reraise(None);
}

/// Like [`par_for_each_chunk`], with exclusive access to each chunk. The first chunk runs on
/// the calling thread after the rest have been queued, or all run inline at the nesting limit.
///
/// # Panics
///
/// If `chunk_size` is 0, or re-raises a panic from `f`.
pub fn par_for_each_chunk_mut<T, F>(slice: &mut [T], chunk_size: usize, f: F)
where
    T: Send,
    F: Fn(usize, &mut [T]) + Sync,
{
    assert!(chunk_size > 0, "chunk_size must be positive");
    let wait = if slice.len() > chunk_size { NestedWait::enter() } else { None };
    let Some(_wait) = wait else {
        for (index, chunk) in slice.chunks_mut(chunk_size).enumerate() {
            f(index * chunk_size, chunk);
        }
        return;
    };
    let f = &f;
    // Caught where they run, and the first re-raised once every chunk has finished ([`scope`]); kept rather than
    // returned, so the scope collects nothing.
    let kept = Kept::new();
    let id = kept.0;
    system().pool_here().scope(|s| {
        // More than one chunk. Keep the first on the caller across frames and save a task.
        // Catch its panic here too, so the scope always waits for the other chunks.
        let (first, rest) = slice.split_at_mut(chunk_size);
        for (index, chunk) in rest.chunks_mut(chunk_size).enumerate() {
            s.spawn(async move {
                id.caught(|| f((index + 1) * chunk_size, chunk));
            });
        }
        id.caught(|| f(0, first));
    });
    kept.reraise(None);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn spawned_tasks_run_detached_and_report_back() {
        let (sender, receiver) = std::sync::mpsc::channel();
        for task in 0..32_u32 {
            let sender = sender.clone();
            spawn_async(move || sender.send(task * task).expect("the receiver outlives the tasks"));
        }
        drop(sender);
        let mut results: Vec<u32> = receiver.iter().collect();
        results.sort_unstable();
        assert_eq!(results, (0..32).map(|task| task * task).collect::<Vec<_>>());
    }

    #[test]
    fn par_for_each_chunk_visits_every_item_once() {
        let counts: Vec<AtomicU32> = (0..10_007).map(|_| AtomicU32::new(0)).collect();
        for chunk_size in [1, 7, 64, 1000, 10_007, 50_000] {
            par_for_each_chunk(&counts, chunk_size, |start, chunk| {
                assert!(chunk.len() <= chunk_size);
                for (offset, count) in chunk.iter().enumerate() {
                    // `start` must locate the chunk within the slice.
                    assert!(std::ptr::eq(count, &counts[start + offset]));
                    count.fetch_add(1, Ordering::Relaxed);
                }
            });
            assert!(
                counts.iter().all(|count| count.swap(0, Ordering::Relaxed) == 1),
                "chunk size {chunk_size}"
            );
        }
    }

    #[test]
    fn par_for_each_chunk_mut_writes_every_item_once() {
        for chunk_size in [1, 3, 256, 4096, 9999] {
            let mut items = vec![usize::MAX; 4096];
            par_for_each_chunk_mut(&mut items, chunk_size, |start, chunk| {
                for (offset, item) in chunk.iter_mut().enumerate() {
                    assert_eq!(*item, usize::MAX, "visited twice");
                    *item = start + offset;
                }
            });
            assert!(items.iter().enumerate().all(|(index, &item)| item == index), "chunk size {chunk_size}");
        }
    }

    #[test]
    fn the_first_chunk_runs_here_and_its_panic_waits_for_the_others() {
        let caller = std::thread::current().id();
        let mut items = [0; 7];
        let failed = catch_unwind(AssertUnwindSafe(|| {
            par_for_each_chunk_mut(&mut items, 3, |start, chunk| {
                if start == 0 {
                    assert_eq!(std::thread::current().id(), caller);
                    panic!("first chunk");
                }
                chunk.fill(start);
            });
        }));
        let panic = failed.expect_err("the first chunk failed");
        assert_eq!(panic.downcast_ref::<&str>(), Some(&"first chunk"));
        assert_eq!(items, [0, 0, 0, 3, 3, 3, 6]);
    }

    #[test]
    fn empty_slices_never_call_f() {
        let calls = AtomicUsize::new(0);
        par_for_each_chunk(&[] as &[u8], 4, |_, _| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        par_for_each_chunk_mut(&mut [] as &mut [u8], 4, |_, _| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    #[should_panic(expected = "chunk_size must be positive")]
    fn zero_chunk_size_panics() {
        par_for_each_chunk(&[1, 2, 3], 0, |_, _| {});
    }

    #[test]
    fn join_returns_both_results_and_borrows() {
        let left = vec![1u64; 1000];
        let right = vec![2u64; 1000];
        let (a, b) = join(|| left.iter().sum::<u64>(), || right.iter().sum::<u64>());
        assert_eq!((a, b), (1000, 2000));
    }

    #[test]
    fn recursive_join_neither_deadlocks_nor_nests_without_bound() {
        thread_local! {
            static FRAMES: Cell<usize> = const { Cell::new(0) };
        }
        static MAX_FRAMES: AtomicUsize = AtomicUsize::new(0);

        // Counts the `sum` frames on each thread's stack, the caller's recursion included.
        fn sum(values: &[u64]) -> u64 {
            let frames = FRAMES.get() + 1;
            FRAMES.set(frames);
            MAX_FRAMES.fetch_max(frames, Ordering::Relaxed);
            let total = if values.len() <= 64 {
                values.iter().sum()
            } else {
                let (left, right) = values.split_at(values.len() / 2);
                let (a, b) = join(|| sum(left), || sum(right));
                a + b
            };
            FRAMES.set(frames - 1);
            total
        }

        let values: Vec<u64> = (0..100_000).collect();
        for _ in 0..10 {
            assert_eq!(sum(&values), values.iter().sum());
        }
        // A thread holds at most MAX_NESTED_WAITS waiting frames, then one inline recursion
        // (12 frames here: 100 000 halves to 64 or fewer in 11 steps). Unbounded, frames from
        // unrelated waits pile up: hundreds with 9 workers, over a thousand with one.
        let recursion = (values.len() / 64).ilog2() as usize + 2;
        let max_frames = MAX_FRAMES.load(Ordering::Relaxed);
        assert!(max_frames <= MAX_NESTED_WAITS as usize + recursion, "{max_frames} nested frames");
    }

    #[test]
    fn calls_past_the_nesting_limit_run_inline() {
        // Each level waits in `join` while `a` recurses on this thread.
        fn at_depth(levels: u32, check: &impl Fn()) {
            if levels == 0 {
                check();
            } else {
                join(|| at_depth(levels - 1, check), || ());
            }
        }

        // A fresh thread, so no test's waits are on its stack yet.
        std::thread::spawn(|| {
            at_depth(MAX_NESTED_WAITS, &|| {
                assert_eq!(NESTED_WAITS.get(), MAX_NESTED_WAITS);
                let caller = std::thread::current().id();
                let on_caller = || assert_eq!(std::thread::current().id(), caller);

                let (_, b) = join(|| (), || std::thread::current().id());
                assert_eq!(b, caller);
                let results = scope(|s| {
                    s.spawn(move || {
                        s.spawn(|| 2);
                        1
                    });
                    s.spawn(|| 3);
                });
                assert_eq!(results, [2, 1, 3], "inline tasks finish children first");
                par_for_each_chunk(&[0u8; 8], 1, |_, _| on_caller());
                par_for_each_chunk_mut(&mut [0u8; 8], 1, |_, _| on_caller());

                let mut order = [0; 3];
                let failed = catch_unwind(AssertUnwindSafe(|| {
                    par_for_each_chunk_mut(&mut order, 1, |start, chunk| {
                        chunk[0] = start + 1;
                        assert_ne!(start, 1, "inline panic");
                    });
                }));
                assert!(failed.is_err());
                assert_eq!(order, [1, 2, 0], "inline work stops at the panic");

                let panicked = catch_unwind(|| join(|| (), || panic!("inline b")));
                assert!(panicked.is_err());
                assert_eq!(NESTED_WAITS.get(), MAX_NESTED_WAITS);
            });
            assert_eq!(NESTED_WAITS.get(), 0, "every wait unwound");
        })
        .join()
        .expect("test thread");
    }

    #[test]
    fn scope_returns_results_in_spawn_order() {
        let data: Vec<u32> = (0..100).collect();
        let results = scope(|s| {
            for chunk in data.chunks(10) {
                s.spawn(move || chunk.iter().sum::<u32>());
            }
        });
        let expected: Vec<u32> = data.chunks(10).map(|chunk| chunk.iter().sum()).collect();
        assert_eq!(results, expected);
    }

    #[test]
    fn tasks_can_spawn_tasks() {
        let total = AtomicUsize::new(0);
        let results = scope(|s| {
            for _ in 0..4 {
                let total = &total;
                s.spawn(move || {
                    for _ in 0..4 {
                        s.spawn(move || {
                            total.fetch_add(1, Ordering::Relaxed);
                        });
                    }
                    total.fetch_add(1, Ordering::Relaxed);
                });
            }
        });
        assert_eq!(results.len(), 20);
        assert_eq!(total.load(Ordering::Relaxed), 20);
    }

    /// H0's finding, held: a scope opened on a warm-up thread runs its tasks on warm-up threads alone, and a
    /// thread waiting on the compute pool meanwhile (a frame) never runs one of them.
    #[test]
    fn a_warm_ups_scopes_stay_off_the_pool_a_frame_waits_on() {
        let frame = std::thread::current().id();
        let (sender, receiver) = std::sync::mpsc::channel();
        let started = Arc::new(std::sync::Barrier::new(2));
        let barrier = started.clone();
        spawn_warm_up(move || {
            assert!(on_warm_up_thread());
            barrier.wait();
            let threads = scope(|s| {
                for _ in 0..64 {
                    s.spawn(|| {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                        let thread = std::thread::current();
                        (thread.id(), thread.name().map(str::to_owned), on_warm_up_thread())
                    });
                }
            });
            sender.send(threads).expect("the test waits");
        });
        started.wait();
        assert!(!on_warm_up_thread());
        // The frame's own waits while the warm-up's tasks queue.
        let mut waits = 0;
        let threads = loop {
            let sums = scope(|s| {
                for chunk in [[1, 2], [3, 4]] {
                    s.spawn(move || chunk.iter().sum::<i32>());
                }
            });
            assert_eq!(sums, [3, 7]);
            waits += 1;
            if let Ok(threads) = receiver.try_recv() {
                break threads;
            }
        };
        assert!(waits > 1, "the frame waited while the warm-up ran");
        assert_eq!(threads.len(), 64);
        for (id, name, warm_up) in threads {
            assert_ne!(id, frame, "a frame ran a warm-up's task");
            assert!(warm_up && name.is_some_and(|name| name.starts_with("sapphire-warm-up (")));
        }
    }

    /// The scope closure's panic wins over a task's, and the task's is let go of, not kept for good.
    #[test]
    fn a_closure_panic_wins_and_lets_go_of_its_tasks() {
        let raised = catch_unwind(AssertUnwindSafe(|| {
            scope::<_, ()>(|s| {
                s.spawn(|| panic!("a task's, let go"));
                panic!("the closure's");
            });
        }));
        assert_eq!(*raised.expect_err("re-raised").downcast::<&str>().expect("a message"), "the closure's");
        let held = RAISED.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(!held.iter().any(|(_, payload)| payload.downcast_ref::<&str>() == Some(&"a task's, let go")));
    }

    #[test]
    #[should_panic(expected = "task failed")]
    fn task_panics_propagate() {
        scope::<_, ()>(|s| s.spawn(|| panic!("task failed")));
    }
}
