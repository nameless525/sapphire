//! Materials and ramps through the cook (M6 T15b): the inspector's widgets for a ramp's stops and a region's
//! colours, and the look pane over what the cook made of them.
//!
//! - **A ramp's stops** ([`Ramp::Stops`], wherever a document holds one, which the Properties pane's walker
//!   finds by its type): the row drawn as the cook stores it, each texel [`StopRamp::stored_row`]'s, the one
//!   function the bake calls, so the preview blends in OkLab (or the ramp's own interpolation) exactly as the
//!   cooked row does; it's evaluated once a revision of the document. Under it a handle per stop (stops whose
//!   handles would overlap, sharing a place or near it, stack theirs, a row each, so each can be taken),
//!   dragged along the row between its neighbours (`Begin`, `SetProperty` of its `at` each frame it moves,
//!   `End`: one step), and the picked stop's colour by a picker (one step a drag in it) or as hex (one step).
//!   "Add a stop" puts one halfway into the gap after the picked stop (the widest gap if none is picked or that
//!   one is 0.0015 wide or less, so its halfway point can't round onto an end), its colour the row's there and its
//!   blend the split stop's, so the row doesn't change until it's moved; it writes the whole list through
//!   `write::canonical`, one step. "Remove the stop" removes the picked one's entry (`RemoveEntry`), one step. An
//!   image's row is the image's: it's painted, not edited here.
//! - **A colour of three numbers** marked [`LinearRgb`](sapphire_reflect::LinearRgb) (a character region's
//!   shade, subsurface, highlight, rim, outline, emission and matcap colours): a picker in linear light and its
//!   sRGB hex beside the numbers, which stay. A field a later package marks the same gets them with nothing here.
//!   The three channels are three `SetProperty`s in one gesture, since a whole array can't be set: one step.
//! - **The look pane:** a ramp, or a character's material, shows on the look-dev stage on the playable kind
//!   that wears it ([`crate::look::wearer`]: the cook's index from the ramp to its materials and their meshes,
//!   then the playable kind whose file names the mesh), at the pane's shot, tier and hour. The stage is what the
//!   last cook made: a save cooks (M6 T5), and once the cook lands the viewport stands the stage again on it, as a
//!   capture of that cook stands. A material's cook refusal shows on its field (M6 T6); a ramp's names its
//!   material and row in the Problems pane.
//!
//! What a picked stop, a drag and a hex being typed hold is keyed by document and path, so two open ramps with
//! the same rows never share them.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Color32, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use sapphire_assets::AssetId;
use sapphire_assets::material::AnimeCharacterMaterial;
use sapphire_assets::ramp::{
    ColorStop, DEFAULT_WIDTH, Evaluate, Interpolation, Ramp, RampMap, SrgbColor, StopRamp, stored,
};
use sapphire_document::{PropertyPath, Step, walk, write};
use sapphire_math::color::exact::{linear_to_srgb, srgb_to_linear, unorm8};
use sapphire_stage::scene::TownLook;

use super::dispatch::last_step;
use super::look::{hour_slider, shots_and_tiers};
use super::{Editor, TypedAt};
use crate::commands::Command;
use crate::edits::EditError;
use crate::look::LookShown;
use crate::shell::Pane;

/// An empty ramp's first stop: white, which leaves a region's colour as it is.
const EMPTY_RAMP_STOP: SrgbColor = SrgbColor([255, 255, 255, 255]);

/// What a stop's drag and a colour's are, in the history.
const MOVE_STOP: &str = "move a ramp's stop";
const RECOLOR: &str = "recolor";

/// The panel's state: who wears what the look pane shows, and what a person has hold of.
#[derive(Debug, Default)]
pub(super) struct MaterialsPanel {
    /// Who wore the document, by the cook it was found in: found again when either changes.
    worn: Option<Worn>,
    /// The town's own look, held so the stage sees one look throughout.
    town: Option<Arc<TownLook>>,
    /// The picked stop: its document, its ramp's path, and its place.
    stop: Option<(AssetId, String, usize)>,
    /// The stop being dragged along its row: its document, its ramp's path, and its place.
    dragging: Option<(AssetId, String, usize)>,
    /// A colour picker's drag is under way on this document: its gesture ends when the pointer lets go.
    coloring: Option<AssetId>,
    /// The popup's response can keep changing after Cancel, until the same press ends.
    cancelled_color: bool,
    /// Each ramp's row as drawn, by its document and path, for the document's revision it was evaluated at.
    rows: HashMap<(AssetId, String), Row>,
}

