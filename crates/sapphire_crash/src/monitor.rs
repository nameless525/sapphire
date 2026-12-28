//! Desktop native crash capture: a monitor process writes minidumps of this one (spec §5.2).
//!
//! [`MonitorCapture::start`] re-launches the current executable with [`MONITOR_FLAG`], so the
//! monitor is the app's own binary and nothing extra ships. That process lands in
//! [`run_if_requested`] at the top of `main` and serves a `minidumper` socket. When the app
//! crashes, `crash-handler` sends the crash context over the socket and blocks until the monitor
//! has written `<run>.dmp`: on Linux and macOS for a bounded time, so a hung monitor costs the crash
//! its dump but never holds the process (Windows' wait has no bound yet).
//!
//! A panic the app recovers from (an IO callback, a decode worker, an off-thread shader build)
//! also asks for a dump, so the monitor outlives its dumps: it numbers them (`<run>.dmp`, then
//! `<run>.1.dmp`, `<run>.2.dmp`…) and keeps serving, and the app connects again for each panic dump
//! (see `Connection`), so a native crash during it or later in the run still gets its own dump.
//!
//! The monitor's stdin is a pipe whose write end only the app holds, and the app never writes
//! to it. When the app goes away for any reason (clean exit, crash after its dump, `SIGKILL`),
//! the OS closes the pipe and the monitor sees end-of-file and exits. No polling, no pid checks.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, LocalKey};
use std::time::Duration;

use crash_handler::{CrashEventResult, CrashHandler};
use minidumper::{Client, LoopAction, MinidumpBinary, Server, ServerHandler, SocketName};

use crate::{minidump_edit, report};

/// The private flag that turns a launch of the app's executable into a crash monitor.
const MONITOR_FLAG: &str = "--sapphire-crash-monitor";

/// How long the app waits for a freshly launched monitor to accept its connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long [`MonitorCapture`]'s drop waits for the monitor to exit before killing it.
const EXIT_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a dump request may wait on the monitor, on Linux (see `bound_requests`). A dump takes
/// well under a second; a monitor that hasn't answered by then is hung, and the game must still end.
/// macOS's minidumper bounds its own requests (2 s to send, 5 s for the answer).
#[cfg(target_os = "linux")]
const DUMP_TIMEOUT: Duration = Duration::from_secs(10);

/// Waiting on the monitor polls with exponential backoff from [`FIRST_POLL_DELAY`] up to
/// [`MAX_POLL_DELAY`]: the monitor is usually ready, or gone, within a few milliseconds, which a
/// fixed 20 ms delay turned into a 20–40 ms wait at every launch and exit.
const FIRST_POLL_DELAY: Duration = Duration::from_millis(1);
const MAX_POLL_DELAY: Duration = Duration::from_millis(20);

/// `sun_path` holds 104 bytes on macOS and 108 on Windows, including the terminating NUL.
#[cfg(not(target_os = "linux"))]
const MAX_SOCKET_PATH_LEN: usize = 103;

/// Why native capture could not start. Only ever logged: [`crate::install`] falls back to panics.
#[derive(Debug, thiserror::Error)]
pub(crate) enum MonitorError {
    #[error("cannot locate the current executable: {0}")]
    CurrentExe(io::Error),
    #[cfg(not(target_os = "linux"))]
    #[error("cannot name the monitor socket: {0}")]
    SocketName(String),
    #[error("cannot launch the crash monitor: {0}")]
    Spawn(io::Error),
    #[error("the crash monitor exited before accepting a connection ({0})")]
    MonitorExited(ExitStatus),
    #[error("cannot connect to the crash monitor: {0}")]
    Connect(minidumper::Error),
    #[error("cannot attach the crash handler: {0}")]
    Handler(crash_handler::Error),
}

/// The link to the active monitor, so the panic hook can ask it for a dump of the panicking
/// thread (`request_panic_dump`). [`MonitorCapture`] fills it at start and empties it on drop,
/// which detaches the crash handler.
static LINK: Mutex<Option<Link>> = Mutex::new(None);

thread_local! {
    /// Set while this thread asks the monitor for a panic dump, so a panic raised inside that
    /// request (in crash-handler or minidumper) doesn't ask again and deadlock on [`LINK`].
    static REQUESTING: Cell<bool> = const { Cell::new(false) };
}

/// The app side: a running monitor plus the crash handler that talks to it (in [`LINK`]).
pub(crate) struct MonitorCapture {
    /// Behind a lock so `is_active` can poll it through `&self`.
    monitor: Mutex<Child>,
    lifeline: Option<ChildStdin>,
}

/// The crash handler and the connection its crash event requests dumps through.
struct Link {
    handler: CrashHandler,
    connection: Arc<Connection>,
    socket: SocketId,
}

