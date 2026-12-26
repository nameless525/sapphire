//! The effects pane (M6 T14): the current effects library's effects, the picked one's layers (emitters, trail,
//! mesh layers, decals) and their numbers and curves, and the look-dev stage a sandbox `--effect` capture stands on
//! (`sapphire_stage::lookdev::stand`), which the viewport draws ([`crate::viewport`]), playing the effect on a loop
//! in front of the character from a playhead, at a shot, a tier and a place, as the library reads now.
//!
//! Every edit is the document's: a number by [`Command::Begin`], [`Command::SetProperty`] and [`Command::End`], a
//! curve's key by [`Command::MoveCurveKey`] (a drag, one step of undo with its `Begin` and `End`),
//! [`Command::AddCurveKey`] and [`Command::RemoveCurveKey`], each worked out and checked by [`crate::effects::Keys`]
//! and written as the whole curve. An emitter's schema-5 terms (M6 N12) are the document's own commands too: a force or
//! an event added, or forces reordered, is the whole list by [`Command::SetProperty`], spelled through reflection
//! ([`write::canonical`]); one taken out is [`Command::RemoveEntry`]; a ground, a wrap box, a step or a sheet turned
//! off is [`Command::SetOption`], and so is a cast light (M6 N13), turned on whole; a light, a path, a source or a
//! trigger picked is [`Command::PickVariant`]; each a step of undo, and what the library refuses is refused in its
//! words. A stateless emitter's far line (M6 line 51) turns on whole and off as one gesture, its far opacity set back
//! to 1 before the line goes, so the library reads between the two. How the stage shows is the pane's:
//! [`Command::PickEffect`], [`Command::EffectTime`], [`Command::PlayEffect`], [`Command::EffectLoop`],
//! [`Command::EffectsShot`], [`Command::EffectsTier`] and [`Command::EffectsPlace`]. Nothing
//! cooks: the stage takes the library as it reads. [`Command::FireInFight`] plays it in the game's fight instead (M6
//! T19's child).

use std::sync::Arc;

use bevy_reflect::PartialReflect;
use egui::{Color32, Pos2, RichText, Sense, Stroke, Ui, pos2, vec2};
use sapphire_assets::AssetId;
use sapphire_document::{PropertyPath, walk, write};
use sapphire_render::quality::TierId;
use sapphire_stage::scene::TownLook;
use sapphire_stage::vfx::MAX_TICKS;
use sapphire_vfx::{
    Curve, Distortion, Effect, EffectLibrary, EmitterDesc, EventTrigger, Force, MAX_EVENTS, MAX_FORCES,
    Render, Sim,
};

use super::Editor;
use crate::commands::{Command, Picked};
use crate::effects::{
    BENDS, Bounds, EffectsView, FAR_LINE, ForceKind, GROUND_NUMBERS, HOUR, KeyBounds, Keys, LIGHT_NUMBERS,
    LIGHTS, Layer, MESH_ALIGNS, MESH_SHAPES, Place, RENDERS, SOURCES, SPIN_NUMBERS, STEPS, TRIGGERS, WRAP,
    WRAP_NUMBERS, bend_added, budget_line, emitter_terms, events_added, far_numbers, force_numbers,
    forces_added, forces_moved, light_added, light_values, render_name, render_picked, render_refused,
    sheet_name, source_name, source_numbers, takes_light,
};
use crate::game::GameTarget;
use crate::look::{LookShot, LookShown, LookView, Side};

/// The pane's state: how the stage shows, and what a person has hold of.
#[derive(Debug, Default)]
pub(super) struct EffectsPanel {
    pub(super) view: EffectsView,
    /// The library as it last read, and the document's revision it read at, read again only when that moves.
    read: Option<(AssetId, u64, Arc<EffectLibrary>)>,
    /// Render options for the emitter path in the current read of the library.
    rendered: String,
    refusals: Vec<(&'static str, String)>,
    /// The town's own look, which the effect plays in front of, held so the stage sees one look throughout.
    town: Option<Arc<TownLook>>,
    /// Since when it's played, and from which tick: the playhead moves on with the clock from there.
    since: Option<(f64, u32)>,
    /// The layer picked, and the curve of it.
    layer: Option<Layer>,
    curve: usize,
    /// The key of the curve last picked.
    key: Option<usize>,
    /// The key being dragged, and the values the widget's height spans while it is.
    drag: Option<Drag>,
}

#[derive(Debug)]
struct Drag {
    curve: String,
    key: usize,
    span: (f32, f32),
}

/// What a drag of a curve's key is in the history.
const MOVE_CURVE_KEY: &str = "move a curve's key";

impl Editor {
    /// Whether the effects pane's curve holds a key being dragged.
    pub(super) fn effects_holds_a_key(&self) -> bool {
        self.effects.drag.is_some()
    }

    /// Lets go of the curve's key being dragged: the drag was taken back.
    pub(super) fn effects_let_go(&mut self) {
        self.effects.drag = None;
    }

    /// How the effects pane shows the stage.
    #[must_use]
    pub fn effects_view(&self) -> &EffectsView {
        &self.effects.view
    }

    pub(super) fn forget_effects(&mut self, id: AssetId) {
        if self.effects.read.as_ref().is_some_and(|(read, ..)| *read == id) {
            self.effects.read = None;
        }
    }

    /// The current document, if it's an effects library that has read, as it reads now.
    fn current_library(&mut self) -> Option<(AssetId, Arc<EffectLibrary>)> {
        let id = self.current?;
        let document = self.documents.get::<EffectLibrary>(id)?;
        let revision = document.revision();
        let fresh = self.effects.read.as_ref().is_some_and(|(read, at, _)| *read == id && *at == revision);
        if !fresh {
            let library = Arc::new(document.last_good()?.clone());
            self.effects.read = Some((id, revision, library));
            self.effects.rendered.clear();
            self.effects.refusals.clear();
        }
        self.effects.read.as_ref().map(|(id, _, library)| (*id, Arc::clone(library)))
    }

