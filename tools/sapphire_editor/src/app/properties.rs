//! The inspector any document gets: every property, from the document's reflection alone, so a new kind of
//! document needs nothing here.
//!
//! It's a tree of what the walker finds, kept until the text changes, since walking a large document isn't
//! for every frame. A leaf is edited as RON spelled as it's typed; what a file leaves out shows its default
//! and is written the first time it's changed. An enum picks its variant, an `Option` turns on and off, a list
//! grows by a new entry made from its type and an entry can go. What the document's parser refuses stays
//! refused, and says so. All of it is one document's history, so undo needs nothing from here.
//!
//! Some values get a widget of their own, picked by their type rather than by the document (M6 T15b, `materials`):
//! a ramp's row and its stops, and a colour marked [`LinearRgb`], with a picker beside its numbers.

use std::collections::{HashMap, HashSet};

use bevy_reflect::{PartialReflect, TypeInfo};
use egui::{Color32, RichText, Ui};
use sapphire_assets::AssetId;
use sapphire_assets::ramp::Ramp;
use sapphire_document::{
    AnyDocument, DocumentSet, Outcome, Property, PropertyKind, PropertyPath, Refused, Step, ZoneEditError,
    edit_with_colliders, walk, write, zone,
};
use sapphire_reflect::LinearRgb;
use sapphire_zone::{IdList, ZoneDocument, ZoneLayer};

use super::{Editor, Notice, Typed, TypedAt};
use crate::commands::Command;

/// What the cook refused is in this colour.
const REFUSED: Color32 = Color32::from_rgb(255, 120, 110);

/// The field a problem's row went to is in this colour (M6 T6).
const SELECTED: Color32 = Color32::from_rgb(255, 210, 120);

/// A place in the tree. One can be several things at once: an `Option` of an enum with fields, say.
#[derive(Debug)]
struct Node {
    step: Step,
    label: String,
    /// The path of what's here, past any `Some`.
    path: PropertyPath,
    /// An `Option`'s path, and whether it's on.
    option: Option<(PropertyPath, bool)>,
    /// An enum's variant, and the others it could be.
    variant: Option<(String, Vec<String>)>,
    /// It's a list, so it can grow, and its entries can go.
    list: bool,
    /// A value: as the file writes it, or its default, if it doesn't.
    leaf: Option<Leaf>,
    /// It's a ramp, which draws its row and its stops' handles (M6 T15b).
    ramp: bool,
    /// It's a colour of three numbers in linear light ([`LinearRgb`]), which gets a picker (M6 T15b).
    rgb: bool,
    /// It's a ramp, or it holds a ramp or a colour, so it starts open: what's shown by its own widget shows
    /// without a click.
    starts_open: bool,
    children: Vec<Node>,
}

#[derive(Debug)]
struct Leaf {
    literal: String,
    written: bool,
    number: Option<NumberKind>,
}

/// The tree of one document's text.
#[derive(Debug, Default)]
pub(super) struct PropertiesPanel {
    /// The document and the revision of its text the tree was made from (M6 T12): a revision says the text is the
    /// same without comparing it, so a pass at rest makes nothing.
    of: Option<(AssetId, u64)>,
    nodes: Vec<Node>,
    /// Cook paths by document, in the same keyed form as the tree.
    refused: HashMap<AssetId, HashSet<PropertyPath>>,
    /// The document's issues, and the document and revision they were checked at: checked again when it has
    /// another, but not while a drag holds it, whose every frame is one (M6 T12); the issues of where it was let
    /// go show when it is.
    issues: (Option<(AssetId, u64)>, Vec<String>),
    /// A drag's frames since the tree was made, which moved only what's at their path: the document, the revision
    /// before the first and after the last (M6 T12). The tree is made again there alone.
    moved: Option<(AssetId, u64, u64, PropertyPath, Option<PropertyPath>)>,
    /// The tree's nodes ever made, a count a pass's share is the difference of.
    pub made: u64,
    /// A field was just selected (M6 T6): the rows above it open as they're drawn, and its own scrolls into view,
    /// once.
    pub reveal: bool,
}

/// What a click asked for, done once the tree isn't being read.
pub(super) enum Asked {
    Toggle(PropertyPath, bool),
    Pick(PropertyPath, String),
    Add(PropertyPath),
    Remove(PropertyPath),
}

impl Asked {
    /// What its step is called in the history.
    const fn label(&self) -> &'static str {
        match self {
            Self::Toggle(_, true) => "turn on",
            Self::Toggle(_, false) => "turn off",
            Self::Pick(..) => "pick a variant",
            Self::Add(_) => "add an entry",
            Self::Remove(_) => "remove an entry",
        }
    }

    /// Does it to `document`.
    fn on(&self, document: &mut dyn AnyDocument) -> Result<Outcome, Refused> {
        let label = self.label();
        match self {
            Self::Toggle(path, on) => document.pick_variant(label, path, if *on { "Some" } else { "None" }),
            Self::Pick(path, name) => document.pick_variant(label, path, name),
            Self::Add(path) => document.insert_blank(label, path),
            Self::Remove(path) => document.remove_entry(label, path),
        }
    }
}