/// The monitor connection the crash event sends its dump request through.
///
/// minidumper's server closes a connection once it has written a dump for it, and keeps serving.
/// So a panic dump gets a connection of its own, made before it's asked for: whichever thread asks
/// first takes that, and a crash on another thread meanwhile still has the current one. Where it
/// couldn't be made, the dump uses the current connection up, and the app connects again after it.
/// The crash event reaches both with atomic operations, which are safe in a signal handler. A used
/// connection is retired rather than freed, because a crash on another thread may be using it;
/// retired connections (at most one per panic dump) are freed with the handler.
struct Connection {
    current: AtomicPtr<Client>,
    /// A panic dump's connection until a request takes it. `retired` owns it from the start.
    spare: AtomicPtr<Client>,
    /// Boxed so a retired client stays at the address a crash event may have loaded.
    #[allow(clippy::vec_box)]
    retired: Mutex<Vec<Box<Client>>>,
}

impl Connection {
    fn new(client: Client) -> Self {
        Self {
            current: AtomicPtr::new(Box::into_raw(Box::new(client))),
            spare: AtomicPtr::new(ptr::null_mut()),
            retired: Mutex::new(Vec::new()),
        }
    }

    /// Sends a crash's dump request and waits until the monitor has written the dump.
    /// Async-signal-safe: no allocation and no locks.
    fn request_dump(&self, context: &crash_handler::CrashContext) -> bool {
        self.take().is_some_and(|client| client.request_dump(context).is_ok())
    }

    /// The connection for one request: the spare, which no other request then gets, or the current one.
    fn take(&self) -> Option<&Client> {
        let spare = self.spare.swap(ptr::null_mut(), Ordering::AcqRel);
        let client = if spare.is_null() { self.current.load(Ordering::Acquire) } else { spare };
        // SAFETY: a non-null pointer here came from `Box::into_raw` and is freed only in `drop`,
        // after the crash handler holding this connection has been detached: a replaced client
        // moves to `retired` instead, where a spare is all along.
        unsafe { client.as_ref() }
    }

    /// Has the next request use `client`, leaving the current connection for one that comes after it.
    fn lend(&self, client: Client) {
        let spare = Box::into_raw(Box::new(client));
        // SAFETY: `spare` came from `Box::into_raw` just now, and only `retired` owns it. It's freed
        // with that, after the handler whose event may take it.
        self.retire(unsafe { Box::from_raw(spare) });
        self.spare.store(spare, Ordering::Release);
    }

    fn is_connected(&self) -> bool {
        !self.current.load(Ordering::Acquire).is_null()
    }

    /// Makes `client` the connection crash events use; `None` leaves them none.
    fn replace(&self, client: Option<Client>) {
        let new = client.map_or(ptr::null_mut(), |client| Box::into_raw(Box::new(client)));
        let old = self.current.swap(new, Ordering::AcqRel);
        if !old.is_null() {
            // SAFETY: `old` came from `Box::into_raw` and was just unpublished; it is retired, not
            // freed, because a crash event on another thread may have loaded it already.
            self.retire(unsafe { Box::from_raw(old) });
        }
    }

    fn retire(&self, client: Box<Client>) {
        self.retired.lock().unwrap_or_else(|poison| poison.into_inner()).push(client);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let current = *self.current.get_mut();
        if !current.is_null() {
            // SAFETY: dropping the last `Arc` means the crash handler (whose event held the other)
            // is detached, so nothing can be using the client any more.
            drop(unsafe { Box::from_raw(current) });
        }
    }
}

impl MonitorCapture {
    pub(crate) fn start(dump_dir: &Path, run_id: &str) -> Result<Self, MonitorError> {
        let exe = std::env::current_exe().map_err(MonitorError::CurrentExe)?;
        let socket = SocketId::new(run_id)?;
        let mut monitor = Command::new(exe)
            .arg(MONITOR_FLAG)
            .arg(socket.as_str())
            .arg(dump_dir)
            .arg(run_id)
            // The guard that stops a self-spawn fork bomb if the app forgot
            // `run_monitor_if_requested()`: a child that reaches `install()` sees this and exits
            // (see `crate::install`). It is also inherited by any process the monitor spawns.
            .env(crate::MONITOR_ENV, "1")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(MonitorError::Spawn)?;
        let lifeline = monitor.stdin.take();

        let attached = connect(&socket, &mut monitor).and_then(|client| {
            bound(&socket);
            let connection = Arc::new(Connection::new(client));
            let event_connection = Arc::clone(&connection);
            // SAFETY: the event runs in a crashed process (inside a signal handler on Linux), so
            // it must not allocate or take locks the crashing code might hold. It only takes a
            // connection atomically and calls `Client::request_dump`, which sends a
            // fixed-size message over the already-connected socket (a Mach message on macOS) and
            // blocks on the monitor's acknowledgement.
            // On Linux the context is first copied (on the signal stack, about 1.6 KB on x86-64) with the
            // fault's address put back where the minidump writer reads it (see `siginfo`).
            let event = unsafe {
                crash_handler::make_crash_event(move |context| {
                    #[cfg(target_os = "linux")]
                    let corrected;
                    #[cfg(target_os = "linux")]
                    let context = match crate::siginfo::fault_address_of(context) {
                        Some(address) => {
                            corrected = {
                                let mut copy = context.clone();
                                copy.siginfo.ssi_addr = address;
                                copy
                            };
                            &corrected
                        }
                        None => context,
                    };
                    CrashEventResult::Handled(event_connection.request_dump(context))
                })
            };
            let handler = CrashHandler::attach(event).map_err(MonitorError::Handler)?;
            Ok((handler, connection))
        });
        let (handler, connection) = match attached {
            Ok(attached) => attached,
            Err(err) => {
                // Dropping the lifeline would stop it too, but don't leave it to chance.
                let _ = monitor.kill();
                let _ = monitor.wait();
                return Err(err);
            }
        };

        // With Yama's `ptrace_scope = 1`, only the process named here may read our memory.
        #[cfg(target_os = "linux")]
        handler.set_ptracer(Some(monitor.id()));

        // Publish the link so the panic hook can request a dump of a panicking thread.
        *lock_link() = Some(Link { handler, connection, socket });

        Ok(Self { monitor: Mutex::new(monitor), lifeline })
    }

