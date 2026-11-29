//! The animation graph pane (M6 T17b): the graph last opened, a part at a time, on the node canvas
//! ([`crate::graph_pane`]), its layout from its sidecar, the blend-space plot of a blend state selected, and what
//! the viewport's character plays in it. Everything it changes is a command: the canvas's gestures become
//! [`Command::GraphConnect`], [`Command::GraphDisconnect`], [`Command::GraphRewire`] and [`Command::GraphMove`],
//! its buttons [`Command::GraphReorder`], [`Command::GraphDropStale`] and [`Command::GraphScope`], each run as
//! the frame's commands are. A graph edit makes the graph the current document and a move makes its layout the
//! current one, so the top bar's undo takes back the step just made. The pane's own buttons sit above the
//! canvas, never over it: nothing is drawn over the canvas in its layer.

use std::path::Path;
use std::sync::Arc;

use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use sapphire_anim::GraphSnapshot;
use sapphire_assets::AssetId;
use sapphire_assets::graph::v2::{AnimGraph, Machine, Motion, Transition};
use sapphire_core::Name;
use sapphire_document::graph_layout::{self, GraphLayout};
use sapphire_document::{At, registry_of};

use super::{Editor, Notice};
use crate::canvas::{Canvas, Drawn, WireKey};
use crate::commands::Command;
use crate::graph_pane::{self, GraphView, Scope, TransitionId, WireEdit};
use crate::viewport::GraphSource;

/// The graph the viewport's character plays, by file name, as live link routes it: the playable character's.
pub const VIEWPORT_GRAPH: &str = "character.animgraph.ron";

/// How wide the blend-space plot is beside the canvas, in points.
const PLOT_WIDTH: f32 = 240.0;

/// What the pane keeps between passes.
#[derive(Debug, Default)]
pub(super) struct GraphPanel {
    /// The graph shown, and its layout if it has one.
    graph: Option<AssetId>,
    layout: Option<AssetId>,
    scope: Scope,
    canvas: Canvas,
    /// The view, and the revisions of the graph and its layout, the scope and the problems it was built from.
    view: Option<(Built, GraphView)>,
    /// Bumped each time the problems are listed again, so the view takes them.
    problems: u64,
    /// Bumped each time the view is built: the canvas's revision.
    builds: u64,
    snapshot: GraphSnapshot,
    /// Whether the snapshot is of the viewport's character playing the graph shown.
    live: bool,
    /// Where the viewport's snapshot came from, or why there's none.
    source: GraphSource,
    /// Whether a test's stand-in gives the snapshot, in place of the viewport's.
    stand_in: bool,
    /// A field a problem's row went to, for the next frame to select its node.
    select: Option<String>,
    /// The selected transitions, by [`TransitionId`], as of the build `selected_at`: what a rebuild selects
    /// again, so a reorder, an undo or a redo keeps the transition rather than its place or lane.
    selected: Vec<TransitionId>,
    /// The shown machine's transitions as of the last read of `selected`, which [`TransitionId::place_in`] holds
    /// the list against. It's read only while something's selected, and the next draw that selects sets it.
    read_from: Vec<Transition>,
    selected_at: u64,
    /// The canvas's selected wires `selected` was read from: it's read again only when they change or the view is
    /// rebuilt, so a frame at rest clones no transition.
    selected_keys: Vec<WireKey>,
    drawn: Drawn,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Built {
    graph: u64,
    layout: Option<u64>,
    scope: Scope,
    problems: u64,
}

impl Editor {
    /// The graph the graph pane shows.
    #[must_use]
    pub fn graph_shown(&self) -> Option<AssetId> {
        self.graph.graph
    }

    /// The graph pane's layout document, once the graph has one.
    #[must_use]
    pub fn graph_layout_shown(&self) -> Option<AssetId> {
        self.graph.layout
    }

