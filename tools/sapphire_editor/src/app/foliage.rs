//! The foliage pane (M6 G7): the current foliage document's kinds, layers and rules, a cell's plan as the last cook
//! placed it ([`crate::foliage::plan`]), and its strokes.
//!
//! Every edit is the document's: a rule's numbers by [`Command::Begin`], [`Command::SetProperty`] and [`Command::End`],
//! a rule added by [`Command::AddFoliageRule`] and taken out by [`Command::RemoveEntry`], each one step of undo, and
//! every other field in Properties beside it. A stroke is [`Command::FoliageStroke`], one step across the document and
//! its tiles, which undo and redo take as one with the document's own steps ([`Editor::history_members`]), and which a
//! save and a close of the document take with it. A drag across the plan is a stroke from where it began to where it
//! ended (a click, one where it landed), of the kind, radius and density the row above the plan picks. A stroke of a
//! kind that grass places writes the terrain's cover instead, which is what its grass grows by (M6 G8,
//! [`crate::foliage::stroke_grass`]): the terrain is the one named by the zone naming the document, opened beside it
//! with that zone, so undo, redo and a save from any of the three take the stroke. The plan shows
//! the cook: what's saved and cooked, not what's being edited, so a stroke shows once a save's cook lands. Which cell
//! it shows is [`Command::FoliageCell`]. A wall stroke (M6 G10) is [`Command::FoliageWall`]: vines hung on the
//! zone's steep faces, cast against its colliders as the cook of the zone holds them ([`crate::ground::Ground`]),
//! written into the document's `walls`, one step of undo.
//!
//! The viewport draws the same cell in 3D (M6 G2c, [`Editor::foliage_preview`]): the cook's set of it in the
//! renderer's foliage field, as a zone's streamer places a cell, on a stage laying out the zone's own meshes
//! there, so a rule's edit or a stroke shows there too once its cook lands. The row under the stroke's picks
//! what the viewport shows of G3's bake ([`Command::FoliageView`]): every plant at a level (Auto by
//! distance, or LOD0 to LOD3, each kind at its last if it has fewer), and the canopy proxies the trees cast
//! in the shadows drawn in their cards' place, a renderer's preview ([`sapphire_render::FieldPreview`]) that
//! no capture or game has.
//!
//! Each kind's row names the palette of its materials the zone chooses (M6 G4b, `FoliageKind::palette`, set in
//! Properties), quoted, or "its materials' first palettes" where it names none: the choice alone, listing none of the
//! materials' palettes.
//!
//! Joins later: each kind's palettes, their names and tints, beside its row (its model's materials' documents,
//! which the pane doesn't read),
//! W16's and G2b's impostors as previews beside the plan, and T13b's brush for a stroke (and a wall stroke) drawn on
//! the viewport.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use egui::{Color32, RichText, Sense, Ui, vec2};
use sapphire_assets::AssetId;
use sapphire_document::{Document, Kind, PropertyPath, Refused};
use sapphire_render::FieldPreview;
use sapphire_zone::foliage::edit::Stroke;
use sapphire_zone::foliage::wall::{self, WallBrush};
use sapphire_zone::foliage::{FoliageModel, Placed};
use sapphire_zone::grid::CellCoord;
use sapphire_zone::{FoliageDocument, ScatterSet, TerrainDocument, Zone, ZoneDocument};

use super::{Editor, Notice};
use crate::commands::Command;
use crate::cooked::Cook;
use crate::foliage::{
    CookedFoliage, FoliagePreview, GRASS_SHARE, PLAN_SIZE, Plan, StrokedInto, kind_colour, plan, stroke,
    stroke_grass, stroked_into,
};
use crate::ground::Ground;

/// The pane's state: the cell it shows, and what it last read of the cook.
#[derive(Default)]
pub(super) struct FoliagePanel {
    /// The cell picked, if one has been, shown while the cook has it: else the first the cook has.
    cell: Option<CellCoord>,
    /// The cook, opened once a landing.
    cook: Option<(u64, Result<Cook, String>)>,
    shown: Option<Shown>,
    /// The cell's grass, placed once for the plan and the viewport's preview both (M6 G8), and what it was placed
    /// for: an edit of the document or a pane drawn at another size places nothing again.
    grass: Option<(PreviewKey, Grown)>,
    /// How many times a cell's grass was placed.
    grass_placed: u64,
    /// The plan's texture, and the context it's in: a capture draws in a context of its own.
    texture: Option<(egui::Context, egui::TextureHandle)>,
    /// Where the plan was last drawn, in points.
    drawn: Option<egui::Rect>,
    /// What a stroke on the plan paints: a kind by name (else the first), its radius and density.
    brush: Brush,
    /// Where on the ground a drag across the plan began, in X and Z.
    stroking: Option<[f32; 2]>,
    /// Whether Escape was pressed since the button last went down, which drops the stroke it would end.
    escaped: bool,
    /// Each open tile an open foliage or terrain document named when [`Editor::follow_tiles`] last looked, by the
    /// first document naming it.
    named: BTreeMap<AssetId, AssetId>,
    /// The open tiles no stroke names now that hold unsaved edits, by the document that named them last (M6 G7's
    /// leftovers): still that document's until they're saved, taken back or closed, so its save writes them, its
    /// close asks about them and takes them and its history holds them; a foliage document's pane shows them (terrain
    /// has no pane yet).
    kept: BTreeMap<AssetId, AssetId>,
    /// The viewport's preview of the cell shown (M6 G2c), and what it was made from.
    pub(super) preview: Option<(PreviewKey, Result<FoliagePreview, String>)>,
    /// What the viewport shows of the cell's plants: a level forced, the proxies drawn (M6 G2c).
    pub(super) view: FieldPreview,
}

