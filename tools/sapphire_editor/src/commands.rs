//! The editor's commands (M6 T1): every action a person takes, by a button, a menu, the end of a drag or a key,
//! is a [`Command`], run by [`crate::Editor::run`]. A command is the unit of action and of undo: what changes a
//! document is one step of its history, unless a [`Command::Begin`] and [`Command::End`] make a gesture of several,
//! as a drag does, frame by frame.
//!
//! A command is named, and its arguments are RON: `SetWindow(entry: (mv: 0, track: Hitboxes, index: 0), from: 7,
//! to: 13)`, as [`Command::parse`] reads it and a script writes it. The [`CommandRegistry`] says what each is
//! for, what its arguments look like and which key runs it, for the palette (Cmd+P) to offer.
//!
//! A [`Script`] is a list of commands in a versioned document, `<name>.commands.ron`, refusing what it doesn't
//! know: `sapphire_editor --run <script>` runs one with no window, and `--record <script>` writes the commands a
//! session runs, which then replays to the same bytes. Relative paths in one are from the script's folder.
//!
//! What only the screen holds isn't a command: a list's filter, a scroll, a collapsed row, the preview's orbit, a
//! value half typed (it becomes one when it lands in the text) and the palette itself.

use std::path::{Component, Path, PathBuf};

use egui_tiles::LinearDir;
use sapphire_assets::AssetId;
use sapphire_document::Kind;
use sapphire_render::quality::TierId;
use serde::{Deserialize, Serialize};

use crate::audio::AudioPick;
use crate::edits::{EntryRef, Track};
use crate::effects::Place;
use crate::game::GameTarget;
use crate::handles::{Axes, GizmoMode, Handle};
use crate::look::{LookShot, Side};
use crate::screen::{Aspect, StandIn};
use crate::sequence::{KeyRef, Lane, View};
use crate::shell::Pane;

/// What a script's `version` must say.
pub const SCRIPT_VERSION: u32 = 1;

/// What a script's file name ends with.
pub const SCRIPT_SUFFIX: &str = ".commands.ron";

/// The preview's three views.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Facing {
    Side,
    Front,
    Top,
}

/// An object a selection holds: a document, by its path, and a place in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picked {
    pub document: PathBuf,
    /// A property path, as `placements[2]`, or empty for the whole document.
    pub path: String,
}

