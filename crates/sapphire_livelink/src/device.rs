//! The device half: [`LiveLink`], which takes connections on threads of its own and hands what
//! they push to the app as [`Push`]es, once a frame; and [`ReloadTracker`], which answers pushed
//! packs once their reloads land.

use std::fmt;
use std::io::{self, BufReader, BufWriter, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use sapphire_assets::{AssetChange, AssetStats, MountError};
use sapphire_core::cvar::{CvarKind, CvarRegistry};

use crate::LOG_TARGET;
use crate::packs::{LivePacks, PackPlan, PushedPack};
use crate::protocol::{
    AssetFailure, AssetGeneration, CvarStatus, CvarStatusKind, DEFAULT_PORT, LinkError, MAX_FRAME,
    PackOutcome, Preamble, Reply, ReplyBody, Request, RequestBody, SourceFile, TerrainEdit, read_frame,
    write_frame,
};

/// How long a connection to a listening device has to send its preamble.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a device that dials ([`LinkMode::Connect`]) waits before dialing again, and a
/// listening one before listening again after its socket failed.
const RETRY: Duration = Duration::from_secs(1);
/// Pushes waiting for the app. A full queue holds a connection's reader back, never the app.
const PUSH_QUEUE: usize = 16;
/// Replies queued for one connection and not yet written. Past these its reader waits for its
/// writer before taking another request, so a tool that stops reading stops only its own
/// connection, and every reply it was promised is still written if it reads again.
const REPLY_QUEUE: usize = 16;
/// Requests the app has yet to answer, across all connections. A request's slot goes when its
/// reply is queued, so this bounds the app's work and never waits on a socket.
const IN_FLIGHT_REQUESTS: usize = 16;
/// Connections served at once; more are closed as they come.
const MAX_CONNECTIONS: u32 = 8;
/// The longest name a connection hands the app (a cvar's and its value, a document's origin
/// and type, a shader file's, a pack's): they are short words, numbers and file names, so a
/// longer one is refused on the connection's thread, and the app never looks it up, keeps it or
/// quotes it in its messages.
const MAX_NAME: usize = 1 << 10;
/// The longest error message a reply carries: longer ones keep their start and say how much was
/// cut.
const MAX_ERROR: usize = 64 << 10;

/// How a device takes connections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkMode {
    /// Listens at this address. The default, [`LinkMode::LOOPBACK`], takes connections from
    /// the same machine only: the desktop itself, the iOS Simulator's host, and USB forwards
    /// (`iproxy`, `adb forward`), which arrive on the device's loopback. An address on the LAN
    /// (`0.0.0.0:7811`) is an explicit opt-in: see the crate docs' security section.
    Listen(SocketAddr),
    /// Dials a tool listening at this address, and dials again whenever the connection drops:
    /// for `adb reverse`, where the device's loopback leads to the desktop.
    Connect(SocketAddr),
}

impl LinkMode {
    /// Listening on the loopback interface at [`DEFAULT_PORT`].
    pub const LOOPBACK: Self =
        Self::Listen(SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_PORT));
}

impl Default for LinkMode {
    fn default() -> Self {
        Self::LOOPBACK
    }
}

/// Something a connection pushed, for the app to apply on its own thread, between frames, and
/// answer through its `reply`.
#[derive(Debug)]
pub enum Push {
    /// The app's state: answer with [`ReplyBody::Status`].
    Status { reply: Responder },
    /// A cvar to set: [`set_cvar`] applies it.
    Cvar { name: String, value: String, reply: Responder },
    /// Every cvar, for a tool's panel: [`list_cvars`] answers.
    Cvars { reply: Responder },
    /// A document whose envelope names `type_name`, for the app to hand to that type's owner.
    Document { origin: String, type_name: String, text: String, reply: Responder },
    /// A script's source by its file name, for the fight running a script of that name.
    Script { origin: String, source: String, reply: Responder },
    /// Shader sources by file name, for the renderer.
    Shaders { files: Vec<SourceFile>, reply: Responder },
    /// A pack received whole: [`PushedPack::apply`] swaps it in, and a [`ReloadTracker`]
    /// answers once its reloads land.
    Pack { pack: PushedPack, reply: Responder },
    /// A frame to capture: the app reads back the next frame it draws and answers with
    /// [`ReplyBody::Captured`], or refuses a frame with no pixels ([`capture_refusal`]).
    Capture { reply: Responder },
    /// What the character playing the graph of this file name is doing: answer with
    /// [`ReplyBody::GraphTrace`].
    GraphTrace { graph: String, reply: Responder },
    /// A parameter of a graph pinned to `value` (`Some`), or every one of its parameters let go (`None`):
    /// answer with [`ReplyBody::GraphOverridden`].
    GraphOverride { graph: String, set: Option<(String, f32)>, reply: Responder },
    /// The app's audio as of its last frame (M6 U12b): answer with [`ReplyBody::Audio`].
    Audio { reply: Responder },
    /// A frame of terrain strokes (M6 W14b), for the zone on stage: answer with [`ReplyBody::TerrainApplied`].
    Terrain { edit: TerrainEdit, reply: Responder },
}

/// Answers one request, on the connection it came from. Only [`Responder::refuse_before_shutdown`]
/// waits for the connection's writer. A responder dropped without a reply answers nothing; the
/// tool waits until its timeout.
pub struct Responder {
    id: u32,
    replies: SyncSender<PendingReply>,
    shared: Arc<Shared>,
    /// The request's share of the app's work ([`IN_FLIGHT_REQUESTS`]), until its reply is queued.
    work: Option<Slot>,
    /// Its reply's place in its connection's queue ([`REPLY_QUEUE`]), until it's written.
    queued: Option<Slot>,
}

/// A count with a limit, which a reader waits on: the app's work across connections, or one
/// connection's replies not yet written.
#[derive(Default)]
struct Slots {
    count: Mutex<usize>,
    available: Condvar,
}

/// One of a [`Slots`]' places, given back when dropped.
struct Slot(Arc<Slots>);

impl Slot {
    /// Waits for a place among `limit`, or `None` once the link is closing.
    fn acquire(slots: Arc<Slots>, limit: usize, closing: impl Fn() -> bool) -> Option<Self> {
        let mut count = slots.count.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if closing() {
                return None;
            }
            if *count < limit {
                break;
            }
            count = slots
                .available
                .wait_timeout(count, Duration::from_millis(100))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *count += 1;
        drop(count);
        Some(Self(slots))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        *self.0.count.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.available.notify_one();
    }
}