    /// Whether a native crash would get a dump now: the monitor is running and the crash
    /// handler has a connection to it.
    pub(crate) fn is_active(&self) -> bool {
        let connected = lock_link().as_ref().is_some_and(|link| link.connection.is_connected());
        let mut monitor = self.monitor.lock().unwrap_or_else(|poison| poison.into_inner());
        connected && matches!(monitor.try_wait(), Ok(None))
    }
}

impl Drop for MonitorCapture {
    fn drop(&mut self) {
        // Detach first, so no crash request can reach a monitor that is shutting down.
        // The private socket directory, if any, outlives the server.
        let socket = lock_link().take().map(|link| link.socket);
        // Closing the lifeline tells the monitor to exit.
        self.lifeline = None;
        let monitor = self.monitor.get_mut().unwrap_or_else(|poison| poison.into_inner());
        Self::shutdown(monitor, socket);
    }
}

impl MonitorCapture {
    fn shutdown(monitor: &mut Child, socket: Option<SocketId>) {
        let mut backoff = Backoff::new(EXIT_TIMEOUT);
        loop {
            match monitor.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if backoff.sleep() => {}
                Ok(None) | Err(_) => {
                    tracing::warn!(target: "sapphire::crash", "the crash monitor did not shut down cleanly; killing it");
                    let _ = monitor.kill();
                    if monitor.wait().is_err() {
                        return;
                    }
                    break;
                }
            }
        }
        // Only the parent knows the name belongs to this run. A killed server never
        // runs its destructor, so remove its leftover socket once it has exited.
        #[cfg(not(target_os = "linux"))]
        if let Some(socket) = &socket {
            socket.unlink();
        }
        drop(socket);
    }
}

fn lock_link() -> MutexGuard<'static, Option<Link>> {
    // The slot only holds handles; a poisoned lock carries no broken invariant.
    LINK.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Asks the active monitor to write a minidump of the calling (panicking) thread, over a
/// connection of its own, so native crashes and later panics still reach the monitor.
///
/// Returns whether the dump was written: `false` without a monitor, or when this thread is
/// already asking (a panic inside the request). The crash handler's `simulate_*` path runs our
/// crash event, which requests the dump and blocks until it is written. The monitor keeps
/// running, but closes the connection the dump came through. If it had none of its own, this
/// connects again; if that fails, the monitor is gone and native capture is off (`is_active`).
pub(crate) fn request_panic_dump() -> bool {
    if REQUESTING.try_with(|requesting| requesting.replace(true)).unwrap_or(true) {
        return false;
    }
    let _reset = ResetOnDrop(&REQUESTING);
    let guard = lock_link();
    let Some(link) = guard.as_ref() else {
        return false;
    };
    // Under `panic = "abort"` nothing runs on after the dump, so the current connection will do.
    let lent = !cfg!(panic = "abort")
        && Client::with_name(link.socket.name()).is_ok_and(|client| {
            bound(&link.socket);
            link.connection.lend(client);
            true
        });
    let dumped = simulate_crash(&link.handler);
    if lent {
        return dumped;
    }
    if dumped && cfg!(panic = "abort") {
        // Under `panic = "abort"` (the shipping profile) no panic is recovered: the abort that
        // follows would only write this dump again, so leave the crash event no connection.
        link.connection.replace(None);
        return dumped;
    }
    match Client::with_name(link.socket.name()) {
        Ok(client) => {
            bound(&link.socket);
            link.connection.replace(Some(client));
        }
        Err(err) => {
            link.connection.replace(None);
            tracing::warn!(
                target: "sapphire::crash",
                "cannot reconnect to the crash monitor after a panic dump; native crash capture is off: {err}",
            );
        }
    }
    dumped
}