/// One action. The current document is the one the top bar names; the timeline's commands are on the document of
/// moves it shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Command {
    /// Opens a document as its kind, or goes to it if it's open.
    Open(PathBuf),
    /// Makes a new document of a kind at a path, blank, with its sidecar holding a fresh ID, and goes to it (M6 T21):
    /// refused for a path anything's at, a name that isn't the kind's, and a kind with no blank its reading takes.
    /// An undo with nothing left in its history deletes it, its file and its sidecar.
    New { kind: Kind, path: PathBuf },
    /// [`Command::New`] with the sidecar's ID given: what a session records for one, with the ID it drew, so a replay
    /// makes the same sidecar, and what a script names, so its documents can name each other. Refused for an ID a
    /// sidecar under the roots has.
    NewAs { kind: Kind, path: PathBuf, id: AssetId },
    /// Writes the current document.
    Save,
    /// Sends the current document's text to the device on live link.
    Push,
    /// Writes the current document and sends what was written (Cmd+S).
    SaveAndPush,
    /// Writes every document with edits.
    SaveAll,
    /// Takes back the current document's last step (Cmd+Z).
    Undo,
    /// Does again what the last undo took back (Cmd+Shift+Z).
    Redo,
    /// Closes the current document, asking first if that would lose edits.
    Close,
    /// Answers the close's question: saves, then closes.
    SaveAndClose,
    /// Answers the close's question: closes, losing the edits.
    CloseWithoutSaving,
    /// Answers the close's question: keeps the document open.
    CancelClose,
    /// Asks to quit, asking first if that would lose edits.
    Quit,
    /// Answers the quit's question: saves everything, then quits.
    SaveAndQuit,
    /// Answers the quit's question: quits, losing the edits.
    QuitWithoutSaving,
    /// Answers the quit's question: stays.
    CancelQuit,
    /// The file changed on disk under edits: takes the file's text.
    TakeFile,
    /// The file changed on disk under edits: takes the file's text and puts each edit that fits back on top.
    /// A recovered document keeps its conflict unless all edits fit.
    MineOnTop,
    /// The file changed on disk under edits: keeps these, to replace it at the next save.
    KeepMine,
    /// Takes a conflicted tile's bytes from disk, as one undo step.
    TakeTile(AssetId),
    /// Keeps a conflicted tile's local bytes until the next explicit save.
    KeepTile(AssetId),
    /// Takes back the unsaved text an editor that stopped kept in the journal of the document that was at this
    /// path: the document, dirty, or in conflict with a file that moved on since.
    Recover(PathBuf),
    /// Lets go of what the journal kept of the document that was at this path.
    DropRecovered(PathBuf),
    /// Takes back the exact journal offer selected, even among several for one path.
    RecoverOffer(String),
    /// Lets go of just the selected journal offer.
    DropRecoveredOffer(String),
    /// Drops a value typed that the document refused.
    DropTyped,
    /// Shows where a refused typed value belongs.
    ShowTyped,

    /// Starts a gesture on the current document: what follows until [`Command::End`] is one step of undo.
    Begin(String),
    /// Ends every gesture.
    End,
    /// Takes back the gesture under way on the current document, as Escape does a number's typing or a held drag (the
    /// gizmo's, a timeline entry's, a day's, curve's or sequencer's key, a camera key's target, the key light's dial).
    Cancel,
    /// Sets a property of the current document, as RON spelled as typed.
    SetProperty { path: String, value: String },
    /// Turns an `Option` of the current document on or off.
    SetOption { path: String, on: bool },
    /// Picks an enum's variant in the current document.
    PickVariant { path: String, variant: String },
    /// Adds an entry, made from its type, to a list of the current document.
    AddEntry(String),
    /// Adds an entry to a zone's list with IDs, called `id` (M6 T8a): what a session records for an
    /// `AddEntry` there, with the ID it drew, so a replay makes the same entry. Refused if the zone has it.
    AddEntryAs { path: String, id: String },
    /// Removes an entry from a list of the current document.
    RemoveEntry(String),

    /// Selects a move of the timeline by name.
    SelectMove(String),
    /// Selects an entry on the timeline, or nothing.
    Select(Option<EntryRef>),
    /// Puts the timeline's playhead at a tick, and stops it (arrows, Home, End).
    Tick(u32),
    /// Sets a window's ticks.
    SetWindow { entry: EntryRef, from: u32, to: u32 },
    /// Sets an instant's tick.
    SetInstant { entry: EntryRef, at: u32 },
    /// Sets a move's three phases.
    SetPhases { mv: usize, startup: u32, active: u32, recovery: u32 },
    /// Sets one value of an entry, as RON spelled as typed.
    SetValue { entry: EntryRef, path: String, value: String },
    /// Adds an entry to a track of the selected move, at the playhead.
    Add(Track),
    /// Deletes the selected entry (Delete, Backspace).
    Delete,
    /// Puts the selected window's start at the playhead (`[`).
    StartAtPlayhead,
    /// Puts the selected window's end just past the playhead (`]`).
    EndAtPlayhead,
    /// Moves the selected entry by whole ticks (Alt+arrows).
    Nudge(i64),
    /// Plays the selected move from the playhead (Space).
    Play,
    /// Stops playing, where it is (Space).
    Stop,
    /// Plays at a speed: 1, 0.5, 0.25 or 0.1.
    Speed(f32),
    /// Plays over and over.
    Loop(bool),
    /// Shows every track, or only those with entries.
    AllTracks(bool),
    /// Stands the preview's dummy this far away, in metres.
    DummyDistance(f32),
    /// Bends warp windows toward the dummy.
    WarpToDummy(bool),
    /// Looks at the preview from a side, the front or the top.
    View(Facing),
    /// Draws the preview's bones.
    Bones(bool),
    /// Draws the preview's hurtboxes.
    Hurtboxes(bool),

    /// Selects a placement of the current zone by its ID, or nothing.
    SelectPlacement(Option<String>),
    /// Writes the current zone at its document's newest version, with the IDs it reads with (M6 T8a), and saves
    /// it. A zone already there is left as it is.
    MigrateZone,
    /// Selects these objects, in any documents open, in place of what was selected: none selects nothing.
    SelectObjects(Vec<Picked>),
    /// Selects the object of the current zone a ray from `from` toward `toward` picks (M6 T9a), reaching `reach`
    /// of how far along it about it, in place of what was selected, or beside it if `adding` (taking it out if it
    /// was in): what a click on the viewport runs. Picking nothing selects nothing, unless `adding`.
    PickInZone { from: [f32; 3], toward: [f32; 3], reach: f32, adding: bool },
    /// Selects the objects of the current zone a box holds (M6 T9a): every handle of each showing between `from`
    /// and `to`, in normalized device coordinates, of the view `view` projects by (a column-major matrix), in
    /// place of what was selected, or beside it if `adding`. What a Shift-drag on the viewport runs.
    SelectInBox { view: [f32; 16], from: [f32; 2], to: [f32; 2], adding: bool },
    /// Shows the gizmo's handles for moving, turning or scaling (M6 T9b).
    GizmoMode(GizmoMode),
    /// Points the gizmo's move arrows along the zone's axes or the object's own.
    GizmoAxes(Axes),
    /// Sets the steps a drag snaps to: `grid` in metres, `yaw` in degrees, 0 for none.
    Snap { grid: f32, yaw: f32 },
    /// Takes hold of a handle of the gizmo on the current zone's object selected last (M6 T9b), where a ray from
    /// `from` toward `toward` finds it, starting a gesture: what a press on a handle runs. Refused if the object
    /// has no such handle in the gizmo's mode, or the ray can't say where on it.
    Grab { handle: Handle, from: [f32; 3], toward: [f32; 3] },
    /// Drags the handle taken hold of to where a ray from `from` toward `toward` points, snapped: what each frame
    /// of a drag runs. [`Command::End`] lets go.
    DragTo { from: [f32; 3], toward: [f32; 3] },
    /// Puts each object of the current zone selected on the zone's colliders straight below it, as one step: a
    /// placement or an instance leaving its own colliders out of the ray (M6 T9b).
    SnapToGround,
    /// Copies each entry of the current zone selected, as one step, and selects the copies: each takes a fresh ID
    /// or name, and a placement's colliders are copied with it (M6 T9b).
    Duplicate,
    /// [`Command::Duplicate`] with the IDs given, in order, for the copies of entries with IDs: what a session
    /// records for a duplicate, with the IDs it drew, so a replay makes the same copies.
    DuplicateAs(Vec<String>),
    /// Takes out each entry of the current zone selected, and the colliders only they name, as one step.
    DeleteObjects,
    /// Draws the current zone's navmesh, as the editor's last cook made it, over the viewport (M6 T11), or not.
    ShowNavigation(bool),
    /// Draws the current zone's colliders, as their document reads now, over the viewport (M6 T11), or not.
    ShowColliders(bool),
    /// Marks where each spawner, checkpoint and patrol point the last cook refused stands (M6 T11), or not.
    ShowRefusals(bool),
    /// Marks and picks the objects of the current zone's layer `layer`, as the zone names it (M6 T8b), or not: a
    /// hidden layer's objects are still listed, edited and cooked. Refused for a layer the zone doesn't name or
    /// that isn't open.
    ShowLayer { layer: String, shown: bool },
    /// Moves each entry of the current zone selected to its layer named, as the zone names it, or to the zone's own
    /// lists with `None`, as one step of both documents, keeping its ID and the names of its colliders (M6 T8b).
    /// Refused for a layer the zone doesn't name or that isn't open, an entry a layer can't hold (only placements,
    /// instances and lights) and a version 1 zone.
    MoveToLayer(Option<String>),
    /// Puts a new placement of the prefab `prefab`, an assembly by its sidecar's ID, in the current zone where a ray
    /// from `from` toward `toward` first meets the zone's colliders (on a top there; off a side, at its foot), or
    /// its origin's level (y = 0) if it meets none, with its x and z on the gizmo's grid, as one step, and selects
    /// it alone (M6 T10): what a drag from the browser ends in. Refused if nothing under the roots is that
    /// assembly, if the ray meets neither, meets an underside or starts inside a collider, or if the point on the
    /// grid has no top under it.
    PlaceAt { prefab: AssetId, from: [f32; 3], toward: [f32; 3] },
    /// [`Command::PlaceAt`] with the placement's ID given: what a session records for one, with the ID it drew, so a
    /// replay makes the same placement. Refused if the zone has the ID.
    PlaceAtAs { prefab: AssetId, from: [f32; 3], toward: [f32; 3], id: String },
    /// Lists in the browser every source that uses the asset `id` (M6 T10, [`crate::browse::where_used`]): those
    /// whose text names it and those the cook's index says reach it. A row that's a document the editor edits
    /// opens it with a click; any other is listed only.
    WhereUsed(AssetId),
    /// Goes to a field of a document, as the document's RON spells its path, opening the document if it isn't
    /// open: Properties marks the field's row. What a problem's row runs (M6 T6).
    SelectField(Picked),
    /// Sets the property at `path` under each selected object, as RON spelled as typed: one step of undo
    /// however many documents that touches.
    SetShared { path: String, value: String },
    /// Puts the current timeline's playhead at a frame of 60 a second.
    Scrub(u32),
    /// Plays the current timeline.
    PlayTimeline,
    /// Pauses the current timeline.
    PauseTimeline,
    /// Moves a key of the current timeline to start at a frame of 60 a second (M6 T16a): its time alone, or a
    /// span's two ends together. Refused onto or past a neighbour in its lane ([`crate::sequence`]).
    MoveKey { key: KeyRef, to: u32 },
    /// Adds a key to a lane of the current timeline at frame `at`, the pane's playhead: the value the lane holds
    /// there, or for a lane of named things (a face's preset, a cue, a play's row, a hold and its people, a
    /// subtitle's Fluent key), `name`.
    AddKey { lane: Lane, name: Option<String>, at: u32 },
    /// Removes a key of the current timeline: from the focus lane, its camera key's focus.
    RemoveKey(KeyRef),
    /// Plays the current timeline in the fight of a scenario that stands in a zone and lists it, by the scenario's
    /// name (M6 T16b): the first such is the one a timeline plays in until another is picked. Refused for one that
    /// doesn't list it.
    TimelineFight(String),
    /// Hands the view over the current timeline's stage to the pilot, starting from the camera key on the playhead's
    /// frame, or from the one the camera lane holds there (`sequence::pilot_start`), or gives it back to the
    /// timeline's camera (M6 T16b). A drag on the viewport turns the pilot, a
    /// scroll moves it nearer, and nothing of the document changes.
    PilotCamera(bool),
    /// Writes `view`, the pilot's, into the current timeline's camera lane at frame `at`, the playhead's (M6 T16b):
    /// the key on that frame takes its eye, look-at and field of view, keeping its roll, ease and focus, or a key
    /// is added there holding the lane's. One step of undo.
    KeyFromView { view: View, at: u32 },
    /// Draws safe frames over the viewport (M6 T16b): a wide 16:9's, a phone's 19.5:9 and a tablet's 4:3, each with
    /// its title-safe inset. egui's, over the pane: no stage's frame holds them.
    SafeFrames(bool),
    /// Previews the current screen at an aspect.
    Aspect(Aspect),
    /// Previews the current screen in a language: `en` or `ja`.
    Language(String),
    /// Has a path of the current screen read a value, in the preview only.
    StandIn { path: String, value: StandIn },
    /// Shows the look-dev stage from one of its shots (M6 T15a).
    LookShot(LookShot),
    /// Shows the look-dev stage at a quality tier, once its renderer is built off the frame.
    LookTier(TierId),
    /// Shows the look-dev stage at an hour of its day: hours since midnight, below 24.
    LookHour(f32),
    /// Shows the look-dev stage on the day or light rigs as saved (A) or as edited (B).
    Compare(Side),
    /// Scrubs the weather pane (M6 Y8) to an hour of the plan's day 0: hours since midnight, below 24. The stage
    /// shows the plan's states there as a played day eases them, and the shares an arrival at that hour re-warms
    /// (Y2's six game hours from dry), not a played clock's.
    WeatherScrub(f32),
    /// Shows the weather pane's stage from one of the look-dev shots.
    WeatherShot(LookShot),
    /// Shows the weather pane's stage at a quality tier, once its renderer is built off the frame.
    WeatherTier(TierId),
    /// Turns eye adaptation's preview on the weather pane's stage on or off (M6 V4): off, as by default, the stage
    /// shows what a capture does; on, it runs eye adaptation where the tier has it and the pane prints its reading.
    WeatherAdaptation(bool),
    /// Stands the weather pane in a weather region or an atmosphere volume of the zone it follows, by name, or
    /// nowhere in particular: a region's state rules there, and a volume's look lies over the town.
    WeatherStand(Option<String>),
    /// Picks an explicit kind even when a weather region and an atmosphere volume share a name.
    WeatherStandAt { kind: crate::weather::StandKind, name: String },
    /// Sets how many seconds of world time the weather pane's day lasts, which a change's seconds are measured in.
    WeatherDay(f32),
    /// Picks the weather library's state by its name, on the weather pane: the one whose numbers and partial day it
    /// edits, and which the stage shows all day while no zone's plan names the library. Refused for a name the
    /// library hasn't, and with no library.
    WeatherState(String),
    /// Adds a weather region to the current zone's plan, a sphere of 4 m about `at`, with a state of its library:
    /// one step of undo. Refused for a name it has, and with no plan.
    AddWeatherRegion { name: String, state: String, at: [f32; 3] },
    /// Shows the viewport in one of the water's debug views (M6 H7), by its name, or `off`: the renderer's
    /// `r.debug_view`, as a capture's `--debug-view` sets it. Refused for any other view.
    WaterView(String),
    /// Marks the current zone's rivers over the viewport as the editor's last cook read them (M6 H7): their
    /// stretches, falls and spray and mist sites, or not.
    ShowRivers(bool),
    /// Gives the current zone's water body `body` a reflection probe of its own at `at` (M6 H7): the one the cook
    /// would place over it, moved there with its box, added to the zone's probes and named by the body, as one step,
    /// then selected, so its handle moves it. Refused for a body that names one, the sea, and a name the zone's
    /// probes have.
    PlaceWaterProbe { body: String, at: [f32; 3] },
    /// Shows a cell's plan in the foliage pane (M6 G7), drawn from the set the last cook made of it, by its `[x, z]`
    /// on the zone's grid; or the first cell the cook has, as while it has none there.
    FoliageCell(Option<[i32; 2]>),
    /// What the viewport shows of the foliage pane's cell (M6 G2c): every plant at a level (`LOD0` to `LOD3`, each kind
    /// at its last at most), or by distance with `None`, and the trees' canopy proxies in their cards' place, as the
    /// cascades cast them. A preview, no step of undo. Refused for a level past 3.
    FoliageView { level: Option<u8>, proxies: bool },
    /// Strokes a kind of the current foliage document, or the current zone's (M6 T13b), across the ground (M6 G7):
    /// a capsule `from` and `to` in X and Z, `radius` metres wide, setting the kind to `density` of what its rules
    /// place there (255 as they place, 0 none). One step of undo across the document and every tile it touches; a
    /// cell with no tile gets one, beside the document. The zone's grid is the cook's, so it needs a cook of the zone
    /// naming the document. A kind its grass places (M6 G8) has the terrain's cover stroked instead, on the layer it
    /// grows on: `density` is the cover's, every grass on that layer follows it, and the zone needs a terrain. One
    /// that paints nothing says why in a notice.
    FoliageStroke { kind: String, from: [f32; 2], to: [f32; 2], radius: f32, density: u8 },
    /// Adds a rule to the current foliage document placing `kind` on its first layer, at one plant a hundred square
    /// metres and 2 m apart: one step of undo. Refused for a name a rule, grass or wall stroke has, or a kind it
    /// hasn't.
    AddFoliageRule { name: String, kind: String },
    /// Hangs vines of `kind` on a steep face (M6 G10): a brush from `from` to `to`, looking `toward` the face, a
    /// vine every `spacing` metres where a cast meets a face at least 60° from level, written into the current
    /// foliage document's `walls` as the stroke `name`: one step of undo. The faces are the last cook's colliders,
    /// as the cook of the zone naming the document holds them: unsaved collider edits aren't met, nor are terrain
    /// cliffs (the height field isn't a collider: G11's, a follow-up), and a face that moves leaves its vines where
    /// they hung: paint again. Refused for a name a stroke, rule or grass has, a kind the document hasn't or a rule
    /// or grass places, or a stroke that meets no steep face (a ceiling isn't one).
    FoliageWall { name: String, kind: String, from: [f32; 3], to: [f32; 3], toward: [f32; 3], spacing: f32 },
    /// Strokes an edit over the current terrain document's tiles, or the current zone's terrain's (M6 W14, T13b):
    /// raise, lower, smooth, flatten, paint a layer, a hole, navigation, tint or cover
    /// (`sapphire_zone::terrain::edit::Edit`), over a disc about `centre` in X and Z of `radius` metres, at
    /// `strength` (0 to 1) easing over `falloff` of the radius from its rim. One step of undo across every tile it
    /// changes, shared edges in both.
    TerrainEdit {
        edit: sapphire_zone::terrain::edit::Edit,
        centre: [f32; 2],
        radius: f32,
        strength: f32,
        falloff: f32,
    },
    /// Writes a tile for each of the current terrain document's cells that has none (M6 W14), flat at `height`
    /// metres on layer `layer`, beside the document with its sidecar, and names them in its `tiles`: one step of
    /// undo. The zone naming the terrain must be open, for its grid.
    TerrainTiles { height: f32, layer: u8 },
    /// Takes up the brush on the current zone's viewport (M6 T13b, [`crate::brush`]), painting what `Some` says over
    /// the zone's terrain or with its foliage document, which it opens if they aren't open; or, with `None`, puts it
    /// down, leaving the viewport's clicks to picking and the gizmo. Refused for numbers a brush can't have (a hole
    /// or navigation brush under half strength among them), and for a zone that names no terrain (or no foliage) to
    /// paint. A stroke under way ends first.
    Brush(Option<crate::brush::BrushSettings>),
    /// Starts a stroke of the brush where a ray from `from` toward `toward` meets the zone's terrain, or its level
    /// (y = 0) off the terrain, with a dab there, a pen pressing at `pressure` (1 for a mouse): what a press on the
    /// viewport runs while the brush is up. The stroke is one step of undo across every document it writes.
    BrushDown { from: [f32; 3], toward: [f32; 3], pressure: f32 },
    /// Carries the stroke under way to where a ray meets the ground, with a dab there if the point has gone a quarter
    /// of the radius from the last one: what each frame of a drag runs.
    BrushTo { from: [f32; 3], toward: [f32; 3], pressure: f32 },
    /// Ends the stroke under way, with a dab where it last went if that wasn't dabbed and is half the spacing on
    /// from the last dab: its step is whole, and the document it painted is saved with its tiles, so its cook
    /// remakes the zone's terrain field and navigation, or its foliage, from what it painted.
    BrushUp,
    /// Cancels the stroke under way (Escape mid-stroke): what it wrote since its step began is taken back, with no
    /// step of undo, and nothing is saved.
    BrushCancel,
    /// Plays the documents in the viewport, by a script of the game's if one's named, or by the keys.
    PlayInViewport(Option<String>),
    /// Stops what the viewport plays.
    StopViewport,
    /// Starts the game on a zone or a scenario, as a child process with no window, in place of any playing: the link
    /// goes to it, and every save goes to it while it plays (M6 T19).
    PlayInGame(GameTarget),
    /// Stops the game playing, and puts the link back where it was.
    StopGame,
    /// Picks a cue or a bus in the audio pane (M6 T18), whose slot then shows it: a cue's document opens and is the
    /// current one, as the browser's row opens it; a bus stays picked until the current document changes.
    SelectAudio(AudioPick),
    /// Plays the cue picked in the audio pane once, on the audition's mixer, as the cook has it (M6 U12a).
    AuditionPlay,
    /// Ends everything the audition plays, the music too.
    AuditionStop,
    /// Starts the cue picked twenty times in one frame, from its tree as loaded and a seed of its own, and lists
    /// what each start picked. It ends every other voice first (another cue's, a stinger, a line), the music aside.
    AuditionFire,
    /// Sets a parameter of the audition's frame, by name, which the cue's curves and blends follow live.
    AuditionParameter { name: String, value: f32 },
    /// Plays a score the cook has, by its document's path, at a phase.
    AuditionMusic { score: PathBuf, phase: String },
    /// Asks for a snapshot of the audition's mix by name from the next frame on, or stops asking (M6 U12b): the
    /// mix desk's toggle, as the game asks for `pause`.
    AuditionSnapshot { name: String, on: bool },
    /// Starts the cue picked `count` times in one frame under a quality tier's voice caps (M6 U12b), as a storm of
    /// hits asks: what the mix desk's "what's playing" then lists is what the game's mixer keeps.
    AuditionStorm { count: u16, tier: String },
    /// Shows a part of the graph pane's graph (M6 T17b): the machines opened to reach it, outermost first, or none
    /// for the layers, as a double-click on a node and the breadcrumb do.
    GraphScope(Vec<String>),
    /// Adds a transition to a machine of the graph pane's graph, from a state (or `*`) to a state, at the end of
    /// its list, with a condition that never holds, as a wire drawn on the canvas does.
    GraphConnect { machine: String, from: String, to: String },
    /// Removes transitions of a machine of the graph pane's graph, by their places in its list, as one step.
    GraphDisconnect { machine: String, transitions: Vec<usize> },
    /// Sends a transition of the graph pane's graph to another state, keeping its condition and its place, as a
    /// wire pulled onto another state does.
    GraphRewire { machine: String, transition: usize, to: String },
    /// Moves a transition of the graph pane's graph one place among its state's: `by` is -1 (earlier) or 1
    /// (later), and anything else is refused.
    GraphReorder { machine: String, transition: usize, by: i32 },
    /// Puts nodes of the graph pane's graph where they're given in its layout, by their paths, as one step: what a
    /// drag on the canvas lands.
    GraphMove(Vec<(String, [f32; 2])>),
    /// Takes the places of nodes the graph no longer has out of its layout.
    GraphDropStale,
    /// Plays an effect of the current library in the effects pane (M6 T14), by name, from the playhead.
    PickEffect(String),
    /// Puts the effects pane's playhead at a tick of the fixed step, 60 a second, and stops it: the stage steps
    /// again from the effect's start when that's earlier than it was.
    EffectTime(u32),
    /// Plays the effect on its loop from the playhead, or stops it there.
    PlayEffect(bool),
    /// Sets the effects pane's loop: ticks, at least 1, at most a minute's.
    EffectLoop(u32),
    /// Shows the effects pane's stage from one of the look-dev shots.
    EffectsShot(LookShot),
    /// Shows the effects pane's stage at a quality tier, with its effects' budget, once its renderer is built off the
    /// frame.
    EffectsTier(TierId),
    /// Plays the effect on the paving beside the character or at a blade's hit.
    EffectsPlace(Place),
    /// Moves key `key` of the current library's curve at `curve` (a property path, as
    /// `effects[0].emitters[1].size`) to time `at`, 0 to 1, with `value`, one number or a colour's three: what each
    /// frame of a drag in the curve widget runs. Refused past a neighbour ([`crate::effects::Keys::moved`]).
    MoveCurveKey { curve: String, key: usize, at: f32, value: Vec<f32> },
    /// Adds a key to the curve at `curve` at time `at`, with the value it has there: refused past 8 keys, at a
    /// time outside 0 to 1, and on a curve with no keys (nothing to shape it by).
    AddCurveKey { curve: String, at: f32 },
    /// Takes key `key` out of the curve at `curve`: refused for its last.
    RemoveCurveKey { curve: String, key: usize },
    /// Plays the current library in a fight (M6 T14): the arena's, on the game's `script`, in the game a
    /// [`Command::PlayInGame`] starts unless one plays, which takes the library's text as edited by live tuning.
    /// Refused for a text that doesn't read, and while a game plays a zone, which has no fight.
    FireInFight(String),

    /// Opens a pane, or shows it if it's a tab away.
    OpenPane(Pane),
    /// Closes a pane.
    ClosePane(Pane),
    /// Splits the tile `of` is in, with `pane` as its second half, moved from wherever it was.
    Split { pane: Pane, of: Pane, direction: LinearDir },
    /// Points live link at another device: an address and port.
    Link(String),
    /// Sets a cvar on the device.
    Cvar { name: String, value: String },
    /// Follows what the device's character playing the graph of this file name is doing, or none (M6 A9).
    WatchGraph(Option<String>),
    /// Pins a parameter of the graph of this file name on the device, presentation only (M6 A9).
    OverrideGraph { graph: String, parameter: String, value: f32 },
    /// Lets every parameter of the graph of this file name on the device read what it reads again.
    ClearOverrides(String),
    /// Follows the device's audio, its counters, bus meters and voices, for the mix desk to show beside the
    /// audition's, or stops (M6 U12b).
    WatchDeviceAudio(bool),
    /// Draws passes of the interface with no input, at a size in points, a tenth of a second apart on its clock as
    /// a window at rest repaints, then more while a save's cook is on its way, until it lands: a script's only
    /// way to draw, which a headless walk times an idle stretch by (M6 T12). While a handle is held or a brush
    /// stroke is under way, the pointer's button is held down off the window, as a window's drag holds it, so a
    /// pass doesn't let go of either. A window draws its own, and refuses it.
    Idle { passes: u32, width: u32, height: u32 },
}