struct PendingReply {
    reply: Reply,
    _queued: Option<Slot>,
    /// At shutdown the last sender drops after its writer flushes or abandons the reply.
    _shutdown: Option<Sender<()>>,
}

impl fmt::Debug for Responder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Responder").field("id", &self.id).finish_non_exhaustive()
    }
}

impl Responder {
    /// Answers with `body`. An error message past 64 KiB is cut there; any other reply too
    /// large for a frame is answered with an error saying so, when the connection's thread
    /// writes it.
    pub fn reply(self, body: ReplyBody) {
        self.queue(body, None);
    }

    /// Queue every refusal first, then give the writers one shared deadline before the
    /// link closes its sockets. A stalled client cannot delay the others or prevent exit.
    pub fn refuse_before_shutdown(requests: Vec<Self>, message: &str, wait: Duration) {
        let (pending, drained) = mpsc::channel();
        for request in requests {
            request.queue(ReplyBody::Error(message.to_owned()), Some(pending.clone()));
        }
        // No values travel on this channel. Each queued reply holds one sender until
        // write_replies finishes with it, including the flush of the buffered writer.
        drop(pending);
        let _ = drained.recv_timeout(wait);
    }

    fn queue(self, body: ReplyBody, shutdown: Option<Sender<()>>) {
        let body = match body {
            ReplyBody::Error(message) if message.len() > MAX_ERROR => {
                let kept = &message[..message.floor_char_boundary(MAX_ERROR)];
                ReplyBody::Error(format!("{kept}… ({} bytes cut)", message.len() - kept.len()))
            }
            body => body,
        };
        match &body {
            ReplyBody::Error(_) | ReplyBody::PackConflict { .. } => {
                self.shared.refused.fetch_add(1, Ordering::Relaxed)
            }
            // Reads, which change nothing.
            ReplyBody::Status(_)
            | ReplyBody::Cvars(_)
            | ReplyBody::PackNeed { .. }
            | ReplyBody::Captured(_)
            | ReplyBody::GraphTrace(_)
            | ReplyBody::Audio(_) => 0,
            _ => self.shared.applied.fetch_add(1, Ordering::Relaxed),
        };
        // A closed connection no longer wants it. Its place in the queue was taken with the
        // request, so the queue is never full; the app's work is done, so its slot goes now,
        // whether or not the tool ever reads the reply.
        let Self { id, replies, work, queued, .. } = self;
        if let Err(TrySendError::Full(reply)) =
            replies.try_send(PendingReply { reply: Reply { id, body }, _queued: queued, _shutdown: shutdown })
        {
            tracing::warn!(target: LOG_TARGET, id = reply.reply.id, "live link reply dropped: its queue is full");
        }
        drop(work);
    }

    /// A pack refused by the asset server. Preserve the current owner's name so the tool
    /// can retry a move after it pushes that pack.
    pub fn refuse_pack(self, error: MountError, message: String) {
        match error {
            MountError::Duplicate { id, first, second } => {
                self.reply(ReplyBody::PackConflict { id, first, second })
            }
            _ => self.refuse(message),
        }
    }

    /// Replies with an error: the request changed nothing.
    pub fn refuse(self, message: impl Into<String>) {
        self.reply(ReplyBody::Error(message.into()));
    }
}

/// Why a frame of `size` can't be captured, if it can't, for the app to refuse the capture with.
/// A minimized window's surface is parked at 0×0, and a texture with a side of 0 is a GPU
/// validation error, which is fatal in debug builds.
pub fn capture_refusal((width, height): (u32, u32)) -> Option<String> {
    (width == 0 || height == 0)
        .then(|| format!("the window is {width}×{height}, so there is no frame to capture: is it minimized?"))
}

/// Sets cvar `name` from `value`, as the dev console does, and says how: its new value, or why it
/// kept the one it has (an unknown name, with a suggestion; a value of the wrong kind or out of
/// range).
pub fn set_cvar(cvars: &CvarRegistry, name: &str, value: &str) -> ReplyBody {
    match cvars.find(name).and_then(|cvar| cvar.set_text(value).map(|()| cvar)) {
        Ok(cvar) => ReplyBody::CvarSet { name: cvar.name().to_owned(), value: cvar.value().to_string() },
        Err(error) => ReplyBody::Error(error.to_string()),
    }
}

