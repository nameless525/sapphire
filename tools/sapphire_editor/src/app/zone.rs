//! The zone pane (M3 E5): the current zone document's objects, those selected, and the gizmo on the last object
//! selected in the viewport. A Cmd or Shift click adds a row to the selection or takes it out (M6 T2),
//! and the Properties pane edits what the objects selected share. An object is selected by its keyed path (M6
//! T8a): a placement, an instance, a light or a volume by its ID, which each row shows, anything else by its name,
//! so a selection and a drag stay on it however its list shifts; a version 1 zone has its places' IDs until
//! `MigrateZone` writes them.
//!
//! Every object of the zone (M6 T9a, [`crate::markers`]) is listed by kind, in the order the document has it, as
//! many rows as show and no more built, however many it holds. The viewport marks each through the stage's debug
//! draws, and picks one by a click ([`Command::PickInZone`]) or a box drawn with Shift held
//! ([`Command::SelectInBox`]), through a [`PickIndex`] on the zone's grid. The objects and their index are made
//! from the document once a revision of it ([`ZoneCache`]), and a revision is unique in the process, so a zone
//! closed and opened again, or recovered, is made anew. A selection, a pick or a box makes nothing; but each frame of
//! a drag that moves something sets the document, which is a revision, so a drag makes them once a frame it moves
//! the object, of the same order as the document's own read of each set (T12 prices both).
//!
//! The viewport draws a zone as an editor needs it, each placement on its own ([`crate::viewport`]), and the
//! gizmo on the object selected last (M6 T9b, [`crate::handles`]): its handles to move, turn or scale it in the
//! mode the pane's bar picks ([`Command::GizmoMode`]), its arrows along the zone's axes or its own
//! ([`Command::GizmoAxes`]), snapped to the steps the bar sets ([`Command::Snap`]). A press on a handle takes hold
//! of it ([`Command::Grab`], with the press's ray), each frame the pointer moves drags it ([`Command::DragTo`],
//! with its ray) and the release lets go ([`Command::End`]): one gesture on the document, whose frames each set
//! the numbers the handle changes, so undo takes the whole drag back to the bytes it started from. The commands
//! carry rays, not numbers, so a script drags a handle as a hand does. What the zone's checks refuse stays as it
//! was. A placement that names colliders takes them with it as it moves or turns, so the drag is one step of the
//! zone and its colliders' document, which undo takes back whole. The bar also snaps what's selected to the ground
//! ([`Command::SnapToGround`], [`crate::ground`]), and duplicates ([`Command::Duplicate`]) or deletes
//! ([`Command::DeleteObjects`]) it with its colliders, each one step. Everything else about an object is the
//! Properties pane's.
//!
//! Three toggles on the bar draw more over the zone (M6 T11, [`crate::overlay`]), each off until it's turned on, and
//! reading nothing while it's off: its navmesh as the editor's last cook made it ([`Command::ShowNavigation`]),
//! read from the cook once a cook and said stale while the last cook is refused; its colliders as their document
//! reads now ([`Command::ShowColliders`]), made once a revision of it; and a mark at each spawner, checkpoint and
//! patrol point the last cook refused ([`Command::ShowRefusals`]), listed under the bar with what the cook said.
//!
//! A zone's layers (M6 T8b, [`sapphire_document::zone::layers`]) open with it, and the pane lists the zone's own
//! objects first, then each layer's, each by kind; the viewport draws the zone whole, as a cook reads it. Each layer
//! has a toggle ([`Command::ShowLayer`]) that takes its objects out of the marks and the picks while it's off (the
//! cook doesn't care), and the bar moves what's selected to a layer or back to the zone's own lists
//! ([`Command::MoveToLayer`]), as one step of both documents. An object is selected in the document it's in, so an
//! edit of it lands there; the objects and their index are made once a revision of the zone or any layer of it.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use egui::{RichText, Ui};
use sapphire_assets::AssetId;
use sapphire_colliders::ColliderDocument;
use sapphire_document::{
    Document, DocumentSet, Kind, ObjectId, PropertyPath, Step, StepId, spans, walk, write,
};
use sapphire_math::{Mat4, Vec2, Vec3};
use sapphire_reflect::Versioned;
use sapphire_time::Stopwatch;
use sapphire_zone::{IdList, ZoneDocument, ZoneLayer};

use super::{Editor, Notice, selection};
use crate::commands::Command;
use crate::gizmo::{Gizmo, Ray, ViewCamera};
use crate::ground::Ground;
use crate::handles::{Axes, Drag, GizmoMode, Grip, Handle, Number, Steps};
use crate::markers::{ObjectKind, ZoneObjects};
use crate::overlay::{ColliderShapes, NavOutline, RefusalMark, Shown, ZoneOverlay};
use crate::pick::{Pick, PickIndex, Visits};
use crate::viewport::{ZoneMarks, ZoneShown};
use sapphire_document::zone::Held;

/// What a drag rounds a position to at first, in metres: the grid's step until the bar sets another.
pub const SNAP: f32 = 0.05;

/// How far about the pointer a click picks, in points.
const CLICK_REACH: f32 = 16.0;

/// How far the pointer must go with Shift held before it's a box rather than a click, in points.
const BOX_START: f32 = 4.0;

/// What's made of a zone's documents once a revision of any of them: its objects, the index they're picked by and
/// where each is by its document and path.
#[derive(Debug)]
pub(super) struct ZoneCache {
    document: AssetId,
    /// The revisions of the zone's document and each layer of it open, and the layers hidden: what it's made of.
    made_of: (Vec<(AssetId, u64)>, Vec<AssetId>),
    /// The zone with each layer's lists after its own, as a cook reads it, while a layer is open: what the viewport
    /// draws, and what a grip reads an object from, by its keyed path. `None` with none open, when the zone's own
    /// value is all of it and is borrowed, not copied ([`Self::whole`]).
    whole: Option<Arc<ZoneDocument>>,
    /// Every object of the zone and its layers, and the document each is in.
    all: ZoneObjects,
    owners: Vec<AssetId>,
    /// Those of them in no hidden layer: what the viewport marks and a pick finds. `shown` says where each is among
    /// `all`.
    objects: Arc<ZoneObjects>,
    shown: Vec<usize>,
    index: PickIndex,
    by_path: HashMap<(AssetId, PropertyPath), usize>,
    /// Each layer the zone names, as it names it, and its document, if it's open.
    layers: Layers,
    /// The pane's rows.
    rows: Vec<Row>,
    /// What making the index visited.
    built: Visits,
    /// Where the exits are among the objects: each is marked over its door, so a trigger that moves moves them.
    exits: Vec<usize>,
}

/// Each layer a zone names, as it names it, and its document, if it's open.
type Layers = Vec<(String, Option<AssetId>)>;

/// Entries of a zone's documents, each document's keyed paths together.
type Entries = Vec<(AssetId, Vec<PropertyPath>)>;

/// The revisions of zone `zone`'s document and each layer of it open, and each layer it names: what a
/// [`ZoneCache`] is made of. `None` if it isn't a zone.
fn made_of(documents: &DocumentSet, zone: AssetId) -> Option<(Vec<(AssetId, u64)>, Layers)> {
    let document = documents.get::<ZoneDocument>(zone)?;
    let layers: Layers = sapphire_document::zone::layers_of(documents, zone)
        .into_iter()
        .map(|(named, _, open)| (named, open))
        .collect();
    let mut revisions = vec![(zone, document.revision())];
    revisions.extend(layers.iter().filter_map(|(_, open)| {
        let open = (*open)?;
        Some((open, documents.get::<ZoneLayer>(open)?.revision()))
    }));
    Some((revisions, layers))
}

impl ZoneCache {
    fn of(
        documents: &DocumentSet,
        made_of: (Vec<(AssetId, u64)>, Vec<AssetId>),
        layers: Layers,
    ) -> Option<Self> {
        let (revisions, hidden) = &made_of;
        let document = revisions.first()?.0;
        let own = documents.get::<ZoneDocument>(document)?.last_good()?;
        // Use positions in the combined lists. During repair a layer and its zone can share an ID.
        let mut held = HashMap::new();
        let mut whole: Option<ZoneDocument> = None;
        for &(layer, _) in &revisions[1..] {
            let Some(value) = documents.get::<ZoneLayer>(layer).and_then(Document::last_good) else {
                continue;
            };
            let whole = whole.get_or_insert_with(|| own.clone());
            for (kind, count) in [
                (ObjectKind::Placement, value.placements.len()),
                (ObjectKind::Instance, value.instances.len()),
                (ObjectKind::Light, value.lights.len()),
            ] {
                let start = kind.entries(whole);
                held.extend((start..start + count).map(|index| ((kind, index), layer)));
            }
            whole.placements.extend(value.placements.iter().cloned());
            whole.instances.extend(value.instances.iter().cloned());
            whole.lights.extend(value.lights.iter().cloned());
        }
        let all = ZoneObjects::of(whole.as_ref().unwrap_or(own));
        let owners: Vec<AssetId> = (all.objects.iter())
            .map(|object| held.get(&(object.kind, object.index)).copied().unwrap_or(document))
            .collect();
        let shown: Vec<usize> = (0..all.objects.len()).filter(|at| !hidden.contains(&owners[*at])).collect();
        let objects = ZoneObjects {
            objects: shown.iter().map(|at| all.objects[*at].clone()).collect(),
            cell_size: all.cell_size,
        };
        let (index, built) = PickIndex::build(&objects);
        let by_path = (all.objects.iter().zip(&owners).enumerate())
            .map(|(at, (object, owner))| ((*owner, object.path.clone()), at))
            .collect();
        let rows = rows(&all, &owners, document, &layers);
        let exits = (all.objects.iter().enumerate())
            .filter(|(_, object)| object.kind == ObjectKind::Exit)
            .map(|(at, _)| at)
            .collect();
        Some(Self {
            document,
            made_of,
            whole: whole.map(Arc::new),
            all,
            owners,
            objects: Arc::new(objects),
            shown,
            index,
            by_path,
            layers,
            rows,
            built,
            exits,
        })
    }

    /// Follows an edit that moved the entry whose object is at `path` of the zone's own document, and nothing
    /// else, to revision `revision` of `zone` (M6 T12): its objects (an entry's part, as a probe's box, is one of its
    /// own, and an exit stands over its door) are made again and their handles moved in the index, the rest kept,
    /// the list's rows and the paths as they were. Says how many objects and handles it made, or `None`, with
    /// nothing changed, if the edit did more than move them, or a layer of the zone is open (the zone whole is a
    /// copy then, which this doesn't follow), which only making it all anew answers for.
    fn moved(&mut self, revision: u64, zone: &ZoneDocument, path: &PropertyPath) -> Option<(usize, usize)> {
        if self.whole.is_some() || self.made_of.0.len() != 1 || self.shown.len() != self.all.objects.len() {
            return None;
        }
        let document = self.document;
        let found = &self.all.objects[*self.by_path.get(&(document, path.clone()))?];
        let (list, key) = (found.kind.list(), found.key.clone());
        let mut places: Vec<usize> = (ObjectKind::ALL.into_iter())
            .filter(|kind| kind.list() == list)
            .filter_map(|kind| self.by_path.get(&(document, crate::markers::keyed(kind, &key))).copied())
            .collect();
        if list == ObjectKind::Trigger.list() {
            places.extend(&self.exits);
        }
        places.sort_unstable();
        places.dedup();
        if !self.all.remake(zone, &places) {
            return None;
        }
        // With no layer open, every object is marked, each where it is among them all.
        let objects = Arc::make_mut(&mut self.objects);
        let mut handles = 0;
        for &place in &places {
            objects.objects[place] = self.all.objects[place].clone();
            // As many handles as before, which `remake` holds to, so each moves.
            handles += self.index.moved(place, &objects.objects[place].handles)?;
        }
        self.made_of.0[0].1 = revision;
        Some((places.len(), handles))
    }

    /// Where the objects of `selection` in this zone are among all its objects, sorted.
    fn selected_all(&self, selection: &[ObjectId]) -> Vec<usize> {
        let mut selected: Vec<usize> = selection
            .iter()
            .filter_map(|object| self.by_path.get(&(object.document, object.path.clone())).copied())
            .collect();
        selected.sort_unstable();
        selected.dedup();
        selected
    }