impl Command {
    /// Reads one command as a script writes it: `Undo`, `Tick(12)`, `SetProperty(path: "a.b", value: "2")`.
    pub fn parse(text: &str) -> Result<Self, String> {
        ron::from_str(text.trim()).map_err(|error| error.to_string())
    }

    /// The command as a script writes it, a path that isn't UTF-8 as near as text can say it.
    #[must_use]
    pub fn to_text(&self) -> String {
        ron::to_string(self).unwrap_or_else(|_| {
            // Only such a path refuses to be written.
            let mut said = self.clone();
            for named in said.paths_mut() {
                *named = PathBuf::from(named.to_string_lossy().into_owned());
            }
            ron::to_string(&said).expect("a command is plain data")
        })
    }

    /// Makes the relative paths it names start from `folder`: a script's, of commands or of Luau (M6 T20).
    pub fn name_from(&mut self, folder: &Path) {
        for named in self.paths_mut() {
            if named.is_relative() {
                *named = folder.join(&*named);
            }
        }
    }

    /// The documents it names by their paths: what a script's folder is the start of.
    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::Open(path)
            | Self::Recover(path)
            | Self::DropRecovered(path)
            | Self::New { path, .. }
            | Self::NewAs { path, .. } => vec![path],
            Self::SelectObjects(picked) => picked.iter_mut().map(|picked| &mut picked.document).collect(),
            Self::SelectField(picked) => vec![&mut picked.document],
            Self::PlayInGame(
                GameTarget::Scenario { keep: Some(path), .. } | GameTarget::Record { keep: path, .. },
            ) => vec![path],
            Self::SelectAudio(AudioPick::Cue(path)) | Self::AuditionMusic { score: path, .. } => vec![path],
            _ => Vec::new(),
        }
    }

    /// Its name: what the registry knows it by.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Open(_) => "Open",
            Self::New { .. } => "New",
            Self::NewAs { .. } => "NewAs",
            Self::Save => "Save",
            Self::Push => "Push",
            Self::SaveAndPush => "SaveAndPush",
            Self::SaveAll => "SaveAll",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::Close => "Close",
            Self::SaveAndClose => "SaveAndClose",
            Self::CloseWithoutSaving => "CloseWithoutSaving",
            Self::CancelClose => "CancelClose",
            Self::Quit => "Quit",
            Self::SaveAndQuit => "SaveAndQuit",
            Self::QuitWithoutSaving => "QuitWithoutSaving",
            Self::CancelQuit => "CancelQuit",
            Self::TakeFile => "TakeFile",
            Self::MineOnTop => "MineOnTop",
            Self::KeepMine => "KeepMine",
            Self::TakeTile(_) => "TakeTile",
            Self::KeepTile(_) => "KeepTile",
            Self::Recover(_) => "Recover",
            Self::DropRecovered(_) => "DropRecovered",
            Self::RecoverOffer(_) => "RecoverOffer",
            Self::DropRecoveredOffer(_) => "DropRecoveredOffer",
            Self::DropTyped => "DropTyped",
            Self::ShowTyped => "ShowTyped",
            Self::Begin(_) => "Begin",
            Self::End => "End",
            Self::Cancel => "Cancel",
            Self::SetProperty { .. } => "SetProperty",
            Self::SetOption { .. } => "SetOption",
            Self::PickVariant { .. } => "PickVariant",
            Self::AddEntry(_) => "AddEntry",
            Self::AddEntryAs { .. } => "AddEntryAs",
            Self::RemoveEntry(_) => "RemoveEntry",
            Self::SelectMove(_) => "SelectMove",
            Self::Select(_) => "Select",
            Self::Tick(_) => "Tick",
            Self::SetWindow { .. } => "SetWindow",
            Self::SetInstant { .. } => "SetInstant",
            Self::SetPhases { .. } => "SetPhases",
            Self::SetValue { .. } => "SetValue",
            Self::Add(_) => "Add",
            Self::Delete => "Delete",
            Self::StartAtPlayhead => "StartAtPlayhead",
            Self::EndAtPlayhead => "EndAtPlayhead",
            Self::Nudge(_) => "Nudge",
            Self::Play => "Play",
            Self::Stop => "Stop",
            Self::Speed(_) => "Speed",
            Self::Loop(_) => "Loop",
            Self::AllTracks(_) => "AllTracks",
            Self::DummyDistance(_) => "DummyDistance",
            Self::WarpToDummy(_) => "WarpToDummy",
            Self::View(_) => "View",
            Self::Bones(_) => "Bones",
            Self::Hurtboxes(_) => "Hurtboxes",
            Self::SelectPlacement(_) => "SelectPlacement",
            Self::MigrateZone => "MigrateZone",
            Self::SelectObjects(_) => "SelectObjects",
            Self::PickInZone { .. } => "PickInZone",
            Self::SelectInBox { .. } => "SelectInBox",
            Self::GizmoMode(_) => "GizmoMode",
            Self::GizmoAxes(_) => "GizmoAxes",
            Self::Snap { .. } => "Snap",
            Self::Grab { .. } => "Grab",
            Self::DragTo { .. } => "DragTo",
            Self::SnapToGround => "SnapToGround",
            Self::Duplicate => "Duplicate",
            Self::DuplicateAs(_) => "DuplicateAs",
            Self::DeleteObjects => "DeleteObjects",
            Self::ShowNavigation(_) => "ShowNavigation",
            Self::ShowColliders(_) => "ShowColliders",
            Self::ShowRefusals(_) => "ShowRefusals",
            Self::ShowLayer { .. } => "ShowLayer",
            Self::MoveToLayer(_) => "MoveToLayer",
            Self::PlaceAt { .. } => "PlaceAt",
            Self::PlaceAtAs { .. } => "PlaceAtAs",
            Self::WhereUsed(_) => "WhereUsed",
            Self::SelectField(_) => "SelectField",
            Self::SetShared { .. } => "SetShared",
            Self::Scrub(_) => "Scrub",
            Self::PlayTimeline => "PlayTimeline",
            Self::PauseTimeline => "PauseTimeline",
            Self::MoveKey { .. } => "MoveKey",
            Self::AddKey { .. } => "AddKey",
            Self::RemoveKey(_) => "RemoveKey",
            Self::TimelineFight(_) => "TimelineFight",
            Self::PilotCamera(_) => "PilotCamera",
            Self::KeyFromView { .. } => "KeyFromView",
            Self::SafeFrames(_) => "SafeFrames",
            Self::Aspect(_) => "Aspect",
            Self::Language(_) => "Language",
            Self::StandIn { .. } => "StandIn",
            Self::LookShot(_) => "LookShot",
            Self::LookTier(_) => "LookTier",
            Self::LookHour(_) => "LookHour",
            Self::Compare(_) => "Compare",
            Self::WeatherScrub(_) => "WeatherScrub",
            Self::WeatherShot(_) => "WeatherShot",
            Self::WeatherTier(_) => "WeatherTier",
            Self::WeatherAdaptation(_) => "WeatherAdaptation",
            Self::WeatherStand(_) => "WeatherStand",
            Self::WeatherStandAt { .. } => "WeatherStandAt",
            Self::WeatherDay(_) => "WeatherDay",
            Self::WeatherState(_) => "WeatherState",
            Self::AddWeatherRegion { .. } => "AddWeatherRegion",
            Self::WaterView(_) => "WaterView",
            Self::ShowRivers(_) => "ShowRivers",
            Self::PlaceWaterProbe { .. } => "PlaceWaterProbe",
            Self::FoliageCell(_) => "FoliageCell",
            Self::FoliageView { .. } => "FoliageView",
            Self::FoliageStroke { .. } => "FoliageStroke",
            Self::AddFoliageRule { .. } => "AddFoliageRule",
            Self::FoliageWall { .. } => "FoliageWall",
            Self::TerrainEdit { .. } => "TerrainEdit",
            Self::TerrainTiles { .. } => "TerrainTiles",
            Self::Brush(_) => "Brush",
            Self::BrushDown { .. } => "BrushDown",
            Self::BrushTo { .. } => "BrushTo",
            Self::BrushUp => "BrushUp",
            Self::BrushCancel => "BrushCancel",
            Self::PlayInViewport(_) => "PlayInViewport",
            Self::StopViewport => "StopViewport",
            Self::PlayInGame(_) => "PlayInGame",
            Self::StopGame => "StopGame",
            Self::SelectAudio(_) => "SelectAudio",
            Self::AuditionPlay => "AuditionPlay",
            Self::AuditionStop => "AuditionStop",
            Self::AuditionFire => "AuditionFire",
            Self::AuditionParameter { .. } => "AuditionParameter",
            Self::AuditionMusic { .. } => "AuditionMusic",
            Self::AuditionSnapshot { .. } => "AuditionSnapshot",
            Self::AuditionStorm { .. } => "AuditionStorm",
            Self::GraphScope(_) => "GraphScope",
            Self::GraphConnect { .. } => "GraphConnect",
            Self::GraphDisconnect { .. } => "GraphDisconnect",
            Self::GraphRewire { .. } => "GraphRewire",
            Self::GraphReorder { .. } => "GraphReorder",
            Self::GraphMove(_) => "GraphMove",
            Self::GraphDropStale => "GraphDropStale",
            Self::PickEffect(_) => "PickEffect",
            Self::EffectTime(_) => "EffectTime",
            Self::PlayEffect(_) => "PlayEffect",
            Self::EffectLoop(_) => "EffectLoop",
            Self::EffectsShot(_) => "EffectsShot",
            Self::EffectsTier(_) => "EffectsTier",
            Self::EffectsPlace(_) => "EffectsPlace",
            Self::MoveCurveKey { .. } => "MoveCurveKey",
            Self::AddCurveKey { .. } => "AddCurveKey",
            Self::RemoveCurveKey { .. } => "RemoveCurveKey",
            Self::FireInFight(_) => "FireInFight",
            Self::OpenPane(_) => "OpenPane",
            Self::ClosePane(_) => "ClosePane",
            Self::Split { .. } => "Split",
            Self::Link(_) => "Link",
            Self::Cvar { .. } => "Cvar",
            Self::WatchGraph(_) => "WatchGraph",
            Self::OverrideGraph { .. } => "OverrideGraph",
            Self::ClearOverrides(_) => "ClearOverrides",
            Self::WatchDeviceAudio(_) => "WatchDeviceAudio",
            Self::Idle { .. } => "Idle",
        }
    }
}

