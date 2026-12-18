//! The water pane (M6 H7): the current zone's water, its bodies' materials' waves and its rivers as the editor's last
//! cook read them, with the renderer's water views over the viewport, which draws the zone ([`crate::viewport`]): the
//! zone's bodies, listed and selected on the zone's view (T9's markers and gizmo, which move a lake's outline and
//! height and a river's points); a selected body's shape as numbers (a lake's height, a river's points' places,
//! widths and speeds), its material, which opens to edit, and its probe, which the pane places; with a water material
//! current, its Gerstner waves (each one's heading in degrees, wavelength, amplitude and steepness) and detail
//! normals, and the problems its rules find, the one wave model's refusals among them (`WaveSet::new`: no amplitude
//! past a fourteenth of its wavelength or 0.35 m, no crest folding over); and, with the rivers on, each river's
//! stretches (way, slope, speed, the falls' marked), falls (lip, foot, widths) and spray and mist sites (kind and
//! strength), as the viewport marks them ([`crate::water::RiverMarks`]).
//!
//! Every edit is the current document's, by [`Command::Begin`], [`Command::SetProperty`] and [`Command::End`] (a
//! heading's two numbers in one gesture), [`Command::AddEntry`] and [`Command::RemoveEntry`] for a wave, or
//! [`Command::PlaceWaterProbe`], one step of undo each. A material's edit is T15b's path: the material is a document
//! of its own ([`sapphire_document::kinds::water_material`]), shown in Properties too, and a save cooks it (M6 T5),
//! which the viewport's stage mounts again once the cook lands. How the viewport shows is the pane's:
//! [`Command::WaterView`] (the renderer's `r.debug_view`, as a capture's `--debug-view` sets it) and
//! [`Command::ShowRivers`].
//!
//! What the pane can't do yet (owed by H7): the readout at the pointer of the twin's height and the info texture's
//! depth, shore distance and flow.

use std::path::Path;
use std::sync::Arc;

use egui::{Color32, RichText, Ui};
use sapphire_assets::AssetId;
use sapphire_assets::material::WaterMaterial;
use sapphire_document::Document;
use sapphire_document::zone::edit_with_colliders;
use sapphire_document::{PropertyPath, Refused};
use sapphire_render::debug_view::DEBUG_VIEW;
use sapphire_zone::water::{MAX_RIVER_SPEED, MAX_RIVER_WIDTH, MIN_RIVER_WIDTH};
use sapphire_zone::{WaterBody, WaterShape, ZoneDocument};

use super::Editor;
use crate::commands::{Command, Picked};
use crate::water::{
    RiverMarks, RiversRead, VIEWS, direction, heading, probe_literal, probe_name, view_named,
};

/// What the pane's edits are, in the history.
const MOVE_BODY: &str = "move a water body";
const TURN_WAVE: &str = "turn a wave";
const SHAPE_WAVE: &str = "shape a wave";
const PLACE_PROBE: &str = "place a water probe";

/// egui parses the displayed text again on focus loss. Always show a round-tripping
/// value, even when a drag snaps to coarser increments.
fn water_number(value: &mut f32) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .clamp_existing_to_range(false)
        .custom_formatter(|number, _| (number as f32).to_string())
}

/// The pane's state: the zone it follows and the rivers' read.
#[derive(Debug, Default)]
pub(super) struct WaterPanel {
    /// The zone the pane follows: the last one current, kept while one of its materials is.
    zone: Option<AssetId>,
    /// Whether the rivers' marks are on.
    rivers_shown: bool,
    /// The rivers as a cook of a generation read them, while they're on.
    rivers: Option<RiversRead>,
}

impl Editor {
    /// What [`Command::WaterView`] does.
    pub(super) fn water_view(&mut self, name: &str) {
        match view_named(name) {
            Ok(view) => {
                if let Err(error) = DEBUG_VIEW.set(view) {
                    self.refuse(error.to_string());
                }
            }
            Err(why) => self.refuse(why),
        }
    }

    /// What [`Command::ShowRivers`] does: read at once, as the navmesh's toggle is.
    pub(super) fn show_rivers(&mut self, on: bool) {
        self.water.rivers_shown = on;
        if let Some(zone) = self.current_zone() {
            self.water.zone = Some(zone);
        }
        self.follow_rivers();
    }