/// What's to be said of every cvar of `cvars`, in name order.
#[must_use]
pub fn list_cvars(cvars: &CvarRegistry) -> ReplyBody {
    let mut list: Vec<CvarStatus> = cvars
        .iter()
        .map(|cvar| CvarStatus {
            name: cvar.name().to_owned(),
            help: cvar.help().to_owned(),
            kind: match cvar.kind() {
                CvarKind::Bool => CvarStatusKind::Bool,
                CvarKind::Int => CvarStatusKind::Int,
                CvarKind::UInt => CvarStatusKind::UInt,
                CvarKind::Float => CvarStatusKind::Float,
                CvarKind::Choice(names) => {
                    CvarStatusKind::Choice(names.iter().map(|name| (*name).to_owned()).collect())
                }
            },
            value: cvar.value().to_string(),
            default: cvar.default_value().to_string(),
            range: cvar.range().map(|(low, high)| (low.to_string(), high.to_string())),
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    ReplyBody::Cvars(list)
}

/// The link's counters, for the debug overlay and the status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkCounters {
    /// Tools connected now.
    pub connections: u32,
    /// Requests applied and refused.
    pub applied: u32,
    pub refused: u32,
    /// Pack bytes received.
    pub received: u64,
}

/// What every thread of a link shares.
#[derive(Default)]
struct Shared {
    closing: AtomicBool,
    /// Requests the app has yet to answer ([`IN_FLIGHT_REQUESTS`]).
    pending: Arc<Slots>,
    /// Connections being served, handshakes included.
    serving: AtomicU32,
    /// Connections past their handshake.
    connections: AtomicU32,
    applied: AtomicU32,
    refused: AtomicU32,
    received: AtomicU64,
    /// The open connections, by number, to shut down when the link closes.
    streams: Mutex<Vec<(u64, TcpStream)>>,
    next_stream: AtomicU64,
}

/// The device half of live link (see the [crate docs](crate)): connections are served on
/// threads of its own, which receive and assemble pushes, and the app takes what they pushed with
/// [`Self::poll`] once a frame, applying it between frames.
pub struct LiveLink {
    mode: LinkMode,
    /// The address it listens at once bound (a port of 0 picks a free one), or dials.
    address: SocketAddr,
    /// Taken when the link closes: a connection's reader waiting to queue a push (16 wait
    /// already) then fails instead of waiting for a poll that won't come.
    pushes: Option<Receiver<Push>>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// Tells a dialing thread the link is closing.
    wake: Option<Sender<Wake>>,
}

/// What a dialing thread waits for.
enum Wake {
    /// The link is closing.
    Closing,
    /// The connection it dialed ended.
    Ended,
}

impl fmt::Debug for LiveLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveLink")
            .field("mode", &self.mode)
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl LiveLink {
    /// Starts taking connections as `mode` says, serving pushed packs through `packs`, the
    /// source the app's asset server reads. Fails if the address can't be listened at.
    pub fn start(mode: LinkMode, packs: Arc<LivePacks>) -> io::Result<Self> {
        let (sender, pushes) = mpsc::sync_channel(PUSH_QUEUE);
        let shared = Arc::new(Shared::default());
        let context = Context { shared: shared.clone(), packs, pushes: sender };
        let mut wake = None;
        let (address, thread) = match mode {
            LinkMode::Listen(address) => {
                let listener = TcpListener::bind(address)?;
                let address = listener.local_addr()?;
                let thread = thread::Builder::new()
                    .name("sapphire-live-link".into())
                    .spawn(move || accept(listener, address, &context))?;
                (address, thread)
            }
            LinkMode::Connect(address) => {
                let (sender, woken) = mpsc::channel();
                wake = Some(sender.clone());
                let thread = thread::Builder::new()
                    .name("sapphire-live-link".into())
                    .spawn(move || dial(address, &context, &woken, &sender))?;
                (address, thread)
            }
        };
        match mode {
            LinkMode::Listen(_) if !address.ip().is_loopback() => tracing::warn!(
                target: LOG_TARGET,
                %address,
                "live link listening beyond this device: anyone who can reach it can push content and set cvars"
            ),
            LinkMode::Listen(_) => tracing::info!(target: LOG_TARGET, %address, "live link listening"),
            LinkMode::Connect(_) => tracing::info!(target: LOG_TARGET, %address, "live link dialing"),
        }
        Ok(Self { mode, address, pushes: Some(pushes), shared, thread: Some(thread), wake })
    }

    pub fn mode(&self) -> LinkMode {
        self.mode
    }

    /// The address it listens at (with the port it bound) or dials.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The next push a connection received, if any. Call it once a frame until it returns `None`,
    /// or a few times (connections wait while 16 are queued): it allocates nothing while nothing
    /// came.
    pub fn poll(&self) -> Option<Push> {
        self.pushes.as_ref()?.try_recv().ok()
    }

    pub fn counters(&self) -> LinkCounters {
        LinkCounters {
            connections: self.shared.connections.load(Ordering::Relaxed),
            applied: self.shared.applied.load(Ordering::Relaxed),
            refused: self.shared.refused.load(Ordering::Relaxed),
            received: self.shared.received.load(Ordering::Relaxed),
        }
    }
}

impl Drop for LiveLink {
    fn drop(&mut self) {
        self.shared.closing.store(true, Ordering::Relaxed);
        let streams =
            std::mem::take(&mut *self.shared.streams.lock().unwrap_or_else(PoisonError::into_inner));
        // Shutting a connection down closes it for the tool. On Unix it also ends the reads and
        // writes the connection's threads wait in, but Windows ends no `recv` already waiting
        // (that one ends when the tool sends or closes). So the link waits for none of its
        // connections' threads, dialed or accepted: each ends on its own, or with the process.
        for (_, stream) in streams {
            let _ = stream.shutdown(Shutdown::Both);
        }
        // Nor does it wake a reader waiting for room in the push queue: dropping the queue does,
        // and the pushes still in it go unanswered (the tool times out), as a dropped
        // `Responder` does.
        drop(self.pushes.take());
        let Some(thread) = self.thread.take() else { return };
        // A listener blocks in `accept`: a connection of our own wakes it. If none can be made,
        // the thread is left to end with the process rather than waited for. A dialing thread
        // waits on its channel, or at most a dial's timeout.
        let woken = match self.mode {
            LinkMode::Listen(_) => {
                let ip = match self.address.ip() {
                    ip if !ip.is_unspecified() => ip,
                    std::net::IpAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                    std::net::IpAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
                };
                TcpStream::connect_timeout(&SocketAddr::new(ip, self.address.port()), HANDSHAKE_TIMEOUT)
                    .is_ok()
            }
            LinkMode::Connect(_) => self.wake.take().is_some_and(|wake| wake.send(Wake::Closing).is_ok()),
        };
        if woken {
            let _ = thread.join();
        }
    }
}

/// What a link's threads need.
#[derive(Clone)]
struct Context {
    shared: Arc<Shared>,
    packs: Arc<LivePacks>,
    pushes: SyncSender<Push>,
}

/// Serves each connection `listener` takes on a thread of its own, until the link closes. If the
/// socket fails, listens at `address` again: iOS reclaims a suspended app's listening sockets,
/// after which `accept` fails for good.
fn accept(mut listener: TcpListener, address: SocketAddr, context: &Context) {
    let shared = &context.shared;
    loop {
        let accepted = listener.accept();
        if shared.closing.load(Ordering::Relaxed) {
            return;
        }
        let stream = match accepted {
            Ok((stream, _)) => stream,
            // A connection reset before it was taken: nothing wrong with the socket.
            Err(error) if error.kind() == io::ErrorKind::ConnectionAborted => continue,
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "live link's socket failed; listening again");
                drop(listener);
                listener = loop {
                    thread::sleep(RETRY);
                    if shared.closing.load(Ordering::Relaxed) {
                        return;
                    }
                    match TcpListener::bind(address) {
                        Ok(listener) => break listener,
                        Err(error) => {
                            tracing::debug!(target: LOG_TARGET, %error, %address, "live link can't listen yet")
                        }
                    }
                };
                continue;
            }
        };
        if shared.serving.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
            tracing::warn!(target: LOG_TARGET, peer = ?stream.peer_addr().ok(), "live link serves {MAX_CONNECTIONS} connections already; closing one");
            continue;
        }
        shared.serving.fetch_add(1, Ordering::Relaxed);
        let context = context.clone();
        let spawned = thread::Builder::new().name("sapphire-live-link-connection".into()).spawn(move || {
            serve_logged(stream, &context, Some(HANDSHAKE_TIMEOUT));
            context.shared.serving.fetch_sub(1, Ordering::Relaxed);
        });
        if let Err(error) = spawned {
            shared.serving.fetch_sub(1, Ordering::Relaxed);
            tracing::warn!(target: LOG_TARGET, %error, "live link couldn't serve a connection");
        }
    }
}