    /// What the viewport shows of the current document, if it's an effects library that reads: the effect at the
    /// playhead on the look-dev town at the pane's shot and tier, at [`HOUR`], the playhead moved on first if it's
    /// playing.
    pub(super) fn effects_shown(&mut self) -> Option<LookShown> {
        let (_, library) = self.current_library()?;
        let now = self.now;
        let panel = &mut self.effects;
        if panel.view.playing {
            let (since, from) = *panel.since.get_or_insert((now, panel.view.ticks));
            let frames = ((now - since).max(0.0) * 60.0) as u32;
            panel.view.ticks = EffectsView { ticks: from, ..panel.view.clone() }.played(frames);
        } else {
            panel.since = None;
        }
        let view = &panel.view;
        let look = Arc::clone(panel.town.get_or_insert_with(|| Arc::new(TownLook::default())));
        let shown =
            LookView { shot: view.shot, tier: view.tier, hour: HOUR, side: Side::Edited, adaptation: false };
        let (effect, character) = (Some(view.effect_at(library)), game_combat::playable::KIND);
        Some(LookShown { view: shown, look, note: None, effect, character })
    }

    /// What [`Command::PickEffect`] does.
    pub(super) fn pick_effect(&mut self, name: &str) {
        let Some((_, library)) = self.current_library() else {
            return self.refuse("no effects library to play an effect of");
        };
        if library.find(name).is_none() {
            return self.refuse(format!("the library has no effect called {name:?}"));
        }
        let panel = &mut self.effects;
        if panel.view.effect.as_deref() != Some(name) {
            (panel.layer, panel.curve, panel.key) = (None, 0, None);
        }
        panel.view.effect = Some(name.to_owned());
        panel.since = None;
    }

    /// What [`Command::EffectTime`] does.
    pub(super) fn effect_time(&mut self, ticks: u32) {
        if ticks > MAX_TICKS {
            return self.refuse(format!("the playhead goes to at most {MAX_TICKS} ticks, a minute"));
        }
        let view = &mut self.effects.view;
        (view.ticks, view.playing) = (ticks, false);
        self.effects.since = None;
    }

    /// Start from the displayed tick even if no paused frame was drawn.
    pub(super) fn play_effect(&mut self, on: bool) {
        if self.effects.view.playing != on {
            self.effects.view.playing = on;
            self.effects.since = None;
        }
    }

    /// What [`Command::EffectLoop`] does.
    pub(super) fn effect_loop(&mut self, ticks: u32) {
        if !(1..=MAX_TICKS).contains(&ticks) {
            return self.refuse(format!("a loop is 1 to {MAX_TICKS} ticks, not {ticks}"));
        }
        let view = &mut self.effects.view;
        view.length = ticks;
        view.ticks = view.ticks.min(ticks - 1);
        self.effects.since = None;
    }

    /// The current library's curve at `curve`, and its path, or why not.
    fn curve_at(&self, curve: &str) -> Result<(AssetId, PropertyPath, Keys), String> {
        let id = self.current.ok_or("no document to edit")?;
        let document =
            self.documents.get::<EffectLibrary>(id).ok_or("the document isn't an effects library")?;
        let library = document.value().ok_or("the library doesn't read, so its curves can't be edited")?;
        let path: PropertyPath = curve.parse().map_err(|error| format!("`{curve}` isn't a path: {error}"))?;
        let value = walk::get(library.as_partial_reflect(), &path).map_err(|error| error.to_string())?;
        // A path walks through a curve to the list of keys it wraps, as the file writes it.
        let keys = value
            .try_downcast_ref::<Vec<(f32, f32)>>()
            .map(|keys| Keys::of(keys))
            .or_else(|| value.try_downcast_ref::<Vec<(f32, [f32; 3])>>().map(|keys| Keys::of_color(keys)))
            .or_else(|| value.try_downcast_ref::<Curve<f32>>().map(|curve| Keys::of(&curve.0)))
            .or_else(|| value.try_downcast_ref::<Curve<[f32; 3]>>().map(|curve| Keys::of_color(&curve.0)))
            .ok_or_else(|| format!("`{curve}` isn't a curve"))?;
        Ok((id, path, keys))
    }

    /// Writes `planned`, a curve's keys, at `curve`'s path as one edit, or says why it's refused.
    fn write_curve(
        &mut self,
        curve: &str,
        label: &str,
        planned: impl FnOnce(&Keys) -> Result<Keys, String>,
    ) -> bool {
        let troubles = self.troubles;
        let written = self.curve_at(curve).and_then(|(id, path, keys)| Ok((id, path, planned(&keys)?)));
        match written {
            Ok((id, path, keys)) => self.set_property(id, label, &path, &keys.literal()),
            Err(why) => self.refuse(why),
        }
        self.troubles == troubles
    }

    /// What [`Command::MoveCurveKey`] does.
    pub(super) fn move_curve_key(&mut self, curve: &str, key: usize, at: f32, value: &[f32]) {
        if self.write_curve(curve, "move a curve's key", |keys| keys.moved(key, at, value)) {
            self.effects.key = Some(key);
        }
    }

    /// What [`Command::AddCurveKey`] does: the new key is picked.
    pub(super) fn add_curve_key(&mut self, curve: &str, at: f32) {
        let mut added = None;
        if self.write_curve(curve, "add a curve's key", |keys| {
            let (keys, place) = keys.added(at)?;
            added = Some(place);
            Ok(keys)
        }) {
            self.effects.key = added;
        }
    }