    /// Where the objects of `selection` in this zone are among those it marks, sorted.
    fn selected(&self, selection: &[ObjectId]) -> Vec<usize> {
        let all = self.selected_all(selection);
        all.into_iter().filter_map(|at| self.shown.binary_search(&at).ok()).collect()
    }

    /// Whether `document` is this zone's, or a layer of it open.
    fn holds(&self, document: AssetId) -> bool {
        self.made_of.0.iter().any(|(id, _)| *id == document)
    }

    /// The zone whole, as a cook reads it: the lists of the layers open after its own, or its own value, borrowed
    /// from `documents`, with none open.
    fn whole<'a>(&'a self, documents: &'a DocumentSet) -> Option<&'a ZoneDocument> {
        match &self.whole {
            Some(whole) => Some(whole),
            None => documents.get::<ZoneDocument>(self.document)?.last_good(),
        }
    }

    /// The object the gizmo is on: the one of `selection` in this zone selected last that has a place to take
    /// hold of, with what it has, read from the zone whole.
    fn gripped(&self, documents: &DocumentSet, selection: &[ObjectId]) -> Option<Gripped> {
        let whole = self.whole(documents)?;
        selection.iter().rev().find_map(|object| {
            let found = &self.all.objects[*self.by_path.get(&(object.document, object.path.clone()))?];
            let grip = Grip::of(whole, found)?;
            Some(Gripped { kind: found.kind, grip, document: object.document, path: found.path.clone() })
        })
    }

    /// The object of `shown`, those marked, at `at`, as the editor selects it.
    fn shown_object(&self, at: usize) -> ObjectId {
        let at = self.shown[at];
        ObjectId { document: self.owners[at], path: self.all.objects[at].path.clone() }
    }
}

/// The object the gizmo is on, what it has to take hold of, and the document it's in.
#[derive(Clone, Debug)]
struct Gripped {
    kind: ObjectKind,
    grip: Grip,
    document: AssetId,
    /// The object's path, as its document has it.
    path: PropertyPath,
}

/// The pane's state: what the gizmo shows and snaps to, what the pointer's doing to it, and what's made of the
/// zone. What's selected is the editor's selection.
#[derive(Debug, Default)]
pub(super) struct ZonePanel {
    mode: GizmoMode,
    axes: Axes,
    steps: Steps,
    /// The handle held, as [`Command::Grab`] took it.
    drag: Option<HandleDrag>,
    /// The handle the pointer pressed, and where it last asked to drag it to: the interface's share of a drag,
    /// until the release.
    held: Option<(Handle, egui::Pos2)>,
    /// A drag taken back while its press is still down: the rest of the press is the gizmo's, and does nothing.
    taken_back: bool,
    /// The handle under the pointer.
    hot: Option<Handle>,
    /// Where a box being drawn started, and where the pointer is now, in the pane.
    boxing: Option<(egui::Pos2, egui::Pos2)>,
    cache: Option<ZoneCache>,
    /// Which of the overlays are on (M6 T11).
    pub(super) shown: Shown,
    /// The current zone's navmesh, as the cook of a generation had it, while it's on.
    navigation: Option<NavigationRead>,
    /// The current zone's colliders, as a revision of their document has them, while they're on.
    colliders: Option<CollidersRead>,
    /// The marks of what the last cook refused of the current zone, after so many cooks had ended, while they're on.
    refused: Option<RefusedRead>,
    /// The layers whose objects aren't marked or picked (M6 T8b), by their documents.
    hidden: Vec<AssetId>,
    /// The layers the current zone names that were tried and wouldn't open (M6 T8b), by the zone and as it names
    /// them: not tried again every frame, only once the zone names another.
    unopened: (Option<AssetId>, Vec<String>),
    /// The newest step each open zone's family (the zone and its open layers, M6 T8b) and each open foliage
    /// document's (it and its open tiles, M6 G7) held when [`Editor::settle_history`] last looked: a step newer than
    /// it is one taken since.
    seen: HashMap<AssetId, StepId>,
    /// No marks, handed to the viewport while there are none, so a frame makes no new list.
    no_marks: Arc<Vec<RefusalMark>>,
    /// How many refusals' labels the viewport pane painted over its image in its last pass.
    labels_painted: usize,
    /// What's been made of zones since the editor started, counted (M6 T12).
    pub(super) made: Made,
    /// The zone a drag's frames last moved, from the revision the first started at to the last's (M6 T12).
    dragged: Option<(AssetId, u64, u64)>,
}

/// What the pane has made of zones, counted since the editor started (M6 T12): objects, the handles put in an index,
/// the list's rows, and the rows a pass built, those that showed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Made {
    pub(super) objects: u64,
    pub(super) handles: u64,
    pub(super) rows: u64,
    pub(super) rows_shown: u64,
    /// The keyed steps' looks the document's own sets of drag frames made (`walk::key_steps`): a frame's share that
    /// isn't the editor's.
    pub(super) set_key_steps: u64,
}

/// How many of the last cook's refusals the zone pane lists under its bar.
const REFUSAL_ROWS: usize = 3;

/// A zone's navmesh, read from a cook: `None` if the cook has the zone with no navigation, or why it can't be read.
#[derive(Debug)]
struct NavigationRead {
    zone: AssetId,
    generation: u64,
    outline: Result<Option<Arc<NavOutline>>, String>,
}

/// A zone's colliders, as the zone names them and a revision of their document has them: `None` if the zone names
/// none, or why they can't be opened or don't cook. A read that found none or failed to open them is looked for
/// again only when the zone names others, or once a look at the content tree (the set's own, every few seconds)
/// finds what it names, so no frame or edit of the zone looks of its own; one that found them is cooked again only
/// once a revision of theirs.
#[derive(Debug)]
struct CollidersRead {
    zone: AssetId,
    /// The colliders the zone named, by their ID.
    named: Option<AssetId>,
    /// How many looks at the content tree the set had made when this was read.
    scans: u64,
    /// The colliders' document and the revision of it read, where one was opened.
    document: Option<(AssetId, u64)>,
    shapes: Result<Option<Arc<ColliderShapes>>, String>,
}

/// What a cook refused of a zone, where it stands.
#[derive(Debug)]
struct RefusedRead {
    zone: AssetId,
    cooks: u64,
    marks: Arc<Vec<RefusalMark>>,
}

/// A handle taken hold of.
#[derive(Clone, Debug)]
struct HandleDrag {
    zone: AssetId,
    /// The document what it's on is in: the zone's, or a layer's.
    document: AssetId,
    drag: Drag,
    /// What its steps are called in the history.
    label: String,
    /// The zone and its colliders at the grab, which each frame's colliders are written from.
    held: Option<Arc<Held>>,
    /// The object it moves, by its path.
    object: PropertyPath,
}

impl ZonePanel {
    /// Lets the layers of `zone` that wouldn't open be tried again (M6 T8b): what opening the zone again does.
    pub(super) fn forget_unopened(&mut self, zone: AssetId) {
        if self.unopened.0 == Some(zone) {
            self.unopened = (None, Vec::new());
        }
    }

    /// A drag the viewport lost its zone or its camera under: ended as [`Command::End`] ends one, so its step
    /// closes where it is, rather than left open for the next edit of anything to join.
    fn lost_view(&mut self, asked: &mut Vec<Command>) {
        if self.held.take().is_some() || self.drag.is_some() {
            asked.push(Command::End);
        }
        self.boxing = None;
    }

    /// Follows a drag's frame that moved the object at `path` of `zone`'s own document and nothing else (M6 T12):
    /// only its objects are made again, and their handles moved in the index, rather than the zone's every object
    /// and handle. A frame that did more, or in a layer's document, or a cache of another zone, of a zone with a
    /// layer open, or of any revision but `from`, the one the frame's edit started from, is left to
    /// [`Self::follow`], which makes them all: an edit between the cache's revision and `from` (an undo while the
    /// handle is held) would be skipped otherwise.
    fn moved(
        &mut self,
        documents: &DocumentSet,
        (zone, held): (AssetId, AssetId),
        from: u64,
        path: &PropertyPath,
    ) {
        if held != zone {
            return;
        }
        let Some(document) = documents.get::<ZoneDocument>(zone) else { return };
        let Some(value) = document.value() else { return };
        let Some(cache) = self.cache.as_mut().filter(|cache| cache.document == zone) else { return };
        if cache.made_of.0 != [(zone, from)] || from == document.revision() {
            return;
        }
        if let Some((objects, handles)) = cache.moved(document.revision(), value, path) {
            self.made.objects += objects as u64;
            self.made.handles += handles as u64;
        }
    }

    /// The path of the entry at `path` of `document`, `zone`'s own or a layer's, with its entry by its place in the
    /// zone whole's list, from the objects as of revision `revision` of `document` (M6 T12): what a drag's frame
    /// looks its entry up by, through no list. The zone's own entries come first in the zone whole, so for its own
    /// document it's the entry's place in its own list too. `None` if the objects aren't of that revision, or `path`
    /// isn't an object's entry.
    fn plain(
        &self,
        zone: AssetId,
        document: AssetId,
        revision: u64,
        path: &PropertyPath,
    ) -> Option<PropertyPath> {
        let cache = (self.cache.as_ref())
            .filter(|cache| cache.document == zone && cache.made_of.0.contains(&(document, revision)))?;
        let object = &cache.all.objects[*cache.by_path.get(&(document, path.clone()))?];
        let (list, last) = path.split_last()?;
        matches!(last, Step::Key(_)).then(|| list.join(Step::Index(object.index)))
    }

    /// Whether `document` went from revision `then` to `now` by drag frames alone, each following the last (M6
    /// T12): they moved numbers, and took no entry away.
    pub(super) fn only_dragged(&self, document: AssetId, then: u64, now: u64) -> bool {
        // Revisions only grow, so one between the chain's first and last is one of its frames.
        self.dragged.is_some_and(|(dragged, first, last)| dragged == document && first <= then && now == last)
    }

    /// Whether a handle is held, of any zone.
    pub(super) const fn holding(&self) -> bool {
        self.drag.is_some()
    }

    /// The document the handle held is in, the zone's or a layer's, if one is held: what a drag's frame edits.
    pub(super) fn drag_document(&self) -> Option<AssetId> {
        self.drag.as_ref().map(|drag| drag.document)
    }

