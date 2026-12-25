//! The audio pane's list and the slot beside it (M6 T18).
//!
//! **The list** ([`AudioList`]) is every cue under the roots by name, on its bus, and every bus of the mix in its
//! tree, each with the cues on it. It comes from the cue documents and the mix (`.mix.ron`) the set's last look at
//! the roots found, and from any cue open in the editor, whose text it reads in place of its file's, unsaved edits
//! and all. A cue with no sidecar isn't listed: it has no ID, so no cook holds it and nothing could audition it (a
//! test's fixture under the `crates` root, `sapphire_audio`'s `testdata/rain_bed.cue.ron`, is one). Opening a cue
//! writes its sidecar, as any document's open does, so an open cue is listed; one whose file and sidecar are deleted
//! while it's open leaves the list at the next look, until a save writes the sidecar again.
//! It follows the browser's model: [`AudioList::refresh`] runs as the pane draws and reads no file unless
//! the set has made a new look (every 5 s or more, and on an open that needs one; the reads after it are the
//! pane's, outside the look's 1%). At a look it reads only what changed (M6 T12): a cue, a cue table or the mix
//! whose length or time written isn't what it was when last read ([`AudioList::files_read`] counts the reads), so a
//! look at a tree that hasn't changed reads its files' stamps alone; an open cue is read again when its
//! document's revision moves, so an edit is listed on the next draw. A cue names one of the five categories
//! ([`Bus`]), so a bus below one holds no cues of its own. A mix is found by its sidecar: the one a cue table under
//! the roots names, or the first by path. With none, or one that doesn't read, the buses are the five categories
//! alone ([`Mix::plain`]), and the pane says why.
//!
//! **The slot** is [`AudioSlot`]: what the pane draws beside the list, given an [`AudioSlotContext`] that can grow
//! without a break: the list, what's picked in it ([`Picked`]), where a sound's ID is, the roots, the cook and how
//! many cooks have landed, and an outbox of commands the editor runs once the pane has drawn, so what a slot does
//! is recorded and scripted like any other action. It sees plain documents, `sapphire_assets`' [`Cue`] and
//! [`Mix`], never a mixer: the editor's mixer, audition, its sliders, the waveform and the attenuation curve are
//! the slot's own ([`crate::audition`], M6 U12a), and the mix desk too (U12b). The windowed editor puts in an
//! audition on the default output device; an editor made otherwise has [`NoAudition`], which says what's picked and
//! that nothing plays. [`crate::Editor::set_audio_slot`] puts one in. The audition's commands reach the slot through
//! [`AudioSlot::command`], the list followed first.
//!
//! A pick is a command ([`crate::commands::Command::SelectAudio`]): a cue's opens its document, as the browser's
//! row does, so Properties shows it; a bus's lasts until the current document changes.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use egui::{Color32, RichText, Ui};
use sapphire_assets::AssetId;
use sapphire_assets::cue::{Bus, Cue, CueError};
use sapphire_assets::cue_table::CueTable;
use sapphire_assets::mix::{Mix, is_mix_document};
use sapphire_document::identity::Sidecars;
use sapphire_document::{DocumentSet, Kind};
use sapphire_livelink::protocol::AudioReport;
use serde::{Deserialize, Serialize};

use crate::commands::Command;

/// A cue under the roots, or open.
#[derive(Clone, Debug)]
pub struct ListedCue {
    pub path: PathBuf,
    /// Its file's name without `.cue.ron`.
    pub name: String,
    /// What its row says: its name, and as much of its folder as tells it from every other cue of that name (a
    /// line in each language, say).
    pub label: String,
    /// The cue, if its text reads, checked or not.
    pub cue: Option<Cue>,
    /// Why its text doesn't read, or what its check refuses.
    pub problem: Option<String>,
    /// A hash of the cue's own text: a new one is a new text, saved or edited. It doesn't move when a sound the
    /// cue names, the mix or a cook does: a cook of the editor's own moves [`AudioSlotContext::cooks_landed`],
    /// and a sound changed or cooked elsewhere moves nothing a slot is given.
    pub revision: u64,
    /// Whether it was read from an open document, and that document's revision then.
    open: Option<u64>,
}

impl ListedCue {
    /// The bus it plays on, if it reads.
    #[must_use]
    pub fn bus(&self) -> Option<Bus> {
        self.cue.as_ref().map(|cue| cue.bus)
    }
}

/// A bus of the mix, in its tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedBus {
    /// As the mix names it: a category, or a path under one (`sfx/hits`).
    pub name: String,
    /// Its place in the mix's [`Mix::buses`].
    pub index: usize,
    /// How far under its category: 0 for a category.
    pub depth: usize,
    /// The category it is, or is under.
    pub category: Option<Bus>,
    /// The cues on it, by their places in [`AudioList::cues`], in their rows' order: a category's only.
    pub cues: Vec<usize>,
}

