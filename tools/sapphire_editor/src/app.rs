//! The editor's interface and state, everything but its window: [`Editor::ui`] draws into any `egui::Ui`,
//! so tests and [`crate::capture`] drive exactly what a person sees, with no window.
//!
//! Its panes are a [`Shell`] over one [`DocumentSet`]. The timeline shows one document of moves ([`Editor`]'s
//! `moves`), and the top bar's save and undo act on the current one, which is whichever was last opened or
//! edited: a timeline's edit makes its document current again. Nothing is lost by opening another document,
//! since the set holds what's unsaved in each, so only closing one or the window asks.
//!
//! A [`Journal`] keeps what's unsaved on disk after each command, and offers back what an editor that stopped
//! without saving kept: [`Command::Recover`] takes an offer back, as the document it was or in conflict with a
//! file that moved on, which the top bar's three answers settle as any conflict, and [`Command::DropRecovered`]
//! lets it go.
//!
//! A selection holds objects by document and path, across documents; the Properties pane edits the fields they
//! share, each edit one step of undo over every document it touched, and undo of any of those documents takes
//! the whole of it back ([`sapphire_document::SetStep`]).

mod audio;
mod browser;
mod brush;
mod cooking;
mod cvars;
mod device;
mod dispatch;
mod effects;
mod foliage;
mod graph;
mod in_game;
mod inspector;
mod look;
mod luau;
mod made;
mod materials;
mod measure;
mod palette;
mod place;
mod problems;
mod properties;
mod roots;
mod screen;
mod selection;
mod sequencer;
mod terrain;
mod timeline_pane;
mod top_bar;
mod water;
mod weather;
mod zone;

pub use dispatch::ScriptError;
pub use in_game::{GAME_ANSWER, GAME_STARTUP};
pub use sequencer::RATE;
pub use zone::SNAP;

use std::collections::BTreeSet;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use egui::{Color32, Key, Modifiers, RichText, Sense, TextEdit, Ui, Vec2};
use sapphire_assets::AssetId;
use sapphire_core::Name;
use sapphire_document::disk::Temporary;
use sapphire_document::{
    AnyDocument, DocumentSet, Journal, Kind, Noticed, ObjectId, PropertyPath, Rebased, SetError, Took,
};
use sapphire_livelink::protocol::MoveAttempt;
use sapphire_moves::{MoveDocument, MoveSet, MoveSetDocument};
use sapphire_render::quality::TierId;
use sapphire_time::Stopwatch;

use crate::commands::{Command, as_listed};
use crate::cook::Cooker;
use crate::cooked::{self, Cook};
use crate::edits::{self, EditError, EntryRef, EntryValue, MovesDocument, Track};
use crate::figure::{Casting, Figure, Figures};
use crate::game::{Game, GameDied, Launcher};
use crate::judge::judge;
use crate::link::{Link, Pushed};
use crate::play::{PlayRequest, Snapshot};
use crate::preview::{self, FigureCache, Overlays, PosedFigure, View};
use crate::run::{Frame, Run, Setup};
use crate::shell::{Pane, PaneUi, Shell};
use crate::thumbs::{ThumbnailFrame, Thumbnails};
use crate::timeline::{self, Action, Drag, Part, PhaseEdge, Problem, TimelineView};
use crate::timing::Span;
use crate::viewport::{ViewportFrame, ViewportPane};

/// How often the file and the cook are looked at again.
const POLL_SECONDS: f64 = 1.0;
/// How often what's under the roots is looked at again, for the browser and for a copy of what's open. A look
/// at this repository takes about 15 ms in a debug build, so it isn't for every frame, and it waits for a drag;
/// it's walked off the frame's thread ([`roots`], M6 T12g). The files open are read whole at the same pace,
/// whatever their lengths and modified times say (M6 T12b).
const RESCAN_SECONDS: f64 = 5.0;
/// The speeds "play" offers.
const SPEEDS: [(f32, &str); 4] = [(1.0, "1×"), (0.5, "0.5×"), (0.25, "0.25×"), (0.1, "0.1×")];
/// The device a window's live link talks to, unless told otherwise (`--link`).
pub const DEFAULT_LINK: &str = "127.0.0.1:7811";

/// How an editor starts.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The `.moves.ron` to open.
    pub file: Option<PathBuf>,
    /// The folder of a cook's packs: `target/content/desktop`. Found from the file's folder if not given.
    pub content: Option<PathBuf>,
    /// A device's live link, or none: an editor talks to no device it wasn't given (M6 line 51), so a test's or a
    /// script's saves reach nobody's game on the machine. A window's command line gives [`DEFAULT_LINK`] when
    /// `--link` doesn't say ([`crate::cli::parse`]).
    pub link: Option<SocketAddr>,
    /// The pipeline a save's cook runs: the one `cargo xtask content` builds beside the cook if not given
    /// ([`crate::cook::CookPlan::for_cook`]).
    pub pipeline: Option<PathBuf>,
    /// The dev sandbox Play in game starts: the one beside the editor's own binary if not given
    /// ([`crate::game::Sandbox::beside_editor`]).
    pub game: Option<PathBuf>,
}

/// A note for the top of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub trouble: bool,
}

/// What's playing.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Playing {
    started: f64,
    first_frame: usize,
}

/// One successful authored/compiled preview. Invalid edits never mix new casting with old tables.
#[derive(Debug)]
struct PreviewSnapshot {
    document: MoveSetDocument,
    set: MoveSet,
}

impl PreviewSnapshot {
    fn move_at(&self, name: Option<&str>, index: usize) -> Option<&MoveDocument> {
        // Names survive reordering. A renamed/removed move falls back to its prior slot, then first.
        self.document
            .moves
            .iter()
            .find(|mv| Some(mv.name.as_str()) == name)
            .or_else(|| self.document.moves.get(index))
            .or_else(|| self.document.moves.first())
    }
}

/// The cook, once read.
#[derive(Debug, Default)]
struct CookState {
    cook: Option<Cook>,
    why_none: Option<String>,
    /// What a cook made of this document: what its clips' tables are read from.
    set: Option<MoveSet>,
    figures: Figures,
    casting: Option<Casting>,
    /// Goes up when the cook changes, for what's cached from it.
    generation: u64,
    /// Every pack identity at the last attempt, including a failed read to avoid idle retry loops.
    tried: Option<Result<Vec<cooked::PackStamp>, String>>,
}

/// The document the top bar acts on, as tests and the top bar read it.
#[derive(Clone, Copy)]
pub struct Current<'a> {
    id: AssetId,
    document: &'a dyn AnyDocument,
    path: &'a Path,
    conflict: Option<&'a [u8]>,
}

/// What the file says, where that's waiting to be settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict<'a> {
    Text(&'a str),
    /// It isn't text any more: there's nothing to take, and only keeping what's here gets past it.
    NotText,
}

impl<'a> Current<'a> {
    #[must_use]
    pub const fn id(&self) -> AssetId {
        self.id
    }

    #[must_use]
    pub fn text(&self) -> &'a str {
        self.document.text()
    }

    #[must_use]
    pub const fn document(&self) -> &'a dyn AnyDocument {
        self.document
    }

    #[must_use]
    pub const fn path(&self) -> &'a Path {
        self.path
    }

    #[must_use]
    pub fn file_name(&self) -> String {
        self.path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.document.is_dirty()
    }

    #[must_use]
    pub fn in_gesture(&self) -> bool {
        self.document.in_gesture()
    }

    #[must_use]
    pub fn undo_label(&self) -> Option<&'a str> {
        self.document.undo_label()
    }

    #[must_use]
    pub fn redo_label(&self) -> Option<&'a str> {
        self.document.redo_label()
    }

    /// What the file says, if it changed on disk and that's waiting to be settled.
    #[must_use]
    pub fn conflict(&self) -> Option<Conflict<'a>> {
        let bytes = self.conflict?;
        Some(std::str::from_utf8(bytes).map_or(Conflict::NotText, Conflict::Text))
    }
}

/// The whole editor.
#[derive(Debug)]
pub struct Editor {
    documents: DocumentSet,
    /// The document of moves the timeline shows.
    moves: Option<AssetId>,
    /// The document the top bar acts on.
    current: Option<AssetId>,
    /// The pane the pointer last pressed in: the timeline's keys are its own while the timeline was pressed last, or
    /// while its document is current, and no other pane's.
    pressed_pane: Option<Pane>,
    shell: Shell,
    /// Where the layout lasts, and what it last said there, or nothing until a pass has drawn it: the first
    /// tidies the tree, which is no change anyone made.
    layout: Option<(PathBuf, Option<egui_tiles::Tree<Pane>>)>,
    browser: browser::Browser,
    /// The browser's thumbnails (M6 T10).
    thumbnails: Thumbnails,
    /// Whether the pointer, a button or a scroll moved in the last pass: a thumbnail's frame then draws fewer.
    input_moving: bool,
    properties: properties::PropertiesPanel,
    cvar_panel: cvars::CvarPanel,
    zone: zone::ZonePanel,
    sequencer: sequencer::SequencerPanel,
    screen: screen::ScreenPanel,
    /// How the look pane shows the look-dev stage (M6 T15a).
    look: look::LookPanel,
    /// A ramp's and a region colour's widgets, and who wears the ramp or material the look pane shows (M6 T15b).
    materials: materials::MaterialsPanel,
    /// How the effects pane plays an effect on the look-dev stage, and what it has hold of (M6 T14).
    effects: effects::EffectsPanel,
    /// The weather pane's scrub through a day, what it follows and what it has hold of (M6 Y8).
    weather: weather::WeatherPanel,
    water: water::WaterPanel,
    /// The foliage pane's cell and the plan it shows (M6 G7).
    foliage: foliage::FoliagePanel,
    /// The brush on a zone's viewport, and the terrain's heights it reads (M6 T13b).
    brush: brush::BrushPanel,
    /// The audio pane's list and its slot (M6 T18).
    audio: audio::AudioPanel,
    /// The graph pane's graph, its canvas and what plays in it (M6 T17b).
    graph: graph::GraphPanel,
    now: f64,
    content: Option<PathBuf>,
    cook: CookState,
    /// The pipeline a save's cook runs, if named.
    pipeline: Option<PathBuf>,
    /// Cooks of what's saved: made at the first save with a cook to remake.
    cooker: Option<Cooker>,
    /// Why a save couldn't ask for a cook, if one couldn't.
    no_cooker: Option<String>,
    /// The previous window exhausted its wait with saves left to cook.
    cook_interrupted: bool,
    /// The open document the last cook refused, found once when it ended.
    refused: Option<AssetId>,
    /// The dev sandbox a game plays in, if one was named.
    game_binary: Option<PathBuf>,
    /// What starts a game in place of that sandbox: a test's stand-in.
    launcher: Option<Box<dyn Launcher>>,
    /// The game playing, a child process on the link (M6 T19).
    game: Option<Game>,
    /// Play waiting for the saved sources to cook before the child mounts its first packs.
    waiting_game: Option<crate::game::GameTarget>,
    /// Whether a cook has ended since Play was last asked for: one that refused stops a Play that waited for it, and
    /// an older refusal doesn't.
    cooked_since_play: bool,
    /// A stopped scenario still writing its recording. Joined on completion or editor shutdown.
    saving_game: Option<std::thread::JoinHandle<Result<String, String>>>,
    /// The last game that stopped by itself, and the end of its log, until another plays.
    game_died: Option<GameDied>,
    /// Where the link pointed before a game took it, to go back to when it's gone.
    link_before_game: Option<Option<SocketAddr>>,
    /// What a save or a cook had for a game still starting, sent once it says where it listens.
    game_held: Vec<in_game::Held>,
    /// The files pushed to a game since a script last waited for it, whose answers that wait reads.
    game_pushes: Vec<(String, crate::link::PushKind)>,
    /// Zone owning the live tile state. Reopening a different zone under the same stem mustn't redirect it.
    live_zone: Option<AssetId>,
    /// A local edit that could not be addressed to one open zone.
    live_zone_problem: Option<String>,
    /// The frame's brush runs for a game playing the zone their terrain is of (M6 W14b), by the terrain document,
    /// merged a tile at a time and pushed once the frame ends ([`Self::push_live_terrain`]).
    live_terrain: Option<(AssetId, sapphire_livelink::protocol::TerrainEdit)>,
    /// The tiles a game has taken whole in the stroke under way (M6 W14b): a stroke's first dab on a tile sends it
    /// whole, making the game's copy the editor's again whatever it missed.
    live_whole: BTreeSet<(AssetId, sapphire_zone::grid::CellCoord)>,
    /// A digest of each tile as last sent to the game playing (M6 W14b), taken as the runs were made: what a cancel,
    /// an undo or a redo is checked against. Cleared at Play and StopGame.
    live_sent: std::collections::BTreeMap<(AssetId, sapphire_zone::grid::CellCoord), u64>,
    /// The tiles sent whole again after a push of them didn't land (M6 W14c), each until the game takes a push of
    /// it: a push of them that doesn't land then sends nothing more. Cleared at Play and StopGame.
    live_healed: BTreeSet<(AssetId, sapphire_zone::grid::CellCoord)>,
    /// The text the latest diagnostics were made from.
    judged: Option<String>,
    issues: Vec<sapphire_moves::Issue>,
    /// The authored source and compiled set of one successful preview, replaced together.
    preview: Option<PreviewSnapshot>,
    /// The text no longer compiles, so the preview is of what last did.
    stale: bool,
    selected_move: usize,
    /// The moves as they last read, which what's selected is followed from.
    read: Option<MoveSetDocument>,
    selected_entry: Option<EntryRef>,
    /// Objects by document and path, across documents, in the order they were picked.
    selection: Vec<ObjectId>,
    /// What's wrong with the open documents and the last cook, as the problems pane lists it (M6 T6).
    problems: Vec<sapphire_document::Problem>,
    /// The field a problem's row last went to, which Properties marks.
    field: Option<ObjectId>,
    tick: u32,
    /// "Play from frame N": where playing starts, and what it comes back to.
    play_from: u32,
    playing: Option<Playing>,
    speed: f32,
    looping: bool,
    setup: Setup,
    run: Option<Run>,
    run_error: Option<String>,
    frame: usize,
    view: View,
    view_fit: ViewFit,
    overlays: Overlays,
    cache: FigureCache,
    drag: Option<Drag>,
    /// The label of the gesture the timeline's drag began, while it's held: an undo or a save ends a gesture, and
    /// the rest of a drag still held is one of its own.
    drag_label: Option<String>,
    show_all_tracks: bool,
    link: Link,
    address_text: String,
    notice: Option<Notice>,
    last_poll: f64,
    next_rescan: f64,
    /// The timer's look at the roots under way (M6 T12g).
    roots_look: roots::RootsLook,
    /// When the files open are next read whole, whatever their lengths and modified times say (M6 T12b).
    next_whole_look: f64,
    quit: Quit,
    /// A close the window couldn't ask about has been heard since the last pass.
    closed_unseen: bool,
    /// A document to close, with edits unsaved: the top bar asks first.
    closing: Option<AssetId>,
    /// The documents the author opened, oldest first (M6 T8b): where a close goes next, rather than to a layer
    /// or the colliders opened for one.
    by_hand: Vec<AssetId>,
    /// What's being typed in the inspector, which is on the screen and not yet in the text.
    typed: Option<Typed>,
    /// A document text field can still have focus after Undo consumes its draft. Redo is then the
    /// document's too. Search fields and other ordinary text edits keep their own history.
    document_field: Option<egui::Id>,
    /// The number that has the keyboard, and its document, whose typing is one gesture: unlike a name it lands
    /// in the text key by key, since only its widget holds what's typed, and a save has to find it there.
    typing_number: Option<(egui::Id, AssetId)>,
    viewport: ViewportPane,
    /// The command palette, while it's open (Cmd+P).
    palette: Option<palette::Palette>,
    /// How many notices in trouble have gone up: one going up while a command runs refuses it.
    troubles: u64,
    /// How deep in commands this is: only those at the top are recorded.
    depth: u32,
    /// A window's frame is under way ([`Self::ui`]): what its commands leave to write waits for its end.
    in_frame: bool,
    /// The ID an `AddEntryAs` running asks its entry to have.
    entry_id: Option<String>,
    /// The ID an `AddEntry` running drew for a zone's entry, which the recording keeps it by.
    drawn_id: Option<String>,
    /// The IDs a `Duplicate` running drew for its copies, which the recording keeps them by.
    drawn_ids: Vec<String>,
    /// The ID a `New` running drew for its document's sidecar, which the recording keeps it by (M6 T21).
    drawn_asset: Option<AssetId>,
    /// The documents `New` made this session, which undo past their first step deletes (M6 T21).
    made: Vec<made::Made>,
    /// Where each selected entry stood when the command running began, so a rename keeps it selected.
    standings: Vec<selection::Standing>,
    /// What was last worked out of the selection, and when (M6 T12).
    checked: selection::Checked,
    /// Where a session's commands go, if it's being recorded.
    recording: Option<dispatch::Recording>,
    /// What the timeline's drag last asked, so a frame that asks it again runs nothing.
    drag_asked: Option<Action>,
    /// Commands a pass asked for from inside the shell, run once it's drawn.
    asked: Vec<Command>,
    /// What's unsaved, kept on disk at the end of each frame that changed it, and what editors that stopped kept,
    /// if a journal is kept.
    journal: Option<Journal>,
    /// The journal's last write failed, and the notice has said so.
    journal_failing: bool,
    /// What the editor's own work takes, and what its passes and drag frames did (M6 T12).
    timings: crate::timing::Timings,
    /// What's being waited on to be timed: an open, a drag frame, a save's cook.
    waiting: measure::Waiting,
    /// The passes a script draws ([`Command::Idle`]), once one has.
    script_passes: Option<measure::ScriptPasses>,
}