    /// The rivers' marks over `zone`, if they're on and read.
    pub(super) fn rivers_shown(&mut self, zone: AssetId) -> Option<Arc<RiverMarks>> {
        if !self.water.rivers_shown {
            return None;
        }
        self.water.zone = Some(zone);
        self.follow_rivers();
        let read = self.water.rivers.as_ref().filter(|read| read.zone == zone)?;
        read.marks.as_ref().ok().cloned()
    }

    /// The rivers' marks as the pane has them: what they read, or why they couldn't. This is the last read: a cook
    /// that lands is read again at the next frame that draws the zone, or at `ShowRivers`, after a poll has seen it.
    pub fn river_marks(&self) -> Option<Result<Arc<RiverMarks>, String>> {
        self.water.rivers.as_ref().map(|read| read.marks.clone())
    }

    /// The problems the current water material's rules find (M6 H7): what the pane lists over its waves.
    #[must_use]
    pub fn water_problems(&self) -> Vec<String> {
        let current = self.current.and_then(|id| self.documents.get::<WaterMaterial>(id));
        current.map(Document::issues).unwrap_or_default()
    }

    /// Reads the followed zone's rivers again once a cook (its generation); off, they're let go.
    fn follow_rivers(&mut self) {
        let Some(zone) = self.water.zone.filter(|_| self.water.rivers_shown) else {
            self.water.rivers = None;
            return;
        };
        if self.cook.cook.is_none() && self.cook.tried.is_none() && self.content.is_some() {
            self.load_cook();
        }
        let generation = self.cook.generation;
        if self.water.rivers.as_ref().is_some_and(|read| read.zone == zone && read.generation == generation) {
            return;
        }
        let marks = match &self.cook.cook {
            Some(cook) => RiverMarks::read(cook, zone).map(Arc::new),
            None => Err(self.cook.why_none.clone().unwrap_or_else(|| {
                "no cook to read: `cargo xtask content --cook editor` makes one".to_owned()
            })),
        };
        self.water.rivers = Some(RiversRead { zone, generation, marks });
    }

    /// What [`Command::PlaceWaterProbe`] does.
    pub(super) fn place_water_probe(&mut self, name: &str, at: [f32; 3]) {
        let Some(id) = self.current_zone() else {
            return self.refuse("no zone to place a water probe in");
        };
        if !self.take_typed() {
            return;
        }
        let reflections: PropertyPath = "reflections".parse().expect("a path");
        let named: PropertyPath = format!("water[{name:?}].probe").parse().expect("a path");
        let result = edit_with_colliders(&mut self.documents, id, PLACE_PROBE, |document| {
            let zone = document.as_any_mut().downcast_mut::<Document<ZoneDocument>>();
            let zone = zone.ok_or_else(|| Refused::ReadOnly("it isn't a zone".to_owned()))?;
            let value = zone.value().ok_or_else(|| Refused::Document("the zone doesn't read".to_owned()))?;
            let body = value.water.iter().find(|body| body.name == name);
            let body =
                body.ok_or_else(|| Refused::Document(format!("the zone has no water body `{name}`")))?;
            let literal = probe_literal(body, at).map_err(Refused::Document)?;
            if value.reflections.iter().any(|probe| probe.name == probe_name(name)) {
                return Err(Refused::Document(format!("the zone has a probe called `{}`", probe_name(name))));
            }
            let place = value.reflections.len();
            zone.insert_literal(PLACE_PROBE, &reflections, place, &literal)?;
            zone.set_text(PLACE_PROBE, &named, &format!("Some({:?})", probe_name(name)))
        });
        let placed = result.is_ok();
        self.after_property_edit(Some(id), result.map(|_| ()).map_err(|error| error.to_string()));
        if placed && let Some(path) = self.documents.path(id).map(Path::to_owned) {
            self.act(Command::SelectObjects(vec![Picked {
                document: path,
                path: format!("reflections[{:?}]", probe_name(name)),
            }]));
        }
    }