impl PropertiesPanel {
    /// Mark every refused property while retaining the primary source for the summary.
    pub(super) fn mark_refusals(
        &mut self,
        documents: &DocumentSet,
        refusal: Option<&crate::cook::CookRefusal>,
    ) -> Option<AssetId> {
        self.refused.clear();
        let refusal = refusal?;
        let open: HashMap<_, _> =
            documents.ids().filter_map(|id| Some((documents.path(id)?.canonicalize().ok()?, id))).collect();
        let mut primary = None;
        for (index, issue) in refusal.all().enumerate() {
            let Some(source) = issue.source.and_then(|path| path.canonicalize().ok()) else { continue };
            let Some(&id) = open.get(&source) else { continue };
            if index == 0 {
                primary = Some(id);
            }
            let Some(path) = issue.field.and_then(|field| field.parse::<PropertyPath>().ok()) else {
                continue;
            };
            let named = documents
                .any(id)
                .and_then(AnyDocument::value_reflect)
                .and_then(|value| walk::named(value, &path).ok());
            self.refused.entry(id).or_default().insert(named.unwrap_or(path));
        }
        primary
    }

    /// A drag's frame of `zone` moved only what's at `path`, from revision `from` to `to`: the tree is made again
    /// there alone at the next pass, if it was made at `from` or at the first of the frames since. `plain` is `path`
    /// with its entry by its place, if that's known.
    pub(super) fn moved(
        &mut self,
        zone: AssetId,
        (from, to): (u64, u64),
        path: &PropertyPath,
        plain: Option<PropertyPath>,
    ) {
        self.moved = match self.moved.take() {
            Some((was, first, last, held, _)) if was == zone && last == from && held == *path => {
                Some((zone, first, to, held, plain))
            }
            _ => Some((zone, from, to, path.clone(), plain)),
        };
    }
}

impl Editor {
    pub(super) fn properties_panel(&mut self, ui: &mut Ui) {
        let Some(id) = self.current else {
            ui.label("Open a document.");
            return;
        };
        if self.selection.len() > 1 {
            self.selection_section(ui);
            ui.separator();
        }
        let Some(document) = self.documents.any(id) else { return };
        if let Some(why) = document.failure_message() {
            let at = self
                .field
                .as_ref()
                .filter(|field| field.document == id)
                .map(|field| format!(" The problem is at {}.", field.path))
                .unwrap_or_default();
            ui.colored_label(Color32::from_rgb(255, 120, 110), format!("This can't be edited: {why}{at}"));
            return;
        }
        let revision = document.revision();
        if self.properties.of != Some((id, revision)) {
            let of = self.properties.of;
            let moved = self
                .properties
                .moved
                .take()
                .filter(|(zone, from, to, ..)| *zone == id && of == Some((id, *from)) && *to == revision);
            let renewed = moved.and_then(|(.., path, plain)| {
                renew(&mut self.properties.nodes, document, &path, plain.as_ref())
            });
            match renewed {
                Some(made) => self.properties.made += made,
                None => {
                    self.properties.nodes = tree_of(document);
                    self.properties.made += count(&self.properties.nodes);
                }
            }
            self.properties.of = Some((id, revision));
        }
        if self.properties.issues.0 != Some((id, revision)) && !self.zone.dragging(id) {
            self.properties.issues = (Some((id, revision)), document.issues());
        }
        for issue in self.properties.issues.1.iter().take(8) {
            ui.colored_label(Color32::from_rgb(255, 130, 115), issue);
        }
        if let Some((field, refusal)) = self.refused_field(id) {
            let at = if field.is_empty() { String::new() } else { format!(" at {field}") };
            ui.colored_label(
                REFUSED,
                format!("The cook refused this{at}: {}", refusal.message.replace('\n', ": ")),
            );
        }
        let nodes = std::mem::take(&mut self.properties.nodes);
        let mut asked = Vec::new();
        egui::ScrollArea::vertical().id_salt("properties").auto_shrink([false, false]).show(ui, |ui| {
            for node in &nodes {
                self.property_node(ui, id, node, false, &mut asked);
            }
        });
        self.properties.nodes = nodes;
        for asked in asked {
            let command = match asked {
                Asked::Toggle(path, on) => Command::SetOption { path: path.to_string(), on },
                Asked::Pick(path, variant) => Command::PickVariant { path: path.to_string(), variant },
                Asked::Add(path) => Command::AddEntry(path.to_string()),
                Asked::Remove(path) => Command::RemoveEntry(path.to_string()),
            };
            self.act(command);
        }
    }