/// Clears a thread-local flag when dropped, unwinding included.
struct ResetOnDrop(&'static LocalKey<Cell<bool>>);

impl Drop for ResetOnDrop {
    fn drop(&mut self) {
        let _ = self.0.try_with(|flag| flag.set(false));
    }
}

/// Runs the crash event for the calling thread as if it had crashed.
///
/// On Linux, crash-handler holds its handler's lock while the event runs, outside any signal
/// handler, so a fault on this thread meanwhile would enter its signal handler and wait on that lock
/// forever. The fault signals are blocked on this thread for the request, and a blocked fault is
/// delivered with its default action: the process ends in that signal. (A real crash's handler runs
/// with them blocked already: crash-handler's `sa_mask`.) A signal sent from elsewhere waits until
/// the request is done. An `abort` would still re-enter, as glibc unblocks `SIGABRT`; the event
/// calls nothing that aborts.
fn simulate_crash(handler: &CrashHandler) -> bool {
    #[cfg(target_os = "linux")]
    {
        use crash_handler::Signal;
        let _blocked = FaultsBlocked::new();
        matches!(handler.simulate_signal(Signal::Abort as u32), CrashEventResult::Handled(true))
    }
    #[cfg(target_os = "macos")]
    {
        handler.simulate_exception(None)
    }
    #[cfg(target_os = "windows")]
    {
        matches!(handler.simulate_exception(None), CrashEventResult::Handled(true))
    }
}

/// Bounds how long this process's requests to the monitor at `socket` can wait, where minidumper
/// doesn't: on Linux (see `bound_requests`). Windows' requests stay unbounded: its socket can't be
/// found from outside minidumper. Failing is logged, and capture goes on unbounded.
fn bound(socket: &SocketId) {
    #[cfg(target_os = "linux")]
    {
        let unbounded = match bound_requests(socket, DUMP_TIMEOUT) {
            Ok(0) => "no connection to it was found".to_owned(),
            Ok(_) => return,
            Err(err) => err.to_string(),
        };
        tracing::warn!(
            target: "sapphire::crash",
            "a hung crash monitor would hold a crash, as its requests can't be bounded: {unbounded}",
        );
    }
    #[cfg(not(target_os = "linux"))]
    let _ = socket;
}

/// Bounds every send and receive on this process's connections to the monitor at `socket` by
/// `timeout`, and returns how many it bounded. minidumper's client waits for the monitor's answer
/// with a blocking `recv` that has no timeout, and its socket is private, so the connections are
/// found among this process's descriptors by the name of the socket at their other end. A crash's
/// request then fails once `timeout` has passed (`EAGAIN`), crash-handler puts the earlier signal
/// handlers back, and the signal ends the process as it would have without capture.
///
/// It can't help with a monitor that hangs after it has stopped the process's threads to read them
/// (`ptrace`): only the monitor's own exit lets them go.
#[cfg(target_os = "linux")]
fn bound_requests(socket: &SocketId, timeout: Duration) -> io::Result<usize> {
    let timeval = libc::timeval {
        tv_sec: libc::time_t::try_from(timeout.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_usec: libc::suseconds_t::from(timeout.subsec_micros()),
    };
    let mut bounded = 0;
    for entry in fs::read_dir("/proc/self/fd")? {
        let Some(fd) = entry?.file_name().to_str().and_then(|name| name.parse::<libc::c_int>().ok()) else {
            continue;
        };
        if !connected_to(fd, socket.as_str()) {
            continue;
        }
        for option in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
            // SAFETY: `timeval` is a valid `timeval` for the call's duration, and the length given is its
            // size. A descriptor closed since it was listed fails with `EBADF`, and nothing else is touched.
            let set = unsafe {
                libc::setsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    option,
                    (&raw const timeval).cast(),
                    socket_length::<libc::timeval>(),
                )
            };
            if set != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        bounded += 1;
    }
    Ok(bounded)
}

/// Whether `fd` is a Unix socket connected to the abstract socket `name`.
#[cfg(target_os = "linux")]
fn connected_to(fd: libc::c_int, name: &str) -> bool {
    // SAFETY: an all-zero `sockaddr_un` is a valid value of it.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let mut length = socket_length::<libc::sockaddr_un>();
    // SAFETY: `address` has room for `length` bytes, which `getpeername` writes at most, and it sets
    // `length` to the address's own. Any descriptor may be asked: one that isn't a socket fails.
    let got = unsafe { libc::getpeername(fd, (&raw mut address).cast(), &raw mut length) };
    if got != 0 || address.sun_family != libc::sa_family_t::try_from(libc::AF_UNIX).unwrap_or(0) {
        return false;
    }
    let path_length = usize::try_from(length)
        .unwrap_or(0)
        .saturating_sub(std::mem::offset_of!(libc::sockaddr_un, sun_path));
    // An abstract name: a NUL, then the name, with no terminator.
    let path = address.sun_path.get(..path_length).unwrap_or_default();
    path.split_first().is_some_and(|(&first, rest)| {
        first == 0 && rest.iter().map(|&c| u8::from_ne_bytes(c.to_ne_bytes())).eq(name.bytes())
    })
}

/// The size of a `T` passed to a socket call.
#[cfg(target_os = "linux")]
fn socket_length<T>() -> libc::socklen_t {
    libc::socklen_t::try_from(size_of::<T>()).unwrap_or(libc::socklen_t::MAX)
}

/// The synchronous fault signals, blocked on the calling thread until this is dropped, which puts
/// its earlier mask back.
#[cfg(target_os = "linux")]
struct FaultsBlocked(libc::sigset_t);

#[cfg(target_os = "linux")]
impl FaultsBlocked {
    fn new() -> Self {
        // SAFETY: both sets are plain storage that `sigemptyset` and `pthread_sigmask` fill in; the
        // signals added are valid ones.
        unsafe {
            let mut faults: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&raw mut faults);
            for signal in [libc::SIGILL, libc::SIGTRAP, libc::SIGBUS, libc::SIGFPE, libc::SIGSEGV] {
                libc::sigaddset(&raw mut faults, signal);
            }
            let mut previous: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, &raw const faults, &raw mut previous);
            Self(previous)
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for FaultsBlocked {
    fn drop(&mut self) {
        // SAFETY: `self.0` is the mask `pthread_sigmask` gave back in `new`, on this thread: the value
        // lives in `simulate_crash`'s frame.
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &raw const self.0, ptr::null_mut()) };
    }
}

