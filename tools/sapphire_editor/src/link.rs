//! Saving's other half: a thread of its own that talks to a device over live link, so the interface never
//! waits on a network. It keeps a [`Client`] connected, pushes what it's given, and asks the device what
//! it's playing periodically, which is how the editor knows an edit reached an attempt rather than
//! being told it should have.
//!
//! A reply can take seconds, and the text and the address can change meanwhile. So every push has an ID and
//! every report says which address it's about: [`Link::last_push`] only ever speaks for the text and the
//! device in front of the person, [`Link::earlier_push`] holds what came back too late to, and nothing an
//! old device says lands on a new one.
//!
//! Nothing piles up behind a slow device or a missing one, where each push can take the connection's whole
//! deadline: the thread holds one push of each kind per file, and a new address sends back
//! what was waiting for the old one. So the newest text waits for what's already out and no more, and what
//! never went says so in [`Link::earlier_push`].
//!
//! It also follows one animation graph while asked ([`Link::watch_graph`], M6 A9): what the first character
//! playing it is doing, a few times a second, which is the trace a graph pane reads, and the parameters set by
//! hand on it ([`Link::override_graph`]), each the newest of its name, in order with the clears.
//!
//! And the device's audio while asked ([`Link::watch_audio`], M6 U12b): its mixer's counters, bus meters and every
//! voice it keeps, as often as a person reads a meter, for the audio pane's mix desk to show beside the editor's.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
#[cfg(test)]
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use sapphire_livelink::protocol::{
    AudioReport, CvarStatus, DeviceStatus, GraphTrace, MoveAttempt, PackOutcome, TerrainEdit,
};
use sapphire_livelink::{Client, LinkError};
use sapphire_time::Stopwatch;

use crate::edits::error_chain;

/// UI budget for remembered idle actors, in addition to every actor in the latest snapshot.
const IDLE_ATTEMPT_HISTORY: usize = 64;

/// How often a connected device is asked what it's doing. Slow enough to cost it nothing and quick enough
/// that a move of half a second shows.
const STATUS_EVERY: Duration = Duration::from_millis(250);
/// How often a panel that's showing cvars has them looked at again: values change on the device too.
const CVARS_EVERY: Duration = Duration::from_secs(1);
/// How often a watched graph is asked what it's doing: as often as a person can follow a state change.
const TRACE_EVERY: Duration = Duration::from_millis(100);
/// How often a watched device's audio is asked for: a meter's pace (M6 U12b).
const AUDIO_EVERY: Duration = Duration::from_millis(100);
/// How often to try for a device that isn't there.
const RECONNECT_EVERY: Duration = Duration::from_secs(1);
/// What a save that never went came to, when a newer save of its file took its place.
const REPLACED: &str = "a newer save went in its place";
/// What a save that never went came to, when the link moved to another device first.
const ADDRESS_MOVED: &str = "the device changed before it went";

/// One thing wrong with a pushed document, by the words of its refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub in_move: Option<String>,
    pub track: Option<String>,
    pub message: String,
}

/// Splits what a device said into what's wrong, naming move and track where it did. A refusal of moves is
/// `sapphire_moves::Issue`s, one a line, and a device may put the file's name before them.
#[must_use]
pub fn refusals_of(text: &str) -> Vec<Refusal> {
    text.lines().filter(|line| !line.trim().is_empty()).map(refusal_of_line).collect()
}

fn refusal_of_line(line: &str) -> Refusal {
    let in_quotes = |text: &str| -> Option<(String, String)> {
        let text = text.strip_prefix('`')?;
        let (inside, rest) = text.split_once('`')?;
        Some((inside.to_owned(), rest.to_owned()))
    };
    if let Some(at) = line.find("move `") {
        let named = &line[at + "move ".len()..];
        if let Some((name, rest)) = in_quotes(named)
            && let Some(rest) = rest.strip_prefix(", track ")
            && let Some((track, rest)) = in_quotes(rest)
            && let Some(message) = rest.strip_prefix(": ")
        {
            return Refusal { in_move: Some(name), track: Some(track), message: message.to_owned() };
        }
    }
    for (at, _) in line.match_indices('`') {
        if at == 0 || line[..at].ends_with(": ") {
            if let Some((track, rest)) = in_quotes(&line[at..])
                && let Some(message) = rest.strip_prefix(": ")
            {
                return Refusal { in_move: None, track: Some(track), message: message.to_owned() };
            }
            break;
        }
    }
    Refusal { in_move: None, track: None, message: line.to_owned() }
}

/// What became of a push.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pushed {
    /// The device took it: what it replaced, in its words, and how long it took to say so.
    Took { owner: String, milliseconds: u32 },
    /// The device took the pack but kept old versions of some assets.
    ReloadFailed(Box<PackOutcome>),
    /// The device kept what it had, and said why.
    Refused(Vec<Refusal>),
    /// It never got that far, or the answer didn't come back.
    Failed(String),
}

/// What an older push came to, once what it pushed had stopped being what's here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EarlierPush {
    /// The file it was of.
    pub origin: String,
    pub pushed: Pushed,
}

/// What became of a terrain push on the device there is now (M6 W14c): the cells whose tiles it carried, and whether
/// the device took all of it. One the device refused or never answered may have left those tiles part-written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerrainAnswer {
    /// The terrain document's file name the push was of.
    pub origin: String,
    pub cells: Vec<[i32; 2]>,
    pub took: bool,
}

/// What a push sends.
#[derive(Debug)]
enum Payload {
    /// A document's text.
    Document(String),
    /// A pack, read from its file when it goes, so the newest cook's is what crosses.
    Pack(PathBuf),
    /// A frame of a brush's runs into a terrain's tiles (M6 W14b): one waiting takes a later one's after its own.
    Terrain(TerrainEdit),
}

/// A document and its tile edits have the same file name but independent delivery and replies.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum PushKind {
    Document,
    Pack,
    Terrain(sapphire_assets::AssetId, u32),
}

impl Payload {
    fn kind(&self) -> PushKind {
        match self {
            Self::Document(_) => PushKind::Document,
            Self::Pack(_) => PushKind::Pack,
            Self::Terrain(edit) => PushKind::Terrain(edit.zone, edit.side),
        }
    }
}

#[derive(Debug, Default)]
struct Latest {
    id: u64,
    pending: bool,
    /// Stable position in the device pane's answers, once the first reply arrives.
    row: Option<usize>,
}

/// A push the thread hasn't begun.
#[derive(Debug)]
struct WaitingPush {
    id: u64,
    /// The file it's of, by name: a document's or a pack's.
    origin: String,
    payload: Payload,
}

/// What waits for the thread, and all that can.
#[derive(Debug, Default)]
struct Waiting {
    /// The address to move to, with the count of addresses so far, which the reports made after this repeat.
    address: Option<(u64, Option<SocketAddr>)>,
    /// To the newest address, oldest first, one of each kind per file.
    pushes: Vec<WaitingPush>,
    /// Cvars to set, oldest first, one of each name: a value dragged sends the newest and no more.
    cvars: Vec<(u64, String, String)>,
    /// A panel has just begun to show cvars, and wants them now.
    list_cvars: bool,
    /// A panel is showing cvars, so they're worth asking for.
    wants_cvars: bool,
    /// The graph, by file name, whose trace is worth asking for.
    graph: Option<String>,
    /// The device's audio is worth asking for (M6 U12b).
    audio: bool,
    /// Wake a sleeping worker once for a changed watch, without spinning while it stays enabled.
    watches_changed: bool,
    /// Overrides to send, oldest first: one of each graph and parameter, and a clear in place of what waited
    /// of its graph.
    overrides: Vec<GraphOverride>,
    /// The link has gone.
    closed: bool,
}

impl Waiting {
    fn has_work(&self) -> bool {
        self.closed
            || self.watches_changed
            || self.address.is_some()
            || !self.pushes.is_empty()
            || !self.cvars.is_empty()
            || self.list_cvars
            || !self.overrides.is_empty()
    }
}

/// A parameter of a graph set by hand (`Some`), or all of its let go (`None`).
#[derive(Clone, Debug, PartialEq)]
struct GraphOverride {
    graph: String,
    set: Option<(String, f32)>,
}

/// What the thread does next.
enum Next {
    Move {
        target: u64,
        address: Option<SocketAddr>,
    },
    Push(WaitingPush),
    SetCvar(u64, String, String),
    ListCvars,
    Override(GraphOverride),
    /// Nothing came in time.
    Quiet,
    Stop,
}