/// Where the buses came from.
#[derive(Clone, Debug, Default)]
pub struct ListedMix {
    /// The mix document listed, if one with a sidecar is under the roots.
    pub path: Option<PathBuf>,
    /// Whether a cue table under the roots names it, as the game names the mix it plays.
    pub named: bool,
    /// Why it doesn't read, if it doesn't: the five categories stand in for it.
    pub problem: Option<String>,
    /// The other mix documents under the roots, which the list leaves out.
    pub others: Vec<PathBuf>,
    revision: u64,
}

/// What the pane lists. See the [module docs](self).
#[derive(Clone, Debug)]
pub struct AudioList {
    cues: Vec<ListedCue>,
    mix: Mix,
    listed_mix: ListedMix,
    buses: Vec<ListedBus>,
    /// The set's look the list last followed, by its count of looks.
    look: Option<u64>,
    /// The cue documents that look found.
    looked: Vec<PathBuf>,
    /// The open cues it last read, and their documents' revisions.
    open: BTreeMap<PathBuf, u64>,
    /// Each file it read from disk, as it stood then (M6 T12): a new look reads again only those that changed.
    stamps: BTreeMap<PathBuf, Stamp>,
    /// The mix each cue table it read names, if it names one.
    tables: BTreeMap<PathBuf, Option<AssetId>>,
    /// How many files it has read, counted (M6 T12).
    reads: u64,
}

/// A file as it stood: its length and when it was last written. One the same at both is taken as unchanged, so a
/// look reads only what changed since; a write of the same length within the file system's clock's step is missed
/// until the next that isn't.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    len: u64,
    written: std::time::SystemTime,
}

impl Stamp {
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        Some(Self { len: metadata.len(), written: metadata.modified().ok()? })
    }
}

impl Default for AudioList {
    fn default() -> Self {
        let mix = Mix::plain();
        let buses = tree(&mix, &[]);
        Self {
            cues: Vec::new(),
            mix,
            listed_mix: ListedMix::default(),
            buses,
            look: None,
            looked: Vec::new(),
            open: BTreeMap::new(),
            stamps: BTreeMap::new(),
            tables: BTreeMap::new(),
            reads: 0,
        }
    }
}

impl AudioList {
    /// Every cue, by its label.
    #[must_use]
    pub fn cues(&self) -> &[ListedCue] {
        &self.cues
    }

    /// Every bus, depth first: each category, then what's under it.
    #[must_use]
    pub fn buses(&self) -> &[ListedBus] {
        &self.buses
    }

    /// The mix the buses are of: the five categories alone if there's none or it doesn't read.
    #[must_use]
    pub const fn mix(&self) -> &Mix {
        &self.mix
    }

    /// Which mix that is, and what's wrong with it.
    #[must_use]
    pub const fn listed_mix(&self) -> &ListedMix {
        &self.listed_mix
    }

    /// The cue at `path`.
    #[must_use]
    pub fn cue(&self, path: &Path) -> Option<&ListedCue> {
        self.cues.iter().find(|cue| cue.path == path)
    }

    /// The bus the mix names `name`.
    #[must_use]
    pub fn bus(&self, name: &str) -> Option<&ListedBus> {
        self.buses.iter().find(|bus| bus.name == name)
    }