/// Connects to the monitor, retrying while it starts up.
fn connect(socket: &SocketId, monitor: &mut Child) -> Result<Client, MonitorError> {
    let mut backoff = Backoff::new(CONNECT_TIMEOUT);
    loop {
        let error = match Client::with_name(socket.name()) {
            Ok(client) => return Ok(client),
            Err(error) => error,
        };
        if let Ok(Some(status)) = monitor.try_wait() {
            return Err(MonitorError::MonitorExited(status));
        }
        if !backoff.sleep() {
            return Err(MonitorError::Connect(error));
        }
    }
}

/// Sleeps between polls, doubling the delay from [`FIRST_POLL_DELAY`] up to [`MAX_POLL_DELAY`],
/// until `timeout` worth of sleeping has passed. Counting sleeps rather than reading a clock
/// keeps the OS clock out of this crate (rule R2); the timeout is a safety net, not a deadline.
struct Backoff {
    delay: Duration,
    slept: Duration,
    timeout: Duration,
}

impl Backoff {
    fn new(timeout: Duration) -> Self {
        Self { delay: FIRST_POLL_DELAY, slept: Duration::ZERO, timeout }
    }

    /// Sleeps before the next poll, or returns `false` once the timeout is used up.
    fn sleep(&mut self) -> bool {
        if self.slept >= self.timeout {
            return false;
        }
        thread::sleep(self.delay);
        self.slept += self.delay;
        self.delay = (self.delay * 2).min(MAX_POLL_DELAY);
        true
    }
}

/// The monitor's socket name, unique per run: an abstract socket on Linux (nothing to clean up
/// on disk) and a path in the temp directory elsewhere. On macOS the path doubles as the name of
/// the Mach port that carries the crash context.
struct SocketId {
    address: String,
    #[cfg(target_os = "macos")]
    private: bool,
}

impl SocketId {
    fn new(run_id: &str) -> Result<Self, MonitorError> {
        #[cfg(target_os = "linux")]
        {
            Ok(Self { address: format!("sapphire-crash-{run_id}.sock") })
        }
        #[cfg(not(target_os = "linux"))]
        {
            Self::in_dir(&std::env::temp_dir(), run_id)
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn in_dir(dir: &Path, run_id: &str) -> Result<Self, MonitorError> {
        let path = dir.join(format!("sapphire-crash-{run_id}.sock"));
        let address = path.into_os_string().into_string().map_err(|path| {
            MonitorError::SocketName(format!("{} is not UTF-8", Path::new(&path).display()))
        })?;
        if address.len() > MAX_SOCKET_PATH_LEN {
            #[cfg(target_os = "windows")]
            return Err(MonitorError::SocketName(format!("{address} is too long for a Unix socket")));
            #[cfg(target_os = "macos")]
            {
                use std::os::unix::fs::DirBuilderExt;
                // An isolated worker's TMPDIR can be too long for sun_path. Claim a private
                // directory before connecting. Never use a directory that was already there.
                let dir = private_dir(run_id);
                fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|error| {
                    MonitorError::SocketName(format!("{address} is too long and can't create {dir}: {error}"))
                })?;
                return Ok(Self { address: format!("{dir}/monitor.sock"), private: true });
            }
        }
        Ok(Self {
            address,
            #[cfg(target_os = "macos")]
            private: false,
        })
    }

    fn as_str(&self) -> &str {
        &self.address
    }

    #[cfg(target_os = "macos")]
    fn unlink(&self) {
        use std::os::unix::fs::FileTypeExt;
        let path = Path::new(&self.address);
        if path.symlink_metadata().is_ok_and(|meta| meta.file_type().is_socket()) {
            let _ = fs::remove_file(path);
        }
    }

    /// Windows has no file type for a socket, but the name is this run's alone.
    #[cfg(target_os = "windows")]
    fn unlink(&self) {
        let _ = fs::remove_file(&self.address);
    }

    fn name(&self) -> SocketName<'_> {
        #[cfg(target_os = "linux")]
        {
            SocketName::abstract_namespace(&self.address)
        }
        #[cfg(not(target_os = "linux"))]
        {
            SocketName::path(&self.address)
        }
    }
}

#[cfg(target_os = "macos")]
fn private_dir(run_id: &str) -> String {
    format!("/tmp/sapphire-crash-{run_id}")
}

/// Both ends can outlive the other. The server unlinks its socket normally. The app can do
/// so too when the monitor died. Never recursively remove anything in the directory.
#[cfg(target_os = "macos")]
impl Drop for SocketId {
    fn drop(&mut self) {
        if self.private {
            self.unlink();
            if let Some(dir) = Path::new(&self.address).parent() {
                let _ = fs::remove_dir(dir);
            }
        }
    }
}