/// A cell's grass, or why it can't be placed.
type Grown = Result<Arc<[Placed]>, String>;

/// The levels the foliage pane's Viewport row picks among: Auto, by distance, then each level forced.
const LEVELS: [Option<u8>; 5] = [None, Some(0), Some(1), Some(2), Some(3)];

/// What the viewport's preview was made from, so it's made again only when one moves: the document, the cook
/// and the cell picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PreviewKey {
    foliage: AssetId,
    landed: u64,
    cell: Option<CellCoord>,
}

#[derive(Debug)]
struct Brush {
    kind: Option<String>,
    radius: f32,
    density: u8,
}

impl Default for Brush {
    fn default() -> Self {
        Self { kind: None, radius: 4.0, density: 0 }
    }
}

impl std::fmt::Debug for FoliagePanel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FoliagePanel").field("cell", &self.cell).field("drawn", &self.drawn).finish()
    }
}

/// What the plan was made from, so it's made again only when one moves.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    foliage: AssetId,
    landed: u64,
    cell: Option<CellCoord>,
    revision: u64,
    size: u32,
}

/// What the cook made of the document, and the plan of the cell shown.
#[derive(Debug)]
struct Shown {
    key: Key,
    made: Result<Made, String>,
    /// The plan isn't on its texture yet.
    fresh: bool,
}

#[derive(Debug)]
struct Made {
    cooked: CookedFoliage,
    cell: CellCoord,
    plan: Plan,
    /// How much grass the cell holds, or why the plan shows none.
    grass: Result<usize, String>,
}

/// What a drag of a rule's number is in the history.
const EDIT_RULE: &str = "edit a foliage rule";

/// Placement names share one namespace across ordinary rules, grass and wall strokes.
fn name_taken(document: &FoliageDocument, name: &str) -> bool {
    document.rules.iter().any(|rule| rule.name == name)
        || document.grass.iter().any(|grass| grass.name == name)
        || document.walls.iter().any(|wall| wall.name == name)
}

impl Editor {
    /// The viewport's 3D preview of the cell the foliage pane shows (M6 G2c), if the current document is a
    /// foliage document the cook has placed: made again when the cook, the cell picked or the document moves.
    /// Why there's none, if there's none for a foliage document.
    pub fn foliage_preview(&mut self) -> Option<Result<&FoliagePreview, &str>> {
        let id = self.current_foliage()?;
        let key = PreviewKey { foliage: id, landed: self.preview_generation(), cell: self.foliage.cell };
        if self.foliage.preview.as_ref().is_none_or(|(made, _)| *made != key) {
            let made = self.foliage_cooked(id).and_then(|cooked| {
                let cell = cooked.cell_shown(key.cell)?;
                let grown = self.grown(key, &cooked, cell);
                let Some(Ok(cook)) = self.foliage.cook.as_ref().map(|(_, cook)| cook) else {
                    return Err("the cook went".to_owned());
                };
                let pack = cook.pack_of(cooked.zone).ok_or("no pack holds the zone")?;
                let (grass, bare) = match grown {
                    Ok(grass) => (grass, None),
                    Err(why) => (Arc::default(), Some(format!("The cell's grass isn't drawn: {why}"))),
                };
                Ok(FoliagePreview {
                    foliage: id,
                    pack,
                    cell,
                    cell_size: cooked.grid.cell_size,
                    set: cooked.read_set(cook, cell)?,
                    grass,
                    bare,
                    laid: cooked.laid_out(cook, cell)?,
                    landed: key.landed,
                })
            });
            self.foliage.preview = Some((key, made));
        }
        self.foliage.preview.as_ref().map(|(_, made)| made.as_ref().map_err(String::as_str))
    }

    /// The grass of `cell`, which `key` picks of the cook's `cooked`: placed when `key` moves, and kept for both
    /// views until it does.
    fn grown(&mut self, key: PreviewKey, cooked: &CookedFoliage, cell: CellCoord) -> Grown {
        if let Some((made, grown)) = &self.foliage.grass
            && *made == key
        {
            return grown.clone();
        }
        let Some(Ok(cook)) = self.foliage.cook.as_ref().map(|(_, cook)| cook) else {
            return Err("the cook went".to_owned());
        };
        let grown: Grown = cooked.grass(cook, cell).map(Arc::from);
        self.foliage.grass_placed += 1;
        self.foliage.grass = Some((key, grown.clone()));
        grown
    }

    /// How many times the foliage pane has placed a cell's grass: once a cell and cook shown, however often it draws
    /// and whatever is edited.
    #[must_use]
    pub fn foliage_grass_placed(&self) -> u64 {
        self.foliage.grass_placed
    }