/// Dials `address` and serves the connection, again whenever it ends, until the link closes,
/// which sends [`Wake::Closing`] through `wake`. The connection is served on a thread of its own,
/// which tells this one through `ended` that it ended, so closing the link waits for this
/// thread's channel alone, never for what a connection waits on.
fn dial(address: SocketAddr, context: &Context, wake: &Receiver<Wake>, ended: &Sender<Wake>) {
    while !context.shared.closing.load(Ordering::Relaxed) {
        // The handshake waits as long as the tool takes to accept: a dialed connection sits in
        // its backlog until then.
        if let Ok(stream) = TcpStream::connect_timeout(&address, RETRY) {
            let context = context.clone();
            let ended = ended.clone();
            let spawned =
                thread::Builder::new().name("sapphire-live-link-connection".into()).spawn(move || {
                    serve_logged(stream, &context, None);
                    let _ = ended.send(Wake::Ended);
                });
            match spawned {
                // One connection at a time: the next dial waits for this one to end.
                Ok(_) => match wake.recv() {
                    Ok(Wake::Ended) => {}
                    Ok(Wake::Closing) | Err(_) => return,
                },
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %error, "live link couldn't serve a connection")
                }
            }
        }
        // Whether the tool wasn't there or the connection ended, wait: behind `adb reverse` every
        // dial connects at once, to adbd, which closes it when no tool listens on the desktop.
        // A channel's timeout is the whole of it, where a thread's park may end early. Each
        // connection ends once, and that was waited for above.
        match wake.recv_timeout(RETRY) {
            Err(RecvTimeoutError::Timeout) | Ok(Wake::Ended) => {}
            Ok(Wake::Closing) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn serve_logged(stream: TcpStream, context: &Context, handshake: Option<Duration>) {
    let peer = stream.peer_addr().ok();
    match serve(stream, context, handshake) {
        Ok(()) => tracing::info!(target: LOG_TARGET, ?peer, "live link connection closed"),
        // Closed before its handshake: behind `adb reverse`, every dial while no tool listens.
        Err(LinkError::Closed) => tracing::debug!(target: LOG_TARGET, ?peer, "live link connection refused"),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, ?peer, error = error_chain(&error), "live link connection ended");
        }
    }
}

/// An open connection, which closing the link shuts down, and which is shut down when it is
/// dropped, so the peer sees it close however serving it ended.
struct Registered<'a> {
    shared: &'a Shared,
    number: u64,
    stream: TcpStream,
}

impl<'a> Registered<'a> {
    fn new(shared: &'a Shared, stream: &TcpStream) -> Result<Self, LinkError> {
        let number = shared.next_stream.fetch_add(1, Ordering::Relaxed);
        let registered = Self { shared, number, stream: stream.try_clone()? };
        shared.streams.lock().unwrap_or_else(PoisonError::into_inner).push((number, stream.try_clone()?));
        // Checked after registering: a link closing now either shut this one down or is seen here.
        if shared.closing.load(Ordering::Relaxed) {
            return Err(LinkError::Closed);
        }
        Ok(registered)
    }
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
        self.shared
            .streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(open, _)| *open != self.number);
    }
}

/// Counts a connection past its handshake while it lives.
struct Connected<'a>(&'a AtomicU32);

impl<'a> Connected<'a> {
    fn new(connections: &'a AtomicU32) -> Self {
        connections.fetch_add(1, Ordering::Relaxed);
        Self(connections)
    }
}