    fn property_node(
        &mut self,
        ui: &mut Ui,
        id: AssetId,
        node: &Node,
        in_list: bool,
        asked: &mut Vec<Asked>,
    ) {
        if node.children.is_empty() {
            ui.horizontal(|ui| self.node_header(ui, id, node, in_list, asked));
            return;
        }
        let key = ui.make_persistent_id(("property", id, node.path.to_string()));
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), key, node.starts_open);
        let above_field = self.field.as_ref().is_some_and(|field| {
            field.document == id
                && field.path.steps().len() > node.path.steps().len()
                && field.path.steps().starts_with(node.path.steps())
        });
        if self.properties.reveal && above_field {
            state.set_open(true);
        }
        state.show_header(ui, |ui| self.node_header(ui, id, node, in_list, asked)).body(|ui| {
            if node.ramp {
                self.ramp_widget(ui, id, &node.path);
            }
            for child in &node.children {
                self.property_node(ui, id, child, node.list, asked);
            }
        });
    }

    fn node_header(&mut self, ui: &mut Ui, id: AssetId, node: &Node, in_list: bool, asked: &mut Vec<Asked>) {
        let written = node.leaf.as_ref().is_none_or(|leaf| leaf.written);
        let refused = self.properties.refused.get(&id).is_some_and(|fields| {
            fields.contains(&node.path) || node.option.as_ref().is_some_and(|(path, _)| fields.contains(path))
        });
        let selected = self.field.as_ref().is_some_and(|field| {
            field.document == id
                && (field.path == node.path
                    || node.option.as_ref().is_some_and(|(path, _)| *path == field.path))
        });
        let label = if refused {
            RichText::new(format!("{} (refused)", node.label)).color(REFUSED)
        } else if selected {
            RichText::new(&node.label).color(SELECTED).strong()
        } else if written {
            RichText::new(&node.label)
        } else {
            RichText::new(&node.label).color(Color32::from_gray(130))
        };
        let shown = ui.label(label).on_hover_text(node.path.to_string());
        if selected && std::mem::take(&mut self.properties.reveal) {
            shown.scroll_to_me(Some(egui::Align::Center));
        }
        if let Some((path, on)) = &node.option {
            if !*on
                && matches!(path.steps(), [Step::Field(list), _, Step::Field(field)] if list == "water" && field == "material")
            {
                if let Some(command) = self.water_material_picker(ui, &path.to_string()) {
                    self.act(command);
                }
            } else {
                let mut now = *on;
                if ui.checkbox(&mut now, "").on_hover_text("Whether it's there").changed() {
                    asked.push(Asked::Toggle(path.clone(), now));
                }
            }
        }
        if let Some((variant, others)) = &node.variant {
            egui::ComboBox::from_id_salt(("variant", id, node.path.to_string()))
                .selected_text(variant)
                .show_ui(ui, |ui| {
                    for other in others {
                        if ui.selectable_label(other == variant, other).clicked() && other != variant {
                            asked.push(Asked::Pick(node.path.clone(), other.clone()));
                        }
                    }
                });
        }
        if let Some(leaf) = &node.leaf {
            self.leaf_widget(ui, id, node, leaf);
            if self.said_by_control_map(id, &node.path) {
                ui.label(RichText::new("from the control map").weak()).on_hover_text(
                    "The material names a control map, which says this value: bound, the map's texels; folded at the \
                     cook, the map's value is written here. An edit draws nothing while the map is named (M6 K4).",
                );
            }
        }
        if node.rgb
            && let Some(values) = self.rgb_of(id, &node.path)
        {
            self.rgb_widget(ui, id, &node.path, values);
        }
        if node.list && ui.small_button("+").on_hover_text("Add an entry").clicked() {
            asked.push(Asked::Add(node.path.clone()));
        }
        if in_list && ui.small_button("x").on_hover_text("Remove this entry").clicked() {
            let path = node.option.as_ref().map_or(&node.path, |(path, _)| path);
            asked.push(Asked::Remove(path.clone()));
        }
    }

    fn leaf_widget(&mut self, ui: &mut Ui, id: AssetId, node: &Node, leaf: &Leaf) {
        let label = format!("edit {}", node.label);
        if leaf.literal == "true" || leaf.literal == "false" {
            let mut on = leaf.literal == "true";
            if ui.checkbox(&mut on, "").changed() {
                self.act(Command::SetProperty { path: node.path.to_string(), value: on.to_string() });
            }
            return;
        }
        if let Some(kind) = leaf.number
            && let Some((response, literal)) = number_widget(ui, &leaf.literal, kind)
        {
            self.number_gesture(&response, &label, id);
            if let Some(literal) = literal {
                self.act(Command::SetProperty { path: node.path.to_string(), value: literal });
            }
            return;
        }
        let field = egui::Id::unique(("property value", id, node.path.to_string()));
        let at = TypedAt::Property { document: id, path: node.path.clone(), label: node.label.clone() };
        self.text_field(ui, field, |_| at, &leaf.literal);
    }

    /// Whether the field at `path` in the document `id` is a region's control value its material's control map
    /// says instead ([`said_by_control_map`]).
    fn said_by_control_map(&self, id: AssetId, path: &PropertyPath) -> bool {
        self.documents
            .any(id)
            .and_then(|document| document.value_reflect())
            .is_some_and(|root| said_by_control_map(root, path))
    }

    /// The colour of three numbers at `path` in the document `id`, as it reads now.
    pub(super) fn rgb_of(&self, id: AssetId, path: &PropertyPath) -> Option<[f32; 3]> {
        let root = self.documents.any(id)?.value_reflect()?;
        walk::get(root, path).ok()?.try_downcast_ref::<[f32; 3]>().copied()
    }

    pub(super) fn set_property(&mut self, id: AssetId, label: &str, path: &PropertyPath, literal: &str) {
        if !self.take_typed() {
            return;
        }
        let result = self.spell(id, label, path, literal);
        self.after_property_edit(Some(id), result.map_err(|error| error.0));
    }

    pub(super) fn do_asked(&mut self, id: AssetId, asked: Asked) {
        if !self.take_typed() {
            return;
        }
        // A zone's layer adds an entry by an ID none of the zone's documents has (M6 T8b).
        if self.documents.get::<ZoneDocument>(id).is_some() || self.documents.get::<ZoneLayer>(id).is_some() {
            let wanted = self.entry_id.clone();
            let result = zone_asked(&mut self.documents, id, &asked, wanted.as_deref());
            let result = result.map(|drawn| {
                self.drawn_id = drawn.filter(|_| wanted.is_none());
            });
            self.after_property_edit(Some(id), result);
            return;
        }
        if self.entry_id.is_some() {
            self.after_property_edit(
                Some(id),
                Err("only a zone's list with IDs adds an entry by its ID".to_owned()),
            );
            return;
        }
        let Some(document) = self.documents.edit(id) else { return };
        let result = asked.on(document);
        self.after_property_edit(Some(id), result.map(|_| ()).map_err(|error| error.to_string()));
    }

    /// After an edit of a document's properties, `id`'s or the selection's: the timeline shows its document again
    /// if that's among them, and what no longer reads leaves the selection.
    pub(super) fn after_property_edit(&mut self, id: Option<AssetId>, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.notice = None;
                self.link.clear_push();
                let touched = |editor: &Self, moves: AssetId| {
                    id == Some(moves) || editor.selection.iter().any(|object| object.document == moves)
                };
                if self.moves.is_some_and(|moves| touched(self, moves)) {
                    self.refresh();
                }
                self.check_selection();
            }
            Err(text) => self.say(Notice { text, trouble: true }),
        }
    }

    /// A text field over `literal`, as [`Typed`] holds it: on the screen, and in the text when it lets go.
    pub(super) fn text_field(
        &mut self,
        ui: &mut Ui,
        field: egui::Id,
        at: impl FnOnce(&Self) -> TypedAt,
        literal: &str,
    ) {
        self.text_field_across(ui, field, at, literal, 150.0);
    }

    /// [`Self::text_field`], `width` points across.
    pub(super) fn text_field_across(
        &mut self,
        ui: &mut Ui,
        field: egui::Id,
        at: impl FnOnce(&Self) -> TypedAt,
        literal: &str,
        width: f32,
    ) -> egui::Response {
        let typed = self.typed.as_ref();
        let here = typed.filter(|typed| typed.field == field);
        let waiting_elsewhere = typed.is_some_and(|typed| typed.refused.is_some() && typed.field != field);
        let mut buffer = here.map_or_else(|| literal.to_owned(), |typed| typed.text.clone());
        let mut edit = egui::TextEdit::singleline(&mut buffer).id(field).desired_width(width);
        if here.is_some_and(|typed| typed.refused.is_some()) {
            edit = edit.text_color(Color32::from_rgb(255, 120, 110));
        }
        let response = ui.add_enabled(!waiting_elsewhere, edit);
        if response.has_focus() {
            self.document_field = Some(field);
        }
        if response.changed() {
            self.keep_typing(Typed { at: at(self), field, text: buffer, refused: None }, literal);
        }
        response
    }
}