    /// What the viewport shows of the foliage pane's cell (M6 G2c): a level forced on every plant, and
    /// whether the trees draw the canopy proxies they cast.
    #[must_use]
    pub fn foliage_view(&self) -> FieldPreview {
        self.foliage.view
    }

    /// What [`Command::FoliageView`] does (M6 G2c): a preview, not a document's edit, so no step of undo; the
    /// pane's Level and Proxies ask for it.
    pub(super) fn foliage_view_to(&mut self, level: Option<u8>, proxies: bool) {
        if !LEVELS.contains(&level) {
            return self.refuse(format!(
                "no LOD{}: the foliage preview's level is 0 to 3, or None for Auto",
                level.unwrap_or_default()
            ));
        }
        self.foliage.view = FieldPreview { level, proxies, ..self.foliage.view };
    }

    /// The plan the foliage pane shows and where it was last drawn, in points, if it shows one (M6 G7).
    #[must_use]
    pub fn foliage_plan(&self) -> Option<(&Plan, CellCoord, Option<egui::Rect>)> {
        let made = self.foliage.shown.as_ref()?.made.as_ref().ok()?;
        Some((&made.plan, made.cell, self.foliage.drawn))
    }

    /// Why the foliage pane shows no plan, if it shows none.
    #[must_use]
    pub fn foliage_trouble(&self) -> Option<&str> {
        self.foliage.shown.as_ref()?.made.as_ref().err().map(String::as_str)
    }

    /// The current document, if it's a foliage document.
    fn current_foliage(&self) -> Option<AssetId> {
        self.current.filter(|id| self.documents.get::<FoliageDocument>(*id).is_some())
    }

    /// The open tiles document `id` owns: those a foliage document's strokes or a terrain document's `tiles` name
    /// (M6 W14), by its last text that read, then those it keeps with unsaved edits though nothing names them now
    /// ([`FoliagePanel::kept`]): none for any other document. They keep one history with it
    /// ([`Self::history_members`]), save with it (`saves_with`) and close with it (`close_one`, unless another open
    /// document names them).
    pub(super) fn owned_tiles(&self, id: AssetId) -> Vec<AssetId> {
        let mut tiles = self.named_tiles(id);
        let kept: Vec<AssetId> = self.kept_tiles(id).filter(|tile| !tiles.contains(tile)).collect();
        tiles.extend(kept);
        tiles
    }

    /// The open tiles foliage document `id`'s strokes name, or terrain document `id`'s `tiles` do
    /// ([`crate::terrain::open_tiles`], M6 W14), by its last text that read.
    fn named_tiles(&self, id: AssetId) -> Vec<AssetId> {
        let Some(document) = self.documents.get::<FoliageDocument>(id).and_then(Document::last_good) else {
            return crate::terrain::open_tiles(&self.documents, id);
        };
        let named = document.strokes.iter().map(|entry| entry.tile);
        named.filter(|tile| self.documents.binary(*tile).is_some()).collect()
    }