impl MaterialsPanel {
    pub(super) fn holds(&self) -> bool {
        self.dragging.is_some() || self.coloring.is_some()
    }

    pub(super) fn cancel(&mut self) {
        self.dragging = None;
        self.cancelled_color |= self.coloring.take().is_some();
    }

    pub(super) fn release(&mut self) {
        self.dragging = None;
        self.coloring = None;
        self.cancelled_color = false;
    }

    pub(super) fn forget(&mut self, id: AssetId) {
        self.rows.retain(|(of, _), _| *of != id);
        self.stop.take_if(|(of, _, _)| *of == id);
        self.worn.take_if(|worn| worn.id == id);
        if self.dragging.as_ref().is_some_and(|(of, _, _)| *of == id) || self.coloring == Some(id) {
            self.cancel();
        }
    }
}

/// A ramp's row as drawn, and the document's revision it was evaluated at.
type Row = (u64, Vec<[u8; 4]>);

#[derive(Debug)]
struct Worn {
    id: AssetId,
    generation: u64,
    character: Option<AssetId>,
}

/// What a document is to the look pane, if it's worn: a ramp or a character's material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wearable {
    Ramp,
    Material,
}

impl Editor {
    fn wearable(&self, id: AssetId) -> Option<Wearable> {
        if self.documents.get::<RampMap>(id).is_some() {
            Some(Wearable::Ramp)
        } else if self.documents.get::<AnimeCharacterMaterial>(id).is_some() {
            Some(Wearable::Material)
        } else {
            None
        }
    }

    /// The playable kind that wears `id` in the last cook, found again once a cook lands.
    fn wearer_of(&mut self, id: AssetId) -> Option<AssetId> {
        self.thumbnails.follow(self.content.as_deref(), self.cooks_landed(), &self.documents);
        let generation = self.thumbnails.generation();
        if let Some(worn) = &self.materials.worn
            && (worn.id, worn.generation) == (id, generation)
        {
            return worn.character;
        }
        let character = crate::look::wearer(id, &self.documents, self.thumbnails.index());
        self.materials.worn = Some(Worn { id, generation, character });
        character
    }

    /// What the viewport shows of the current document while the look pane is open, if it's a ramp or a
    /// character's material a playable kind wears: that kind on the look-dev stage, at the pane's view, as the last
    /// cook has it.
    pub(super) fn worn_shown(&mut self) -> Option<LookShown> {
        let id = self.current?;
        self.wearable(id)?;
        if !self.shell.is_open(Pane::Look) {
            return None;
        }
        let character = self.wearer_of(id)?;
        let look = Arc::clone(self.materials.town.get_or_insert_with(|| Arc::new(TownLook::default())));
        let note = self
            .documents
            .is_dirty(id)
            .then(|| "The stage shows the last cook: a save cooks the edits since".to_owned());
        Some(LookShown { view: self.look.view, look, note, effect: None, character })
    }

    /// The look pane over a ramp or a character's material: the view's controls and who wears it. `false` if the
    /// current document is neither.
    pub(super) fn worn_panel(&mut self, ui: &mut Ui) -> bool {
        let Some(id) = self.current else { return false };
        let Some(wearable) = self.wearable(id) else { return false };
        let mut asked = Vec::new();
        let view = self.look.view;
        shots_and_tiers(ui, view, &mut asked);
        hour_slider(ui, view, &mut asked);
        let what = match wearable {
            Wearable::Ramp => "ramp",
            Wearable::Material => "material",
        };
        let says = match self.wearer_of(id) {
            Some(kind) => {
                let name = self.documents.sidecars().source_of(kind);
                let name =
                    name.as_deref().and_then(|path| path.file_name()).map(|name| name.to_string_lossy());
                format!(
                    "{} wears this {what}: the stage shows it as the last cook has it, and a save cooks it.",
                    name.as_deref().unwrap_or("a playable kind")
                )
            }
            None if self.thumbnails.index().is_none() => {
                format!(
                    "No cook's index says who wears this {what}: `cargo xtask content --cook editor` makes one."
                )
            }
            None => {
                format!("No playable character wears this {what} in the last cook, so no stage shows it.")
            }
        };
        ui.label(RichText::new(says).weak());
        for command in asked {
            self.act(command);
        }
        true
    }