/// What's being typed over.
#[derive(Clone, Debug)]
pub(crate) enum TypedAt {
    /// A value of an entry on the timeline, by the path [`edits::entry_values`] gives it.
    Entry { entry: EntryRef, path: String },
    /// A property of any document.
    Property { document: AssetId, path: PropertyPath, label: String },
    /// A field every selected object has, by its path under each.
    Shared { objects: Vec<ObjectId>, path: PropertyPath, label: String },
    /// A colour of any document, as its sRGB hex.
    Hex { document: AssetId, path: PropertyPath, label: String },
}

impl TypedAt {
    fn label(&self) -> &str {
        match self {
            Self::Entry { path, .. } => path,
            Self::Property { label, .. } | Self::Shared { label, .. } | Self::Hex { label, .. } => label,
        }
    }
}

/// A value being typed in an inspector. It goes into the text when its field lets go, or sooner if
/// anything needs the text whole, so half a name is no edit and a field's whole session is one step of
/// undo. Meanwhile it counts as an edit ([`Editor::is_dirty`]) and the text holds still under it: every
/// other edit, undo, redo and a save take it first, and a change on disk waits.
#[derive(Clone, Debug)]
pub(crate) struct Typed {
    at: TypedAt,
    field: egui::Id,
    text: String,
    /// Why the text wouldn't have it, the last time it tried. It stays in its field, since it's a person's
    /// work, and nothing else goes in until it's fixed or dropped.
    refused: Option<String>,
}

/// Where leaving stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Quit {
    #[default]
    No,
    /// Asked, with edits unsaved: the top bar asks back.
    Asking,
    Yes,
}

#[derive(Clone, Copy, Debug)]
enum ViewFit {
    Pending,
    Fitted(Vec2),
    Manual,
}

impl Editor {
    #[must_use]
    pub fn new(options: Options) -> Self {
        let mut editor = Self {
            documents: DocumentSet::new(Vec::new()),
            moves: None,
            current: None,
            pressed_pane: None,
            shell: Shell::new(),
            layout: None,
            browser: browser::Browser::default(),
            thumbnails: Thumbnails::default(),
            input_moving: false,
            properties: properties::PropertiesPanel::default(),
            cvar_panel: cvars::CvarPanel::default(),
            zone: zone::ZonePanel::default(),
            sequencer: sequencer::SequencerPanel::default(),
            screen: screen::ScreenPanel::default(),
            look: look::LookPanel::default(),
            materials: materials::MaterialsPanel::default(),
            effects: effects::EffectsPanel::default(),
            weather: weather::WeatherPanel::default(),
            water: water::WaterPanel::default(),
            foliage: foliage::FoliagePanel::default(),
            brush: brush::BrushPanel::default(),
            audio: audio::AudioPanel::default(),
            graph: graph::GraphPanel::default(),
            now: 0.0,
            content: options.content,
            cook: CookState::default(),
            pipeline: options.pipeline,
            cooker: None,
            no_cooker: None,
            cook_interrupted: false,
            refused: None,
            game_binary: options.game,
            launcher: None,
            game: None,
            waiting_game: None,
            cooked_since_play: false,
            saving_game: None,
            game_died: None,
            link_before_game: None,
            game_held: Vec::new(),
            game_pushes: Vec::new(),
            live_zone: None,
            live_zone_problem: None,
            live_terrain: None,
            live_whole: BTreeSet::new(),
            live_sent: std::collections::BTreeMap::new(),
            live_healed: BTreeSet::new(),
            judged: None,
            issues: Vec::new(),
            preview: None,
            stale: false,
            selected_move: 0,
            read: None,
            selected_entry: None,
            selection: Vec::new(),
            problems: Vec::new(),
            field: None,
            tick: 0,
            play_from: 0,
            playing: None,
            speed: 1.0,
            looping: false,
            setup: Setup::default(),
            run: None,
            run_error: None,
            frame: 0,
            view: View::default(),
            view_fit: ViewFit::Pending,
            overlays: Overlays::default(),
            cache: FigureCache::default(),
            drag: None,
            drag_label: None,
            show_all_tracks: false,
            link: Link::new(options.link),
            address_text: options.link.map(|address| address.to_string()).unwrap_or_default(),
            notice: None,
            last_poll: 0.0,
            next_rescan: RESCAN_SECONDS,
            roots_look: roots::RootsLook::default(),
            next_whole_look: RESCAN_SECONDS,
            quit: Quit::No,
            closed_unseen: false,
            closing: None,
            by_hand: Vec::new(),
            typed: None,
            document_field: None,
            typing_number: None,
            viewport: ViewportPane::default(),
            palette: None,
            troubles: 0,
            depth: 0,
            in_frame: false,
            entry_id: None,
            drawn_id: None,
            drawn_ids: Vec::new(),
            drawn_asset: None,
            made: Vec::new(),
            standings: Vec::new(),
            checked: selection::Checked::default(),
            recording: None,
            drag_asked: None,
            asked: Vec::new(),
            journal: None,
            journal_failing: false,
            timings: crate::timing::Timings::default(),
            waiting: measure::Waiting::default(),
            script_passes: None,
        };
        if let Some(path) = options.file {
            editor.open(&path);
        }
        // With no file named, or none there, the browser is the way to one, so it looks around where it started.
        if editor.current.is_none()
            && let Ok(dir) = std::env::current_dir()
        {
            editor.add_roots_around(&dir, false);
        }
        if let Err(error) = editor.documents.rescan() {
            tracing::warn!(%error, "couldn't look at what's under the roots");
        }
        editor.check_interrupted_cook();
        editor
    }

    /// Takes the cook a look for the first `found`, if it did: a save before it had none to remake, and said so.
    fn take_cook(&mut self, found: Option<PathBuf>) {
        if found.is_some() {
            self.no_cooker = None;
        }
        self.content = found;
        self.check_interrupted_cook();
    }

    fn check_interrupted_cook(&mut self) {
        self.cook_interrupted =
            self.content.as_deref().is_some_and(|dir| crate::cook::interrupted_marker(dir).exists());
    }