    /// The graph pane's view, as last built.
    #[must_use]
    pub fn graph_view(&self) -> Option<&GraphView> {
        self.graph.view.as_ref().map(|(_, view)| view)
    }

    /// The graph pane's canvas: its view of the graph, its selection.
    #[must_use]
    pub fn graph_canvas(&self) -> &Canvas {
        &self.graph.canvas
    }

    /// What the graph pane's canvas drew in its last frame.
    #[must_use]
    pub fn graph_drawn(&self) -> Drawn {
        self.graph.drawn
    }

    /// Shows the graph `id` at `path` in the graph pane, with its layout sidecar if there is one: what opening a
    /// graph does. A layout that doesn't open is a notice, and the graph shows with nodes where the pane puts them.
    pub(super) fn show_graph(&mut self, id: AssetId, path: &Path) {
        if self.graph.graph != Some(id) {
            self.graph.graph = Some(id);
            self.graph.layout = None;
            self.graph.scope.clear();
            self.graph.canvas = Canvas::new();
            self.graph.canvas.frame_all();
            self.graph.view = None;
            self.graph.selected.clear();
        }
        self.open_layout(path);
        self.shell.open_beside(crate::shell::Pane::Graph, crate::shell::Pane::Timeline);
    }

    /// The layout of graph `id`, opened again from disk if it was closed on its own since: as when the graph
    /// was shown, before a draw reads it or a command edits it, so neither holds a layout the set dropped.
    fn live_layout(&mut self, id: AssetId) -> Option<AssetId> {
        if let Some(layout) = self.graph.layout
            && self.documents.any(layout).is_none()
        {
            self.graph.layout = None;
            if let Some(path) = self.documents.path(id).map(Path::to_owned) {
                self.open_layout(&path);
            }
        }
        self.graph.layout
    }

    /// Opens the layout sidecar beside the graph at `path`, if the pane holds none and the file is there.
    fn open_layout(&mut self, path: &Path) {
        if self.graph.layout.is_none()
            && let Some(layout) = graph_layout::layout_path(path).filter(|layout| layout.exists())
        {
            match self.documents.open(&layout, graph_layout::schema(), Arc::new(registry_of::<GraphLayout>()))
            {
                Ok(layout) => self.graph.layout = Some(layout),
                Err(error) => {
                    self.say(Notice { text: format!("the layout doesn't open: {error}"), trouble: false })
                }
            }
        }
    }

    /// The problems pane listed again: the view takes what it says.
    pub(super) fn graph_problems_changed(&mut self) {
        self.graph.problems += 1;
    }

    /// A problem's row went to `path` of `document`: the graph pane selects the node it falls under, if it shows
    /// that graph.
    pub(super) fn graph_select_field(&mut self, document: AssetId, path: &str) {
        if self.graph.graph == Some(document) {
            self.graph.select = Some(path.to_owned());
        }
    }

    /// Builds the view again if the graph, its layout, the scope or the problems changed since it was built.
    pub(super) fn follow_graph(&mut self) {
        let Some(id) = self.graph.graph else {
            self.graph.view = None;
            return;
        };
        if self.documents.any(id).is_none() {
            self.graph = GraphPanel::default();
            return;
        }
        self.live_layout(id);
        let revision =
            |editor: &Self, id: AssetId| editor.documents.any(id).map(|document| document.revision());
        let built = Built {
            graph: revision(self, id).unwrap_or_default(),
            layout: self.graph.layout.and_then(|layout| revision(self, layout)),
            scope: self.graph.scope.clone(),
            problems: self.graph.problems,
        };
        if self.graph.view.as_ref().is_some_and(|(was, _)| *was == built) {
            return;
        }
        let Some(value) = self.documents.get::<AnimGraph>(id).and_then(|document| document.value()) else {
            self.graph.view = None;
            return;
        };
        let layout = self
            .graph
            .layout
            .and_then(|layout| self.documents.get::<GraphLayout>(layout))
            .and_then(|document| document.value());
        let path = self.documents.path(id);
        let problems: Vec<(String, String)> = self
            .problems
            .iter()
            .filter(|problem| path.is_some_and(|path| problem.document == path))
            .filter_map(|problem| match &problem.at {
                At::Field(field) => Some((field.clone(), problem.message.clone())),
                At::Document(_) => None,
            })
            .collect();
        self.graph.builds += 1;
        let view = GraphView::build(value, layout, &self.graph.scope, &problems, self.graph.builds);
        // A scope that no longer reaches all its machines stops where it does.
        let reached = graph_pane::reached(value, &self.graph.scope);
        if reached != self.graph.scope {
            // The selection was of a machine no longer shown.
            self.graph.scope = reached;
            self.graph.selected.clear();
        }
        let built = Built { scope: self.graph.scope.clone(), ..built };
        self.graph.view = Some((built, view));
    }