    /// The tiles foliage or terrain document `id` keeps that still hold unsaved edits.
    fn kept_tiles(&self, id: AssetId) -> impl Iterator<Item = AssetId> + '_ {
        let kept =
            self.foliage.kept.iter().filter(move |(tile, by)| **by == id && self.documents.is_dirty(**tile));
        kept.map(|(tile, _)| *tile)
    }

    /// The current foliage document's open tiles that no stroke names now and that hold unsaved edits, which it
    /// keeps until they're saved or taken back (M6 G7's leftovers): its pane names them.
    #[must_use]
    pub fn foliage_kept(&self) -> Vec<AssetId> {
        let Some(id) = self.current_foliage() else { return Vec::new() };
        let named = self.named_tiles(id);
        self.kept_tiles(id).filter(|tile| !named.contains(tile)).collect()
    }

    /// Follows which open foliage or terrain document names each open tile, as the history settles (M6 G7's
    /// leftovers; terrain's, M6 W14): a tile whose entry in `strokes` or `tiles` went while its edits were unsaved
    /// stays the document's that named it last ([`FoliagePanel::kept`]), until it's saved or taken back, it or that
    /// document is closed, or a stroke names it again.
    pub(super) fn follow_tiles(&mut self) {
        let mut named = BTreeMap::new();
        for id in self.documents.ids().filter(|id| self.owns_tiles(*id)) {
            for tile in self.named_tiles(id) {
                named.entry(tile).or_insert(id);
            }
        }
        let mut kept = std::mem::take(&mut self.foliage.kept);
        for (tile, by) in std::mem::take(&mut self.foliage.named) {
            kept.entry(tile).or_insert(by);
        }
        kept.retain(|tile, by| {
            !named.contains_key(tile) && self.documents.is_dirty(*tile) && self.owns_tiles(*by)
        });
        self.foliage.named = named;
        self.foliage.kept = kept;
    }

    /// Whether document `id` is one that owns tiles: a foliage document or a terrain document (M6 W14).
    fn owns_tiles(&self, id: AssetId) -> bool {
        self.documents.get::<FoliageDocument>(id).is_some()
            || self.documents.get::<TerrainDocument>(id).is_some()
    }

    /// The open foliage or terrain document owning tile `tile`, if one does ([`Self::owned_tiles`]).
    pub(super) fn tile_owner(&self, tile: AssetId) -> Option<AssetId> {
        self.documents.binary(tile)?;
        self.documents.ids().find(|id| self.owned_tiles(*id).contains(&tile))
    }

    pub(super) fn foliage_cell(&mut self, cell: Option<[i32; 2]>) {
        self.foliage.cell = cell.map(|[x, z]| CellCoord { x, z });
    }

    /// The foliage a stroke paints: the current document if it's a foliage document, else the foliage document the
    /// current zone names, opened if it isn't open (M6 T13b); or why there's none.
    pub(super) fn stroked_foliage(&mut self) -> Result<AssetId, String> {
        if let Some(foliage) = self.current_foliage() {
            return Ok(foliage);
        }
        let zone = self.current_zone().ok_or("no foliage document or zone to stroke")?;
        let named = (self.documents.get::<ZoneDocument>(zone))
            .and_then(Document::value)
            .and_then(|zone| zone.foliage);
        let foliage = named.ok_or("the zone names no foliage document")?;
        self.open_named(foliage, Kind::Foliage)
    }

    pub(super) fn foliage_stroke(&mut self, kind: &str, painted: &Stroke) {
        if !self.take_typed() {
            return;
        }
        let id = match self.stroked_foliage() {
            Ok(id) => id,
            Err(why) => return self.refuse(why),
        };
        // A command is a stroke of its own: each terrain tile it writes goes to a game whole.
        self.live_whole.clear();
        let (result, nothing) = match self.stroke_foliage(self.current_zone(), id, kind, painted) {
            Ok(nothing) => (Ok(()), nothing),
            Err(why) => (Err(why), None),
        };
        self.after_property_edit(Some(id), result);
        if let Some(text) = nothing {
            // A script's run shows no notice of its own.
            tracing::warn!("{text}");
            self.say(Notice { text, trouble: false });
        }
    }

    /// Strokes `kind` of foliage document `id` as `painted` says: what a [`Command::FoliageStroke`] and a foliage
    /// brush's dab (M6 T13b) each write, in the document's tiles or, for grass, its terrain's (M6 G8): why it painted
    /// nothing, for a stroke of grass that did.
    pub(super) fn stroke_foliage(
        &mut self,
        zone: Option<AssetId>,
        id: AssetId,
        kind: &str,
        painted: &Stroke,
    ) -> Result<Option<String>, String> {
        let document = self.documents.get::<FoliageDocument>(id).and_then(Document::value);
        let document = document.ok_or("the foliage document doesn't read now")?.clone();
        if let StrokedInto::Cover(layers) = stroked_into(&document, kind)? {
            let terrain = self.terrain_under(zone, id, kind)?;
            let (stroked, nothing) = stroke_grass(&mut self.documents, &document, terrain, &layers, painted)?;
            self.live_terrain(terrain, stroked);
            return Ok(nothing.map(|why| format!("the stroke of `{kind}` painted nothing: {why}")));
        }
        let grid = self
            .foliage_cooked(id)
            .map_err(|why| format!("{why}: a stroke takes the zone's grid from its cook"))?
            .grid;
        stroke(&mut self.documents, id, grid, kind, painted).map(|()| None)
    }

    /// A standalone foliage document may belong to several zones. Check the sources, including unsaved
    /// changes, before picking one to open. A cook may still point at an old owner.
    fn grass_zone(&mut self, foliage: AssetId) -> Result<AssetId, String> {
        let mut owner = None;
        for (path, id) in self.documents.sidecars().assets() {
            if self.documents.sidecars().kind(&path) != Some(Kind::Zone) {
                continue;
            }
            let source;
            let zone = if let Some(open) = self.documents.get::<ZoneDocument>(id) {
                open.value()
            } else {
                source =
                    std::fs::read_to_string(path).ok().and_then(|text| ZoneDocument::from_ron(&text).ok());
                source.as_ref()
            };
            let Some(zone) = zone.filter(|zone| zone.foliage == Some(foliage)) else { continue };
            if let Some((_, terrain)) = owner
                && terrain != zone.terrain
            {
                return Err(
                    "several zones use this foliage on different ground: stroke from the intended zone"
                        .to_owned(),
                );
            }
            owner = Some((id, zone.terrain));
        }
        let (zone, _) = owner.ok_or("open the zone that names this foliage first")?;
        self.open_named(zone, Kind::Zone)
    }

    /// Resolve both references from the initiating zone. The first open zone naming this foliage may
    /// have an entirely different terrain and undo history.
    pub(super) fn terrain_under(
        &mut self,
        zone: Option<AssetId>,
        id: AssetId,
        kind: &str,
    ) -> Result<AssetId, String> {
        let zone = match zone {
            Some(zone) => zone,
            None => self.grass_zone(id)?,
        };
        let document = self
            .documents
            .get::<ZoneDocument>(zone)
            .and_then(Document::value)
            .filter(|zone| zone.foliage == Some(id))
            .ok_or("the zone no longer names this foliage")?;
        let terrain = document.terrain.ok_or_else(|| {
            format!(
                "`{kind}` is grass, which grows on terrain alone, and the zone names none: give the zone a \
                 `terrain`, or place `{kind}` by a rule"
            )
        })?;
        self.open_named(terrain, Kind::Terrain)
    }

    /// The tiles with unsaved edits of the open terrains beside foliage document `id`, which strokes of its grass write:
    /// each open zone that names it can have a terrain of its own. None for any other document.
    pub(super) fn strokes_beside(&self, id: AssetId) -> Vec<AssetId> {
        if self.documents.get::<FoliageDocument>(id).is_none() {
            return Vec::new();
        }
        let terrains: BTreeSet<AssetId> = (self.documents.ids())
            .filter(|zone| self.open_foliage_of(*zone) == Some(id))
            .filter_map(|zone| self.open_terrain_of(zone))
            .collect();
        let tiles = terrains.into_iter().flat_map(|terrain| self.owned_tiles(terrain));
        tiles.filter(|tile| self.documents.is_dirty(*tile)).collect()
    }

    /// A wall stroke (M6 G10): `brush` cast against the zone's colliders and terrain, its vines written as stroke
    /// `name` of `kind` into the current foliage document's `walls`, one step of undo.
    pub(super) fn foliage_wall(&mut self, name: &str, kind: &str, brush: &WallBrush) {
        let Some(id) = self.current_foliage() else {
            return self.refuse("no foliage document to hang vines in");
        };
        if !self.take_typed() {
            return;
        }
        let ground = match self.foliage_faces(id) {
            Ok(ground) => ground,
            Err(why) => {
                return self.refuse(format!("{why}: a wall stroke meets the zone's colliders and terrain"));
            }
        };
        let vines = match wall::paint(&ground, brush) {
            Ok(vines) if vines.is_empty() => {
                return self.refuse(format!(
                    "the stroke met no face {}° or more from level",
                    wall::WALL_SLOPE_DEGREES
                ));
            }
            Ok(vines) => vines,
            Err(why) => return self.refuse(why.to_string()),
        };
        let list: PropertyPath = "walls".parse().expect("a path");
        let result = self.documents.together("hang vines on a wall", |set| {
            let document = set.edit(id).ok_or_else(|| Refused::ReadOnly("it isn't open".to_owned()))?;
            let foliage = document.as_any_mut().downcast_mut::<Document<FoliageDocument>>();
            let foliage =
                foliage.ok_or_else(|| Refused::ReadOnly("it isn't a foliage document".to_owned()))?;
            let Some(read) = foliage.value() else {
                return Err(Refused::Document("the foliage document doesn't read now".to_owned()));
            };
            if name_taken(read, name) {
                return Err(Refused::Document(format!(
                    "a wall stroke, rule or grass is called {name:?} already"
                )));
            }
            if read.kind_index(kind).is_none() {
                return Err(Refused::Document(format!("`{kind}` isn't one of the document's kinds")));
            }
            // The cook marks a hung kind a vine, every plant of it: a kind a rule or grass places isn't a wall's.
            let placed = (read.rules.iter().map(|rule| (&rule.name, &rule.kind)))
                .chain(read.grass.iter().map(|grass| (&grass.name, &grass.kind)))
                .find(|(_, placed)| *placed == kind);
            if let Some((by, _)) = placed {
                return Err(Refused::Document(format!(
                    "`{kind}` is placed by {by:?}: a wall's kind is its own"
                )));
            }
            let vines: Vec<String> = vines
                .iter()
                .map(|vine| {
                    let [x, y, z] = vine.position;
                    format!("(position: ({x:?}, {y:?}, {z:?}), yaw: {})", vine.yaw)
                })
                .collect();
            let literal = format!("(name: {name:?}, kind: {kind:?}, vines: [{}])", vines.join(", "));
            let at = read.walls.len();
            foliage.insert_literal("hang vines on a wall", &list, at, &literal)
        });
        self.after_property_edit(Some(id), result.map(|_| ()).map_err(|error| error.to_string()));
    }

    /// The colliders and the terrain (M6 G11) of the zone whose cook names the foliage document `id`, as that cook
    /// holds them.
    fn foliage_faces(&mut self, id: AssetId) -> Result<Ground, String> {
        let zone = self.foliage_cooked(id)?.zone;
        let Some((_, Ok(cook))) = &self.foliage.cook else { unreachable!("opened by the find") };
        let bytes = cook.read_zone(zone)?.ok_or_else(|| format!("the cook has no zone {zone}"))?;
        let read = Zone::read(&bytes).map_err(|error| format!("zone {zone}: {error}"))?;
        let terrain = read.simulation.terrain.as_ref().map(|field| Arc::new(field.to_field()));
        let ground = match read.simulation.colliders.as_ref().copied() {
            Some(id) => {
                let bytes = cook.read(id)?.ok_or_else(|| format!("the cook has no colliders {id}"))?;
                Ground::from_cooked(&bytes)?
            }
            None if terrain.is_some() => Ground::none(),
            None => return Err("the zone has no colliders and no terrain".to_owned()),
        };
        Ok(ground.on_terrain(terrain))
    }

    pub(super) fn add_foliage_rule(&mut self, name: &str, kind: &str) {
        let Some(id) = self.current_foliage() else {
            return self.refuse("no foliage document to add a rule to");
        };
        if !self.take_typed() {
            return;
        }
        let list: PropertyPath = "rules".parse().expect("a path");
        let result = self.documents.together("add a foliage rule", |set| {
            let document = set.edit(id).ok_or_else(|| Refused::ReadOnly("it isn't open".to_owned()))?;
            let foliage = document.as_any_mut().downcast_mut::<Document<FoliageDocument>>();
            let foliage =
                foliage.ok_or_else(|| Refused::ReadOnly("it isn't a foliage document".to_owned()))?;
            let Some(read) = foliage.value() else {
                return Err(Refused::Document("the foliage document doesn't read now".to_owned()));
            };
            if name_taken(read, name) {
                return Err(Refused::Document(format!(
                    "a rule, grass or wall stroke is called {name:?} already"
                )));
            }
            if read.kind_index(kind).is_none() {
                return Err(Refused::Document(format!("`{kind}` isn't one of the document's kinds")));
            }
            let Some(layer) = read.layers.first() else {
                return Err(Refused::Document("the document has no layer for a rule to place on".to_owned()));
            };
            let literal = format!(
                "(name: {name:?}, kind: {kind:?}, on: [{:?}], per_100m2: 1.0, spacing: 2.0)",
                layer.name
            );
            let at = read.rules.len();
            foliage.insert_literal("add a foliage rule", &list, at, &literal)
        });
        self.after_property_edit(Some(id), result.map(|_| ()).map_err(|error| error.to_string()));
    }

    /// What the cook made of the foliage document `id`, opening the cook again once a landing.
    fn foliage_cooked(&mut self, id: AssetId) -> Result<CookedFoliage, String> {
        let landed = self.preview_generation();
        if self.foliage.cook.as_ref().is_none_or(|(at, _)| *at != landed) {
            let cook = match &self.content {
                Some(dir) => Cook::open(dir),
                None => Err("no cook found: `cargo xtask content --cook editor` makes one".to_owned()),
            };
            self.foliage.cook = Some((landed, cook));
        }
        let cook = match &self.foliage.cook {
            Some((_, Ok(cook))) => cook,
            Some((_, Err(why))) => return Err(why.clone()),
            None => unreachable!("just opened"),
        };
        CookedFoliage::find(cook, id)?.ok_or_else(|| "no zone of the cook names this foliage".to_owned())
    }

    /// The plan of the cell shown, made again only when the cook, the cell, the document or the size moves.
    fn foliage_shown(&mut self, id: AssetId, size: u32) {
        let revision = self.documents.file(id).map_or(0, |file| file.revision());
        let key =
            Key { foliage: id, landed: self.preview_generation(), cell: self.foliage.cell, revision, size };
        if self.foliage.shown.as_ref().is_some_and(|shown| shown.key == key) {
            return;
        }
        let made = self.foliage_cooked(id).and_then(|cooked| {
            let cell = cooked.cell_shown(key.cell)?;
            let grass =
                self.grown(PreviewKey { foliage: id, landed: key.landed, cell: key.cell }, &cooked, cell);
            let Some(Ok(cook)) = self.foliage.cook.as_ref().map(|(_, cook)| cook) else {
                return Err("the cook went".to_owned());
            };
            let bytes = cooked.read_set(cook, cell)?;
            let set = ScatterSet::read(&bytes).map_err(|error| error.to_string())?;
            let document = self.documents.get::<FoliageDocument>(id).and_then(Document::last_good);
            let document = document.ok_or("the foliage document has never read")?;
            let clumps = grass.as_deref().unwrap_or_default();
            let plan = plan(set, clumps, document, cooked.grid, cell, size);
            let grass = grass.map(|clumps| clumps.len());
            Ok(Made { cooked, cell, plan, grass })
        });
        self.foliage.shown = Some(Shown { key, made, fresh: true });
    }

    pub(super) fn foliage_panel(&mut self, ui: &mut Ui) {
        let Some(id) = self.current_foliage() else {
            ui.label("Open a foliage document (.foliage.ron) to see its rules and its plants as cooked.");
            return;
        };
        let Some(document) = self.documents.get::<FoliageDocument>(id).and_then(Document::last_good).cloned()
        else {
            ui.label("The foliage document has never read: fix it in Properties.");
            return;
        };
        let mut asked = Vec::new();
        let size = (ui.available_width().floor() as u32).clamp(32, PLAN_SIZE);
        self.foliage_shown(id, size);
        self.foliage_brush_ui(ui, &document);
        self.foliage_view_ui(ui, &mut asked);
        self.foliage_plan_ui(ui, &mut asked);
        ui.separator();
        ui.label(RichText::new("Kinds").strong());
        for (index, kind) in document.kinds.iter().enumerate() {
            ui.horizontal(|ui| {
                let [r, g, b] = kind_colour(index);
                let (swatch, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().rect_filled(swatch, 2.0, Color32::from_rgb(r, g, b));
                let model = match kind.model {
                    FoliageModel::Tree(_) if kind.trunk.is_some() => "tree, with a trunk",
                    FoliageModel::Tree(_) => "tree",
                    FoliageModel::Cover(_) => "ground cover",
                };
                // The zone's choice of its materials' palettes (M6 G4b), each material's first where it names none
                // (whatever that one is called): a name is quoted, so a palette named `first` doesn't read as none.
                let palette = match &kind.palette {
                    Some(name) => format!("palette {name:?}"),
                    None => "its materials' first palettes".to_owned(),
                };
                ui.label(format!("{}: {model}, {palette}", kind.name));
            });
        }
        ui.label(RichText::new("Layers").strong());
        for layer in &document.layers {
            ui.label(format!("{}: {} outlines", layer.name, layer.outlines.len()));
        }
        ui.label(RichText::new("Rules").strong());
        for (index, rule) in document.rules.iter().enumerate() {
            // One row, never wrapped: its name, then what acts on it.
            ui.horizontal(|ui| {
                ui.label(format!("{} ({})", rule.name, rule.kind));
                if ui.button("Remove").clicked() {
                    asked.push(Command::RemoveEntry(format!("rules[{index}]")));
                }
                for (name, value, speed) in
                    [("per_100m2", rule.per_100m2, 0.1), ("spacing", rule.spacing, 0.05)]
                {
                    let mut value = value;
                    let number = egui::DragValue::new(&mut value)
                        .speed(speed)
                        .max_decimals(2)
                        .prefix(format!("{name} "));
                    let response = ui.add(number);
                    self.number_gesture(&response, EDIT_RULE, id);
                    if response.changed() {
                        let path = format!("rules[{index}].{name}");
                        asked.push(Command::SetProperty { path, value: format!("{value:?}") });
                    }
                }
            });
        }
        if let Some(kind) = document.kinds.first()
            && ui.button("Add a rule").clicked()
        {
            let name = (document.rules.len() + 1..)
                .map(|n| format!("rule {n}"))
                .find(|name| !name_taken(&document, name))
                .expect("a free name");
            asked.push(Command::AddFoliageRule { name, kind: kind.name.clone() });
        }
        ui.label(RichText::new(format!("Strokes: {} cells' tiles", document.strokes.len())).weak());
        let kept = self.foliage_kept();
        if !kept.is_empty() {
            let names: Vec<String> = (kept.iter())
                .filter_map(|tile| self.documents.path(*tile)?.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .collect();
            let them = if kept.len() == 1 { "it" } else { "them" };
            ui.label(format!(
                "Unsaved, though no stroke names {them} now: {}. Saving this document writes {them}, and closing it \
                 without saving lets {them} go.",
                names.join(", ")
            ));
        }
        for command in asked {
            self.act(command);
        }
    }

    /// The row that picks what a stroke on the plan paints.
    fn foliage_brush_ui(&mut self, ui: &mut Ui, document: &FoliageDocument) {
        let brush = &mut self.foliage.brush;
        if brush.kind.as_ref().is_none_or(|kind| document.kind_index(kind).is_none()) {
            brush.kind = document.kinds.first().map(|kind| kind.name.clone());
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Stroke");
            egui::ComboBox::from_id_salt("foliage stroke kind")
                .selected_text(brush.kind.as_deref().unwrap_or("no kind"))
                .show_ui(ui, |ui| {
                    for kind in &document.kinds {
                        let picked = brush.kind.as_deref() == Some(kind.name.as_str());
                        if ui.selectable_label(picked, &kind.name).clicked() {
                            brush.kind = Some(kind.name.clone());
                        }
                    }
                });
            ui.add(egui::DragValue::new(&mut brush.radius).range(0.5..=64.0).speed(0.1).prefix("radius "));
            ui.add(egui::DragValue::new(&mut brush.density).speed(1.0).prefix("density "));
        });
        if let Some(note) = brush.kind.as_deref().and_then(|kind| stroke_note(document, kind)) {
            ui.label(RichText::new(note).small().weak());
        }
    }

    /// What the viewport shows of the cell's plants: a level, Auto by distance, and the canopy proxies (M6
    /// G2c).
    fn foliage_view_ui(&self, ui: &mut Ui, asked: &mut Vec<Command>) {
        let shown = self.foliage.view;
        let (mut level, mut proxies) = (shown.level, shown.proxies);
        let named =
            |level: Option<u8>| level.map_or_else(|| "Auto".to_owned(), |level| format!("LOD{level}"));
        ui.horizontal_wrapped(|ui| {
            ui.label("Viewport");
            egui::ComboBox::from_id_salt("foliage preview level")
                .selected_text(named(level))
                .show_ui(ui, |ui| {
                    for picked in LEVELS {
                        ui.selectable_value(&mut level, picked, named(picked));
                    }
                })
                .response
                .on_hover_text(
                    "Every plant at this level, a kind with fewer at its last; Auto chooses by distance",
                );
            ui.checkbox(&mut proxies, "Proxies").on_hover_text(
                "Trees draw the canopy proxies they cast in the shadows, in their cards' place",
            );
        });
        if (level, proxies) != (shown.level, shown.proxies) {
            asked.push(Command::FoliageView { level, proxies });
        }
    }

    /// The cell picker and the plan, or why there's none.
    fn foliage_plan_ui(&mut self, ui: &mut Ui, asked: &mut Vec<Command>) {
        let Some(shown) = &mut self.foliage.shown else { return };
        let made = match &shown.made {
            Ok(made) => made,
            Err(why) => {
                ui.label(RichText::new(format!("No plan: {why}.")).weak());
                return;
            }
        };
        let picked = made.cell;
        egui::ComboBox::from_id_salt("foliage cell")
            .selected_text(format!("cell ({}, {})", picked.x, picked.z))
            .show_ui(ui, |ui| {
                for (cell, _) in &made.cooked.cells {
                    if ui
                        .selectable_label(*cell == picked, format!("cell ({}, {})", cell.x, cell.z))
                        .clicked()
                    {
                        asked.push(Command::FoliageCell(Some([cell.x, cell.z])));
                    }
                }
            });
        let plan = &made.plan;
        let image = || egui::ColorImage::from_rgba_unmultiplied([plan.size as usize; 2], &plan.rgba);
        let texture = match &mut self.foliage.texture {
            Some((ctx, texture)) if ctx == ui.ctx() => {
                if shown.fresh {
                    texture.set(image(), egui::TextureOptions::NEAREST);
                }
                &*texture
            }
            _ => {
                let made = ui.ctx().load_texture("foliage plan", image(), egui::TextureOptions::NEAREST);
                &self.foliage.texture.insert((ui.ctx().clone(), made)).1
            }
        };
        shown.fresh = false;
        let side = plan.size as f32;
        let (space, _) = ui.allocate_exact_size(vec2(side + 1.0, side + 1.0), Sense::hover());
        // On whole points, so each texel is one pixel of a capture.
        let rect = egui::Rect::from_min_size(space.min.ceil(), vec2(side, side));
        let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(texture.id(), rect, whole, Color32::WHITE);
        let response = ui.interact(rect, ui.scope_id().with("foliage plan"), Sense::click_and_drag());
        // Where a point of the plan is on the ground: rows run from the cell's -Z edge, as the plan draws them.
        let cell_size = made.cooked.grid.cell_size;
        let ground = |at: egui::Pos2| {
            let per_metre = side / cell_size;
            let origin = [picked.x as f32 * cell_size, picked.z as f32 * cell_size];
            [origin[0] + (at.x - rect.min.x) / per_metre, origin[1] + (at.y - rect.min.y) / per_metre]
        };
        // egui stops a drag at Escape as at a release, and still takes a quick press that hasn't moved as a click.
        let (pressed, escape) =
            ui.input(|input| (input.pointer.any_pressed(), input.key_pressed(egui::Key::Escape)));
        self.foliage.escaped = escape || (self.foliage.escaped && !pressed);
        let dropped = self.foliage.escaped;
        if response.drag_started() {
            self.foliage.stroking = ui.input(|input| input.pointer.press_origin()).map(ground);
        }
        let ended = if response.drag_stopped() {
            let from = self.foliage.stroking.take().filter(|_| !dropped);
            from.zip(response.interact_pointer_pos().map(ground))
        } else if response.clicked() && !dropped {
            response.interact_pointer_pos().map(ground).map(|at| (at, at))
        } else {
            None
        };
        let brush = &self.foliage.brush;
        if let (Some((from, to)), Some(kind)) = (ended, &brush.kind) {
            asked.push(Command::FoliageStroke {
                kind: kind.clone(),
                from,
                to,
                radius: brush.radius,
                density: brush.density,
            });
        }
        self.foliage.drawn = Some(rect);
        match &made.grass {
            Ok(0) => {}
            Ok(clumps) => {
                let note = format!("Grass: {clumps} clumps, one in {GRASS_SHARE} drawn");
                ui.label(RichText::new(note).small().weak());
            }
            Err(why) => {
                ui.label(RichText::new(format!("No grass on the plan: {why}.")).small().weak());
            }
        }
    }
}

