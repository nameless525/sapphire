//! The brush on a zone's viewport (M6 T13b, [`crate::brush`]): taken up from the zone pane's brush row
//! ([`Command::Brush`]), it paints the zone's terrain with one of W14's edits, or its foliage document with a kind
//! at a density (G7's strokes, on the viewport as well as the foliage pane's plan). While it's up, the viewport
//! draws its disc on the ground under the pointer and leaves picking and the gizmo alone; a press starts a stroke
//! ([`Command::BrushDown`]), each frame the pointer moves carries it on ([`Command::BrushTo`], a dab a quarter
//! radius of travel, at most one a frame) and the release ends it ([`Command::BrushUp`]). The commands carry rays,
//! as a click's do, so a script strokes as a hand does.
//!
//! **One step.** A stroke is one gesture of the document set: every dab's writes, into every tile it touched, shared
//! edges in both, are one step of undo, which the zone's history reaches ([`Editor::history_members`]: a zone's
//! terrain and its tiles keep one history with it). An undo or a save mid-stroke ends the step; the rest of the drag
//! is a step of its own.
//!
//! **Its end saves and cooks.** The editor's cook reads files, so at a stroke's end the document it painted is saved
//! with its tiles (a terrain's with its tiles, a foliage document's with its), and that save asks for a cook as any
//! does (M6 T5): never a dab's. The cook remakes the zone's terrain field and its navigation (the simulation's half
//! holds the heights whole, and navigation bakes over them), or the cells' foliage. A file changed on disk or not
//! reading refuses the save whole, before anything's written. A write that fails midway keeps what it wrote, the
//! rest still dirty for the next save, and the cook asked for what was written; it says so. The tiles go first, so
//! no document names a tile not written. A save that writes every file beside its own first and renames them
//! together (the zone's save, T8b, needs it too) is owed.
//!
//! **Where a stroke ends.** A release dabs where the pointer last was if that's at least half the spacing past the
//! last dab, so a stroke reaches its release and a tap that jitters is still one dab. From the viewport, at most one
//! dab a command (and one command a pass; a script's `BrushDown` over a stroke with a point left to dab is two), so a
//! terrain drag faster than a quarter radius a pass leaves the ground between its dabs alone; a foliage dab is a
//! capsule from the last one, so it leaves no gap. Escape cancels a stroke: its gesture is taken back to where it
//! began (as `Cancel` takes a drag's), leaving no step and nothing saved. A stroke whose viewport stops drawing
//! mid-stroke (hidden, or its texture lost) stays under way, unsaved, until the viewport draws again and its button
//! is up. A tap whose press and release come in one pass is a stroke of one dab, at the tap's pressure.
//!
//! **What a dab reads.** Where the pointer's ray meets the terrain is found on its heights as the editor holds them
//! ([`Heights`]): its tiles as they are now, each from its open document or else its file, never the cooked field.
//! They agree with the cook's once a cook has taken the files as they are. A cell is read again only when its tile's
//! document changed, so a dab reads again only the tiles it wrote. Off the terrain, or in a zone with none, a stroke
//! lands on the zone's level (y = 0).

use egui::{RichText, Ui};
use sapphire_assets::AssetId;
use sapphire_document::{Document, DocumentSet};
use sapphire_math::Vec3;
use sapphire_zone::foliage::edit::Stroke;
use sapphire_zone::terrain::edit::{Brush, Edit};
use sapphire_zone::{FoliageDocument, ZoneDocument};

use super::{Editor, zone};
use crate::brush::{BrushSettings, Disc, MIN_BIT_STRENGTH, Paints, dab_due};
use crate::commands::Command;
use crate::foliage::{StrokedInto, stroked_into};
use crate::gizmo::{Ray, ViewCamera};
use crate::ground::{Heights, Meeting, REACH};

/// What a stroke's dabs did, counted since the editor started (M6 T13b): what its frames cost is in what they write.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrushStats {
    /// Strokes ended.
    pub strokes: u64,
    /// Dabs that landed.
    pub dabs: u64,
    /// Tiles a terrain dab wrote, summed.
    pub tiles_written: u64,
    /// The most tiles one terrain dab wrote.
    pub most_tiles_a_dab: u64,
    /// The most dabs one command landed, counted about each command: one from the viewport (a script's `BrushDown`
    /// over a stroke with a point left to dab lands two).
    pub most_dabs_a_command: u64,
    /// Cells of the terrain's heights read from their tiles.
    pub cells_read: u64,
}

/// The document a brush paints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Terrain(AssetId),
    Foliage(AssetId, Option<AssetId>),
}

impl Target {
    const fn document(self) -> AssetId {
        match self {
            Self::Terrain(id) | Self::Foliage(id, _) => id,
        }
    }
}

/// A stroke under way.
#[derive(Clone, Copy, Debug)]
struct Stroking {
    /// Where its last dab landed, in X and Z, if one has.
    last: Option<[f32; 2]>,
    /// The point it went to last and didn't dab, with its pressure, which its release dabs if it's far enough on.
    pending: Option<(Vec3, f32)>,
}