    /// Keeps the layout in a file from now on, starting from what's there. One that doesn't read is left there
    /// until the layout changes, and the notice says so.
    pub fn keep_layout_at(&mut self, path: PathBuf) {
        match fs::read_to_string(&path) {
            Ok(saved) => {
                if let Err(error) = self.shell.restore_layout(&saved) {
                    self.notice = Some(Notice {
                        text: format!("{}: {error}: starting from the usual layout", path.display()),
                        trouble: true,
                    });
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                self.notice = Some(Notice { text: format!("{}: {error}", path.display()), trouble: true });
            }
        }
        self.layout = Some((path, None));
    }

    /// Writes the layout if it's changed, whole. It's a convenience, so trouble with it is only logged.
    fn persist_layout(&mut self) {
        let Some((path, Some(saved))) = &mut self.layout else { return };
        if *saved == self.shell.tree {
            return;
        }
        let text = match self.shell.save_layout() {
            Ok(text) => text,
            Err(error) => {
                tracing::warn!(%error, "the layout wasn't kept");
                return;
            }
        };
        if let Err(error) = Temporary::beside(path, &text).and_then(|temporary| temporary.replace(path)) {
            tracing::warn!(%error, path = %path.display(), "the layout wasn't kept");
        } else {
            saved.clone_from(&self.shell.tree);
        }
    }

    /// The shell, for a test to arrange.
    pub fn shell_mut(&mut self) -> &mut Shell {
        &mut self.shell
    }

    #[must_use]
    pub const fn shell(&self) -> &Shell {
        &self.shell
    }

    /// Adds the roots a document at `place` needs: the repository it's in, if it's in one, and, for a file,
    /// its own folder, so a document anywhere has its neighbours looked at. The set says what overlaps.
    fn add_roots_around(&mut self, place: &Path, is_file: bool) {
        let mut roots = self.documents.roots().to_vec();
        let add = |roots: &mut Vec<PathBuf>, root: PathBuf| {
            if !roots.contains(&root) {
                roots.push(root);
            }
        };
        if let Some(root) = repository_around(place) {
            for folder in REPOSITORY_ROOTS {
                add(&mut roots, root.join(folder));
            }
        }
        if is_file && let Some(folder) = place.parent() {
            add(&mut roots, folder.to_owned());
        }
        self.documents.set_roots(roots);
    }

    /// Opens a document, or goes to it if it's open already. On failure what's open stays open, and the notice
    /// says why. What's being typed goes in first, or nothing opens until it's fixed or dropped.
    pub fn open(&mut self, path: &Path) {
        if !self.take_typed() {
            self.say(Notice {
                text: "nothing opens until what's being typed is fixed or dropped".to_owned(),
                trouble: true,
            });
            return;
        }
        let path = &as_listed(path);
        // Refused, never guessed: opened as another kind it wouldn't read, and its first open would write that
        // kind's sidecar beside it, which a cook then reads.
        let Some(kind) = Kind::of(path) else {
            let why = Kind::why_none(path, || fs::read_to_string(path).map_err(|error| error.to_string()));
            self.say(Notice { text: why, trouble: true });
            return;
        };
        self.opening();
        self.add_roots_around(path, true);
        match kind.open(&mut self.documents, path) {
            Ok(id) => {
                self.notice = None;
                self.opened(id, path, kind);
            }
            Err(error) => self.say(Notice { text: error.to_string(), trouble: true }),
        }
    }

    /// Goes to a document just opened or taken back, and shows it in its panes.
    fn opened(&mut self, id: AssetId, path: &Path, kind: Kind) {
        self.by_hand.retain(|document| *document != id);
        self.by_hand.push(id);
        self.go_to(id);
        // It may be open from before, with a file that's moved on.
        let noticed = self.documents.refresh();
        self.say_noticed(noticed);
        if kind == Kind::Moves {
            self.show_on_timeline(id, path);
        }
        if matches!(
            kind,
            Kind::Zone
                | Kind::Timeline
                | Kind::Ui
                | Kind::Day
                | Kind::LightRigs
                | Kind::Effects
                | Kind::Ramp
                | Kind::Material
                | Kind::WaterMaterial
                | Kind::Weather
                | Kind::Foliage
        ) && self.content.is_none()
        {
            self.take_cook(find_cook(path));
        }
        // Establish the initial pack stamp before previews cache their first frame.
        if self.content.is_some() && self.cook.tried.is_none() {
            self.load_cook();
        }
        match kind {
            Kind::Zone => {
                // Its layers with it (M6 T8b), so its objects are all there to edit: each that wouldn't open before
                // is tried again.
                self.zone.forget_unopened(id);
                self.open_named_layers(id);
                self.shell.open(Pane::Zone);
            }
            Kind::Timeline => self.shell.open(Pane::Sequencer),
            Kind::Ui => self.shell.open(Pane::Screen),
            Kind::Day | Kind::LightRigs => self.shell.open(Pane::Look),
            // Edited in Properties, and shown on the playable kind that wears it as the last cook has it (M6 T15b).
            Kind::Ramp => {
                self.shell.open(Pane::Look);
                self.shell.open(Pane::Properties);
            }
            Kind::Material => self.shell.open(Pane::Properties),
            // Its waves in the water pane, every field in Properties (M6 H7).
            Kind::WaterMaterial => {
                self.shell.open(Pane::Water);
                self.shell.open(Pane::Properties);
            }
            Kind::Graph => self.show_graph(id, path),
            Kind::Effects => self.shell.open(Pane::Effects),
            Kind::Weather => self.shell.open(Pane::Weather),
            Kind::Foliage => self.shell.open(Pane::Foliage),
            _ => {}
        }
        self.refresh_problems();
    }

    /// Keeps a journal under `root` from now on (`target/editor_journal/` in a repository, [`journal_path`]), and
    /// offers what editors that stopped there without saving kept. Trouble with it is a notice, and no journal.
    pub fn keep_journal_at(&mut self, root: &Path) {
        match Journal::open(root) {
            Ok(journal) => {
                if let Some(why) = journal.unreadable().first() {
                    self.notice = Some(Notice {
                        text: format!("the journal holds what doesn't read, left where it is: {why}"),
                        trouble: true,
                    });
                }
                self.journal = Some(journal);
                self.journal_step();
            }
            Err(error) => {
                self.notice = Some(Notice {
                    text: format!("{}: {error}: no journal is kept", root.display()),
                    trouble: true,
                });
            }
        }
    }

    /// The journal, if one's kept.
    #[must_use]
    pub const fn journal(&self) -> Option<&Journal> {
        self.journal.as_ref()
    }

    /// Ends the journal's session, as a quit does with nothing unsaved or with what's unsaved let go: what it
    /// kept goes. An editor that stops any other way leaves it for the next to offer.
    pub fn close_journal(&mut self) {
        self.finish_journal(|journal, _| journal.close());
    }

    pub(crate) fn finish_journal(&mut self, close: fn(Journal, &DocumentSet) -> std::io::Result<()>) {
        let Some(journal) = self.journal.take() else { return };
        let [(_, writes), (_, changes), (_, bytes)] = journal.stats().counters();
        tracing::info!(
            editor.journal_writes = writes,
            editor.journal_changes = changes,
            editor.journal_bytes = bytes,
            "the journal's session closed"
        );
        if let Err(error) = close(journal, &self.documents) {
            tracing::warn!(%error, "the journal's session wasn't taken away");
        }
    }

    /// Writes what's changed of each unsaved document to the journal, and warns and says once when that starts
    /// failing, and once when it's written again. While it fails, a frame's end passes it over and the poll tries
    /// again, once a second at most.
    fn journal_step(&mut self) {
        let Some(journal) = &mut self.journal else { return };
        let failed = journal.write(&self.documents);
        match failed.first() {
            Some((id, error)) => {
                if !std::mem::replace(&mut self.journal_failing, true) {
                    tracing::warn!(%id, %error, "the journal wasn't written, and is tried again once a second");
                    // Not trouble: the command that just ran did what it was asked.
                    self.notice = Some(Notice {
                        text: format!(
                            "the journal can't be written ({error}): a crash would lose what's unsaved"
                        ),
                        trouble: false,
                    });
                }
            }
            None => {
                if std::mem::take(&mut self.journal_failing) {
                    tracing::info!("the journal is written again");
                    self.notice =
                        Some(Notice { text: "the journal is written again".to_owned(), trouble: false });
                }
            }
        }
    }

    /// Whether the journal's last write failed: the poll tries it again, not each frame.
    #[must_use]
    pub fn journal_failing(&self) -> bool {
        self.journal_failing
    }

    /// Takes back just this copy. Its entry goes once this session's journal holds the text.
    fn recover(&mut self, key: &str) {
        let Some(offer) = self.journal.as_ref().and_then(|journal| journal.by_key(key)).cloned() else {
            self.refuse(format!("the journal no longer offers {key}"));
            return;
        };
        if let Err(error) = offer.check_file() {
            self.refuse(error.to_string());
            return;
        }
        if !self.take_typed() {
            self.refuse("nothing's taken back until what's being typed is fixed or dropped");
            return;
        }
        let entry = &offer.entry;
        // A binary document's entry (M6 G7: a foliage tile) is its bytes, beside it, taken back by its kind.
        let binary = sapphire_document::BinaryKind::of(&entry.path);
        // A graph's layout has no kind: it opens beside its graph, and is taken back as a layout, then as any
        // document is, its entry going once this session's journal holds it.
        let layout = sapphire_document::graph_layout::is_layout(&entry.path);
        let kind = if layout || binary.is_some() {
            None
        } else {
            // By the entry's own text, not the file's: the file may have moved, or gone, since.
            let Some(kind) = Kind::of_text(&entry.path, || Some(entry.text.clone())) else {
                let why = Kind::why_none(&entry.path, || Ok(entry.text.clone()));
                self.refuse(format!("{why}; the journal's entry is left where it is"));
                return;
            };
            Some(kind)
        };
        self.add_roots_around(&entry.path, true);
        let recovered = match (kind, binary) {
            (Some(kind), _) => kind.recover(&mut self.documents, entry).map_err(|error| error.to_string()),
            (None, Some(binary)) => offer.bytes().and_then(|bytes| {
                self.documents.recover_binary(entry, bytes, binary).map_err(|error| error.to_string())
            }),
            (None, None) => {
                use sapphire_document::graph_layout::{GraphLayout, schema};
                let registry = std::sync::Arc::new(sapphire_document::registry_of::<GraphLayout>());
                self.documents.recover(entry, schema(), registry).map_err(|error| error.to_string())
            }
        };
        let noticed = match recovered {
            Ok(noticed) => noticed,
            Err(error) => {
                self.refuse(error);
                return;
            }
        };
        self.journal.as_mut().expect("the journal that offered it").took(&offer);
        self.journal_step();
        let now = self.documents.path(entry.id).map_or_else(|| entry.path.clone(), Path::to_owned);
        self.notice = Some(Notice {
            text: format!("took back what wasn't saved of {}", now.display()),
            trouble: false,
        });
        match kind {
            Some(kind) => self.opened(entry.id, &now, kind),
            // A tile has no pane: its foliage or terrain document does, if one open names it (M6 G7, W14).
            None if binary.is_some() => self.go_to(self.tile_owner(entry.id).unwrap_or(entry.id)),
            None => self.go_to(entry.id),
        }
        self.say_noticed(noticed);
    }

    /// Lets go of just the selected copy.
    fn drop_recovered(&mut self, key: &str) {
        let Some(journal) = &mut self.journal else {
            self.refuse("no journal is kept");
            return;
        };
        let Some(offer) = journal.by_key(key) else {
            self.refuse(format!("the journal no longer offers {key}"));
            return;
        };
        let path = offer.entry.path.clone();
        match journal.forget_offer(key) {
            Ok(_) => {
                self.notice = Some(Notice {
                    text: format!("let go of what wasn't saved of {}", path.display()),
                    trouble: false,
                });
            }
            Err(error) => self.refuse(format!("{}: {error}", path.display())),
        }
    }

    /// Makes `id` the current document.
    fn go_to(&mut self, id: AssetId) {
        if self.current != Some(id) {
            // Playback belongs to the timeline we leave, even if no pass draws between commands.
            self.pause_timeline();
            // Include a plan added while the previous zone was current.
            self.follow_weather_zone();
            self.current = Some(id);
            self.follow_weather_zone();
            // A press on the moves' panes is forgotten once another document is gone to, by the palette as by a click.
            if self.moves != Some(id) && self.pressed_pane.is_some_and(Pane::shows_the_moves) {
                self.pressed_pane = None;
            }
            // What a device last said was about another file.
            self.link.clear_push();
        }
    }

    /// Puts a document of moves on the timeline.
    fn show_on_timeline(&mut self, id: AssetId, path: &Path) {
        if self.moves == Some(id) {
            self.refresh();
            return;
        }
        self.moves = Some(id);
        if self.content.is_none() {
            self.take_cook(find_cook(path));
        }
        self.reset_timeline();
        self.load_cook();
        self.refresh();
    }

    fn reset_timeline(&mut self) {
        self.view_fit = ViewFit::Pending;
        self.selected_move = 0;
        self.read = None;
        self.selected_entry = None;
        self.tick = 0;
        self.play_from = 0;
        self.playing = None;
        self.judged = None;
        self.issues.clear();
        self.preview = None;
        self.stale = false;
        self.run = None;
        self.run_error = None;
    }

    /// Stops holding the current document, asking first if that would lose edits.
    pub fn request_close(&mut self) {
        if !self.take_typed() {
            return;
        }
        self.documents.end_gesture();
        let Some(id) = self.current else { return };
        // What closing closes, and each of those documents' tiles (M6 G7), asked about if any has edits; so are a
        // foliage document's terrain's, which its grass is stroked into and which stay open (M6 G8).
        let closes = self.closes_with(id);
        let tiles: Vec<AssetId> = closes.iter().flat_map(|document| self.owned_tiles(*document)).collect();
        if closes
            .iter()
            .chain(&tiles)
            .chain(&self.strokes_beside(id))
            .any(|document| self.documents.is_dirty(*document) || self.documents.bridges_moves(*document))
            || !matches!(self.close_rollback(id), Ok(None))
        {
            self.closing = Some(id);
        } else {
            self.close(id);
        }
    }

    /// What closing `id` closes: `id`, and a zone's open layers with it (M6 T8b), since they're edited from its
    /// pane, and the documents their steps joined, each but one another open zone holds too, which is that zone's
    /// still. A layer alone closes alone.
    pub(super) fn closes_with(&self, id: AssetId) -> Vec<AssetId> {
        let is_zone =
            |document: AssetId| self.documents.get::<sapphire_zone::ZoneDocument>(document).is_some();
        if !is_zone(id) {
            return vec![id];
        }
        // What another open zone holds: its open layers, its colliders and what its documents' steps joined.
        let others: Vec<AssetId> = (self.documents.ids())
            .filter(|other| *other != id && is_zone(*other))
            .flat_map(|other| {
                let family = self.family_of(other);
                let joined =
                    family.iter().flat_map(|member| self.documents.joined(*member)).collect::<Vec<_>>();
                let colliders = (self.documents.get::<sapphire_zone::ZoneDocument>(other))
                    .and_then(|zone| zone.value()?.colliders);
                family.into_iter().chain(joined).chain(colliders)
            })
            .collect();
        // A terrain or foliage document the author opened stays open, edits and all, as a joined one does (M6
        // T13b): it's in the family for the brush's strokes, not its pane.
        let kept = self.painted_by_hand(id);
        let mut closes: Vec<AssetId> = self
            .family_of(id)
            .into_iter()
            .filter(|member| *member == id || (!others.contains(member) && !kept.contains(member)))
            .collect();
        // What their steps joined goes with them if it's the zone's colliders (a drag moved them), or Close
        // without saving keeps a collider moved for a zone that didn't move, or if the author didn't open it (a
        // step opened it). One the author opened stays open, edits and all ([`Self::stays_with`]).
        let colliders =
            (self.documents.get::<sapphire_zone::ZoneDocument>(id)).and_then(|zone| zone.value()?.colliders);
        let joined: Vec<AssetId> = closes.iter().flat_map(|member| self.documents.joined(*member)).collect();
        for document in joined {
            let goes = Some(document) == colliders || !self.by_hand.contains(&document);
            if goes && !closes.contains(&document) && !others.contains(&document) {
                closes.push(document);
            }
        }
        closes
    }

    /// The documents with unsaved edits that stay open though closing `id` closes what they go with: for a zone,
    /// those a step joined to what it closes, since the author opened them (M6 T8b), so an encounter a step edited
    /// with the zone keeps its edits, the step's among them; for a foliage document, its tiles another open foliage
    /// document names too (M6 G7's leftovers), which close with that one, and the tiles of the terrain beside it,
    /// which its grass is stroked into (M6 G8).
    pub(super) fn stays_with(&self, id: AssetId) -> Vec<AssetId> {
        let closes = self.closes_with(id);
        let mut stays: Vec<AssetId> = if self.documents.get::<sapphire_zone::ZoneDocument>(id).is_some() {
            let painted = self.painted_by_hand(id);
            let painted_tiles: Vec<AssetId> =
                painted.iter().flat_map(|document| self.owned_tiles(*document)).collect();
            (closes.iter())
                .flat_map(|member| self.documents.joined(*member))
                .chain(painted)
                .chain(painted_tiles)
                .filter(|document| !closes.contains(document) && self.documents.is_dirty(*document))
                .collect()
        } else {
            // A stroke's step joins a foliage document's tiles, which go or stay by who names them, below; a stroke
            // of its grass is its terrain's.
            self.strokes_beside(id)
        };
        let elsewhere: BTreeSet<AssetId> = (self.documents.ids())
            .filter(|other| !closes.contains(other))
            .flat_map(|other| self.owned_tiles(other))
            .collect();
        let tiles = closes.iter().flat_map(|document| self.owned_tiles(*document));
        stays.extend(tiles.filter(|tile| elsewhere.contains(tile) && self.documents.is_dirty(*tile)));
        stays.sort_unstable();
        stays.dedup();
        stays
    }

    /// Whether the title says unsaved (its `*`): what's being typed, or edits in anything Save writes, the current
    /// document, a zone's open layers and what their steps moved (M6 T8b), and a foliage document's tiles (M6 G7).
    /// So the title and Save agree: a stroke into tiles the document already names is a step of the tiles alone.
    #[must_use]
    pub fn unsaved(&self) -> bool {
        self.typed.is_some()
            || self.current.is_some_and(|id| {
                self.documents.is_dirty(id)
                    || (self.documents.ids().any(|other| self.documents.is_dirty(other))
                        && self.saves_with(id).len() > 1)
            })
    }

    /// What the close the top bar asks about says besides that there are edits unsaved: each document that stays
    /// open with its edits (`stays_with`) by its file's name, a document a step joined to the zone's (M6 T8b)
    /// or a tile another open foliage document (M6 G7's leftovers) or the terrain beside it (M6 G8) names.
    #[must_use]
    pub fn closing_note(&self) -> Option<String> {
        let closing = self.closing?;
        match self.close_rollback(closing) {
            Ok(Some((_, redo, label))) => {
                let action = if redo { "redo" } else { "undo" };
                return Some(format!(
                    "Close without saving will {action} `{label}` in all its files. Save and close saves them together."
                ));
            }
            Err(why) => return Some(why),
            Ok(None) => {}
        }
        let stays = self.stays_with(closing);
        let names: Vec<String> = (stays.iter())
            .filter_map(|document| self.documents.path(*document)?.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        if names.is_empty() {
            return None;
        }
        let names = names.join(", ");
        Some(if self.documents.get::<sapphire_zone::ZoneDocument>(closing).is_some() {
            format!(
                "{names} stays open with its unsaved edits, the steps it shares with this zone's among them: Save \
                 and close saves them with the zone, and Close without saving keeps them."
            )
        } else {
            // A terrain's tile says no more than that it's edited: a stroke of grass and a raised bank are one to it.
            let why = if self.strokes_beside(closing).iter().any(|tile| stays.contains(tile)) {
                "terrain edits, strokes of grass or others, since the zone's terrain names it"
            } else {
                "strokes, since another open foliage document names it too"
            };
            format!(
                "{names} stays open with its unsaved {why}: Save and close saves them with this document, \
                 and Close without saving keeps them."
            )
        })
    }

    /// A bound edit crossing the close boundary must go back whole. Only offer an automatic rollback
    /// when it is the next step in every participant and lies between each one and its save point.
    fn close_rollback(&self, id: AssetId) -> Result<Option<(AssetId, bool, &str)>, String> {
        let mut closes = self.closes_with(id);
        // A script can join a zone move and a stroke. Include exactly the tiles close_one would close,
        // so that a tile without a provable save point also keeps the whole edit open for Save or Undo.
        let elsewhere: BTreeSet<_> = self
            .documents
            .ids()
            .filter(|owner| !closes.contains(owner))
            .flat_map(|owner| self.owned_tiles(owner))
            .collect();
        let tiles: Vec<_> = closes
            .iter()
            .flat_map(|owner| self.owned_tiles(*owner))
            .filter(|tile| !elsewhere.contains(tile))
            .collect();
        closes.extend(tiles);
        let mut rollback = None;
        for step in self.documents.set_steps().iter().rev().filter(|step| step.bound) {
            if step.discards_incomplete_move(&closes)
                || !step.parts.iter().any(|(member, _)| closes.contains(member))
            {
                continue;
            }
            let pending = |&(member, part): &(AssetId, sapphire_document::StepId)| {
                self.documents.any(member)?.crosses_save(part)
            };
            if !step.parts.iter().any(|&(member, part)| {
                self.documents.file(member).is_some_and(|file| {
                    file.is_dirty()
                        && self.documents.active_part(step, member, part)
                        && pending(&(member, part)) != Some(false)
                })
            }) {
                continue;
            }
            let label = step.label.as_str();
            if !step.parts.iter().all(|part| pending(part) == Some(true)) {
                return Err(format!("Cannot discard part of `{label}`. Save the group before closing."));
            }
            if step.parts.iter().all(|(member, _)| closes.contains(member)) {
                continue;
            }
            let (first, part) = step.parts[0];
            let redo = self.documents.file(first).is_some_and(|file| file.holds(part, true));
            for &(member, part) in &step.parts {
                let Some(file) = self.documents.file(member) else {
                    return Err(format!("A file of `{label}` is missing. Keep editing."));
                };
                let (next, edit) = if redo {
                    (file.redo_id(), file.redo_label())
                } else {
                    (file.undo_id(), file.undo_label())
                };
                if next != Some(part) {
                    let path = self.documents.path(member).expect("an open file").display();
                    let edit = edit.unwrap_or("another edit");
                    return Err(format!(
                        "Cannot discard `{label}`: resolve `{edit}` in {path} first or save the group."
                    ));
                }
            }
            if rollback.is_some() {
                return Err("Several linked edits would split. Undo them first or save the group.".to_owned());
            }
            rollback = Some((first, redo, label));
        }
        Ok(rollback)
    }

    fn discard_and_close(&mut self, id: AssetId) {
        if !self.take_typed() {
            self.refuse("fix or drop the typed value before closing");
            return;
        }
        self.documents.end_gesture();
        match self.close_rollback(id) {
            Err(why) => return self.refuse(why),
            Ok(Some((first, redo, _))) => {
                let result = if redo { self.documents.redo(first) } else { self.documents.undo(first) };
                if let Err(error) = result {
                    return self.refuse(error.to_string());
                }
                self.after_history();
            }
            Ok(None) => {}
        }
        self.close(id);
    }

    fn close(&mut self, id: AssetId) {
        let layers: Vec<AssetId> =
            self.closes_with(id).into_iter().filter(|document| *document != id).collect();
        for layer in layers {
            self.close_one(layer);
        }
        self.close_one(id);
    }

    fn close_one(&mut self, id: AssetId) {
        self.closing = None;
        // A foliage or terrain document's tiles have no pane of their own: they go with it, unless another open
        // names them.
        let tiles = self.owned_tiles(id);
        self.documents.close(id);
        for tile in tiles {
            if self.tile_owner(tile).is_none() {
                self.documents.close(tile);
            }
        }
        self.selection.retain(|object| object.document != id);
        self.forget_effects(id);
        self.screen.forget(id);
        self.materials.forget(id);
        self.forget_made(id);
        if self.moves == Some(id) {
            self.moves = None;
            self.reset_timeline();
            self.cook.casting = None;
            self.cook.set = None;
        }
        self.by_hand.retain(|document| *document != id);
        if self.current == Some(id) {
            self.pause_timeline();
            // The document opened last of those still open that the author opened, rather than a layer or the
            // colliders opened for them (M6 T8b).
            let by_hand = self.by_hand.last().copied();
            self.current = self.moves.or(by_hand).or_else(|| self.documents.ids().next());
            self.link.clear_push();
        }
        self.follow_weather_zone();
    }

    /// Says what a look at the files found, of anything that isn't shown already.
    fn say_noticed(&mut self, noticed: Vec<Noticed>) {
        for noticed in noticed {
            let name_of = |id: AssetId, documents: &DocumentSet| {
                documents
                    .path(id)
                    .and_then(Path::file_name)
                    .map_or_else(|| id.to_string(), |name| name.to_string_lossy().into_owned())
            };
            let (text, trouble) = match &noticed {
                Noticed::Taken { .. } => continue,
                // The top bar shows the current document's.
                Noticed::Conflict { id } if self.current == Some(*id) => continue,
                Noticed::Conflict { id } => (
                    format!("{} changed on disk, and you have edits there", name_of(*id, &self.documents)),
                    true,
                ),
                Noticed::Moved { from, to, .. } => {
                    (format!("{} is at {} now", from.display(), to.display()), false)
                }
                Noticed::Gone { id } => (
                    format!("{} is gone from disk: a save writes it again", name_of(*id, &self.documents)),
                    true,
                ),
                Noticed::Duplicated { first, second, .. } => (
                    format!(
                        "{} and {} hold the same ID: delete the sidecar of the copy",
                        first.display(),
                        second.display()
                    ),
                    true,
                ),
            };
            self.notice = Some(Notice { text, trouble });
        }
    }

    fn load_cook(&mut self) {
        let generation = self.cook.generation + 1;
        self.cook = CookState { generation, ..CookState::default() };
        // A save's cook lands here too: a view turned or zoomed by hand stays where it was put.
        if !matches!(self.view_fit, ViewFit::Manual) {
            self.view_fit = ViewFit::Pending;
        }
        let Some(dir) = self.content.clone() else {
            self.cook.why_none = Some("no cook found: `cargo xtask content` makes one".to_owned());
            return;
        };
        self.cook.tried = Some(cooked::pack_stamp(&dir));
        match Cook::open(&dir) {
            Ok(cook) => {
                if let Some(path) = self.moves.and_then(|id| self.documents.path(id)) {
                    match cook.move_set_of(path) {
                        Ok(set) => self.cook.set = set,
                        Err(why) => self.cook.why_none = Some(why),
                    }
                    match Figures::for_document(path, &cook) {
                        Ok(figures) => self.cook.figures = figures,
                        Err(why) => self.cook.why_none = Some(why),
                    }
                }
                self.cook.cook = Some(cook);
            }
            Err(why) => self.cook.why_none = Some(format!("{why}: `cargo xtask content` makes one")),
        }
        self.judged = None;
    }

    /// The document the top bar acts on.
    #[must_use]
    pub fn current(&self) -> Option<Current<'_>> {
        let id = self.current?;
        Some(Current {
            id,
            document: self.documents.any(id)?,
            path: self.documents.path(id)?,
            conflict: self.documents.conflict(id),
        })
    }

    /// Every document open.
    #[must_use]
    pub const fn documents(&self) -> &DocumentSet {
        &self.documents
    }

    /// Every document open, for what a test does as a person would by hand.
    pub fn documents_mut(&mut self) -> &mut DocumentSet {
        &mut self.documents
    }

    /// Whether there's anything here the files don't have: edits in any document, or a value still being typed.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.typed.is_some()
            || self.documents.ids().any(|id| self.documents.is_dirty(id) || self.documents.bridges_moves(id))
    }