/// What the registry knows of a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registered {
    pub name: &'static str,
    /// What it's for.
    pub help: &'static str,
    /// The command spelled out with arguments to fill in, or just its name if it takes none.
    pub template: &'static str,
    /// The key that runs it, if one does, as the palette shows it.
    pub key: Option<&'static str>,
}

impl Registered {
    /// Whether it runs as it is, with no arguments to fill in.
    #[must_use]
    pub fn takes_nothing(&self) -> bool {
        self.template == self.name
    }
}

macro_rules! registry {
    ($($name:literal, $template:literal, $key:expr, $help:literal;)*) => {
        &[$(Registered { name: $name, help: $help, template: $template, key: $key }),*]
    };
}

/// Every command, in the order the palette lists them.
const COMMANDS: &[Registered] = registry! {
    "Open", r#"Open("content/")"#, None, "Opens a document, or goes to it";
    "New", r#"New(kind: Zone, path: "content/zones/new/new.zone.ron")"#, None,
        "Makes a new blank document of a kind, with its sidecar, and opens it";
    "NewAs",
        r#"NewAs(kind: Zone, path: "content/zones/new/new.zone.ron", id: "bd4875b9-430b-47f7-83b3-72e646d71883")"#,
        None, "Makes a new blank document of a kind, its sidecar holding the ID given, and opens it";
    "Save", "Save", None, "Writes the current document";
    "Push", "Push", None, "Sends the current document to the device";
    "SaveAndPush", "SaveAndPush", Some("Cmd+S"), "Writes the current document and sends it to the device";
    "SaveAll", "SaveAll", None, "Writes every document with edits";
    "Undo", "Undo", Some("Cmd+Z"), "Takes back the current document's last step";
    "Redo", "Redo", Some("Cmd+Shift+Z"), "Does again what undo took back";
    "Close", "Close", None, "Closes the current document";
    "SaveAndClose", "SaveAndClose", None, "Saves the document being closed, and closes it";
    "CloseWithoutSaving", "CloseWithoutSaving", None, "Closes the document being closed, losing its edits";
    "CancelClose", "CancelClose", None, "Keeps the document being closed open";
    "Quit", "Quit", None, "Quits, asking first if edits would be lost";
    "SaveAndQuit", "SaveAndQuit", None, "Saves everything, then quits";
    "QuitWithoutSaving", "QuitWithoutSaving", None, "Quits, losing the edits";
    "CancelQuit", "CancelQuit", None, "Stays, after a quit asked";
    "TakeTile", r#"TakeTile("bd4875b9-430b-47f7-83b3-72e646d71883")"#, None, "Takes the tile's bytes from disk";
    "KeepTile", r#"KeepTile("bd4875b9-430b-47f7-83b3-72e646d71883")"#, None, "Keeps local tile bytes for the next save";
    "TakeFile", "TakeFile", None, "Takes the text of a file that changed on disk";
    "MineOnTop", "MineOnTop", None, "Replays edits that fit on the file's text. Recovered edits must all fit";
    "KeepMine", "KeepMine", None, "Keeps the edits, to replace the file at the next save";
    "Recover", r#"Recover("content/")"#, None, "Takes back what an editor that stopped hadn't saved of a document";
    "DropRecovered", r#"DropRecovered("content/")"#, None,
        "Lets go of what an editor that stopped hadn't saved of a document";
    "RecoverOffer", r#"RecoverOffer("key")"#, None, "Takes back one journal offer by its key";
    "DropRecoveredOffer", r#"DropRecoveredOffer("key")"#, None, "Lets go of one journal offer by its key";
    "DropTyped", "DropTyped", None, "Drops a typed value the document refused";
    "ShowTyped", "ShowTyped", None, "Shows where a refused typed value belongs";
    "Begin", r#"Begin("a gesture")"#, None, "Starts a gesture: one step of undo until End";
    "End", "End", None, "Ends the gesture";
    "Cancel", "Cancel", Some("Escape"),
        "Takes back the gesture under way: a number being typed, or a drag of the gizmo, a timeline entry, a day's, \
         curve's or sequencer's key, a camera key's target or the key light's dial";
    "SetProperty", r#"SetProperty(path: "", value: "")"#, None, "Sets a property of the current document";
    "SetOption", r#"SetOption(path: "", on: true)"#, None, "Turns an option on or off";
    "PickVariant", r#"PickVariant(path: "", variant: "")"#, None, "Picks an enum's variant";
    "AddEntry", r#"AddEntry("")"#, None, "Adds an entry to a list";
    "AddEntryAs", r#"AddEntryAs(path: "placements", id: "3fa91c07")"#, None,
        "Adds an entry to a zone's list with the ID given";
    "RemoveEntry", r#"RemoveEntry("")"#, None, "Removes an entry from a list";
    "SelectMove", r#"SelectMove("")"#, None, "Selects a move of the timeline";
    "Select", "Select(Some((mv: 0, track: Hitboxes, index: 0)))", None, "Selects an entry on the timeline";
    "Tick", "Tick(0)", Some("Left, Right, Home, End"), "Puts the playhead at a tick";
    "SetWindow", "SetWindow(entry: (mv: 0, track: Hitboxes, index: 0), from: 0, to: 1)", None,
        "Sets a window's ticks";
    "SetInstant", "SetInstant(entry: (mv: 0, track: Cues, index: 0), at: 0)", None, "Sets an instant's tick";
    "SetPhases", "SetPhases(mv: 0, startup: 1, active: 1, recovery: 1)", None, "Sets a move's phases";
    "SetValue", r#"SetValue(entry: (mv: 0, track: Hitboxes, index: 0), path: "", value: "")"#, None,
        "Sets a value of an entry";
    "Add", "Add(Cues)", None, "Adds an entry to a track at the playhead";
    "Delete", "Delete", Some("Delete, Backspace"), "Deletes the selected entry";
    "StartAtPlayhead", "StartAtPlayhead", Some("["), "Puts the selected window's start at the playhead";
    "EndAtPlayhead", "EndAtPlayhead", Some("]"), "Puts the selected window's end at the playhead";
    "Nudge", "Nudge(1)", Some("Alt+Left, Alt+Right"), "Moves the selected entry by ticks";
    "Play", "Play", Some("Space"), "Plays the move from the playhead";
    "Stop", "Stop", Some("Space"), "Stops playing";
    "Speed", "Speed(1.0)", None, "Plays at a speed";
    "Loop", "Loop(true)", None, "Plays over and over";
    "AllTracks", "AllTracks(true)", None, "Shows every track";
    "DummyDistance", "DummyDistance(1.5)", None, "Stands the dummy this far away";
    "WarpToDummy", "WarpToDummy(true)", None, "Bends warp windows toward the dummy";
    "View", "View(Side)", None, "Looks at the preview from a side, the front or the top";
    "Bones", "Bones(true)", None, "Draws the preview's bones";
    "Hurtboxes", "Hurtboxes(true)", None, "Draws the preview's hurtboxes";
    "SelectPlacement", r#"SelectPlacement(Some("placement-0"))"#, None, "Selects a placement of the zone by its ID";
    "MigrateZone", "MigrateZone", None, "Writes the zone at its newest version, with its IDs, and saves it";
    "SelectObjects", r#"SelectObjects([(document: "content/", path: "")])"#, None,
        "Selects objects by document and path, in any documents open";
    "PickInZone", "PickInZone(from: (0.0, 10.0, 0.0), toward: (0.0, -1.0, 0.0), reach: 0.02, adding: false)", None,
        "Selects the zone's object a ray picks, as a click on the viewport does";
    "SelectInBox",
        "SelectInBox(view: (1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0), from: (-1.0, -1.0), to: (1.0, 1.0), adding: false)",
        None, "Selects the zone's objects a box on the view holds, as a Shift-drag on the viewport does";
    "GizmoMode", "GizmoMode(Turn)", None, "Shows the gizmo's handles for moving, turning or scaling";
    "GizmoAxes", "GizmoAxes(Local)", None, "Points the gizmo's arrows along the zone's axes or the object's own";
    "Snap", "Snap(grid: 0.05, yaw: 1.0)", None, "Sets the grid's and the yaw's steps a drag snaps to, 0 for none";
    "Grab", "Grab(handle: Move(X), from: (0.0, 10.0, 0.0), toward: (0.0, -1.0, 0.0))", None,
        "Takes hold of a handle of the gizmo, as a press on it does";
    "DragTo", "DragTo(from: (0.0, 10.0, 0.0), toward: (0.0, -1.0, 0.0))", None,
        "Drags the handle taken hold of, as a frame of a drag does";
    "SnapToGround", "SnapToGround", None, "Puts what's selected on the zone's colliders below it";
    "Duplicate", "Duplicate", None, "Copies what's selected in the zone, with its colliders";
    "DuplicateAs", r#"DuplicateAs(["3fa91c07"])"#, None, "Copies what's selected in the zone, with the IDs given";
    "DeleteObjects", "DeleteObjects", Some("Delete, Backspace"), "Takes out what's selected in the zone, with the colliders only it names";
    "ShowNavigation", "ShowNavigation(true)", None, "Draws the zone's navmesh as the last cook made it";
    "ShowColliders", "ShowColliders(true)", None, "Draws the zone's colliders as their document reads now";
    "ShowRefusals", "ShowRefusals(true)", None, "Marks each point of the zone the last cook refused";
    "ShowLayer", r#"ShowLayer(layer: "dressing.zonelayer.ron", shown: false)"#, None,
        "Marks and picks a layer of the zone's objects, or not";
    "MoveToLayer", r#"MoveToLayer(Some("dressing.zonelayer.ron"))"#, None,
        "Moves what's selected in the zone to a layer, or to the zone's own lists with None";
    "PlaceAt",
        r#"PlaceAt(prefab: "2c0ce8b4-10c6-4cdd-b546-4249a9601188", from: (0.0, 10.0, 0.0), toward: (0.0, -1.0, 0.0))"#,
        None, "Places a prefab in the zone where a ray meets the ground, as a drag from the browser does";
    "PlaceAtAs",
        r#"PlaceAtAs(prefab: "2c0ce8b4-10c6-4cdd-b546-4249a9601188", from: (0.0, 10.0, 0.0), toward: (0.0, -1.0, 0.0), id: "3fa91c07")"#,
        None, "Places a prefab in the zone where a ray meets the ground, with the ID given";
    "WhereUsed", r#"WhereUsed("2c0ce8b4-10c6-4cdd-b546-4249a9601188")"#, None,
        "Lists every document that uses an asset, in the browser";
    "SelectField", r#"SelectField((document: "content/", path: ""))"#, None,
        "Goes to a field of a document, opening it if it isn't, as a problem's row does";
    "SetShared", r#"SetShared(path: "", value: "")"#, None,
        "Sets a property under every object selected, as one step of undo";
    "Scrub", "Scrub(0)", None, "Puts the timeline's playhead at a frame";
    "PlayTimeline", "PlayTimeline", None, "Plays the timeline";
    "PauseTimeline", "PauseTimeline", None, "Pauses the timeline";
    "MoveKey", "MoveKey(key: (lane: Camera, index: 0), to: 0)", None,
        "Moves a key of the timeline to a frame, as a drag in the sequencer does";
    "AddKey", "AddKey(lane: Camera, name: None, at: 0)", None, "Adds a key to a lane of the timeline at a frame";
    "RemoveKey", "RemoveKey((lane: Camera, index: 0))", None, "Removes a key of the timeline";
    "TimelineFight", r#"TimelineFight("ward-court")"#, None,
        "Plays the timeline in the fight of a zone's scenario that lists it";
    "PilotCamera", "PilotCamera(true)", None, "Flies the view over the timeline from its camera, or gives it back";
    "KeyFromView", "KeyFromView(view: (eye: (0.0, 2.0, 5.0), look_at: (0.0, 1.5, 0.0), fov_degrees: 40.0), at: 0)",
        None, "Keys the pilot's view into the timeline's camera at a frame";
    "SafeFrames", "SafeFrames(true)", None, "Draws safe frames over the viewport";
    "Aspect", "Aspect(Wide)", None, "Previews the screen at an aspect";
    "Language", r#"Language("en")"#, None, "Previews the screen in a language";
    "StandIn", r#"StandIn(path: "", value: Number(0.0))"#, None, "Has a screen's path read a value";
    "LookShot", "LookShot(Face)", None, "Shows the look-dev stage from a shot: the hero, the face or the wide";
    "LookTier", "LookTier(MobileLow)", None, "Shows the look-dev stage at a quality tier";
    "LookHour", "LookHour(18.0)", None, "Shows the look-dev stage at an hour of its day";
    "Compare", "Compare(Saved)", None, "Shows the day or light rigs as saved (A) or as edited (B)";
    "WeatherScrub", "WeatherScrub(13.0)", None, "Scrubs the weather pane to an hour of its day";
    "WeatherShot", "WeatherShot(Wide)", None, "Shows the weather pane's stage from a shot";
    "WeatherTier", "WeatherTier(MobileLow)", None, "Shows the weather pane's stage at a quality tier";
    "WeatherAdaptation", "WeatherAdaptation(true)", None, "Previews eye adaptation on the weather pane's stage";
    "WeatherStand", r#"WeatherStand(Some("drizzle"))"#, None,
        "Stands the weather pane in a weather region or atmosphere volume of the zone, or nowhere";
    "WeatherStandAt", r#"WeatherStandAt(kind: Volume, name: "cave")"#, None,
        "Stands in a named weather region or atmosphere volume of the selected kind";
    "WeatherDay", "WeatherDay(1440.0)", None, "Sets the seconds of world time in the weather pane's day";
    "WeatherState", r#"WeatherState("rain")"#, None,
        "Picks the weather library's state to edit, which the stage shows all day with no plan naming it";
    "AddWeatherRegion", r#"AddWeatherRegion(name: "drizzle", state: "rain", at: (0.0, 0.0, 0.0))"#, None,
        "Adds a weather region to the zone's plan";
    "WaterView", r#"WaterView("water-depth")"#, None, "Shows the viewport in a water view: depth, shore, flow or off";
    "ShowRivers", "ShowRivers(true)", None, "Marks the zone's rivers as the last cook read them";
    "PlaceWaterProbe", r#"PlaceWaterProbe(body: "pond", at: (0.0, 2.0, 0.0))"#, None,
        "Gives a water body a reflection probe of its own, to move";
    "FoliageCell", "FoliageCell(Some((0, 0)))", None, "Shows a cell's cooked plants in the foliage pane";
    "FoliageView", "FoliageView(level: Some(3), proxies: true)", None,
        "Shows the foliage pane's cell on the viewport at a level, or Auto with None, and the trees' proxies or not";
    "FoliageStroke",
        r#"FoliageStroke(kind: "fern", from: (0.0, 0.0), to: (8.0, 0.0), radius: 3.0, density: 0)"#, None,
        "Strokes a kind of the foliage thinner or back toward what its rules place, or the terrain's cover for grass";
    "AddFoliageRule", r#"AddFoliageRule(name: "ferns", kind: "fern")"#, None, "Adds a rule to the foliage";
    "FoliageWall",
        r#"FoliageWall(name: "ivy", kind: "vine", from: (0.0, 3.0, -2.0), to: (0.0, 3.0, 2.0), toward: (1.0, 0.0, 0.0), spacing: 0.6)"#,
        None, "Hangs vines on a steep face of the last cook's colliders: paint again when a face moves";
    "TerrainEdit",
        "TerrainEdit(edit: Raise(1.0), centre: (8.0, 8.0), radius: 4.0, strength: 1.0, falloff: 0.5)", None,
        "Strokes an edit over the terrain's tiles: raise, lower, smooth, flatten, paint, hole, navigation, tint or cover";
    "TerrainTiles", "TerrainTiles(height: 0.0, layer: 0)", None,
        "Writes a flat tile for each of the terrain's cells that has none";
    "Brush", "Brush(Some((paints: Terrain(Raise(0.5)), radius: 4.0, strength: 0.5, falloff: 0.5)))", None,
        "Takes up the brush on the zone's viewport, painting its terrain or its foliage, or puts it down";
    "BrushDown", "BrushDown(from: (0.0, 20.0, 0.0), toward: (0.0, -1.0, 0.0), pressure: 1.0)", None,
        "Starts a stroke of the brush where a ray meets the ground";
    "BrushTo", "BrushTo(from: (2.0, 20.0, 0.0), toward: (0.0, -1.0, 0.0), pressure: 1.0)", None,
        "Carries the brush's stroke to where a ray meets the ground, dabbing every quarter radius";
    "BrushUp", "BrushUp", None, "Ends the brush's stroke, saving what it painted so its cook remakes it";
    "BrushCancel", "BrushCancel", None, "Cancels the brush's stroke, taking back what it painted";
    "PlayInViewport", "PlayInViewport(None)", None, "Plays the documents in the viewport";
    "StopViewport", "StopViewport", None, "Stops what the viewport plays";
    "PlayInGame", r#"PlayInGame(Arena(script: "attempts"))"#, None,
        "Plays a zone or a scenario in the game, which takes every save";
    "StopGame", "StopGame", None, "Stops the game";
    "SelectAudio", r#"SelectAudio(Bus("sfx"))"#, None,
        "Picks a cue (opening it) or a bus in the audio pane, as its row does";
    "AuditionPlay", "AuditionPlay", None, "Plays the cue picked in the audio pane once";
    "AuditionStop", "AuditionStop", None, "Ends what the audio pane's audition plays";
    "AuditionFire", "AuditionFire", None, "Ends what plays but the music, starts the cue picked twenty times and lists what each picked";
    "AuditionParameter", r#"AuditionParameter(name: "rain", value: 0.5)"#, None,
        "Sets a parameter the audition's cues follow";
    "AuditionMusic", r#"AuditionMusic(score: "content/audio/lantern.score.ron", phase: "running")"#, None,
        "Plays a score of the cook's at a phase in the audio pane";
    "AuditionSnapshot", r#"AuditionSnapshot(name: "pause", on: true)"#, None,
        "Asks for a snapshot of the audition's mix by name, or stops";
    "AuditionStorm", r#"AuditionStorm(count: 200, tier: "mobile-low")"#, None,
        "Starts the cue picked many times at once under a tier's voice caps";
    "GraphScope", r#"GraphScope(["locomotion"])"#, None,
        "Shows the layers of the graph pane's graph, or a machine reached through the machines named";
    "GraphConnect", r#"GraphConnect(machine: "locomotion", from: "ground", to: "air")"#, None,
        "Adds a transition between two states of the graph pane's graph, its condition never holding";
    "GraphDisconnect", r#"GraphDisconnect(machine: "locomotion", transitions: [0])"#, None,
        "Removes transitions of the graph pane's graph by their places";
    "GraphRewire", r#"GraphRewire(machine: "locomotion", transition: 0, to: "air")"#, None,
        "Sends a transition of the graph pane's graph to another state, keeping its condition";
    "GraphReorder", r#"GraphReorder(machine: "locomotion", transition: 0, by: -1)"#, None,
        "Moves a transition of the graph pane's graph earlier or later among its state's";
    "GraphMove", r#"GraphMove([("machines[\"locomotion\"].states[\"ground\"]", (0.0, 0.0))])"#, None,
        "Puts nodes of the graph pane's graph where given in its layout";
    "GraphDropStale", "GraphDropStale", None, "Takes places of nodes the graph no longer has out of its layout";
    "PickEffect", r#"PickEffect("hit_spark")"#, None, "Plays an effect of the library in the effects pane";
    "EffectTime", "EffectTime(30)", None, "Puts the effects pane's playhead at a tick, 60 a second";
    "PlayEffect", "PlayEffect(true)", None, "Plays the effect on its loop, or stops it";
    "EffectLoop", "EffectLoop(120)", None, "Sets the effects pane's loop, in ticks";
    "EffectsShot", "EffectsShot(Face)", None, "Shows the effects pane's stage from a look-dev shot";
    "EffectsTier", "EffectsTier(MobileLow)", None, "Shows the effect at a quality tier and its budget";
    "EffectsPlace", "EffectsPlace(Hit)", None, "Plays the effect on the ground or at a blade's hit";
    "MoveCurveKey", r#"MoveCurveKey(curve: "effects[0].emitters[0].size", key: 1, at: 0.25, value: [0.2])"#, None,
        "Moves a key of an effect's curve, as a drag in the curve widget does";
    "AddCurveKey", r#"AddCurveKey(curve: "effects[0].emitters[0].size", at: 0.5)"#, None,
        "Adds a key to an effect's curve, keeping its shape";
    "RemoveCurveKey", r#"RemoveCurveKey(curve: "effects[0].emitters[0].size", key: 1)"#, None,
        "Takes a key out of an effect's curve";
    "FireInFight", r#"FireInFight("attempts")"#, None, "Plays the effects library in the arena's fight in the game";
    "OpenPane", "OpenPane(Viewport)", None, "Opens a pane";
    "ClosePane", "ClosePane(Viewport)", None, "Closes a pane";
    "Split", "Split(pane: Device, of: Preview, direction: Vertical)", None, "Splits a pane's tile with another pane";
    "Link", r#"Link("127.0.0.1:7811")"#, None, "Points live link at a device";
    "Cvar", r#"Cvar(name: "", value: "")"#, None, "Sets a cvar on the device";
    "WatchGraph", r#"WatchGraph(Some("character.animgraph.ron"))"#, None,
        "Follows what a graph plays on the device";
    "OverrideGraph", r#"OverrideGraph(graph: "character.animgraph.ron", parameter: "speed", value: 0.0)"#, None,
        "Pins a graph's parameter on the device, presentation only";
    "ClearOverrides", r#"ClearOverrides("character.animgraph.ron")"#, None,
        "Lets a graph's parameters on the device go";
    "WatchDeviceAudio", "WatchDeviceAudio(true)", None,
        "Follows the device's audio for the mix desk, or stops";
    "Idle", "Idle(passes: 600, width: 1400, height: 900)", None,
        "Draws passes with no input, as a window at rest does: a script's, timed by the editor's counters";
};