/// A drag uses the reflected type, never a guess based on how its current value was spelled.
#[derive(Clone, Copy, Debug)]
pub(super) enum NumberKind {
    Integer(i64, i64),
    Float,
}

pub(super) fn number_kind(value: &dyn PartialReflect) -> Option<NumberKind> {
    match value.reflect_type_path() {
        "u8" => Some(NumberKind::Integer(u8::MIN.into(), u8::MAX.into())),
        "u16" => Some(NumberKind::Integer(u16::MIN.into(), u16::MAX.into())),
        "u32" => Some(NumberKind::Integer(u32::MIN.into(), u32::MAX.into())),
        "i8" => Some(NumberKind::Integer(i8::MIN.into(), i8::MAX.into())),
        "i16" => Some(NumberKind::Integer(i16::MIN.into(), i16::MAX.into())),
        "i32" => Some(NumberKind::Integer(i32::MIN.into(), i32::MAX.into())),
        "f32" | "f64" => Some(NumberKind::Float),
        // Wider integers and opaque numeric wrappers retain their exact text, including small values.
        _ => None,
    }
}

/// What a click asked of a zone, through [`edit_with_colliders`] as every zone edit goes: an entry added to a list
/// with IDs takes one of its own ([`zone::add_entry`]), and a version 1 zone refuses what would shift its IDs.
/// An edit `asked` of the zone `id`, through [`edit_with_colliders`]: an entry added to a list with IDs takes
/// `wanted` as its ID, or draws one, which is returned.
fn zone_asked(
    documents: &mut DocumentSet,
    id: AssetId,
    asked: &Asked,
    wanted: Option<&str>,
) -> Result<Option<String>, String> {
    let id_list = |path: &PropertyPath| match path.steps() {
        [Step::Field(field)] => IdList::of_field(field),
        _ => None,
    };
    let added = match asked {
        Asked::Add(path) => id_list(path),
        _ => None,
    };
    if wanted.is_some() && added.is_none() {
        return Err("only a zone's list with IDs adds an entry by its ID".to_owned());
    }
    let mut given = None;
    // Its ID none of the zone's or its layers' (M6 T8b).
    let taken = zone::taken_ids(documents, id);
    edit_with_colliders(documents, id, asked.label(), |document| {
        if let Asked::Toggle(path, true) = asked
            && matches!(path.steps(), [Step::Field(list), _, Step::Field(field)] if list == "instances" && field == "floats")
            && document.value_reflect().and_then(|value| walk::get(value, path).ok()).is_some_and(walk::is_none)
        {
            return document.set_ron(asked.label(), path, "Some((size: 1.0, tether: 0.0))");
        }
        if let Some(zone) = document.as_any_mut().downcast_mut::<sapphire_document::Document<ZoneDocument>>()
            && let Some(result) = super::water::start_water(zone, asked, asked.label())
        {
            return result;
        }
        let Some(list) = added else { return asked.on(document) };
        let (outcome, id) = zone::add_entry_among(document, asked.label(), list, wanted, &taken).map_err(
            |error| match error {
                ZoneEditError::Refused(refused) => refused,
                other => Refused::Document(other.to_string()),
            },
        )?;
        given = Some(id);
        Ok(outcome)
    })
    .map(|_| given)
    .map_err(|error| error.to_string())
}