/// Where the interface leaves work for the thread: held only to put something in or take it out, so the
/// interface never waits on it for longer than that, whatever the thread is waiting on.
#[derive(Debug, Default)]
struct Mailbox {
    waiting: Mutex<Waiting>,
    wake: Condvar,
}

impl Mailbox {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Leaves `push`, returning the push of its file it takes the place of, if one was waiting. A terrain's runs
    /// carry the waiting push's first, so what it wrote still goes, under the later's (M6 W14b).
    fn put_push(&self, mut push: WaitingPush) -> Option<WaitingPush> {
        let mut waiting = self.lock();
        let mut replaced = waiting
            .pushes
            .iter()
            .position(|other| other.origin == push.origin && other.payload.kind() == push.payload.kind())
            .map(|index| waiting.pushes.remove(index));
        if let Some(earlier) = &mut replaced
            && let (Payload::Terrain(earlier), Payload::Terrain(later)) =
                (&mut earlier.payload, &mut push.payload)
        {
            let newest =
                TerrainEdit { zone: later.zone, side: later.side, tiles: std::mem::take(&mut later.tiles) };
            std::mem::swap(earlier, later);
            later.merge(newest);
        }
        waiting.pushes.push(push);
        self.wake.notify_one();
        replaced
    }

    /// Leaves a new address, returning the pushes that were waiting for the old one.
    fn put_address(&self, target: u64, address: Option<SocketAddr>) -> Vec<WaitingPush> {
        let mut waiting = self.lock();
        waiting.address = Some((target, address));
        waiting.cvars.clear();
        // An override was meant for the device it was made against (M6 A9).
        waiting.overrides.clear();
        waiting.list_cvars = waiting.wants_cvars;
        self.wake.notify_one();
        std::mem::take(&mut waiting.pushes)
    }

    /// Leaves a cvar to set, in place of any set of that name still waiting.
    fn put_cvar(&self, version: u64, name: String, value: String) {
        let mut waiting = self.lock();
        waiting.cvars.retain(|(_, other, _)| *other != name);
        waiting.cvars.push((version, name, value));
        self.wake.notify_one();
    }

    /// Says whether a panel is showing cvars. One that's just begun gets them now.
    fn want_cvars(&self, wanted: bool) {
        let mut waiting = self.lock();
        if wanted && !waiting.wants_cvars {
            waiting.list_cvars = true;
            self.wake.notify_one();
        }
        waiting.wants_cvars = wanted;
    }

    /// Leaves an override, in place of any of its graph and parameter still waiting; a clear takes the place of
    /// all of its graph's.
    fn put_override(&self, change: GraphOverride) {
        let mut waiting = self.lock();
        waiting.overrides.retain(|other| {
            other.graph != change.graph
                || (change.set.is_some()
                    && other.set.as_ref().map(|(name, _)| name) != change.set.as_ref().map(|(name, _)| name))
        });
        waiting.overrides.push(change);
        self.wake.notify_one();
    }

    fn watch_graph(&self, graph: Option<String>) {
        let mut waiting = self.lock();
        if waiting.graph != graph {
            waiting.graph = graph;
            waiting.watches_changed = true;
            self.wake.notify_one();
        }
    }

    fn watch_audio(&self, watched: bool) {
        let mut waiting = self.lock();
        if waiting.audio != watched {
            waiting.audio = watched;
            waiting.watches_changed = true;
            self.wake.notify_one();
        }
    }

    fn close(&self) {
        self.lock().closed = true;
        self.wake.notify_one();
    }

    /// The next thing to do, waiting up to `wait` for one. Going to another device comes first.
    fn next(&self, wait: Duration) -> Next {
        let waiting = self.lock();
        let (mut waiting, _) = self
            .wake
            .wait_timeout_while(waiting, wait, |waiting| !waiting.has_work())
            .unwrap_or_else(PoisonError::into_inner);
        waiting.watches_changed = false;
        if waiting.closed {
            Next::Stop
        } else if let Some((target, address)) = waiting.address.take() {
            Next::Move { target, address }
        } else if !waiting.pushes.is_empty() {
            Next::Push(waiting.pushes.remove(0))
        } else if !waiting.cvars.is_empty() {
            let (version, name, value) = waiting.cvars.remove(0);
            Next::SetCvar(version, name, value)
        } else if std::mem::take(&mut waiting.list_cvars) {
            Next::ListCvars
        } else if !waiting.overrides.is_empty() {
            Next::Override(waiting.overrides.remove(0))
        } else {
            Next::Quiet
        }
    }
}

#[derive(Debug)]
enum Report {
    /// A new connection, which may be to a device that has started again since the last.
    Connected {
        target: u64,
    },
    Connection {
        target: u64,
        status: Result<Box<DeviceStatus>, String>,
    },
    Pushed {
        id: u64,
        origin: String,
        pushed: Pushed,
        /// The cells a terrain push carried, in order: none for any other push.
        cells: Vec<[i32; 2]>,
    },
    /// A cvar's value as the device has it now, or why it kept the one it had.
    CvarSet {
        target: u64,
        version: u64,
        name: String,
        value: Result<String, String>,
    },
    Cvars {
        target: u64,
        version: u64,
        list: Result<Vec<CvarStatus>, String>,
    },
    /// What the watched graph is doing, or why the device can't say.
    Trace {
        target: u64,
        graph: String,
        trace: Result<Box<GraphTrace>, String>,
    },
    /// An override the device wouldn't take, and why.
    OverrideRefused {
        target: u64,
        why: String,
    },
    /// The device's audio, or why it can't say (M6 U12b).
    Audio {
        target: u64,
        report: Result<Box<AudioReport>, String>,
    },
}

/// Only the newest periodic snapshot of each kind survives an unpolled interval. Push and cvar command
/// results remain lossless; missing intermediate telemetry never becomes an unbounded catch-up queue.
#[derive(Debug, Default)]
struct Reports(Mutex<VecDeque<Report>>);

impl Reports {
    fn send(&self, report: Report) {
        let mut queued = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let same_snapshot = |previous: &Report| {
            matches!(
                (previous, &report),
                (Report::Connection { .. }, Report::Connection { .. })
                    | (Report::Cvars { .. }, Report::Cvars { .. })
                    | (Report::Trace { .. }, Report::Trace { .. })
                    | (Report::Audio { .. }, Report::Audio { .. })
                    | (Report::Connected { .. }, Report::Connected { .. })
            )
        };
        if let Some(index) = queued.iter().position(same_snapshot) {
            let _ = queued.remove(index);
        }
        if let Report::Connected { target } = &report {
            // A reconnect starts a fresh attempt history, including when nobody polled the old one.
            queued.retain(
                |previous| !matches!(previous, Report::Connection { target: old, .. } if old == target),
            );
        }
        queued.push_back(report);
    }

    fn pop(&self) -> Option<Report> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).pop_front()
    }
}

/// A connection to a device, as the interface sees it: it never blocks.
#[derive(Debug)]
pub struct Link {
    mailbox: Arc<Mailbox>,
    reports: Arc<Reports>,
    worker: Option<JoinHandle<()>>,
    address: Option<SocketAddr>,
    /// Which address this is: a report of any other is about a device no longer looked at.
    target: u64,
    /// The device's last status, while it's connected.
    device: Option<DeviceStatus>,
    /// Why there's no device, if there isn't.
    trouble: Option<String>,
    /// Pushes with no answer yet: the one the thread is on, and those waiting for it.
    waiting: u32,
    /// The ID the next push takes.
    next_push: u64,
    /// Pushes from this one on are of the text and to the device now in front of the person.
    current_from: u64,
    last_push: Option<Pushed>,
    earlier_push: Option<EarlierPush>,
    /// What the newest push of each file came to on this device, whatever the text in front of the person: what a
    /// game the editor plays has taken (M6 T19).
    answers: Vec<(String, Pushed)>,
    /// Only the newest request of each kind can supply its answer, even if an older one is in flight.
    latest: HashMap<(String, PushKind), Latest>,
    /// Pushes from this one on went to the device there is now.
    device_from: u64,
    /// What the terrain pushes to the device there is now came to, until [`Self::take_terrain_answers`] (M6 W14c).
    terrain_answers: Vec<TerrainAnswer>,
    /// Last attempts actually observed by poll; idle history is bounded to IDLE_ATTEMPT_HISTORY.
    attempts: Vec<MoveAttempt>,
    /// What the device last said it has, while a panel asks.
    cvars: Option<Vec<CvarStatus>>,
    /// The last cvar the device wouldn't take, and why.
    cvar_refusal: Option<(String, String)>,
    next_cvar: u64,
    cvar_versions: HashMap<String, u64>,
    /// Last confirmed values hidden by edits still waiting for the device.
    cvar_baselines: HashMap<String, String>,
    /// The graph followed, by file name, and the device's last word on it.
    graph: Option<String>,
    trace: Option<GraphTrace>,
    trace_trouble: Option<String>,
    /// The last override the device wouldn't take, and why.
    override_refusal: Option<String>,
    /// The device's audio is followed (M6 U12b), and its last word on it.
    audio_watched: bool,
    audio: Option<AudioReport>,
    audio_trouble: Option<String>,
}