impl Drop for Connected<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Serves one connection until it closes: the handshake, waiting at most `handshake` for the
/// peer's preamble, then requests, with replies written by a thread of the connection's own so
/// the app never waits on the network.
fn serve(stream: TcpStream, context: &Context, handshake: Option<Duration>) -> Result<(), LinkError> {
    let shared = &context.shared;
    let _registered = Registered::new(shared, &stream)?;
    stream.set_nodelay(true)?;
    // Each side sends its preamble first, so a tool of another version learns this one's even as
    // the connection is refused.
    (&stream).write_all(&Preamble::CURRENT.to_bytes())?;
    let mut preamble = crate::client::DeadlineReader::new(stream.try_clone()?, handshake);
    Preamble::read(&mut preamble)?.check()?;
    stream.set_read_timeout(None)?;

    let (replies, outgoing) = mpsc::sync_channel(REPLY_QUEUE);
    let writer = stream.try_clone()?;
    let failed = Arc::new(AtomicBool::new(false));
    let writer_failed = failed.clone();
    thread::Builder::new()
        .name("sapphire-live-link-writer".into())
        .spawn(move || write_replies(writer, &outgoing, &writer_failed))?;
    let _connected = Connected::new(&shared.connections);
    tracing::info!(target: LOG_TARGET, peer = ?stream.peer_addr().ok(), "live link connected");
    let mut session = Session { context, replies, queued: Arc::default(), failed, push: None };
    let mut reader = BufReader::new(&stream);
    loop {
        if session.closed() {
            return Ok(());
        }
        match read_frame::<Request>(&mut reader) {
            Ok(request) => session.handle(request),
            Err(LinkError::Closed) => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}

/// Writes replies as they come, until every responder of the connection is gone or it closes.
/// A reply too large for a frame is answered with an error instead: it is refused before any of
/// it is written, so the connection goes on in step.
fn write_replies(stream: TcpStream, replies: &Receiver<PendingReply>, failed: &AtomicBool) {
    let mut writer = BufWriter::new(&stream);
    while let Ok(pending) = replies.recv() {
        let reply = &pending.reply;
        let written = match write_frame(&mut writer, reply) {
            Err(LinkError::FrameTooLarge(len)) => {
                let name = reply.body.name();
                tracing::warn!(target: LOG_TARGET, id = reply.id, name, len, "live link reply too large for a frame");
                let error = format!("the device's {name} reply is {len} bytes, more than the {MAX_FRAME} a frame carries");
                write_frame(&mut writer, &Reply { id: reply.id, body: ReplyBody::Error(error) })
            }
            written => written,
        }
        .and_then(|()| Ok(writer.flush()?));
        if let Err(error) = written {
            // Wake the blocked reader. Also cancel any wait for app capacity and
            // discard requests the reader already buffered.
            failed.store(true, Ordering::Release);
            let _ = stream.shutdown(Shutdown::Both);
            tracing::debug!(target: LOG_TARGET, error = error_chain(&error), "live link reply not sent");
            return;
        }
    }
}

/// One connection's requests.
struct Session<'a> {
    context: &'a Context,
    replies: SyncSender<PendingReply>,
    /// This connection's replies not yet written ([`REPLY_QUEUE`]).
    queued: Arc<Slots>,
    failed: Arc<AtomicBool>,
    /// The pack being pushed, or why its push failed.
    push: Option<Result<PackPlan, String>>,
}

impl Session<'_> {
    fn closed(&self) -> bool {
        self.failed.load(Ordering::Acquire) || self.context.shared.closing.load(Ordering::Relaxed)
    }

    /// A responder for request `id`, once its reply has a place in this connection's queue and
    /// the app has room for its work, in that order: a reader waiting on its own tool holds
    /// nothing another connection needs. `None` once the link is closing.
    fn responder(&self, id: u32) -> Option<Responder> {
        let shared = &self.context.shared;
        let queued = Slot::acquire(self.queued.clone(), REPLY_QUEUE, || self.closed())?;
        let work = Slot::acquire(shared.pending.clone(), IN_FLIGHT_REQUESTS, || self.closed())?;
        Some(Responder {
            id,
            replies: self.replies.clone(),
            shared: shared.clone(),
            work: Some(work),
            queued: Some(queued),
        })
    }

    /// For the app's thread, waiting while it has [`PUSH_QUEUE`] pushes to apply.
    fn forward(&self, push: Push) {
        // The app dropped the link, and with it the receiver: it is closing.
        if !self.closed() {
            let _ = self.context.pushes.send(push);
        }
    }

    fn handle(&mut self, request: Request) {
        let Request { id, body } = request;
        // Chunks only fill this connection's reserved ranges. PackEnd reports errors
        // and takes the app and reply slots when there's a pack to apply.
        if let RequestBody::PackChunk { offset, bytes } = body {
            if self.closed() {
                return;
            }
            self.context.shared.received.fetch_add(bytes.len() as u64, Ordering::Relaxed);
            match &mut self.push {
                Some(Ok(plan)) => {
                    if let Err(error) = plan.receive(offset, bytes) {
                        self.push = Some(Err(format!("pack {:?}: {error}", plan.name())));
                    }
                }
                Some(Err(_)) => {}
                None => self.push = Some(Err("a pack chunk came with no pack being pushed".to_owned())),
            }
            return;
        }
        let Some(reply) = self.responder(id) else { return };
        if let Some(error) = overlong(&body) {
            tracing::debug!(target: LOG_TARGET, id, request = body.name(), error, "live link request refused");
            return reply.refuse(error);
        }
        tracing::debug!(target: LOG_TARGET, id, ?body, "live link request");
        match body {
            RequestBody::Status => self.forward(Push::Status { reply }),
            RequestBody::SetCvar { name, value } => self.forward(Push::Cvar { name, value, reply }),
            RequestBody::ListCvars => self.forward(Push::Cvars { reply }),
            // The envelope names the type: a document that doesn't even have one is refused here.
            RequestBody::Document { origin, text } => match sapphire_serialize::document::type_name(&text) {
                Ok(type_name) if type_name.len() > MAX_NAME => reply
                    .refuse(format!("{origin}: a type name of {} bytes, longer than any", type_name.len())),
                Ok(type_name) => self.forward(Push::Document { origin, type_name, text, reply }),
                Err(error) => reply.refuse(format!("{origin}: {error}")),
            },
            RequestBody::Script { origin, source } => self.forward(Push::Script { origin, source, reply }),
            RequestBody::Shaders { files } => self.forward(Push::Shaders { files, reply }),
            RequestBody::PackBegin { name, len, head } => {
                if let Some(Ok(plan)) = &self.push {
                    return reply.refuse(format!("pack {:?} is still being pushed", plan.name()));
                }
                match self.context.packs.plan(&name, len, head) {
                    Ok(plan) => {
                        reply.reply(ReplyBody::PackNeed { ranges: plan.needed().to_vec() });
                        self.push = Some(Ok(plan));
                    }
                    Err(error) => {
                        self.push = None;
                        reply.refuse(format!("pack {name:?}: {error}"));
                    }
                }
            }
            RequestBody::PackChunk { .. } => unreachable!("chunks have no reply"),
            RequestBody::PackEnd => match self.push.take() {
                Some(Ok(plan)) => {
                    let name = plan.name().to_owned();
                    match plan.finish() {
                        Ok(pack) => self.forward(Push::Pack { pack, reply }),
                        Err(error) => reply.refuse(format!("pack {name:?}: {error}")),
                    }
                }
                Some(Err(error)) => reply.refuse(error),
                None => reply.refuse("a pack end came with no pack being pushed"),
            },
            RequestBody::Capture => self.forward(Push::Capture { reply }),
            RequestBody::GraphTrace { graph } => self.forward(Push::GraphTrace { graph, reply }),
            RequestBody::GraphOverride { graph, parameter, value } => {
                self.forward(Push::GraphOverride { graph, set: Some((parameter, value)), reply });
            }
            RequestBody::GraphClear { graph } => {
                self.forward(Push::GraphOverride { graph, set: None, reply })
            }
            RequestBody::Audio => self.forward(Push::Audio { reply }),
            RequestBody::Terrain(edit) => self.forward(Push::Terrain { edit, reply }),
        }
    }
}