fn number_literal(value: f64, kind: NumberKind, decimals: usize, exponent: bool) -> String {
    if let NumberKind::Integer(min, max) = kind {
        return (value.round() as i64).clamp(min, max).to_string();
    }
    let fixed = format!("{value:.decimals$}");
    if !exponent && fixed.parse::<f64>().ok() == Some(value) {
        fixed
    } else if exponent || (value != 0.0 && (value.abs() < 0.0001 || value.abs() >= 1e16)) {
        format!("{value:e}")
    } else {
        value.to_string()
    }
}

pub(super) fn number_widget(
    ui: &mut Ui,
    literal: &str,
    kind: NumberKind,
) -> Option<(egui::Response, Option<String>)> {
    let number = literal.parse::<f64>().ok()?;
    if !number.is_finite() {
        return None;
    }
    let exponent = literal.contains(['e', 'E']);
    let decimals = literal.split_once('.').map_or(2, |(_, fraction)| fraction.len().max(2));
    let mut shown = number;
    let drag = match kind {
        NumberKind::Integer(min, max) => {
            egui::DragValue::new(&mut shown).speed(0.25).max_decimals(0).range(min as f64..=max as f64)
        }
        NumberKind::Float => egui::DragValue::new(&mut shown)
            .speed(0.01)
            .min_decimals(decimals)
            .custom_formatter(move |value, _| number_literal(value, kind, decimals, exponent)),
    };
    let response = ui.add(drag);
    let changed = response.changed().then(|| number_literal(shown, kind, decimals, exponent));
    Some((response, changed))
}

/// The tree a document's properties make.
fn tree_of(document: &dyn AnyDocument) -> Vec<Node> {
    let mut root = Vec::new();
    let Some(value) = document.value_reflect() else { return root };
    let mut branch = Branch::new(value, 0);
    for property in document.properties() {
        if let Some((node, found)) = branch.place(&mut root, &property.path) {
            fill(node, property, found, document);
        }
    }
    for node in &mut root {
        mark_open(node);
    }
    root
}

/// Marks the rows that start open: a ramp, and what holds a ramp or a colour, so their widgets show without a click
/// (a colour's own row stays shut, its numbers under it). Whether `node` is or holds one.
fn mark_open(node: &mut Node) -> bool {
    let mut holds = false;
    for child in &mut node.children {
        holds |= mark_open(child);
    }
    node.starts_open = holds || node.ramp;
    holds || node.ramp || node.rgb
}

/// Whether the field `name` of `holder` is a colour in linear light ([`LinearRgb`]).
/// Whether `path` in `document` names an anime character region's highlight mask, shadow bias or highlight
/// threshold while its material names a control map (M6 K4): the map says them, per texel while it's bound and
/// written over them where the cook folds it, so the document's own values draw nothing.
fn said_by_control_map(document: &dyn PartialReflect, path: &PropertyPath) -> bool {
    let steps = path.steps();
    let [.., Step::Field(list), Step::Index(_) | Step::Key(_), Step::Field(name)] = steps else {
        return false;
    };
    if list != "regions" || !matches!(name.as_str(), "specular_mask" | "shadow_bias" | "specular_threshold") {
        return false;
    }
    let control_map = path.prefix(steps.len() - 3).join(Step::Field("control_map".to_owned()));
    walk::get(document, &control_map)
        .ok()
        .and_then(|value| value.try_downcast_ref::<Option<AssetId>>())
        .is_some_and(Option::is_some)
}