    /// Whether a handle of `zone` is held: a drag's frames are each a revision, and what's checked of the whole zone
    /// waits for it to be let go (M6 T12).
    pub(super) fn dragging(&self, zone: AssetId) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.zone == zone)
    }

    /// Makes the objects and their index again if `zone`'s document or a layer of it has another revision since,
    /// or another layer is hidden, or it's another zone.
    fn follow(&mut self, documents: &DocumentSet, zone: Option<AssetId>) {
        let Some((revisions, layers)) = zone.and_then(|zone| made_of(documents, zone)) else {
            self.cache = None;
            return;
        };
        let hidden: Vec<AssetId> = (self.hidden.iter())
            .copied()
            .filter(|id| layers.iter().any(|(_, open)| *open == Some(*id)))
            .collect();
        let made_of = (revisions, hidden);
        if self.cache.as_ref().is_some_and(|cache| cache.made_of == made_of) {
            return;
        }
        self.cache = ZoneCache::of(documents, made_of, layers);
        if let Some(cache) = &self.cache {
            self.made.objects += cache.all.objects.len() as u64;
            self.made.handles += cache.built.handles as u64;
            self.made.rows += cache.rows.len() as u64;
        }
    }

    /// The gizmo's object in `zone`, of `documents`, from `selection`.
    fn gripped(&self, documents: &DocumentSet, zone: AssetId, selection: &[ObjectId]) -> Option<Gripped> {
        documents.get::<ZoneDocument>(zone)?.value()?;
        self.cache.as_ref().filter(|cache| cache.document == zone)?.gripped(documents, selection)
    }

    /// The gizmo on `gripped`, as `camera` sees it, with the handle under the pointer or held lit.
    fn gizmo_of(&self, gripped: &Gripped, camera: &ViewCamera) -> Gizmo {
        let hot = self
            .drag
            .as_ref()
            .map(|drag| drag.drag.handle)
            .or(self.held.map(|(handle, _)| handle))
            .or(self.hot);
        Gizmo { hot, ..Gizmo::of(&gripped.grip, self.mode, self.axes, camera) }
    }

    /// The pointer's share of the viewport, before the view takes what's left: a press on a handle takes hold of
    /// it, which drags it until the press ends; a Shift-drag draws a box, which selects what it holds; a click
    /// elsewhere picks what's under it. What it does is commands, in `asked`, for the editor to run once the
    /// viewport has drawn. Says whether it took the pointer.
    #[allow(
        clippy::too_many_arguments,
        reason = "the viewport's pointer and camera, and what the editor holds"
    )]
    fn pointer(
        &mut self,
        documents: &DocumentSet,
        zone: Option<AssetId>,
        selection: &[ObjectId],
        response: &egui::Response,
        camera: Option<&ViewCamera>,
        rect: egui::Rect,
        asked: &mut Vec<Command>,
    ) -> bool {
        self.hot = None;
        let (Some(zone), Some(camera)) = (zone, camera) else {
            self.lost_view(asked);
            return false;
        };
        if documents.get::<ZoneDocument>(zone).is_none() {
            return false;
        }
        let pointer = response.ctx.input(|input| input.pointer.clone());
        let modifiers = response.ctx.input(|input| input.modifiers);
        if self.taken_back {
            self.taken_back = pointer.primary_down();
            return true;
        }
        // A press on a window, menu or popup lying over the viewport is that one's, as a brush's is.
        let on_view = |at: &egui::Pos2| crate::viewport::uncovered(response, *at);
        let pressed = pointer.press_origin().filter(|_| pointer.primary_pressed()).filter(on_view);
        if let Some(taken) = self.draw_box(&pointer, pressed, modifiers, camera, rect, asked) {
            return taken;
        }
        let gizmo = self.gripped(documents, zone, selection).map(|gripped| self.gizmo_of(&gripped, camera));
        if self.held.is_none()
            && let Some(gizmo) = &gizmo
            && let Some(at) = pressed
            && let Some(handle) = gizmo.pick(camera, rect, at)
        {
            let ray = camera.ray(at, rect);
            asked.push(Command::Grab {
                handle,
                from: ray.origin.to_array(),
                toward: ray.direction.to_array(),
            });
            self.held = Some((handle, at));
            return true;
        }
        let Some((handle, sent)) = self.held else {
            self.hot = (pointer.hover_pos().filter(on_view))
                .zip(gizmo.as_ref())
                .and_then(|(at, gizmo)| gizmo.pick(camera, rect, at));
            if self.hot.is_none() {
                click_to_pick(response, modifiers, camera, rect, asked);
            }
            return false;
        };
        // A press the editor didn't take (the grab was refused) is no drag.
        if self.drag.is_none() && !asked.iter().any(|command| matches!(command, Command::Grab { .. })) {
            self.held = None;
            return false;
        }
        // A frame where it hasn't moved asks nothing, unless an undo or a save ended its gesture under it: then the
        // rest of the drag is a step of its own.
        let in_gesture = (self.drag.as_ref())
            .and_then(|drag| documents.file(drag.document))
            .is_some_and(|file| file.in_gesture());
        if let Some(at) = response.ctx.input(crate::input::drag_position)
            && (at != sent || (pointer.primary_down() && !in_gesture))
        {
            let ray = camera.ray(at, rect);
            asked.push(Command::DragTo { from: ray.origin.to_array(), toward: ray.direction.to_array() });
            self.held = Some((handle, at));
        }
        if !pointer.primary_down() {
            asked.push(Command::End);
            self.held = None;
        }
        true
    }

    /// A box drawn with Shift held from a press in the pane, until its release selects what it holds (beside what's
    /// selected with Cmd held too): `Some` whether it took the pointer while one's under way, `None` otherwise. A
    /// release before the pointer's gone [`BOX_START`] leaves it to the click. `pressed` is where the pass's press on
    /// the viewport was, if there was one.
    fn draw_box(
        &mut self,
        pointer: &egui::PointerState,
        pressed: Option<egui::Pos2>,
        modifiers: egui::Modifiers,
        camera: &ViewCamera,
        rect: egui::Rect,
        asked: &mut Vec<Command>,
    ) -> Option<bool> {
        if self.held.is_none()
            && self.boxing.is_none()
            && modifiers.shift
            && let Some(at) = pressed
        {
            self.boxing = Some((at, at));
        }
        let (from, _) = self.boxing?;
        let now = pointer.interact_pos().or_else(|| pointer.hover_pos()).unwrap_or(from);
        let drawn = from.distance(now) >= BOX_START;
        if pointer.primary_down() {
            self.boxing = Some((from, now));
            return Some(drawn);
        }
        self.boxing = None;
        if !drawn {
            return None;
        }
        let (from, to) = (ViewCamera::ndc(from, rect), ViewCamera::ndc(now, rect));
        asked.push(Command::SelectInBox {
            view: camera.view_projection().to_cols_array(),
            from: from.to_array(),
            to: to.to_array(),
            adding: modifiers.command,
        });
        Some(true)
    }

    /// The box being drawn, if one's far enough along to be one.
    pub(super) fn drawn_box(&self) -> Option<egui::Rect> {
        let (from, to) = self.boxing?;
        (from.distance(to) >= BOX_START).then(|| egui::Rect::from_two_pos(from, to))
    }

    /// Lets go of the handle held: the drag's gesture has ended, or been taken back.
    pub(super) fn let_go(&mut self) {
        self.drag = None;
    }

    /// Lets go of the handle held as its drag is taken back (Escape): the rest of the press, if the pointer still
    /// holds it, neither drags nor turns the view, as the sequencer's target does.
    pub(super) fn take_back(&mut self) {
        self.taken_back = self.held.take().is_some();
        self.drag = None;
    }
}

/// A click off the gizmo and not a box's end picks what's under it, beside what's selected with Cmd or Shift
/// held.
fn click_to_pick(
    response: &egui::Response,
    modifiers: egui::Modifiers,
    camera: &ViewCamera,
    rect: egui::Rect,
    asked: &mut Vec<Command>,
) {
    let (true, Some(at)) = (response.clicked(), response.interact_pointer_pos()) else { return };
    let ray = camera.ray(at, rect);
    asked.push(Command::PickInZone {
        from: ray.origin.to_array(),
        toward: ray.direction.to_array(),
        reach: camera.reach(at, rect, CLICK_REACH),
        adding: modifiers.command || modifiers.shift,
    });
}

/// What the viewport shows of `current`, if it's a zone that's read, with the gizmo on the object of `selection`
/// selected last and its objects marked, those in `selection` as selected.
pub(super) fn zone_shown<'a>(
    documents: &'a DocumentSet,
    panel: &'a ZonePanel,
    current: Option<AssetId>,
    selection: &[ObjectId],
    camera: Option<&ViewCamera>,
) -> Option<ZoneShown<'a>> {
    let id = current?;
    let file = documents.get::<ZoneDocument>(id)?;
    let stem = Kind::Zone.stem(documents.path(id)?)?;
    let gizmo = camera.and_then(|camera| {
        let gripped = panel.gripped(documents, id, selection)?;
        Some(panel.gizmo_of(&gripped, camera))
    });
    let cache = panel.cache.as_ref().filter(|cache| cache.document == id);
    let marks = cache
        .map(|cache| ZoneMarks { objects: Arc::clone(&cache.objects), selected: cache.selected(selection) });
    // The zone whole, its layers' lists after its own, as a cook reads it, and the zone's revision while that's
    // all of it (M6 T12): with a layer open, no one revision says it's the same.
    let (document, revision) = match cache {
        Some(cache) => (cache.whole(documents)?, cache.whole.is_none().then(|| file.revision())),
        None => (file.last_good()?, Some(file.revision())),
    };
    // Its terrain's open tiles, which a stroke opens as it reaches them (M6 W14c).
    let tiles = document
        .terrain
        .map_or_else(Vec::new, |terrain| crate::terrain::open_tiles_shown(documents, terrain));
    let overlay = panel.overlay(id);
    Some(ZoneShown {
        id,
        stem,
        document,
        revision,
        gizmo,
        brush: None,
        marks,
        overlay,
        tiles,
        stroking: false,
    })
}

impl ZonePanel {
    /// What's on over zone `zone`, as last read: what the viewport draws.
    fn overlay(&self, zone: AssetId) -> ZoneOverlay {
        let navigation = (self.navigation.as_ref())
            .filter(|read| read.zone == zone)
            .and_then(|read| read.outline.as_ref().ok()?.clone());
        let colliders = (self.colliders.as_ref())
            .filter(|read| read.zone == zone)
            .and_then(|read| read.shapes.as_ref().ok()?.clone());
        let refused = (self.refused.as_ref())
            .filter(|read| read.zone == zone)
            .map_or_else(|| Arc::clone(&self.no_marks), |read| Arc::clone(&read.marks));
        ZoneOverlay { navigation, colliders, refused, rivers: None }
    }
}

/// Puts each of `more` that `members` doesn't hold yet at its end, in order, once. Through a set, so a foliage
/// document's thousand tiles cost comparisons by the thousand rather than one a pair (M6 G7's leftovers): the top bar
/// asks for a history's members several times a frame, and Save's list once.
pub(super) fn push_new<T: Ord + Copy>(members: &mut Vec<T>, more: impl IntoIterator<Item = T>) {
    let mut held: BTreeSet<T> = members.iter().copied().collect();
    members.extend(more.into_iter().filter(|member| held.insert(*member)));
}

/// A ray a command carries, or `None` if it isn't numbers.
pub(super) fn ray_of(from: [f32; 3], toward: [f32; 3]) -> Option<Ray> {
    let (origin, direction) = (Vec3::from(from), Vec3::from(toward));
    (origin.is_finite() && direction.is_finite())
        .then(|| direction.try_normalize())
        .flatten()
        .map(|direction| Ray { origin, direction })
}

/// The number at `path` of `zone`, if it's one.
fn number_at(zone: &ZoneDocument, path: &PropertyPath) -> Option<f32> {
    walk::get(zone, path).ok()?.try_downcast_ref::<f32>().copied()
}

impl Editor {
    /// The zone `id` is, is a layer of (M6 T8b) or names as its terrain or its foliage (M6 T13b), then each layer of it
    /// open, then its terrain and its foliage document if they're open: the documents that keep one history, so an
    /// undo from the zone reaches a stroke of the brush on its viewport. `[id]` for any other document.
    pub(super) fn family_of(&self, id: AssetId) -> Vec<AssetId> {
        let id = self.zone_naming(id).unwrap_or(id);
        let Some(zone) = sapphire_document::zone::zone_of(&self.documents, id) else { return vec![id] };
        let layers = sapphire_document::zone::layers_of(&self.documents, zone);
        let painted = [self.open_terrain_of(zone), self.open_foliage_of(zone)];
        std::iter::once(zone)
            .chain(layers.into_iter().filter_map(|(_, _, open)| open))
            .chain(painted.into_iter().flatten())
            .collect()
    }

    /// The terrain document zone `zone` names, if it's open (M6 T13b).
    pub(super) fn open_terrain_of(&self, zone: AssetId) -> Option<AssetId> {
        let document = self.documents.get::<ZoneDocument>(zone)?;
        let terrain = document.value().or_else(|| document.last_good())?.terrain?;
        self.documents.get::<sapphire_zone::TerrainDocument>(terrain).map(|_| terrain)
    }

    /// The terrain and the foliage document zone `zone` names that the author opened (M6 T13b): in its family, but
    /// they stay open when it closes.
    pub(super) fn painted_by_hand(&self, zone: AssetId) -> Vec<AssetId> {
        [self.open_terrain_of(zone), self.open_foliage_of(zone)]
            .into_iter()
            .flatten()
            .filter(|document| self.by_hand.contains(document))
            .collect()
    }

    /// The foliage document zone `zone` names, if it's open (M6 T13b).
    pub(super) fn open_foliage_of(&self, zone: AssetId) -> Option<AssetId> {
        let document = self.documents.get::<ZoneDocument>(zone)?;
        let foliage = document.value().or_else(|| document.last_good())?.foliage?;
        self.documents.get::<sapphire_zone::FoliageDocument>(foliage).map(|_| foliage)
    }

