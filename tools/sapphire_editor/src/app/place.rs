//! Placing a prefab from the browser, and where an asset is used (M6 T10).
//!
//! A row of an assembly in the browser can be dragged onto the viewport of a zone: while it's held a ghost follows
//! the pointer, saying what it places, and its release over the viewport runs [`Command::PlaceAt`] with the ray
//! through the pointer, as a click's [`Command::PickInZone`] carries one. So a script places as a hand does. Where
//! it lands follows from where the ray first meets the zone's colliders as the editor has them
//! now, or its terrain, its tiles as the editor holds them now (M6 T13b, [`Ground::meet`]):
//!
//! - **a top** (a face turned up, or the terrain's surface): there, its x and z rounded to the gizmo's grid
//!   ([`crate::handles::snap`]) and its y the first top under that, which is the one it met or, off its edge, the
//!   next one down; on the terrain, its surface's height at that x and z;
//! - **a side** (a wall's): stepped out of it along its normal by [`LIFT`] and half the grid's diagonal, so the
//!   rounding can't put it back in, then on the grid and down to the first top under that, the wall's foot, or,
//!   with no top under it (a free-standing pillar's), on the ground level at the wall's foot, where a ray straight
//!   down there lands;
//! - **an underside** (a face turned down, a roof's from beneath) is refused: aim at a floor;
//! - **none:** where the ray crosses the zone's origin's level (y = 0), on the grid, refused if that point, at the
//!   ground level, is inside a solid collider, or the terrain covers it (only a hole lets a ray through to there).
//!
//! A ray that starts inside a collider or under the terrain is refused, and so is a point on the grid that's inside a
//! collider or sunk under the terrain, each with its own reason, as the snap to ground refuses what's sunk. A top
//! steeper than
//! the grid's rounding can climb (about 55° at the 0.05 m grid) can be refused as inside: the rounding moves the
//! point uphill, into the slope. The y = 0 landing looks only for a solid collider at its point: the rounding can
//! still move it over a top within 5 cm of 0 (left sunk in it) or one below 0 (left over it), by at most its
//! reach. "Inside" means inside a solid collider (a box, sphere or capsule): a mesh collider is two-sided, so a
//! point within one isn't seen as inside.
//!
//! A drop counts only over a viewport this pass drew. It's one step of undo, selected alone, and a session records
//! it as [`Command::PlaceAtAs`] with the ID it drew. Its save asks for a cook as any edit's does (M6 T5), and the
//! viewport draws it once that lands.
//!
//! [`Command::WhereUsed`] lists every source that uses an asset ([`crate::browse::where_used`]) under the
//! browser: a row that's a document the editor edits opens it with a click, and any other is listed only.

use egui::{Color32, RichText, Ui};
use sapphire_assets::AssetId;
use sapphire_colliders::ColliderDocument;
use sapphire_document::zone::{self as document_zone, ZoneEditError, edit_with_colliders};
use sapphire_document::{Document, Kind, ObjectId, PropertyPath, Refused, Step};
use sapphire_math::Vec3;
use sapphire_zone::terrain::CookedTerrainField;
use sapphire_zone::{Placement, ZoneDocument};

use super::{Editor, selection, zone};
use crate::browse::{self, User};
use crate::commands::Command;
use crate::gizmo::Ray;
use crate::ground::{Ground, LIFT, Meeting, REACH};
use crate::handles::snap;

/// What a placement's step is called in the history.
const PLACE_LABEL: &str = "place";

/// A drag of an assembly from the browser, while it's held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Carried {
    pub(super) prefab: AssetId,
    /// Its file's name, which the ghost shows.
    pub(super) name: String,
}

/// What the browser lists of an asset's users, once asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhereUsed {
    pub id: AssetId,
    pub users: Vec<User>,
    /// Why only source references could be listed, if the cook's index wasn't readable.
    pub missing_index: Option<String>,
}