fn is_linear_rgb(holder: &dyn PartialReflect, name: &str) -> bool {
    match holder.get_represented_type_info() {
        Some(TypeInfo::Struct(info)) => {
            info.field(name).is_some_and(|field| field.has_attribute::<LinearRgb>())
        }
        _ => false,
    }
}

/// Makes the nodes at `path` and under it again from `document`, the rest of `nodes` kept as they are: what a drag's
/// frame that moved only what's at `path` takes (M6 T12), where the whole tree is the district's every entry. Says
/// how many nodes it made; `None`, with `nodes` as they were, if there's no node at `path` or the document can't say
/// what's under it: the whole tree is then made again. `plain` is `path` with each entry by its place, if the caller
/// knows it (a drag knows its object's): everything under `path` is then looked up from there, and no list above it
/// is looked through, by key or by an index of its keys. It serves zone drags alone, whose types have no ramp and no
/// linear-RGB field: before it serves typed edits, its test's fixture grows a `LinearRgb` field.
fn renew(
    nodes: &mut [Node],
    document: &dyn AnyDocument,
    path: &PropertyPath,
    plain: Option<&PropertyPath>,
) -> Option<u64> {
    let value = document.value_reflect()?;
    let plain = match plain {
        Some(plain) => plain.clone(),
        None => walk::positional(value, path).ok()?,
    };
    if plain.steps().len() != path.steps().len() {
        return None;
    }
    let entry = walk::get(value, &plain).ok()?;
    let properties = document.properties_under(&plain).ok()?;
    // Down to the node at `path`: an entry of a list by its place, which the entries' nodes keep, so a list of
    // thousands isn't looked through.
    let find = |children: &[Node], (step, place): (&Step, &Step)| match place {
        Step::Index(at) => Some(*at).filter(|at| children.get(*at).is_some_and(|child| child.step == *step)),
        _ => children.iter().position(|child| child.step == *step),
    };
    let steps: Vec<(&Step, &Step)> =
        path.steps().iter().zip(plain.steps()).filter(|(step, _)| **step != Step::Some).collect();
    let (last, above) = steps.split_last()?;
    let mut children = nodes;
    for &step in above {
        let at = find(children, step)?;
        children = &mut children[at].children;
    }
    let at = find(children, *last)?;
    let node = &mut children[at];
    // What's under `path`, looked up from its own value: only lists inside it are indexed.
    let base = path.steps().len();
    let mut branch = Branch::new(entry, base);
    let mut made = Node {
        step: node.step.clone(),
        label: node.label.clone(),
        path: node.path.clone(),
        option: None,
        variant: None,
        list: false,
        leaf: None,
        ramp: false,
        rgb: node.rgb,
        starts_open: false,
        children: Vec::new(),
    };
    for mut property in properties {
        let Some(rest) = property.path.steps().get(base..) else { continue };
        let here = matches!(rest, [] | [Step::Some]);
        property.path = rest.iter().fold(path.clone(), |path, step| path.join(step.clone()));
        if here {
            let found = walk::get(entry, &relative(&property.path.steps()[base..])).ok();
            fill(&mut made, property, found, document);
        } else if let Some((node, found)) = branch.place(&mut made.children, &property.path) {
            fill(node, property, found, document);
        }
    }
    mark_open(&mut made);
    let count = 1 + count(&made.children);
    *node = made;
    Some(count)
}

/// Puts what `property` is, found in the document as `found`, on its node.
fn fill(node: &mut Node, property: Property, found: Option<&dyn PartialReflect>, document: &dyn AnyDocument) {
    node.path = property.path;
    match property.kind {
        PropertyKind::Option => {
            let on = found.is_some_and(|value| !walk::is_none(value));
            node.option = Some((node.path.clone(), on));
        }
        PropertyKind::List => node.list = true,
        PropertyKind::Enum => {
            node.ramp = found.is_some_and(|value| value.try_downcast_ref::<Ramp>().is_some());
            let info = found.and_then(|value| value.get_represented_type_info());
            let names = match info {
                Some(TypeInfo::Enum(info)) => info.iter().map(|variant| variant.name().to_owned()).collect(),
                _ => Vec::new(),
            };
            let now = found.and_then(walk::variant).unwrap_or_default().to_owned();
            node.variant = Some((now, names));
        }
        PropertyKind::Leaf => {
            let written = property.written;
            let literal = written
                .as_ref()
                .map(|span| document.text()[span.clone()].to_owned())
                .or_else(|| found.and_then(|value| write::canonical(value, document.registry()).ok()));
            if let Some(literal) = literal {
                node.leaf =
                    Some(Leaf { literal, written: written.is_some(), number: found.and_then(number_kind) });
            }
        }
    }
}

/// How many nodes `nodes` are, all the way down.
fn count(nodes: &[Node]) -> u64 {
    nodes.iter().map(|node| 1 + count(&node.children)).sum()
}