    /// A tier the look-dev stage couldn't build, `asked`, and the one that draws on, `active`: every picker still on
    /// `asked`, the look pane's and the effects pane's, goes back, and the pane says why. Not the pane current now:
    /// the refusal comes a frame after the draw that asked, and a click between them can change what's current, or
    /// pick another tier, which stays picked. Both go back because the device has just refused that tier, whichever
    /// pane asked; the refusal doesn't say which.
    fn tier_refused(&mut self, asked: TierId, active: TierId) {
        for picked in [&mut self.effects.view.tier, &mut self.look.view.tier, &mut self.weather.view.tier] {
            if *picked == asked {
                *picked = active;
            }
        }
    }

    /// What a viewport's engine half takes from a pass that's just run, before egui paints it.
    pub fn viewport_frame(&mut self) -> ViewportFrame<'_> {
        self.follow_zone();
        // The foliage pane's cell, made again if its document, cell or cook moved (M6 G2c).
        let preview = self.foliage_preview();
        let previewed = preview.is_some_and(|preview| preview.is_ok());
        let foliage_why = preview.and_then(Result::err).map(str::to_owned);
        if let Some((asked, active)) = self.viewport.take_look_refused() {
            self.tier_refused(asked, active);
        }
        // The rivers' marks the water pane has on (M6 H7).
        let rivers = self.current_zone().and_then(|zone| self.rivers_shown(zone));
        let look = self.look_shown().or_else(|| self.effects_shown()).or_else(|| self.weather_shown());
        let moves = self.moves.and_then(|id| self.documents.path(id)).and_then(Path::file_name);
        let current = self.current;
        let camera = self.viewport.camera();
        let mut zone =
            zone::zone_shown(&self.documents, &self.zone, current, &self.selection, camera).map(|shown| {
                crate::viewport::ZoneShown {
                    brush: self.brush.disc().cloned(),
                    stroking: self.brush.stroking(),
                    ..shown
                }
            });
        if let Some(zone) = &mut zone {
            zone.overlay.rivers = rivers;
        }
        let timeline = sequencer::timeline_shown(&self.documents, &mut self.sequencer, current);
        self.screen.follow(&self.documents, current);
        let screen = screen::screen_shown(&self.documents, &self.screen, current);
        let foliage =
            (self.foliage.preview.as_ref()).filter(|_| previewed).and_then(|(_, made)| made.as_ref().ok());
        ViewportFrame {
            open: self.shell.is_open(Pane::Viewport),
            content: self.content.as_deref(),
            cooked: self.preview_generation(),
            moves: moves
                .and_then(|name| name.to_str())
                .zip(self.preview.as_ref().map(|preview| &preview.set)),
            zone,
            foliage,
            foliage_why,
            field_view: self.foliage.view,
            timeline,
            screen,
            look,
            now: self.now,
            pane: &mut self.viewport,
        }
    }

    /// Queues a run from the documents as they stand now, including what's being typed. A successful command
    /// has prepared a snapshot. Starting it requires a viewport draw, which a headless script may never do.
    pub fn play_in_viewport(&mut self, script: Option<String>) {
        match self.play_request(script) {
            Ok(request) => self.viewport.ask(request),
            Err(why) => {
                self.viewport.refuse(why.clone());
                self.refuse(why);
            }
        }
    }

    fn play_request(&mut self, script: Option<String>) -> Result<PlayRequest, String> {
        if !self.take_typed() {
            return Err("What's being typed doesn't fit, so it can't be played".to_owned());
        }
        let snapshot = crate::play::fight_documents(self.content.as_deref())
            .and_then(|fight| Snapshot::take(&self.documents, self.cook.cook.as_ref(), fight))
            .map_err(|why| format!("Can't play {why}"))?;
        Ok(PlayRequest { snapshot, script })
    }

    /// What the browser's thumbnails take from a pass that's just run (M6 T10): drawn only while the viewport
    /// shows no change and nothing's dragged.
    pub fn thumbnail_frame(&mut self) -> ThumbnailFrame<'_> {
        let idle =
            !self.viewport.is_settling() && !self.documents.in_gesture() && self.browser.carried.is_none();
        let per_frame = if self.input_moving { 1 } else { crate::thumbs::PER_FRAME };
        let open = self.shell.is_open(Pane::Browser);
        ThumbnailFrame {
            thumbnails: &mut self.thumbnails,
            content: self.content.as_deref(),
            idle,
            per_frame,
            open,
        }
    }

    /// Draws every thumbnail again on the next device: the last one went, and its textures with it.
    pub fn forget_thumbnails(&mut self) {
        self.thumbnails.forget_gpu();
    }

    /// The browser's thumbnails, as rows have asked for them.
    #[must_use]
    pub fn thumbnails(&self) -> &Thumbnails {
        &self.thumbnails
    }

    /// Asks for `id`'s thumbnail as its row would, following the cook first: what a test does with no browser
    /// showing.
    pub fn ask_thumbnail(&mut self, id: AssetId, ctx: &egui::Context) -> Option<egui::TextureId> {
        self.thumbnails.follow(self.content.as_deref(), self.cooks_landed(), &self.documents);
        self.thumbnails.of(id, ctx)
    }

    /// The viewport's pane, which holds nothing of the GPU's but a texture's name.
    pub fn viewport(&mut self) -> &mut ViewportPane {
        &mut self.viewport
    }

    /// The document on the timeline.
    #[must_use]
    pub fn moves_document(&self) -> Option<&MovesDocument> {
        self.documents.get(self.moves?)
    }

    /// The document on the timeline, for edits a test makes as a person would by hand.
    pub fn moves_document_mut(&mut self) -> Option<&mut MovesDocument> {
        self.documents.get_mut(self.moves?)
    }

    #[must_use]
    pub fn tick(&self) -> u32 {
        self.tick
    }

    /// The frame the preview shows.
    #[must_use]
    pub fn frame(&self) -> Option<&Frame> {
        self.run.as_ref()?.frames.get(self.frame)
    }

    /// The simulation's run of the selected move, which the preview shows.
    #[must_use]
    pub fn preview_run(&self) -> Option<&Run> {
        self.run.as_ref()
    }

    #[must_use]
    pub fn link(&self) -> &Link {
        &self.link
    }

    #[must_use]
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// Whether a cook has been read: what previews moves that name clips.
    #[must_use]
    pub fn has_cook(&self) -> bool {
        self.cook.cook.is_some()
    }

    #[must_use]
    pub fn selected_entry(&self) -> Option<EntryRef> {
        self.selected_entry
    }

    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    #[must_use]
    pub fn play_from(&self) -> u32 {
        self.play_from
    }

    #[must_use]
    pub fn selected_move_name(&self) -> Option<&str> {
        Some(self.document()?.moves.get(self.selected_move)?.name.as_str())
    }

    /// What the document says of itself, and what a device last refused of it.
    #[must_use]
    pub fn problems(&self) -> Vec<Problem> {
        let mut problems: Vec<Problem> = self
            .issues
            .iter()
            .map(|issue| Problem {
                in_move: issue.in_move.clone(),
                track: Some(issue.track.to_owned()),
                message: issue.message.clone(),
                from_device: false,
            })
            .collect();
        if let Some(Pushed::Refused(refusals)) = self.link.last_push() {
            for refusal in refusals {
                let problem = Problem {
                    in_move: refusal.in_move.clone(),
                    track: refusal.track.clone(),
                    message: refusal.message.clone(),
                    from_device: true,
                };
                let said_already = problems.iter().any(|known| {
                    known.in_move == problem.in_move
                        && known.track == problem.track
                        && known.message == problem.message
                });
                if !said_already {
                    problems.push(problem);
                }
            }
        }
        problems
    }

    /// What the text says, or what it last said while it says nothing.
    fn document(&self) -> Option<&MoveSetDocument> {
        self.moves_document()?.last_good()
    }

    /// Selects a move by name.
    pub fn select_move(&mut self, name: &str) -> bool {
        let Some(index) =
            self.document().and_then(|document| document.moves.iter().position(|mv| mv.name == name))
        else {
            return false;
        };
        self.choose_move(index);
        true
    }

    fn choose_move(&mut self, index: usize) {
        if self.selected_move != index {
            self.selected_move = index;
            self.selected_entry = None;
            self.playing = None;
            self.set_tick(0);
            self.play_from = 0;
            self.view_fit = ViewFit::Pending;
            self.remake_run();
        }
    }

    /// Scrubs to a tick, and stops playing.
    pub fn set_tick(&mut self, tick: u32) {
        self.playing = None;
        self.move_playhead(tick);
        self.play_from = self.tick;
    }

    /// The last tick of the move selected.
    fn last_tick(&self) -> u32 {
        self.document()
            .and_then(|document| document.moves.get(self.selected_move))
            .map_or(0, |mv| mv.ticks().saturating_sub(1))
    }

    fn move_playhead(&mut self, tick: u32) {
        self.tick = tick.min(self.last_tick());
        if let Some(run) = &self.run {
            self.frame = run.frame_at_tick(self.tick).unwrap_or(0);
        }
    }

    /// Plays from frame N: [`Self::play_from`]'s tick, at `now` seconds.
    pub fn play(&mut self, now: f64) {
        self.now = now;
        let Some(first_frame) = self.run.as_ref().and_then(|run| run.frame_at_tick(self.play_from)) else {
            return;
        };
        self.playing = Some(Playing { started: now, first_frame });
        self.frame = first_frame;
        self.tick = self.play_from;
    }

    /// Stops where it is, keeping that tick.
    pub fn stop(&mut self) {
        if self.playing.take().is_some() {
            self.play_from = self.tick;
        }
    }

    /// Moves playback on to `now` seconds. Played out, it goes back to where it started, ready to go again.
    pub fn advance_playback(&mut self, now: f64) {
        self.now = now;
        let Some(playing) = self.playing else { return };
        let Some(run) = &self.run else { return };
        let steps = ((now - playing.started).max(0.0) * 60.0 * f64::from(self.speed)) as usize;
        let frame = playing.first_frame.saturating_add(steps);
        if frame < run.frames.len() {
            self.frame = frame;
            self.tick = run.frames[frame].tick.min(run.ticks.saturating_sub(1));
        } else if self.looping {
            self.playing = Some(Playing { started: now, first_frame: playing.first_frame });
            self.frame = playing.first_frame;
            self.tick = self.play_from;
        } else {
            self.playing = None;
            self.frame = playing.first_frame;
            self.tick = self.play_from;
        }
    }

    /// Changes playback rate while retaining its current phase. Nonpositive/nonfinite rates are ignored.
    pub fn set_speed(&mut self, speed: f32) {
        if !speed.is_finite() || speed <= 0.0 {
            return;
        }
        if let Some(playing) = &mut self.playing {
            let elapsed = (self.now - playing.started).max(0.0) * f64::from(self.speed);
            playing.started = self.now - elapsed / f64::from(speed);
        }
        self.speed = speed;
    }

    /// Sets how far the dummy stands, which plays the move again.
    pub fn set_dummy_distance(&mut self, distance: f32) {
        self.setup.dummy_distance = distance;
        if !matches!(self.view_fit, ViewFit::Manual) {
            self.view_fit = ViewFit::Pending;
        }
        self.remake_run();
    }

    /// Sets whether warp windows bend toward the dummy, which plays the move again.
    pub fn set_warp_to_dummy(&mut self, warp: bool) {
        self.setup.warp_to_dummy = warp;
        if !matches!(self.view_fit, ViewFit::Manual) {
            self.view_fit = ViewFit::Pending;
        }
        self.remake_run();
    }

    /// Runs the document's checks and the preview's run again if the text has changed.
    pub fn refresh(&mut self) {
        let Some(file) = self.moves_document() else { return };
        if self.judged.as_deref() == Some(file.text()) {
            return;
        }
        let text = file.text().to_owned();
        let changed_before = self.judged.is_some();
        match file.value() {
            Some(document) => {
                let verdict = judge(document, self.cook.set.as_ref());
                let snapshot = verdict.set.map(|set| PreviewSnapshot { set, document: document.clone() });
                self.issues = verdict.issues;
                self.stale = snapshot.is_none();
                if let Some(snapshot) = snapshot {
                    self.preview = Some(snapshot);
                }
            }
            None => {
                self.issues.clear();
                self.stale = true;
            }
        }
        self.judged = Some(text);
        if changed_before {
            // What a device last said was about the text before this.
            self.link.clear_push();
        }
        if let Some(now) = self.document().cloned() {
            self.follow_moves(&now);
            self.read = Some(now);
            // The move may have got shorter, or be another.
            let last = self.last_tick();
            self.tick = self.tick.min(last);
            self.play_from = self.play_from.min(last);
        }
        self.remake_run();
    }

    /// Keeps the move and the entry selected on what they were as their lists shift: another entry in its place
    /// isn't what Delete or a drag was about.
    fn follow_moves(&mut self, now: &MoveSetDocument) {
        if let Some(was) = &self.read {
            if let Some(entry) = self.selected_entry {
                self.selected_entry = edits::follow_entry(was, now, entry);
                if self.selected_entry != Some(entry) {
                    // The timeline's drag, which selected it, holds it by its place.
                    self.drag = None;
                }
            }
            let index = edits::follow_move(was, now, self.selected_move);
            if index != Some(self.selected_move) {
                // Gone, or elsewhere: a phase's drag holds the move by its place too.
                self.drag = None;
                self.selected_move = index.unwrap_or(self.selected_move);
            }
        }
        if self.selected_move >= now.moves.len() {
            self.selected_move = 0;
            self.selected_entry = None;
        }
    }

    fn remake_run(&mut self) {
        self.run_error = None;
        let Some(snapshot) = &self.preview else {
            self.run = None;
            self.run_error =
                Some(match (&self.cook.cook, self.document().is_some_and(MoveSetDocument::names_clips)) {
                    (None, true) => {
                        "this document's moves name clips, and there's no cook to read them from: \
                                 `cargo xtask content`, and the preview follows"
                            .to_owned()
                    }
                    _ => "the document hasn't compiled yet".to_owned(),
                });
            return;
        };
        let Some(mv) = snapshot.move_at(self.selected_move_name(), self.selected_move) else {
            self.run = None;
            return;
        };
        self.cook.casting = None;
        if let Some(cook) = &self.cook.cook {
            match self.cook.figures.cast(mv, cook) {
                Ok(casting) => self.cook.casting = casting,
                Err(why) => self.run_error = Some(why),
            }
        }
        match Run::simulate(&snapshot.set, &mv.name, self.setup) {
            Ok(run) => {
                self.frame = run.frame_at_tick(self.tick).unwrap_or(0);
                self.playing = self.playing.filter(|playing| playing.first_frame < run.frames.len());
                self.run = Some(run);
            }
            Err(error) => {
                self.run = None;
                self.run_error = Some(error.0);
            }
        }
    }

    /// Saves the current document, then pushes what was saved. A file with nothing new is pushed all the same:
    /// a device may have started since.
    pub fn save_and_push(&mut self) {
        match self.save() {
            Ok(()) => {
                let Some(file) = self.current() else { return };
                let (name, text) = (file.file_name(), file.text().to_owned());
                self.say(Notice { text: format!("saved {name}"), trouble: false });
                // A game playing has had it from the save if it takes it as text; any other kind reaches it as its
                // cook's packs, and its text would only be refused.
                if self.game_target().is_none() {
                    self.link.push(name, text);
                }
            }
            Err(text) => self.say(Notice { text, trouble: true }),
        }
    }

    /// Writes the current document, with what's being typed in it. What goes wrong is in a notice's words.
    fn save(&mut self) -> Result<(), String> {
        let Some(id) = self.current else {
            return if self.take_typed() {
                Ok(())
            } else {
                Err("not saved: what's being typed can't go in".to_owned())
            };
        };
        self.save_document(id)
    }

    /// Writes `id`, with what's being typed in it, and what saves with it. What goes wrong is in a notice's words.
    pub(super) fn save_document(&mut self, id: AssetId) -> Result<(), String> {
        if !self.take_typed() {
            return Err("not saved: what's being typed can't go in".to_owned());
        }
        // A zone and its open layers save as one (M6 T8b), from whichever is current: an object moved in a layer
        // is an edit of the zone the author sees, and leaving it unsaved is a cook that misses it. What a step of
        // several documents did to the others goes too, or one file says what the other doesn't: a placement
        // saved without the colliders it moved is a zone the cook refuses.
        self.documents.end_gesture();
        let saves = self.saves_with(id);
        self.save_these(saves)
    }

    /// Writes each of `saves` in order, then pushes and cooks what was written: a save's own work, and a brush
    /// stroke's end's (M6 T13b). A disk change, identity problem or invalid binary refuses the group before
    /// any write. Text with syntax errors can still be saved. A mid-write failure keeps earlier writes.
    pub(super) fn save_these(&mut self, saves: Vec<AssetId>) -> Result<(), String> {
        self.save_groups(vec![saves], false)
    }

    /// The edges that make documents save together. Walk each layer list, tile list and set step once, joining
    /// through clean owners too. Starting at a tile or collider must reach the same group as starting at its zone.
    fn save_links(&self) -> SaveLinks {
        let mut links = SaveLinks::new();
        let mut link = |a, b| {
            if a != b {
                links.entry(a).or_default().push(b);
                links.entry(b).or_default().push(a);
            }
        };
        for id in self.documents.ids() {
            if let Some(zone) = self.documents.get::<sapphire_zone::ZoneDocument>(id) {
                for member in self.family_of(id) {
                    link(id, member);
                }
                // Recovery restores each document's history independently. The zone's reference
                // still joins a moved placement to its collider even without a shared undo step.
                if let Some(collider) = zone.last_good().and_then(|zone| zone.colliders)
                    && self.documents.get::<sapphire_colliders::ColliderDocument>(collider).is_some()
                {
                    link(id, collider);
                }
            }
            if self.documents.any(id).is_some() {
                for tile in self.owned_tiles(id) {
                    link(id, tile);
                }
            }
        }
        for step in self.documents.set_steps() {
            // History caps apply between set edits. A recovered layer move can still bind the
            // documents when its history doesn't say enough for undo.
            if !step.parts.iter().any(|&(member, part)| self.documents.active_part(step, member, part)) {
                continue;
            }
            let mut open =
                step.parts.iter().map(|(id, _)| *id).filter(|id| self.documents.file(*id).is_some());
            if let Some(first) = open.next() {
                for other in open {
                    link(first, other);
                }
            }
        }
        links
    }

    /// What Save writes, the current document first, then any dirty members of its group.
    fn saves_with(&self, id: AssetId) -> Vec<AssetId> {
        let mut group = save_group(&mut self.save_links(), id);
        group.retain(|member| {
            *member == id || self.documents.is_dirty(*member) || self.documents.bridges_moves(*member)
        });
        group
    }

    /// Save All and Save and quit use Save's groups, continuing past a refusal with unrelated groups.
    fn save_all(&mut self) -> Result<(), String> {
        if !self.take_typed() {
            return Err("not saved: what's being typed can't go in".to_owned());
        }
        self.documents.end_gesture();
        let mut links = self.save_links();
        let mut dirty: BTreeSet<_> = self
            .documents
            .ids()
            .filter(|id| self.documents.is_dirty(*id) || self.documents.bridges_moves(*id))
            .collect();
        let mut groups = Vec::new();
        while let Some(&first) = dirty.first() {
            let mut group = save_group(&mut links, first);
            group.retain(|id| dirty.remove(id));
            groups.push(group);
        }
        self.save_groups(groups, true)
    }

    fn save_groups(&mut self, groups: Vec<Vec<AssetId>>, report: bool) -> Result<(), String> {
        let total: usize = groups.iter().map(Vec::len).sum();
        let mut written = Vec::new();
        let mut failures = Vec::new();
        for group in groups {
            let mut blocked = BTreeSet::new();
            for &id in &group {
                if let Err(error) = self.documents.can_save(id) {
                    failures.push(save_trouble(&error));
                    blocked.insert(id);
                }
            }
            for id in group {
                if blocked.is_empty() {
                    match self.documents.save(id) {
                        Ok(()) => written.push(id),
                        Err(error) => {
                            failures.push(save_trouble(&error));
                            blocked.insert(id);
                        }
                    }
                } else if !blocked.contains(&id)
                    && let Some(path) = self.documents.path(id)
                {
                    failures.push(format!("{} skipped with its group", path.display()));
                }
            }
        }
        // Even an unexpected failure midway leaves earlier writes on disk.
        if !written.is_empty() {
            self.push_to_game(&written);
            self.ask_cook(&written);
        }
        let counts = format!("{} saved, {} failed", written.len(), total - written.len());
        if !failures.is_empty() {
            return Err(format!("{counts}: {}", failures.join("; ")));
        }
        if report {
            self.say(Notice { text: counts, trouble: false });
        }
        Ok(())
    }

    /// Puts what's being typed into the text, as one step of undo. False if the text won't have it: it
    /// stays in its field, and the top bar says why.
    fn take_typed(&mut self) -> bool {
        let Some(typed) = self.typed.take() else { return true };
        // It lands as the commands it amounts to, on the document it was typed in, which a script then repeats.
        let result: Result<Vec<Command>, EditError> = match &typed.at {
            TypedAt::Entry { entry, path } => {
                let Some(document) = self.moves_document_mut() else { return true };
                let label = format!("edit {path}");
                let result = document
                    .together(&label, |document| edits::set_entry_value(document, *entry, path, &typed.text));
                result.map(|()| {
                    vec![Command::SetValue { entry: *entry, path: path.clone(), value: typed.text.clone() }]
                })
            }
            TypedAt::Property { document: id, path, .. } | TypedAt::Hex { document: id, path, .. } => {
                if self.current != Some(*id)
                    && let Some(path) = self.documents.path(*id).map(Path::to_owned)
                {
                    self.go_to(*id);
                    self.record(Command::Open(path));
                }
                if self.documents.any(*id).is_none() {
                    return true;
                }
                if matches!(typed.at, TypedAt::Hex { .. }) {
                    self.spell_hex(*id, path, &typed.text)
                } else {
                    let label = format!("edit {}", dispatch::last_step(path));
                    self.spell(*id, &label, path, &typed.text).map(|()| {
                        vec![Command::SetProperty { path: path.to_string(), value: typed.text.clone() }]
                    })
                }
            }
            TypedAt::Shared { objects, path, .. } => {
                // SetShared replays on the selection. If a target vanished, neither edit a subset nor record
                // a command for different objects.
                let result = if self.selection == *objects {
                    self.set_shared(path, &typed.text)
                } else {
                    Err(EditError("the objects being edited are no longer all selected".to_owned()))
                };
                result
                    .map(|()| vec![Command::SetShared { path: path.to_string(), value: typed.text.clone() }])
            }
        };
        match result {
            Ok(commands) => {
                for command in commands {
                    self.record(command);
                }
                self.notice = None;
                self.link.clear_push();
                self.refresh();
                // It's in the text now, so in the journal by the end of its frame, or now if there's none.
                if self.depth == 0 && !self.in_frame {
                    self.end_frame();
                }
                true
            }
            Err(error) => {
                self.typed = Some(Typed { refused: Some(error.0), ..typed });
                // A command that wanted it in first does nothing now, so it's refused: a replay, with nothing being
                // typed, would do it.
                if self.depth > 0 {
                    self.refuse("fix or drop the typed value first: it can't go in");
                }
                false
            }
        }
    }

    /// Typing is over when its field lets go, whatever took the focus: a click anywhere, Enter, or the
    /// row going with the selection, which leaves the field no pass to see it in. Escape takes back what
    /// was typed, refused or not, and a refused value otherwise waits for someone to change it.
    fn settle_typed(&mut self, ui: &Ui) {
        let Some(typed) = &self.typed else { return };
        if ui.memory(|memory| memory.has_focus(typed.field)) {
            return;
        }
        if ui.input(|input| input.key_pressed(Key::Escape)) {
            self.typed = None;
        } else if typed.refused.is_none() {
            self.take_typed();
        }
    }

    /// A drag whose button went away with the window's focus ends here, so the next edit isn't part of it.
    /// So does a number's typing, when its field lets go, which Escape takes back, or at a press, since a
    /// field keeps the keyboard until the click ends and what the click does is another step.
    fn settle_gesture(&mut self, ui: &Ui) {
        if let Some((field, id)) = self.typing_number {
            if ui.memory(|memory| memory.has_focus(field)) && !ui.input(|input| input.pointer.any_pressed()) {
                return;
            }
            self.typing_number = None;
            let taken_back = ui.input(|input| input.key_pressed(Key::Escape));
            if self.documents.file(id).is_some_and(|file| file.in_gesture()) {
                self.act(if taken_back { Command::Cancel } else { Command::End });
            }
        }
        if ui.input(|input| input.pointer.any_down()) {
            return;
        }
        self.drag = None;
        self.drag_label = None;
        self.materials.release();
        // egui says a drag stopped only where the button came up: a key or a dial held as the focus went is still
        // held to its pane, and the next press anywhere on the curve would move it.
        self.let_go_of_keys();
        self.effects_let_go();
        if self.documents.in_gesture()
            || self.documents.ids().any(|id| self.documents.file(id).is_some_and(|file| file.in_gesture()))
        {
            self.act(Command::End);
        }
    }

    /// The window was asked to close: it goes at once, unless that would lose edits.
    pub fn request_quit(&mut self) {
        if self.is_dirty() {
            self.quit = Quit::Asking;
        } else {
            self.quit_now();
        }
    }

    /// Quits, with nothing unsaved or what's unsaved let go, so the journal has nothing to keep.
    fn quit_now(&mut self) {
        self.quit = Quit::Yes;
        self.persist_layout();
        self.close_journal();
    }

    /// The window was asked to close and can't draw, so the question it would ask can't be seen. Edits are
    /// saved rather than lost unseen. If the file won't take them the log says why and it stays open, in
    /// case that's the one thing to put right, and a second close goes anyway.
    ///
    /// A second close comes after a pass. SDL follows the close of its last window with a quit in the same
    /// pump, so one click calls this twice, and every event wakes a pass, so the next click comes after one.
    pub fn request_quit_unseen(&mut self) {
        if !self.is_dirty() {
            self.quit_now();
            return;
        }
        if std::mem::replace(&mut self.closed_unseen, true) {
            return;
        }
        self.quit = match self.save_all() {
            Ok(()) => {
                self.close_journal();
                Quit::Yes
            }
            Err(_) if self.quit == Quit::Asking => {
                tracing::error!(
                    "closing with no GPU to ask on, and the edits couldn't be saved: a journal, if one's kept, \
                     keeps them for the next editor to offer"
                );
                Quit::Yes
            }
            Err(why) => {
                tracing::error!(%why, "closing with no GPU to ask on, and the edits couldn't be saved: close again to lose them");
                self.notice = Some(Notice { text: why, trouble: true });
                Quit::Asking
            }
        };
        if self.may_quit() {
            self.persist_layout();
        }
    }

    /// Whether the window may close now.
    #[must_use]
    pub fn may_quit(&self) -> bool {
        self.quit == Quit::Yes
    }

    /// Points the link at another device.
    pub fn set_link_address(&mut self, address: SocketAddr) {
        self.address_text = address.to_string();
        self.link.set_address(Some(address));
    }

    pub fn undo(&mut self) {
        // What's being typed is the newest edit, so it's what goes first. Text that can't go in has no step
        // to take back, and goes by itself.
        if !self.take_typed() {
            self.typed = None;
            return;
        }
        let Some(id) = self.current else { return };
        let id = self.history_of(id, false);
        // A step of several documents goes back whole, from any of them, or says which has a step of its own first.
        match self.documents.undo(id) {
            Ok(Took::Step) => self.after_history(),
            Ok(Took::Apart { label, left }) => self.after_apart(&label, &left),
            // Past its first step, a document `New` made goes, its file and sidecar with it (M6 T21).
            Ok(Took::Nothing) if self.was_made(id) => self.unmake(id),
            Ok(Took::Nothing) => {
                if let Some(why) = self.documents.file(id).and_then(|document| document.why_no_undo()) {
                    // At history's floor: it's not that nothing was ever done, and the file doesn't have this text.
                    self.say(Notice { text: why, trouble: false });
                }
            }
            Err(error) => self.refuse(error.to_string()),
        }
    }

    pub fn redo(&mut self) {
        if !self.take_typed() {
            return;
        }
        let Some(id) = self.current else { return };
        let id = self.history_of(id, true);
        match self.documents.redo(id) {
            Ok(Took::Step) => self.after_history(),
            Ok(Took::Apart { label, left }) => self.after_apart(&label, &left),
            Ok(Took::Nothing) => {}
            Err(error) => self.refuse(error.to_string()),
        }
    }

    /// A step of several documents went in this one alone. Say which files stayed as they were.
    fn after_apart(&mut self, label: &str, left: &[PathBuf]) {
        self.after_history();
        let names: Vec<String> = left
            .iter()
            .map(|path| {
                path.file_name()
                    .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
            })
            .collect();
        // A warning, but not a refusal: the step went in, so a script goes on and a recording keeps it.
        self.notice = Some(Notice {
            text: format!(
                "`{label}` applied here alone because part of its history was unavailable. No changes to {}.",
                names.join(", ")
            ),
            trouble: true,
        });
    }

    fn after_history(&mut self) {
        // A held drag asks again what it asked before the text moved.
        self.drag_asked = None;
        self.notice = None;
        self.link.clear_push();
        self.refresh();
        self.check_selection();
        self.resync_live_terrain();
    }

    fn check_selection(&mut self) {
        self.prune_selection();
        self.prune_field();
        let Some(entry) = self.selected_entry else { return };
        let exists = self
            .document()
            .and_then(|document| document.moves.get(entry.mv))
            .is_some_and(|mv| entry.index < entry.track.spans(mv).len());
        if !exists {
            self.selected_entry = None;
        }
    }

    fn edit<T>(
        &mut self,
        label: &str,
        edit: impl FnOnce(&mut MovesDocument) -> Result<T, EditError>,
    ) -> Option<T> {
        if !self.take_typed() {
            return None;
        }
        let id = self.moves?;
        let file = self.moves_document_mut()?;
        match file.together(label, edit) {
            Ok(result) => {
                self.go_to(id);
                self.notice = None;
                self.refresh();
                Some(result)
            }
            Err(error) => {
                self.say(Notice { text: error.0, trouble: true });
                None
            }
        }
    }

    /// Applies what the timeline asked, as the commands it amounts to. A held drag asks each frame, and a frame
    /// that asks what the last did runs nothing.
    pub fn apply(&mut self, action: Action) {
        let edits =
            matches!(action, Action::SetWindow { .. } | Action::SetInstant { .. } | Action::SetPhases { .. });
        if edits && self.drag_label.is_some() && self.drag_asked.as_ref() == Some(&action) {
            return;
        }
        self.drag_asked = edits.then(|| action.clone());
        match action {
            Action::Scrub(tick) => self.act(Command::Tick(tick)),
            Action::Select(entry) => self.act(Command::Select(entry)),
            Action::BeginGesture(label) => {
                if self.playing.is_some() {
                    self.act(Command::Stop);
                }
                self.begin_on_timeline(&label);
                self.drag_label = Some(label);
            }
            Action::EndGesture => self.act(Command::End),
            Action::SetWindow { entry, from, to, part } => {
                self.resume_drag();
                self.act(Command::SetWindow { entry, from, to });
                // The preview shows the tick the drag has hold of.
                let tick = match part {
                    Part::Start | Part::Body => from,
                    Part::End => to.saturating_sub(1),
                };
                self.act(Command::Tick(tick));
            }
            Action::SetInstant { entry, at } => {
                self.resume_drag();
                self.act(Command::SetInstant { entry, at });
                self.act(Command::Tick(at));
            }
            Action::SetPhases { mv, phases, edge } => {
                self.resume_drag();
                let edits::Phases { startup, active, recovery } = phases;
                self.act(Command::SetPhases { mv, startup, active, recovery });
                let tick = match edge {
                    PhaseEdge::StartupEnd => phases.startup,
                    PhaseEdge::ActiveEnd => phases.startup.saturating_add(phases.active),
                    PhaseEdge::MoveEnd => {
                        phases.startup.saturating_add(phases.active).saturating_add(phases.recovery)
                    }
                };
                self.act(Command::Tick(tick));
            }
            Action::Add(track) => self.act(Command::Add(track)),
        }
    }

    /// A drag still held whose gesture an undo or a save ended goes on as a gesture of its own, so the rest of it is
    /// one step of undo rather than one a frame.
    fn resume_drag(&mut self) {
        let Some(label) = self.drag_label.clone() else { return };
        if self.moves_document().is_some_and(|file| !file.in_gesture()) {
            self.begin_on_timeline(&label);
        }
    }

    /// Starts a gesture on the timeline's document, which becomes the current one first, as a command of its own.
    fn begin_on_timeline(&mut self, label: &str) {
        if let Some(id) = self.moves {
            self.make_current(id);
        }
        self.act(Command::Begin(label.to_owned()));
    }

    /// Makes `id` the current document by the command that does, so a script goes where the session went.
    pub(super) fn make_current(&mut self, id: AssetId) {
        if self.current != Some(id)
            && let Some(path) = self.documents.path(id).map(Path::to_owned)
        {
            self.act(Command::Open(path));
        }
    }

    /// Adds to a track of the selected move, starting at the playhead.
    pub fn add_to_track(&mut self, track: Track) {
        let (Some(document), mv_index, tick) = (self.document(), self.selected_move, self.tick) else {
            return;
        };
        let Some(mv) = document.moves.get(mv_index) else { return };
        let entry = default_entry(document, mv, track, tick);
        let label = format!("add to {}", timeline::title(track));
        if let Some(added) = self.edit(&label, |text| edits::insert_entry(text, mv_index, track, &entry)) {
            self.selected_entry = Some(added);
        }
    }

    /// Deletes the selected entry.
    pub fn delete_selected(&mut self) {
        let Some(entry) = self.selected_entry else { return };
        let label = format!("delete from {}", timeline::title(entry.track));
        if self.edit(&label, |text| edits::delete_entry(text, entry)).is_some() {
            self.selected_entry = None;
            // An entry like it may be in its place, which a drag of the one that's gone doesn't hold.
            self.drag = None;
        }
    }

    /// Sets the selected window's start or end at the playhead: `[` and `]`.
    pub fn set_selected_end_at_playhead(&mut self, start: bool) {
        let Some(entry) = self.selected_entry else { return };
        let Some(mv) = self.document().and_then(|document| document.moves.get(entry.mv)) else { return };
        let Some(span) = entry.track.spans(mv).get(entry.index).copied() else { return };
        let tick = self.tick;
        if entry.track.is_instant() {
            self.edit("move an instant", |text| edits::set_instant(text, entry, tick));
        } else if start {
            self.edit("set a window's start", |text| edits::set_window(text, entry, tick, span.to));
        } else {
            // The playhead's tick is the window's last open tick.
            self.edit("set a window's end", |text| {
                edits::set_window(text, entry, span.from, tick.saturating_add(1))
            });
        }
    }

    /// Nudges the selected entry by whole ticks.
    pub fn nudge_selected(&mut self, by: i64) {
        let Some(entry) = self.selected_entry else { return };
        let Some(mv) = self.document().and_then(|document| document.moves.get(entry.mv)) else { return };
        let Some(span) = entry.track.spans(mv).get(entry.index).copied() else { return };
        let width = span.to.saturating_sub(span.from);
        let from = i64::from(span.from).saturating_add(by).clamp(0, i64::from(u32::MAX - width)) as u32;
        let to = from + width;
        let nudged = if entry.track.is_instant() {
            self.edit("nudge an instant", |text| edits::set_instant(text, entry, from))
        } else {
            self.edit("nudge a window", |text| edits::set_window(text, entry, from, to))
        };
        if nudged.is_some() {
            self.set_tick(from);
        }
    }

    /// Looks at the files (the documents and the screens' model files) and the cook again, and takes what live
    /// link has reported.
    pub fn poll(&mut self, now: f64) {
        self.link.poll();
        self.poll_game();
        self.heal_live_terrain();
        self.poll_cook(now);
        self.land_finished_roots(now);
        if let Err(why) = self.start_waiting_game() {
            self.refuse(why);
        }
        if now - self.last_poll < POLL_SECONDS {
            return;
        }
        self.last_poll = now;
        if self.typed.is_none() {
            // A file is read whole when its length or modified time moved, and every one at the rescan's pace
            // whatever they say: a 4 MB zone read and compared each second was a tenth of a district's passes
            // (M6 T12b).
            let look = Stopwatch::start();
            let noticed = if now >= self.next_whole_look {
                self.next_whole_look = now + RESCAN_SECONDS;
                self.brush.look_at_tiles();
                self.documents.refresh()
            } else {
                self.documents.refresh_moved()
            };
            self.timings.span(Span::Files, &look);
            self.say_noticed(noticed);
        }
        self.screen.poll_models(&self.documents);
        self.weather.poll_files();
        // The look at the roots is walked on a thread of its own and landed by a later pass (M6 T12g).
        self.order_roots_look(now);
        self.persist_layout();
        // What landed outside a command, a file taken from disk: the frame's end writes it, if this is a frame's.
        // A journal that's failing is tried here, once a second, and not at each frame's end.
        if !self.in_frame || self.journal_failing {
            self.journal_step();
        }
        if let Some(recording) = &mut self.recording
            && recording.failing()
        {
            recording.write();
        }
        self.poll_publication();
        self.refresh();
        self.check_selection();
    }

    fn poll_publication(&mut self) {
        let changed = self.cook_changed();
        if changed {
            self.load_cook();
        }
        if changed || self.thumbnails.index_changed() {
            self.thumbnails.forget_cook();
            if let Some(id) = self.where_used().map(|shown| shown.id) {
                self.show_where_used(id);
            }
        }
    }

    /// Whether there's a cook to read that the last look didn't see: a newer one, or a first one, or
    /// another after one that didn't read.
    fn cook_changed(&mut self) -> bool {
        if let Some(cook) = &self.cook.cook {
            return cook.is_stale();
        }
        if self.content.is_none() {
            // Beside the current document too: a zone's or a look's first cook, with no moves open.
            let mut open = [self.moves, self.current].into_iter().flatten();
            let found = open.find_map(|id| find_cook(self.documents.path(id)?));
            self.take_cook(found);
        }
        let current = self.content.as_deref().map(cooked::pack_stamp);
        current.is_some() && current != self.cook.tried
    }

    /// The whole interface.
    pub fn ui(&mut self, ui: &mut Ui) {
        let (watch, before) = (Stopwatch::start(), self.work_done());
        self.in_frame = true;
        self.frame_ui(ui);
        self.end_frame();
        self.in_frame = false;
        self.passed(&watch, before);
    }

    /// The frame, before what its commands left to write is written.
    fn frame_ui(&mut self, ui: &mut Ui) {
        self.closed_unseen = false;
        let now = ui.input(|input| input.time);
        self.now = now;
        let polled = Stopwatch::start();
        self.poll(now);
        self.timings.span(Span::Poll, &polled);
        self.audio_poll(ui.ctx());
        self.advance_playback(now);
        self.keys(ui);
        if self.playing.is_some() {
            ui.ctx().request_repaint();
        } else {
            // For live link's replies and the file on disk.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }

        ui.painter().rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
        egui::Panel::top("editor top").show(ui, |ui| self.top_bar(ui));
        self.cvar_panel.drawn = false;
        self.viewport.begin_pass();
        self.input_moving = ui.input(|input| {
            input.pointer.is_moving() || input.pointer.any_down() || input.smooth_scroll_delta != Vec2::ZERO
        });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            // Out of the way of the panes it draws, which are the rest of `self`.
            let mut shell = std::mem::replace(&mut self.shell, Shell::taken());
            shell.ui(ui, self);
            self.shell = shell;
        });
        for command in std::mem::take(&mut self.asked) {
            self.act(command);
        }
        self.palette_ui(ui);
        if let Some((_, saved @ None)) = &mut self.layout {
            *saved = Some(self.shell.tree.clone());
        }
        self.link.want_cvars(self.cvar_panel.drawn);
        self.settle_carried(ui);
        self.settle_gesture(ui);
        self.settle_typed(ui);
    }

    /// The editor's keys, each the command the palette lists it by. Cmd+P opens the palette, which has the keys
    /// while it's open.
    fn keys(&mut self, ui: &Ui) {
        // The keys are the fight's while it's played.
        if self.viewport.is_playing() {
            return;
        }
        let ctx = ui.ctx();
        let pressed =
            |modifiers: Modifiers, key: Key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::P) {
            self.palette = match self.palette {
                Some(_) => None,
                None => Some(palette::Palette::default()),
            };
        }
        if self.palette.is_some() {
            return;
        }
        let typing = ctx.egui_wants_keyboard_input();
        let editing_document = ctx.memory(|memory| {
            self.document_field.is_some_and(|id| memory.has_focus(id))
                || self.typing_number.is_some_and(|(id, _)| memory.has_focus(id))
        });
        if editing_document || !ctx.text_edit_focused() {
            if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) {
                self.act(Command::Redo);
            }
            if pressed(Modifiers::COMMAND, Key::Z) {
                self.act(Command::Undo);
            }
        }
        if pressed(Modifiers::COMMAND, Key::S) {
            self.act(Command::SaveAndPush);
        }
        // A colour picker can hold keyboard focus during a drag.
        if self.materials.holds() && pressed(Modifiers::NONE, Key::Escape) {
            self.act(Command::Cancel);
            return;
        }
        if typing {
            return;
        }
        // Escape takes back the drag under way, as `Cancel`: its writes since it began, with no step of undo. A
        // number being typed takes it back where its typing settles, and the brush and the node canvas their own.
        if self.holds_a_drag() && pressed(Modifiers::NONE, Key::Escape) {
            self.act(Command::Cancel);
        }
        // The timeline's keys edit and play its document, so they're its own only while that's current or a pane of
        // the moves (the list, the timeline, the preview) was pressed last; Delete otherwise takes out what's selected
        // in a current zone.
        let timeline = self.moves.is_some()
            && (self.current == self.moves || self.pressed_pane.is_some_and(Pane::shows_the_moves));
        let zone_selected = !timeline && self.zone_has_selected();
        let keys = [
            (Modifiers::NONE, Key::Space),
            (Modifiers::ALT, Key::ArrowLeft),
            (Modifiers::ALT, Key::ArrowRight),
            (Modifiers::NONE, Key::ArrowLeft),
            (Modifiers::NONE, Key::Comma),
            (Modifiers::NONE, Key::ArrowRight),
            (Modifiers::NONE, Key::Period),
            (Modifiers::NONE, Key::Home),
            (Modifiers::NONE, Key::End),
            (Modifiers::NONE, Key::OpenBracket),
            (Modifiers::NONE, Key::CloseBracket),
            (Modifiers::NONE, Key::Delete),
            (Modifiers::NONE, Key::Backspace),
        ];
        for (modifiers, key) in keys {
            let deletes = matches!(key, Key::Delete | Key::Backspace);
            if !(timeline || (deletes && zone_selected)) || !pressed(modifiers, key) {
                continue;
            }
            let command = match key {
                Key::Delete | Key::Backspace if !timeline => Command::DeleteObjects,
                Key::Space if self.playing.is_some() => Command::Stop,
                Key::Space => Command::Play,
                Key::ArrowLeft if modifiers.alt => Command::Nudge(-1),
                Key::ArrowRight if modifiers.alt => Command::Nudge(1),
                Key::ArrowLeft | Key::Comma => Command::Tick(self.tick.saturating_sub(1)),
                Key::ArrowRight | Key::Period => Command::Tick(self.tick.saturating_add(1)),
                Key::Home => Command::Tick(0),
                Key::End => Command::Tick(u32::MAX),
                Key::OpenBracket => Command::StartAtPlayhead,
                Key::CloseBracket => Command::EndAtPlayhead,
                _ => Command::Delete,
            };
            self.act(command);
        }
    }
}