    /// The cues that don't read, so are on no bus, by their places in [`Self::cues`].
    pub fn unread(&self) -> impl Iterator<Item = usize> + '_ {
        self.cues.iter().enumerate().filter(|(_, cue)| cue.cue.is_none()).map(|(at, _)| at)
    }

    /// Follows the set: after a new look at the roots, the cues and the mix it found, read from their files; and
    /// any open cue whose document's revision moved, read from its text. Otherwise it reads nothing. It says
    /// whether it read, not whether what it read changed: it's `true` at every new look.
    pub fn refresh(&mut self, documents: &DocumentSet) -> bool {
        let scans = documents.scans();
        let new_look = self.look != Some(scans);
        let mut open = BTreeMap::new();
        for id in documents.ids() {
            if let (Some(path), Some(document)) = (documents.path(id), documents.any(id))
                && Kind::of_text(path, || None) == Some(Kind::Cue)
            {
                open.insert(path.to_owned(), (document.revision(), id));
            }
        }
        let revisions: BTreeMap<PathBuf, u64> =
            open.iter().map(|(path, (revision, _))| (path.clone(), *revision)).collect();
        if !new_look && revisions == self.open {
            return false;
        }
        let sidecars = documents.sidecars();
        if new_look {
            self.looked = sidecars
                .documents()
                .filter(|(_, kind)| *kind == Kind::Cue)
                .map(|(path, _)| path.to_owned())
                .collect();
        }
        // A cue with no sidecar has no ID, so no cook holds it and nothing can audition it: a test's fixture
        // under a root, say. It isn't listed until it has one (an open writes it).
        let paths: BTreeSet<&PathBuf> =
            self.looked.iter().chain(open.keys()).filter(|path| sidecars.has_sidecar(path)).collect();
        let mut old: BTreeMap<PathBuf, ListedCue> =
            std::mem::take(&mut self.cues).into_iter().map(|cue| (cue.path.clone(), cue)).collect();
        let mut cues = Vec::with_capacity(paths.len());
        for path in paths {
            let mut old = old.remove(path);
            let (bytes, from) = match open.get(path) {
                Some((revision, id)) => {
                    if let Some(same) = old.take_if(|old| old.open == Some(*revision)) {
                        cues.push(same);
                        continue;
                    }
                    let text = documents.any(*id).map(|document| document.text().as_bytes().to_vec());
                    (text, Some(*revision))
                }
                // A file not open is read again only after a new look, and only if it changed (M6 T12): someone
                // else's save shows then.
                None => {
                    let stamp = new_look.then(|| Stamp::of(path)).flatten();
                    let kept = !new_look || stamp.is_some_and(|stamp| self.stamps.get(path) == Some(&stamp));
                    if let Some(same) = old.take_if(|old| kept && old.open.is_none()) {
                        cues.push(same);
                        continue;
                    }
                    // Stood before it's read, so a write between the two is read again at the next look.
                    let stamp = stamp.or_else(|| Stamp::of(path));
                    self.reads += 1;
                    let bytes = std::fs::read(path).ok();
                    match stamp {
                        Some(stamp) => self.stamps.insert(path.clone(), stamp),
                        None => self.stamps.remove(path),
                    };
                    (bytes, None)
                }
            };
            // A file gone since the look is listed by the next one, or not at all.
            let Some(bytes) = bytes else { continue };
            let revision = hash(&bytes);
            cues.push(match old {
                Some(mut same) if same.revision == revision => {
                    same.open = from;
                    same
                }
                _ => read_cue(path.clone(), &bytes, revision, from),
            });
        }
        if new_look {
            self.follow_mix(sidecars);
        }
        self.look = Some(scans);
        self.open = revisions;
        self.set_cues(cues);
        true
    }

    /// Reads the mix again, if the look found another or its file changed.
    fn follow_mix(&mut self, sidecars: &Sidecars) {
        let mixes: BTreeMap<PathBuf, AssetId> =
            sidecars.assets().filter(|(path, _)| is_mix_document(path)).collect();
        // The game plays the mix its cue table names: a table under the roots says which.
        let tables: Vec<PathBuf> = sidecars
            .documents()
            .filter(|(_, kind)| *kind == Kind::CueTable)
            .map(|(path, _)| path.to_owned())
            .collect();
        let mut named = BTreeSet::new();
        for table in &tables {
            if let Some(mix) = self.table_mix(table) {
                named.insert(mix);
            }
        }
        self.tables.retain(|path, _| tables.contains(path));
        let chosen = mixes.iter().find(|(_, id)| named.contains(id)).or_else(|| mixes.iter().next());
        let path = chosen.map(|(path, _)| path.clone());
        let named = chosen.is_some_and(|(_, id)| named.contains(id));
        let others = mixes.keys().filter(|other| Some(*other) != path.as_ref()).cloned().collect();
        // The same mix, unchanged since it was read: nothing to read again (M6 T12).
        let stamp = path.as_deref().and_then(Stamp::of);
        let unchanged = path.is_some()
            && path == self.listed_mix.path
            && stamp.is_some()
            && stamp.as_ref() == path.as_ref().and_then(|path| self.stamps.get(path));
        if unchanged {
            self.listed_mix.others = others;
            self.listed_mix.named = named;
            return;
        }
        let bytes = path.as_deref().and_then(|path| {
            self.reads += 1;
            std::fs::read(path).ok()
        });
        if let Some(path) = &path {
            // One that couldn't be read is read at the next look, changed or not.
            match stamp.filter(|_| bytes.is_some()) {
                Some(stamp) => self.stamps.insert(path.clone(), stamp),
                None => self.stamps.remove(path),
            };
        }
        let revision = bytes.as_deref().map_or(0, hash);
        if path == self.listed_mix.path && revision == self.listed_mix.revision {
            self.listed_mix.others = others;
            self.listed_mix.named = named;
            return;
        }
        let (mix, problem) = match (&path, bytes) {
            (None, _) => (Mix::plain(), None),
            (Some(_), None) => (Mix::plain(), Some("it can't be read".to_owned())),
            (Some(_), Some(bytes)) => read_mix(&bytes),
        };
        self.mix = mix;
        self.listed_mix = ListedMix { path, named, problem, others, revision };
    }

    /// The mix the cue table at `path` names, read again only if it changed since it was last read.
    fn table_mix(&mut self, path: &Path) -> Option<AssetId> {
        let stamp = Stamp::of(path);
        if let Some(named) = self.tables.get(path)
            && stamp.is_some()
            && self.stamps.get(path) == stamp.as_ref()
        {
            return *named;
        }
        self.reads += 1;
        let text = std::fs::read_to_string(path).ok();
        // As for the mix: one that couldn't be read has no stamp.
        let stamp = stamp.filter(|_| text.is_some());
        let named = text.and_then(|text| CueTable::from_ron(&text).ok()?.mix());
        match stamp {
            Some(stamp) => self.stamps.insert(path.to_owned(), stamp),
            None => self.stamps.remove(path),
        };
        self.tables.insert(path.to_owned(), named);
        named
    }

    /// How many files it has read since it was made (M6 T12): a look reads only those that changed.
    #[must_use]
    pub const fn files_read(&self) -> u64 {
        self.reads
    }

    /// Takes `cues` as the list's, labelled and in order, and puts them on their buses.
    fn set_cues(&mut self, mut cues: Vec<ListedCue>) {
        let mut named: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (at, cue) in cues.iter().enumerate() {
            named.entry(cue.name.clone()).or_default().push(at);
        }
        for same in named.values() {
            if let [only] = same.as_slice() {
                cues[*only].label = cues[*only].name.clone();
                continue;
            }
            // As many of the folders above each as tell them all apart: `greet (en)`, then `greet (a/en)`.
            let folders: Vec<Vec<String>> = same
                .iter()
                .map(|at| {
                    let parent = cues[*at].path.parent().unwrap_or(Path::new(""));
                    parent.iter().rev().map(|part| part.to_string_lossy().into_owned()).collect()
                })
                .collect();
            let deepest = folders.iter().map(Vec::len).max().unwrap_or(0).max(1);
            let label = |at: usize, depth: usize| {
                let parts: Vec<&str> = folders[at].iter().take(depth).rev().map(String::as_str).collect();
                format!("{} ({})", cues[same[at]].name, parts.join("/"))
            };
            let depth = (1..=deepest)
                .find(|depth| {
                    let labels: BTreeSet<String> = (0..same.len()).map(|at| label(at, *depth)).collect();
                    labels.len() == same.len()
                })
                .unwrap_or(deepest);
            let labels: Vec<String> = (0..same.len()).map(|at| label(at, depth)).collect();
            for (index, label) in same.iter().zip(labels) {
                cues[*index].label = label;
            }
        }
        cues.sort_by(|a, b| (&a.label, &a.path).cmp(&(&b.label, &b.path)));
        self.buses = tree(&self.mix, &cues);
        self.cues = cues;
    }
}