/// What the stroke row says of a kind whose stroke isn't the document's own tiles' (M6 G8): the cover it paints, with
/// what else grows there, or why it can't be stroked. Nothing for a kind its rules place.
fn stroke_note(document: &FoliageDocument, kind: &str) -> Option<String> {
    let layers = match stroked_into(document, kind) {
        Ok(StrokedInto::Tiles) => return None,
        Ok(StrokedInto::Cover(layers)) => layers,
        Err(why) => return Some(format!("{why}.")),
    };
    let names: Vec<&str> = (layers.iter())
        .filter_map(|&layer| Some(document.layers.get(usize::from(layer))?.name.as_str()))
        .collect();
    let first = names.first()?;
    let on = match names.as_slice() {
        [only] => format!("`{only}`"),
        _ => format!("the first of `{}` whose outline holds the ground, else `{first}`", names.join("`, `")),
    };
    let beside: Vec<&str> = (document.grass.iter())
        .filter(|grass| grass.kind != kind && grass.on.iter().any(|on| names.contains(&on.as_str())))
        .map(|grass| grass.name.as_str())
        .collect();
    let beside = match beside.as_slice() {
        [] => String::new(),
        grass => format!(" Grass `{}` grows there too.", grass.join("`, `")),
    };
    Some(format!("A stroke paints the terrain's cover on {on}: 0 clears it, 255 is full.{beside}"))
}