    /// Begins a gesture called `label` on `id` if none is under way: a drag's first frame, or its first after an
    /// undo or a save ended its gesture.
    fn hold_gesture(&mut self, id: AssetId, label: &str) {
        if !self.documents.any(id).is_some_and(|document| document.in_gesture()) {
            self.act(Command::Begin(label.to_owned()));
        }
    }

    /// The stops of the ramp at `path` in the document `id`, as it reads now. `None` for an image's row.
    fn ramp_of(&self, id: AssetId, path: &PropertyPath) -> Option<StopRamp> {
        let root = self.documents.any(id)?.value_reflect()?;
        match walk::get(root, path).ok()?.try_downcast_ref::<Ramp>()? {
            Ramp::Stops(ramp) => Some(ramp.clone()),
            Ramp::Image(_) => None,
        }
    }

    /// The ramp at `path` in the document `id`: its row as the cook stores it, its stops' handles and the picked
    /// stop's colour. Nothing for an image's row.
    pub(super) fn ramp_widget(&mut self, ui: &mut Ui, id: AssetId, path: &PropertyPath) {
        let Some(document) = self.documents.any(id) else { return };
        let Some(root) = document.value_reflect() else { return };
        let default =
            root.try_downcast_ref::<RampMap>().map_or(Interpolation::OkLab, |map| map.interpolation);
        let Some(Ramp::Stops(ramp)) =
            walk::get(root, path).ok().and_then(|value| value.try_downcast_ref::<Ramp>())
        else {
            ui.label(RichText::new("A row of a painted image: paint it, and the cook reads it.").weak());
            return;
        };
        let ramp = ramp.clone();
        let revision = document.revision();
        let stops_path = path.join(Step::Index(0)).join(Step::Field("stops".to_owned()));
        let key = stops_path.to_string();
        let width = ui.available_width().clamp(120.0, 420.0);
        let (strip, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        let painter = ui.painter_at(strip);
        // Evaluated once a revision of the document: a row is 256 texels of OkLab blends.
        let row = self
            .materials
            .rows
            .entry((id, key.clone()))
            .or_insert_with(|| (revision, ramp.stored_row(DEFAULT_WIDTH, default)));
        if row.0 != revision {
            *row = (revision, ramp.stored_row(DEFAULT_WIDTH, default));
        }
        let texels = &row.1;
        let step = width / texels.len().max(1) as f32;
        for (x, [r, g, b, _]) in texels.iter().enumerate() {
            let left = strip.left() + step * x as f32;
            let texel = Rect::from_min_max(pos2(left, strip.top()), pos2(left + step + 0.5, strip.bottom()));
            painter.rect_filled(texel, 0.0, Color32::from_rgb(*r, *g, *b));
        }
        // Stops whose handles overlap (a hard edge's, or near ones) stack them, a row each, so every one can be
        // taken.
        let layers = handle_layers(&ramp.stops, width);
        let rows = layers.iter().max().map_or(1, |most| most + 1);
        let (handles, _) = ui.allocate_exact_size(vec2(width, 14.0 * rows as f32), Sense::hover());
        let picked =
            self.materials.stop.as_ref().filter(|(of, at, _)| *of == id && *at == key).map(|(_, _, at)| *at);
        for (index, stop) in ramp.stops.iter().enumerate() {
            let x = handles.left() + stop.at.clamp(0.0, 1.0) * width;
            let y = handles.top() + 7.0 + 14.0 * layers[index] as f32;
            let rect = Rect::from_center_size(pos2(x, y), vec2(HANDLE_WIDTH, 14.0));
            let response = ui
                .interact(
                    rect,
                    ui.make_persistent_id(("ramp stop", id, &key, index)),
                    Sense::click_and_drag(),
                )
                .on_hover_text(format!("stop {index} at {}", stop.at));
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Stop {index} of {key}"))
            });
            let [r, g, b, _] = stop.color.0;
            let outline = if picked == Some(index) { Color32::WHITE } else { Color32::from_gray(90) };
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    pos2(x, rect.top()),
                    pos2(rect.right(), rect.bottom()),
                    pos2(rect.left(), rect.bottom()),
                ],
                Color32::from_rgb(r, g, b),
                Stroke::new(1.5, outline),
            ));
            let this = (id, key.clone(), index);
            if response.clicked() || response.drag_started() {
                self.materials.stop = Some(this.clone());
            }
            if response.drag_started() {
                self.materials.dragging = Some(this.clone());
                self.hold_gesture(id, MOVE_STOP);
            }
            let dragging = self.materials.dragging.as_ref() == Some(&this);
            if dragging
                && response.dragged()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                let before = index.checked_sub(1).map(|at| ramp.stops[at].at);
                let after = ramp.stops.get(index + 1).map(|next| next.at);
                let at = dragged_at((pointer.x - handles.left()) / width, before, after);
                if at.to_bits() != stop.at.to_bits() {
                    self.hold_gesture(id, MOVE_STOP);
                    let path = stops_path.join(Step::Index(index)).join(Step::Field("at".to_owned()));
                    self.act(Command::SetProperty { path: path.to_string(), value: float_literal(at) });
                }
            }
            if response.drag_stopped() && dragging {
                self.materials.dragging = None;
                if self.documents.any(id).is_some_and(|document| document.in_gesture()) {
                    self.act(Command::End);
                }
            }
        }
        let mut asked = Vec::new();
        ui.horizontal(|ui| {
            if ui.button("Add a stop").clicked() {
                // The click lands before a value being typed does, a stop's colour say, and the list written here is
                // whole: it would take that back.
                if !self.take_typed() {
                    self.refuse("fix or drop the typed value before adding a stop");
                } else if let Some(ramp) = self.ramp_of(id, path) {
                    // Written as every value is, through reflection, so a field a later version adds is written too.
                    let stops = with_stop_added(&ramp, picked, default);
                    match self.documents.any(id).map(|document| write::canonical(&stops, document.registry()))
                    {
                        Some(Ok(value)) => {
                            asked.push(Command::SetProperty { path: stops_path.to_string(), value })
                        }
                        Some(Err(why)) => self.refuse(why.to_string()),
                        None => {}
                    }
                }
            }
            if let Some(index) = picked.filter(|index| *index < ramp.stops.len() && ramp.stops.len() > 1)
                && ui.button("Remove the stop").clicked()
            {
                asked.push(Command::RemoveEntry(stops_path.join(Step::Index(index)).to_string()));
                self.materials.stop = None;
            }
        });
        if let Some(index) = picked.filter(|index| *index < ramp.stops.len()) {
            let stop = ramp.stops[index];
            let color_path = stops_path.join(Step::Index(index)).join(Step::Field("color".to_owned()));
            ui.horizontal(|ui| {
                ui.label(format!("Stop {index} at {}", stop.at));
                let [r, g, b, a] = stop.color.0;
                let mut color = Color32::from_rgb(r, g, b);
                let response = egui::color_picker::color_edit_button_srgba(
                    ui,
                    &mut color,
                    egui::color_picker::Alpha::Opaque,
                );
                if !self.materials.cancelled_color
                    && response.changed()
                    && color != Color32::from_rgb(r, g, b)
                {
                    let picked = SrgbColor([color.r(), color.g(), color.b(), a]);
                    self.hold_gesture(id, RECOLOR);
                    self.materials.coloring = Some(id);
                    let value = format!("\"{picked}\"");
                    asked.push(Command::SetProperty { path: color_path.to_string(), value });
                }
                self.hex_field(ui, id, &color_path, &stop.color.to_string());
            });
        }
        for command in asked {
            self.act(command);
        }
    }

    /// A colour of three numbers in linear light at `path` in the document `id`, `values` as it reads: a picker and
    /// its sRGB hex. A colour over 1 (a highlight's or a glow's intensity) has only its numbers.
    pub(super) fn rgb_widget(&mut self, ui: &mut Ui, id: AssetId, path: &PropertyPath, values: [f32; 3]) {
        if values.iter().any(|value| !(0.0..=1.0).contains(value)) {
            return;
        }
        let mut color = values;
        let response = egui::color_picker::color_edit_button_rgb(ui, &mut color);
        let mut set = None;
        if !self.materials.cancelled_color && response.changed() && color != values {
            self.materials.coloring = Some(id);
            set = Some(color);
        }
        let hex = SrgbColor([values[0], values[1], values[2], 1.0].map(encode8));
        self.hex_field(ui, id, path, &hex.to_string());
        let Some(color) = set else { return };
        self.hold_gesture(id, RECOLOR);
        for (channel, value) in color.iter().enumerate() {
            if value.to_bits() != values[channel].to_bits() {
                let path = path.join(Step::Index(channel));
                self.act(Command::SetProperty { path: path.to_string(), value: float_literal(*value) });
            }
        }
    }

    /// The field of a colour's sRGB hex, `shown` until it's typed over, held and landed as any field's text is
    /// ([`super::Typed`]).
    fn hex_field(&mut self, ui: &mut Ui, id: AssetId, path: &PropertyPath, shown: &str) {
        let key = path.to_string();
        let field = egui::Id::unique(("hex", id, &key));
        let at = TypedAt::Hex { document: id, path: path.clone(), label: last_step(path) };
        let response = self
            .text_field_across(ui, field, |_| at, shown, 70.0)
            .on_hover_text("As 8-bit sRGB hex: Enter or a click away sets it");
        let text = self
            .typed
            .as_ref()
            .filter(|typed| typed.field == field)
            .map_or(shown, |typed| typed.text.as_str());
        // Found by its field: there's one for each colour shown.
        response.widget_info(|| egui::WidgetInfo {
            label: Some(format!("{key} as hex")),
            ..egui::WidgetInfo::text_edit(true, shown, text, "")
        });
    }

    /// Sets the colour at `path` in the document `id` to the hex `text`, as one step, and gives the commands that do
    /// the same. A colour the file spells as hex keeps its alpha unless eight digits say one; one of three numbers
    /// takes the channels that change, in linear light.
    pub(super) fn spell_hex(
        &mut self,
        id: AssetId,
        path: &PropertyPath,
        text: &str,
    ) -> Result<Vec<Command>, EditError> {
        let text = text.trim();
        let SrgbColor([r, g, b, a]) = text.parse::<SrgbColor>().map_err(|why| EditError(why.to_string()))?;
        if let Some(now) = self.rgb_of(id, path) {
            let color = [r, g, b].map(|code| srgb_to_linear(f32::from(code) / 255.0));
            let sets: Vec<(PropertyPath, String)> = (0..3)
                .filter(|channel| color[*channel].to_bits() != now[*channel].to_bits())
                .map(|channel| (path.join(Step::Index(channel)), float_literal(color[channel])))
                .collect();
            self.documents.together(RECOLOR, |documents| {
                let Some(document) = documents.edit(id) else {
                    return Err(EditError(format!("no document with the ID {id} is open")));
                };
                for (path, value) in &sets {
                    document.set_spelled(RECOLOR, path, value)?;
                }
                Ok(())
            })?;
            let sets =
                sets.into_iter().map(|(path, value)| Command::SetProperty { path: path.to_string(), value });
            return Ok(std::iter::once(Command::Begin(RECOLOR.to_owned()))
                .chain(sets)
                .chain([Command::End])
                .collect());
        }
        // A stop's: six digits keep its alpha.
        let now = self
            .documents
            .any(id)
            .and_then(|document| document.value_reflect())
            .and_then(|root| walk::get(root, path).ok()?.try_downcast_ref::<SrgbColor>().copied())
            .ok_or_else(|| EditError(format!("there's no colour at {path}")))?;
        let a = if text.len() == 9 { a } else { now.0[3] };
        let value = format!("\"{}\"", SrgbColor([r, g, b, a]));
        self.spell(id, &format!("edit {}", last_step(path)), path, &value)?;
        Ok(vec![Command::SetProperty { path: path.to_string(), value }])
    }
}