/// The brush's state (see the [module docs](self)).
#[derive(Debug, Default)]
pub(super) struct BrushPanel {
    /// What it paints while it's up.
    settings: Option<BrushSettings>,
    /// The zone it was taken up on, and the document it paints.
    target: Option<(AssetId, Target)>,
    stroke: Option<Stroking>,
    /// The zone's terrain's heights.
    heights: Heights,
    /// Its disc under the pointer, while it's over the ground.
    disc: Option<Disc>,
    /// Where the viewport last sent the brush, until the press ends.
    held: Option<egui::Pos2>,
    /// A pen's pressure this pass, as the window hands it beside egui's events (`None`: a mouse, which presses at
    /// 1).
    pen: Option<f32>,
    stats: BrushStats,
    /// What the row's controls show while the brush is down, so taking it up again takes what was set.
    shown: BrushSettings,
}

impl BrushPanel {
    /// Looks at the files of the ground's tiles that aren't open ([`Heights::look_at_files`]).
    pub(super) fn look_at_tiles(&mut self) {
        self.heights.look_at_files();
    }

    /// Whether a stroke is under way: a script's passes hold the button for it, as a hand does.
    pub(super) const fn stroking(&self) -> bool {
        self.stroke.is_some()
    }

    /// Its disc, while it's up and over the ground.
    pub(super) fn disc(&self) -> Option<&Disc> {
        self.disc.as_ref()
    }

    /// The brush's share of the viewport's pointer, before picking and the gizmo, over zone `zone` (the current one)
    /// whose open terrain is `terrain`: while it's up, its disc follows the pointer over the ground, and a press, a
    /// drag and a release are a stroke, as commands in `asked`. Says whether it took the pointer.
    #[allow(
        clippy::too_many_arguments,
        reason = "the viewport's pointer and camera, and what the editor holds"
    )]
    pub(super) fn pointer(
        &mut self,
        documents: &DocumentSet,
        zone: Option<AssetId>,
        terrain: Option<AssetId>,
        response: &egui::Response,
        camera: Option<&ViewCamera>,
        rect: egui::Rect,
        asked: &mut Vec<Command>,
    ) -> bool {
        let up = self.settings.is_some() && zone.is_some() && self.target.map(|(at, _)| at) == zone;
        let (Some(camera), Some(settings), true) = (camera, self.settings.clone(), up) else {
            self.disc = None;
            if self.held.take().is_some() {
                asked.push(Command::BrushUp);
            }
            return false;
        };
        let pointer = response.ctx.input(|input| input.pointer.clone());
        let pressure = self.pen.unwrap_or(1.0);
        let over = pointer.interact_pos().or_else(|| pointer.hover_pos()).filter(|at| rect.contains(*at));
        let held = self.held.is_some();
        self.disc = over.and_then(|at| {
            let ray = camera.ray(at, rect);
            let hit = terrain.and_then(|terrain| self.heights.cast(documents, terrain, ray).ok());
            let (field, meeting) = hit.unzip();
            let point = level_or_ground(meeting.unwrap_or(Meeting::Nothing), ray).ok()?;
            Some(Disc::of(&settings, point, field.as_deref(), held))
        });
        // A press is the brush's only on the viewport itself, not on a window or a popup lying over it. It's read
        // from the pass's events: egui's own press origin is the last press of any button, and it forgets a press
        // released in the pass it came in. Such a tap's stroke starts and ends here: one dab, at its own pressure.
        if !held
            && pointer.primary_pressed()
            && let Some(at) = response
                .ctx
                .input(|input| pressed_at(&input.events))
                .or_else(|| pointer.press_origin())
                .filter(|at| crate::viewport::uncovered(response, *at))
        {
            let ray = camera.ray(at, rect);
            asked.push(Command::BrushDown {
                from: ray.origin.to_array(),
                toward: ray.direction.to_array(),
                pressure,
            });
            if pointer.primary_down() {
                self.held = Some(at);
            } else {
                asked.push(Command::BrushUp);
            }
            return true;
        }
        let Some(sent) = self.held else { return false };
        // A press the editor didn't take (its `BrushDown` refused) is no stroke, so its reason stands.
        if self.stroke.is_none() && !asked.iter().any(|command| matches!(command, Command::BrushDown { .. }))
        {
            self.held = None;
            return false;
        }
        if response.ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            asked.push(Command::BrushCancel);
            self.held = None;
            return true;
        }
        if let Some(at) = response.ctx.input(crate::input::drag_position)
            && at != sent
        {
            self.held = Some(at);
            let ray = camera.ray(at, rect);
            asked.push(Command::BrushTo {
                from: ray.origin.to_array(),
                toward: ray.direction.to_array(),
                pressure,
            });
        }
        if !pointer.primary_down() {
            asked.push(Command::BrushUp);
            self.held = None;
        }
        true
    }
}

/// Where the primary button was last pressed among a pass's `events`.
fn pressed_at(events: &[egui::Event]) -> Option<egui::Pos2> {
    events.iter().rev().find_map(|event| match event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => {
            Some(*pos)
        }
        _ => None,
    })
}

impl Editor {
    /// What the brush's strokes have done, counted.
    #[must_use]
    pub fn brush_stats(&self) -> BrushStats {
        BrushStats { cells_read: self.brush.heights.cells_read(), ..self.brush.stats }
    }