impl PaneUi for Editor {
    fn pane_ui(&mut self, ui: &mut Ui, pane: Pane) {
        if ui.input(|input| input.pointer.any_pressed()) && ui.rect_contains_pointer(ui.max_rect()) {
            self.pressed_pane = Some(pane);
        }
        let drawn = Stopwatch::start();
        let margin = egui::Frame::new().inner_margin(4);
        margin.show(ui, |ui| match pane {
            Pane::Browser => self.browser_panel(ui),
            Pane::Moves => self.moves_list(ui),
            Pane::Timeline => self.timeline_panel(ui),
            Pane::Preview => self.preview_panel(ui),
            Pane::Viewport => self.viewport_pane(ui),
            Pane::Zone => self.zone_panel(ui),
            Pane::Sequencer => self.sequencer_panel(ui),
            Pane::Screen => self.screen_panel(ui),
            Pane::Look => {
                egui::ScrollArea::vertical()
                    .id_salt("look")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.look_panel(ui));
            }
            Pane::Inspector => {
                egui::ScrollArea::vertical().id_salt("inspector").auto_shrink([false, false]).show(
                    ui,
                    |ui| {
                        self.inspector(ui);
                    },
                );
            }
            Pane::Properties => self.properties_panel(ui),
            Pane::Problems => self.problems_panel(ui),
            Pane::Audio => self.audio_panel(ui),
            Pane::Graph => self.graph_panel(ui),
            Pane::Effects => {
                egui::ScrollArea::vertical()
                    .id_salt("effects")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.effects_panel(ui));
            }
            Pane::Weather => {
                egui::ScrollArea::vertical()
                    .id_salt("weather")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.weather_panel(ui));
            }
            Pane::Foliage => {
                egui::ScrollArea::vertical()
                    .id_salt("foliage")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.foliage_panel(ui));
            }
            Pane::Water => {
                egui::ScrollArea::vertical()
                    .id_salt("water")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.water_panel(ui));
            }
            Pane::Cvars => self.cvars_panel(ui),
            Pane::Device => {
                egui::ScrollArea::vertical().id_salt("device").auto_shrink([false, false]).show(ui, |ui| {
                    self.device_panel(ui);
                });
            }
        });
        self.timings.span(Span::Pane(pane), &drawn);
    }

    fn close_asked(&mut self, pane: Pane) -> bool {
        self.asked.push(Command::ClosePane(pane));
        false
    }
}