/// Reads a cue: the cue as written, and what its check says of it.
fn read_cue(path: PathBuf, bytes: &[u8], revision: u64, open: Option<u64>) -> ListedCue {
    let file = path.file_name().map(|name| name.to_string_lossy());
    let name = Kind::Cue.stem(&path).map_or_else(|| file.unwrap_or_default().into_owned(), str::to_owned);
    let (cue, problem) = match std::str::from_utf8(bytes) {
        Err(error) => (None, Some(format!("it isn't text: {error}"))),
        Ok(text) => match Cue::from_document(text) {
            Ok(cue) => (Some(cue), None),
            // It reads but can't be played: it's still on its bus.
            Err(error @ CueError::Field { .. }) => {
                (sapphire_serialize::from_ron::<Cue>(text).ok(), Some(error.to_string()))
            }
            Err(error) => (None, Some(error.to_string())),
        },
    };
    ListedCue { path, label: name.clone(), name, cue, problem, revision, open }
}

/// Reads a mix, or the five categories and why not.
fn read_mix(bytes: &[u8]) -> (Mix, Option<String>) {
    let read = std::str::from_utf8(bytes)
        .map_err(|error| format!("it isn't text: {error}"))
        .and_then(|text| Mix::from_document(text).map_err(|error| error.to_string()));
    match read {
        Ok(mix) => (mix, None),
        Err(problem) => (Mix::plain(), Some(problem)),
    }
}