    /// Hands the brush a pen's pressure for this pass (`None`: no pen down), from the window, which keeps egui's
    /// events a mouse's.
    pub fn set_pen_pressure(&mut self, pressure: Option<f32>) {
        self.brush.pen =
            pressure.filter(|pressure| pressure.is_finite()).map(|pressure| pressure.clamp(0.0, 1.0));
    }

    /// Counts the dabs command just ran landed, `before` being the count before it ran.
    pub(super) fn count_dabs(&mut self, before: u64) {
        let landed = self.brush.stats.dabs - before;
        self.brush.stats.most_dabs_a_command = self.brush.stats.most_dabs_a_command.max(landed);
    }

    /// The brush, while it's up.
    #[must_use]
    pub fn brush(&self) -> Option<&BrushSettings> {
        self.brush.settings.as_ref()
    }

    /// The brush's disc on the viewport, while it's up and over the ground.
    #[must_use]
    pub fn brush_disc(&self) -> Option<&Disc> {
        self.brush.disc.as_ref()
    }

    /// Takes the brush up on the current zone painting what `settings` says, or puts it down: what [`Command::Brush`]
    /// does.
    pub(super) fn take_brush(&mut self, settings: Option<&BrushSettings>) {
        if self.brush.stroke.is_some() {
            self.brush_up();
        }
        let Some(settings) = settings else {
            self.brush.settings = None;
            self.brush.target = None;
            self.brush.disc = None;
            return;
        };
        if let Err(why) = settings.check() {
            return self.refuse(why);
        }
        if !self.take_typed() {
            return;
        }
        let Some(zone) = self.current_zone() else { return self.refuse("the brush paints a zone: open one") };
        let target = match &settings.paints {
            Paints::Terrain(edit) => self.stroked_terrain().and_then(|terrain| {
                let read =
                    self.documents.get::<sapphire_zone::TerrainDocument>(terrain).and_then(Document::value);
                let read = read.ok_or("the terrain document doesn't read now")?;
                edit.check(read.heights).map_err(|error| error.to_string())?;
                Ok(Target::Terrain(terrain))
            }),
            Paints::Foliage { kind, .. } => self.stroked_foliage().and_then(|foliage| {
                let read = self.documents.get::<FoliageDocument>(foliage).and_then(Document::value);
                let read = read.ok_or("the foliage document doesn't read now")?;
                let grass = match stroked_into(read, kind)? {
                    StrokedInto::Cover(_) => Some(self.terrain_under(Some(zone), foliage, kind)?),
                    StrokedInto::Tiles => {
                        // The brush follows the terrain even when the foliage has its own tiles.
                        let _ = self.stroked_terrain();
                        None
                    }
                };
                Ok(Target::Foliage(foliage, grass))
            }),
        };
        let target = match target {
            Ok(target) => target,
            Err(why) => return self.refuse(why),
        };
        self.brush.settings = Some(settings.clone());
        self.brush.shown = settings.clone();
        self.brush.target = Some((zone, target));
    }

    /// Terrain document `terrain`'s heights as the editor holds them, read again where its tiles changed.
    pub(super) fn brush_heights(
        &mut self,
        terrain: AssetId,
    ) -> Result<std::sync::Arc<sapphire_zone::terrain::CookedTerrainField>, String> {
        self.brush.heights.follow(&self.documents, terrain)
    }

    /// Where a ray from `from` toward `toward` meets the ground a brush paints: the zone's terrain, or its level
    /// (y = 0) off it; or why nowhere.
    fn brush_point(&mut self, zone: AssetId, from: [f32; 3], toward: [f32; 3]) -> Result<Vec3, String> {
        let ray = zone::ray_of(from, toward).ok_or("a stroke's ray must be numbers, and point somewhere")?;
        let meeting = self
            .open_terrain_of(zone)
            .and_then(|terrain| self.brush.heights.cast(&self.documents, terrain, ray).ok())
            .map_or(Meeting::Nothing, |(_, meeting)| meeting);
        level_or_ground(meeting, ray)
    }

    /// Recheck the binding after edits, undo or a file reload. Never use another zone's references
    /// to carry on or save a stroke. A detached brush has to be taken up again deliberately.
    fn check_brush(&mut self, zone: AssetId, settings: &BrushSettings) -> bool {
        let read = self.documents.get::<ZoneDocument>(zone).and_then(Document::value);
        let valid = read.is_some_and(|read| {
            let terrain_reads = |id| {
                read.terrain == Some(id)
                    && self
                        .documents
                        .get::<sapphire_zone::TerrainDocument>(id)
                        .and_then(Document::value)
                        .is_some()
            };
            match (self.brush.target, &settings.paints) {
                (Some((_, Target::Terrain(id))), Paints::Terrain(_)) => terrain_reads(id),
                (Some((_, Target::Foliage(id, grass))), Paints::Foliage { kind, .. })
                    if read.foliage == Some(id) =>
                {
                    let Some(foliage) = self.documents.get::<FoliageDocument>(id).and_then(Document::value)
                    else {
                        return false;
                    };
                    match stroked_into(foliage, kind) {
                        Ok(StrokedInto::Tiles) => grass.is_none(),
                        Ok(StrokedInto::Cover(_)) => grass.is_some_and(terrain_reads),
                        Err(_) => false,
                    }
                }
                _ => false,
            }
        });
        if !valid {
            if self.brush.stroking() {
                self.brush_cancel();
            }
            self.take_brush(None);
            self.refuse("the brush's target changed or doesn't read: take up the brush again");
        }
        valid
    }