    pub(super) fn water_panel(&mut self, ui: &mut Ui) {
        let mut asked = Vec::new();
        let shown = DEBUG_VIEW.get();
        ui.horizontal_wrapped(|ui| {
            ui.label("View:");
            for view in VIEWS {
                if ui.selectable_label(shown == view, view.name()).clicked() {
                    asked.push(Command::WaterView(view.name().to_owned()));
                }
            }
            ui.separator();
            let mut rivers = self.water.rivers_shown;
            if ui.checkbox(&mut rivers, "Rivers as cooked").clicked() {
                asked.push(Command::ShowRivers(rivers));
            }
        });
        if let Some(zone) = self.current_zone() {
            self.water.zone = Some(zone);
        }
        let current = self.current;
        if let Some(material) = current.filter(|id| self.documents.get::<WaterMaterial>(*id).is_some()) {
            self.waves_ui(ui, material, &mut asked);
            ui.separator();
        }
        match self.water.zone.filter(|zone| self.documents.get::<ZoneDocument>(*zone).is_some()) {
            Some(zone) => self.bodies_ui(ui, zone, &mut asked),
            None => {
                ui.label("Open a zone to list its water, or a water material to shape its waves.");
            }
        }
        if self.water.rivers_shown {
            self.follow_rivers();
            rivers_ui(ui, self.river_marks());
        }
        for command in asked {
            // Finish any pending material commands before switching to the displayed body.
            if matches!(command, Command::PlaceWaterProbe { .. }) {
                let Some(zone) = self.water.zone else { continue };
                self.make_current(zone);
                if self.current_zone() != Some(zone) {
                    return;
                }
            }
            self.act(command);
        }
    }

    /// The zone's bodies, the selected one's shape, material and probe.
    fn bodies_ui(&mut self, ui: &mut Ui, zone: AssetId, asked: &mut Vec<Command>) {
        let Some(path) = self.documents.path(zone).map(Path::to_owned) else { return };
        let Some(bodies) = (self.documents.get::<ZoneDocument>(zone))
            .and_then(Document::value)
            .map(|value| value.water.clone())
        else {
            ui.label("The zone doesn't read.");
            return;
        };
        if bodies.is_empty() {
            ui.label("The zone has no water.");
            return;
        }
        ui.label(RichText::new("Bodies").strong());
        for body in &bodies {
            let key = format!("water[{:?}]", body.name);
            let held = key.parse::<PropertyPath>().ok();
            let selected = self
                .selection
                .iter()
                .any(|object| object.document == zone && Some(&object.path) == held.as_ref());
            let kind = match body.shape {
                WaterShape::Lake { .. } => "lake",
                WaterShape::River { .. } => "river",
                WaterShape::Ocean { .. } => "sea",
            };
            if ui.selectable_label(selected, format!("{} ({kind})", body.name)).clicked() {
                asked
                    .push(Command::SelectObjects(vec![Picked { document: path.clone(), path: key.clone() }]));
            }
            if selected {
                ui.indent(&key, |ui| self.body_ui(ui, zone, &path, body, &key, asked));
            }
        }
    }