    /// The live state, from the viewport's character when it plays the graph shown, by file name.
    fn follow_live(&mut self) {
        let name = self.graph.graph.and_then(|id| self.documents.path(id)).and_then(Path::file_name);
        let plays = name.is_some_and(|name| name.eq_ignore_ascii_case(VIEWPORT_GRAPH));
        self.graph.source = self.viewport.graph_source();
        let taken = self.viewport.graph_snapshot().filter(|_| plays).copied();
        self.graph.live = taken.is_some();
        if let Some(taken) = taken {
            self.graph.snapshot = taken;
        }
        let live = self.graph.live.then_some(&self.graph.snapshot);
        if let Some((_, view)) = &mut self.graph.view {
            view.show_live(live);
        }
    }

    /// Test only: selects the transitions at `places` of the machine shown on the canvas, as clicks would, for a
    /// script's test, which has no pointer. The next draw reads the selection as a click's.
    #[doc(hidden)]
    pub fn select_graph_wires_for_tests(&mut self, places: &[u64]) {
        if let Some((_, view)) = &self.graph.view {
            self.graph.canvas.select_wires(view, places.iter().map(|&place| WireKey(place)));
        }
    }

    /// Test only: takes a snapshot in place of the viewport's, as a test's stand-in player gives one, and from then on
    /// reads no other. What the pane rings next.
    #[doc(hidden)]
    pub fn stand_in_graph_snapshot_for_tests(&mut self, snapshot: &GraphSnapshot) {
        self.graph.snapshot = *snapshot;
        self.graph.live = true;
        self.graph.source = GraphSource::Presentation;
        self.graph.stand_in = true;
        if let Some((_, view)) = &mut self.graph.view {
            view.show_live(Some(snapshot));
        }
    }