impl Editor {
    /// Puts a new placement of `prefab` where a ray from `from` toward `toward` lands in the current zone: what
    /// [`Command::PlaceAt`] and, with `id`, [`Command::PlaceAtAs`] do (see the [module docs](self)).
    pub(super) fn place_at(
        &mut self,
        prefab: AssetId,
        from: [f32; 3],
        toward: [f32; 3],
        id: Option<&String>,
    ) {
        let Some(zone) = self.current_zone() else {
            self.refuse("the current document isn't a zone");
            return;
        };
        let Some(ray) = zone::ray_of(from, toward) else {
            self.refuse("a placement's ray must be numbers, and point somewhere");
            return;
        };
        let sidecars = self.documents.sidecars();
        if sidecars.source_of(prefab).and_then(|path| sidecars.kind(&path)) != Some(Kind::Assembly) {
            self.refuse(format!("{prefab} is no assembly under the roots"));
            return;
        }
        if !self.take_typed() {
            return;
        }
        let at = match self.landing(zone, ray) {
            Ok(at) => at,
            Err(why) => return self.refuse(why),
        };
        let mut given = None;
        let wanted = id.cloned();
        let list = PropertyPath::root().join(Step::Field("placements".to_owned()));
        // An ID none of the zone's layers has either (M6 T8b).
        let taken = document_zone::taken_ids(&self.documents, zone);
        let placed = edit_with_colliders(&mut self.documents, zone, PLACE_LABEL, |document| {
            let document = document.as_any_mut().downcast_mut::<Document<ZoneDocument>>();
            let document = document.ok_or_else(|| Refused::ReadOnly("it isn't a zone".to_owned()))?;
            let value =
                document.value().ok_or_else(|| Refused::ReadOnly("the zone doesn't read".to_owned()))?;
            let id = match wanted {
                Some(id) if taken.contains(&id) => {
                    return Err(Refused::Document(format!("the zone has an entry `{id}` already")));
                }
                Some(id) => id,
                None => document_zone::new_id_among(&taken)
                    .map_err(|error| Refused::Document(error.to_string()))?,
            };
            let count = value.placements.len();
            let placement = Placement { id: id.clone(), prefab, at, ..Placement::default() };
            given = Some(id);
            document.insert(PLACE_LABEL, &list, count, &placement)
        });
        match (placed, given) {
            (Ok(_), Some(placed)) => {
                if id.is_none() {
                    self.drawn_id = Some(placed.clone());
                }
                self.selection = vec![ObjectId { document: zone, path: selection::placement_path(&placed) }];
                self.after_property_edit(Some(zone), Ok(()));
            }
            (Ok(_), None) => self.refuse("the placement wasn't made"),
            (Err(ZoneEditError::Refused(refused)), _) => self.refuse(refused.to_string()),
            (Err(error), _) => self.refuse(error.to_string()),
        }
    }