    /// The open zone that names document `id` as its terrain or its foliage, if one does (M6 T13b).
    pub(super) fn zone_naming(&self, id: AssetId) -> Option<AssetId> {
        self.documents
            .ids()
            .find(|zone| self.open_terrain_of(*zone) == Some(id) || self.open_foliage_of(*zone) == Some(id))
    }

    /// The documents that keep one history with `id`: its zone's family ([`Self::family_of`], M6 T8b), and each
    /// member's open foliage tiles (M6 G7), since a stroke into tiles a foliage document names already is a step of
    /// the tiles alone. A tile's are those of the open foliage or terrain document naming it (M6 W14), as recovery
    /// can leave a tile current. `[id]` for a document that shares its history with none.
    pub(super) fn history_members(&self, id: AssetId) -> Vec<AssetId> {
        let id = self.tile_owner(id).unwrap_or(id);
        let mut members = self.family_of(id);
        let tiles: Vec<AssetId> = members.iter().flat_map(|member| self.owned_tiles(*member)).collect();
        push_new(&mut members, tiles);
        members
    }

    /// The document whose step an undo (or, `redo`, a redo) from `id` takes, as things stand: `id` itself, unless
    /// it shares its history ([`Self::history_members`]: a zone or a layer of one with layers open, M6 T8b; a
    /// foliage document or its tile with tiles open, M6 G7), when it's whichever member has the newest step to undo
    /// (the oldest to redo). What the top bar names and enables its buttons by;
    /// [`Self::history_of`] is what an undo or a redo goes by.
    pub(super) fn history_target(&self, id: AssetId, redo: bool) -> AssetId {
        // A gesture under way that has changed its document is the newest step there is, though it has no ID yet:
        // an undo ends it and takes it back.
        if !redo && let Some(moving) = self.moving_member(id) {
            return moving;
        }
        let steps = self.history_members(id).into_iter().filter_map(|document| {
            let file = self.documents.file(document)?;
            Some((if redo { file.redo_id() } else { file.undo_id() }?, document))
        });
        let chosen = if redo { steps.min() } else { steps.max() };
        chosen.map_or(id, |(_, document)| document)
    }

    /// The member of `id`'s history with a gesture under way that has changed it, if one has.
    fn moving_member(&self, id: AssetId) -> Option<AssetId> {
        self.history_members(id).into_iter().find(|document| {
            self.documents.file(*document).is_some_and(|file| {
                file.in_gesture() && file.undo_id().is_none() && file.undo_label().is_some()
            })
        })
    }

    /// What Undo and Redo would take from the current document, as the top bar names them: the family's newest
    /// step and oldest undone (M6 T8b). Mid-gesture, Undo names the gesture, which it ends and takes back, and
    /// Redo nothing, since the gesture's step lets go of every redo.
    #[must_use]
    pub fn history_labels(&self) -> (Option<String>, Option<String>) {
        let Some(id) = self.current else { return (None, None) };
        let label = |redo: bool| {
            let file = self.documents.file(self.history_target(id, redo))?;
            if redo { file.redo_label() } else { file.undo_label() }.map(ToOwned::to_owned)
        };
        let redo = if self.moving_member(id).is_some() { None } else { label(true) };
        let undo = label(false).or_else(|| {
            let target = self.history_target(id, false);
            let name = self.documents.path(target)?.file_name()?.to_string_lossy();
            self.was_made(target).then(|| format!("Delete {name} and its sidecar (cannot redo)"))
        });
        (undo, redo)
    }

    /// [`Self::history_target`], a gesture under way ended first and its step settled into the family's history
    /// ([`Self::settle_history`]), so an undo mid-drag takes the drag back, wherever it went.
    pub(super) fn history_of(&mut self, id: AssetId, redo: bool) -> AssetId {
        if self.history_members(id).len() < 2 {
            return id;
        }
        self.documents.end_gesture();
        self.settle_history();
        self.history_target(id, redo)
    }

    /// Keeps each open zone and its open layers one history (M6 T8b), and each open foliage document and its open tiles
    /// (M6 G7), the members of [`Self::history_members`]: a step any of them has taken since this last looked, a step
    /// no member has held before, lets go of every other member's redo at once, as a new step lets go of its own
    /// document's. An undo, then an edit of the zone, leaves nothing to redo in a layer either, from any of them; a
    /// stroke undone, then a rule's edit, leaves nothing to redo in a tile. A step a change on disk made is a new step
    /// as any other. Run after each command and each frame's follow, and before an undo or a redo chooses.
    pub(super) fn settle_history(&mut self) {
        self.follow_tiles();
        let zones: Vec<AssetId> = (self.documents.ids())
            .filter(|id| {
                self.documents.get::<ZoneDocument>(*id).is_some()
                    || self.documents.get::<sapphire_zone::FoliageDocument>(*id).is_some()
                    || self.documents.get::<sapphire_zone::TerrainDocument>(*id).is_some()
            })
            .collect();
        self.zone.seen.retain(|zone, _| zones.contains(zone));
        for zone in zones {
            let family = self.history_members(zone);
            let tops: Vec<(AssetId, Option<StepId>, Option<StepId>)> = (family.iter())
                .filter_map(|document| {
                    let file = self.documents.file(*document)?;
                    Some((*document, file.undo_id(), file.redo_id()))
                })
                .collect();
            let held = tops.iter().flat_map(|(_, undo, redo)| [*undo, *redo]).flatten().max();
            let Some(&seen) = self.zone.seen.get(&zone) else {
                // First looked at: what's there is what it was opened with, nothing new.
                if let Some(held) = held {
                    self.zone.seen.insert(zone, held);
                }
                continue;
            };
            let fresh: Vec<AssetId> = (tops.iter())
                .filter(|(_, undo, _)| undo.is_some_and(|undo| undo > seen))
                .map(|(document, _, _)| *document)
                .collect();
            if let Some(newest) =
                tops.iter().filter_map(|(_, undo, _)| *undo).max().filter(|_| !fresh.is_empty())
            {
                for document in family.iter().filter(|document| !fresh.contains(document)) {
                    self.documents.forget_redo_before(*document, newest);
                }
            }
            if let Some(held) = held.filter(|held| *held > seen) {
                self.zone.seen.insert(zone, held);
            }
        }
    }

    /// Whether what's selected holds an object of the current zone or of a layer of it open: what Delete takes out.
    pub(super) fn zone_has_selected(&self) -> bool {
        let Some(zone) = self.current_zone() else { return false };
        self.selection.iter().any(|object| {
            object.document == zone
                || self.zone.cache.as_ref().is_some_and(|cache| cache.holds(object.document))
        })
    }

    /// The current document, if it's a zone.
    pub(super) fn current_zone(&self) -> Option<AssetId> {
        let id = self.current?;
        self.documents.get::<ZoneDocument>(id).map(|_| id)
    }

    /// Makes the current zone's objects and their index again if its document has changed since, and what's on over
    /// it if what it's read from has (M6 T11).
    pub(super) fn follow_zone(&mut self) {
        self.settle_history();
        let zone = self.current_zone();
        if let Some(zone) = zone {
            self.open_named_layers(zone);
        }
        self.zone.follow(&self.documents, zone);
        self.follow_overlay(zone);
    }

    /// Opens each layer `zone` names that isn't open (M6 T8b): those it named when it opened, and any it starts
    /// naming after, by a pull or an edit of its text. One that won't open says why, once, and isn't tried again
    /// until the zone names another; while it isn't open, edits that must know every ID and claim of the zone are
    /// refused by its name ([`sapphire_document::zone::all_open`]).
    pub(super) fn open_named_layers(&mut self, zone: AssetId) {
        let layers = sapphire_document::zone::layers_of(&self.documents, zone);
        let (tried_for, tried) = &self.zone.unopened;
        let tried = if *tried_for == Some(zone) { tried.as_slice() } else { &[] };
        let missing = layers.iter().any(|(named, _, open)| open.is_none() && !tried.contains(named));
        if !missing {
            return;
        }
        let failed = sapphire_document::zone::open_layers(&mut self.documents, zone);
        let names = sapphire_document::zone::layers_of(&self.documents, zone)
            .into_iter()
            .filter(|(_, _, open)| open.is_none())
            .map(|(named, _, _)| named)
            .collect();
        self.zone.unopened = (Some(zone), names);
        for error in failed {
            self.say(Notice { text: error.to_string(), trouble: true });
        }
    }

    /// Reads again what's on over `zone` where what it's read from has changed: the navmesh once a cook (the cook's
    /// generation), the colliders once a revision of their document, the refusals once a cook ends. What's off is
    /// let go.
    fn follow_overlay(&mut self, zone: Option<AssetId>) {
        let Shown { navigation, colliders, refusals } = self.zone.shown;
        let zone_on = |on: bool| zone.filter(|_| on);
        match zone_on(navigation) {
            Some(zone) => {
                // A cook not looked at yet is read now rather than at the next poll, so the toggle draws at once.
                if self.cook.cook.is_none() && self.cook.tried.is_none() && self.content.is_some() {
                    self.load_cook();
                }
                let generation = self.cook.generation;
                let fresh = |read: &NavigationRead| read.zone == zone && read.generation == generation;
                if !self.zone.navigation.as_ref().is_some_and(fresh) {
                    let outline = match &self.cook.cook {
                        Some(cook) => NavOutline::read(cook, zone).map(|outline| outline.map(Arc::new)),
                        None => Err(self.cook.why_none.clone().unwrap_or_else(|| {
                            "no cook to read: `cargo xtask content --cook editor` makes one".to_owned()
                        })),
                    };
                    self.zone.navigation = Some(NavigationRead { zone, generation, outline });
                }
            }
            None => self.zone.navigation = None,
        }
        self.follow_colliders(zone_on(colliders));
        self.follow_refusals(zone_on(refusals));
    }

    /// The colliders `zone` names, their document opened if it isn't: looked for again only when the zone names
    /// others, or once the set's look at the content tree finds what it names, and made again once a revision of
    /// theirs.
    fn follow_colliders(&mut self, zone: Option<AssetId>) {
        let Some(zone) = zone.filter(|zone| self.documents.get::<ZoneDocument>(*zone).is_some()) else {
            self.zone.colliders = None;
            return;
        };
        let named = (self.documents.get::<ZoneDocument>(zone))
            .and_then(Document::value)
            .and_then(|value| value.colliders);
        let scans = self.documents.scans();
        let open_at = |documents: &DocumentSet, document: AssetId| {
            documents.get::<ColliderDocument>(document).map(Document::revision)
        };
        // What the zone names is what was read: a zone edit (a spawner dragged) reads nothing again.
        if let Some(read) =
            (self.zone.colliders.as_mut()).filter(|read| read.zone == zone && read.named == named)
        {
            let unchanged = match read.document {
                // Found, and their document at the revision read: their shapes stay.
                Some((document, revision)) => open_at(&self.documents, document) == Some(revision),
                // None named, or not found or not opened: looked for again only once a look at the content tree
                // (the set's own, every few seconds) has found what the zone names, so no frame looks of its own.
                None => {
                    read.scans == scans
                        || named.is_none_or(|id| self.documents.sidecars().source_of(id).is_none())
                }
            };
            if unchanged {
                read.scans = scans;
                return;
            }
        }
        // Their document edited since: cooked again from it. Otherwise looked for, and opened.
        let edited = (self.zone.colliders.as_ref())
            .filter(|read| read.zone == zone && read.named == named)
            .and_then(|read| read.document)
            .map(|(document, _)| document)
            .filter(|document| open_at(&self.documents, *document).is_some());
        let found = match edited {
            Some(document) => Ok(Some(document)),
            None => sapphire_document::zone::colliders_of(&mut self.documents, zone)
                .map_err(|error| error.to_string()),
        };
        let scans = self.documents.scans();
        let failed = |shapes| CollidersRead { zone, named, scans, document: None, shapes };
        let document = match found {
            Ok(Some(document)) => document,
            Ok(None) => return self.zone.colliders = Some(failed(Ok(None))),
            Err(why) => return self.zone.colliders = Some(failed(Err(why))),
        };
        let Some(opened) = self.documents.get::<ColliderDocument>(document) else {
            self.zone.colliders = Some(failed(Err("the colliders' document didn't open".to_owned())));
            return;
        };
        let revision = opened.revision();
        let shapes = match opened.value() {
            Some(value) => ColliderShapes::of(value).map(|shapes| Some(Arc::new(shapes))),
            None => Err("the colliders' document doesn't read".to_owned()),
        };
        let document = Some((document, revision));
        self.zone.colliders = Some(CollidersRead { zone, named, scans, document, shapes });
    }