/// An 8-bit sRGB code of a linear channel by the exact curve, so a code typed reads back as itself.
fn encode8(linear: f32) -> u8 {
    unorm8(linear_to_srgb(linear))
}

/// A stop dragged to `u` along its row: held between its neighbours' places (a stop may share one, for a hard
/// edge) and to a thousandth.
#[must_use]
pub fn dragged_at(u: f32, before: Option<f32>, after: Option<f32>) -> f32 {
    let (low, high) = (before.unwrap_or(0.0), after.unwrap_or(1.0));
    let at = ((u.clamp(0.0, 1.0) * 1000.0).round() / 1000.0).clamp(low, high.max(low));
    if at.is_finite() { at } else { low }
}

/// `ramp`'s stops with one more, halfway into the gap after `picked` if a stop's picked and that gap is wider than
/// 0.0015 (on the thousandth grid a drag holds stops to, two thousandths or more), else the widest of all; put into
/// the list at that gap, its colour the row's there and its blend the split stop's, so the row draws as it did
/// until the stop moves. An empty ramp's first stop is opaque white, a ramp that leaves the base colour be.
#[must_use]
pub fn with_stop_added(ramp: &StopRamp, picked: Option<usize>, default: Interpolation) -> Vec<ColorStop> {
    let stops = &ramp.stops;
    let mut places: Vec<f32> = Vec::with_capacity(stops.len() + 2);
    places.push(0.0);
    places.extend(stops.iter().map(|stop| stop.at));
    places.push(1.0);
    // Gaps between neighbours, the ends included: gap `i` is before stop `i`.
    let wide = |gap: usize| places[gap + 1] - places[gap];
    let widest = (0..places.len() - 1).max_by(|a, b| wide(*a).total_cmp(&wide(*b))).unwrap_or(0);
    // The gap after the picked stop, unless it has no width: the last stop at 1, a hard edge's first, or a gap
    // of 0.0015 or less (under two thousandths on the grid), whose halfway point rounds to a thousandth onto one of
    // its ends.
    let gap =
        picked.filter(|index| *index < stops.len()).map(|index| index + 1).filter(|gap| wide(*gap) > 0.0015);
    let gap = gap.unwrap_or(widest);
    let at = ((places[gap] + places[gap + 1]) * 0.5 * 1000.0).round() / 1000.0;
    let color =
        if stops.is_empty() { EMPTY_RAMP_STOP } else { SrgbColor(stored(ramp.evaluate(at, default))) };
    // The stop whose blend to the next this one splits hands it on, so both halves blend as the whole did.
    let interpolation = gap.checked_sub(1).and_then(|split| stops[split].interpolation);
    // Into the list at its gap, between the stops it splits, whatever the rounding made of its place.
    let mut added = stops.clone();
    added.insert(gap, ColorStop { at, color, interpolation });
    added
}