/// Every command the editor runs: its name, what it's for, its arguments and its key.
#[derive(Clone, Copy, Debug, Default)]
pub struct CommandRegistry;

impl CommandRegistry {
    /// Every command.
    #[must_use]
    pub const fn all(self) -> &'static [Registered] {
        COMMANDS
    }

    /// The command called `name`.
    #[must_use]
    pub fn get(self, name: &str) -> Option<&'static Registered> {
        COMMANDS.iter().find(|registered| registered.name == name)
    }

    /// The commands whose name or help holds every word of `filter`, ignoring case, in the registry's order.
    pub fn matching(self, filter: &str) -> impl Iterator<Item = &'static Registered> {
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        COMMANDS.iter().filter(move |registered| {
            let said = format!("{} {}", registered.name, registered.help).to_lowercase();
            words.iter().all(|word| said.contains(word.as_str()))
        })
    }
}

/// A list of commands, as a `.commands.ron` file holds it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    /// [`SCRIPT_VERSION`].
    pub version: u32,
    pub commands: Vec<Command>,
}

impl Script {
    #[must_use]
    pub const fn new(commands: Vec<Command>) -> Self {
        Self { version: SCRIPT_VERSION, commands }
    }

    /// Reads a script's text. One of another version, or with anything it doesn't know, is refused.
    pub fn parse(text: &str) -> Result<Self, String> {
        /// Only the version, passing over the rest. It's read first, so a script of a later version is refused as
        /// that, not by the first command or field it has that this editor doesn't know.
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let refuse = |version| {
            format!("a script of version {version}, where this editor reads version {SCRIPT_VERSION}")
        };
        if let Ok(Version { version }) = ron::from_str(text)
            && version != SCRIPT_VERSION
        {
            return Err(refuse(version));
        }
        let script: Self = ron::from_str(text).map_err(|error| error.to_string())?;
        if script.version != SCRIPT_VERSION {
            return Err(refuse(script.version));
        }
        Ok(script)
    }