    pub(super) fn graph_panel(&mut self, ui: &mut Ui) {
        self.follow_graph();
        if !self.graph.stand_in {
            self.follow_live();
        }
        let Some(id) = self.graph.graph else {
            ui.label("Open an animation graph.");
            return;
        };
        let Some(value) = self.documents.get::<AnimGraph>(id).and_then(|document| document.value()) else {
            ui.label(
                RichText::new("The graph doesn't read: Properties and Problems say why.")
                    .color(Color32::from_rgb(255, 130, 115)),
            );
            return;
        };
        let mut asked: Vec<Command> = Vec::new();
        let Some((_, view)) = &self.graph.view else {
            self.graph_bar(ui, value, &mut asked);
            self.asked.extend(asked);
            return;
        };
        // The selected transitions found again by `TransitionId` in a view built since they were read: an edit,
        // an undo or a redo keeps them whatever lanes they're in now.
        if self.graph.selected_at != self.graph.builds {
            let machine =
                view.machine().and_then(|machine| value.machines.iter().find(|each| each.name == machine));
            let places: Vec<WireKey> = machine
                .map(|machine| {
                    self.graph
                        .selected
                        .iter()
                        .filter_map(|id| id.place_in(machine, &self.graph.read_from))
                        .map(|at| WireKey(at as u64))
                        .collect()
                })
                .unwrap_or_default();
            self.graph.canvas.reselect_wires(view, places);
        }
        // The bar binds the selection found again, not the one before the rebuild.
        self.graph_bar(ui, value, &mut asked);
        let Some((_, view)) = &self.graph.view else { return };
        if let Some(path) = self.graph.select.take()
            && let Some(key) = view.node_at_path(value, &path)
        {
            self.graph.canvas.select([key]);
        }
        let selected = match self.graph.canvas.selection().iter().collect::<Vec<_>>().as_slice() {
            [only] => view.state_of(**only).map(str::to_owned),
            _ => None,
        };
        let blend = selected
            .as_deref()
            .zip(view.machine())
            .and_then(|(state, machine)| blend_of(value, machine, state));
        let size = ui.available_size();
        let plot = blend.is_some().then_some(PLOT_WIDTH.min(size.x * 0.4));
        let canvas_size = vec2(size.x - plot.unwrap_or(0.0), size.y);
        let (canvas, graph) = (&mut self.graph.canvas, &self.graph.view.as_ref().expect("built").1);
        let output = ui
            .horizontal_top(|ui| {
                let output = ui.allocate_ui(canvas_size, |ui| canvas.show(ui, graph)).inner;
                if let (Some(width), Some(blend)) = (plot, &blend) {
                    let live = graph
                        .live()
                        .zip(selected.as_deref())
                        .is_some_and(|(live, state)| graph.state_of(live) == Some(state));
                    let snapshot = self.graph.live.then_some(&self.graph.snapshot);
                    plot_blend(
                        ui,
                        vec2(width, size.y),
                        blend,
                        snapshot,
                        live.then(|| graph.machine()).flatten(),
                    );
                }
                output
            })
            .inner;
        self.graph.drawn = output.drawn;
        if self.graph.selected_at != self.graph.builds
            || !canvas.selected_wires().eq(self.graph.selected_keys.iter().copied())
        {
            if let Some(machine) =
                graph.machine().and_then(|machine| value.machines.iter().find(|each| each.name == machine))
            {
                self.graph.selected = canvas
                    .selected_wires()
                    .filter_map(|key| TransitionId::of(machine, usize::try_from(key.0).ok()?))
                    .collect();
                read_from(&mut self.graph.read_from, &self.graph.selected, machine);
            } else {
                self.graph.selected.clear();
                self.graph.read_from.clear();
            }
            self.graph.selected_keys.clear();
            self.graph.selected_keys.extend(canvas.selected_wires());
        }
        self.graph.selected_at = self.graph.builds;
        if let Some(pointer) = output.response.hover_pos()
            && let Some(key) = canvas.node_at(graph, pointer)
            && !graph.problems_of(key).is_empty()
        {
            output.response.clone().on_hover_text(graph.problems_of(key).join("\n"));
        }
        let machine = graph.machine().map(str::to_owned);
        if let Some(machine) = &machine {
            for edit in graph.wire_edits(&output.graph) {
                asked.push(match edit {
                    WireEdit::Connect { from, to } => {
                        Command::GraphConnect { machine: machine.clone(), from, to }
                    }
                    WireEdit::Disconnect(transitions) => {
                        Command::GraphDisconnect { machine: machine.clone(), transitions }
                    }
                    WireEdit::Rewire { transition, to } => {
                        Command::GraphRewire { machine: machine.clone(), transition, to }
                    }
                });
            }
        }
        if let Some(layout) = &output.layout {
            let moved = layout
                .moved
                .iter()
                .filter_map(|(key, at)| Some((graph.path_of(*key)?.to_owned(), [at.x, at.y])))
                .collect();
            asked.push(Command::GraphMove(moved));
        }
        if let Some(key) = output.double_clicked
            && let Some(opens) = graph.opens(key)
        {
            let mut scope = self.graph.scope.clone();
            scope.push(opens.to_owned());
            asked.push(Command::GraphScope(scope));
        }
        self.asked.extend(asked);
    }