/// The mix's buses depth first, each category with the cues that name it.
fn tree(mix: &Mix, cues: &[ListedCue]) -> Vec<ListedBus> {
    let parents: Vec<Option<usize>> = (0..mix.buses.len()).map(|bus| mix.parent(bus)).collect();
    let mut buses = Vec::with_capacity(mix.buses.len());
    let mut pending: Vec<(usize, usize)> =
        (0..mix.buses.len()).rev().filter(|bus| parents[*bus].is_none()).map(|bus| (bus, 0)).collect();
    while let Some((index, depth)) = pending.pop() {
        let name = &mix.buses[index].name;
        let category = Bus::from_mix_name(name.split('/').next().unwrap_or_default());
        let on = cues
            .iter()
            .enumerate()
            .filter(|(_, cue)| depth == 0 && cue.bus().is_some_and(|bus| bus.mix_name() == name))
            .map(|(at, _)| at)
            .collect();
        buses.push(ListedBus { name: name.clone(), index, depth, category, cues: on });
        pending.extend(
            (0..mix.buses.len()).rev().filter(|bus| parents[*bus] == Some(index)).map(|bus| (bus, depth + 1)),
        );
    }
    buses
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// What's picked in the list, as a command says it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioPick {
    /// A cue, by its document's path: it opens, and is the current document.
    Cue(PathBuf),
    /// A bus, as the mix names it.
    Bus(String),
}

/// What's picked, as the slot is given it.
#[derive(Clone, Copy, Debug)]
pub enum Picked<'a> {
    Cue(&'a ListedCue),
    Bus(&'a ListedBus),
}

/// What a slot is given each frame the pane draws. It grows as slots need more, without a break.
pub struct AudioSlotContext<'a> {
    /// The whole list.
    pub list: &'a AudioList,
    /// What's picked in it.
    pub picked: Option<Picked<'a>>,
    /// The roots the set looks under.
    pub roots: &'a [PathBuf],
    /// The folder of the cook's packs, if one's been found: where a cue's cooked sounds and mouth curves are.
    pub content: Option<&'a Path>,
    /// How many cooks of the editor's own have landed (its cooker's, which runs after a save in the editor): a
    /// new one is new cooked sounds, mouth curves and mix. A sound re-recorded, or a cook run elsewhere, doesn't
    /// move it.
    pub cooks_landed: u64,
    /// The device's audio, as live link last reported it while followed (M6 U12b), for the mix desk to show beside
    /// the audition's: none while it isn't followed or hasn't answered.
    pub device: Option<&'a AudioReport>,
    /// The device's audio is followed ([`Command::WatchDeviceAudio`]), and why it can't say, if it can't.
    pub device_watched: bool,
    pub device_trouble: Option<&'a str>,
    sidecars: &'a Sidecars,
    asked: &'a mut Vec<Command>,
}

impl<'a> AudioSlotContext<'a> {
    pub(crate) fn new(
        list: &'a AudioList,
        picked: Option<Picked<'a>>,
        documents: &'a DocumentSet,
        content: Option<&'a Path>,
        cooks_landed: u64,
        asked: &'a mut Vec<Command>,
    ) -> Self {
        Self {
            list,
            picked,
            roots: documents.roots(),
            content,
            cooks_landed,
            device: None,
            device_watched: false,
            device_trouble: None,
            sidecars: documents.sidecars(),
            asked,
        }
    }

    /// With the device's audio as live link has it (M6 U12b).
    #[must_use]
    pub(crate) fn with_device(mut self, link: &'a crate::link::Link) -> Self {
        self.device = link.device_audio();
        self.device_watched = link.audio_watched();
        self.device_trouble = link.audio_trouble();
        self
    }

    /// Where the source with this ID is (a sound a cue names, say), by the set's last look.
    #[must_use]
    pub fn source_of(&self, id: AssetId) -> Option<PathBuf> {
        self.sidecars.source_of(id)
    }

    /// Asks the editor to run `command` once the pane has drawn, through [`crate::Editor::run`], as a button's
    /// press does: it's recorded and scripted like any other.
    pub fn ask(&mut self, command: Command) {
        self.asked.push(command);
    }
}

impl fmt::Debug for AudioSlotContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioSlotContext")
            .field("picked", &self.picked)
            .field("roots", &self.roots)
            .field("content", &self.content)
            .field("cooks_landed", &self.cooks_landed)
            .finish_non_exhaustive()
    }
}