    /// Reads a script's file, with its relative paths made from its folder.
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let mut script = Self::parse(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        let folder = path.parent().unwrap_or(Path::new(""));
        for command in &mut script.commands {
            command.name_from(folder);
        }
        Ok(script)
    }

    /// The script's text, a command a line.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("(\n    version: {},\n    commands: [\n", self.version);
        for command in &self.commands {
            text.push_str("        ");
            text.push_str(&command.to_text());
            text.push_str(",\n");
        }
        text.push_str("    ],\n)\n");
        text
    }

    /// The script as a file at `path` says it: each path opened from that file's folder where both have a root in
    /// common, so the file and the documents it opens move together. Relative paths are taken from where the editor
    /// runs. A path that would climb out of a linked folder is written whole: from there it leads elsewhere.
    #[must_use]
    pub fn relative_to(&self, path: &Path) -> Self {
        let folder = as_listed(
            path.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new(".")),
        );
        let commands = self
            .commands
            .iter()
            .map(|command| {
                let mut command = command.clone();
                for named in command.paths_mut() {
                    let whole = as_listed(named);
                    let from_folder = relative(&whole, &folder);
                    *named = if tidy(&folder.join(&from_folder)) == whole { from_folder } else { whole };
                }
                command
            })
            .collect();
        Self { version: self.version, commands }
    }
}