    /// The marks of what the last cook refused of `zone`, made again once a cook ends.
    fn follow_refusals(&mut self, zone: Option<AssetId>) {
        let Some(zone) = zone else {
            self.zone.refused = None;
            return;
        };
        let cooks = self.cook_stats().map_or(0, |stats| stats.cooks);
        if self.zone.refused.as_ref().is_some_and(|read| read.zone == zone && read.cooks == cooks) {
            return;
        }
        let path = self.documents.path(zone).and_then(|path| path.canonicalize().ok());
        let marks = match (self.cook_refusal(), path) {
            (Some(refusal), Some(path)) => {
                RefusalMark::of(refusal, |source| source.canonicalize().is_ok_and(|source| source == path))
            }
            _ => Vec::new(),
        };
        self.zone.refused = Some(RefusedRead { zone, cooks, marks: Arc::new(marks) });
    }

    /// What's on over the current zone, as the viewport is handed it (M6 T11), read again where it's changed.
    pub fn zone_overlay(&mut self) -> Option<ZoneOverlay> {
        self.follow_zone();
        self.current_zone().map(|zone| self.zone.overlay(zone))
    }

    /// Which overlays are on.
    #[must_use]
    pub fn overlays_shown(&self) -> Shown {
        self.zone.shown
    }

    /// Why the current zone's navmesh can't be drawn, while it's on and can't.
    #[must_use]
    pub fn navigation_trouble(&self) -> Option<&str> {
        self.zone.navigation.as_ref()?.outline.as_ref().err().map(String::as_str)
    }

    /// Why the current zone's colliders can't be drawn, while they're on and can't.
    #[must_use]
    pub fn colliders_trouble(&self) -> Option<&str> {
        self.zone.colliders.as_ref()?.shapes.as_ref().err().map(String::as_str)
    }

    /// How many refusals' labels the viewport pane painted over its image in its last pass (M6 T11).
    #[must_use]
    pub const fn refusal_labels_painted(&self) -> usize {
        self.zone.labels_painted
    }

    /// What [`Command::ShowNavigation`] does.
    pub(super) fn show_navigation(&mut self, on: bool) {
        self.zone.shown.navigation = on;
        self.follow_zone();
    }

    /// What [`Command::ShowColliders`] does: their document opens, if it isn't, so it's drawn as it's edited.
    pub(super) fn show_colliders(&mut self, on: bool) {
        self.zone.shown.colliders = on;
        self.follow_zone();
    }

    /// What [`Command::ShowRefusals`] does.
    pub(super) fn show_refusals(&mut self, on: bool) {
        self.zone.shown.refusals = on;
        self.follow_zone();
    }

    /// Under the bar, what each toggle that's on has to say: how many polygons the navmesh has, and whether the
    /// cook it's from is the last; why one can't be drawn; each refusal with its message.
    fn overlay_bar(&self, ui: &mut Ui) {
        let weak = |ui: &mut Ui, text: String| {
            ui.label(RichText::new(text).weak());
        };
        let drawn = self.viewport.overlay_drawn();
        if let Some(read) = self.zone.navigation.as_ref() {
            match &read.outline {
                Ok(Some(outline)) => {
                    let mut text = format!("Navigation: {} polygons", outline.polygon_count());
                    if let Some(dropped) =
                        drawn.map(|drawn| drawn.polygons_dropped).filter(|dropped| *dropped > 0)
                    {
                        text.push_str(&format!(", {dropped} not drawn: past debug draw's room"));
                    }
                    if self.cook_refusal().is_some() {
                        text.push_str(" (stale: the last cook was refused)");
                    }
                    weak(ui, text);
                }
                Ok(None) => weak(ui, "Navigation: the zone has none".to_owned()),
                Err(why) => weak(ui, format!("Navigation: {why}")),
            }
        }
        if let Some(read) = self.zone.colliders.as_ref() {
            match &read.shapes {
                Ok(None) => weak(ui, "Colliders: the zone names none".to_owned()),
                Ok(Some(shapes)) => {
                    let mut text = format!("Colliders: {}", shapes.count());
                    if let Some(dropped) =
                        drawn.map(|drawn| drawn.colliders_dropped).filter(|dropped| *dropped > 0)
                    {
                        text.push_str(&format!(", {dropped} not drawn: past debug draw's room"));
                    }
                    weak(ui, text);
                }
                Err(why) => weak(ui, format!("Colliders: {why}")),
            }
        }
        if let Some(read) = self.zone.refused.as_ref() {
            weak(ui, format!("Refused: {}", read.marks.len()));
            // A few, so the zone's list stays in view: the problems pane has every one.
            for mark in read.marks.iter().take(REFUSAL_ROWS) {
                let field = mark.field.as_deref().unwrap_or("(no field)");
                let at = mark.place;
                let headline = mark.message.lines().last().unwrap_or_default();
                ui.colored_label(
                    egui::Color32::from_rgb(255, 120, 110),
                    format!("{field}  ({:.2}, {:.2}, {:.2})  {headline}", at.x, at.y, at.z),
                )
                .on_hover_text(&mark.message);
            }
            if let Some(more) = read.marks.len().checked_sub(REFUSAL_ROWS).filter(|more| *more > 0) {
                weak(ui, format!("and {more} more: see Problems"));
            }
        }
    }

    /// The keyed steps' looks the document's own sets of drag frames made since the editor started (M6 T12): the
    /// share of a frame's [`walk::key_steps`] that is T12d's, not the editor's.
    #[must_use]
    pub fn drag_set_key_steps(&self) -> u64 {
        self.zone.made.set_key_steps
    }

    /// The current zone's objects, as the viewport marks them and a pick finds them, made again only when its
    /// document changes.
    pub fn zone_objects(&mut self) -> Option<Arc<ZoneObjects>> {
        self.follow_zone();
        self.zone.cache.as_ref().map(|cache| Arc::clone(&cache.objects))
    }

    /// What making the current zone's pick index put in it: its cells and handles.
    pub fn zone_index_built(&mut self) -> Option<Visits> {
        self.follow_zone();
        self.zone.cache.as_ref().map(|cache| cache.built)
    }

    /// How many rows the zone pane lists for the current zone, a heading for each kind it holds among them: what it
    /// scrolls through, building only those that show.
    pub fn zone_rows(&mut self) -> Option<usize> {
        self.follow_zone();
        self.zone.cache.as_ref().map(|cache| cache.rows.len())
    }