    /// Starts a stroke: what [`Command::BrushDown`] does.
    pub(super) fn brush_down(&mut self, from: [f32; 3], toward: [f32; 3], pressure: f32) {
        let (Some(settings), Some((zone, _))) = (self.brush.settings.clone(), self.brush.target) else {
            return self.refuse("the brush isn't up: take it up from the zone pane first");
        };
        if !self.take_typed() {
            return;
        }
        if self.current_zone() != Some(zone) {
            return self.refuse("the brush was taken up on another zone");
        }
        if !self.check_brush(zone, &settings) {
            return;
        }
        if self.brush.stroke.is_some() {
            self.brush_up();
        }
        let at = match self.brush_point(zone, from, toward) {
            Ok(at) => at,
            Err(why) => return self.refuse(why),
        };
        self.documents.begin_gesture(settings.label());
        self.brush.stroke = Some(Stroking { last: None, pending: None });
        // A new stroke: its first dab on each tile goes to a game whole.
        self.live_whole.clear();
        self.dab(&settings, at, pressure);
    }

    /// Carries the stroke on: what [`Command::BrushTo`] does.
    pub(super) fn brush_to(&mut self, from: [f32; 3], toward: [f32; 3], pressure: f32) {
        let (Some(settings), Some((zone, _)), Some(stroke)) =
            (self.brush.settings.clone(), self.brush.target, self.brush.stroke)
        else {
            return self.refuse("no stroke of the brush is under way");
        };
        if !self.check_brush(zone, &settings) {
            return;
        }
        let at = match self.brush_point(zone, from, toward) {
            Ok(at) => at,
            Err(why) => return self.refuse(why),
        };
        if !dab_due(stroke.last, [at.x, at.z], settings.spacing()) {
            if let Some(stroke) = &mut self.brush.stroke {
                stroke.pending = Some((at, pressure));
            }
            return;
        }
        self.dab_on(&settings, at, pressure);
    }

    /// A dab inside the stroke's step, begun again if an undo or a save ended it under the stroke: the rest of the
    /// drag is a step of its own.
    fn dab_on(&mut self, settings: &BrushSettings, at: Vec3, pressure: f32) {
        if !self.documents.in_gesture() {
            self.documents.begin_gesture(settings.label());
        }
        self.dab(settings, at, pressure);
    }

    /// Cancels the stroke: its gesture is taken back to where it began, every document it wrote as it was, with no
    /// step made and the redo kept, and nothing is saved. What [`Command::BrushCancel`] (Escape mid-stroke) does.
    pub(super) fn brush_cancel(&mut self) {
        if self.brush.stroke.take().is_none() {
            return self.refuse("no stroke of the brush is under way");
        }
        self.cancel_gestures();
    }

    /// Ends the stroke, saving what it painted: what [`Command::BrushUp`] does.
    pub(super) fn brush_up(&mut self) {
        if self.brush.stroking()
            && let (Some((zone, _)), Some(settings)) = (self.brush.target, self.brush.settings.clone())
            && !self.check_brush(zone, &settings)
        {
            return;
        }
        // Where it was let go, if that wasn't dabbed and is half the spacing on from the last dab: the stroke reaches
        // its release, and a tap that jitters is still one dab.
        if let (Some(settings), Some(Stroking { pending: Some((at, pressure)), last })) =
            (self.brush.settings.clone(), self.brush.stroke)
            && dab_due(last, [at.x, at.z], 0.5 * settings.spacing())
        {
            self.dab_on(&settings, at, pressure);
        }
        let Some(stroke) = self.brush.stroke.take() else { return };
        self.end_gestures();
        self.brush.stats.strokes += 1;
        let Some((_, target)) = self.brush.target else { return };
        if stroke.last.is_none() {
            return;
        }
        // Its tiles before the document that names them, so a write that fails midway leaves no document naming a
        // tile that isn't written.
        let document = target.document();
        // A stroke of grass wrote the tiles of the terrain beside the foliage document (M6 G8).
        let terrain = match target {
            Target::Foliage(_, grass) => grass,
            Target::Terrain(_) => None,
        };
        let mut saves: Vec<AssetId> = (self.owned_tiles(document).into_iter())
            .chain(terrain.into_iter().flat_map(|terrain| self.owned_tiles(terrain)))
            .chain(std::iter::once(document))
            .filter(|id| self.documents.is_dirty(*id))
            .collect();
        saves.dedup();
        if saves.is_empty() {
            return;
        }
        let all = saves.len();
        if let Err(why) = self.save_these(saves.clone()) {
            let written = saves.iter().filter(|id| !self.documents.is_dirty(**id)).count();
            if written == 0 {
                self.refuse(format!("the stroke isn't saved, so it isn't cooked: {why}"));
            } else {
                self.refuse(format!(
                    "the stroke saved {written} of its {all} files; the rest stay unsaved, and the cook was asked \
                     for what was written: {why}"
                ));
            }
        }
    }