/// Properties arrive depth first, in document order. The last child at each level is the branch still
/// being filled. Keep its reflected values beside it so every field and list entry is looked up once.
struct Branch<'v> {
    root: &'v dyn PartialReflect,
    /// Steps above `root` when renewing one entry.
    base: usize,
    keys: walk::KeyIndex,
    values: Vec<Option<&'v dyn PartialReflect>>,
}

impl<'v> Branch<'v> {
    fn new(root: &'v dyn PartialReflect, base: usize) -> Self {
        Self { root, base, keys: walk::KeyIndex::default(), values: Vec::new() }
    }

    fn place<'t>(
        &mut self,
        mut nodes: &'t mut Vec<Node>,
        path: &PropertyPath,
    ) -> Option<(&'t mut Node, Option<&'v dyn PartialReflect>)> {
        let steps = path.steps();
        let mut at = self.base;
        let mut holder = Some(self.root);
        if at != 0 && steps.get(at) == Some(&Step::Some) {
            holder = walk::child(self.root, &Step::Some);
            at += 1;
        }
        let mut depth = 0;
        loop {
            let step = steps.get(at)?;
            at += 1;
            if nodes.last().is_none_or(|node| node.step != *step) {
                let label = match step {
                    Step::Field(name) => {
                        holder.map_or(name.as_str(), |v| walk::written_name(v, name)).to_owned()
                    }
                    Step::Key(name) => name.clone(),
                    Step::Index(index) => index.to_string(),
                    Step::Some => return None,
                };
                let rgb = matches!(step, Step::Field(name) if holder.is_some_and(|v| is_linear_rgb(v, name)));
                // A terminal node takes the property's own path in fill.
                let prefix = if at == steps.len() { PropertyPath::root() } else { path.prefix(at) };
                let value = match step {
                    // A keyed step alone scans its list. Index each list once, even at district scale.
                    Step::Key(_) => self.keys.get(self.root, &relative(&steps[self.base..at])).ok(),
                    _ => holder.and_then(|v| walk::child(v, step)),
                };
                self.values.truncate(depth);
                self.values.push(value);
                nodes.push(Node {
                    step: step.clone(),
                    label,
                    path: prefix,
                    option: None,
                    variant: None,
                    list: false,
                    leaf: None,
                    ramp: false,
                    rgb,
                    starts_open: false,
                    children: Vec::new(),
                });
            }
            let node = nodes.last_mut()?;
            holder = self.values[depth];
            depth += 1;
            // The contents of an Option share its node, but their children belong to the inner value.
            if steps.get(at) == Some(&Step::Some) {
                holder = holder.and_then(|v| walk::child(v, &Step::Some));
                at += 1;
            }
            if at == steps.len() {
                return Some((node, holder));
            }
            nodes = &mut node.children;
        }
    }
}