    /// A body's shape as numbers, its material and its probe.
    fn body_ui(
        &mut self,
        ui: &mut Ui,
        zone: AssetId,
        path: &Path,
        body: &WaterBody,
        key: &str,
        asked: &mut Vec<Command>,
    ) {
        match &body.shape {
            WaterShape::Lake { height, .. } => {
                ui.horizontal(|ui| {
                    ui.label("Height");
                    let mut value = *height;
                    let response = ui.add(water_number(&mut value).speed(0.05).max_decimals(2));
                    self.number_gesture(&response, MOVE_BODY, zone);
                    if response.changed() {
                        let path = format!("{key}.shape.height");
                        asked.push(Command::SetProperty { path, value: format!("{value:?}") });
                    }
                });
            }
            WaterShape::River { points } => {
                egui::Grid::new((key, "points")).show(ui, |ui| {
                    ui.label("Point");
                    ui.label("x, y, z");
                    ui.label("width");
                    ui.label("speed");
                    ui.end_row();
                    for (index, point) in points.iter().enumerate() {
                        ui.label(index.to_string());
                        let at = format!("{key}.shape.points[{index}]");
                        ui.horizontal(|ui| {
                            for (axis, value) in point.at.iter().enumerate() {
                                let mut value = *value;
                                let response = ui.add(water_number(&mut value).speed(0.05).max_decimals(2));
                                self.number_gesture(&response, MOVE_BODY, zone);
                                if response.changed() {
                                    let path = format!("{at}.at[{axis}]");
                                    asked.push(Command::SetProperty { path, value: format!("{value:?}") });
                                }
                            }
                        });
                        for (field, value, range) in [
                            ("width", point.width, MIN_RIVER_WIDTH..=MAX_RIVER_WIDTH),
                            ("speed", point.speed, 0.0..=MAX_RIVER_SPEED),
                        ] {
                            let mut value = value;
                            let response =
                                ui.add(water_number(&mut value).speed(0.05).range(range).max_decimals(2));
                            self.number_gesture(&response, MOVE_BODY, zone);
                            if response.changed() {
                                let path = format!("{at}.{field}");
                                asked.push(Command::SetProperty { path, value: format!("{value:?}") });
                            }
                        }
                        ui.end_row();
                    }
                });
            }
            WaterShape::Ocean { .. } => {
                ui.label("The sea: its shape is the zone's reach.");
            }
        }
        match body.material {
            Some(material) => match self.documents.sidecars().source_of(material) {
                Some(file) => {
                    let name =
                        file.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                    if ui.button(format!("Shape its waves: {name}")).clicked() {
                        asked.push(Command::Open(file));
                    }
                }
                None => {
                    ui.label(format!("Its material {material} isn't under the content's roots."));
                }
            },
            None => {
                ui.label("It draws with the renderer's own water: give it a material to shape its waves.");
            }
        }
        match (&body.probe, body.placed_probe()) {
            (Some(name), _) => {
                if ui.button(format!("Reflects the probe {name}: select it")).clicked() {
                    let picked = Picked { document: path.to_owned(), path: format!("reflections[{name:?}]") };
                    asked.push(Command::SelectObjects(vec![picked]));
                }
            }
            (None, Some(placed)) => {
                ui.horizontal(|ui| {
                    ui.label("The cook places its probe.");
                    if ui.button("Place it here").clicked() {
                        asked.push(Command::PlaceWaterProbe { body: body.name.clone(), at: placed.position });
                    }
                });
            }
            (None, None) => {
                ui.label("The sea reflects the sky.");
            }
        }
    }