/// A stop's handle across, in points.
const HANDLE_WIDTH: f32 = 10.0;

/// Each stop's row among the handles on a row `width` points across: the lowest that no stop before it whose
/// handle overlaps its own takes, so stops sharing a place, or close enough that their handles overlap, each sit
/// on a row of their own.
fn handle_layers(stops: &[ColorStop], width: f32) -> Vec<usize> {
    let x = |stop: &ColorStop| stop.at.clamp(0.0, 1.0) * width;
    let mut layers: Vec<usize> = Vec::with_capacity(stops.len());
    for (index, stop) in stops.iter().enumerate() {
        let taken: Vec<usize> = (0..index)
            .filter(|before| (x(&stops[*before]) - x(stop)).abs() < HANDLE_WIDTH)
            .map(|before| layers[before])
            .collect();
        layers.push((0..).find(|layer| !taken.contains(layer)).unwrap_or(0));
    }
    layers
}

/// A number as a file writes it: its shortest spelling, with a point.
fn float_literal(value: f32) -> String {
    let spelled = value.to_string();
    if spelled.contains(['.', 'e', 'E']) { spelled } else { format!("{spelled}.0") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_holds_a_colour_off_until_release_and_close_drops_only_its_rows() {
        let mut panel = MaterialsPanel::default();
        let a = AssetId::from_bytes([1; 16]);
        let b = AssetId::from_bytes([2; 16]);
        for id in [a, b] {
            panel.rows.insert((id, "day".into()), (1, vec![[0; 4]]));
        }
        panel.coloring = Some(a);
        assert!(panel.holds());
        panel.cancel();
        assert!(!panel.holds());
        assert!(panel.cancelled_color);
        panel.release();
        assert!(!panel.cancelled_color);
        panel.forget(a);
        assert_eq!(panel.rows.len(), 1);
        assert!(panel.rows.contains_key(&(b, "day".into())));
    }

    fn color(text: &str) -> SrgbColor {
        text.parse().expect("a color")
    }

    fn ramp(stops: &[(f32, &str)]) -> StopRamp {
        let stops =
            stops.iter().map(|(at, text)| ColorStop { at: *at, color: color(text), interpolation: None });
        StopRamp { interpolation: None, stops: stops.collect() }
    }

    /// A drag stops at its neighbours, may meet one, and lands on a thousandth.
    #[test]
    fn a_dragged_stop_stays_between_its_neighbours() {
        assert_eq!(dragged_at(0.4567, Some(0.2), Some(0.8)), 0.457);
        assert_eq!(dragged_at(0.9, Some(0.2), Some(0.8)), 0.8);
        assert_eq!(dragged_at(0.1, Some(0.2), Some(0.8)), 0.2);
        assert_eq!(dragged_at(-3.0, None, Some(0.5)), 0.0);
        assert_eq!(dragged_at(4.0, Some(0.5), None), 1.0);
        assert_eq!(dragged_at(f32::NAN, Some(0.25), None), 0.25);
    }

    /// The most an added stop moves any of `before`'s texels by, and that the stops stay in order.
    fn moved_by(before: &StopRamp, picked: Option<usize>) -> u8 {
        let stops = with_stop_added(before, picked, Interpolation::OkLab);
        assert_eq!(stops.len(), before.stops.len() + 1);
        assert!(stops.windows(2).all(|pair| pair[0].at <= pair[1].at), "{picked:?}: {stops:?}");
        let after = StopRamp { interpolation: before.interpolation, stops };
        let (old, new) = (
            before.stored_row(DEFAULT_WIDTH, Interpolation::OkLab),
            after.stored_row(DEFAULT_WIDTH, Interpolation::OkLab),
        );
        old.iter()
            .zip(&new)
            .flat_map(|(a, b)| a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)))
            .max()
            .unwrap_or(0)
    }

    /// An added stop goes halfway into the gap, takes the row's colour there and the split stop's blend, so the
    /// row's texels don't move, and keeps the stops in order: with the document's blend, and with a stop's own
    /// `Step` (a hard terminator) or `Linear`.
    #[test]
    fn an_added_stop_leaves_the_row_as_it_was() {
        let before = ramp(&[(0.0, "#e3a184"), (0.7, "#6c7bb8"), (1.0, "#30285a")]);
        for picked in [None, Some(0), Some(1), Some(2)] {
            // The new stop's colour is the row's at its place, to 8 bits: the texels each side differ by a code at
            // most, where OkLab's blend through the rounded colour lands a hair apart.
            assert!(moved_by(&before, picked) <= 1, "{picked:?}");
        }
        assert_eq!(
            with_stop_added(&before, None, Interpolation::OkLab)[1].at,
            0.35,
            "the widest gap is 0 to 0.7"
        );
        assert_eq!(with_stop_added(&before, Some(1), Interpolation::OkLab)[2].at, 0.85);
        for own in [Interpolation::Step, Interpolation::Linear] {
            let mut split = ramp(&[(0.2, "#e3a184"), (0.8, "#30285a")]);
            split.stops[0].interpolation = Some(own);
            let added = with_stop_added(&split, Some(0), Interpolation::OkLab);
            assert_eq!(
                (added[1].at, added[1].interpolation),
                (0.5, Some(own)),
                "it carries the split stop's blend"
            );
            // A step's row is the stop's colour flat to the next: exactly as it was. A linear blend's to a code.
            let most = moved_by(&split, Some(0));
            assert!(most <= u8::from(own != Interpolation::Step), "{own:?}: by {most}");
        }
    }

    /// An Add on a stop whose gap after it has no width (the last at 1, a hard edge's first, a gap under two
    /// thousandths) goes to the widest gap instead of onto it; an empty ramp's first stop is opaque.
    #[test]
    fn an_added_stop_never_lands_on_another() {
        let edge = ramp(&[(0.0, "#e3a184"), (0.4, "#e3a184"), (0.4, "#30285a"), (1.0, "#30285a")]);
        for picked in [Some(1), Some(3)] {
            let added = with_stop_added(&edge, picked, Interpolation::OkLab);
            assert_eq!(added.iter().filter(|stop| stop.at == 0.7).count(), 1, "{picked:?}: {added:?}");
            assert!(moved_by(&edge, picked) <= 1);
        }
        // A gap of a thousandth has no width an added stop can take: it goes to the widest gap, into the list
        // after the stop whose blend it splits, and carries that stop's own `Step`.
        let mut near = ramp(&[(0.4, "#e3a184"), (0.401, "#6c7bb8"), (1.0, "#30285a")]);
        near.stops[1].interpolation = Some(Interpolation::Step);
        let added = with_stop_added(&near, Some(0), Interpolation::OkLab);
        assert_eq!(added[2].interpolation, Some(Interpolation::Step), "{added:?}");
        assert!((0.7..=0.701).contains(&added[2].at), "halfway from 0.401 to 1: {added:?}");
        assert_eq!(moved_by(&near, Some(0)), 0, "a step's row is flat to the next stop");
        let empty = StopRamp { interpolation: None, stops: Vec::new() };
        let added = with_stop_added(&empty, None, Interpolation::OkLab);
        assert_eq!((added.len(), added[0].at, added[0].color), (1, 0.5, EMPTY_RAMP_STOP));
        assert_eq!(EMPTY_RAMP_STOP.0[3], 255, "opaque");
    }

    /// Stops whose handles overlap, sharing a place or near it, stack them a row each; the rest sit on the first
    /// row.
    #[test]
    fn overlapping_handles_stack() {
        let edge =
            ramp(&[(0.0, "#000000"), (0.4, "#111111"), (0.4, "#222222"), (0.4, "#333333"), (1.0, "#444444")]);
        assert_eq!(handle_layers(&edge.stops, 420.0), [0, 0, 1, 2, 0]);
        let near = ramp(&[(0.4, "#111111"), (0.401, "#222222"), (0.5, "#333333")]);
        assert_eq!(
            handle_layers(&near.stops, 420.0),
            [0, 1, 0],
            "0.4 and 0.401 overlap; 0.5 is 42 points on"
        );
        assert_eq!(handle_layers(&near.stops, 50.0), [0, 1, 2], "on a narrow row all three overlap");
    }

    /// A list of stops is written through reflection as every value is, every field spelled, and reads back.
    #[test]
    fn stops_write_through_reflection() {
        let mut stops = ramp(&[(0.0, "#e3a184"), (1.0, "#30285ac0")]).stops;
        stops[0].interpolation = Some(Interpolation::Step);
        let registry = sapphire_document::kinds::registry_of::<RampMap>();
        let literal = write::canonical(&stops, &registry).expect("writes");
        assert_eq!(
            literal,
            r##"[(at: 0.0, color: "#e3a184", interpolation: Some(Step)), (at: 1.0, color: "#30285ac0", interpolation: None)]"##
        );
        let read: Vec<ColorStop> = ron::from_str(&literal).expect("reads");
        assert_eq!(read, stops);
    }

    /// A colour's hex is its 8-bit sRGB code by the exact curve, and reads back to the same code.
    #[test]
    fn a_colours_hex_is_its_srgb_code() {
        for code in [0_u8, 1, 54, 128, 200, 255] {
            let linear = srgb_to_linear(f32::from(code) / 255.0);
            assert_eq!(encode8(linear), code);
            let written: f32 = float_literal(linear).parse().expect("a number");
            assert_eq!(encode8(written), code, "{}", float_literal(linear));
        }
    }
}