impl Link {
    /// A link talking to `address`, or to nothing yet.
    #[must_use]
    pub fn new(address: Option<SocketAddr>) -> Self {
        let mailbox = Arc::new(Mailbox::default());
        let reports = Arc::new(Reports::default());
        let (worker, trouble) = match thread::Builder::new().name("live link".to_owned()).spawn({
            let mailbox = mailbox.clone();
            let reports = Arc::clone(&reports);
            move || work(address, &mailbox, &reports)
        }) {
            Ok(worker) => (Some(worker), None),
            Err(error) => (None, Some(format!("starting live link: {error}"))),
        };
        Self {
            mailbox,
            reports,
            worker,
            address,
            target: 0,
            device: None,
            trouble,
            waiting: 0,
            next_push: 0,
            current_from: 0,
            last_push: None,
            earlier_push: None,
            answers: Vec::new(),
            latest: HashMap::new(),
            device_from: 0,
            terrain_answers: Vec::new(),
            attempts: Vec::new(),
            cvars: None,
            cvar_refusal: None,
            next_cvar: 1,
            cvar_versions: HashMap::new(),
            cvar_baselines: HashMap::new(),
            graph: None,
            trace: None,
            trace_trouble: None,
            override_refusal: None,
            audio_watched: false,
            audio: None,
            audio_trouble: None,
        }
    }

    /// The device it talks to.
    #[must_use]
    pub const fn address(&self) -> Option<SocketAddr> {
        self.address
    }

    /// Points it at another device, if this one isn't it. Nothing said so far speaks for the new one.
    pub fn set_address(&mut self, address: Option<SocketAddr>) {
        if address == self.address {
            return;
        }
        self.address = address;
        self.target += 1;
        self.device = None;
        if self.worker.is_some() {
            self.trouble = None;
        }
        self.attempts.clear();
        self.cvars = None;
        self.cvar_refusal = None;
        self.cvar_versions.clear();
        self.cvar_baselines.clear();
        self.next_cvar = 1;
        self.trace = None;
        self.trace_trouble = None;
        self.override_refusal = None;
        self.audio = None;
        self.audio_trouble = None;
        self.clear_push();
        self.answers.clear();
        self.latest.clear();
        self.terrain_answers.clear();
        self.device_from = self.next_push;
        if !self.thread_runs() {
            return;
        }
        for push in self.mailbox.put_address(self.target, address) {
            self.waiting = self.waiting.saturating_sub(1);
            self.never_went(push.origin, ADDRESS_MOVED);
        }
    }

    /// Pushes a document, by its file's name, in place of any save of that file still waiting for the
    /// thread. [`Self::last_push`] says what became of it, as long as nothing has changed by the time it's
    /// known.
    pub fn push(&mut self, origin: String, text: String) {
        self.send(origin, Payload::Document(text));
    }

    /// Pushes the pack in the file at `path` by its name, `name`, in place of any push of it still waiting: only
    /// what the device lacks of it crosses, once the thread reads it. [`Self::answer`] says what it came to.
    pub fn push_pack(&mut self, name: String, path: PathBuf) {
        self.send(name, Payload::Pack(path));
    }

    /// Pushes a frame of a brush's runs into the tiles of the terrain document `origin` names (M6 W14b): merged into
    /// any push of that file still waiting for the thread, so none is lost. [`Self::answer`] says what it came to.
    pub fn push_terrain(&mut self, origin: String, edit: TerrainEdit) {
        self.send(origin, Payload::Terrain(edit));
    }

    fn send(&mut self, origin: String, payload: Payload) {
        let id = self.next_push;
        self.next_push += 1;
        let latest = self.latest.entry((origin.clone(), payload.kind())).or_default();
        latest.id = id;
        latest.pending = true;
        if !self.thread_runs() {
            return;
        }
        self.waiting += 1;
        if let Some(replaced) = self.mailbox.put_push(WaitingPush { id, origin, payload }) {
            self.waiting = self.waiting.saturating_sub(1);
            // The same text needs no word: this push answers for it.
            if replaced.id < self.current_from {
                self.never_went(replaced.origin, REPLACED);
            }
        }
    }

    /// Sets a cvar on the device, in place of any set of that name still waiting. What's shown takes the value
    /// at once, and [`Self::cvar_refusal`] says if the device wouldn't have it.
    pub fn set_cvar(&mut self, name: &str, value: String) {
        let version = self.next_cvar;
        self.next_cvar += 1;
        self.cvar_refusal = None;
        if self.thread_runs() {
            self.show_pending_cvar(name, &value, version);
            self.mailbox.put_cvar(version, name.to_owned(), value);
        } else {
            self.cvar_versions.remove(name);
        }
    }

    fn show_pending_cvar(&mut self, name: &str, value: &str, version: u64) {
        if let Some(cvar) = self.cvars.iter_mut().flatten().find(|cvar| cvar.name == name) {
            self.cvar_baselines.entry(name.to_owned()).or_insert_with(|| cvar.value.clone());
            value.clone_into(&mut cvar.value);
        }
        self.cvar_versions.insert(name.to_owned(), version);
    }

    /// Says whether a panel is showing cvars: the device is asked for them only then.
    pub fn want_cvars(&self, wanted: bool) {
        self.mailbox.want_cvars(wanted);
    }

    /// What the device last said it has, if it's been asked.
    #[must_use]
    pub fn cvars(&self) -> Option<&[CvarStatus]> {
        self.cvars.as_deref()
    }

    /// The last cvar the device wouldn't take, and why.
    #[must_use]
    pub fn cvar_refusal(&self) -> Option<&(String, String)> {
        self.cvar_refusal.as_ref()
    }

    /// Follows the graph of this file name (`character.animgraph.ron`) on the device, or none: its trace is
    /// asked for a few times a second, only while one is followed.
    pub fn watch_graph(&mut self, graph: Option<&str>) {
        if self.graph.as_deref() == graph {
            return;
        }
        self.graph = graph.map(str::to_owned);
        self.trace = None;
        self.trace_trouble = None;
        self.mailbox.watch_graph(self.graph.clone());
    }

    /// What the followed graph's first character was doing when last asked.
    #[must_use]
    pub fn graph_trace(&self) -> Option<&GraphTrace> {
        self.trace.as_ref()
    }

    /// Why the device couldn't say what the followed graph is doing, if it couldn't.
    #[must_use]
    pub fn trace_trouble(&self) -> Option<&str> {
        self.trace_trouble.as_deref()
    }

    /// Pins `parameter` of the graph of this file name to `value` on the device (`Some`), or lets every one of its
    /// parameters go (`None`): presentation only, so the device's simulation steps as it would have.
    /// [`Self::override_refusal`] says if the device wouldn't.
    pub fn override_graph(&mut self, graph: &str, set: Option<(&str, f32)>) {
        self.override_refusal = None;
        if self.thread_runs() {
            let set = set.map(|(parameter, value)| (parameter.to_owned(), value));
            self.mailbox.put_override(GraphOverride { graph: graph.to_owned(), set });
        }
    }

    /// The last override the device wouldn't take, and why.
    #[must_use]
    pub fn override_refusal(&self) -> Option<&str> {
        self.override_refusal.as_deref()
    }

    /// Follows the device's audio, or stops (M6 U12b): its report is asked for ten times a second, only while
    /// followed.
    pub fn watch_audio(&mut self, watched: bool) {
        if self.audio_watched == watched {
            return;
        }
        self.audio_watched = watched;
        self.audio = None;
        self.audio_trouble = None;
        self.mailbox.watch_audio(watched);
    }