    /// One dab of `settings` at `at`, pressed at `pressure`, inside the stroke's step.
    fn dab(&mut self, settings: &BrushSettings, at: Vec3, pressure: f32) {
        let Some((zone, target)) = self.brush.target else { return };
        let last = self.brush.stroke.and_then(|stroke| stroke.last);
        let centre = [at.x, at.z];
        let result = match (&settings.paints, target) {
            (Paints::Terrain(edit), Target::Terrain(terrain)) => {
                let brush = Brush {
                    centre,
                    radius: settings.radius,
                    strength: settings.dab_strength(pressure),
                    falloff: settings.falloff,
                };
                let written = crate::terrain::stroke(&mut self.documents, terrain, *edit, &brush);
                written.map(|stroked| {
                    let tiles = stroked.tiles.len() as u64;
                    self.brush.stats.tiles_written += tiles;
                    self.brush.stats.most_tiles_a_dab = self.brush.stats.most_tiles_a_dab.max(tiles);
                    self.live_terrain(terrain, stroked);
                })
            }
            (Paints::Foliage { kind, density }, Target::Foliage(foliage, _)) => {
                let stroke = Stroke {
                    from: last.unwrap_or(centre),
                    to: centre,
                    radius: settings.radius,
                    density: *density,
                };
                // What a dab doesn't paint isn't said: a stroke passes over ground with nothing to paint.
                self.stroke_foliage(Some(zone), foliage, kind, &stroke).map(|_| ())
            }
            _ => Err("the brush paints another document than it was taken up on".to_owned()),
        };
        let landed = result.is_ok();
        if !landed && last.is_none() {
            // The press was refused. Release its gesture before reporting why, since cancellation
            // can clear the notice. An accepted dab that changed no tiles still starts a stroke.
            self.brush_cancel();
        }
        self.after_property_edit(Some(target.document()), result);
        if let Some(stroke) = &mut self.brush.stroke {
            stroke.pending = None;
            if landed {
                stroke.last = Some(centre);
            }
        }
        if landed {
            self.brush.stats.dabs += 1;
        }
    }

    /// The zone pane's brush row: up or down, what it paints and its numbers, each change a [`Command::Brush`].
    pub(super) fn brush_bar(&mut self, ui: &mut Ui, zone: AssetId) {
        let value = self.documents.get::<ZoneDocument>(zone).and_then(Document::value);
        let (terrain, foliage) = value.map_or((None, None), |value| (value.terrain, value.foliage));
        if terrain.is_none() && foliage.is_none() {
            return;
        }
        let up = self.brush.settings.is_some();
        let mut toggled = false;
        if !up && terrain.is_none() && foliage.is_some_and(|id| self.documents.any(id).is_none()) {
            // A foliage-only zone needs its kinds to choose the first brush. Load them on demand.
            toggled = ui.selectable_label(false, "Brush").clicked();
            if !toggled {
                return;
            }
            if let Err(why) = self.stroked_foliage() {
                return self.refuse(why);
            }
        }
        let read = foliage
            .and_then(|foliage| self.documents.get::<FoliageDocument>(foliage))
            .and_then(Document::value);
        let kinds: Vec<String> = read
            .into_iter()
            .flat_map(|document| {
                document.kinds.iter().filter(move |kind| {
                    terrain.is_some() || !document.grass.iter().any(|rule| rule.kind == kind.name)
                })
            })
            .map(|kind| kind.name.clone())
            .collect();
        let layers = CoverLayers::of(read);
        let mut settings = self.brush.settings.clone().unwrap_or_else(|| self.brush.shown.clone());
        if !up {
            let available = match &settings.paints {
                Paints::Terrain(_) => terrain.is_some(),
                Paints::Foliage { kind, .. } => kinds.contains(kind),
            };
            if !available {
                settings.paints = if terrain.is_some() {
                    BrushSettings::default().paints
                } else if let Some(kind) = kinds.first() {
                    Paints::Foliage { kind: kind.clone(), density: 0 }
                } else {
                    ui.label("No foliage kind can paint without terrain.");
                    return;
                };
            }
        }
        if toggled {
            self.act(Command::Brush(Some(settings)));
            return;
        }
        let before = settings.clone();
        ui.horizontal_wrapped(|ui| {
            toggled = ui.selectable_label(up, "Brush").clicked();
            egui::ComboBox::from_id_salt("brush paints")
                .selected_text(paints_name(&settings.paints))
                .show_ui(ui, |ui| {
                    let choices =
                        terrain.iter().flat_map(|_| TERRAIN_EDITS.iter().cloned().map(Paints::Terrain));
                    let foliage_choice =
                        kinds.first().map(|kind| Paints::Foliage { kind: kind.clone(), density: 0 });
                    for paints in choices.chain(foliage_choice) {
                        let picked = std::mem::discriminant(&paints)
                            == std::mem::discriminant(&settings.paints)
                            && paints_name(&paints) == paints_name(&settings.paints);
                        if ui.selectable_label(picked, paints_name(&paints)).clicked() && !picked {
                            settings.paints = paints;
                        }
                    }
                });
            amount_ui(ui, &mut settings.paints, &kinds, &layers);
            ui.add(egui::DragValue::new(&mut settings.radius).range(0.5..=64.0).speed(0.1).prefix("radius "));
            if !matches!(settings.paints, Paints::Foliage { .. }) {
                // A hole or navigation brush under half strength would set no bit: the slider can't go there.
                let least = if settings.is_bits() { MIN_BIT_STRENGTH } else { 0.0 };
                settings.strength = settings.strength.max(least);
                ui.add(
                    egui::DragValue::new(&mut settings.strength)
                        .range(least..=1.0)
                        .speed(0.01)
                        .prefix("strength "),
                );
                ui.add(
                    egui::DragValue::new(&mut settings.falloff)
                        .range(0.0..=1.0)
                        .speed(0.01)
                        .prefix("falloff "),
                );
            }
        });
        if let Paints::Terrain(Edit::Cover { layer, .. }) = &settings.paints
            && let Some(note) = layers.note(*layer)
        {
            ui.label(RichText::new(note).small().color(ui.visuals().warn_fg_color));
        }
        if toggled {
            self.act(Command::Brush((!up).then_some(settings)));
        } else if settings != before {
            if up {
                self.act(Command::Brush(Some(settings)));
            } else {
                self.brush.shown = settings;
            }
        }
        if up && self.brush.disc.is_none() {
            ui.label(RichText::new("The brush paints where the pointer meets the ground.").small().weak());
        }
    }
}