/// The monitor's command line, after [`MONITOR_FLAG`].
#[derive(Debug, PartialEq, Eq)]
struct MonitorArgs {
    socket: String,
    dump_dir: PathBuf,
    run_id: String,
}

impl MonitorArgs {
    fn parse(mut args: impl Iterator<Item = OsString>) -> Option<Self> {
        let socket = args.next()?.into_string().ok()?;
        let dump_dir = PathBuf::from(args.next()?);
        let run_id = args.next()?.into_string().ok()?;
        if args.next().is_some() || socket.is_empty() || !report::is_valid_run_id(&run_id) {
            return None;
        }
        Some(Self { socket, dump_dir, run_id })
    }
}

/// The monitor side: if this process is a monitor, serve until the app is gone, then exit.
pub(crate) fn run_if_requested() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(MONITOR_FLAG)) {
        return;
    }
    // A monitor runs before the app sets up logging, so it has no `tracing` subscriber. Its
    // stderr is the app's, which is where these rare messages are most likely to be seen.
    let code = match MonitorArgs::parse(args) {
        Some(args) => match serve(args) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("sapphire_crash monitor: {err}");
                1
            }
        },
        None => {
            eprintln!("sapphire_crash monitor: usage: {MONITOR_FLAG} <socket> <dump-dir> <run-id>");
            2
        }
    };
    std::process::exit(code);
}

fn serve(args: MonitorArgs) -> Result<(), minidumper::Error> {
    let socket = SocketId {
        #[cfg(target_os = "macos")]
        private: args.socket == format!("{}/monitor.sock", private_dir(&args.run_id)),
        address: args.socket,
    };
    let mut server = Server::with_name(socket.name())?;
    let shutdown = Arc::new(AtomicBool::new(false));
    watch_lifeline(Arc::clone(&shutdown))?;
    let writer = DumpWriter::new(args.dump_dir, args.run_id);
    server.run(Box::new(writer), &shutdown, None)
}

/// Sets `shutdown` once stdin reaches end-of-file, which happens when the app is gone.
fn watch_lifeline(shutdown: Arc<AtomicBool>) -> io::Result<()> {
    thread::Builder::new().name("sapphire-crash-lifeline".into()).spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut buf = [0u8; 64];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => {}
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        shutdown.store(true, Ordering::Relaxed);
    })?;
    Ok(())
}

/// Writes the app's minidumps, `<run>.dmp` and then `<run>.<n>.dmp`, each through its
/// `.partial` file.
///
/// It keeps serving after a dump: a panic the app recovered from asks for one too, and the run
/// goes on. The lifeline ends the monitor once the app is gone.
struct DumpWriter {
    dump_dir: PathBuf,
    run_id: String,
    /// Dumps started so far, which numbers the next one.
    started: AtomicU32,
    /// The final name of the dump being written; the server writes one at a time.
    writing: Mutex<Option<String>>,
    /// The executable's file name, which macOS's dumps leave out (`minidump_edit`). The monitor is the
    /// app's own executable.
    executable: Option<String>,
    /// The player's home directory, whose name dumps mask (`minidump_edit`). The monitor runs with the
    /// app's environment.
    home: Option<String>,
    /// That environment, each variable `NAME=value`, which macOS's dumps hold in a stack alone (`minidump_edit`).
    variables: Vec<Vec<u8>>,
}

impl DumpWriter {
    fn new(dump_dir: PathBuf, run_id: String) -> Self {
        let executable = cfg!(target_os = "macos")
            .then(std::env::current_exe)
            .and_then(Result::ok)
            .and_then(|path| path.file_name()?.to_str().map(str::to_owned));
        let home = std::env::home_dir().and_then(|home| home.into_os_string().into_string().ok());
        let variables = std::env::vars_os()
            .filter(|_| cfg!(target_os = "macos"))
            .map(|(name, value)| [name.as_encoded_bytes(), b"=", value.as_encoded_bytes()].concat())
            .collect();
        Self {
            dump_dir,
            run_id,
            started: AtomicU32::new(0),
            writing: Mutex::new(None),
            executable,
            home,
            variables,
        }
    }

    fn lock_writing(&self) -> MutexGuard<'_, Option<String>> {
        self.writing.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn finish(&self, dump: MinidumpBinary, final_name: &str) -> io::Result<()> {
        let edits = minidump_edit::Edits {
            environment: cfg!(target_os = "linux"),
            variables: &self.variables,
            home: self.home.as_deref(),
            executable: self.executable.as_deref(),
        };
        Self::publish(dump, &self.dump_dir.join(final_name), |source, out| {
            minidump_edit::apply(source, out, &edits)
        })
    }