    /// Whether the device's audio is followed.
    #[must_use]
    pub const fn audio_watched(&self) -> bool {
        self.audio_watched
    }

    /// The device's audio when last asked, while it's followed.
    #[must_use]
    pub fn device_audio(&self) -> Option<&AudioReport> {
        self.audio.as_ref()
    }

    /// Why the device couldn't say what its audio is doing, if it couldn't.
    #[must_use]
    pub fn audio_trouble(&self) -> Option<&str> {
        self.audio_trouble.as_deref()
    }

    fn never_went(&mut self, origin: String, why: &str) {
        self.earlier_push = Some(EarlierPush { origin, pushed: Pushed::Failed(why.to_owned()) });
    }

    /// Whether the thread is there to take work. If it isn't, nothing out will be answered, and this says so.
    fn thread_runs(&mut self) -> bool {
        let runs = self.worker.as_ref().is_some_and(|worker| !worker.is_finished());
        if !runs {
            self.waiting = 0;
            let why = "live link's thread has stopped";
            self.trouble.get_or_insert_with(|| why.to_owned());
            self.last_push = Some(Pushed::Failed(why.to_owned()));
            self.cvar_versions.clear();
            for cvar in self.cvars.iter_mut().flatten() {
                if let Some(value) = self.cvar_baselines.remove(&cvar.name) {
                    cvar.value = value;
                }
            }
        }
        runs
    }

    /// Takes what the thread has reported. Call it once a frame.
    pub fn poll(&mut self) {
        loop {
            match self.reports.pop() {
                Some(Report::Connected { target }) if target == self.target => {
                    self.device = None;
                    self.attempts.clear();
                }
                Some(Report::Connection { target, status }) if target == self.target => match status {
                    Ok(status) => {
                        self.remember_attempts(&status);
                        self.trouble = None;
                        self.device = Some(*status);
                    }
                    Err(why) => {
                        self.device = None;
                        // The thread asks for neither again until it's connected, so what they last said would stand.
                        if self.trace.take().is_some() {
                            self.trace_trouble = Some(why.clone());
                        }
                        if self.audio.take().is_some() {
                            self.audio_trouble = Some(why.clone());
                        }
                        self.trouble = Some(why);
                    }
                },
                Some(Report::CvarSet { target, version, name, value }) if target == self.target => {
                    let Some(&pending) = self.cvar_versions.get(&name) else { continue };
                    if version != pending {
                        // An earlier accepted edit is the value to restore if the latest one fails.
                        if version < pending
                            && let Ok(confirmed) = value
                        {
                            self.cvar_baselines.insert(name, confirmed);
                        }
                        continue;
                    }
                    self.cvar_versions.remove(&name);
                    let previous = self.cvar_baselines.remove(&name);
                    let display = match value {
                        Ok(value) => Some(value),
                        Err(why) => {
                            self.cvar_refusal = Some((name.clone(), why));
                            previous
                        }
                    };
                    if let Some(value) = display
                        && let Some(cvar) = self.cvars.iter_mut().flatten().find(|cvar| cvar.name == name)
                    {
                        cvar.value = value;
                    }
                }
                Some(Report::Cvars { target, version, list })
                    if target == self.target && version >= self.next_cvar - 1 =>
                {
                    match list {
                        Ok(list) => {
                            self.cvars = Some(list);
                            self.cvar_versions.clear();
                            self.cvar_baselines.clear();
                        }
                        Err(_) => self.cvars = None,
                    }
                }
                Some(Report::Trace { target, graph, trace })
                    if target == self.target && self.graph.as_ref() == Some(&graph) =>
                {
                    match trace {
                        Ok(trace) => {
                            self.trace = Some(*trace);
                            self.trace_trouble = None;
                        }
                        Err(why) => {
                            self.trace = None;
                            self.trace_trouble = Some(why);
                        }
                    }
                }
                Some(Report::OverrideRefused { target, why }) if target == self.target => {
                    self.override_refusal = Some(why);
                }
                Some(Report::Audio { target, report }) if target == self.target && self.audio_watched => {
                    match report {
                        Ok(report) => {
                            self.audio = Some(*report);
                            self.audio_trouble = None;
                        }
                        Err(why) => {
                            self.audio = None;
                            self.audio_trouble = Some(why);
                        }
                    }
                }
                Some(
                    Report::Connected { .. }
                    | Report::Connection { .. }
                    | Report::CvarSet { .. }
                    | Report::Cvars { .. }
                    | Report::Trace { .. }
                    | Report::OverrideRefused { .. }
                    | Report::Audio { .. },
                ) => {}
                Some(Report::Pushed { id, origin, pushed, cells }) => {
                    self.waiting = self.waiting.saturating_sub(1);
                    if id >= self.device_from && !cells.is_empty() {
                        let took = matches!(pushed, Pushed::Took { .. });
                        self.terrain_answers.push(TerrainAnswer { origin: origin.clone(), cells, took });
                    }
                    if let Some(latest) = self.latest.values_mut().find(|entry| entry.id == id) {
                        latest.pending = false;
                        if let Some(row) = latest.row {
                            self.answers[row].1.clone_from(&pushed);
                        } else {
                            latest.row = Some(self.answers.len());
                            self.answers.push((origin.clone(), pushed.clone()));
                        }
                    }
                    if id >= self.current_from {
                        self.last_push = Some(pushed);
                        self.earlier_push = None;
                    } else {
                        self.earlier_push = Some(EarlierPush { origin, pushed });
                    }
                }
                None => return,
            }
        }
    }

    fn remember_attempts(&mut self, status: &DeviceStatus) {
        if self.device.as_ref().is_some_and(|previous| status.frame < previous.frame) {
            self.attempts.clear();
        }
        for attempt in &status.attempts {
            match self.attempts.iter_mut().find(|seen| seen.actor == attempt.actor) {
                Some(seen) => *seen = attempt.clone(),
                None => self.attempts.push(attempt.clone()),
            }
        }
        let idle = self
            .attempts
            .iter()
            .filter(|attempt| !status.attempts.iter().any(|current| current.actor == attempt.actor))
            .count();
        let mut excess = idle.saturating_sub(IDLE_ATTEMPT_HISTORY);
        self.attempts.retain(|attempt| {
            if excess > 0 && !status.attempts.iter().any(|current| current.actor == attempt.actor) {
                excess -= 1;
                false
            } else {
                true
            }
        });
    }

    #[must_use]
    pub fn device(&self) -> Option<&DeviceStatus> {
        self.device.as_ref()
    }

    #[must_use]
    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    #[must_use]
    pub fn is_waiting(&self) -> bool {
        self.waiting > 0 && self.worker.as_ref().is_some_and(|worker| !worker.is_finished())
    }

    /// What became of the last push of the text and to the device there are now.
    #[must_use]
    pub fn last_push(&self) -> Option<&Pushed> {
        self.last_push.as_ref()
    }

    /// What became of a push that was overtaken while it was out: true of what it pushed, and of nothing
    /// here now. It stays until a current answer replaces it.
    #[must_use]
    pub fn earlier_push(&self) -> Option<&EarlierPush> {
        self.earlier_push.as_ref()
    }

    /// What the newest push of the file `origin` (a document's name or a pack's) came to on this device, if one
    /// has been answered.
    #[must_use]
    pub fn answer(&self, origin: &str) -> Option<&Pushed> {
        let (_, latest) =
            self.latest.iter().filter(|((file, _), _)| file == origin).max_by_key(|(_, entry)| entry.id)?;
        self.reply(latest)
    }

    pub(crate) fn answer_for(&self, key: &(String, PushKind)) -> Option<&Pushed> {
        self.reply(self.latest.get(key)?)
    }

    fn reply(&self, latest: &Latest) -> Option<&Pushed> {
        if latest.pending {
            return None;
        }
        Some(&self.answers[latest.row?].1)
    }

    /// What each terrain push to this device came to since the last call, in the order they were answered (M6 W14c):
    /// the editor sends again whole the tiles of one that didn't land.
    pub fn take_terrain_answers(&mut self) -> Vec<TerrainAnswer> {
        std::mem::take(&mut self.terrain_answers)
    }

    /// The last answer per file and payload kind on this device, in the order they were first answered.
    #[must_use]
    pub fn answers(&self) -> &[(String, Pushed)] {
        &self.answers
    }