/// Why `body` is refused before anything reads it, if it names something in more than
/// [`MAX_NAME`] bytes.
fn overlong(body: &RequestBody) -> Option<String> {
    let (what, len) = match body {
        RequestBody::SetCvar { name, .. } if name.len() > MAX_NAME => ("cvar name", name.len()),
        RequestBody::SetCvar { value, .. } => ("cvar value", value.len()),
        RequestBody::Document { origin, .. } => ("document origin", origin.len()),
        RequestBody::Script { origin, .. } => ("script origin", origin.len()),
        RequestBody::Shaders { files } => {
            ("shader file name", files.iter().map(|file| file.name.len()).max()?)
        }
        RequestBody::PackBegin { name, .. } => ("pack name", name.len()),
        RequestBody::GraphOverride { graph, .. } if graph.len() > MAX_NAME => ("graph name", graph.len()),
        RequestBody::GraphOverride { parameter, .. } => ("parameter name", parameter.len()),
        RequestBody::GraphTrace { graph } | RequestBody::GraphClear { graph } => ("graph name", graph.len()),
        RequestBody::Status
        | RequestBody::ListCvars
        | RequestBody::PackChunk { .. }
        | RequestBody::PackEnd
        | RequestBody::Capture
        | RequestBody::Audio
        | RequestBody::Terrain(_) => {
            return None;
        }
    };
    (len > MAX_NAME).then(|| format!("a {what} of {len} bytes, past the {MAX_NAME} allowed"))
}

/// Answers pushed packs once their reloads land, and keeps every reloaded asset's generation for
/// the status. The app feeds it the asset server's changes and counters once a frame.
///
/// A push is answered once the whole asset server is idle, so an app always loading answers late
/// (the tool gives up after `Client::PACK_TIMEOUT`, though the push applied), and a reload that
/// another trigger started meanwhile (desktop hot reload) is listed with the push's.
#[derive(Debug, Default)]
pub struct ReloadTracker {
    /// By asset ID.
    generations: Vec<AssetGeneration>,
    /// Applied pushes waiting for their reloads, with what they did so far.
    pending: Vec<(Responder, PackOutcome)>,
}

impl ReloadTracker {
    /// Waits for the reloads of a pack applied as `outcome` before answering through `reply`.
    pub fn track(&mut self, reply: Responder, outcome: PackOutcome) {
        self.pending.push((reply, outcome));
    }

    /// Takes the asset server's changes since the last frame (`AssetServer::take_changes`): new
    /// versions swapped in and those that failed go to every pack still waiting.
    pub fn record(&mut self, changes: &[AssetChange]) {
        for change in changes {
            match change {
                &AssetChange::Reloaded { id, kind, generation, .. } => {
                    let reloaded = AssetGeneration { id, kind, generation };
                    match self.generations.binary_search_by(|known| known.id.cmp(&id)) {
                        Ok(index) => self.generations[index] = reloaded,
                        Err(index) => self.generations.insert(index, reloaded),
                    }
                    for (_, outcome) in &mut self.pending {
                        // One that failed while the push waited has a new version after all.
                        outcome.failed.retain(|known| known.id != id);
                        outcome.reloaded.retain(|known| known.id != id);
                        outcome.reloaded.push(reloaded);
                    }
                }
                AssetChange::ReloadFailed { id, kind, error } => {
                    for (_, outcome) in &mut self.pending {
                        // The reply summarizes each asset, rather than retaining an unbounded
                        // history if the same failed asset is retried while another still loads.
                        outcome.failed.retain(|known| known.id != *id);
                        outcome.failed.push(AssetFailure { id: *id, kind: *kind, error: error_chain(error) });
                    }
                }
                // Counted in the remount's report.
                AssetChange::Removed { .. } => {}
            }
        }
    }

    /// Whether pushed packs wait for their reloads: [`Self::settle`] has work.
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Answers the waiting packs once the asset server has nothing loading or reloading: every
    /// new version they started is swapped in, or failed.
    pub fn settle(&mut self, stats: &AssetStats) {
        if self.pending.is_empty() || stats.loading + stats.waiting + stats.reloading > 0 {
            return;
        }
        for (reply, outcome) in self.pending.drain(..) {
            for asset in &outcome.reloaded {
                tracing::info!(target: LOG_TARGET, id = %asset.id, kind = %asset.kind, generation = asset.generation, "pushed asset swapped in");
            }
            for asset in &outcome.failed {
                tracing::warn!(target: LOG_TARGET, id = %asset.id, kind = %asset.kind, error = asset.error, "pushed asset kept its version");
            }
            reply.reply(ReplyBody::PackApplied(outcome));
        }
    }

    /// Every asset replaced since the app started, by ID, with the generation it now is.
    pub fn generations(&self) -> &[AssetGeneration] {
        &self.generations
    }
}