    /// The current water material's waves and detail normals, and the problems its rules find.
    fn waves_ui(&mut self, ui: &mut Ui, id: AssetId, asked: &mut Vec<Command>) {
        let Some(document) = self.documents.get::<WaterMaterial>(id) else { return };
        let issues = document.issues();
        let Some(waves) = document.value().map(|material| material.waves.clone()) else {
            ui.colored_label(Color32::from_rgb(255, 120, 110), "The material doesn't read.");
            return;
        };
        for issue in &issues {
            ui.colored_label(Color32::from_rgb(255, 120, 110), issue);
        }
        let lists = [
            (
                "Gerstner waves",
                "waves.gerstner",
                waves
                    .gerstner
                    .iter()
                    .map(|wave| (wave.direction, wave.wavelength, wave.amplitude, Some(wave.steepness)))
                    .collect::<Vec<_>>(),
            ),
            (
                "Detail normals",
                "waves.details",
                waves
                    .details
                    .iter()
                    .map(|detail| (detail.direction, detail.wavelength, detail.amplitude, None))
                    .collect(),
            ),
        ];
        for (title, list, entries) in lists {
            ui.label(RichText::new(title).strong());
            egui::Grid::new((id, list)).show(ui, |ui| {
                for label in ["", "heading", "wavelength", "amplitude", "steepness", ""] {
                    ui.label(label);
                }
                ui.end_row();
                for (index, (way, wavelength, amplitude, steepness)) in entries.iter().copied().enumerate() {
                    let entry = format!("{list}[{index}]");
                    ui.label(index.to_string());
                    let mut degrees = heading(way);
                    // Keep typed text in the widget until committed. Feeding each keystroke
                    // through sin/cos and atan2 can change the angle and reset the edit buffer.
                    let response = ui.add(
                        water_number(&mut degrees)
                            .speed(1.0)
                            .range(0.0..=360.0)
                            .max_decimals(1)
                            .update_while_editing(false),
                    );
                    let original = response.id.with("wave before drag");
                    if response.drag_started() {
                        ui.data_mut(|data| data.insert_temp(original, way));
                    }
                    self.number_gesture(&response, TURN_WAVE, id);
                    if response.changed() {
                        let like = if response.dragged() {
                            ui.data(|data| data.get_temp(original)).unwrap_or(way)
                        } else {
                            way
                        };
                        let [x, z] = direction(degrees, like);
                        let gesture = !self.documents.any(id).is_some_and(|file| file.in_gesture());
                        if gesture {
                            asked.push(Command::Begin(TURN_WAVE.to_owned()));
                        }
                        asked.push(Command::SetProperty {
                            path: format!("{entry}.direction[0]"),
                            value: format!("{x:?}"),
                        });
                        asked.push(Command::SetProperty {
                            path: format!("{entry}.direction[1]"),
                            value: format!("{z:?}"),
                        });
                        if gesture {
                            asked.push(Command::End);
                        }
                    }
                    let fields = [
                        ("wavelength", Some(wavelength), 0.1),
                        ("amplitude", Some(amplitude), 0.005),
                        ("steepness", steepness, 0.01),
                    ];
                    for (field, value, speed) in fields {
                        let Some(mut value) = value else {
                            ui.label("");
                            continue;
                        };
                        let response = ui.add(water_number(&mut value).speed(speed).max_decimals(3));
                        self.number_gesture(&response, SHAPE_WAVE, id);
                        if response.changed() {
                            asked.push(Command::SetProperty {
                                path: format!("{entry}.{field}"),
                                value: format!("{value:?}"),
                            });
                        }
                    }
                    if ui.button("Remove").clicked() {
                        asked.push(Command::RemoveEntry(entry));
                    }
                    ui.end_row();
                }
            });
            if ui.button(format!("Add to the {}", title.to_lowercase())).clicked() {
                asked.push(Command::AddEntry(list.to_owned()));
            }
        }
    }
}

/// Each river's reading as listed: its stretches, falls and sites.
fn rivers_ui(ui: &mut Ui, marks: Option<Result<Arc<RiverMarks>, String>>) {
    ui.separator();
    ui.label(RichText::new("Rivers as cooked").strong());
    let marks = match marks {
        Some(Ok(marks)) => marks,
        Some(Err(why)) => {
            ui.colored_label(Color32::from_rgb(255, 120, 110), why);
            return;
        }
        None => {
            ui.label("Not read yet.");
            return;
        }
    };
    if marks.rivers.is_empty() {
        ui.label("The cook read no river of this zone.");
    }
    for river in &marks.rivers {
        ui.collapsing(river.body.as_str(), |ui| {
            for (index, stretch) in river.stretches.iter().enumerate() {
                let fall = if stretch.fall { ", a fall's" } else { "" };
                ui.label(format!(
                    "stretch {index}: heading {:.0} deg, slope {:.3}, {:.1} to {:.1} m/s{fall}",
                    heading(stretch.way),
                    stretch.slope,
                    stretch.speed[0],
                    stretch.speed[1]
                ));
            }
            for (index, fall) in river.falls.iter().enumerate() {
                let [lx, ly, lz] = fall.lip;
                let [fx, fy, fz] = fall.foot;
                ui.label(format!(
                    "fall {index}: lip ({lx:.1}, {ly:.1}, {lz:.1}) {:.1} m wide, foot ({fx:.1}, {fy:.1}, {fz:.1}) {:.1} m wide",
                    fall.width[0], fall.width[1]
                ));
            }
            for (index, site) in river.sites.iter().enumerate() {
                let [x, y, z] = site.position;
                ui.label(format!(
                    "site {index}: {:?} at ({x:.1}, {y:.1}, {z:.1}), strength {:.2}",
                    site.kind, site.strength
                ));
            }
        });
    }
}