    /// The viewport's pointer, for the gizmo first, and the box being drawn over it.
    pub(super) fn viewport_pane(&mut self, ui: &mut Ui) {
        self.follow_zone();
        let zone = self.current_zone();
        let terrain = zone.and_then(|zone| self.open_terrain_of(zone));
        let (documents, panel, asked, selection) =
            (&self.documents, &mut self.zone, &mut self.asked, &self.selection);
        let (sequencer, current, brush) = (&mut self.sequencer, self.current, &mut self.brush);
        self.viewport.ui(ui, |response, camera, rect| {
            // The brush, while it's up, has the pointer before picking and the gizmo (M6 T13b).
            brush.pointer(documents, zone, terrain, response, camera, rect, asked)
                || panel.pointer(documents, zone, selection, response, camera, rect, asked)
                || super::sequencer::target_pointer(
                    sequencer, documents, current, response, camera, rect, asked,
                )
        });
        if let Some(drawn) = self.zone.drawn_box() {
            let stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);
            ui.painter().rect_stroke(drawn, 0.0, stroke, egui::StrokeKind::Middle);
        }
        if self.sequencer.safe_frames
            && let Some(frame) = self.viewport.frame_rect()
        {
            crate::viewport::draw_safe_frames(ui.painter(), frame);
        }
        let play = self.viewport.take_asked_to_play();
        if play {
            self.asked.push(Command::PlayInViewport(None));
        }
        // Each refusal's label over the image, where its post's top shows (M6 T11): the renderer draws only debug
        // draw's lines. Only over an image of the zone with its marks, and not on the pass a run is asked for, whose
        // frame is the run's first: a run played from the zone draws neither.
        let marked = !play
            && self.viewport.asked_for().is_none()
            && self.viewport.overlay_drawn().is_some_and(|drawn| drawn.refusals > 0);
        self.zone.labels_painted = match (zone, self.viewport.camera(), self.viewport.frame_rect()) {
            (Some(zone), Some(camera), Some(rect)) if marked => {
                crate::overlay::paint_labels(ui.painter(), camera, rect, &self.zone.overlay(zone).refused)
            }
            _ => 0,
        };
    }

    /// Selects the placement of the current zone called `id` alone, or nothing: refused if it has none.
    pub fn select_placement(&mut self, id: Option<&str>) {
        if !self.can_select() {
            return;
        }
        let Some(id) = id else {
            self.selection.clear();
            return;
        };
        self.follow_zone();
        let zone = self.current_zone();
        let value = zone.and_then(|zone| self.documents.get::<ZoneDocument>(zone)).and_then(Document::value);
        let path = selection::placement_path(id);
        // In the zone's own lists, or a layer's (M6 T8b).
        let layered =
            (self.zone.cache.as_ref()).filter(|cache| Some(cache.document) == zone).and_then(|cache| {
                let at = (cache.all.objects.iter())
                    .position(|object| object.kind == ObjectKind::Placement && object.key == id)?;
                Some(cache.owners[at])
            });
        match (zone, value.and_then(|value| value.find_id(id)), layered) {
            (Some(document), Some((IdList::Placements, _)), _) | (Some(_), _, Some(document)) => {
                self.selection = vec![ObjectId { document, path }];
            }
            _ => self.refuse(format!("the zone has no placement `{id}`")),
        }
    }

    /// Selects what a ray from `from` toward `toward` picks in the current zone: what [`Command::PickInZone`] does.
    /// Refused for a ray or a reach that isn't a number; a reach is at most [`crate::pick::MAX_REACH`].
    pub(super) fn pick_in_zone(&mut self, from: [f32; 3], toward: [f32; 3], reach: f32, adding: bool) {
        if !self.can_select() {
            return;
        }
        let Some(_) = self.current_zone() else {
            self.refuse("the current document isn't a zone");
            return;
        };
        if !from.iter().chain(&toward).all(|value| value.is_finite()) || !reach.is_finite() {
            self.refuse("a pick's ray and reach must be numbers");
            return;
        }
        self.follow_zone();
        let Some(cache) = &self.zone.cache else {
            self.refuse("the zone doesn't read, so nothing in it can be picked");
            return;
        };
        let pick = Pick { ray: Ray { origin: Vec3::from(from), direction: Vec3::from(toward) }, reach };
        let (picked, _) = cache.index.pick(&pick);
        let picked: Vec<ObjectId> = picked.map(|at| cache.shown_object(at)).into_iter().collect();
        self.choose(picked, adding);
    }

    /// Selects what a box holds in the current zone: what [`Command::SelectInBox`] does.
    pub(super) fn select_in_box(&mut self, view: &[f32; 16], from: [f32; 2], to: [f32; 2], adding: bool) {
        if !self.can_select() {
            return;
        }
        let Some(_) = self.current_zone() else {
            self.refuse("the current document isn't a zone");
            return;
        };
        if !view.iter().chain(&from).chain(&to).all(|value| value.is_finite()) {
            self.refuse("a box's view and corners must be numbers");
            return;
        }
        self.follow_zone();
        let Some(cache) = &self.zone.cache else {
            self.refuse("the zone doesn't read, so nothing in it can be picked");
            return;
        };
        let (held, _) = cache.index.in_box(Mat4::from_cols_array(view), Vec2::from(from), Vec2::from(to));
        let held: Vec<ObjectId> = held.into_iter().map(|at| cache.shown_object(at)).collect();
        self.choose(held, adding);
    }

    /// `picked` in place of what's selected, or, `adding`, each beside it, or taken out if it was in.
    fn choose(&mut self, picked: Vec<ObjectId>, adding: bool) {
        if !adding {
            self.selection = picked;
            return;
        }
        for object in picked {
            match self.selection.iter().position(|selected| *selected == object) {
                Some(at) => {
                    self.selection.remove(at);
                }
                None => self.selection.push(object),
            }
        }
    }

    /// Writes the current zone at its document's newest version with the IDs it reads with, as one step, and saves
    /// it: what [`Command::MigrateZone`] does ([`sapphire_document::zone::migrate`]). The selection stays, since
    /// its IDs are the ones it had.
    pub(super) fn migrate_zone(&mut self) {
        let Some(id) = self.current_zone() else {
            self.refuse("the current document isn't a zone");
            return;
        };
        if !self.take_typed() {
            return;
        }
        let text =
            self.documents.get::<ZoneDocument>(id).map(|zone| zone.text().to_owned()).unwrap_or_default();
        let migrated = match sapphire_document::zone::migrate(&text) {
            Ok(Some(migrated)) => migrated,
            Ok(None) => {
                self.say(Notice {
                    text: "the zone is at its newest version already".to_owned(),
                    trouble: false,
                });
                return;
            }
            Err(error) => {
                self.refuse(error.to_string());
                return;
            }
        };
        let document = self
            .documents
            .edit(id)
            .and_then(|open| open.as_any_mut().downcast_mut::<Document<ZoneDocument>>());
        let Some(document) = document else { return };
        if let Err(refused) = document.rewrite("migrate the zone", migrated) {
            self.refuse(refused.to_string());
            return;
        }
        self.after_property_edit(Some(id), Ok(()));
        match self.save() {
            Ok(()) => self.say(Notice {
                text: format!("migrated the zone to version {} and saved it", ZoneDocument::VERSION),
                trouble: false,
            }),
            Err(text) => self.refuse(text),
        }
    }

    /// The placement of the current zone selected last.
    #[must_use]
    pub fn selected_placement(&self) -> Option<usize> {
        self.selected_placements().pop()
    }

    /// The placements of the current zone selected, by where they are in its list now, in the order they were.
    #[must_use]
    pub fn selected_placements(&self) -> Vec<usize> {
        let Some(zone) = self.current_zone() else { return Vec::new() };
        let Some(value) = self.documents.get::<ZoneDocument>(zone).and_then(Document::value) else {
            return Vec::new();
        };
        self.selection.iter().filter_map(|object| selection::placement_of(object, zone, value)).collect()
    }

    /// The pane: each kind of the zone's objects under its name and count, a row an object, of which only the rows
    /// that show are built.
    pub(super) fn zone_panel(&mut self, ui: &mut Ui) {
        let Some(id) = self.current_zone() else {
            ui.label("Open a zone to place what's in it.");
            return;
        };
        self.follow_zone();
        self.zone_bar(ui);
        self.overlay_bar(ui);
        self.brush_bar(ui, id);
        let Some(document) = self.documents.get::<ZoneDocument>(id).and_then(Document::value) else {
            ui.label("The zone doesn't read, so nothing here moves until it does.");
            return;
        };
        let Some(cache) = self.zone.cache.as_ref().filter(|cache| cache.document == id) else { return };
        if document.has_split() {
            ui.label(
                RichText::new("A split placement cooks into the cells alone: the viewport draws this zone once it's cooked without one.")
                    .weak(),
            );
        }
        let rows = &cache.rows;
        let selected = cache.selected_all(&self.selection);
        let whole = cache.whole(&self.documents);
        let name_of = |prefab: AssetId| {
            let source = self.documents.sidecars().source_of(prefab);
            let name = source
                .as_deref()
                .and_then(|path| Kind::Assembly.stem(path).or_else(|| path.file_name()?.to_str()));
            name.map_or_else(|| prefab.to_string(), str::to_owned)
        };
        let height = ui.text_style_height(&egui::TextStyle::Body).max(ui.spacing().interact_size.y);
        let (mut choose, mut toggled) = (None, None);
        let mut built = 0;
        egui::ScrollArea::vertical().id_salt("zone").auto_shrink([false, false]).show_rows(
            ui,
            height,
            rows.len(),
            |ui, shown| {
                built = shown.len();
                for row in &rows[shown] {
                    let at = match *row {
                        Row::Kind(kind, count) => {
                            ui.label(RichText::new(format!("{}  {count}", kind.plural())).strong());
                            continue;
                        }
                        Row::Zone(count) => {
                            ui.label(RichText::new(format!("The zone's own  {count}")).strong());
                            continue;
                        }
                        Row::Layer(layer, count) => {
                            let (named, open) = &cache.layers[layer];
                            // Its toggle is its heading: ticked, its objects are marked and picked.
                            let text = RichText::new(format!("{named}  {count}")).strong();
                            match open {
                                Some(open) => {
                                    let mut shown = !self.zone.hidden.contains(open);
                                    if ui.checkbox(&mut shown, text).changed() {
                                        toggled = Some((named.clone(), shown));
                                    }
                                }
                                None => {
                                    ui.label(RichText::new(format!("{named} (not open)")).strong());
                                }
                            }
                            continue;
                        }
                        Row::Object(at) => at,
                    };
                    let object = &cache.all.objects[at];
                    let what = match object.kind {
                        ObjectKind::Placement => {
                            whole.and_then(|whole| whole.placements.get(object.index)).map(|placement| {
                                let name = name_of(placement.prefab);
                                if placement.backdrop { format!("{name} (backdrop)") } else { name }
                            })
                        }
                        _ => None,
                    };
                    let place = object.at().map_or_else(
                        || "(no place)".to_owned(),
                        |at| format!("({:.2}, {:.2}, {:.2})", at.x, at.y, at.z),
                    );
                    let text = match what {
                        Some(what) => format!("{}  {}  {what}  {place}", object.index, object.key),
                        None => format!("{}  {}  {place}", object.index, object.key),
                    };
                    if ui.selectable_label(selected.binary_search(&at).is_ok(), text).clicked() {
                        // By the release's own modifiers, which a click has whatever the keys' state says by then.
                        let adding = ui.input(|input| {
                            input.events.iter().any(|event| {
                                matches!(event, egui::Event::PointerButton { pressed: false, modifiers, .. }
                                    if modifiers.command || modifiers.shift)
                            })
                        });
                        choose = Some((
                            cache.owners[at],
                            object.kind,
                            object.key.clone(),
                            object.path.clone(),
                            adding,
                        ));
                    }
                }
            },
        );
        self.zone.made.rows_shown += built as u64;
        if let Some((layer, shown)) = toggled {
            self.act(Command::ShowLayer { layer, shown });
        }
        match choose {
            Some((document, _, _, path, true)) => self.toggle_object(document, path),
            Some((_, ObjectKind::Placement, key, _, false)) => self.act(Command::SelectPlacement(Some(key))),
            Some((document, _, _, path, false)) => {
                let picked = self.picked(&[ObjectId { document, path }]);
                self.act(Command::SelectObjects(picked));
            }
            None => {}
        }
    }
}

/// A row of the pane: a kind's heading, with how many of it there are, or an object, by its place; in a zone with
/// layers, a heading for the zone's own objects, and one for each layer, by its place among the zone's, with how
/// many each holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Zone(usize),
    Layer(usize, usize),
    Kind(ObjectKind, usize),
    Object(usize),
}

/// The pane's rows for `objects`, each in the document of `owners` at its place: the zone's own (`zone`'s) first,
/// then each of `layers` in its order, each kind there's one of, and its objects under it.
fn rows(
    objects: &ZoneObjects,
    owners: &[AssetId],
    zone: AssetId,
    layers: &[(String, Option<AssetId>)],
) -> Vec<Row> {
    let mut rows = Vec::with_capacity(objects.objects.len() + ObjectKind::ALL.len() * (layers.len() + 1));
    let by_kind = |held: &[usize], rows: &mut Vec<Row>| {
        let mut at = 0;
        while let Some(&first) = held.get(at) {
            let kind = objects.objects[first].kind;
            let count = held[at..].iter().take_while(|object| objects.objects[**object].kind == kind).count();
            rows.push(Row::Kind(kind, count));
            rows.extend(held[at..at + count].iter().map(|object| Row::Object(*object)));
            at += count;
        }
    };
    let held_by = |document: Option<AssetId>| -> Vec<usize> {
        (0..owners.len()).filter(|at| Some(owners[*at]) == document).collect()
    };
    let own = held_by(Some(zone));
    if layers.is_empty() {
        by_kind(&own, &mut rows);
        return rows;
    }
    rows.push(Row::Zone(own.len()));
    by_kind(&own, &mut rows);
    for (layer, (_, open)) in layers.iter().enumerate() {
        let held = if open.is_some() { held_by(*open) } else { Vec::new() };
        rows.push(Row::Layer(layer, held.len()));
        by_kind(&held, &mut rows);
    }
    rows
}

/// What the history calls a snap to the ground.
const GROUND_LABEL: &str = "snap to the ground";

impl Editor {
    /// The gizmo's mode, its arrows' axes and the steps a drag snaps to.
    #[must_use]
    pub fn gizmo_settings(&self) -> (GizmoMode, Axes, Steps) {
        (self.zone.mode, self.zone.axes, self.zone.steps)
    }

    /// The gizmo on the current zone's object selected last, as `camera` sees it: where a hand finds its handles.
    pub fn gizmo_seen(&mut self, camera: &ViewCamera) -> Option<Gizmo> {
        let zone = self.current_zone()?;
        self.follow_zone();
        let gripped = self.zone.gripped(&self.documents, zone, &self.selection)?;
        Some(self.zone.gizmo_of(&gripped, camera))
    }

    /// What [`Command::GizmoMode`] does.
    pub(super) fn set_gizmo_mode(&mut self, mode: GizmoMode) {
        self.zone.mode = mode;
    }

    /// What [`Command::GizmoAxes`] does.
    pub(super) fn set_gizmo_axes(&mut self, axes: Axes) {
        self.zone.axes = axes;
    }

    /// What [`Command::Snap`] does: refused for a step that isn't a number of 0 or more.
    pub(super) fn set_steps(&mut self, grid: f32, yaw: f32) {
        let steps = Steps { grid, yaw };
        if !steps.are_steps() {
            self.refuse("a step is a number, 0 or more");
            return;
        }
        self.zone.steps = steps;
    }

    /// Takes hold of `handle` of the gizmo where a ray from `from` toward `toward` finds it, and starts the drag's
    /// gesture: what [`Command::Grab`] does.
    pub(super) fn grab(&mut self, handle: Handle, from: [f32; 3], toward: [f32; 3]) {
        let Some(zone) = self.current_zone() else {
            self.refuse("the current document isn't a zone");
            return;
        };
        let Some(ray) = ray_of(from, toward) else {
            self.refuse("a grab's ray must be numbers, and go somewhere");
            return;
        };
        if !self.take_typed() {
            self.refuse("can't grab a handle while a typed value is refused");
            return;
        }
        self.follow_zone();
        let Some(gripped) = self.zone.gripped(&self.documents, zone, &self.selection) else {
            self.refuse("nothing selected in the zone has a handle");
            return;
        };
        let mode = self.zone.mode;
        if !gripped.grip.handles(mode).contains(&handle) {
            let what = gripped.kind.singular();
            self.refuse(format!("{what} has no {handle:?} handle in the gizmo's {} mode", mode.name()));
            return;
        }
        let Some(drag) = Drag::start(gripped.grip, handle, self.zone.axes, ray) else {
            self.refuse("the ray doesn't say where on the handle it is: it runs along it");
            return;
        };
        let label = format!("{} {}", handle.verb(), gripped.kind.singular());
        // In the document it's in: the zone's, or a layer's.
        let document = gripped.document;
        if !self.begin_gesture_on(document, &label) {
            return;
        }
        // The zone stays the current document, whichever of its documents the drag is in.
        self.go_to(zone);
        let held = sapphire_document::zone::hold(&mut self.documents, document).map(Arc::new);
        self.zone.drag = Some(HandleDrag { zone, document, drag, label, held, object: gripped.path });
    }