    /// What [`Command::RemoveCurveKey`] does.
    pub(super) fn remove_curve_key(&mut self, curve: &str, key: usize) {
        if self.write_curve(curve, "remove a curve's key", |keys| keys.removed(key)) {
            self.effects.key = None;
        }
    }

    /// What [`Command::FireInFight`] does: the arena's fight in the game on `script`, unless a game plays a fight
    /// (the arena's or a scenario's), and the current library's text, as edited, pushed to it as a save's is (held
    /// until it listens). A text that doesn't read is refused, and so is a game playing a zone.
    pub(super) fn fire_in_fight(&mut self, script: &str) {
        let Some((id, _)) = self.current_library() else {
            return self.refuse("no effects library to fire in a fight");
        };
        // The game's live tuning would refuse a text that doesn't read, where only the device pane says so.
        if let Some(document) = self.documents.get::<EffectLibrary>(id)
            && document.value().is_none()
        {
            let why = document.failure().map_or("it doesn't read", |failure| failure.message()).to_owned();
            return self.refuse(format!("the library doesn't read, so it isn't sent: {why}"));
        }
        // A scenario's fight takes it as the arena's does: effects are presentation, so the push changes what its
        // cues and trails play and never reaches `Combat` or its recording, which plays on. A zone has no fight to
        // play it in, and the game a person started isn't replaced unasked.
        if let Some(target @ GameTarget::Zone(_)) = self.game_target() {
            return self.refuse(format!(
                "a game plays {target}, with no fight to fire it in: stop it, or play the arena's fight"
            ));
        }
        if self.game_target().is_none() {
            self.play_in_game(&GameTarget::Arena { script: script.to_owned() });
            if self.game_target().is_none() {
                return;
            }
        }
        self.push_to_game(&[id]);
    }