    /// Where a placement a ray carries lands in the zone `zone` (see the [module docs](self)), or why nowhere.
    fn landing(&mut self, zone: AssetId, ray: Ray) -> Result<[f32; 3], String> {
        let colliders =
            document_zone::colliders_of(&mut self.documents, zone).map_err(|error| error.to_string())?;
        let ground = match colliders {
            Some(colliders) => {
                let document = self.documents.get::<ColliderDocument>(colliders).and_then(Document::value);
                let document = document.ok_or("the zone's colliders don't read")?;
                Ground::of(document, &[])
                    .map_err(|error| format!("the zone's colliders don't cook: {error}"))?
            }
            None => Ground::none(),
        };
        let ground = ground.on_terrain(self.ground_heights(zone)?);
        let grid = self.gizmo_settings().2.grid;
        let on = |point: Vec3| Vec3::new(snap(point.x, grid), point.y, snap(point.z, grid));
        let meeting = ground.meet(ray);
        if let Meeting::At { point: hit, normal } = meeting {
            let point = if normal.y > 0.5 {
                // A top: where the ray met it, on the grid, and down to the top under that, its own or, off its
                // edge, the next one down.
                on(hit)
            } else if normal.y < -0.5 {
                return Err("the ray meets a collider's underside: aim at a floor".to_owned());
            } else {
                // A side: out of it along its normal by LIFT and as far as the grid's rounding moves a point (half
                // its diagonal), so the rounding leaves it outside, then down to the side's foot.
                on(hit + normal * (LIFT + grid * std::f32::consts::FRAC_1_SQRT_2))
            };
            return match ground.under(point) {
                Meeting::At { point: top, .. } => Ok([point.x, top.y, point.z]),
                Meeting::Inside => Err(
                    "on the grid, the point the ray meets is inside a collider or under the terrain: aim at a floor"
                        .to_owned(),
                ),
                // Nothing to stand on under it (off a free-standing pillar's side): the ground level at the wall's
                // foot, where a ray straight down there lands.
                Meeting::Nothing => ground_level(&ground, point),
            };
        }
        if meeting == Meeting::Inside {
            return Err(
                "the ray starts inside one of the zone's colliders or under its terrain: move the view out \
                        of it, then aim at a floor"
                    .to_owned(),
            );
        }
        let along = -ray.origin.y / ray.direction.y;
        if ray.direction.y.abs() > f32::EPSILON && along > 0.0 && along <= REACH {
            return ground_level(&ground, on(ray.origin + ray.direction * along));
        }
        Err("the ray meets neither the zone's colliders nor its ground level (y = 0)".to_owned())
    }

    /// The heights of the terrain zone `zone` names, opened if it isn't (M6 T13b), for a drop or a snap to stand on;
    /// `None` for a zone with no terrain, and why for one whose heights don't read.
    pub(super) fn ground_heights(
        &mut self,
        zone: AssetId,
    ) -> Result<Option<std::sync::Arc<CookedTerrainField>>, String> {
        let named =
            self.documents.get::<ZoneDocument>(zone).and_then(Document::value).and_then(|zone| zone.terrain);
        let Some(terrain) = named else { return Ok(None) };
        let terrain = self.open_named(terrain, Kind::Terrain)?;
        let heights = self.brush_heights(terrain);
        heights.map(Some).map_err(|why| format!("the zone's terrain is no ground to stand on: {why}"))
    }

    /// Lists every document that uses `id` under the browser: what [`Command::WhereUsed`] does.
    pub(super) fn show_where_used(&mut self, id: AssetId) {
        // The cook's index as it is now, whether or not the browser has drawn: a script's answer is a window's.
        self.thumbnails.refresh(self.content.as_deref(), self.cooks_landed(), &self.documents);
        let index = self.thumbnails.index();
        let users = browse::where_used(id, &self.documents, index);
        let missing_index = self.thumbnails.why_none().map(str::to_owned);
        self.browser.where_used = Some(WhereUsed { id, users, missing_index });
    }

    /// What the browser lists of an asset's users, if it's been asked.
    #[must_use]
    pub fn where_used(&self) -> Option<&WhereUsed> {
        self.browser.where_used.as_ref()
    }