    /// The pane's bar, above the canvas: the breadcrumb, what plays, the selected wire's order and a stale
    /// layout's places.
    fn graph_bar(&self, ui: &mut Ui, value: &AnimGraph, asked: &mut Vec<Command>) {
        let file = self.graph.graph.and_then(|id| self.documents.path(id)).and_then(Path::file_name);
        let file = file.map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&file).strong());
            if ui.button("Layers").clicked() {
                asked.push(Command::GraphScope(Vec::new()));
            }
            for (at, machine) in self.graph.scope.iter().enumerate() {
                ui.label("/");
                if ui.button(machine).clicked() {
                    asked.push(Command::GraphScope(self.graph.scope[..=at].to_vec()));
                }
            }
            let Some((_, view)) = &self.graph.view else { return };
            let wires: Vec<_> = self.graph.canvas.selected_wires().collect();
            if let (Some(machine), [wire]) = (view.machine(), wires.as_slice()) {
                let place = wire.0 as usize;
                ui.separator();
                ui.label(format!("transition {place}"));
                if ui.button("Earlier").clicked() {
                    asked.push(Command::GraphReorder {
                        machine: machine.to_owned(),
                        transition: place,
                        by: -1,
                    });
                }
                if ui.button("Later").clicked() {
                    asked.push(Command::GraphReorder {
                        machine: machine.to_owned(),
                        transition: place,
                        by: 1,
                    });
                }
            }
            if let (Some(machine), false) = (view.machine(), wires.is_empty())
                && ui.button("Disconnect").clicked()
            {
                let transitions = wires.iter().map(|wire| wire.0 as usize).collect();
                asked.push(Command::GraphDisconnect { machine: machine.to_owned(), transitions });
            }
            if !view.stale().is_empty() {
                ui.separator();
                ui.label(
                    RichText::new(format!("{} stale places", view.stale().len()))
                        .color(Color32::from_rgb(255, 200, 120)),
                )
                .on_hover_text(view.stale().join("\n"));
                if ui.button("Drop them").clicked() {
                    asked.push(Command::GraphDropStale);
                }
            }
        });
        let plays = if file.eq_ignore_ascii_case(VIEWPORT_GRAPH) {
            match (self.graph.live, self.graph.source) {
                (true, GraphSource::FixedStep) => {
                    format!("{}, as its fixed step poses it", live_line(value, &self.graph.snapshot))
                }
                (true, _) => live_line(value, &self.graph.snapshot),
                (false, GraphSource::NoCharacter) => {
                    "The viewport's stage has no character playing a graph.".to_owned()
                }
                (false, GraphSource::NoStage) => "The viewport stands no fight: it shows the look-dev stage, has \
                     no cook or waits on one, or its fight didn't stand."
                    .to_owned(),
                (false, GraphSource::FixedNotStepped) => {
                    "The fixed step poses the viewport's fighter and hasn't stepped yet: play the viewport.".to_owned()
                }
                (false, _) => {
                    "The viewport's character plays this graph: show the viewport beside this pane to see its states."
                        .to_owned()
                }
            }
        } else {
            format!("The viewport's character plays {VIEWPORT_GRAPH}, not this graph.")
        };
        ui.label(RichText::new(plays).color(Color32::from_gray(170)));
    }

    /// What a graph command does. Each is refused, saying why, when the pane shows no graph or the graph refuses
    /// the edit.
    pub(super) fn graph_command(&mut self, command: &Command) {
        if let Command::GraphScope(scope) = command {
            self.graph_scope(scope);
            return;
        }
        let Some(id) = self.graph.graph else {
            self.refuse("the graph pane shows no graph: open an animation graph");
            return;
        };
        if !self.take_typed() {
            return;
        }
        let result = match command {
            Command::GraphConnect { machine, from, to } => {
                graph_pane::connect(&mut self.documents, id, machine, from, to).map(drop)
            }
            Command::GraphDisconnect { machine, transitions } => {
                // What's left selected keeps its place among what's left, which tells apart two transitions
                // the same in content: each place less the places gone before it, each counted once.
                let mut gone = transitions.clone();
                gone.sort_unstable();
                gone.dedup();
                let left: Vec<usize> = self
                    .selected_places(id, machine)
                    .into_iter()
                    .filter(|place| gone.binary_search(place).is_err())
                    .map(|place| place - gone.partition_point(|&each| each < place))
                    .collect();
                let result = graph_pane::disconnect(&mut self.documents, id, machine, transitions);
                if result.is_ok() {
                    self.select_places(id, machine, &left);
                }
                result
            }
            Command::GraphRewire { machine, transition, to } => {
                // A rewire keeps every place, and changes the rewired one's content: the selection is kept by
                // place through it.
                let before = self.selected_places(id, machine);
                let result = graph_pane::rewire(&mut self.documents, id, machine, *transition, to);
                if result.is_ok() {
                    self.select_places(id, machine, &before);
                }
                result
            }
            Command::GraphReorder { machine, transition, by } => {
                // A reorder swaps two places: a selection at either goes with its transition.
                let before = self.selected_places(id, machine);
                let result = graph_pane::reorder(&mut self.documents, id, machine, *transition, *by);
                if let Ok(to) = result {
                    let after: Vec<usize> = before
                        .into_iter()
                        .map(|place| match place {
                            place if place == *transition => to,
                            place if place == to => *transition,
                            place => place,
                        })
                        .collect();
                    self.select_places(id, machine, &after);
                }
                result.map(drop)
            }
            Command::GraphMove(moved) => {
                if moved.is_empty() {
                    self.refuse("a move names at least one node");
                    return;
                }
                match self.graph_layout_or_new(id) {
                    Ok(layout) => {
                        let result = graph_pane::move_nodes(&mut self.documents, layout, moved);
                        if result.is_ok() {
                            self.go_to(layout);
                        }
                        self.after_property_edit(Some(layout), result);
                    }
                    Err(why) => self.refuse(why),
                }
                return;
            }
            Command::GraphDropStale => {
                let Some(layout) = self.live_layout(id) else {
                    self.refuse("the graph has no layout to drop places from");
                    return;
                };
                let result = graph_pane::drop_stale(&mut self.documents, id, layout);
                if result.is_ok() {
                    self.go_to(layout);
                }
                self.after_property_edit(Some(layout), result.map(drop));
                return;
            }
            _ => return,
        };
        if result.is_ok() {
            self.go_to(id);
        }
        self.after_property_edit(Some(id), result);
    }

    /// Whether `machine` is the one the pane shows, whose transitions the selection is of.
    fn shows_machine(&self, machine: &str) -> bool {
        self.graph.scope.last().is_some_and(|shown| shown == machine)
    }

    /// The places in `machine` of graph `id` of the selected transitions; none in a machine not shown.
    fn selected_places(&self, id: AssetId, machine: &str) -> Vec<usize> {
        if !self.shows_machine(machine) {
            return Vec::new();
        }
        let Some(machine) = graph_pane::machine_of(&self.documents, id, machine).ok() else {
            return Vec::new();
        };
        self.graph
            .selected
            .iter()
            .filter_map(|selected| selected.place_in(machine, &self.graph.read_from))
            .collect()
    }

    /// Keeps as selected the transitions at `places` in `machine` of graph `id`, when it's the machine shown:
    /// an edit of another leaves the selection.
    fn select_places(&mut self, id: AssetId, machine: &str, places: &[usize]) {
        if !self.shows_machine(machine) {
            return;
        }
        let Some(machine) = graph_pane::machine_of(&self.documents, id, machine).ok() else { return };
        self.graph.selected = places.iter().filter_map(|&place| TransitionId::of(machine, place)).collect();
        read_from(&mut self.graph.read_from, &self.graph.selected, machine);
    }

    fn graph_scope(&mut self, scope: &[String]) {
        let Some(value) = self
            .graph
            .graph
            .and_then(|id| self.documents.get::<AnimGraph>(id))
            .and_then(|document| document.value())
        else {
            self.refuse("the graph pane shows no graph that reads");
            return;
        };
        let reached = graph_pane::reached(value, scope);
        if reached.len() != scope.len() {
            let missing = &scope[reached.len()];
            self.refuse(format!("`{missing}` isn't a machine played there"));
            return;
        }
        if self.graph.scope != scope {
            self.graph.scope = scope.to_vec();
            self.graph.selected.clear();
            self.graph.canvas = Canvas::new();
            self.graph.canvas.frame_all();
        }
        self.shell.open(crate::shell::Pane::Graph);
    }

    /// The graph's layout, made beside it (empty) if it has none yet.
    fn graph_layout_or_new(&mut self, graph: AssetId) -> Result<AssetId, String> {
        if let Some(layout) = self.live_layout(graph) {
            return Ok(layout);
        }
        let path = self
            .documents
            .path(graph)
            .and_then(graph_layout::layout_path)
            .ok_or("the graph has no path for a layout")?;
        let text = GraphLayout::default().to_document().map_err(|error| error.to_string())?;
        let layout = self
            .documents
            .create(&path, &text, graph_layout::schema(), Arc::new(registry_of::<GraphLayout>()))
            .map_err(|error| format!("the layout can't be made: {error}"))?;
        self.graph.layout = Some(layout);
        Ok(layout)
    }
}