/// What draws beside the list (U12a's audition, U12b's mix desk), each frame the pane is drawn, and runs the
/// commands that are its own (M6 U12a: [`Command::AuditionPlay`] and the rest), given the list as it follows the set
/// first. A slot is any type, so a test can reach the one it put in ([`crate::Editor::audio_slot`]).
pub trait AudioSlot: fmt::Debug + std::any::Any {
    fn slot_ui(&mut self, ui: &mut Ui, cx: &mut AudioSlotContext<'_>);

    /// Runs `command`, one of the slot's own, or says why not; a slot with no audition refuses them all.
    fn command(&mut self, command: &Command, cx: &mut AudioSlotContext<'_>) -> Result<(), String> {
        let _ = cx;
        Err(format!("{} needs an audition beside the audio pane, and none is there", command.name()))
    }

    /// Called once every frame the editor draws, the audio pane shown or not (M6 U12a), before any pane: a slot
    /// whose mixer plays moves it on here, so a hidden pane's voices end and its ducks release as the game's would.
    fn poll(&mut self, ctx: &egui::Context) {
        let _ = ctx;
    }
}

/// The slot of an editor with no audition (a test's, one with no window): what's picked, and that nothing plays.
#[derive(Debug, Default)]
pub struct NoAudition;

/// What [`NoAudition`] says of audition.
pub const NO_AUDITION: &str = "Nothing plays here: only the windowed editor auditions.";

impl AudioSlot for NoAudition {
    fn slot_ui(&mut self, ui: &mut Ui, cx: &mut AudioSlotContext<'_>) {
        match cx.picked {
            None => {
                ui.label("Pick a cue or a bus.");
            }
            Some(Picked::Cue(cue)) => {
                ui.label(RichText::new(&cue.label).strong());
                ui.label(
                    RichText::new(cue.path.display().to_string()).small().color(Color32::from_gray(150)),
                );
                match &cue.cue {
                    Some(read) => {
                        ui.label(format!("On {}, {} sounds", read.bus.mix_name(), read.sounds().len()));
                    }
                    None => {
                        ui.label("On no bus: it doesn't read.");
                    }
                }
                if let Some(problem) = &cue.problem {
                    ui.colored_label(Color32::from_rgb(255, 170, 90), problem);
                }
            }
            Some(Picked::Bus(bus)) => {
                ui.label(RichText::new(&bus.name).strong());
                let volume = cx.list.mix().buses.get(bus.index).map_or(0.0, |of| of.volume_db);
                ui.label(format!("{volume:+.1} dB, {} cues", bus.cues.len()));
            }
        }
        ui.add_space(8.0);
        ui.label(RichText::new(NO_AUDITION).small().color(Color32::from_gray(150)));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    const HIT: &str = include_str!("../../../content/audio/hit_heavy.cue.ron");
    const MIX: &str = include_str!("../../../content/audio/game.mix.ron");
    const MIX_META: &str = include_str!("../../../content/audio/game.mix.ron.meta");

    fn listed(path: &str, text: &str) -> ListedCue {
        read_cue(PathBuf::from(path), text.as_bytes(), hash(text.as_bytes()), None)
    }

    /// A folder of this test's own, gone when it ends.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let unique = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("sapphire_editor_audio_{name}_{}_{unique}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("a temp dir");
            Self(dir)
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("its folder");
            std::fs::write(&path, text).expect("a test file");
            path
        }

        /// A cue at `name` with a sidecar of its own, as the list takes only a cue with an ID.
        fn cue(&self, name: &str, text: &str) -> PathBuf {
            let path = self.write(name, text);
            let id = sapphire_document::identity::new_id().expect("an ID");
            let sidecar = sapphire_document::identity::sidecar_text(id, None);
            std::fs::write(sapphire_document::identity::sidecar_path(&path), sidecar).expect("its sidecar");
            path
        }