    /// The list of an asset's users, under the browser: a row a document, opening it with a click.
    pub(super) fn where_used_list(&mut self, ui: &mut Ui) {
        let Some(shown) = &self.browser.where_used else { return };
        let name = self
            .documents
            .sidecars()
            .source_of(shown.id)
            .and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()));
        let mut open = None;
        let mut close = false;
        ui.separator();
        ui.horizontal(|ui| {
            let name = name.as_deref().unwrap_or("it");
            close = ui.small_button("Close list").clicked();
            let heading = if shown.missing_index.is_some() {
                format!("Sources only for {name}")
            } else {
                format!("Where {name} is used")
            };
            let response = ui.add(egui::Label::new(RichText::new(heading).small().strong()).truncate());
            if let Some(why) = &shown.missing_index {
                response.on_hover_text(why);
            }
        });
        if shown.users.is_empty() {
            let empty =
                if shown.missing_index.is_some() { "No source references found" } else { "Nothing uses it" };
            ui.label(RichText::new(empty).small().color(Color32::from_gray(150)));
        }
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical()
            .id_salt(("where used", shown.id))
            .min_scrolled_height(height)
            .max_height(ui.available_height().max(height))
            .show_rows(ui, height, shown.users.len(), |ui, rows| {
                for user in &shown.users[rows] {
                    let name = user.path.file_name().map_or_else(
                        || user.path.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    let how = match (user.names, user.cooked) {
                        (true, true) => "names it, and its cook uses it",
                        (true, false) => "names it",
                        (false, _) => "its cook uses it",
                    };
                    // A user that's no document (a mesh's source a material binds) is listed, not opened.
                    let document = Kind::of(&user.path).is_some();
                    let text = format!("{name} ({how})");
                    if document {
                        if ui
                            .add(egui::Button::selectable(false, text).truncate())
                            .on_hover_text(user.path.display().to_string())
                            .clicked()
                        {
                            open = Some(user.path.clone());
                        }
                    } else {
                        ui.add_sized(
                            [ui.available_width(), height],
                            egui::Label::new(RichText::new(text).color(Color32::from_gray(170))).truncate(),
                        )
                        .on_hover_text(format!("{}: no document the editor opens", user.path.display()));
                    }
                }
            });
        if close {
            self.browser.where_used = None;
        }
        if let Some(path) = open {
            self.ask(Command::Open(path));
        }
    }

    /// A drag of an assembly from the browser: the ghost that follows the pointer while it's held, and, at its
    /// release over the viewport of a zone, the placement where the ray through the pointer lands. Let go anywhere
    /// else, it places nothing.
    pub(super) fn settle_carried(&mut self, ui: &Ui) {
        let Some(carried) = &self.browser.carried else { return };
        let (pointer, down) = ui.input(|input| {
            (input.pointer.interact_pos().or(input.pointer.hover_pos()), input.pointer.primary_down())
        });
        // Only a viewport this pass drew: one behind a tab, or closed, keeps the rect and camera it last had.
        let shown = self.viewport.rect().filter(|_| self.viewport.drawn_this_pass());
        let over = pointer.zip(shown).filter(|(at, rect)| rect.contains(*at));
        let zone = self.current_zone().is_some();
        if down {
            if let Some(at) = pointer {
                let text = match (zone, over.is_some()) {
                    (true, true) => format!("Place {} here", carried.name),
                    (true, false) => format!("Place {}", carried.name),
                    (false, _) => format!("{}: open a zone to place it", carried.name),
                };
                egui::Area::new(egui::Id::unique("browser ghost"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(at + egui::vec2(12.0, 8.0))
                    .interactable(false)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(text));
                    });
            }
            return;
        }
        let prefab = carried.prefab;
        self.browser.carried = None;
        let (Some((at, rect)), true) = (over, zone) else { return };
        let Some(camera) = self.viewport.camera() else { return };
        let ray = camera.ray(at, rect);
        self.act(Command::PlaceAt { prefab, from: ray.origin.to_array(), toward: ray.direction.to_array() });
    }
}

/// A landing on the zone's ground level (y = 0) at `point`'s x and z, already on the grid: refused where the terrain
/// covers it (over a hole, where a ray passes through), and where the point, at that level, is inside a collider the
/// ray passed beside.
fn ground_level(ground: &Ground, point: Vec3) -> Result<[f32; 3], String> {
    if ground.covers(point.x, point.z) {
        return Err(
            "the point is over a hole in the terrain, whose ground isn't the zone's level (y = 0): aim at the \
             terrain or a collider's top"
                .to_owned(),
        );
    }
    // On the grid, the point can move into a collider the ray passed beside, at the ground level.
    if ground.under(Vec3::new(point.x, 0.0, point.z)) == Meeting::Inside {
        return Err(
            "on the grid, the point on the ground level (y = 0) is inside a collider: aim at a floor"
                .to_owned(),
        );
    }
    Ok([point.x, 0.0, point.z])
}