    /// Keep the writer's dump locked and untouched until the edited copy has reached disk.
    fn publish(
        mut dump: MinidumpBinary,
        final_path: &Path,
        edit: impl FnOnce(&mut File, &mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        let staged = dump.path.with_extension("edit.partial");
        // Create exclusively so the scratch file cannot alias the original.
        let result = File::create_new(&staged).and_then(|mut out| {
            let _ = out.try_lock();
            let result = edit(&mut dump.file, &mut out)
                .and_then(|()| report::flush(&out))
                .and_then(|()| fs::rename(&staged, final_path));
            if result.is_err() {
                let _ = fs::remove_file(&staged);
            }
            result
        });
        match result {
            Ok(()) => {
                let _ = fs::remove_file(&dump.path);
                Ok(())
            }
            Err(err) => {
                eprintln!("sapphire_crash monitor: keeping the unedited minidump: {err}");
                report::flush(&dump.file)?;
                fs::rename(&dump.path, final_path)
            }
        }
    }
}

impl ServerHandler for DumpWriter {
    fn create_minidump_file(&self) -> Result<(File, PathBuf), io::Error> {
        let seq = self.started.fetch_add(1, Ordering::Relaxed);
        let name = report::minidump_file_name(&self.run_id, seq);
        let path = self.dump_dir.join(report::partial_name(&name));
        // Locked until `finish` has renamed it and the dump's file is dropped, so another
        // process's startup cleanup leaves it alone (`report::cleanup_stale_partials`).
        let file = report::create_partial(&path)?;
        *self.lock_writing() = Some(name);
        Ok((file, path))
    }

    fn on_minidump_created(&self, result: Result<MinidumpBinary, minidumper::Error>) -> LoopAction {
        if let Some(name) = self.lock_writing().take()
            && let Err(err) = result.map_err(io::Error::other).and_then(|dump| self.finish(dump, &name))
        {
            eprintln!("sapphire_crash monitor: failed to write the minidump: {err}");
            let _ = fs::remove_file(self.dump_dir.join(report::partial_name(&name)));
        }
        // A dump doesn't mean the app is gone: a recovered panic asks for one and the run goes
        // on, so keep serving until the lifeline closes.
        LoopAction::Continue
    }