    /// Last observed attempts: all current actors plus at most 64 idle actors. On overflow, idle actors
    /// first observed longest ago are omitted first. Target/reconnect/run restart clears the history.
    /// Intermediate snapshots while unpolled are intentionally omitted.
    #[must_use]
    pub fn attempts(&self) -> &[MoveAttempt] {
        &self.attempts
    }

    /// Forgets what the last push said: the document has changed since, and it no longer describes it. Nor
    /// does the answer to any push still out.
    pub fn clear_push(&mut self) {
        self.last_push = None;
        self.current_from = self.next_push;
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.mailbox.close();
        // Its longest wait is a connection's deadline, so it isn't waited for.
        drop(self.worker.take());
    }
}

fn work(mut address: Option<SocketAddr>, mailbox: &Mailbox, reports: &Reports) {
    let mut client: Option<Client> = None;
    let mut target = 0;
    let mut cvar_version = 0;
    let mut since_try = Stopwatch::start();
    let mut since_cvars = Stopwatch::start();
    let mut since_trace = Stopwatch::start();
    let mut since_audio = Stopwatch::start();
    loop {
        let watching = {
            let waiting = mailbox.lock();
            waiting.graph.is_some() || waiting.audio
        };
        let next = mailbox.next(if watching { TRACE_EVERY.min(AUDIO_EVERY) } else { STATUS_EVERY });
        let (watched, audio) = {
            let waiting = mailbox.lock();
            (waiting.graph.clone(), waiting.audio)
        };
        match next {
            Next::Move { target: next_target, address: next } => {
                target = next_target;
                cvar_version = 0;
                address = next;
                client = None;
                since_try = Stopwatch::start();
                if address.is_none() {
                    let status = Err("no address".to_owned());
                    reports.send(Report::Connection { target, status });
                }
            }
            Next::Push(WaitingPush { id, origin, payload }) => {
                let cells = match &payload {
                    Payload::Terrain(edit) => edit.tiles.iter().map(|tile| tile.cell).collect(),
                    Payload::Document(_) | Payload::Pack(_) => Vec::new(),
                };
                let pushed = push(address, target, &mut client, reports, &origin, payload);
                reports.send(Report::Pushed { id, origin, pushed, cells });
            }
            Next::SetCvar(version, name, value) => {
                cvar_version = version;
                let value = set_cvar(address, target, &mut client, reports, &name, &value);
                reports.send(Report::CvarSet { target, version, name, value });
            }
            Next::ListCvars => {
                since_cvars = Stopwatch::start();
                let list = list_cvars(address, target, &mut client, reports);
                reports.send(Report::Cvars { target, version: cvar_version, list });
            }
            Next::Override(change) => {
                if let Err(why) = override_graph(address, target, &mut client, reports, &change) {
                    reports.send(Report::OverrideRefused { target, why });
                }
            }
            Next::Quiet => {}
            Next::Stop => return,
        }
        // A stream of drag edits must not starve status/cvar refreshes indefinitely.
        if client.is_some() && mailbox.lock().wants_cvars && since_cvars.elapsed() >= CVARS_EVERY {
            since_cvars = Stopwatch::start();
            let list = list_cvars(address, target, &mut client, reports);
            reports.send(Report::Cvars { target, version: cvar_version, list });
        }
        if let Some(graph) = watched.filter(|_| client.is_some() && since_trace.elapsed() >= TRACE_EVERY) {
            since_trace = Stopwatch::start();
            let trace = graph_trace(address, target, &mut client, reports, &graph);
            reports.send(Report::Trace { target, graph, trace });
        }
        if audio && client.is_some() && since_audio.elapsed() >= AUDIO_EVERY {
            since_audio = Stopwatch::start();
            let report = device_audio(address, target, &mut client, reports);
            reports.send(Report::Audio { target, report });
        }
        let interval = if client.is_none() { RECONNECT_EVERY } else { STATUS_EVERY };
        if since_try.elapsed() < interval {
            continue;
        }
        since_try = Stopwatch::start();
        let Some(address) = address else { continue };
        let status = connected(address, target, &mut client, reports)
            .and_then(|client| client.status().map(Box::new).map_err(|error| error_chain(&error)));
        if client.as_ref().is_some_and(Client::is_closed) || status.is_err() {
            client = None;
        }
        reports.send(Report::Connection { target, status });
    }
}

fn connected<'c>(
    address: SocketAddr,
    target: u64,
    client: &'c mut Option<Client>,
    reports: &Reports,
) -> Result<&'c mut Client, String> {
    if client.is_none() {
        *client = Some(Client::connect(address).map_err(|error| error_chain(&error))?);
        reports.send(Report::Connected { target });
    }
    client.as_mut().ok_or_else(|| "no connection".to_owned())
}

/// A transport failure invalidates the status even when more commands keep arriving.
fn disconnected(client: &mut Option<Client>, target: u64, reports: &Reports, error: &LinkError) -> String {
    *client = None;
    let why = error_chain(error);
    reports.send(Report::Connection { target, status: Err(why.clone()) });
    why
}

fn set_cvar(
    address: Option<SocketAddr>,
    target: u64,
    client: &mut Option<Client>,
    reports: &Reports,
    name: &str,
    value: &str,
) -> Result<String, String> {
    let address = address.ok_or_else(|| "no device address".to_owned())?;
    let connection = connected(address, target, client, reports)?;
    match connection.set_cvar(name, value) {
        Ok((_, value)) => Ok(value),
        Err(LinkError::Refused(why)) => Err(why),
        Err(error) => Err(disconnected(client, target, reports, &error)),
    }
}

fn list_cvars(
    address: Option<SocketAddr>,
    target: u64,
    client: &mut Option<Client>,
    reports: &Reports,
) -> Result<Vec<CvarStatus>, String> {
    let address = address.ok_or_else(|| "no device address".to_owned())?;
    let connection = connected(address, target, client, reports)?;
    match connection.cvars() {
        Ok(list) => Ok(list),
        Err(LinkError::Refused(why)) => Err(why),
        Err(error) => Err(disconnected(client, target, reports, &error)),
    }
}

fn device_audio(
    address: Option<SocketAddr>,
    target: u64,
    client: &mut Option<Client>,
    reports: &Reports,
) -> Result<Box<AudioReport>, String> {
    let address = address.ok_or_else(|| "no device address".to_owned())?;
    let connection = connected(address, target, client, reports)?;
    match connection.audio() {
        Ok(report) => Ok(Box::new(report)),
        Err(LinkError::Refused(why)) => Err(why),
        Err(error) => Err(disconnected(client, target, reports, &error)),
    }
}

fn graph_trace(
    address: Option<SocketAddr>,
    target: u64,
    client: &mut Option<Client>,
    reports: &Reports,
    graph: &str,
) -> Result<Box<GraphTrace>, String> {
    let address = address.ok_or_else(|| "no device address".to_owned())?;
    let connection = connected(address, target, client, reports)?;
    match connection.graph_trace(graph) {
        Ok(trace) => Ok(Box::new(trace)),
        Err(LinkError::Refused(why)) => Err(why),
        Err(error) => Err(disconnected(client, target, reports, &error)),
    }
}

fn override_graph(
    address: Option<SocketAddr>,
    target: u64,
    client: &mut Option<Client>,
    reports: &Reports,
    change: &GraphOverride,
) -> Result<u32, String> {
    let address = address.ok_or_else(|| "no device address".to_owned())?;
    let connection = connected(address, target, client, reports)?;
    let set = change.set.as_ref().map(|(parameter, value)| (parameter.as_str(), *value));
    match connection.override_graph(&change.graph, set) {
        Ok(characters) => Ok(characters),
        Err(LinkError::Refused(why)) => Err(why),
        Err(error) => Err(disconnected(client, target, reports, &error)),
    }
}