/// A blend a state plays, as the plot draws it.
#[derive(Clone, Debug)]
struct Blend {
    axes: [String; 2],
    /// Each sample's clip and place: `y` 0 for a 1D blend.
    samples: Vec<(String, [f32; 2])>,
    two: bool,
    machine: String,
    state: String,
}

fn blend_of(graph: &AnimGraph, machine: &str, state: &str) -> Option<Blend> {
    let found = graph
        .machines
        .iter()
        .find(|each| each.name == machine)?
        .states
        .iter()
        .find(|each| each.name == state)?;
    let (axes, samples, two) = match &found.plays {
        Motion::Blend1D(blend) => (
            [blend.parameter.clone(), String::new()],
            blend.samples.iter().map(|sample| (sample.clip.clone(), [sample.at, 0.0])).collect(),
            false,
        ),
        Motion::Blend2D(blend) => (
            [blend.x.clone(), blend.y.clone()],
            blend.samples.iter().map(|sample| (sample.clip.clone(), sample.at)).collect(),
            true,
        ),
        _ => return None,
    };
    Some(Blend { axes, samples, two, machine: machine.to_owned(), state: state.to_owned() })
}

/// The blend's samples on their axes, and, when the state is live, the point its parameters are at and each
/// sample's weight, as a disc that size.
fn plot_blend(
    ui: &mut Ui,
    size: egui::Vec2,
    blend: &Blend,
    snapshot: Option<&GraphSnapshot>,
    live: Option<&str>,
) {
    let (response, painter) = ui.allocate_painter(size, Sense::hover());
    let rect = response.rect.shrink(12.0);
    painter.rect_filled(response.rect, 0.0, Color32::from_gray(28));
    let text = |at: Pos2, anchor: Align2, words: &str| {
        painter.text(at, anchor, words, FontId::proportional(11.0), Color32::from_gray(190));
    };
    text(
        rect.left_top(),
        Align2::LEFT_TOP,
        &format!("{}: {}", blend.state, if blend.two { "2D blend" } else { "1D blend" }),
    );
    let area = Rect::from_min_max(rect.min + vec2(0.0, 18.0), rect.max - vec2(0.0, 16.0));
    let (mut low, mut high) = (pos2(f32::MAX, f32::MAX), pos2(f32::MIN, f32::MIN));
    for (_, [x, y]) in &blend.samples {
        low = low.min(pos2(*x, *y));
        high = high.max(pos2(*x, *y));
    }
    if blend.samples.is_empty() {
        return;
    }
    let span = (high - low).max(vec2(1.0, 1.0)) * 1.2;
    let middle = low + (high - low) * 0.5;
    let place = |[x, y]: [f32; 2]| {
        let across = (x - middle.x) / span.x + 0.5;
        let up = if blend.two { (y - middle.y) / span.y + 0.5 } else { 0.5 };
        pos2(area.left() + across * area.width(), area.bottom() - up * area.height())
    };
    painter.line_segment(
        [place([low.x - span.x, middle.y]), place([high.x + span.x, middle.y])],
        Stroke::new(1.0, Color32::from_gray(60)),
    );
    if blend.two {
        painter.line_segment(
            [place([middle.x, low.y - span.y]), place([middle.x, high.y + span.y])],
            Stroke::new(1.0, Color32::from_gray(60)),
        );
    }
    text(area.right_bottom() + vec2(0.0, 14.0), Align2::RIGHT_BOTTOM, &blend.axes[0]);
    if blend.two {
        text(area.left_top(), Align2::LEFT_TOP, &blend.axes[1]);
    }
    let trace = live.and(snapshot).and_then(|snapshot| {
        let (machine, state) = (Name::new(&blend.machine), Name::new(&blend.state));
        snapshot.layers().iter().find(|trace| trace.machine == machine && trace.state == state)
    });
    for (at, (clip, sample)) in blend.samples.iter().enumerate() {
        let point = place(*sample);
        let weight = trace.and_then(|trace| trace.weights().get(at).copied()).unwrap_or(0.0);
        painter.circle_filled(point, 3.0 + 9.0 * weight.clamp(0.0, 1.0), Color32::from_rgb(110, 150, 220));
        text(point + vec2(5.0, -5.0), Align2::LEFT_BOTTOM, clip);
    }
    if let (Some(_), Some(snapshot)) = (trace, snapshot) {
        let value = |name: &str| snapshot.parameter(Name::new(name)).map(|parameter| parameter.value);
        if let Some(x) = value(&blend.axes[0]) {
            let y = if blend.two { value(&blend.axes[1]).unwrap_or(0.0) } else { 0.0 };
            painter.circle_stroke(place([x, y]), 6.0, Stroke::new(2.0, graph_pane::LIVE));
        }
    }
}

/// What each machine layer plays, a line: its machine and state, and how long it has been in it.
fn live_line(graph: &AnimGraph, snapshot: &GraphSnapshot) -> String {
    let layers: Vec<String> = snapshot
        .layers()
        .iter()
        .map(|trace| {
            let machine = graph.machines.iter().find(|machine| Name::new(&machine.name) == trace.machine);
            let state = machine.and_then(|machine| {
                machine.states.iter().find(|state| Name::new(&state.name) == trace.state)
            });
            let name = |found: Option<&str>| found.unwrap_or("?").to_owned();
            format!(
                "{}: {} for {:.0} ticks",
                name(machine.map(|machine| machine.name.as_str())),
                name(state.map(|state| state.name.as_str())),
                trace.time
            )
        })
        .collect();
    format!("The viewport plays {}", layers.join(", "))
}

/// Keeps `machine`'s transitions in `read`, as of the selection `selected` just read from it; none while nothing's
/// selected, so a frame with no selection clones nothing.
fn read_from(read: &mut Vec<Transition>, selected: &[TransitionId], machine: &Machine) {
    read.clear();
    if !selected.is_empty() {
        read.extend_from_slice(&machine.transitions);
    }
}