type SaveLinks = std::collections::BTreeMap<AssetId, Vec<AssetId>>;

/// Visits a connected group once, removing its edges. A thousand tiles linked through one owner stay linear
/// in the number of links, apart from the map and set lookups.
fn save_group(links: &mut SaveLinks, first: AssetId) -> Vec<AssetId> {
    let mut group = vec![first];
    let mut seen = BTreeSet::from([first]);
    let mut at = 0;
    while let Some(id) = group.get(at) {
        if let Some(others) = links.remove(id) {
            group.extend(others.into_iter().filter(|other| seen.insert(*other)));
        }
        at += 1;
    }
    group
}

/// A save's trouble, in a notice's words.
fn save_trouble(error: &SetError) -> String {
    match error {
        SetError::ChangedOnDisk { path } => format!("{} changed on disk and was skipped", path.display()),
        error => format!("not saved: {error}"),
    }
}

/// What a new entry starts as, at `tick`, in the file's own words. The numbers are a start, not a choice:
/// a hit volume rides the move's first path, and a cancel allows what starts from neutral.
fn default_entry(document: &MoveSetDocument, mv: &MoveDocument, track: Track, tick: u32) -> String {
    let (from, to) = (tick, tick.saturating_add(3));
    match track {
        Track::Hitboxes => {
            let from_clip =
                mv.motion.clip.as_ref().and_then(|clip| clip.paths.first()).map(|path| path.name.as_str());
            let path = from_clip
                .or_else(|| mv.motion.paths.first().map(|path| path.name.as_str()))
                .unwrap_or("path");
            let mut name = format!("{}_hit", mv.name);
            let mut count = 1;
            while mv.hitboxes.iter().any(|hitbox| hitbox.name == name) {
                count += 1;
                name = format!("{}_hit_{count}", mv.name);
            }
            format!("(name: {name:?}, from: {from}, to: {to}, path: {path:?}, shape: Sphere(radius: 0.3))")
        }
        Track::Hurtboxes => {
            let name = document
                .fighter
                .as_ref()
                .and_then(|fighter| fighter.hurtboxes.first())
                .map_or("body", |hurtbox| hurtbox.name.as_str());
            format!("(name: {name:?}, from: {from}, to: {to}, state: Off)")
        }
        Track::Invulnerable | Track::Parry | Track::PerfectDodge => format!("(from: {from}, to: {to})"),
        Track::Armour => format!("(from: {from}, to: {to}, threshold: 10)"),
        Track::Cancels => {
            let (intent, target) = document
                .neutral
                .first()
                .map_or(("intent", "move"), |allow| (allow.intent.as_str(), allow.target.as_str()));
            format!("(from: {from}, to: {to}, allow: [(intent: {intent:?}, move: {target:?})])")
        }
        Track::Warps => format!("(from: {from}, to: {to}, max_distance: 0.5, max_turn: 0.5, keep: 1.0)"),
        Track::Cues => format!("(name: \"cue\", at: {from})"),
        Track::RootKeys => format!("(at: {from})"),
    }
}