    /// Drags the handle held to where a ray from `from` toward `toward` points, setting each number it changes:
    /// what [`Command::DragTo`] does. A ray that can't say where leaves everything as it is.
    pub(super) fn drag_to(&mut self, from: [f32; 3], toward: [f32; 3]) {
        let Some(held) = self.zone.drag.clone() else {
            self.refuse("no handle is held: Grab one first");
            return;
        };
        let Some(ray) = ray_of(from, toward) else {
            self.refuse("a drag's ray must be numbers, and go somewhere");
            return;
        };
        if self.current_zone() != Some(held.zone) {
            self.refuse("the handle held is of a zone that isn't the current document");
            return;
        }
        let Some(numbers) = held.drag.to(ray, self.zone.steps) else { return };
        let Some(document) = self.documents.any(held.document) else { return };
        let reads = document.value_reflect().is_some();
        let in_gesture = document.in_gesture();
        self.follow_zone();
        let whole = self.zone.cache.as_ref().filter(|_| reads).and_then(|cache| cache.whole(&self.documents));
        let Some(whole) = whole else {
            self.refuse("the zone doesn't read, so nothing in it moves until it does");
            return;
        };
        let Some(document) = self.documents.any(held.document) else { return };
        // Its numbers read by its entry's place, where the objects are as of now (M6 T12): a keyed path looks
        // through the list for each.
        let plain = self.zone.plain(held.zone, held.document, document.revision(), &held.object);
        let place = plain.as_ref().map(|plain| (&held.object, plain));
        let changed = changed_numbers(whole, &numbers, document.registry(), place);
        if changed.is_empty() {
            return;
        }
        // An undo or a save while it's held ends its gesture, and the rest of it is one of its own.
        if !in_gesture {
            if !self.begin_gesture_on(held.document, &held.label) {
                return;
            }
            self.go_to(held.zone);
        }
        let Some(from) = self.documents.any(held.document).map(|document| document.revision()) else {
            return;
        };
        let (looked, spans, watch) = (walk::key_steps(), spans::set_spans(), Stopwatch::start());
        let found = plain.as_ref().map(|plain| (&held.object, plain));
        let result = self.spell_each(held.document, &held.label, (held.held.as_deref(), found), &changed);
        self.timings.set_taken(&watch, spans::set_spans().since(spans));
        self.zone.made.set_key_steps += walk::key_steps() - looked;
        if result.is_ok() {
            self.zone.moved(&self.documents, (held.zone, held.document), from, &held.object);
            if let Some(to) = self.documents.any(held.document).map(|document| document.revision()) {
                self.zone.dragged = match self.zone.dragged {
                    Some((document, first, last)) if document == held.document && last == from => {
                        Some((document, first, to))
                    }
                    _ => Some((held.document, from, to)),
                };
                // The properties pane shows the zone's own document, where a layer's entry isn't.
                if held.document == held.zone {
                    let plain = self.zone.plain(held.zone, held.zone, to, &held.object);
                    self.properties.moved(held.zone, (from, to), &held.object, plain);
                }
            }
        }
        self.after_property_edit(Some(held.document), result.map_err(|error| error.0));
    }

    /// The keyed paths of the current zone's entries selected, in the zone's document or a layer's, each document's
    /// together in the order the first of them was selected, or a refusal naming what isn't one.
    fn selected_entries(&mut self, what: &str) -> Option<(AssetId, Entries)> {
        let Some(zone) = self.current_zone() else {
            self.refuse("the current document isn't a zone");
            return None;
        };
        self.follow_zone();
        let holds = |document: AssetId| {
            document == zone || self.zone.cache.as_ref().is_some_and(|cache| cache.holds(document))
        };
        let mut groups: Entries = Vec::new();
        for object in self.selection.iter().filter(|object| holds(object.document)) {
            match groups.iter_mut().find(|(document, _)| *document == object.document) {
                Some((_, paths)) => paths.push(object.path.clone()),
                None => groups.push((object.document, vec![object.path.clone()])),
            }
        }
        if groups.is_empty() {
            self.refuse(format!("nothing in the zone is selected to {what}"));
            return None;
        }
        if let Some(part) = (groups.iter().flat_map(|(_, paths)| paths))
            .find(|path| !matches!(path.steps().last(), Some(Step::Key(_))))
        {
            self.refuse(format!("`{part}` is a part of an entry: select the entry to {what} it"));
            return None;
        }
        Some((zone, groups))
    }

    /// Copies each entry of the current zone selected, and selects the copies: what [`Command::Duplicate`] and
    /// [`Command::DuplicateAs`] do, the copies of entries with IDs taking `ids` in order, then fresh ones.
    pub(super) fn duplicate(&mut self, ids: &[String]) {
        if !self.take_typed() {
            return;
        }
        let Some((zone, groups)) = self.selected_entries("duplicate") else { return };
        // Each document's copies in it, as one step of them all.
        let made = self.documents.together("duplicate", |documents| {
            let (mut drawn, mut selection) = (Vec::new(), Vec::new());
            for (document, entries) in &groups {
                let given = ids.get(drawn.len()..).unwrap_or_default();
                let made =
                    sapphire_document::zone::duplicate(documents, *document, "duplicate", entries, given)?;
                selection.extend(made.paths.into_iter().map(|path| ObjectId { document: *document, path }));
                drawn.extend(made.ids);
            }
            Ok::<_, sapphire_document::ZoneEditError>((drawn, selection))
        });
        match made {
            Ok((drawn, selection)) => {
                self.drawn_ids = drawn;
                self.selection = selection;
                self.after_property_edit(Some(zone), Ok(()));
            }
            Err(error) => self.refuse(error.to_string()),
        }
    }

    /// Takes out each entry of the current zone selected, and the colliders only they name: what
    /// [`Command::DeleteObjects`] does.
    pub(super) fn delete_objects(&mut self) {
        if !self.take_typed() {
            return;
        }
        let Some((zone, groups)) = self.selected_entries("delete") else { return };
        let removed = self.documents.together("delete", |documents| {
            for (document, entries) in &groups {
                sapphire_document::zone::remove(documents, *document, "delete", entries)?;
            }
            Ok::<_, sapphire_document::ZoneEditError>(())
        });
        match removed {
            Ok(()) => {
                self.selection.retain(|object| {
                    !groups.iter().any(|(document, entries)| {
                        object.document == *document && entries.contains(&object.path)
                    })
                });
                self.after_property_edit(Some(zone), Ok(()));
            }
            Err(error) => self.refuse(error.to_string()),
        }
    }

    /// Moves each entry of the current zone selected to the layer `layer`, as the zone names it, or to the zone's own
    /// lists, as one step of each document it leaves and the one it goes to, keeping its ID and the names of its
    /// colliders: what [`Command::MoveToLayer`] does (M6 T8b, [`sapphire_document::zone::move_to_layer`]). The
    /// selection follows them. Refused for a layer the zone doesn't name or that isn't open, and an entry a layer
    /// can't hold.
    pub(super) fn move_to_layer(&mut self, layer: Option<&str>) {
        if !self.take_typed() {
            return;
        }
        let Some((zone, groups)) = self.selected_entries("move") else { return };
        let layers = self.zone.cache.as_ref().map(|cache| cache.layers.clone()).unwrap_or_default();
        let to = match layer {
            None => zone,
            Some(named) => match layers.iter().find(|(name, _)| name == named) {
                Some((_, Some(open))) => *open,
                Some((_, None)) => return self.refuse(format!("the zone's layer {named:?} isn't open")),
                None => return self.refuse(format!("the zone names no layer {named:?}")),
            },
        };
        let label = "move to a layer";
        let moved = self.documents.together(label, |documents| {
            for (from, entries) in groups.iter().filter(|(from, _)| *from != to) {
                sapphire_document::zone::move_to_layer(documents, *from, entries, to, label)?;
            }
            Ok::<_, sapphire_document::ZoneEditError>(())
        });
        match moved {
            Ok(()) => {
                for object in &mut self.selection {
                    if groups
                        .iter()
                        .any(|(from, entries)| object.document == *from && entries.contains(&object.path))
                    {
                        object.document = to;
                    }
                }
                self.after_property_edit(Some(zone), Ok(()));
            }
            Err(error) => self.refuse(error.to_string()),
        }
    }

    /// Marks and picks the objects of the current zone's layer `layer`, as the zone names it, or not: what
    /// [`Command::ShowLayer`] does (M6 T8b). The cook doesn't care. Refused for a layer the zone doesn't name or
    /// that isn't open.
    pub(super) fn show_layer(&mut self, layer: &str, shown: bool) {
        let Some(zone) = self.current_zone() else {
            self.refuse("the current document isn't a zone");
            return;
        };
        let named = sapphire_document::zone::layers_of(&self.documents, zone);
        let id = match named.iter().find(|(name, _, _)| name == layer) {
            Some((_, _, Some(id))) => *id,
            Some((_, _, None)) => return self.refuse(format!("the zone's layer {layer:?} isn't open")),
            None => return self.refuse(format!("the zone names no layer {layer:?}")),
        };
        self.zone.hidden.retain(|hidden| *hidden != id);
        if !shown {
            self.zone.hidden.push(id);
        }
        self.follow_zone();
    }

    /// Puts each object of the current zone selected that has a position on the zone's colliders or its terrain
    /// (M6 T13b) straight below it, as one step: what [`Command::SnapToGround`] does ([`crate::ground`]). Refused if
    /// the zone names neither, or nothing is below one of them.
    pub(super) fn snap_to_ground(&mut self) {
        let Some(zone) = self.current_zone() else {
            self.refuse("the current document isn't a zone");
            return;
        };
        if !self.take_typed() {
            return;
        }
        self.follow_zone();
        let colliders = match sapphire_document::zone::colliders_of(&mut self.documents, zone) {
            Ok(colliders) => colliders,
            Err(error) => return self.refuse(error.to_string()),
        };
        let heights = match self.ground_heights(zone) {
            Ok(heights) => heights,
            Err(why) => return self.refuse(why),
        };
        if colliders.is_none() && heights.is_none() {
            return self.refuse("the zone names no colliders or terrain to stand on");
        }
        let changed = match self.grounded(zone, colliders, heights) {
            Ok(changed) => changed,
            Err(why) => return self.refuse(why),
        };
        if changed.is_empty() {
            return;
        }
        // Each in the document it's in, as one step of them all.
        let result = self.documents.together(GROUND_LABEL, |documents| {
            for (document, numbers) in &changed {
                selection::spell_in(documents, *document, GROUND_LABEL, (None, None), numbers)?;
            }
            Ok::<_, crate::edits::EditError>(())
        });
        self.after_property_edit(Some(zone), result.map_err(|error| error.0));
    }