        /// The list as a pane under this folder would first read it.
        fn list(&self) -> (DocumentSet, AudioList) {
            let mut documents = DocumentSet::new(vec![self.0.clone()]);
            documents.rescan().expect("a look");
            let mut list = AudioList::default();
            assert!(list.refresh(&documents));
            (documents, list)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A mix whose sidecar holds `id`.
    fn meta(id: &str) -> String {
        MIX_META.replace("9786340a-c6ae-4ffb-b3cb-8ec5220b9fb3", id)
    }

    #[test]
    fn a_tree_puts_each_bus_under_its_parent_and_the_cues_on_their_category() {
        let mut mix = Mix::plain();
        let mut add = |name: &str| {
            let mut bus = mix.buses[0].clone();
            name.clone_into(&mut bus.name);
            mix.buses.push(bus);
        };
        add("sfx/hits");
        add("music/stems");
        add("sfx/hits/heavy");
        mix.check().expect("a mix");
        let ui = HIT.replace("bus: Sfx", "bus: Ui");
        let cues = [listed("a/hit_heavy.cue.ron", HIT), listed("a/click.cue.ron", &ui)];
        let buses = tree(&mix, &cues);
        let names: Vec<(&str, usize)> = buses.iter().map(|bus| (bus.name.as_str(), bus.depth)).collect();
        assert_eq!(
            names,
            [
                ("sfx", 0),
                ("sfx/hits", 1),
                ("sfx/hits/heavy", 2),
                ("ambience", 0),
                ("ui", 0),
                ("music", 0),
                ("music/stems", 1),
                ("voice", 0)
            ]
        );
        assert_eq!(buses[0].cues, [0]);
        assert_eq!(buses[4].cues, [1]);
        assert!(buses[1].cues.is_empty(), "a cue names a category");
        assert_eq!(buses[2].category, Some(Bus::Sfx));
    }

    #[test]
    fn a_cue_that_reads_but_fails_its_check_is_on_its_bus_with_why() {
        let loud = HIT.replace("volume_db: (-3.0, -1.0)", "volume_db: (-3.0, 40.0)");
        let cue = listed("loud.cue.ron", &loud);
        assert_eq!(cue.bus(), Some(Bus::Sfx));
        assert!(cue.problem.as_deref().is_some_and(|why| why.contains("volume_db")), "{:?}", cue.problem);
        let broken = listed("broken.cue.ron", "(type: \"sapphire::assets::Cue\", version: 3, data: (play: ");
        assert!(broken.cue.is_none() && broken.problem.is_some());
        assert_eq!(broken.name, "broken");
        assert_eq!(listed("Loud.CUE.RON", HIT).name, "Loud");
    }

    #[test]
    fn cues_of_one_name_are_told_apart_by_as_much_of_their_folders_as_it_takes() {
        let mut list = AudioList::default();
        list.set_cues(vec![
            listed("vo/ja/greet.cue.ron", HIT),
            listed("vo/en/greet.cue.ron", HIT),
            listed("x/hit.cue.ron", HIT),
            listed("a/en/step.cue.ron", HIT),
            listed("b/en/step.cue.ron", HIT),
            listed("step.cue.ron", HIT),
        ]);
        let labels: Vec<&str> = list.cues().iter().map(|cue| cue.label.as_str()).collect();
        assert_eq!(labels, ["greet (en)", "greet (ja)", "hit", "step ()", "step (a/en)", "step (b/en)"]);
        assert_eq!(list.bus("sfx").expect("a category").cues.len(), 6);
    }

    #[test]
    fn with_no_mix_the_buses_are_the_categories_and_cues_that_dont_read_are_apart() {
        let dir = TestDir::new("no_mix");
        dir.cue("hit.cue.ron", HIT);
        dir.cue("broken.cue.ron", "(not a cue");
        // A mix with no sidecar isn't found: the pane says a mix is found by its sidecar.
        dir.write("game.mix.ron", MIX);
        let (_, list) = dir.list();
        assert_eq!(list.listed_mix().path, None);
        let names: Vec<&str> = list.buses().iter().map(|bus| bus.name.as_str()).collect();
        assert_eq!(names, Bus::ALL.map(Bus::mix_name));
        let unread: Vec<&str> = list.unread().map(|at| list.cues()[at].name.as_str()).collect();
        assert_eq!(unread, ["broken"]);
        assert_eq!(list.bus("sfx").expect("a category").cues.len(), 1);
    }

    #[test]
    fn a_mix_that_doesnt_read_stands_the_categories_in_and_says_why() {
        let dir = TestDir::new("bad_mix");
        dir.write("game.mix.ron", "(not a mix");
        dir.write("game.mix.ron.meta", MIX_META);
        let (_, list) = dir.list();
        assert!(list.listed_mix().path.is_some());
        assert!(list.listed_mix().problem.is_some());
        assert_eq!(list.buses().len(), Bus::ALL.len());
    }

    #[test]
    fn of_several_mixes_the_one_a_cue_table_names_is_listed() {
        let dir = TestDir::new("mixes");
        let named = "8f3a1d6e-5b2c-4e7f-9a01-23456789abcd";
        let voice = "(name: \"voice\", room_db: Some(-16.0)),";
        let quiet = MIX.replacen(voice, &format!("{voice}\n            (name: \"voice/quiet\"),"), 1);
        assert_ne!(quiet, MIX, "a bus added");
        dir.write("a/first.mix.ron", MIX);
        dir.write("a/first.mix.ron.meta", MIX_META);
        dir.write("b/second.mix.ron", &quiet);
        dir.write("b/second.mix.ron.meta", &meta(named));
        let (_, list) = dir.list();
        assert!(list.listed_mix().path.as_deref().is_some_and(|path| path.ends_with("a/first.mix.ron")));
        assert!(!list.listed_mix().named, "none names one: the first by path");
        assert_eq!(list.listed_mix().others.len(), 1);

        let table = include_str!("../../../crates/sapphire_cues/default_cues.ron");
        let shipped = table
            .lines()
            .find(|line| line.trim_start().starts_with("mix:"))
            .expect("the table names its mix");
        dir.write("game_cues.ron", &table.replace(shipped, &format!("    mix: Some(\"{named}\"),")));
        let (_, list) = dir.list();
        assert!(list.listed_mix().path.as_deref().is_some_and(|path| path.ends_with("b/second.mix.ron")));
        assert!(list.listed_mix().named);
        assert!(list.bus("voice/quiet").is_some());
    }

    /// A cue with no sidecar, such as a test's fixture under the `crates` root, has no ID for a cook to hold or an
    /// audition to play, so it isn't listed; given one, by someone's save or by opening it (which writes it), it is.
    #[test]
    fn a_cue_with_no_sidecar_isnt_listed() {
        let dir = TestDir::new("no_sidecar");
        let hit = dir.cue("hit.cue.ron", HIT);
        let fixture = dir.write("testdata/rain_bed.cue.ron", HIT);
        let other = dir.write("testdata/other.cue.ron", HIT);
        let (mut documents, mut list) = dir.list();
        let names: Vec<&str> = list.cues().iter().map(|cue| cue.name.as_str()).collect();
        assert_eq!(names, ["hit"]);
        assert_eq!(list.bus("sfx").expect("a category").cues.len(), 1);

        let id = sapphire_document::identity::new_id().expect("an ID");
        let sidecar = sapphire_document::identity::sidecar_text(id, None);
        std::fs::write(sapphire_document::identity::sidecar_path(&fixture), sidecar).expect("its sidecar");
        assert!(!list.refresh(&documents), "a sidecar saved elsewhere waits for a look");
        documents.rescan().expect("a look");
        assert!(list.refresh(&documents));
        assert!(list.cue(&fixture).is_some(), "an ID, so listed");
        assert!(list.cue(&other).is_none());

        Kind::Cue.open(&mut documents, &other).expect("opened");
        assert!(sapphire_document::identity::sidecar_path(&other).exists(), "an open gives it an ID");
        assert!(list.refresh(&documents));
        assert!(list.cue(&other).is_some(), "open, with an ID");
        assert!(list.cue(&hit).is_some());
    }

    #[test]
    fn a_new_look_or_an_open_cues_edit_is_read_and_nothing_else() {
        let dir = TestDir::new("follow");
        let hit = dir.cue("hit.cue.ron", HIT);
        let (mut documents, mut list) = dir.list();
        assert!(!list.refresh(&documents), "nothing new: nothing read");
        std::fs::write(&hit, HIT.replacen("bus: Sfx", "bus: Ui", 1)).expect("someone's save");
        assert!(!list.refresh(&documents), "a file not open waits for a look");
        documents.rescan().expect("a look");
        assert!(list.refresh(&documents));
        assert_eq!(list.cue(&hit).and_then(ListedCue::bus), Some(Bus::Ui));

        let id = Kind::Cue.open(&mut documents, &hit).expect("opened");
        assert!(list.refresh(&documents), "opened: read from its document");
        assert!(!list.refresh(&documents));
        let before = list.cue(&hit).expect("listed").revision;
        let bus = "bus".parse().expect("a path");
        documents.any_mut(id).expect("open").set_ron("x", &bus, "Music").expect("set");
        assert!(list.refresh(&documents), "an edit is read at once");
        let listed = list.cue(&hit).expect("listed");
        assert_ne!(listed.revision, before);
        assert_eq!(listed.bus(), Some(Bus::Music));
    }

    /// A mix or a table that can't be read, held by another program or closed to its reader, is read at the next look,
    /// though nothing has written it since.
    #[cfg(unix)]
    #[test]
    fn a_mix_and_a_table_that_couldnt_be_read_are_read_at_the_next_look() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("unread");
        let mix = dir.write("game.mix.ron", MIX);
        dir.write("game.mix.ron.meta", MIX_META);
        let table =
            dir.write("game_cues.ron", include_str!("../../../crates/sapphire_cues/default_cues.ron"));
        let mode = |mode| {
            for path in [&mix, &table] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("its mode");
            }
        };
        mode(0o000);
        let (mut documents, mut list) = dir.list();
        mode(0o600);
        documents.rescan().expect("a look");
        assert!(list.refresh(&documents));
        assert_eq!(list.listed_mix().problem, None, "the mix");
        assert!(list.listed_mix().named, "the table");
    }

    /// A look reads only the files that changed since they were read (M6 T12): a tree at rest, none.
    #[test]
    fn a_new_look_reads_only_the_files_that_changed() {
        let dir = TestDir::new("stamps");
        let hit = dir.cue("hit.cue.ron", HIT);
        dir.cue("click.cue.ron", &HIT.replacen("bus: Sfx", "bus: Ui", 1));
        dir.write("a/first.mix.ron", MIX);
        dir.write("a/first.mix.ron.meta", MIX_META);
        let (mut documents, mut list) = dir.list();
        let first = list.files_read();
        assert!(first >= 3, "both cues and the mix: {first}");
        for _ in 0..3 {
            documents.rescan().expect("a look");
            list.refresh(&documents);
        }
        assert_eq!(list.files_read(), first, "looks at what hasn't changed read nothing");
        std::fs::write(&hit, HIT.replacen("bus: Sfx", "bus: Music", 1)).expect("someone's save");
        documents.rescan().expect("a look");
        assert!(list.refresh(&documents));
        assert_eq!(list.files_read(), first + 1, "only the cue that changed");
        assert_eq!(list.cue(&hit).and_then(ListedCue::bus), Some(Bus::Music));
        assert_eq!(list.cues().len(), 2);
    }
}