/// An error and its sources, as one line.
fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reply `respond` sends through a responder of its own.
    fn replied(respond: impl FnOnce(Responder)) -> Reply {
        let (replies, outgoing) = mpsc::sync_channel(1);
        respond(Responder { id: 7, replies, shared: Arc::default(), work: None, queued: None });
        outgoing.try_recv().expect("a reply").reply
    }

    #[test]
    fn pack_chunks_advance_while_the_app_is_full() {
        use sapphire_assets::pack::{Codec, PackAsset, PackHeader, write_pack};
        use sapphire_assets::{AssetId, AssetKind};

        let (pushes, pending) = mpsc::sync_channel(PUSH_QUEUE);
        let packs = Arc::new(LivePacks::new(sapphire_assets::MemoryPackSource::new()));
        let context = Context { shared: Arc::default(), pushes, packs };
        let id = AssetId::from_bytes([1; 16]);
        let asset = PackAsset::encode(id, AssetKind::Rig, Codec::Lz4, &[7; 64], Vec::new(), 3).unwrap();
        let data = write_pack(vec![asset]).unwrap();
        let head = data[..PackHeader::read(&data).unwrap().data_offset as usize].to_vec();
        let plan = context.packs.plan("zone", data.len() as u64, head).unwrap();
        let [range] = plan.needed() else { panic!("one block") };
        let offset = range.offset;
        let bytes = data[offset as usize..range.end() as usize].to_vec();
        let held: Vec<_> = (0..IN_FLIGHT_REQUESTS)
            .map(|_| Slot::acquire(context.shared.pending.clone(), IN_FLIGHT_REQUESTS, || false).unwrap())
            .collect();
        let (done, received) = mpsc::channel();
        let (replies, _outgoing) = mpsc::sync_channel(REPLY_QUEUE);
        thread::scope(|scope| {
            let mut session = Session {
                context: &context,
                replies,
                queued: Arc::default(),
                failed: Arc::default(),
                push: Some(Ok(plan)),
            };
            scope.spawn(move || {
                session.handle(Request { id: 1, body: RequestBody::PackChunk { offset, bytes } });
                done.send(()).unwrap();
                session.handle(Request { id: 2, body: RequestBody::PackEnd });
            });
            let advanced = received.recv_timeout(Duration::from_secs(2));
            let waiting = pending.try_recv().is_err();
            drop(held);
            assert!(waiting);
            advanced.unwrap();
        });
        assert!(matches!(pending.try_recv(), Ok(Push::Pack { .. })));
    }

    #[test]
    fn a_failed_reply_closes_only_its_own_connection() {
        use std::io::Read as _;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let _peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (writer, _) = listener.accept().unwrap();
        let mut reader = writer.try_clone().unwrap();
        reader.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        writer.shutdown(Shutdown::Write).unwrap();
        let failed = AtomicBool::new(false);
        let (replies, outgoing) = mpsc::sync_channel(1);
        replies
            .send(PendingReply {
                reply: Reply { id: 1, body: ReplyBody::Error("closed".into()) },
                _queued: None,
                _shutdown: None,
            })
            .unwrap();
        drop(replies);
        write_replies(writer, &outgoing, &failed);
        assert!(failed.load(Ordering::Acquire));
        match reader.read(&mut [0]) {
            Ok(read) => assert_eq!(read, 0),
            Err(error) => {
                assert!(!matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock))
            }
        }
        let slots = Arc::new(Slots::default());
        assert!(Slot::acquire(slots.clone(), 1, || failed.load(Ordering::Acquire)).is_none());
        assert!(Slot::acquire(slots, 1, || false).is_some());
    }

    #[test]
    fn a_requests_work_goes_when_its_reply_is_queued_and_its_place_when_written() {
        let (work, queue) = (Arc::<Slots>::default(), Arc::<Slots>::default());
        let closing = AtomicBool::new(false);
        let count = |slots: &Arc<Slots>| *slots.count.lock().unwrap();
        let responder = |replies| Responder {
            id: 1,
            replies,
            shared: Arc::default(),
            work: Slot::acquire(work.clone(), IN_FLIGHT_REQUESTS, || closing.load(Ordering::Relaxed)),
            queued: Slot::acquire(queue.clone(), REPLY_QUEUE, || closing.load(Ordering::Relaxed)),
        };
        let (replies, outgoing) = mpsc::sync_channel(REPLY_QUEUE);
        let pending = responder(replies);
        assert_eq!((count(&work), count(&queue)), (1, 1));
        pending.refuse("a result");
        assert_eq!((count(&work), count(&queue)), (0, 1), "the app's done; the socket isn't");
        drop(outgoing.recv().unwrap());
        assert_eq!(count(&queue), 0, "written");
        let held: Vec<_> = (0..REPLY_QUEUE)
            .map(|_| Slot::acquire(queue.clone(), REPLY_QUEUE, || closing.load(Ordering::Relaxed)).unwrap())
            .collect();
        closing.store(true, Ordering::Relaxed);
        assert!(
            Slot::acquire(queue.clone(), REPLY_QUEUE, || closing.load(Ordering::Relaxed)).is_none(),
            "a full queue waits, until closing"
        );
        drop(held);
        assert_eq!(count(&queue), 0);
    }

    /// One tool pipelines requests whose replies are larger than a socket holds and never reads
    /// them. Its connection waits on it, and another tool's request is answered all the same.
    #[test]
    fn a_tool_that_stops_reading_stops_only_its_own_connection() {
        let packs = Arc::new(LivePacks::new(sapphire_assets::MemoryPackSource::new()));
        let link = LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), packs).unwrap();
        let address = link.address();
        let connect = move || {
            let mut socket = TcpStream::connect(address).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            socket.write_all(&Preamble::CURRENT.to_bytes()).unwrap();
            Preamble::read(&mut socket).unwrap().check().unwrap();
            socket
        };
        let mut silent = connect();
        let requests = (IN_FLIGHT_REQUESTS + REPLY_QUEUE) as u32;
        for id in 0..requests {
            write_frame(&mut silent, &Request { id, body: RequestBody::Status }).unwrap();
        }
        let large = || {
            let png = vec![7; 1 << 20];
            ReplyBody::Captured(crate::protocol::Capture { frame: 0, width: 1, height: 1, halved: 0, png })
        };
        let next = || {
            let timer = sapphire_time::Stopwatch::start();
            loop {
                if let Some(push) = link.poll() {
                    break push;
                }
                assert!(timer.elapsed() < Duration::from_secs(10), "the app was asked nothing");
                thread::sleep(Duration::from_millis(1));
            }
        };
        // The app answers what the silent tool's connection takes, until it waits on its tool.
        let timer = sapphire_time::Stopwatch::start();
        while timer.elapsed() < Duration::from_millis(500) {
            if let Some(Push::Status { reply }) = link.poll() {
                reply.reply(large());
            }
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(*link.shared.pending.count.lock().unwrap(), 0, "no work waits on the silent tool");

        let other = thread::spawn(move || {
            let mut socket = connect();
            write_frame(&mut socket, &Request { id: 1, body: RequestBody::Status }).unwrap();
            let reply: Reply = read_frame(&mut socket).unwrap();
            assert_eq!(reply.id, 1);
        });
        let Push::Status { reply } = next() else { panic!("the other tool's request") };
        reply.reply(ReplyBody::Cvars(Vec::new()));
        other.join().unwrap();
        drop(silent);
    }

    #[test]
    fn fatal_capture_errors_reach_the_tool_before_the_link_is_dropped() {
        let packs = Arc::new(LivePacks::new(sapphire_assets::MemoryPackSource::new()));
        let link = LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), packs).unwrap();
        let mut tool = TcpStream::connect(link.address()).unwrap();
        tool.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        tool.write_all(&Preamble::CURRENT.to_bytes()).unwrap();
        Preamble::read(&mut tool).unwrap().check().unwrap();
        for id in 1..=2 {
            write_frame(&mut tool, &Request { id, body: RequestBody::Capture }).unwrap();
        }
        let mut replies = Vec::new();
        let timer = sapphire_time::Stopwatch::start();
        while replies.len() < 2 {
            if let Some(Push::Capture { reply }) = link.poll() {
                replies.push(reply);
            }
            assert!(timer.elapsed() < Duration::from_secs(5), "no capture");
            thread::sleep(Duration::from_millis(1));
        }
        Responder::refuse_before_shutdown(replies, "failed capture", Duration::from_secs(1));
        drop(link);
        for id in 1..=2 {
            let reply: Reply = read_frame(&mut tool).unwrap();
            assert_eq!(reply.id, id);
            assert!(matches!(reply.body, ReplyBody::Error(message) if message == "failed capture"));
        }
    }

    #[test]
    fn shutdown_is_bounded_even_when_the_writer_cannot_drain() {
        // A permanently stopped writer holds the pending reply as a non-reading client would.
        let (replies, stalled) = mpsc::sync_channel(1);
        let request = Responder { id: 1, replies, shared: Arc::default(), work: None, queued: None };
        let timer = sapphire_time::Stopwatch::start();
        Responder::refuse_before_shutdown(vec![request], "failed capture", Duration::from_millis(20));
        assert!(timer.elapsed() < Duration::from_secs(2));
        assert!(matches!(stalled.try_recv().unwrap().reply.body, ReplyBody::Error(_)));
    }

    #[test]
    fn pipelined_requests_wait_for_capacity_and_keep_every_accepted_reply() {
        let packs = Arc::new(LivePacks::new(sapphire_assets::MemoryPackSource::new()));
        let link = LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), packs).unwrap();
        let address = link.address();
        let tool = thread::spawn(move || {
            let mut socket = TcpStream::connect(address).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            socket.write_all(&Preamble::CURRENT.to_bytes()).unwrap();
            Preamble::read(&mut socket).unwrap().check().unwrap();
            for id in 0..=IN_FLIGHT_REQUESTS as u32 {
                write_frame(&mut socket, &Request { id, body: RequestBody::Status }).unwrap();
            }
            let mut answered = std::collections::BTreeSet::new();
            for _ in 0..=IN_FLIGHT_REQUESTS {
                let reply: Reply = read_frame(&mut socket).unwrap();
                assert!(answered.insert(reply.id));
                assert!(matches!(reply.body, ReplyBody::Cvars(_)));
            }
            assert_eq!(answered.len(), IN_FLIGHT_REQUESTS + 1);
        });
        let next = || {
            let timer = sapphire_time::Stopwatch::start();
            loop {
                if let Some(push) = link.poll() {
                    break push;
                }
                assert!(timer.elapsed() < Duration::from_secs(10), "reader did not make progress");
                thread::sleep(Duration::from_millis(1));
            }
        };
        let mut held = Vec::new();
        for _ in 0..IN_FLIGHT_REQUESTS {
            let Push::Status { reply } = next() else { panic!("status request") };
            held.push(reply);
        }
        assert_eq!(*link.shared.pending.count.lock().unwrap(), IN_FLIGHT_REQUESTS);
        held.pop().unwrap().reply(ReplyBody::Cvars(Vec::new()));
        let Push::Status { reply } = next() else { panic!("last status request") };
        held.push(reply);
        for reply in held {
            reply.reply(ReplyBody::Cvars(Vec::new()));
        }
        tool.join().unwrap();
        assert_eq!(link.counters().applied, 0, "listing cvars is read only");
    }

    #[test]
    fn long_error_messages_keep_their_start() {
        let Reply { id, body: ReplyBody::Error(message) } =
            replied(|reply| reply.refuse("語".repeat(1 << 20)))
        else {
            panic!("an error");
        };
        assert_eq!(id, 7);
        assert!(message.len() < MAX_ERROR + 32, "{} bytes", message.len());
        let cut = (3 << 20) - message.floor_char_boundary(MAX_ERROR);
        assert!(message.starts_with("語語") && message.ends_with(&format!("… ({cut} bytes cut)")));
        // Shorter ones go whole.
        let short = replied(|reply| reply.refuse("no"));
        assert_eq!(short.body, ReplyBody::Error("no".into()));
    }

    #[test]
    fn a_frame_with_no_pixels_cant_be_captured() {
        for size in [(0, 0), (0, 720), (1280, 0)] {
            let refusal = capture_refusal(size).expect("a refusal");
            assert!(refusal.contains("minimized"), "{size:?}: {refusal}");
        }
        assert_eq!(capture_refusal((1280, 720)), None);
        assert_eq!(capture_refusal((1, 1)), None);
    }

    #[test]
    fn overlong_names_are_refused_unread() {
        let named = |len: usize| "n".repeat(len);
        let file = |name: String| SourceFile { name, text: String::new() };
        for (body, refused) in [
            (RequestBody::SetCvar { name: named(MAX_NAME), value: named(MAX_NAME) }, false),
            (RequestBody::SetCvar { name: named(MAX_NAME + 1), value: "1".into() }, true),
            (RequestBody::SetCvar { name: "a.b".into(), value: named(MAX_NAME + 1) }, true),
            (RequestBody::Document { origin: named(MAX_NAME + 1), text: String::new() }, true),
            (RequestBody::Script { origin: named(MAX_NAME + 1), source: String::new() }, true),
            (RequestBody::Script { origin: named(MAX_NAME), source: String::new() }, false),
            (RequestBody::Shaders { files: vec![file(named(4)), file(named(MAX_NAME + 1))] }, true),
            (RequestBody::Shaders { files: Vec::new() }, false),
            (RequestBody::PackBegin { name: named(MAX_NAME + 1), len: 0, head: Vec::new() }, true),
            (RequestBody::PackChunk { offset: 0, bytes: vec![0; MAX_NAME + 1] }, false),
            (RequestBody::GraphTrace { graph: named(MAX_NAME + 1) }, true),
            (RequestBody::GraphClear { graph: named(MAX_NAME + 1) }, true),
            (
                RequestBody::GraphOverride {
                    graph: named(MAX_NAME + 1),
                    parameter: "speed".into(),
                    value: 1.0,
                },
                true,
            ),
            (
                RequestBody::GraphOverride { graph: named(4), parameter: named(MAX_NAME + 1), value: 1.0 },
                true,
            ),
            (
                RequestBody::GraphOverride { graph: named(MAX_NAME), parameter: named(MAX_NAME), value: 1.0 },
                false,
            ),
        ] {
            assert_eq!(overlong(&body).is_some(), refused, "{body:?}");
        }
    }
}