/// What a grass cover brush may paint (M6 W14c, from line 42's review): the zone's foliage document's layers, by
/// name, since a tile's cover names its layer by its index in the document's `layers` (M6 W15a), and whether a
/// grass rule grows on each. `None` for a zone with no foliage document, or one that doesn't read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CoverLayers(Option<Vec<(String, bool)>>);

impl CoverLayers {
    fn of(foliage: Option<&FoliageDocument>) -> Self {
        Self(foliage.map(|foliage| {
            let grows = |name: &str| foliage.grass.iter().any(|rule| rule.on.iter().any(|on| on == name));
            (foliage.layers.iter().take(usize::from(u8::MAX) + 1))
                .map(|layer| (layer.name.clone(), grows(&layer.name)))
                .collect()
        }))
    }

    /// What the brush row calls layer `layer`.
    fn name(&self, layer: u8) -> String {
        match self.0.as_ref().and_then(|layers| layers.get(usize::from(layer))) {
            Some((name, _)) => name.clone(),
            None => format!("layer {layer}"),
        }
    }

    /// Why a cover of layer `layer` places no grass, if it doesn't: the zone has no foliage document that reads, the
    /// document has no such layer, or no grass rule grows on it.
    fn note(&self, layer: u8) -> Option<String> {
        let Some(layers) = &self.0 else {
            return Some("The zone has no foliage document that reads: a cover grows no grass.".to_owned());
        };
        match layers.get(usize::from(layer)) {
            None => Some(format!(
                "The foliage document has {} layers, so layer {layer} is none of them: its cover grows no grass.",
                layers.len()
            )),
            Some((name, false)) => {
                Some(format!("No grass rule grows on `{name}`: its cover grows no grass."))
            }
            Some((_, true)) => None,
        }
    }
}

/// Where `ray` meets ground, or the zone's level (y = 0) on a miss within [`REACH`].
fn level_or_ground(meeting: Meeting, ray: Ray) -> Result<Vec3, String> {
    match meeting {
        Meeting::At { point, .. } => Ok(point),
        Meeting::Inside => Err("the ray starts under the terrain: move the view over it".to_owned()),
        Meeting::Nothing => {
            let along = -ray.origin.y / ray.direction.y;
            if ray.direction.y.abs() > f32::EPSILON && along > 0.0 && along <= REACH {
                Ok(ray.origin + ray.direction * along)
            } else {
                Err("the ray meets neither the terrain nor the zone's level (y = 0)".to_owned())
            }
        }
    }
}

/// The terrain edits the brush row offers, each at its first numbers.
const TERRAIN_EDITS: [Edit; 9] = [
    Edit::Raise(0.5),
    Edit::Lower(0.5),
    Edit::Smooth,
    Edit::Flatten(0.0),
    Edit::Paint(0),
    Edit::Hole(true),
    Edit::Navigation(false),
    Edit::Tint([255, 255, 255]),
    Edit::Cover { density: 255, layer: 0 },
];

/// What the brush row calls what a brush paints.
fn paints_name(paints: &Paints) -> &'static str {
    match paints {
        Paints::Terrain(Edit::Raise(_)) => "Raise",
        Paints::Terrain(Edit::Lower(_)) => "Lower",
        Paints::Terrain(Edit::Smooth) => "Smooth",
        Paints::Terrain(Edit::Flatten(_)) => "Flatten",
        Paints::Terrain(Edit::Paint(_)) => "Paint a layer",
        Paints::Terrain(Edit::Hole(_)) => "Hole",
        Paints::Terrain(Edit::Navigation(_)) => "Navigation",
        Paints::Terrain(Edit::Tint(_)) => "Tint",
        Paints::Terrain(Edit::Cover { .. }) => "Grass cover",
        Paints::Foliage { .. } => "Foliage",
    }
}