    /// The numbers that put each object of `zone` selected that has a position on the colliders of the document
    /// `colliders` or the terrain of `heights` below it, those that aren't there already, by the document each is in,
    /// or why they can't.
    #[allow(clippy::type_complexity, reason = "each document's numbers")]
    fn grounded(
        &self,
        zone: AssetId,
        colliders: Option<AssetId>,
        heights: Option<Arc<sapphire_zone::terrain::CookedTerrainField>>,
    ) -> Result<Vec<(AssetId, Vec<(PropertyPath, String)>)>, String> {
        let ground = match colliders {
            Some(colliders) => Some(
                self.documents
                    .get::<ColliderDocument>(colliders)
                    .and_then(Document::value)
                    .ok_or("the zone's colliders don't read")?,
            ),
            None => None,
        };
        let document = self.documents.get::<ZoneDocument>(zone).ok_or("the current document isn't a zone")?;
        let unread = "the zone doesn't read, so nothing in it moves until it does";
        document.value().ok_or(unread)?;
        let cache = self.zone.cache.as_ref().filter(|cache| cache.document == zone).ok_or(unread)?;
        let value = cache.whole(&self.documents).ok_or(unread)?;
        // The common case has no colliders to exclude. Hold one world for the selection and
        // build a private filtered one only for an object that owns colliders.
        let prepare = |own: &[String]| {
            let ground = match ground {
                Some(ground) => Ground::of(ground, own)
                    .map_err(|error| format!("the zone's colliders don't cook: {error}"))?,
                None => Ground::none(),
            };
            Ok::<_, String>(ground.on_terrain(heights.clone()))
        };
        let mut shared = None;
        let mut numbers: Vec<(AssetId, Number)> = Vec::new();
        for object in &self.selection {
            let Some(found) =
                cache.by_path.get(&(object.document, object.path.clone())).map(|&at| &cache.all.objects[at])
            else {
                continue;
            };
            let Some(position) = Grip::of(value, found).and_then(|grip| grip.position) else { continue };
            // What stands for it isn't what it stands on.
            let own = match found.kind {
                ObjectKind::Placement => {
                    value.placements.get(found.index).map(|placement| &placement.colliders)
                }
                ObjectKind::Instance => value.instances.get(found.index).map(|instance| &instance.colliders),
                _ => None,
            };
            let private;
            let ground = if let Some(own) = own.filter(|own| !own.is_empty()) {
                private = prepare(own)?;
                &private
            } else {
                shared.get_or_insert_with(|| prepare(&[])).as_ref().map_err(Clone::clone)?
            };
            let hit = ground.below(position.value).ok_or_else(|| {
                format!("nothing of the zone's colliders or terrain is below `{}`", object.path)
            })?;
            numbers.push((object.document, Number { path: position.number(1), value: hit.y }));
        }
        if numbers.is_empty() {
            return Err("nothing selected in the zone has a position to snap".to_owned());
        }
        let mut changed: Vec<(AssetId, Vec<(PropertyPath, String)>)> = Vec::new();
        for (document, number) in numbers {
            let Some(open) = self.documents.any(document) else { continue };
            let spelled = changed_numbers(value, std::slice::from_ref(&number), open.registry(), None);
            match changed.iter_mut().find(|(each, _)| *each == document) {
                Some((_, all)) => all.extend(spelled),
                None if !spelled.is_empty() => changed.push((document, spelled)),
                None => {}
            }
        }
        Ok(changed)
    }

    /// The pane's bar: the gizmo's mode and axes, the steps, and what's done to what's selected.
    fn zone_bar(&mut self, ui: &mut Ui) {
        let (mode, axes, steps) = self.gizmo_settings();
        let mut asked = Vec::new();
        ui.horizontal_wrapped(|ui| {
            for each in GizmoMode::ALL {
                if ui.selectable_label(mode == each, each.name()).clicked() && mode != each {
                    asked.push(Command::GizmoMode(each));
                }
            }
            ui.separator();
            for (each, name) in [(Axes::World, "World"), (Axes::Local, "Local")] {
                if ui.selectable_label(axes == each, name).clicked() && axes != each {
                    asked.push(Command::GizmoAxes(each));
                }
            }
            ui.separator();
            let (mut grid, mut yaw) = (steps.grid, steps.yaw);
            ui.label("Grid");
            let grid_changed =
                ui.add(egui::DragValue::new(&mut grid).range(0.0..=100.0).speed(0.01)).changed();
            ui.label("Yaw");
            let yaw_changed = ui.add(egui::DragValue::new(&mut yaw).range(0.0..=180.0).speed(0.5)).changed();
            if grid_changed || yaw_changed {
                asked.push(Command::Snap { grid, yaw });
            }
            ui.separator();
            if ui.button("Snap to ground").clicked() {
                asked.push(Command::SnapToGround);
            }
            if ui.button("Duplicate").clicked() {
                asked.push(Command::Duplicate);
            }
            if ui.button("Delete").clicked() {
                asked.push(Command::DeleteObjects);
            }
            // Where what's selected goes (M6 T8b): only a zone with layers has the menu.
            let layers = (self.zone.cache.as_ref()).map(|cache| cache.layers.clone()).unwrap_or_default();
            if !layers.is_empty() {
                ui.menu_button("Move to", |ui| {
                    if ui.button("The zone's own").clicked() {
                        asked.push(Command::MoveToLayer(None));
                    }
                    for (named, _) in layers {
                        if ui.button(&named).clicked() {
                            asked.push(Command::MoveToLayer(Some(named)));
                        }
                    }
                });
            }
            // What's drawn over the zone (M6 T11), each said under the bar while it's on: a menu, so the bar keeps
            // its one line.
            let shown = self.zone.shown;
            ui.menu_button("Draw", |ui| {
                let (mut navigation, mut colliders, mut refusals) =
                    (shown.navigation, shown.colliders, shown.refusals);
                if ui.checkbox(&mut navigation, "Navigation").changed() {
                    asked.push(Command::ShowNavigation(navigation));
                }
                if ui.checkbox(&mut colliders, "Colliders").changed() {
                    asked.push(Command::ShowColliders(colliders));
                }
                if ui.checkbox(&mut refusals, "Refusals").changed() {
                    asked.push(Command::ShowRefusals(refusals));
                }
            });
        });
        for command in asked {
            self.act(command);
        }
    }
}

/// Those of `numbers` that `zone` doesn't hold already, each spelled as the file would write it.
/// `place` is an entry's keyed path and the same entry by its place in its list: a number under it is read by the
/// place, so no list is looked through.
fn changed_numbers(
    zone: &ZoneDocument,
    numbers: &[Number],
    registry: &bevy_reflect::TypeRegistry,
    place: Option<(&PropertyPath, &PropertyPath)>,
) -> Vec<(PropertyPath, String)> {
    let read = |path: &PropertyPath| match place {
        Some((keyed, plain)) if path.steps().starts_with(keyed.steps()) => {
            let under = &path.steps()[keyed.steps().len()..];
            number_at(zone, &under.iter().fold(plain.clone(), |path, step| path.join(step.clone())))
        }
        _ => number_at(zone, path),
    };
    numbers
        .iter()
        .filter(|number| read(&number.path).is_none_or(|now| now.to_bits() != number.value.to_bits()))
        .filter_map(|number| Some((number.path.clone(), write::canonical(&number.value, registry).ok()?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drag the viewport loses its zone or camera under is ended as an `End` ends one, so its step closes there.
    #[test]
    fn a_drag_the_view_loses_is_ended() {
        let mut panel = ZonePanel { held: Some((Handle::Yaw, egui::pos2(1.0, 2.0))), ..ZonePanel::default() };
        let mut asked = Vec::new();
        panel.lost_view(&mut asked);
        assert!(matches!(asked[..], [Command::End]), "{asked:?}");
        assert!(panel.held.is_none());
        panel.lost_view(&mut asked);
        assert_eq!(asked.len(), 1, "nothing held, nothing to end");
    }

    /// A press on a window lying over the viewport (a menu, a combo box's list, the palette) is that window's: it
    /// neither takes hold of the gizmo's handle under it nor starts a box with Shift held, as the same press on the
    /// viewport itself does.
    #[test]
    fn a_press_on_a_window_over_the_viewport_is_not_the_gizmos() {
        let dir = std::env::temp_dir().join(format!("sapphire_editor_covered_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("yard.zone.ron");
        let text = r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 16.0),
            placements: [(prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (0.0, 0.0, 0.0))]))"#;
        std::fs::write(&path, text).expect("a zone");
        let mut documents = DocumentSet::new(Vec::new());
        let zone = Kind::Zone.open(&mut documents, &path).expect("opens");
        let camera = ViewCamera::of(&sapphire_render::CameraData::look_at(
            Vec3::new(0.0, 6.0, 8.0),
            Vec3::ZERO,
            Vec3::Y,
            0.8,
            1.5,
            0.1,
        ));
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 400.0));
        let new_panel = || {
            let mut panel = ZonePanel::default();
            panel.follow(&documents, Some(zone));
            panel
        };
        let panel = new_panel();
        let selection = [panel.cache.as_ref().expect("its objects").shown_object(0)];
        let gripped = panel.gripped(&documents, zone, &selection).expect("a gizmo");
        let gizmo = panel.gizmo_of(&gripped, &camera);
        let on_a_handle = (0..60)
            .flat_map(|x| (0..40).map(move |y| egui::pos2(x as f32 * 10.0 + 5.0, y as f32 * 10.0 + 5.0)))
            .find(|at| gizmo.pick(&camera, rect, *at).is_some())
            .expect("a handle in view");
        // A press at `at`, that far into a window over the viewport if there's one, with the pointer then at `after` by
        // the pass's end: whether it took hold of a handle, and whether it began a box.
        let pressed_then = |at: egui::Pos2, modifiers: egui::Modifiers, into: Option<f32>, after| {
            let context = egui::Context::default();
            let mut panel = new_panel();
            let mut asked = Vec::new();
            let press = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers,
            };
            let moved = [egui::Event::ModifiersChanged(modifiers), egui::Event::PointerMoved(at)];
            // egui knows where a window is from the pass before, and sizes a new one in its first.
            for events in [moved.to_vec(), Vec::new(), vec![press, egui::Event::PointerMoved(after)]] {
                let input = egui::RawInput { screen_rect: Some(rect), events, ..Default::default() };
                let mut output = context.run_ui(input, |ui| {
                    let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
                    if let Some(into) = into {
                        egui::Area::new(egui::Id::unique("a window over the viewport"))
                            .fixed_pos(at - egui::Vec2::splat(into))
                            .show(ui.ctx(), |ui| ui.add_sized([120.0, 60.0], egui::Button::new("over")));
                    }
                    panel.pointer(
                        &documents,
                        Some(zone),
                        &selection,
                        &response,
                        Some(&camera),
                        rect,
                        &mut asked,
                    );
                });
                output.textures_delta.clear();
            }
            (panel.held.is_some(), panel.boxing.is_some())
        };
        let pressed = |at, modifiers, into| pressed_then(at, modifiers, into, at);
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        assert_eq!(pressed(on_a_handle, none, None), (true, false), "a press on the handle takes it");
        assert_eq!(pressed(on_a_handle, none, Some(20.0)), (false, false), "a press on the window over it");
        assert_eq!(pressed(rect.center(), shift, None), (false, true), "a Shift press starts a box");
        assert_eq!(pressed(rect.center(), shift, Some(20.0)), (false, false), "a Shift press on the window");
        assert_eq!(pressed(on_a_handle, none, Some(2.0)), (false, false), "a press just inside its edge");
        assert_eq!(pressed(rect.center(), shift, Some(2.0)), (false, false), "a Shift press there");
        let away = on_a_handle + egui::vec2(-60.0, -60.0);
        let taken = pressed_then(on_a_handle, none, Some(20.0), away);
        assert_eq!(taken, (false, false), "a press on it, the pointer off it by the pass's end");
        let _ = std::fs::remove_dir_all(&dir);
    }

    std::thread_local! {
        /// How many times a [`Counted`] has been compared on this thread.
        static COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A member that counts its comparisons, equality and order alike.
    #[derive(Clone, Copy, Debug)]
    struct Counted(usize);

    impl PartialEq for Counted {
        fn eq(&self, other: &Self) -> bool {
            COMPARED.set(COMPARED.get() + 1);
            self.0 == other.0
        }
    }

    impl Eq for Counted {}

    impl PartialOrd for Counted {
        fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }

    impl Ord for Counted {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            COMPARED.set(COMPARED.get() + 1);
            self.0.cmp(&other.0)
        }
    }

    /// A foliage document's members at the spec's 1,024 tiles, some named twice, keep their order, each once, for
    /// comparisons by the thousand: the dedup the top bar runs several times a frame made one a pair, over half a
    /// million (M6 G7's leftovers).
    #[test]
    fn a_thousand_tiles_join_a_history_once_each_for_a_sorts_comparisons() {
        const TILES: usize = 1024;
        let mut members = vec![Counted(0)];
        let tiles = (1..=TILES).chain([1, 512, TILES]).map(Counted);
        COMPARED.set(0);
        push_new(&mut members, tiles);
        let compared = COMPARED.get();
        let order: Vec<usize> = members.iter().map(|member| member.0).collect();
        assert_eq!(order, (0..=TILES).collect::<Vec<_>>(), "in order, once each");
        let pairs = TILES * TILES / 2;
        assert!(compared <= 32 * TILES, "{compared} comparisons, against {pairs} a pair each");
    }
}