/// The cook above a document, if there's one: an editor's (`cargo xtask content --cook editor`), which has each
/// zone's shapes, before a desktop one.
fn find_cook(document: &Path) -> Option<PathBuf> {
    let start = if document.is_absolute() {
        document.to_owned()
    } else {
        std::env::current_dir().ok()?.join(document)
    };
    let found = |cook: &str| {
        start.ancestors().skip(1).map(|dir| dir.join("target/content").join(cook)).find(|dir| dir.is_dir())
    };
    found("editor").or_else(|| found("desktop"))
}

/// Where documents are in a repository.
const REPOSITORY_ROOTS: [&str; 2] = ["content", "crates"];

/// The repository `place` is in, if it's in one.
fn repository_around(place: &Path) -> Option<&Path> {
    place.ancestors().find(|dir| dir.join("Cargo.toml").is_file() && dir.join("content").is_dir())
}

/// Where a window keeps its journal: under the build folder of the repository it was started in.
#[must_use]
pub fn journal_path() -> Option<PathBuf> {
    let dir = std::env::current_dir().ok()?;
    Some(repository_around(&dir)?.join("target/editor_journal"))
}

/// Where a window keeps its layout: under the build folder of the repository it was started in.
#[must_use]
pub fn layout_path() -> Option<PathBuf> {
    let dir = std::env::current_dir().ok()?;
    Some(repository_around(&dir)?.join("target/editor_layout.ron"))
}