/// The numbers of what a brush paints, as the brush row edits them.
fn amount_ui(ui: &mut Ui, paints: &mut Paints, kinds: &[String], layers: &CoverLayers) {
    match paints {
        Paints::Terrain(Edit::Raise(metres) | Edit::Lower(metres)) => {
            ui.add(egui::DragValue::new(metres).range(0.0..=16.0).speed(0.01).suffix(" m"));
        }
        Paints::Terrain(Edit::Flatten(height)) => {
            ui.add(egui::DragValue::new(height).speed(0.05).prefix("to ").suffix(" m"));
        }
        Paints::Terrain(Edit::Paint(layer)) => {
            ui.add(egui::DragValue::new(layer).range(0..=7).prefix("layer "));
        }
        Paints::Terrain(Edit::Hole(cut)) => {
            ui.checkbox(cut, "cut (off: fill)");
        }
        Paints::Terrain(Edit::Navigation(walkable)) => {
            ui.checkbox(walkable, "let in (off: keep out)");
        }
        Paints::Terrain(Edit::Tint(colour)) => {
            ui.color_edit_button_srgb(colour);
        }
        Paints::Terrain(Edit::Cover { density, layer }) => {
            ui.add(egui::DragValue::new(density).prefix("density "));
            egui::ComboBox::from_id_salt("brush cover layer").selected_text(layers.name(*layer)).show_ui(
                ui,
                |ui| {
                    let named = layers.0.as_deref().unwrap_or_default();
                    for (index, (name, grows)) in (0..=u8::MAX).zip(named) {
                        let text = if *grows { name.clone() } else { format!("{name} (no grass rule)") };
                        if ui.selectable_label(*layer == index, text).clicked() {
                            *layer = index;
                        }
                    }
                },
            );
        }
        Paints::Terrain(Edit::Smooth) => {}
        Paints::Foliage { kind, density } => {
            egui::ComboBox::from_id_salt("brush foliage kind").selected_text(kind.as_str()).show_ui(
                ui,
                |ui| {
                    for each in kinds {
                        if ui.selectable_label(each == kind, each).clicked() {
                            kind.clone_from(each);
                        }
                    }
                },
            );
            ui.add(egui::DragValue::new(density).prefix("density "));
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_render::CameraData;

    use super::*;

    /// M6 W14c (line 42's review): a grass cover brush offers the zone's foliage document's layers by name, since
    /// a cover's layer is an index into them (M6 W15a), never the terrain's own 0..=7; and says why a cover grows
    /// nothing, for a layer no grass rule grows on, one past the document's, or a zone with no document.
    #[test]
    fn the_cover_brush_names_the_foliage_layers_and_says_which_grow_no_grass() {
        let square = vec![vec![[-8.0, -8.0], [8.0, -8.0], [8.0, 8.0], [-8.0, 8.0]]];
        let layers = ["meadow", "rock", "wood"].map(|name| sapphire_zone::foliage::FoliageLayer {
            name: name.to_owned(),
            outlines: square.clone(),
        });
        let text = r#"(kinds: [(name: "clump", model: Cover("4c1d9e2a-7b3f-4a8e-9d6c-2e5f8a1b3c47"))],
            grass: [(name: "floor", kind: "clump", on: ["meadow", "wood"], per_m2: 2.0)])"#;
        let mut foliage: FoliageDocument = ron::from_str(text).expect("reads");
        foliage.layers = layers.to_vec();
        let cover = CoverLayers::of(Some(&foliage));
        assert_eq!([0, 1, 2, 3].map(|layer| cover.name(layer)), ["meadow", "rock", "wood", "layer 3"]);
        assert_eq!(cover.note(0), None, "the floor grows on the meadow");
        assert_eq!(cover.note(2), None, "and the wood");
        let rock = cover.note(1).expect("no rule grows on rock");
        assert!(rock.contains("`rock`") && rock.contains("No grass rule"), "{rock}");
        let past = cover.note(3).expect("there's no layer 3");
        assert!(past.contains("3 layers"), "{past}");
        let none = CoverLayers::of(None);
        assert_eq!(none.name(0), "layer 0");
        assert!(none.note(0).expect("no document").contains("no foliage document that reads"));
    }

    /// A tap whose press and release come in one pass, which egui forgets the press of, is a stroke of one dab at
    /// its own pressure, where the primary button was last pressed; a press held past its pass starts a stroke and
    /// goes on; and a tap outside the viewport, or on a window lying over it, is none of the brush's.
    #[test]
    fn a_tap_in_one_pass_is_a_stroke_and_a_held_press_starts_one() {
        let zone = AssetId::from_bytes([1; 16]);
        let documents = DocumentSet::new(Vec::new());
        let camera = ViewCamera::of(&CameraData::look_at(
            Vec3::new(0.0, 10.0, 10.0),
            Vec3::ZERO,
            Vec3::Y,
            0.8,
            1.5,
            0.1,
        ));
        // The viewport, on a screen wider than it.
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 400.0));
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 400.0));
        let at = rect.center();
        let press = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let button = |pressed| press(at, egui::PointerButton::Primary, pressed);
        // The pointer's passes over the viewport, each with its events, and a window lying over the viewport at a
        // point, if any; what the brush asked in the last.
        let run = |passes: Vec<Vec<egui::Event>>, window: Option<egui::Pos2>| {
            let context = egui::Context::default();
            let mut brush = BrushPanel {
                settings: Some(BrushSettings::default()),
                target: Some((zone, Target::Terrain(zone))),
                pen: Some(0.4),
                ..BrushPanel::default()
            };
            let mut asked = Vec::new();
            for events in passes {
                if brush.held.is_some() {
                    brush.stroke = Some(Stroking { last: None, pending: None });
                }
                asked.clear();
                let input = egui::RawInput { screen_rect: Some(screen), events, ..egui::RawInput::default() };
                let mut output = context.run_ui(input, |ui| {
                    let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
                    if let Some(corner) = window {
                        egui::Area::new(egui::Id::unique("a window over the viewport"))
                            .fixed_pos(corner)
                            .show(ui.ctx(), |ui| ui.add_sized([120.0, 60.0], egui::Button::new("over")));
                    }
                    brush.pointer(&documents, Some(zone), None, &response, Some(&camera), rect, &mut asked);
                });
                output.textures_delta.clear();
            }
            (asked, brush.held.is_some())
        };
        let moved = vec![egui::Event::PointerMoved(at)];
        // A tap's stroke: its dab's pressure and direction.
        let tapped = |asked: &[Command]| match asked {
            [Command::BrushDown { pressure, toward, .. }, Command::BrushUp] => Some((*pressure, *toward)),
            _ => None,
        };

        let (asked, held) = run(vec![moved.clone(), vec![button(true), button(false)]], None);
        assert!(!held, "the tap's stroke ended in its pass");
        let pressure = tapped(&asked).map(|(pressure, _)| pressure);
        assert!(
            pressure.is_some_and(|pressure| (pressure - 0.4).abs() < 1e-6),
            "a dab at the tap's pressure, then the stroke's end: {asked:?}"
        );

        let (asked, held) = run(vec![moved.clone(), vec![button(true)]], None);
        assert!(
            held && matches!(asked[..], [Command::BrushDown { .. }]),
            "a held press's stroke goes on: {asked:?}"
        );

        // The primary's last press in a pass, not egui's last press of any button nor the pass's first tap.
        let other = at + egui::vec2(120.0, 60.0);
        let toward = |point| camera.ray(point, rect).direction.to_array();
        for (events, point) in [
            (vec![button(true), button(false), press(other, egui::PointerButton::Secondary, true)], at),
            (
                vec![
                    button(true),
                    button(false),
                    press(other, egui::PointerButton::Primary, true),
                    press(other, egui::PointerButton::Primary, false),
                ],
                other,
            ),
        ] {
            let (asked, _) = run(vec![moved.clone(), events], None);
            assert_eq!(
                tapped(&asked).map(|(_, down)| down),
                Some(toward(point)),
                "the dab is where the primary button was last pressed, {point:?}: {asked:?}"
            );
        }

        // The release position wins over a later hover in the same pass and isn't repeated
        // if the previous pass already sent it.
        let release = press(other, egui::PointerButton::Primary, false);
        let (asked, held) = run(
            vec![moved.clone(), vec![button(true)], vec![release.clone(), egui::Event::PointerMoved(at)]],
            None,
        );
        assert!(!held);
        assert!(
            matches!(&asked[..], [Command::BrushTo { toward: ray, .. }, Command::BrushUp] if *ray == toward(other))
        );
        let (asked, _) = run(
            vec![moved.clone(), vec![button(true)], vec![egui::Event::PointerMoved(other)], vec![release]],
            None,
        );
        assert!(matches!(asked[..], [Command::BrushUp]));

        // Outside the viewport, and on a window lying over it, a tap or a held press asks nothing.
        let outside = egui::pos2(700.0, 200.0);
        let outside_button = |pressed| press(outside, egui::PointerButton::Primary, pressed);
        for pressed in [vec![outside_button(true)], vec![outside_button(true), outside_button(false)]] {
            let (asked, held) = run(vec![vec![egui::Event::PointerMoved(outside)], pressed], None);
            assert!(
                asked.is_empty() && !held,
                "a press outside the viewport is none of the brush's: {asked:?}"
            );
        }
        // A press outside the viewport with the pointer back over it by the pass's end: egui's hit test finds the
        // viewport, so only the press point's own test refuses it.
        let (asked, held) =
            run(vec![moved.clone(), vec![outside_button(true), egui::Event::PointerMoved(at)]], None);
        assert!(asked.is_empty() && !held, "a press outside the viewport is none of the brush's: {asked:?}");
        // Well inside the window, just inside its edge, and with the pointer off it by the pass's end.
        let away = egui::Event::PointerMoved(at - egui::vec2(60.0, 60.0));
        for (into, pressed) in [
            (10.0, vec![button(true)]),
            (10.0, vec![button(true), button(false)]),
            (2.0, vec![button(true)]),
            (10.0, vec![button(true), away]),
        ] {
            let under = at - egui::Vec2::splat(into);
            let (asked, held) = run(vec![moved.clone(), moved.clone(), pressed], Some(under));
            assert!(
                asked.is_empty() && !held,
                "a press on a window over the viewport is the window's: {asked:?}"
            );
        }
    }
}