fn push(
    address: Option<SocketAddr>,
    target: u64,
    client: &mut Option<Client>,
    reports: &Reports,
    origin: &str,
    payload: Payload,
) -> Pushed {
    let Some(address) = address else {
        return Pushed::Failed("no device address to push to".to_owned());
    };
    let stopwatch = Stopwatch::start();
    let connection = match connected(address, target, client, reports) {
        Ok(connection) => connection,
        Err(why) => return Pushed::Failed(format!("no device at {address}: {why}")),
    };
    let took = match payload {
        Payload::Document(text) => connection.push_document(origin, text),
        Payload::Pack(path) => match std::fs::read(&path) {
            Ok(bytes) => match connection.push_pack(origin, &bytes) {
                Ok(outcome) if !outcome.failed.is_empty() => return Pushed::ReloadFailed(Box::new(outcome)),
                Ok(outcome) => Ok(pack_report(&outcome)),
                Err(error) => Err(error),
            },
            Err(error) => return Pushed::Failed(format!("{}: {error}", path.display())),
        },
        // A frame merged past a frame's size goes as several, in order (M6 W14b): none is lost to `MAX_FRAME`.
        Payload::Terrain(edit) => {
            let mut applied = sapphire_livelink::protocol::TerrainApplied::default();
            let mut took = Ok(());
            for part in edit.split(sapphire_livelink::protocol::MAX_FRAME / 2) {
                match connection.push_terrain(part) {
                    Ok(part) => {
                        applied.tiles += part.tiles;
                        applied.colliders += part.colliders;
                    }
                    Err(error) => {
                        took = Err(error);
                        break;
                    }
                }
            }
            took.map(|()| format!("terrain: {} tiles drawn, {} colliders", applied.tiles, applied.colliders))
        }
    };
    match took {
        Ok(owner) => Pushed::Took { owner, milliseconds: stopwatch.elapsed().as_millis() as u32 },
        Err(LinkError::Refused(why)) => Pushed::Refused(refusals_of(&why)),
        Err(error @ LinkError::PackConflict { .. }) => Pushed::Refused(refusals_of(&error.to_string())),
        Err(error) => Pushed::Failed(disconnected(client, target, reports, &error)),
    }
}