/// A path of `steps`, from wherever they start.
fn relative(steps: &[Step]) -> PropertyPath {
    steps.iter().fold(PropertyPath::root(), |path, step| path.join(step.clone()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bevy_reflect::{Reflect, ReflectDeserialize, ReflectSerialize};
    use sapphire_document::{Document, Schema, registry_of};
    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
    #[reflect(Serialize, Deserialize)]
    enum Choice {
        First,
        Second,
    }

    #[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
    #[reflect(Serialize, Deserialize)]
    struct Fixture {
        choice: Option<Choice>,
        entries: Option<Vec<u32>>,
    }

    #[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
    #[reflect(Serialize, Deserialize)]
    struct Entry {
        id: String,
        at: Option<(f32, f32)>,
        choice: Choice,
    }

    #[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
    #[reflect(Serialize, Deserialize)]
    struct Entries {
        entries: Vec<Entry>,
    }

    /// A region's control values say they come from the control map where the material names one (M6 K4),
    /// and no other field does.
    #[test]
    fn a_region_s_control_values_follow_the_control_map() {
        use sapphire_assets::material::{AnimeCharacterMaterial, CharacterRegion};

        let field = |name: &str| {
            PropertyPath::default()
                .join(Step::Field("regions".to_owned()))
                .join(Step::Index(1))
                .join(Step::Field(name.to_owned()))
        };
        let mut material = AnimeCharacterMaterial {
            regions: vec![CharacterRegion::default(); 2],
            ..AnimeCharacterMaterial::default()
        };
        assert!(!said_by_control_map(&material, &field("shadow_bias")), "no map: the region's own");
        material.control_map = Some(AssetId::from_bytes([5; 16]));
        for name in ["specular_mask", "shadow_bias", "specular_threshold"] {
            assert!(said_by_control_map(&material, &field(name)), "{name}");
        }
        assert!(!said_by_control_map(&material, &field("rim_width")));
        assert!(!said_by_control_map(
            &material,
            &PropertyPath::default().join(Step::Field("control_map".to_owned()))
        ));
    }

    fn entries_document(text: &str) -> Document<Entries> {
        Document::open(
            text.to_owned(),
            Schema::<Entries> {
                parse: |text| ron::from_str(text).map_err(|error| error.to_string()),
                check: |_| Vec::new(),
                in_place: Some(sapphire_document::kinds::serde_alone),
                importer: None,
            },
            Arc::new(registry_of::<Entries>()),
        )
    }

    /// A drag's frame makes the tree again at its object alone (M6 T12), and that's the tree made whole.
    #[test]
    fn a_tree_made_again_at_one_entry_is_the_tree_made_whole() {
        let text = "(entries: [(id: \"a\", at: Some((1.0, 2.0)), choice: First), (id: \"b\", choice: Second), \
                    (id: \"c\", at: None, choice: First)])";
        let mut document = entries_document(text);
        let mut nodes = tree_of(&document);
        let entries = PropertyPath::root().join(Step::Field("entries".to_owned()));
        let b = entries.join(Step::Key("b".to_owned()));
        document.set_text("move", &b.join(Step::Field("at".to_owned())), "Some((5.0, 6.0))").expect("set");
        let made = renew(&mut nodes, &document, &b, None).expect("b's node");
        assert_eq!(format!("{nodes:?}"), format!("{:?}", tree_of(&document)));
        assert_eq!(made, count(&nodes[0].children[1..2]));
        assert!(made < count(&nodes), "{made}");
        document
            .set_literal(
                "move",
                &entries.join(Step::Key("a".to_owned())).join(Step::Field("at".to_owned())),
                "None",
            )
            .expect("set");
        // With the entry's place given, as a drag gives it: the same tree.
        let a = entries.join(Step::Key("a".to_owned()));
        renew(&mut nodes, &document, &a, Some(&entries.join(Step::Index(0)))).expect("a's node");
        assert_eq!(format!("{nodes:?}"), format!("{:?}", tree_of(&document)));
        // A place that isn't the key's isn't followed.
        assert_eq!(renew(&mut nodes, &document, &a, Some(&entries.join(Step::Index(2)))), None);
        assert_eq!(renew(&mut nodes, &document, &entries.join(Step::Key("none".to_owned())), None), None);
    }

    #[test]
    fn option_enum_and_list_actions_address_the_contained_value() {
        let mut document = Document::open(
            "(choice: Some(First), entries: Some([7]))".to_owned(),
            Schema::<Fixture> {
                parse: |text| ron::from_str(text).map_err(|error| error.to_string()),
                check: |_| Vec::new(),
                in_place: Some(sapphire_document::kinds::serde_alone),
                importer: None,
            },
            Arc::new(registry_of::<Fixture>()),
        );
        let nodes = tree_of(&document);
        let choice = nodes.iter().find(|node| node.label == "choice").expect("choice");
        let entries = nodes.iter().find(|node| node.label == "entries").expect("entries");
        document.pick_variant("pick", &choice.path, "Second").expect("the contained enum");
        document.insert_blank("add", &entries.path).expect("the contained list");
        assert_eq!(document.value().expect("value").choice, Some(Choice::Second));
        assert_eq!(document.value().expect("value").entries, Some(vec![7, 0]));
        let (outer, _) = choice.option.as_ref().expect("option control");
        document.pick_variant("off", outer, "None").expect("the outer option");
        assert_eq!(document.value().expect("value").choice, None);
    }

    #[test]
    fn equal_display_labels_keep_distinct_property_steps() {
        // The unique ID "1" is a key. The two entries with the same ID go by index.
        let document = entries_document(
            r#"(entries: [(id: "1", choice: First), (id: "x", at: Some((1.0, 2.0)), choice: Second),
                          (id: "x", choice: First)])"#,
        );
        let nodes = &tree_of(&document)[0].children;
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[0].label, nodes[1].label);
        assert_eq!(nodes[0].step, Step::Key("1".to_owned()));
        assert_eq!(nodes[1].step, Step::Index(1));
        assert_ne!(nodes[0].path, nodes[1].path);
        for (node, expected) in nodes.iter().zip(["First", "Second", "First"]) {
            let choice = node.children.iter().find(|field| field.label == "choice").expect("choice");
            assert_eq!(choice.variant.as_ref().expect("an enum").0, expected);
        }
    }

    #[test]
    fn numeric_controls_follow_reflected_types_and_round_trip_fractional_and_small_values() {
        let byte = number_kind(&0_u8).expect("a byte");
        assert_eq!(number_literal(-15.0, byte, 0, false), "0");
        assert_eq!(number_literal(270.0, byte, 0, false), "255");
        let signed = number_kind(&0_i8).expect("a signed byte");
        assert_eq!(number_literal(-15.0, signed, 0, false), "-15");
        assert_eq!(number_literal(-150.0, signed, 0, false), "-128");
        assert!(number_kind(&0_u64).is_none(), "a small u64 still needs exact text for larger edits");
        assert!(matches!(number_kind(&1.0_f32), Some(NumberKind::Float)));
        for value in [1e-30, 1.0, 2.5, 0.1234567890123456, 1e30] {
            let literal = number_literal(value, NumberKind::Float, 2, false);
            assert_eq!(literal.parse::<f64>().expect("float literal").to_bits(), value.to_bits());
        }
        assert_eq!(number_literal(2.0, NumberKind::Float, 2, false), "2.00");
        assert_eq!(number_literal(2.5, NumberKind::Float, 2, false), "2.50");
    }
}