/// `path` with each `.` dropped and each `..` taking off the name before it, as a script's paths from its own
/// folder have them (`../../../content/…`): the document set knows a file by one path. After a link, `..` is the
/// folder above the one it leads to, as the system has it.
fn tidy(path: &Path) -> PathBuf {
    let mut tidied = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if tidied.file_name().is_some() => {
                if tidied.is_symlink()
                    && let Ok(led_to) = tidied.canonicalize()
                {
                    tidied = led_to;
                }
                tidied.pop();
            }
            // Nothing's above the root.
            Component::ParentDir if tidied.has_root() => {}
            other => tidied.push(other),
        }
    }
    tidied
}

/// `path` as a look under the roots names the same file, so a row names one file once: absolute, with no `..`.
pub(crate) fn as_listed(path: &Path) -> PathBuf {
    tidy(&std::path::absolute(path).unwrap_or_else(|_| path.to_owned()))
}

/// `path` from `folder`, both absolute, or `path` as it is if they share no root.
fn relative(path: &Path, folder: &Path) -> PathBuf {
    if !path.is_absolute() || !folder.is_absolute() {
        return path.to_owned();
    }
    let (to, from): (Vec<Component<'_>>, Vec<Component<'_>>) =
        (path.components().collect(), folder.components().collect());
    let shared = to.iter().zip(&from).take_while(|(a, b)| a == b).count();
    // Only the root in common (a drive and its root, on Windows): nothing's gained by climbing to it.
    let root = to.iter().take_while(|part| matches!(part, Component::Prefix(_) | Component::RootDir)).count();
    if shared <= root {
        return path.to_owned();
    }
    let mut relative = PathBuf::new();
    for _ in shared..from.len() {
        relative.push("..");
    }
    for part in &to[shared..] {
        relative.push(part.as_os_str());
    }
    relative
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_is_its_own_command() {
        let registry = CommandRegistry;
        for registered in registry.all() {
            let command = Command::parse(registered.template)
                .unwrap_or_else(|why| panic!("{}: {why}", registered.template));
            assert_eq!(command.name(), registered.name);
            assert_eq!(registry.get(registered.name), Some(registered));
            assert_eq!(Command::parse(&command.to_text()), Ok(command));
        }
        let names: std::collections::HashSet<_> =
            registry.all().iter().map(|registered| registered.name).collect();
        assert_eq!(names.len(), registry.all().len(), "a name once");
    }

    #[test]
    fn the_palette_finds_by_any_words() {
        let found: Vec<_> = CommandRegistry.matching("save ALL").map(|registered| registered.name).collect();
        assert_eq!(found, ["SaveAll"]);
        assert_eq!(CommandRegistry.matching("").count(), CommandRegistry.all().len());
    }

    #[test]
    fn a_script_reads_back_what_it_wrote_and_refuses_what_it_doesnt_know() {
        let entry = EntryRef { mv: 0, track: Track::Hitboxes, index: 0 };
        let script = Script::new(vec![
            Command::Open("content/combat/player/player.moves.ron".into()),
            Command::Begin("drag".to_owned()),
            Command::SetWindow { entry, from: 7, to: 13 },
            Command::End,
            Command::StandIn { path: "hp".to_owned(), value: StandIn::Text("a \"b\"".to_owned()) },
            Command::OpenPane(Pane::Viewport),
            Command::Undo,
        ]);
        assert_eq!(Script::parse(&script.to_text()), Ok(script));
        let unknown_field = "(version: 1, commands: [], by: \"me\")";
        assert!(Script::parse(unknown_field).is_err());
        let unknown_command = "(version: 1, commands: [Teleport])";
        assert!(Script::parse(unknown_command).is_err());
        let unknown_argument = "(version: 1, commands: [SetOption(path: \"a\", on: true, why: 1)])";
        assert!(Script::parse(unknown_argument).is_err());
        let later = Script::parse("(version: 2, commands: [])").expect_err("another version");
        assert!(later.contains("version 2"), "{later}");
        // A later script, with what a later editor knows: refused by its version, not its first unknown command.
        let later =
            "(version: 2, commands: [Undo, Teleport(to: (1.0, 2.0)), Open(\"a.zone.ron\")], by: \"me\")";
        let later = Script::parse(later).expect_err("another version");
        assert!(later.contains("a script of version 2"), "{later}");
    }

    /// Every variant of `Command`, as serde's derive lists them: a list a new variant can't be left out of, as the
    /// registry's rows can.
    fn variants() -> &'static [&'static str] {
        struct Listing<'a>(&'a mut Option<&'static [&'static str]>);
        impl<'de> serde::Deserializer<'de> for Listing<'_> {
            type Error = serde::de::value::Error;
            fn deserialize_any<V: serde::de::Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
                Err(serde::de::Error::custom("not an enum"))
            }
            fn deserialize_enum<V: serde::de::Visitor<'de>>(
                self,
                _: &'static str,
                variants: &'static [&'static str],
                _: V,
            ) -> Result<V::Value, Self::Error> {
                *self.0 = Some(variants);
                Err(serde::de::Error::custom("listed"))
            }
            serde::forward_to_deserialize_any! {
                bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
                unit_struct newtype_struct seq tuple tuple_struct map struct identifier ignored_any
            }
        }
        let mut listed = None;
        let _ = Command::deserialize(Listing(&mut listed));
        listed.expect("`Command` is an enum")
    }

    /// The palette offers every command: one without a row would be missing from it, with nothing to say so.
    #[test]
    fn every_command_has_a_row_in_the_registry() {
        let rows: std::collections::BTreeSet<_> =
            CommandRegistry.all().iter().map(|registered| registered.name).collect();
        let variants: std::collections::BTreeSet<_> = variants().iter().copied().collect();
        assert!(variants.len() > 60, "{variants:?}");
        assert_eq!(variants, rows, "a variant of `Command` for each row, and a row for each");
    }

    #[test]
    fn a_recording_names_documents_from_its_own_folder() {
        // Absolute on every OS: a drive's root on Windows.
        let root = std::env::temp_dir();
        let root = root.ancestors().last().expect("a root");
        let repo = root.join("work").join("repo");
        let elsewhere = root.join("elsewhere").join("b.ui.ron");
        let script = Script::new(vec![
            Command::Open(repo.join("content").join("a.zone.ron")),
            Command::Open(elsewhere.clone()),
        ]);
        let written = script.relative_to(&repo.join("target").join("session.commands.ron"));
        assert_eq!(
            written.commands,
            [Command::Open(Path::new("..").join("content").join("a.zone.ron")), Command::Open(elsewhere)]
        );
        // A path given relative is from where the editor runs, as the script's own is.
        let relative = Script::new(vec![Command::Open("relative.moves.ron".into())]);
        let written = relative.relative_to(&Path::new("target").join("session.commands.ron"));
        assert_eq!(written.commands, [Command::Open(Path::new("..").join("relative.moves.ron"))]);
    }

    /// `--record ../out/s.commands.ron` writes beside the working folder, and its paths climb from there.
    #[test]
    fn a_recording_beside_the_working_folder_names_its_documents_from_there() {
        let repo = std::env::temp_dir().join("work").join("repo");
        let script = Script::new(vec![Command::Open(repo.join("content").join("a.zone.ron"))]);
        let written = script.relative_to(&repo.join("..").join("out").join("session.commands.ron"));
        assert_eq!(
            written.commands,
            [Command::Open(Path::new("..").join("repo").join("content").join("a.zone.ron"))]
        );
    }

    /// `..` after a link climbs out of the folder it leads to, not the one that holds it, which has a file of the
    /// same name here: a recording names the first, whether the link is in a document's path or its own.
    #[cfg(unix)]
    #[test]
    fn a_path_that_climbs_out_of_a_linked_folder_leads_where_the_system_has_it() {
        let work = std::env::temp_dir().join(format!("sapphire_editor_climbs_{}", std::process::id()));
        std::fs::create_dir_all(work.join("deep").join("real")).expect("folders");
        let work = work.canonicalize().expect("there");
        std::os::unix::fs::symlink(Path::new("deep").join("real"), work.join("link")).expect("a link");
        let (beside, above) = (work.join("a.moves.ron"), work.join("deep").join("a.moves.ron"));
        for path in [&beside, &above] {
            std::fs::write(path, "").expect("a file");
        }
        let climbs = work.join("link").join("..").join("a.moves.ron");
        let listed = as_listed(&climbs);
        let recorded = |document: &Path, folder: &str| {
            let script = Script::new(vec![Command::Open(document.to_owned())]);
            script.relative_to(&work.join(folder).join("session.commands.ron")).commands.remove(0)
        };
        let from_out = recorded(&climbs, "out");
        let from_link = recorded(&beside, "link");
        let _ = std::fs::remove_dir_all(&work);
        assert_eq!(listed, above);
        assert_eq!(from_out, Command::Open(Path::new("..").join("deep").join("a.moves.ron")));
        assert_eq!(from_link, Command::Open(beside));
        assert_eq!(as_listed(Path::new("/../a.moves.ron")), Path::new("/a.moves.ron"));
    }

    /// A folder's name needn't be UTF-8 on Linux: recording a document there never takes the editor down.
    #[cfg(unix)]
    #[test]
    fn a_command_on_a_path_that_is_not_utf8_still_writes() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/caf\xe9")).join("a.moves.ron");
        assert_eq!(Command::Open(path).to_text(), "Open(\"/caf\u{fffd}/a.moves.ron\")");
    }
}