/// What a device did with a pushed pack, in the words a document's answer has.
pub(crate) fn pack_report(outcome: &PackOutcome) -> String {
    let what = if outcome.mounted { "remounted" } else { "served to what mounts it later" };
    let mut report = format!(
        "the pack, {what}: {} of {} bytes sent, {} assets changed, {} reloaded",
        outcome.received,
        outcome.len,
        outcome.changed,
        outcome.reloaded.len()
    );
    for failure in &outcome.failed {
        use std::fmt::Write as _;
        let _ =
            write!(report, "\n{} ({:?}) kept its old version: {}", failure.id, failure.kind, failure.error);
    }
    report
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::net::TcpListener;

    use sapphire_livelink::protocol::{
        Preamble, Reply, ReplyBody, Request, RequestBody, read_frame, write_frame,
    };
    use sapphire_moves::{Issue, MoveSetError};

    use super::*;

    #[test]
    fn a_changed_watch_wakes_the_worker_once() {
        let mailbox = Mailbox::default();
        for audio in [false, true] {
            let enable = || {
                if audio {
                    mailbox.watch_audio(true);
                } else {
                    mailbox.watch_graph(Some("hero".to_owned()));
                }
            };
            enable();
            assert!(mailbox.lock().has_work());
            assert!(matches!(mailbox.next(Duration::ZERO), Next::Quiet));
            enable();
            assert!(!mailbox.lock().has_work());
        }
    }

    #[test]
    fn cvars_waiting_for_an_old_device_are_discarded_on_switch() {
        let mailbox = Mailbox::default();
        mailbox.put_cvar(1, "quality".to_owned(), "0".to_owned());
        mailbox.want_cvars(true);
        mailbox.put_address(1, Some("127.0.0.1:9".parse().expect("an address")));
        assert!(matches!(mailbox.next(Duration::ZERO), Next::Move { target: 1, .. }));
        assert!(matches!(mailbox.next(Duration::ZERO), Next::ListCvars));
        assert!(matches!(mailbox.next(Duration::ZERO), Next::Quiet));
    }

    #[test]
    fn graph_overrides_waiting_for_an_old_device_are_discarded_on_switch() {
        let mailbox = Mailbox::default();
        let set = Some(("speed".to_owned(), 5.0));
        mailbox.put_override(GraphOverride { graph: "character.animgraph.ron".to_owned(), set });
        mailbox.put_address(1, Some("127.0.0.1:9".parse().expect("an address")));
        assert!(matches!(mailbox.next(Duration::ZERO), Next::Move { target: 1, .. }));
        assert!(matches!(mailbox.next(Duration::ZERO), Next::Quiet), "the override was the old device's");
    }

    #[test]
    fn a_refused_cvar_restores_the_last_confirmation_without_waiting_for_a_list() {
        let mut link = Link::new(None);
        link.cvars = Some(vec![CvarStatus {
            name: "quality".to_owned(),
            help: String::new(),
            kind: sapphire_livelink::protocol::CvarStatusKind::Int,
            value: "2".to_owned(),
            default: "2".to_owned(),
            range: None,
        }]);
        let reply =
            |version, value| Report::CvarSet { target: 0, version, name: "quality".to_owned(), value };
        let quality = |link: &Link| link.cvars().unwrap()[0].value.parse::<u32>().unwrap();
        link.show_pending_cvar("quality", "4", 1);
        assert_eq!(quality(&link), 4);
        link.reports.send(reply(1, Err("too high".to_owned())));
        link.poll();
        assert_eq!(quality(&link), 2);
        link.show_pending_cvar("quality", "3", 2);
        link.show_pending_cvar("quality", "4", 3);
        link.reports.send(reply(2, Ok("3".to_owned())));
        link.poll();
        assert_eq!(quality(&link), 4);
        link.reports.send(reply(3, Err("too high".to_owned())));
        link.poll();
        assert_eq!(quality(&link), 3);
    }

    #[test]
    fn an_old_cvar_reply_or_list_cannot_replace_a_newer_optimistic_edit() {
        let mut link = Link::new(None);
        link.cvar_versions.insert("quality".to_owned(), 2);
        link.next_cvar = 3;
        link.reports.send(Report::CvarSet {
            target: 0,
            version: 1,
            name: "quality".to_owned(),
            value: Err("old refusal".to_owned()),
        });
        link.reports.send(Report::Cvars { target: 0, version: 1, list: Ok(Vec::new()) });
        link.poll();
        assert!(link.cvar_refusal.is_none());
        assert!(link.cvars.is_none(), "the stale list wasn't installed");
        link.reports.send(Report::CvarSet {
            target: 0,
            version: 2,
            name: "quality".to_owned(),
            value: Err("current refusal".to_owned()),
        });
        link.poll();
        assert_eq!(link.cvar_refusal().map(|(_, why)| why.as_str()), Some("current refusal"));
        link.reports.send(Report::Cvars { target: 0, version: 2, list: Ok(Vec::new()) });
        link.poll();
        assert_eq!(link.cvars(), Some(&[][..]));
    }

    #[test]
    fn acknowledged_cvar_request_metadata_does_not_accumulate_with_the_panel_closed() {
        let mut link = Link::new(None);
        for version in 1..=1000 {
            let name = version.to_string();
            link.cvar_versions.insert(name.clone(), version);
            link.reports.send(Report::CvarSet { target: 0, version, name, value: Ok("1".to_owned()) });
        }
        link.next_cvar = 1001;
        link.poll();
        assert!(link.cvar_versions.is_empty());
    }

    #[test]
    fn unpolled_periodic_reports_are_bounded_without_dropping_command_results() {
        let reports = Reports::default();
        for id in 0..1000 {
            reports.send(Report::Connection { target: 0, status: Ok(Box::default()) });
            reports.send(Report::Cvars { target: 0, version: 0, list: Ok(Vec::new()) });
            if id < 8 {
                reports.send(Report::Pushed {
                    id,
                    origin: id.to_string(),
                    pushed: Pushed::Failed(id.to_string()),
                    cells: Vec::new(),
                });
                reports.send(Report::CvarSet {
                    target: 0,
                    version: id,
                    name: id.to_string(),
                    value: Ok(id.to_string()),
                });
            }
        }
        assert_eq!(reports.0.lock().expect("reports").len(), 18);
        let mut pushes = Vec::new();
        let mut cvars = Vec::new();
        while let Some(report) = reports.pop() {
            match report {
                Report::Pushed { id, .. } => pushes.push(id),
                Report::CvarSet { version, .. } => cvars.push(version),
                _ => {}
            }
        }
        assert_eq!(pushes, (0..8).collect::<Vec<_>>());
        assert_eq!(cvars, (0..8).collect::<Vec<_>>());
    }

    #[test]
    fn an_unpolled_consumer_observes_only_the_latest_replaceable_status() {
        let mut link = Link::new(None);
        for actor in 1..=1000 {
            link.reports.send(Report::Connection {
                target: 0,
                status: Ok(Box::new(DeviceStatus {
                    frame: actor as u64,
                    attempts: vec![MoveAttempt { actor, ..MoveAttempt::default() }],
                    ..DeviceStatus::default()
                })),
            });
        }
        link.poll();
        assert_eq!(link.attempts().iter().map(|attempt| attempt.actor).collect::<Vec<_>>(), [1000]);
    }

    #[test]
    fn polled_attempt_history_is_bounded_and_a_run_restart_clears_it() {
        let mut link = Link::new(None);
        for actor in 1..=1000 {
            link.reports.send(Report::Connection {
                target: 0,
                status: Ok(Box::new(DeviceStatus {
                    frame: actor as u64,
                    attempts: vec![MoveAttempt { actor, ..MoveAttempt::default() }],
                    ..DeviceStatus::default()
                })),
            });
            link.poll();
        }
        assert_eq!(link.attempts().len(), IDLE_ATTEMPT_HISTORY + 1);
        let current: Vec<_> =
            (1..=100).map(|actor| MoveAttempt { actor, ..MoveAttempt::default() }).collect();
        link.reports.send(Report::Connection {
            target: 0,
            status: Ok(Box::new(DeviceStatus {
                frame: 1001,
                attempts: current.clone(),
                ..DeviceStatus::default()
            })),
        });
        link.poll();
        assert_eq!(link.attempts().len(), current.len() + IDLE_ATTEMPT_HISTORY);
        assert_eq!(
            &link.attempts()[IDLE_ATTEMPT_HISTORY..],
            current,
            "every currently playing actor remains visible"
        );
        link.reports.send(Report::Connection {
            target: 0,
            status: Ok(Box::new(DeviceStatus {
                frame: 0,
                attempts: vec![MoveAttempt { actor: 7, ..MoveAttempt::default() }],
                ..DeviceStatus::default()
            })),
        });
        link.poll();
        assert_eq!(link.attempts().len(), 1);
        assert_eq!(link.attempts()[0].actor, 7);
        link.reports.send(Report::Connection {
            target: 0,
            status: Ok(Box::new(DeviceStatus { frame: 1, ..DeviceStatus::default() })),
        });
        link.poll();
        assert_eq!(link.attempts()[0].actor, 7, "an ordinary idle interval keeps its last attempt");
    }

    #[test]
    fn losing_a_push_connection_invalidates_status_and_recovers_under_traffic() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("its address");
        let (resume, wait) = mpsc::channel();
        thread::spawn(move || {
            for drop_push in [true, false] {
                if !drop_push {
                    wait.recv().expect("ready to reconnect");
                }
                let (mut stream, _) = listener.accept().expect("a connection");
                stream.write_all(&Preamble::CURRENT.to_bytes()).expect("a preamble");
                Preamble::read(&mut stream).expect("its preamble").check().expect("the same version");
                while let Ok(request) = read_frame::<Request>(&mut stream) {
                    let body = match request.body {
                        RequestBody::Document { .. } if drop_push => break,
                        RequestBody::Document { .. } => ReplyBody::Error("refused".to_owned()),
                        _ => ReplyBody::Status(DeviceStatus::default()),
                    };
                    if write_frame(&mut stream, &Reply { id: request.id, body }).is_err() {
                        return;
                    }
                }
            }
        });
        let mut link = Link::new(Some(address));
        let start = Stopwatch::start();
        while link.device().is_none() {
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(10));
            link.poll();
        }
        link.push("a".into(), "drop".into());
        settle(&mut link);
        assert!(matches!(link.answer("a"), Some(Pushed::Failed(_))));
        assert!(link.device().is_none() && link.trouble().is_some());
        resume.send(()).expect("resume");
        let start = Stopwatch::start();
        while link.device().is_none() {
            assert!(start.elapsed() < Duration::from_secs(10));
            link.push("a".into(), "retry".into());
            settle(&mut link);
        }
        assert!(matches!(link.answer("a"), Some(Pushed::Refused(_))));
        assert!(link.trouble().is_none(), "an application refusal keeps the device");
    }

    #[test]
    fn a_lost_devices_audio_and_trace_go_with_it() {
        let mut link = Link::new(None);
        link.watch_audio(true);
        link.watch_graph(Some("hero.animgraph.ron"));
        let gone = || Report::Connection { target: 0, status: Err("gone".to_owned()) };
        // One never heard on leaves the words to the connection's own trouble.
        link.reports.send(gone());
        link.poll();
        assert_eq!((link.audio_trouble(), link.trace_trouble()), (None, None));
        link.reports.send(Report::Audio { target: 0, report: Ok(Box::default()) });
        link.reports.send(Report::Trace {
            target: 0,
            graph: "hero.animgraph.ron".to_owned(),
            trace: Ok(Box::default()),
        });
        link.poll();
        assert!(link.device_audio().is_some() && link.graph_trace().is_some());
        link.reports.send(gone());
        link.poll();
        assert_eq!(link.device_audio(), None, "nothing plays on a device that's gone");
        assert_eq!(link.audio_trouble(), Some("gone"));
        assert_eq!(link.graph_trace(), None);
        assert_eq!(link.trace_trouble(), Some("gone"));
    }

    #[test]
    fn queued_commands_do_not_starve_a_due_status_request() {
        let (address, seen, answer) = device();
        let mut link = Link::new(Some(address));
        link.push("a.moves.ron".to_owned(), "first".to_owned());
        assert_eq!(document_at(&seen), "first");
        link.reports.0.lock().expect("reports").clear();
        link.push("b.moves.ron".to_owned(), "second".to_owned());
        // The first document's reply is gated, so the status deadline is known to have passed before
        // the worker chooses its next request. No negative-condition timeout is shortened.
        thread::sleep(STATUS_EVERY);
        answer.send(()).expect("first answer");
        assert_eq!(document_at(&seen), "second");
        assert!(
            link.reports
                .0
                .lock()
                .expect("reports")
                .iter()
                .any(|report| matches!(report, Report::Connection { status: Ok(_), .. }))
        );
        answer.send(()).expect("second answer");
        settle(&mut link);
    }

    /// A device of a test's own: each document it's sent goes to `seen`, and it answers once told to.
    fn device() -> (SocketAddr, Receiver<String>, Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("its address");
        let (seen_out, seen) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            stream.write_all(&Preamble::CURRENT.to_bytes()).expect("a preamble");
            Preamble::read(&mut stream).expect("its preamble").check().expect("the same version");
            while let Ok(request) = read_frame::<Request>(&mut stream) {
                let body = match request.body {
                    RequestBody::Document { text, .. } => {
                        let _ = seen_out.send(text);
                        let _ = answers.recv_timeout(Duration::from_secs(5));
                        ReplyBody::DocumentApplied { owner: "moves".to_owned() }
                    }
                    RequestBody::Terrain(edit) => {
                        let bytes: Vec<_> = edit
                            .tiles
                            .iter()
                            .flat_map(|tile| &tile.writes)
                            .flat_map(|write| &write.bytes)
                            .copied()
                            .collect();
                        let _ = seen_out.send(format!("{bytes:?}"));
                        ReplyBody::TerrainApplied(Default::default())
                    }
                    _ => ReplyBody::Status(DeviceStatus::default()),
                };
                if write_frame(&mut stream, &Reply { id: request.id, body }).is_err() {
                    return;
                }
            }
        });
        (address, seen, answer)
    }

    fn document_at(seen: &Receiver<String>) -> String {
        seen.recv_timeout(Duration::from_secs(5)).expect("the device was sent a document")
    }

    fn settle(link: &mut Link) {
        let since = Stopwatch::start();
        loop {
            link.poll();
            if !link.is_waiting() {
                return;
            }
            assert!(since.elapsed() < Duration::from_secs(5), "a push never came back");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// A dragged number sets on every frame, and a device behind it gets the newest of each, in the order they
    /// were last touched.
    #[test]
    fn a_cvars_newest_value_goes_in_place_of_those_waiting() {
        let mailbox = Mailbox { waiting: Mutex::new(Waiting::default()), wake: Condvar::new() };
        mailbox.put_cvar(0, "a".to_owned(), "1".to_owned());
        mailbox.put_cvar(0, "b".to_owned(), "1".to_owned());
        mailbox.put_cvar(0, "a".to_owned(), "2".to_owned());
        let mut sets = Vec::new();
        while let Next::SetCvar(_, name, value) = mailbox.next(Duration::ZERO) {
            sets.push((name, value));
        }
        let owned = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        assert_eq!(sets, [owned("b", "1"), owned("a", "2")]);
    }

    /// 30 saves behind a device busy with the first: it was sent all 30 in turn, 6.1 s before the newest
    /// took at 200 ms a document, where now it's sent the first and the newest.
    #[test]
    fn saves_behind_a_slow_device_wait_as_the_newest_alone() {
        let (address, seen, answer) = device();
        let mut link = Link::new(Some(address));
        link.push("a.moves.ron".to_owned(), "save 0".to_owned());
        assert_eq!(document_at(&seen), "save 0");
        for save in 1..30 {
            link.push("a.moves.ron".to_owned(), format!("save {save}"));
        }
        assert!(link.is_waiting());
        answer.send(()).expect("the device");
        assert_eq!(document_at(&seen), "save 29");
        link.poll();
        assert_eq!(link.answer("a.moves.ron"), None, "the first reply cannot answer the last save");
        answer.send(()).expect("the device");
        settle(&mut link);
        assert!(matches!(link.last_push(), Some(Pushed::Took { owner, .. }) if owner == "moves"));
        assert_eq!(link.earlier_push(), None, "these were all of the text there still is");
        assert!(seen.try_recv().is_err(), "nothing else went");
    }

    #[test]
    fn same_origin_terrain_keeps_each_zone_and_resolution() {
        use sapphire_livelink::protocol::{TileWrite, TileWrites};
        let mailbox = Mailbox::default();
        let edit = |zone, side, byte| TerrainEdit {
            zone: sapphire_assets::AssetId::from_bytes([zone; 16]),
            side,
            tiles: vec![TileWrites { cell: [0, 0], writes: vec![TileWrite { at: 64, bytes: vec![byte] }] }],
        };
        let edits = [edit(1, 33, 10), edit(2, 33, 20), edit(2, 65, 30)];
        for (id, terrain) in edits.iter().enumerate() {
            assert!(
                mailbox
                    .put_push(WaitingPush {
                        id: id as u64,
                        origin: "hills.terrain.ron".into(),
                        payload: Payload::Terrain(terrain.clone()),
                    })
                    .is_none()
            );
        }
        let waiting = mailbox.lock();
        assert_eq!(waiting.pushes.len(), edits.len());
        for (push, expected) in waiting.pushes.iter().zip(edits) {
            let Payload::Terrain(actual) = &push.payload else { panic!("expected terrain") };
            assert_eq!(actual, &expected);
        }
    }

    #[test]
    fn a_terrain_document_cannot_displace_its_waiting_strokes() {
        use sapphire_livelink::protocol::{TileWrite, TileWrites};

        let (address, seen, answer) = device();
        let mut link = Link::new(Some(address));
        link.push("a.moves.ron".to_owned(), "gate".to_owned());
        assert_eq!(document_at(&seen), "gate");
        let origin = "hills.terrain.ron".to_owned();
        let zone = sapphire_assets::AssetId::from_bytes([5; 16]);
        for byte in [1, 2] {
            let write = TileWrite { at: u32::from(byte), bytes: vec![byte] };
            let tile = TileWrites { cell: [0, 0], writes: vec![write] };
            link.push_terrain(origin.clone(), TerrainEdit { zone, side: 65, tiles: vec![tile] });
        }
        link.push(origin.clone(), "source".to_owned());
        answer.send(()).expect("release");
        assert_eq!(document_at(&seen), "[1, 2]");
        assert_eq!(document_at(&seen), "source");
        link.poll();
        assert!(matches!(
            link.answer_for(&(origin.clone(), PushKind::Terrain(zone, 65))),
            Some(Pushed::Took { .. })
        ));
        assert_eq!(link.answer(&origin), None, "document still waiting");
        answer.send(()).expect("document answer");
        settle(&mut link);
        assert!(matches!(link.answer_for(&(origin.clone(), PushKind::Document)), Some(Pushed::Took { .. })));
        assert_eq!(link.take_terrain_answers(), [TerrainAnswer { origin, cells: vec![[0, 0]], took: true }]);
    }

    #[test]
    fn a_save_that_never_went_says_what_took_its_place() {
        let (address, seen, answer) = device();
        let mut link = Link::new(Some(address));
        link.push("a.moves.ron".to_owned(), "out".to_owned());
        assert_eq!(document_at(&seen), "out");
        link.clear_push();
        link.push("a.moves.ron".to_owned(), "waits".to_owned());
        link.clear_push();
        link.push("a.moves.ron".to_owned(), "newest".to_owned());
        let earlier = link.earlier_push().expect("the one that never went");
        assert_eq!(
            (earlier.origin.as_str(), &earlier.pushed),
            ("a.moves.ron", &Pushed::Failed(REPLACED.to_owned()))
        );
        answer.send(()).expect("the device");
        assert_eq!(document_at(&seen), "newest");
        answer.send(()).expect("the device");
        settle(&mut link);
        assert!(matches!(link.last_push(), Some(Pushed::Took { .. })));
    }

    #[test]
    fn each_file_keeps_its_newest_save() {
        let (address, seen, answer) = device();
        let mut link = Link::new(Some(address));
        link.push("a.moves.ron".to_owned(), "a 0".to_owned());
        assert_eq!(document_at(&seen), "a 0");
        link.push("a.moves.ron".to_owned(), "a 1".to_owned());
        link.push("b.moves.ron".to_owned(), "b 0".to_owned());
        link.push("a.moves.ron".to_owned(), "a 2".to_owned());
        for expected in ["b 0", "a 2"] {
            answer.send(()).expect("the device");
            assert_eq!(document_at(&seen), expected);
        }
        answer.send(()).expect("the device");
        settle(&mut link);
    }

    /// What was waiting for the old device doesn't go there, and doesn't hold up the new one.
    #[test]
    fn a_new_address_goes_ahead_of_what_waited_for_the_old_one() {
        let (old, seen_old, answer_old) = device();
        let (new, seen_new, answer_new) = device();
        let mut link = Link::new(Some(old));
        link.push("a.moves.ron".to_owned(), "out".to_owned());
        assert_eq!(document_at(&seen_old), "out");
        link.push("b.moves.ron".to_owned(), "waits".to_owned());
        link.trouble = Some("old connection error".to_owned());
        link.set_address(Some(new));
        assert!(link.trouble().is_none(), "the new connection is pending");
        let earlier = link.earlier_push().expect("the one that never went");
        assert_eq!(
            (earlier.origin.as_str(), &earlier.pushed),
            ("b.moves.ron", &Pushed::Failed(ADDRESS_MOVED.to_owned()))
        );
        link.push("a.moves.ron".to_owned(), "to the new one".to_owned());
        answer_old.send(()).expect("the device");
        assert_eq!(document_at(&seen_new), "to the new one");
        answer_new.send(()).expect("the device");
        settle(&mut link);
        assert!(matches!(link.last_push(), Some(Pushed::Took { .. })));
        assert!(seen_old.try_recv().is_err(), "nothing else went to the old one");
    }

    /// The words a refusal comes in are `Issue`'s own, held here to what it writes.
    #[test]
    fn a_refusal_comes_apart_into_move_track_and_message() {
        let issues = vec![
            Issue {
                in_move: Some("light_1".to_owned()),
                track: "hitboxes",
                message: "window 12..11 is empty".to_owned(),
            },
            Issue { in_move: None, track: "intents", message: "`light` appears twice".to_owned() },
        ];
        let text = format!("player.moves.ron: {}", MoveSetError::Invalid(issues));
        assert_eq!(
            refusals_of(&text),
            [
                Refusal {
                    in_move: Some("light_1".to_owned()),
                    track: Some("hitboxes".to_owned()),
                    message: "window 12..11 is empty".to_owned(),
                },
                Refusal {
                    in_move: None,
                    track: Some("intents".to_owned()),
                    message: "`light` appears twice".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn a_refusal_that_names_nothing_keeps_its_words() {
        let text = "no fight here plays `other.moves.ron`: it takes [\"player.moves.ron\"]";
        let refusals = refusals_of(text);
        assert_eq!(refusals.len(), 1);
        assert_eq!(refusals[0].track, None);
        assert_eq!(refusals[0].message, text);
    }
}