    pub(super) fn effects_panel(&mut self, ui: &mut Ui) {
        let Some((id, library)) = self.current_library() else {
            ui.label("Open an effects library (.effects.ron, or default_effects.ron) to play it on the look-dev stage.");
            return;
        };
        let mut asked = Vec::new();
        let view = self.effects.view.clone();
        ui.horizontal_wrapped(|ui| {
            for shot in LookShot::ALL {
                if ui.selectable_label(view.shot == shot, shot.name()).clicked() {
                    asked.push(Command::EffectsShot(shot));
                }
            }
            ui.separator();
            for place in Place::ALL {
                if ui.selectable_label(view.place == place, place.name()).clicked() {
                    asked.push(Command::EffectsPlace(place));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for tier in TierId::ALL {
                if ui.selectable_label(view.tier == tier, tier.name()).clicked() {
                    asked.push(Command::EffectsTier(tier));
                }
            }
        });
        ui.label(RichText::new(budget_line(view.tier)).weak());
        ui.horizontal_wrapped(|ui| {
            let play = if view.playing { "Stop" } else { "Play" };
            if ui.button(play).clicked() {
                asked.push(Command::PlayEffect(!view.playing));
            }
            let mut ticks = view.ticks;
            let slider = egui::Slider::new(&mut ticks, 0..=view.length.saturating_sub(1)).text("tick");
            if ui.add(slider).changed() {
                asked.push(Command::EffectTime(ticks));
            }
            let mut length = view.length;
            let response = ui.add(egui::DragValue::new(&mut length).range(1..=MAX_TICKS).prefix("loop "));
            if response.changed() {
                asked.push(Command::EffectLoop(length));
            }
            if ui
                .button("Fire in a fight")
                .on_hover_text("Plays the library in the arena's fight in the game")
                .clicked()
            {
                asked.push(Command::FireInFight("attempts".to_owned()));
            }
        });
        if view.playing {
            ui.ctx().request_repaint();
        }
        self.counters_ui(ui);
        ui.separator();
        let (at, effect) = view.effect_of(&library);
        ui.horizontal_wrapped(|ui| {
            for name in library.names() {
                if ui.selectable_label(effect.name == name, name).clicked() {
                    asked.push(Command::PickEffect(name.to_owned()));
                }
            }
        });
        ui.separator();
        let layers = Layer::all(effect);
        ui.horizontal_wrapped(|ui| {
            for layer in &layers {
                if ui.selectable_label(self.effects.layer == Some(*layer), layer.label(effect)).clicked() {
                    (self.effects.layer, self.effects.curve, self.effects.key) = (Some(*layer), 0, None);
                    if let Some(path) = self.documents.path(id) {
                        let picked = Picked { document: path.to_owned(), path: layer.path(at) };
                        asked.push(Command::SelectField(picked));
                    }
                }
            }
        });
        if let Some(layer) = self.effects.layer.filter(|layer| layers.contains(layer)) {
            self.layer_ui(ui, id, at, effect, layer, &mut asked);
        } else {
            ui.label(RichText::new("Pick a layer for its numbers and curves.").weak());
        }
        for command in asked {
            self.act(command);
        }
    }

    /// The effects the stage draws at the playhead: what's alive, what the tier's budget dropped, and what the
    /// renderer drew of them, with B5's count of the pixels the sprites and trails cover.
    fn counters_ui(&self, ui: &mut Ui) {
        let Some(drawn) = self.viewport.effect_counts() else {
            ui.label(RichText::new("The viewport shows the counts once it draws the effect.").weak());
            return;
        };
        let stats = drawn.simulation;
        ui.label(format!(
            "particles {} (dropped {}), meshes {} (dropped {}), decals {} (dropped {}), ribbons {}",
            stats.particles,
            stats.dropped_particles,
            stats.meshes,
            stats.dropped_meshes,
            stats.decals,
            stats.dropped_decals,
            stats.ribbons
        ));
        ui.label(format!(
            "drawn: {} sprites, {} meshes, {} decals, {} bends; effect pixels {}, the sprites' and trails' as the \
             bench counts them",
            drawn.sprites, drawn.meshes, drawn.decals, drawn.distortions, drawn.pixels
        ));
        // Schema 5's (M6 N12), as N10's count rows say them: the stateless path's instances and the particles their
        // slots cover, and events fired. N10's levels by distance aren't counted here: the stand sets its world no
        // eye, so it plays every effect whole and they'd read 0.
        ui.label(format!(
            "stateless: {} instances, {} particles' slots (left out {}); events {} (this frame {}, dropped {}); the \
             stand plays every effect whole, with no level by distance",
            drawn.stateless_instances,
            drawn.stateless_particles,
            drawn.stateless_particles_left_out,
            stats.events,
            stats.frame_events,
            stats.dropped_events
        ));
    }

    /// A stateless emitter's far opacity (M6 line 51): turned on with [`FAR_LINE`], its opacity its own until the far
    /// opacity moves, then its far opacity and line's ends dragged ([`far_numbers`]); turned off as one step, the far
    /// opacity set back to 1 first, as the library refuses a far opacity with no line.
    fn far_ui(
        &mut self,
        ui: &mut Ui,
        id: AssetId,
        path: &str,
        emitter: &EmitterDesc,
        asked: &mut Vec<Command>,
        whole: &mut Vec<(String, Box<dyn PartialReflect>)>,
    ) {
        let mut far = emitter.far_line.is_some();
        if ui.checkbox(&mut far, "Grows more opaque far off").changed() {
            if far {
                whole.push((format!("{path}.far_line"), Box::new(Some(FAR_LINE))));
            } else {
                asked.push(Command::Begin("turn off its far opacity".to_owned()));
                if emitter.far_alpha.to_bits() != 1.0_f32.to_bits() {
                    let path = format!("{path}.far_alpha");
                    asked.push(Command::SetProperty { path, value: "1.0".to_owned() });
                }
                asked.push(Command::SetOption { path: format!("{path}.far_line"), on: false });
                asked.push(Command::End);
            }
        }
        egui::Grid::new("effect far opacity").num_columns(2).show(ui, |ui| {
            for (name, field, was, bounds) in far_numbers(emitter) {
                self.number_row(ui, id, (name, &format!("{path}.{field}")), was, bounds, asked);
            }
        });
    }

    /// What an emitter draws as (M6 N11, N7's picker): a quad, a ribbon, a beam, a mesh particle or a bend (M6 N13),
    /// each picked whole and one step; a mesh's shape and turning picked and its spin dragged in place. A pick the
    /// library would refuse says why beside the picker before it's made, and is refused in the same words if it's made.
    fn render_ui(
        &mut self,
        ui: &mut Ui,
        id: AssetId,
        (path, effect, at): (&str, &Effect, usize),
        asked: &mut Vec<Command>,
        whole: &mut Vec<(String, Box<dyn PartialReflect>)>,
    ) {
        let Some(emitter) = effect.emitters.get(at) else { return };
        let now = render_name(&emitter.render);
        if self.effects.rendered != path {
            self.effects.rendered = path.to_owned();
            self.effects.refusals = RENDERS
                .into_iter()
                .filter(|name| *name != now)
                .filter_map(|name| Some((name, render_refused(effect, at, render_picked(name)?)?)))
                .collect();
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Drawn as");
            for name in RENDERS {
                if ui.selectable_label(now == name, name).clicked()
                    && now != name
                    && let Some(render) = render_picked(name)
                {
                    whole.push((format!("{path}.render"), Box::new(render)));
                }
            }
        });
        for (name, why) in &self.effects.refusals {
            ui.label(RichText::new(format!("{name} would be refused: {why}")).weak());
        }
        let Render::Mesh { shape, spin, align } = emitter.render else { return };
        let pick = |field: &str, variant: &str| Command::PickVariant {
            path: format!("{path}.render.{field}"),
            variant: variant.to_owned(),
        };
        ui.horizontal_wrapped(|ui| {
            ui.label("Its shape");
            for (each, name) in MESH_SHAPES {
                if ui.selectable_label(shape == each, name).clicked() && shape != each {
                    asked.push(pick("shape", name));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Turning");
            for (each, name) in MESH_ALIGNS {
                if ui.selectable_label(align == each, name).clicked() && align != each {
                    asked.push(pick("align", name));
                }
            }
        });
        egui::Grid::new("effect mesh particle").num_columns(2).show(ui, |ui| {
            let bounds = [Bounds::to(spin.1), Bounds::new(spin.0, f32::MAX)];
            for (((name, field), was), bounds) in SPIN_NUMBERS.into_iter().zip([spin.0, spin.1]).zip(bounds) {
                self.number_row(ui, id, (name, &format!("{path}.{field}")), was, bounds, asked);
            }
        });
    }

    /// A layer's numbers, its curves' names, and the curve picked in the widget.
    fn layer_ui(
        &mut self,
        ui: &mut Ui,
        id: AssetId,
        at: usize,
        effect: &Effect,
        layer: Layer,
        asked: &mut Vec<Command>,
    ) {
        let path = layer.path(at);
        egui::Grid::new("effect layer").num_columns(2).show(ui, |ui| {
            for (name, field, was, bounds) in layer.numbers(effect) {
                self.number_row(ui, id, (name, &format!("{path}.{field}")), was, bounds, asked);
            }
        });
        let curves = layer.curves(effect);
        if !curves.is_empty() {
            self.effects.curve = self.effects.curve.min(curves.len() - 1);
            ui.horizontal_wrapped(|ui| {
                for (index, (name, ..)) in curves.iter().enumerate() {
                    if ui.selectable_label(self.effects.curve == index, *name).clicked() {
                        (self.effects.curve, self.effects.key) = (index, None);
                    }
                }
            });
            let (name, field, keys, bounds) = &curves[self.effects.curve];
            self.curve_ui(ui, id, (&format!("{path}.{field}"), name), keys, *bounds, asked);
        }
        if let Layer::Emitter(emitter) = layer {
            let mut whole = Vec::new();
            self.emitter_ui(ui, id, (&path, effect, emitter), asked, &mut whole);
            // A list added to or reordered, and an option turned on with a value, written as every value is.
            for (path, value) in whole {
                let spelled =
                    self.documents.any(id).map(|document| write::canonical(&*value, document.registry()));
                match spelled {
                    Some(Ok(value)) => asked.push(Command::SetProperty { path, value }),
                    Some(Err(why)) => self.refuse(why.to_string()),
                    None => {}
                }
            }
        }
    }

    /// The emitter at `path` in the document `id` once what's being typed has gone in, which a click's own command
    /// comes before; `None`, saying why, if it can't.
    fn emitter_to_edit(&mut self, id: AssetId, path: &str) -> Option<EmitterDesc> {
        if !self.take_typed() {
            self.refuse("fix or drop the typed value before adding to the emitter");
            return None;
        }
        let root = self.documents.any(id)?.value_reflect()?;
        walk::get(root, &path.parse().ok()?).ok()?.try_downcast_ref::<EmitterDesc>().cloned()
    }

    /// A number dragged in a grid's row, named `name`, at `path`: held to what the library allows, so the drag
    /// never leaves it unreadable; each drag one step of undo.
    fn number_row(
        &mut self,
        ui: &mut Ui,
        id: AssetId,
        (name, path): (&str, &str),
        was: f32,
        bounds: Bounds,
        asked: &mut Vec<Command>,
    ) {
        ui.label(name);
        let mut value = was;
        let drag = egui::DragValue::new(&mut value).speed(0.01).max_decimals(3).range(bounds.range());
        let response = ui.add(drag.clamp_existing_to_range(false));
        self.number_gesture(&response, &format!("edit a layer's {}", name.to_lowercase()), id);
        let value = bounds.clamp(value);
        if response.changed() && value.to_bits() != was.to_bits() {
            asked.push(Command::SetProperty { path: path.to_owned(), value: format!("{value:?}") });
        }
        ui.end_row();
    }

    /// An emitter's schema-5 terms (M6 N12): its path and wrap box, where it's born, its light, step, far opacity (M6
    /// line 51) and painted sheet, its forces, its ground and its events. What's written whole (a list, an option
    /// with a value) goes to `whole` by its path, to be spelled through reflection.
    fn emitter_ui(
        &mut self,
        ui: &mut Ui,
        id: AssetId,
        (path, effect, at): (&str, &Effect, usize),
        asked: &mut Vec<Command>,
        whole: &mut Vec<(String, Box<dyn PartialReflect>)>,
    ) {
        let Some(emitter) = effect.emitters.get(at) else { return };
        let terms = emitter_terms(emitter);
        if !terms.is_empty() {
            ui.label(RichText::new(terms.join(", ")).weak());
        }
        let pick = |path: String, variant: &str| Command::PickVariant { path, variant: variant.to_owned() };

        ui.separator();
        ui.label(RichText::new("Path").strong());
        ui.horizontal_wrapped(|ui| {
            for (sim, name) in [(Sim::Cpu, "Cpu"), (Sim::Stateless, "Stateless")] {
                if ui.selectable_label(emitter.sim == sim, name).clicked() && emitter.sim != sim {
                    asked.push(pick(format!("{path}.sim"), name));
                }
            }
            if emitter.sim == Sim::Stateless {
                let mut wraps = emitter.wrap.is_some();
                if ui.checkbox(&mut wraps, "Wraps about its centre").changed() {
                    if wraps {
                        whole.push((format!("{path}.wrap"), Box::new(Some(WRAP))));
                    } else {
                        asked.push(Command::SetOption { path: format!("{path}.wrap"), on: false });
                    }
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Born at");
            let now = source_name(&emitter.source);
            for name in SOURCES {
                if ui.selectable_label(now == name, name).clicked() && now != name {
                    asked.push(pick(format!("{path}.source"), name));
                }
            }
        });
        egui::Grid::new("effect emitter path").num_columns(2).show(ui, |ui| {
            for (name, field, was, bounds) in source_numbers(&emitter.source) {
                self.number_row(ui, id, (name, &format!("{path}.{field}")), was, bounds, asked);
            }
            for (part, (name, field)) in emitter.wrap.iter().flatten().zip(WRAP_NUMBERS) {
                self.number_row(ui, id, (name, &format!("{path}.{field}")), *part, Bounds::ABOVE_ZERO, asked);
            }
        });

        ui.separator();
        ui.label(RichText::new("Look").strong());
        ui.horizontal_wrapped(|ui| {
            for (light, name) in LIGHTS.into_iter().filter(|&(light, _)| takes_light(&emitter.render, light))
            {
                if ui.selectable_label(emitter.light == light, name).clicked() && emitter.light != light {
                    asked.push(pick(format!("{path}.light"), name));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Drawn on");
            for (step, name) in STEPS {
                if ui.selectable_label(emitter.step == step, name).clicked() && emitter.step != step {
                    match step {
                        None => asked.push(Command::SetOption { path: format!("{path}.step"), on: false }),
                        Some(step) => whole.push((format!("{path}.step"), Box::new(Some(step)))),
                    }
                }
            }
        });
        if emitter.sim == Sim::Stateless {
            self.far_ui(ui, id, path, emitter, asked, whole);
        }
        self.sheet_ui(ui, path, emitter.sheet, asked, whole);
        self.render_ui(ui, id, (path, effect, at), asked, whole);
        // The light it casts on the world round it (M6 N13): its curve over its particles' life is with the others.
        let mut casts = emitter.point_light.is_some();
        if ui.checkbox(&mut casts, "Casts a light").changed() {
            if casts {
                whole.push((format!("{path}.point_light"), Box::new(Some(light_added()))));
            } else {
                asked.push(Command::SetOption { path: format!("{path}.point_light"), on: false });
            }
        }
        if let Some(light) = &emitter.point_light {
            egui::Grid::new("effect light").num_columns(2).show(ui, |ui| {
                for ((name, field, bounds), was) in LIGHT_NUMBERS.into_iter().zip(light_values(light)) {
                    self.number_row(ui, id, (name, &format!("{path}.{field}")), was, bounds, asked);
                }
            });
        }
        // Whether its particles bend the picture behind them rather than draw (M6 N13), and which way: the render
        // written whole, as a list is. A strip's particles draw its points, so it offers none.
        if !emitter.render.is_strip() {
            let bend = match &emitter.render {
                Render::Bend(distortion) => Some(distortion),
                _ => None,
            };
            let mut bends = bend.is_some();
            if ui.checkbox(&mut bends, "Bends the picture").changed() {
                let render = if bends { Render::Bend(bend_added()) } else { Render::Sprite };
                whole.push((format!("{path}.render"), Box::new(render)));
            }
            if let Some(distortion) = bend {
                ui.horizontal(|ui| {
                    for (way, name) in BENDS {
                        let picked = distortion.bend == way;
                        if ui.selectable_label(picked, format!("Bend {name}")).clicked() && !picked {
                            let render = Render::Bend(Distortion { bend: way, ..distortion.clone() });
                            whole.push((format!("{path}.render"), Box::new(render)));
                        }
                    }
                });
            }
        }

        ui.separator();
        ui.label(RichText::new(format!("Forces ({} of {MAX_FORCES})", emitter.forces.len())).strong());
        for (place, force) in emitter.forces.iter().enumerate() {
            let at = format!("{path}.forces[{place}]");
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Force {} {}", place + 1, ForceKind::of(force).name()));
                let moved = |to: usize| forces_moved(&emitter.forces, place, to);
                if let Some(moved) = place.checked_sub(1).and_then(moved)
                    && ui.small_button(format!("Earlier {}", place + 1)).clicked()
                {
                    whole.push((format!("{path}.forces"), Box::new(moved)));
                }
                if let Some(moved) = moved(place + 1)
                    && ui.small_button(format!("Later {}", place + 1)).clicked()
                {
                    whole.push((format!("{path}.forces"), Box::new(moved)));
                }
                if ui.small_button(format!("Remove force {}", place + 1)).clicked() {
                    asked.push(Command::RemoveEntry(at.clone()));
                }
                if let Force::Noise { octaves, .. } = force {
                    for count in 1..=sapphire_vfx::MAX_NOISE_OCTAVES {
                        let name = format!("{count} octave{}", if count == 1 { "" } else { "s" });
                        if ui.selectable_label(*octaves == count, name).clicked() && *octaves != count {
                            let path = format!("{at}.octaves");
                            asked.push(Command::SetProperty { path, value: count.to_string() });
                        }
                    }
                }
            });
            egui::Grid::new(("effect force", place)).num_columns(2).show(ui, |ui| {
                for (name, field, was, bounds) in force_numbers(force) {
                    self.number_row(ui, id, (name, &format!("{at}{field}")), was, bounds, asked);
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Add a force");
            for kind in ForceKind::ALL {
                if ui.button(format!("+ {}", kind.name())).clicked() {
                    whole.push((format!("{path}.forces"), Box::new(forces_added(&emitter.forces, kind))));
                }
            }
        });

        ui.separator();
        let mut grounded = emitter.collide.is_some();
        if ui.checkbox(&mut grounded, "Meets the ground").changed() {
            asked.push(Command::SetOption { path: format!("{path}.collide"), on: grounded });
        }
        if let Some(ground) = emitter.collide {
            egui::Grid::new("effect ground").num_columns(2).show(ui, |ui| {
                for ((name, field), was) in GROUND_NUMBERS.into_iter().zip([ground.bounce, ground.friction]) {
                    self.number_row(ui, id, (name, &format!("{path}.{field}")), was, Bounds::SHARE, asked);
                }
            });
            let mut dies = ground.dies;
            if ui.checkbox(&mut dies, "Ends where it lands").changed() {
                asked.push(Command::SetProperty {
                    path: format!("{path}.collide?.dies"),
                    value: dies.to_string(),
                });
            }
        }

        ui.separator();
        ui.label(RichText::new(format!("Events ({} of {MAX_EVENTS})", emitter.events.len())).strong());
        let others: Vec<&str> = effect
            .emitters
            .iter()
            .map(|other| other.name.as_str())
            .filter(|name| *name != emitter.name)
            .collect();
        for (place, event) in emitter.events.iter().enumerate() {
            let at = format!("{path}.events[{place}]");
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Event {} fires", place + 1));
                egui::ComboBox::from_id_salt(("effect event", place)).selected_text(&event.emitter).show_ui(
                    ui,
                    |ui| {
                        for name in &others {
                            if ui.selectable_label(event.emitter == *name, *name).clicked()
                                && event.emitter != *name
                            {
                                whole.push((format!("{at}.emitter"), Box::new((*name).to_owned())));
                            }
                        }
                    },
                );
                ui.label("on");
                for (trigger, name) in TRIGGERS {
                    if ui.selectable_label(event.on == trigger, name).clicked() && event.on != trigger {
                        asked.push(pick(format!("{at}.on"), name));
                    }
                }
                if ui.small_button(format!("Remove event {}", place + 1)).clicked() {
                    asked.push(Command::RemoveEntry(at.clone()));
                }
            });
            egui::Grid::new(("effect event inherit", place)).num_columns(2).show(ui, |ui| {
                let inherit = (event_label(place), &format!("{at}.inherit"));
                self.number_row(ui, id, (&inherit.0, inherit.1), event.inherit, Bounds::SHARE, asked);
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Add an event, on death, firing");
            for name in &others {
                // An event's emitter can be typed in Properties, and the list written here is whole.
                if ui.button(format!("+ {name}")).clicked()
                    && let Some(now) = self.emitter_to_edit(id, path)
                {
                    let added = events_added(&now.events, EventTrigger::Death, name);
                    whole.push((format!("{path}.events"), Box::new(added)));
                }
            }
        });
    }

    /// An emitter's painted sheet (M6 N4a): its shape, or a sheet of the project's by its source's ID, from the
    /// sheets with a sidecar under the set's roots. Importing a new one is the cook's (`content --watch`). The
    /// project's sheets are listed only while the menu is open; the picked one's name is one lookup by its ID.
    fn sheet_ui(
        &self,
        ui: &mut Ui,
        path: &str,
        sheet: Option<AssetId>,
        asked: &mut Vec<Command>,
        whole: &mut Vec<(String, Box<dyn PartialReflect>)>,
    ) {
        let sidecars = self.documents.sidecars();
        let shown = match sheet {
            None => "its shape".to_owned(),
            Some(id) => sidecars
                .source_of(id)
                .and_then(|source| sheet_name(&source).map(str::to_owned))
                .unwrap_or_else(|| format!("{id}, not one sheet the project holds")),
        };
        ui.horizontal_wrapped(|ui| {
            ui.label("Painted sheet");
            egui::ComboBox::from_id_salt("effect sheet").selected_text(shown).show_ui(ui, |ui| {
                if ui.selectable_label(sheet.is_none(), "its shape").clicked() && sheet.is_some() {
                    asked.push(Command::SetOption { path: format!("{path}.sheet"), on: false });
                }
                let mut sheets: Vec<(String, AssetId)> = sidecars
                    .assets()
                    .filter_map(|(source, id)| sheet_name(&source).map(|name| (name.to_owned(), id)))
                    .collect();
                sheets.sort();
                for (name, id) in sheets {
                    if ui.selectable_label(sheet == Some(id), name).clicked() && sheet != Some(id) {
                        whole.push((format!("{path}.sheet"), Box::new(Some(id))));
                    }
                }
            });
        });
    }

    /// The curve widget: `keys` over a life from 0 to 1, a key dragged in time (and in value, for one number),
    /// a double click adding one, the picked key's numbers and its removal. A key's value is held to `bounds`, the
    /// library's for the curve, however far the pointer goes.
    fn curve_ui(
        &mut self,
        ui: &mut Ui,
        id: AssetId,
        (curve, name): (&str, &str),
        keys: &Keys,
        bounds: KeyBounds,
        asked: &mut Vec<Command>,
    ) {
        let width = ui.available_width().max(160.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, 140.0), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, Color32::from_gray(20));
        let held = self.effects.drag.as_ref().filter(|drag| drag.curve == curve).map(|drag| drag.span);
        let span = held.unwrap_or_else(|| value_span(keys));
        // The pane's floating scroll bar is sensed over its whole width at the right edge, over the content, so the
        // plot stops short of it: a key at the end of life stays where a press reaches it.
        let inset = vec2(8.0 + ui.spacing().scroll.bar_width, 10.0);
        let plot = egui::Rect::from_min_max(rect.min + vec2(8.0, 10.0), rect.max - inset);
        let x_of = |t: f32| plot.left() + plot.width() * t;
        let t_at = |x: f32| (x - plot.left()) / plot.width();
        let y_of = |value: f32| plot.bottom() - plot.height() * (value - span.0) / (span.1 - span.0);
        let value_at = |y: f32| span.0 + (plot.bottom() - y) / plot.height() * (span.1 - span.0);
        let one = [Color32::from_rgb(255, 196, 92)];
        let colors: &[Color32] = if keys.color { &CHANNELS } else { &one };
        for (channel, &color) in colors.iter().enumerate().take(keys.width()) {
            let points: Vec<Pos2> = (0..=64)
                .map(|sample| {
                    let t = sample as f32 / 64.0;
                    pos2(x_of(t), y_of(keys.at(t, channel)))
                })
                .collect();
            painter.add(egui::Shape::line(points, Stroke::new(1.5, color)));
        }
        // A key stands on its value, or for a colour on its brightest part.
        let key_y = |value: &[f32]| y_of(value.iter().copied().fold(f32::NEG_INFINITY, f32::max));
        for (index, (t, value)) in keys.keys.iter().enumerate() {
            let at = pos2(x_of(*t), key_y(value));
            let picked = self.effects.key == Some(index);
            let color = if picked { Color32::YELLOW } else { Color32::LIGHT_GRAY };
            painter.add(egui::Shape::convex_polygon(
                vec![at + vec2(0.0, -5.0), at + vec2(5.0, 0.0), at + vec2(0.0, 5.0), at + vec2(-5.0, 0.0)],
                color,
                Stroke::NONE,
            ));
        }
        painter.text(
            rect.left_top() + vec2(4.0, 2.0),
            egui::Align2::LEFT_TOP,
            name,
            egui::FontId::proportional(11.0),
            Color32::GRAY,
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("Curve {name}")));
        let near_key = |at: Pos2| {
            keys.keys
                .iter()
                .enumerate()
                .map(|(index, (t, value))| (index, pos2(x_of(*t), key_y(value)).distance(at)))
                .filter(|(_, off)| *off <= 7.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(index, _)| index)
        };
        let pointer = response.interact_pointer_pos();
        let mut began = false;
        if response.drag_started()
            && let Some(index) = ui.input(|input| input.pointer.press_origin()).and_then(near_key)
        {
            self.effects.key = Some(index);
            self.effects.drag = Some(Drag { curve: curve.to_owned(), key: index, span });
            asked.push(Command::Begin(MOVE_CURVE_KEY.to_owned()));
            began = true;
        }
        if let (Some(drag), Some(at)) =
            (self.effects.drag.as_ref().filter(|drag| drag.curve == curve), pointer)
            && let Some((time, value)) = keys.keys.get(drag.key)
        {
            let t = keys.dragged_time(drag.key, t_at(at.x));
            // The pointer goes on past the widget, and the plot spans past what the curve allows.
            let held = bounds.of(drag.key, keys.keys.len());
            let moved = if keys.color {
                value.clone()
            } else {
                vec![held.clamp((value_at(at.y) * 1000.0).round() / 1000.0)]
            };
            if t.to_bits() != time.to_bits() || moved != *value {
                // An undo or a save ended the drag's gesture under it: the rest of it is a step of its own (Z3b).
                if !began && !self.documents.any(id).is_some_and(|file| file.in_gesture()) {
                    asked.push(Command::Begin(MOVE_CURVE_KEY.to_owned()));
                }
                asked.push(Command::MoveCurveKey {
                    curve: curve.to_owned(),
                    key: drag.key,
                    at: t,
                    value: moved,
                });
            }
        }
        if response.drag_stopped() && self.effects.drag.take().is_some() {
            asked.push(Command::End);
        }
        if response.double_clicked()
            && let Some(at) = pointer
            && near_key(at).is_none()
        {
            let t = ((t_at(at.x) * 1000.0).round() / 1000.0).clamp(0.0, 1.0);
            asked.push(Command::AddCurveKey { curve: curve.to_owned(), at: t });
        } else if response.clicked()
            && let Some(at) = pointer
        {
            self.effects.key = near_key(at);
        }
        let Some(index) = self.effects.key.filter(|index| *index < keys.keys.len()) else {
            ui.label(RichText::new("Drag a key, click one to pick it, or double-click to add one.").weak());
            return;
        };
        let (t, value) = &keys.keys[index];
        let held = bounds.of(index, keys.keys.len());
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Key {} at {t:.3}", index + 1));
            for (part, was) in value.iter().enumerate() {
                let mut number = *was;
                let drag = egui::DragValue::new(&mut number).speed(0.01).max_decimals(3).range(held.range());
                let response = ui.add(drag.clamp_existing_to_range(false));
                self.number_gesture(&response, "edit a curve's key", id);
                let number = held.clamp(number);
                if response.changed() && number.to_bits() != was.to_bits() {
                    let mut moved = value.clone();
                    moved[part] = number;
                    asked.push(Command::MoveCurveKey {
                        curve: curve.to_owned(),
                        key: index,
                        at: *t,
                        value: moved,
                    });
                }
            }
            // Halfway to the key after it, or from the one before it for the last.
            let next = keys.keys.get(index + 1).map(|(t, _)| *t);
            let before = index.checked_sub(1).and_then(|before| keys.keys.get(before)).map(|(t, _)| *t);
            let halfway = next.map_or_else(|| (before.unwrap_or(0.0) + t) * 0.5, |next| (t + next) * 0.5);
            if ui.button("Add key").clicked() {
                let at = (halfway * 1000.0).round() / 1000.0;
                asked.push(Command::AddCurveKey { curve: curve.to_owned(), at });
            }
            if ui.button("Remove key").clicked() {
                asked.push(Command::RemoveCurveKey { curve: curve.to_owned(), key: index });
            }
        });
    }
}

/// What event `place`'s share of its particle's velocity is called in its row.
fn event_label(place: usize) -> String {
    format!("Event {} inherits", place + 1)
}

/// A colour curve's channels' colours: red, green, blue.
const CHANNELS: [Color32; 3] =
    [Color32::from_rgb(255, 110, 100), Color32::from_rgb(120, 220, 120), Color32::from_rgb(110, 160, 255)];

/// The values a curve's widget spans: from 0, or below it if a key is, to a little over its greatest.
fn value_span(keys: &Keys) -> (f32, f32) {
    let values = keys.keys.iter().flat_map(|(_, value)| value.iter().copied());
    let (least, most) =
        values.fold((0.0_f32, f32::NEG_INFINITY), |(least, most), value| (least.min(value), most.max(value)));
    let most = if most.is_finite() { most } else { 1.0 };
    let top = least + ((most - least) * 1.15).max(0.1);
    (least, top)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Options;

    #[test]
    fn seek_between_draws_and_refused_curve_changes_keep_the_requested_position() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/sapphire_vfx/default_effects.ron");
        let mut editor = Editor::new(Options { file: Some(path), ..Options::default() });
        editor.run(Command::EffectLoop(180)).expect("loop");
        editor.run(Command::PlayEffect(true)).expect("play");
        editor.effects_shown().expect("the first draw");
        editor.now += 0.25;
        editor.run(Command::EffectTime(70)).expect("seek");
        editor.run(Command::PlayEffect(true)).expect("resume");
        editor.effects_shown().expect("the next draw");
        assert_eq!(editor.effects_view().ticks, 70);

        let curve = "effects[0].emitters[0].size";
        let moved = |key, at| Command::MoveCurveKey { curve: curve.to_owned(), key, at, value: vec![0.18] };
        editor.run(moved(1, 0.35)).expect("move");
        let text = editor.current().expect("library").text().to_owned();
        assert_eq!(editor.effects.key, Some(1));
        for invalid in [moved(0, 0.8), Command::RemoveCurveKey { curve: curve.to_owned(), key: 30 }] {
            assert!(editor.run(invalid).is_err());
            assert_eq!(editor.effects.key, Some(1));
            assert_eq!(editor.current().expect("library").text(), text);
        }
    }
}