/// The IDs a test of the preview reads.
#[must_use]
pub fn casting_of(editor: &Editor) -> Option<(AssetId, Option<AssetId>)> {
    editor.cook.casting.map(|casting| (casting.skeleton, casting.clip))
}

/// The figure the preview poses, for a test to read joints from.
#[must_use]
pub fn figure_of(editor: &Editor) -> Option<&Figure> {
    editor.cook.figures.get(editor.cook.casting?)
}

#[cfg(test)]
mod tests {
    use super::top_bar::generated_by;
    use super::*;
    use crate::edits::test_files::{PLAYER, WARRIOR};

    #[test]
    fn added_entries_preserve_authored_string_literals() {
        let mut document = MoveSetDocument::parse(PLAYER).expect("parses");
        let unusual = "a\"b\\c\n\t\0é";
        document.moves[0].name = unusual.to_owned();
        document.moves[0].motion.clip.as_mut().expect("clip").paths[0].name = unusual.to_owned();
        document.neutral[0].intent = unusual.to_owned();
        document.neutral[0].target = unusual.to_owned();
        let mv = &document.moves[0];
        let hitbox = default_entry(&document, mv, Track::Hitboxes, 7);
        let parsed: sapphire_moves::HitboxDocument = ron::from_str(&hitbox).expect("an escaped entry");
        assert_eq!(parsed.name, format!("{unusual}_hit"));
        assert_eq!(parsed.path, unusual);
        let cancel = default_entry(&document, mv, Track::Cancels, 7);
        let parsed: sapphire_moves::CancelDocument = ron::from_str(&cancel).expect("an escaped cancel");
        assert_eq!(parsed.allow[0].intent, unusual);
        assert_eq!(parsed.allow[0].target, unusual);
    }

    /// Every picker still on a refused tier goes back to the one that draws, whatever's current when the refusal
    /// lands (M6 T14): here a move set. Only the effects pane on Mobile-High, then both pickers on it; a picker on
    /// another tier keeps it.
    #[test]
    fn every_picker_still_on_a_refused_tier_goes_back() {
        let dir = std::env::temp_dir().join(format!("sapphire_editor_refused_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("directory");
        let path = dir.join("warrior.moves.ron");
        fs::write(&path, WARRIOR).expect("source");
        let mut editor = Editor::new(Options {
            file: Some(path),
            content: Some(dir.join("no cook")),
            link: Some("127.0.0.1:9".parse().expect("address")),
            pipeline: None,
            game: None,
        });
        (editor.effects.view.tier, editor.look.view.tier) = (TierId::MobileHigh, TierId::MobileLow);
        editor.tier_refused(TierId::MobileHigh, TierId::DesktopHigh);
        assert_eq!(
            (editor.effects.view.tier, editor.look.view.tier),
            (TierId::DesktopHigh, TierId::MobileLow)
        );
        // A picker moved on since keeps what it picked.
        editor.tier_refused(TierId::DesktopLow, TierId::DesktopHigh);
        assert_eq!(
            (editor.effects.view.tier, editor.look.view.tier),
            (TierId::DesktopHigh, TierId::MobileLow)
        );
        // Both on the refused tier: both go back, as the device has refused it whichever asked.
        (editor.effects.view.tier, editor.look.view.tier) = (TierId::MobileHigh, TierId::MobileHigh);
        editor.tier_refused(TierId::MobileHigh, TierId::DesktopLow);
        assert_eq!(
            (editor.effects.view.tier, editor.look.view.tier),
            (TierId::DesktopLow, TierId::DesktopLow)
        );
    }

    /// A Play drops a frame's brush runs still waiting for its end even when it fails (M6 W14b), so they don't go
    /// out at that frame's end. The runs are set by hand: no game plays here, so nothing is replaced and the link
    /// isn't given back. The path through a replaced game, and StopGame's drop, are `play_in_game`'s, against a
    /// stand-in game that says where it listens (M6 W14c).
    #[test]
    fn a_play_drops_a_frames_terrain_runs_even_when_it_fails() {
        #[derive(Debug)]
        struct Refuses;
        impl Launcher for Refuses {
            fn command(
                &self,
                _: &crate::game::GameTarget,
                _: &Path,
                _: &Path,
            ) -> Result<std::process::Command, String> {
                Err("no game here".to_owned())
            }
        }
        let dir = std::env::temp_dir().join(format!("sapphire_editor_failed_play_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("directory");
        let path = dir.join("warrior.moves.ron");
        fs::write(&path, WARRIOR).expect("source");
        let mut editor = Editor::new(Options {
            file: Some(path),
            content: Some(dir.join("no cook")),
            link: Some("127.0.0.1:9".parse().expect("address")),
            pipeline: None,
            game: None,
        });
        editor.play_with(Box::new(Refuses));
        // A frame's runs, by a document with a file name, as a dab leaves them before its frame ends.
        let named = editor.current.expect("the move set is open");
        let tile = sapphire_livelink::protocol::TileWrites { cell: [0, 0], writes: Vec::new() };
        let edit = sapphire_livelink::protocol::TerrainEdit { zone: named, side: 65, tiles: vec![tile] };
        editor.live_terrain = Some((named, edit));
        assert!(!editor.link.is_waiting());
        assert!(editor.run(Command::PlayInGame(crate::game::GameTarget::Zone("hills".to_owned()))).is_err());
        assert!(!editor.link.is_waiting(), "the frame's runs went out after the Play");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_automatically_fitted_camera_stays_still_while_scrubbing_and_manual_orbit_opts_out() {
        let dir = std::env::temp_dir().join(format!("sapphire_editor_camera_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("directory");
        let path = dir.join("warrior.moves.ron");
        fs::write(&path, WARRIOR).expect("source");
        let mut editor = Editor::new(Options {
            file: Some(path),
            content: Some(dir.join("no cook")),
            link: Some("127.0.0.1:9".parse().expect("address")),
            pipeline: None,
            game: None,
        });
        let ctx = egui::Context::default();
        let mut textures = crate::capture::Textures::default();
        let mut pass = 0;
        let mut pump = |editor: &mut Editor, events: Vec<egui::Event>| {
            pass += 1;
            let mut input = crate::capture::raw_input(600, 400, f64::from(pass) * 0.05);
            input.events = events;
            let output = ctx.run_ui(input, |ui| editor.preview_panel(ui));
            crate::capture::settle(&ctx, &mut textures, output);
        };
        for _ in 0..4 {
            pump(&mut editor, Vec::new());
        }
        assert!(matches!(editor.view_fit, ViewFit::Fitted(_)));
        let fitted = editor.view;
        editor.set_tick(10);
        pump(&mut editor, Vec::new());
        assert_eq!(editor.view, fitted, "scrubbing does not refit");
        let at = egui::pos2(300.0, 250.0);
        pump(
            &mut editor,
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let moved = at + egui::vec2(30.0, 10.0);
        pump(&mut editor, vec![egui::Event::PointerMoved(moved)]);
        assert!(matches!(editor.view_fit, ViewFit::Manual));
        assert_ne!(editor.view, fitted);
        pump(
            &mut editor,
            vec![egui::Event::PointerButton {
                pos: moved,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let manual = editor.view;
        editor.set_tick(20);
        pump(&mut editor, Vec::new());
        assert_eq!(editor.view, manual);
        // As a save's cook lands.
        editor.load_cook();
        pump(&mut editor, Vec::new());
        assert_eq!(editor.view, manual, "a cook landing leaves a manual view");
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn opening_a_water_material_discovers_the_cook() {
        let root = std::env::temp_dir().join(format!("sapphire_water_cook_{}", std::process::id()));
        let path = root.join("content/pond.material.ron");
        fs::create_dir_all(path.parent().expect("folder")).expect("content");
        fs::write(&path, include_str!("../../../content/water/pond.material.ron")).expect("material");
        let desktop = root.join("target/content/desktop");
        let editor = root.join("target/content/editor");
        let open = |content| {
            Editor::new(Options { file: Some(path.clone()), content, ..Options::default() }).content.clone()
        };
        fs::create_dir_all(&desktop).expect("desktop");
        assert_eq!(open(None), Some(desktop.clone()));
        fs::create_dir_all(&editor).expect("editor");
        assert_eq!(open(None), Some(editor));
        assert_eq!(open(Some(desktop.clone())), Some(desktop));
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn a_file_a_tool_writes_says_which() {
        assert_eq!(
            generated_by(PLAYER).as_deref(),
            Some(
                "Written by tools/motion/moves.py --write-numbers, which won't replace edits made here unless \
                 forced."
            ),
        );
        assert_eq!(generated_by(WARRIOR), None);
        let more = "// Written by a.py, so edit it there. And more.\n(\n";
        assert_eq!(generated_by(more).as_deref(), Some("Written by a.py, so edit it there."));
    }
}