    fn on_message(&self, _kind: u32, _buffer: Vec<u8>) {
        // The app sends no messages yet. App state for dumps comes with breadcrumbs (spec §5.2).
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_edit_publishes_the_whole_original() {
        use std::io::Write;
        let dir = crate::test_support::ScratchDir::new("edit");
        let path = dir.path().join("sample.dmp.partial");
        let published = dir.path().join("sample.dmp");
        let mut file = report::create_partial(&path).unwrap();
        let mut original = [0u8; 32];
        original[..4].copy_from_slice(b"MDMP");
        file.write_all(&original).unwrap();
        let dump = MinidumpBinary { file, path, contents: None };
        DumpWriter::publish(dump, &published, |_, out| {
            out.write_all(b"MDMPchanged")?;
            Err(io::Error::other("storage failure"))
        })
        .unwrap();
        assert_eq!(fs::read(published).unwrap(), original);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// The monitor closes the connection a dump came through, so a crash on another thread as a panic's dump
    /// ends must not be left with that one.
    #[test]
    fn a_panic_dump_leaves_the_current_connection_to_a_crash() {
        let dir = crate::test_support::ScratchDir::new("spare");
        let run = report::new_run_id(125, std::process::id());
        let socket = SocketId::new(&run).unwrap();
        let connected = || {
            let mut backoff = Backoff::new(CONNECT_TIMEOUT);
            loop {
                match Client::with_name(socket.name()) {
                    Ok(client) => return Some(client),
                    Err(_) if backoff.sleep() => {}
                    Err(_) => return None,
                }
            }
        };
        let shutdown = AtomicBool::new(false);
        let clients = thread::scope(|scope| {
            scope.spawn(|| {
                let mut server = Server::with_name(socket.name()).unwrap();
                let writer = DumpWriter::new(dir.path().to_owned(), run.clone());
                server.run(Box::new(writer), &shutdown, None).unwrap();
            });
            let clients = [connected(), connected()];
            shutdown.store(true, Ordering::Relaxed);
            clients
        });
        let [Some(first), Some(second)] = clients else { panic!("the monitor took no connection") };

        let connection = Connection::new(first);
        let current = connection.current.load(Ordering::Acquire).cast_const();
        connection.lend(second);
        let of_the_panic = ptr::from_ref(connection.take().unwrap());
        let of_the_crash = ptr::from_ref(connection.take().unwrap());
        assert_ne!(of_the_panic, current);
        assert_eq!(of_the_crash, current);
        assert!(connection.is_connected());
    }

    fn args(list: &[&str]) -> impl Iterator<Item = OsString> {
        list.iter().map(OsString::from).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn backoff_doubles_up_to_the_cap_and_gives_up_at_the_timeout() {
        let mut backoff = Backoff::new(Duration::from_millis(5));
        assert!(backoff.sleep() && backoff.sleep() && backoff.sleep(), "1, 2 and 4 ms");
        assert!(!backoff.sleep(), "7 ms slept is past the 5 ms timeout");

        let mut backoff = Backoff { delay: MAX_POLL_DELAY / 2, ..Backoff::new(Duration::from_secs(1)) };
        assert!(backoff.sleep());
        assert!(backoff.sleep());
        assert_eq!(backoff.delay, MAX_POLL_DELAY, "capped");
    }

    /// A fault while a panic's dump is being asked for ends the process in its signal. Unblocked,
    /// it entered crash-handler's signal handler, which waited forever on the lock that the request
    /// held. The fault happens in a child: this test binary again, running only this test.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_fault_during_a_panic_dump_ends_the_process() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{Command, Stdio};

        const CHILD: &str = "SAPPHIRE_CRASH_TEST_FAULT_IN_DUMP";
        const POLL: Duration = Duration::from_millis(20);
        if std::env::var_os(CHILD).is_some() {
            let fault = |_: &crash_handler::CrashContext| {
                // SAFETY: none, by design: a write through a null pointer raises SIGSEGV.
                unsafe { ptr::null_mut::<u32>().write_volatile(0xDEAD) };
                CrashEventResult::Handled(true)
            };
            // SAFETY: none, by design: the event faults, which is what the test checks.
            let event = unsafe { crash_handler::make_crash_event(fault) };
            let handler = CrashHandler::attach(event).expect("attach the handler");
            simulate_crash(&handler);
            std::process::exit(0);
        }
        let mut child = Command::new(std::env::current_exe().expect("current exe"))
            .args(["--exact", "monitor::tests::a_fault_during_a_panic_dump_ends_the_process", "--nocapture"])
            .env(CHILD, "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn the child");
        let mut waited = Duration::ZERO;
        let status = loop {
            if let Some(status) = child.try_wait().expect("poll the child") {
                break status;
            }
            if waited >= Duration::from_secs(30) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the fault waited on crash-handler's lock for {waited:?}");
            }
            thread::sleep(POLL);
            waited += POLL;
        };
        assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
    }

    #[test]
    fn parses_monitor_arguments() {
        let parsed = MonitorArgs::parse(args(&["/tmp/s.sock", "/data/crashes", "0001761300000123-42"]));
        assert_eq!(
            parsed,
            Some(MonitorArgs {
                socket: "/tmp/s.sock".into(),
                dump_dir: PathBuf::from("/data/crashes"),
                run_id: "0001761300000123-42".into(),
            })
        );
    }

    #[test]
    fn rejects_malformed_monitor_arguments() {
        assert_eq!(MonitorArgs::parse(args(&[])), None);
        assert_eq!(MonitorArgs::parse(args(&["s", "/d"])), None);
        assert_eq!(MonitorArgs::parse(args(&["s", "/d", "../../etc"])), None);
        assert_eq!(MonitorArgs::parse(args(&["", "/d", "1-2"])), None);
        assert_eq!(MonitorArgs::parse(args(&["s", "/d", "1-2", "extra"])), None);
    }

    #[test]
    fn socket_names_fit_the_platform_limit() {
        let socket = SocketId::new(&report::new_run_id(u64::MAX / 1000, u32::MAX)).expect("socket name");
        #[cfg(not(target_os = "linux"))]
        assert!(socket.as_str().len() <= MAX_SOCKET_PATH_LEN);
        assert!(socket.as_str().contains("sapphire-crash-"));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_killed_monitor_leaves_no_socket() {
        let run = report::new_run_id(124, std::process::id());
        #[cfg(target_os = "macos")]
        let (dir, mut monitor) = (PathBuf::from("/tmp"), Command::new("/bin/sleep"));
        #[cfg(target_os = "windows")]
        let (dir, mut monitor) = (std::env::temp_dir(), Command::new("ping"));
        let socket = SocketId::in_dir(&dir, &run).unwrap();
        let path = PathBuf::from(socket.as_str());
        #[cfg(target_os = "macos")]
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        // The standard library binds no socket there. The file a bound one leaves is removed the same way.
        #[cfg(target_os = "windows")]
        fs::write(&path, "").unwrap();
        assert!(path.exists());
        #[cfg(target_os = "macos")]
        monitor.arg("30");
        #[cfg(target_os = "windows")]
        monitor.args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null());
        MonitorCapture::shutdown(&mut monitor.spawn().unwrap(), Some(socket));
        assert!(!path.exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_socket_paths_count_bytes_and_reserve_a_private_fallback() {
        let run = report::new_run_id(123, std::process::id());
        let prefix = "/tmp/é";
        let overhead = format!("{prefix}/sapphire-crash-{run}.sock").len();
        for bytes in [102, 103, 104] {
            let dir = PathBuf::from(format!("{prefix}{}", "x".repeat(bytes - overhead)));
            let socket = SocketId::in_dir(&dir, &run).unwrap();
            if bytes <= MAX_SOCKET_PATH_LEN {
                assert_eq!(socket.as_str().len(), bytes);
                assert!(!socket.private);
            } else {
                assert!(socket.private);
                assert!(socket.as_str().len() <= MAX_SOCKET_PATH_LEN);
                let private = PathBuf::from(private_dir(&run));
                assert!(private.is_dir());
                assert!(SocketId::in_dir(&dir, &run).is_err(), "a collision must refuse");
                drop(socket);
                assert!(!private.exists());
            }
        }
    }

    #[test]
    fn run_if_requested_returns_for_a_normal_launch() {
        // The test harness is not launched with the monitor flag, so this must return.
        run_if_requested();
    }
}
