//! The node canvas (M6 T17a), driven through `egui_kittest` on a synthetic graph: a document of nodes and wires
//! beside a `GraphLayout` sidecar, as T17b's graph pane keeps them, each edit the canvas hands back landed through
//! the document's own edit path. Each gesture is asserted on the graph, on the layout and on undo: a select is no
//! step, a move of ten frames is one, a wire connected, pulled off or moved to another input is one, a pair the
//! graph refuses shows its reason while held and wires nothing, and the selected wires go as one step by
//! `delete_selected_wires`, for a pane's Delete. A pass's presses, moves and releases are each
//! taken where they were, and the canvas never holds the keyboard; a press beside the pane or under another
//! layer, a drag egui gives another widget, a button the window let go of, a pass the canvas wasn't shown in, a
//! graph changed under a held gesture, a port too small to be drawn and a port beyond the pane's edge each land
//! nothing. Zoom and pan keep the canvas point
//! under the pointer. At rest, culling keeps a 500-node graph's frame to what a small graph of the same view draws
//! and allocates; the timed half is `--ignored`. Installs `CountingAllocator` as this test binary's global
//! allocator.

use std::alloc::System;
use std::sync::Arc;
use std::time::Duration;

use bevy_reflect::{Reflect, ReflectDeserialize, ReflectSerialize};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use sapphire_anim as body;
use sapphire_assets::graph::clip_id;
use sapphire_assets::graph::v2::{AnimGraph, program::Target};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_document::graph_layout::{GraphLayout, NodePlace};
use sapphire_document::{Document, PropertyPath, Refused, Schema, registry_of};
use sapphire_editor::canvas::{
    Canvas, CanvasOutput, Drawn, GraphEdit, Node, NodeGraph, NodeKey, PORT_ZOOM, Port, PortRef, Side, View,
    Wire, WireKey, ZOOM_MAX, ZOOM_MIN, port_point,
};
use sapphire_editor::graph_pane::GraphView;
use sapphire_time::Stopwatch;
use serde::{Deserialize, Serialize};

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

/// A graph of named nodes with typed ports, written as T17b's documents are: what's wired in the graph, where it
/// sits in the layout.
#[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Synthetic {
    nodes: Vec<SyntheticNode>,
    #[serde(default)]
    wires: Vec<SyntheticWire>,
}

#[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyntheticNode {
    name: String,
    #[serde(default)]
    inputs: Vec<SyntheticPort>,
    #[serde(default)]
    outputs: Vec<SyntheticPort>,
}

#[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyntheticPort {
    name: String,
    ty: String,
}

#[derive(Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyntheticWire {
    from: String,
    output: u32,
    to: String,
    input: u32,
}

const GRAPH: &str = r#"// Two poses blended by a speed, into an output.
(
    nodes: [
        (name: "clip", outputs: [(name: "pose", ty: "pose")]),
        (name: "speed", outputs: [(name: "value", ty: "float")]),
        (name: "blend", inputs: [(name: "a", ty: "pose"), (name: "b", ty: "pose"), (name: "weight", ty: "float")], outputs: [(name: "pose", ty: "pose")]),
        (name: "other", outputs: [(name: "pose", ty: "pose")]),
        (name: "out", inputs: [(name: "pose", ty: "pose")]),
    ],
    wires: [
        (from: "clip", output: 0, to: "blend", input: 0),
        (from: "blend", output: 0, to: "out", input: 0),
    ],
)
"#;

/// Where the layout puts each node; `other` it leaves to the pane.
fn layout_text() -> String {
    let place = |node: &str, at: [f32; 2]| NodePlace { node: node.to_owned(), at };
    GraphLayout {
        nodes: vec![
            place("clip", [0.0, 0.0]),
            place("speed", [0.0, 120.0]),
            place("blend", [260.0, 20.0]),
            place("out", [520.0, 40.0]),
        ],
        comments: Vec::new(),
    }
    .to_document()
    .expect("a layout writes")
}

/// Where a node the layout doesn't place goes.
const UNPLACED: Pos2 = Pos2::new(0.0, 260.0);

fn key_of(name: &str) -> NodeKey {
    NodeKey(name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    }))
}

/// The two documents as the canvas reads them, built once a frame.
struct Shown<'a> {
    graph: &'a Synthetic,
    /// The graph document's revision.
    revision: u64,
    keys: Vec<NodeKey>,
    at: Vec<Pos2>,
}

impl<'a> Shown<'a> {
    fn of(graph: &'a Synthetic, revision: u64, layout: &GraphLayout) -> Self {
        Self {
            graph,
            revision,
            keys: graph.nodes.iter().map(|node| key_of(&node.name)).collect(),
            at: graph
                .nodes
                .iter()
                .map(|node| layout.place(&node.name).map_or(UNPLACED, |[x, y]| pos2(x, y)))
                .collect(),
        }
    }

    fn place(&self, key: NodeKey) -> usize {
        self.keys.iter().position(|&each| each == key).expect("a node of the graph")
    }
}

impl NodeGraph for Shown<'_> {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn node_count(&self) -> usize {
        self.graph.nodes.len()
    }

    fn node(&self, at: usize) -> Node<'_> {
        let node = &self.graph.nodes[at];
        Node {
            key: self.keys[at],
            title: &node.name,
            at: self.at[at],
            inputs: node.inputs.len(),
            outputs: node.outputs.len(),
            ring: None,
        }
    }

    fn port(&self, node: usize, side: Side, index: usize) -> Port<'_> {
        let node = &self.graph.nodes[node];
        let port = match side {
            Side::Input => &node.inputs[index],
            Side::Output => &node.outputs[index],
        };
        Port { name: &port.name, ty: &port.ty }
    }

    fn wire_count(&self) -> usize {
        self.graph.wires.len()
    }

    fn wire(&self, at: usize) -> Wire {
        let wire = &self.graph.wires[at];
        let lane = self.graph.wires[..at].iter().filter(|earlier| *earlier == wire).count() as u32;
        Wire {
            key: WireKey(at as u64),
            from: PortRef { node: key_of(&wire.from), side: Side::Output, index: wire.output as usize },
            to: PortRef { node: key_of(&wire.to), side: Side::Input, index: wire.input as usize },
            lane,
        }
    }

    fn can_connect(&self, from: PortRef, to: PortRef, replacing: Option<WireKey>) -> Result<(), String> {
        if from.node == to.node {
            return Err("a node can't feed itself".to_owned());
        }
        let (source, target) =
            (&self.graph.nodes[self.place(from.node)], &self.graph.nodes[self.place(to.node)]);
        let (output, input) = (&source.outputs[from.index], &target.inputs[to.index]);
        if output.ty != input.ty {
            return Err(format!(
                "`{}` carries a {}, and `{}` takes a {}",
                output.name, output.ty, input.name, input.ty
            ));
        }
        if self.graph.wires.iter().any(|wire| wire.to == target.name && wire.input as usize == to.index) {
            return Err(format!("`{}` of `{}` has a wire already", input.name, target.name));
        }
        // An output feeds one input: a rule on the output's side, which must not count the wire a rewire replaces.
        let feeds = |(at, wire): &(usize, &SyntheticWire)| {
            replacing != Some(WireKey(*at as u64))
                && wire.from == source.name
                && wire.output as usize == from.index
        };
        if self.graph.wires.iter().enumerate().any(|wire| feeds(&wire)) {
            return Err(format!("`{}` of `{}` feeds a wire already", output.name, source.name));
        }
        Ok(())
    }
}

struct Host {
    graph: Document<Synthetic>,
    layout: Document<GraphLayout>,
    canvas: Canvas,
    /// Every edit the canvas handed back, by frame.
    handed: Vec<(Vec<GraphEdit>, bool)>,
    /// The frames whose selection of nodes or wires changed.
    changed: usize,
    /// The nodes double-clicked and the wires clicked, by frame.
    doubled: Vec<NodeKey>,
    clicked: Vec<WireKey>,
    /// Whether the pane is hidden, by another tab: the canvas isn't shown.
    hidden: bool,
    /// A window's rect over the canvas, when there's one.
    over: Option<Rect>,
    /// A button's rect, put over the canvas in its layer after it, when there's one; and its clicks.
    button: Option<Rect>,
    button_clicks: usize,
    /// Whether egui gave a drag to the panel beside the canvas.
    beside_dragged: bool,
}

impl Host {
    fn new() -> Self {
        let graph = Document::open(
            GRAPH.to_owned(),
            Schema {
                parse: |text| ron::from_str(text).map_err(|error| error.to_string()),
                check: |_| Vec::new(),
                in_place: Some(sapphire_document::kinds::serde_alone),
                importer: None,
            },
            Arc::new(registry_of::<Synthetic>()),
        );
        let layout = Document::open(
            layout_text(),
            Schema {
                parse: |text| GraphLayout::from_document(text).map_err(|error| error.to_string()),
                check: |_| Vec::new(),
                in_place: None,
                importer: None,
            },
            Arc::new(registry_of::<GraphLayout>()),
        );
        assert!(graph.failure().is_none() && layout.failure().is_none(), "the documents read");
        Self {
            graph,
            layout,
            canvas: Canvas::new(),
            handed: Vec::new(),
            changed: 0,
            doubled: Vec::new(),
            clicked: Vec::new(),
            hidden: false,
            over: None,
            button: None,
            button_clicks: 0,
            beside_dragged: false,
        }
    }

    fn synthetic(&self) -> &Synthetic {
        self.graph.value().expect("the graph reads")
    }

    fn wires(&self) -> Vec<(&str, u32, &str, u32)> {
        self.synthetic()
            .wires
            .iter()
            .map(|wire| (wire.from.as_str(), wire.output, wire.to.as_str(), wire.input))
            .collect()
    }

    fn place(&self, name: &str) -> Option<[f32; 2]> {
        self.layout.value().expect("the layout reads").place(name)
    }

    /// Where a node is drawn: the layout's place, or the pane's for one it doesn't place.
    fn corner(&self, name: &str) -> Pos2 {
        self.place(name).map_or(UNPLACED, |[x, y]| pos2(x, y))
    }

    /// Where port `index` on `side` of node `name` is on screen.
    fn port(&self, name: &str, side: Side, index: usize) -> Pos2 {
        self.canvas.to_screen(port_point(self.corner(name), side, index))
    }

    /// A point in node `name`'s title bar, on screen.
    fn title(&self, name: &str) -> Pos2 {
        self.canvas.to_screen(self.corner(name) + vec2(60.0, 12.0))
    }

    fn selected(&self) -> Vec<&str> {
        let graph = self.synthetic();
        let mut names: Vec<&str> = graph
            .nodes
            .iter()
            .filter(|node| self.canvas.selection().contains(&key_of(&node.name)))
            .map(|node| node.name.as_str())
            .collect();
        names.sort_unstable();
        names
    }

    /// The steps each document's history holds, to undo or redo.
    fn steps(&self) -> (usize, usize) {
        (self.graph.history().1, self.layout.history().1)
    }

    /// Lands a frame's edits as T17b's pane would: the graph's as one step of the graph, the layout's as one step
    /// of its sidecar.
    fn land(&mut self, output: &CanvasOutput) {
        self.changed += usize::from(output.selection_changed);
        self.doubled.extend(output.double_clicked);
        self.clicked.extend(output.wire_clicked);
        if !output.graph.is_empty() || output.layout.is_some() {
            self.handed.push((output.graph.clone(), output.layout.is_some()));
        }
        self.land_graph(&output.graph);
        if let Some(edit) = &output.layout {
            let names: Vec<(NodeKey, String)> =
                self.synthetic().nodes.iter().map(|node| (key_of(&node.name), node.name.clone())).collect();
            self.layout
                .together("Move", |document| {
                    for (key, at) in &edit.moved {
                        let name = &names.iter().find(|(each, _)| each == key).expect("a node").1;
                        let layout = document.value().expect("the layout reads");
                        let (found, count) =
                            (layout.nodes.iter().position(|place| &place.node == name), layout.nodes.len());
                        match found {
                            Some(place) => {
                                document.set_text(
                                    "Move",
                                    &path(&format!("nodes[{place}].at[0]")),
                                    &format!("{:?}", at.x),
                                )?;
                                document.set_text(
                                    "Move",
                                    &path(&format!("nodes[{place}].at[1]")),
                                    &format!("{:?}", at.y),
                                )?;
                            }
                            None => {
                                let entry = format!("(node: {name:?}, at: ({:?}, {:?}))", at.x, at.y);
                                document.insert_literal("Move", &path("nodes"), count, &entry)?;
                            }
                        }
                    }
                    Ok::<(), Refused>(())
                })
                .expect("the layout takes the canvas's edits");
        }
    }

    /// Lands the graph's edits as one step of the graph.
    fn land_graph(&mut self, edits: &[GraphEdit]) {
        if !edits.is_empty() {
            self.graph
                .together("Wire", |document| {
                    for edit in edits {
                        let graph = document.value().expect("the graph reads");
                        match edit {
                            GraphEdit::Connect { from, to } => {
                                let name = |key| {
                                    graph
                                        .nodes
                                        .iter()
                                        .find(|node| key_of(&node.name) == key)
                                        .expect("a node")
                                        .name
                                        .clone()
                                };
                                let entry = format!(
                                    "(from: {:?}, output: {}, to: {:?}, input: {})",
                                    name(from.node),
                                    from.index,
                                    name(to.node),
                                    to.index
                                );
                                let count = graph.wires.len();
                                document.insert_literal("Wire", &path("wires"), count, &entry)?;
                            }
                            GraphEdit::Disconnect(wire) => {
                                document.remove("Unwire", &path(&format!("wires[{}]", wire.0)))?;
                            }
                        }
                    }
                    Ok::<(), Refused>(())
                })
                .expect("the graph takes the canvas's edits");
        }
    }

    /// What a pane's Delete would do: the canvas's selected wires, landed as one step.
    fn delete(&mut self) {
        let edits = {
            let graph = self.graph.value().expect("the graph reads");
            let layout = self.layout.value().expect("the layout reads");
            self.canvas.delete_selected_wires(&Shown::of(graph, self.graph.revision(), layout))
        };
        if !edits.is_empty() {
            self.handed.push((edits.clone(), false));
        }
        self.land_graph(&edits);
    }
}

fn path(text: &str) -> PropertyPath {
    text.parse().expect(text)
}

fn harness() -> Harness<'static, Host> {
    harness_beside(None)
}

/// The canvas, beside a panel `panel` points wide on its left when there's one.
fn harness_beside(panel: Option<f32>) -> Harness<'static, Host> {
    let mut harness = Harness::builder().with_size(vec2(1200.0, 800.0)).build_ui_state(
        move |ui, host: &mut Host| {
            if let Some(width) = panel {
                // A panel that takes drags, as a neighbouring pane's track or a split's separator does.
                let beside = egui::Panel::left("beside").resizable(false).exact_size(width).show(ui, |ui| {
                    ui.interact(ui.max_rect(), egui::Id::unique("beside drags"), egui::Sense::drag())
                        .dragged()
                });
                host.beside_dragged |= beside.inner;
            }
            if let Some(rect) = host.over {
                egui::Area::new(egui::Id::unique("over")).fixed_pos(rect.min).show(ui.ctx(), |ui| {
                    ui.set_min_size(rect.size());
                    ui.label("Over");
                });
            }
            if host.hidden {
                return;
            }
            let output = {
                let graph = host.graph.value().expect("the graph reads");
                let layout = host.layout.value().expect("the layout reads");
                let shown = Shown::of(graph, host.graph.revision(), layout);
                host.canvas.show(ui, &shown)
            };
            if let Some(rect) = host.button {
                host.button_clicks += usize::from(ui.put(rect, egui::Button::new("Over")).clicked());
            }
            host.land(&output);
        },
        Host::new(),
    );
    harness.run_steps(2);
    harness
}

fn shift(harness: &Harness<'static, Host>, down: bool) {
    harness.event(Event::ModifiersChanged(if down { Modifiers::SHIFT } else { Modifiers::NONE }));
}

fn click(harness: &mut Harness<'static, Host>, at: Pos2, with_shift: bool) {
    harness.hover_at(at);
    if with_shift {
        shift(harness, true);
    }
    harness.drag_at(at);
    harness.drop_at(at);
    if with_shift {
        shift(harness, false);
    }
    harness.run_steps(2);
}

/// Presses at `from`, moves to `to` over several frames and holds there, not yet let go.
fn hold(harness: &mut Harness<'static, Host>, from: Pos2, to: Pos2, with_shift: bool) {
    harness.hover_at(from);
    if with_shift {
        shift(harness, true);
    }
    harness.drag_at(from);
    for part in 1..=10 {
        harness.hover_at(from.lerp(to, part as f32 / 10.0));
    }
    harness.run_steps(1);
}

fn let_go(harness: &mut Harness<'static, Host>, at: Pos2) {
    harness.drop_at(at);
    shift(harness, false);
    harness.run_steps(2);
}

fn drag(harness: &mut Harness<'static, Host>, from: Pos2, to: Pos2, with_shift: bool) {
    hold(harness, from, to, with_shift);
    let_go(harness, to);
}

/// A press and its release at `at` in one frame, as a quick click reaches egui.
fn tap(harness: &mut Harness<'static, Host>, at: Pos2) {
    let events = &mut harness.input_mut().events;
    events.push(Event::PointerMoved(at));
    for pressed in [true, false] {
        events.push(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    harness.run_steps(1);
}

/// Looks through `view`, which the canvas takes.
fn look(harness: &mut Harness<'static, Host>, origin: Pos2, zoom: f32) {
    assert!(harness.state_mut().canvas.set_view(View { origin, zoom }));
    harness.run_steps(1);
}

#[test]
fn clicks_shift_clicks_and_boxes_select_and_make_no_step() {
    let mut harness = harness();
    let (graph, layout) = (harness.state().graph.text().to_owned(), harness.state().layout.text().to_owned());
    let at = |harness: &Harness<'static, Host>, name: &str| harness.state().title(name);

    let changed = |harness: &Harness<'static, Host>| harness.state().changed;

    let clip = at(&harness, "clip");
    click(&mut harness, clip, false);
    assert_eq!(harness.state().selected(), ["clip"]);
    assert_eq!(changed(&harness), 1, "each change of the selection is said, once");
    let blend = at(&harness, "blend");
    click(&mut harness, blend, true);
    assert_eq!(harness.state().selected(), ["blend", "clip"], "shift-click adds");
    click(&mut harness, clip, true);
    assert_eq!(harness.state().selected(), ["blend"], "shift-click takes away");
    let speed = at(&harness, "speed");
    click(&mut harness, speed, false);
    assert_eq!(harness.state().selected(), ["speed"], "a click selects alone");
    assert_eq!(changed(&harness), 4);
    click(&mut harness, speed, false);
    assert_eq!(changed(&harness), 4, "a click that leaves the selection as it was changes nothing");

    let empty = harness.state().canvas.to_screen(pos2(900.0, 600.0));
    click(&mut harness, empty, false);
    assert!(harness.state().selected().is_empty(), "a click on nothing clears");
    assert_eq!(changed(&harness), 5);
    click(&mut harness, empty, false);
    assert_eq!(changed(&harness), 5, "and clearing nothing changes nothing");

    // A box round clip and speed, from empty canvas, takes the nodes wholly inside it; blend, half in, stays out.
    let (from, to) = (
        harness.state().canvas.to_screen(pos2(-12.0, -12.0)),
        harness.state().canvas.to_screen(pos2(300.0, 200.0)),
    );
    drag(&mut harness, from, to, false);
    assert_eq!(harness.state().selected(), ["clip", "speed"]);
    let (from, to) = (
        harness.state().canvas.to_screen(pos2(500.0, 20.0)),
        harness.state().canvas.to_screen(pos2(720.0, 140.0)),
    );
    drag(&mut harness, from, to, true);
    assert_eq!(harness.state().selected(), ["clip", "out", "speed"], "shift-box adds");
    drag(&mut harness, from, to, false);
    assert_eq!(harness.state().selected(), ["out"], "a box replaces");
    assert_eq!(changed(&harness), 8);
    assert!(harness.state().doubled.is_empty() && harness.state().clicked.is_empty());

    let host = harness.state();
    assert_eq!(
        (host.graph.text(), host.layout.text()),
        (graph.as_str(), layout.as_str()),
        "selecting edits nothing"
    );
    assert_eq!(host.steps(), (0, 0), "and makes no step of undo");
    assert!(host.handed.is_empty(), "{:?}", host.handed);
}

#[test]
fn a_drag_moves_the_selection_as_one_step_of_the_layout() {
    let mut harness = harness();
    let layout = harness.state().layout.text().to_owned();
    let graph = harness.state().graph.text().to_owned();
    let clip = harness.state().title("clip");
    click(&mut harness, clip, false);
    let other = harness.state().title("other");
    click(&mut harness, other, true);
    assert_eq!(harness.state().selected(), ["clip", "other"]);

    // Held over ten frames: nothing lands until it's let go.
    let to = clip + vec2(100.4, 40.0);
    hold(&mut harness, clip, to, false);
    assert!(harness.state().canvas.is_dragging());
    assert_eq!(harness.state().layout.text(), layout, "a held drag writes nothing");
    let_go(&mut harness, to);

    let host = harness.state();
    assert_eq!(host.handed, [(Vec::new(), true)], "one edit for the whole drag");
    assert_eq!(host.place("clip"), Some([100.0, 40.0]), "on whole canvas units");
    assert_eq!(
        host.place("other"),
        Some([UNPLACED.x + 100.0, UNPLACED.y + 40.0]),
        "a node the layout didn't place gains a place"
    );
    assert_eq!(host.place("blend"), Some([260.0, 20.0]), "what isn't selected stays");
    assert_eq!(host.graph.text(), graph, "a move is the layout's alone");
    assert_eq!(host.steps(), (0, 1), "one step of undo");
    assert_eq!(host.selected(), ["clip", "other"], "the selection goes with it");

    let host = harness.state_mut();
    assert!(host.layout.undo());
    assert_eq!(host.layout.text(), layout, "undo takes the whole drag back");
    assert!(!host.layout.undo(), "and it was one step");
    harness.run_steps(2);
    assert_eq!(harness.state().selected(), ["clip", "other"], "undo leaves the selection");

    // Dragging a node that isn't selected takes it alone.
    let blend = harness.state().title("blend");
    drag(&mut harness, blend, blend + vec2(0.0, 30.0), false);
    assert_eq!(harness.state().selected(), ["blend"]);
    assert_eq!(harness.state().place("blend"), Some([260.0, 50.0]));
    assert_eq!(harness.state().steps(), (0, 1));

    // Let go where it was pressed, however far it went between, it's no edit.
    let blend = harness.state().title("blend");
    hold(&mut harness, blend, blend + vec2(80.0, 0.0), false);
    harness.hover_at(blend);
    let_go(&mut harness, blend);
    assert_eq!(harness.state().place("blend"), Some([260.0, 50.0]));
    assert_eq!(harness.state().steps(), (0, 1));

    // Escape lets go with no edit.
    hold(&mut harness, blend, blend + vec2(80.0, 0.0), false);
    harness.key_press(Key::Escape);
    let_go(&mut harness, blend + vec2(80.0, 0.0));
    assert_eq!(harness.state().place("blend"), Some([260.0, 50.0]), "Escape lets go with no edit");
    assert_eq!(harness.state().steps(), (0, 1));
}

#[test]
fn a_wire_connects_a_pair_the_graph_takes_as_one_step() {
    let mut harness = harness();
    let graph = harness.state().graph.text().to_owned();
    let (from, to) =
        (harness.state().port("speed", Side::Output, 0), harness.state().port("blend", Side::Input, 2));
    hold(&mut harness, from, to, false);
    assert_eq!(harness.state().canvas.refusal(), None);
    assert_eq!(harness.state().graph.text(), graph, "a held wire writes nothing");
    let_go(&mut harness, to);
    let host = harness.state();
    assert_eq!(host.wires(), [("clip", 0, "blend", 0), ("blend", 0, "out", 0), ("speed", 0, "blend", 2)]);
    assert_eq!(host.steps(), (1, 0), "one step, of the graph alone");

    // From an input to an output is the same wire.
    let (from, to) =
        (harness.state().port("blend", Side::Input, 1), harness.state().port("other", Side::Output, 0));
    drag(&mut harness, from, to, false);
    assert_eq!(harness.state().wires()[3], ("other", 0, "blend", 1));
    assert_eq!(harness.state().steps(), (2, 0));

    let host = harness.state_mut();
    assert!(host.graph.undo() && host.graph.undo());
    assert_eq!(host.graph.text(), graph, "undo takes each wire back");
}

#[test]
fn a_pair_the_graph_refuses_shows_its_reason_and_wires_nothing() {
    let mut harness = harness();
    let graph = harness.state().graph.text().to_owned();
    for (from, to, why) in [
        (("other", 0), ("blend", 2), "`pose` carries a pose, and `weight` takes a float"),
        (("other", 0), ("blend", 0), "`a` of `blend` has a wire already"),
        (("blend", 0), ("blend", 1), "a node can't feed itself"),
        (("clip", 0), ("blend", 1), "`pose` of `clip` feeds a wire already"),
    ] {
        let (start, end) = (
            harness.state().port(from.0, Side::Output, from.1),
            harness.state().port(to.0, Side::Input, to.1),
        );
        hold(&mut harness, start, end, false);
        assert_eq!(harness.state().canvas.refusal(), Some(why), "held over {to:?}");
        let_go(&mut harness, end);
        assert_eq!(harness.state().canvas.refusal(), None);
        assert_eq!(harness.state().graph.text(), graph, "a refused pair isn't wired");
    }
    // Over nothing there's no reason to show, and letting go there wires nothing.
    let start = harness.state().port("other", Side::Output, 0);
    let nowhere = harness.state().canvas.to_screen(pos2(900.0, 600.0));
    drag(&mut harness, start, nowhere, false);
    assert_eq!(harness.state().graph.text(), graph);
    assert_eq!(harness.state().steps(), (0, 0));
    assert!(harness.state().handed.is_empty(), "{:?}", harness.state().handed);
}

#[test]
fn a_wire_pulled_off_an_input_disconnects_or_moves_as_one_step() {
    let mut harness = harness();
    let graph = harness.state().graph.text().to_owned();

    // Off `out`, onto nothing: disconnected.
    let start = harness.state().port("out", Side::Input, 0);
    let nowhere = harness.state().canvas.to_screen(pos2(900.0, 600.0));
    drag(&mut harness, start, nowhere, false);
    assert_eq!(harness.state().wires(), [("clip", 0, "blend", 0)]);
    assert_eq!(harness.state().steps(), (1, 0));
    assert!(harness.state_mut().graph.undo());
    assert_eq!(harness.state().graph.text(), graph, "undo puts it back");
    harness.run_steps(1);

    // Off blend's `a`, onto its `b`: a disconnect and a connect, one step.
    let (from, to) =
        (harness.state().port("blend", Side::Input, 0), harness.state().port("blend", Side::Input, 1));
    drag(&mut harness, from, to, false);
    let host = harness.state();
    assert_eq!(host.wires(), [("blend", 0, "out", 0), ("clip", 0, "blend", 1)]);
    assert_eq!(
        host.handed.last().map(|(edits, _)| edits.len()),
        Some(2),
        "a disconnect and a connect in one output: {:?}",
        host.handed
    );
    assert_eq!(
        host.steps(),
        (1, 0),
        "one step for the two (the undone disconnect's redo went with the edit)"
    );
    let host = harness.state_mut();
    assert!(host.graph.undo());
    assert!(!host.graph.undo(), "and it was one step");
    assert_eq!(harness.state().graph.text(), graph);
    harness.run_steps(1);

    // Pulled off and let go back on its own input, it's no edit.
    let from = harness.state().port("out", Side::Input, 0);
    hold(&mut harness, from, from + vec2(80.0, 50.0), false);
    harness.hover_at(from);
    let_go(&mut harness, from);
    assert_eq!(harness.state().graph.text(), graph);
    assert_eq!(harness.state().handed.len(), 2, "{:?}", harness.state().handed);
}

#[test]
fn zoom_and_pan_keep_the_point_under_the_pointer() {
    let mut harness = harness();
    let pointer = pos2(640.0, 310.0);
    harness.hover_at(pointer);
    harness.run_steps(1);
    let under = harness.state().canvas.to_canvas(pointer);
    for factor in [1.6, 0.5, 0.3, 30.0] {
        harness.event(Event::Zoom(factor));
        harness.run_steps(1);
        let canvas = &harness.state().canvas;
        assert!(canvas.to_canvas(pointer).distance(under) < 1e-2, "zoomed by {factor}: {:?}", canvas.view());
    }
    assert_eq!(harness.state().canvas.view().zoom, ZOOM_MAX, "within bounds");

    // A middle-button drag takes the canvas with it.
    let to = pointer + vec2(-150.0, 95.0);
    harness.event(Event::PointerButton {
        pos: pointer,
        button: PointerButton::Middle,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    for part in 1..=6 {
        harness.hover_at(pointer.lerp(to, part as f32 / 6.0));
    }
    harness.event(Event::PointerButton {
        pos: to,
        button: PointerButton::Middle,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_steps(2);
    let canvas = &harness.state().canvas;
    assert!(
        canvas.to_canvas(to).distance(under) < 1e-2,
        "{:?} under {to:?}, not {under:?}",
        canvas.to_canvas(to)
    );
    assert!(canvas.selection().is_empty() && !canvas.is_dragging(), "panning selects nothing");
    assert_eq!(harness.state().steps(), (0, 0));
}

#[test]
fn a_press_is_taken_where_it_was_pressed_though_the_pointer_moved_on_in_the_same_frame() {
    let mut harness = harness();
    let (from, to) =
        (harness.state().port("speed", Side::Output, 0), harness.state().port("blend", Side::Input, 2));
    harness.hover_at(from);
    harness.run_steps(1);
    // A window hands egui the press and the moves after it in one pass: by the frame's end the pointer is on
    // empty canvas, and a press tested there would start a box.
    let gone = from + vec2(40.0, 0.0);
    let events = &mut harness.input_mut().events;
    events.push(Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    events.push(Event::PointerMoved(gone));
    harness.run_steps(1);
    for part in 1..=10 {
        harness.hover_at(gone.lerp(to, part as f32 / 10.0));
    }
    harness.run_steps(1);
    assert!(harness.state().canvas.is_dragging());
    let_go(&mut harness, to);
    assert_eq!(harness.state().wires()[2], ("speed", 0, "blend", 2));
    assert_eq!(harness.state().steps(), (1, 0));
}

#[test]
fn a_button_the_window_let_go_of_lets_go_of_the_gesture_with_no_edit() {
    let mut harness = harness();
    let (graph, layout) = (harness.state().graph.text().to_owned(), harness.state().layout.text().to_owned());
    // What `window.rs` does when focus goes with a button down: egui never hears the release.
    let lose_focus = |harness: &mut Harness<'static, Host>| {
        harness
            .ctx
            .input_mut_for(egui::ViewportId::ROOT, |input| input.pointer = egui::PointerState::default());
        harness.ctx.stop_dragging();
    };
    let clip = harness.state().title("clip");
    let wires =
        (harness.state().port("speed", Side::Output, 0), harness.state().port("blend", Side::Input, 2));
    for (from, to) in [(clip, clip + vec2(100.0, 40.0)), wires] {
        hold(&mut harness, from, to, false);
        assert!(harness.state().canvas.is_dragging());
        lose_focus(&mut harness);
        harness.hover_at(to + vec2(20.0, 0.0));
        harness.run_steps(1);
        assert!(!harness.state().canvas.is_dragging(), "a frame with the button up lets go");
        // A release that comes later, wherever the pointer is then, lands nothing either.
        let_go(&mut harness, to);
    }
    let host = harness.state();
    assert_eq!((host.graph.text(), host.layout.text()), (graph.as_str(), layout.as_str()));
    assert_eq!(host.steps(), (0, 0));
    assert!(host.handed.is_empty(), "{:?}", host.handed);
}

#[test]
fn below_the_zoom_ports_are_drawn_at_a_press_by_a_port_takes_its_node() {
    let mut harness = harness();
    let graph = harness.state().graph.text().to_owned();
    let zoom = 0.25;
    assert!(zoom < PORT_ZOOM);
    look(&mut harness, pos2(-100.0, -100.0), zoom);
    // Four canvas units inside speed's output: well within a port's reach, were ports drawn.
    let host = harness.state();
    let from = host.canvas.to_screen(port_point(host.corner("speed"), Side::Output, 0) - vec2(4.0, 0.0));
    let to = host.port("blend", Side::Input, 2);
    drag(&mut harness, from, to, false);
    let host = harness.state();
    assert_eq!(host.graph.text(), graph, "no wire from a port that isn't drawn");
    assert_eq!(host.selected(), ["speed"]);
    assert_ne!(host.place("speed"), Some([0.0, 120.0]), "the node moved");
    assert_eq!(host.steps(), (0, 1));
}

#[test]
fn a_wire_ends_only_on_a_port_inside_the_pane() {
    let mut harness = harness();
    let graph = harness.state().graph.text().to_owned();
    // Speed's output, at canvas x 168, sits 62 points left of the pane; blend's inputs, at 260, are inside it.
    let origin = pos2(230.0, 0.0);
    look(&mut harness, origin, 1.0);
    let (from, to) =
        (harness.state().port("blend", Side::Input, 2), harness.state().port("speed", Side::Output, 0));
    assert!(to.x < harness.state().canvas.to_screen(origin).x, "beyond the pane's left edge");
    drag(&mut harness, from, to, false);
    assert_eq!(harness.state().graph.text(), graph, "a port beyond the pane takes no wire");
    assert!(harness.state().handed.is_empty(), "{:?}", harness.state().handed);

    // In the pane, the same pair wires.
    look(&mut harness, pos2(100.0, 0.0), 1.0);
    let (from, to) =
        (harness.state().port("blend", Side::Input, 2), harness.state().port("speed", Side::Output, 0));
    drag(&mut harness, from, to, false);
    assert_eq!(harness.state().wires()[2], ("speed", 0, "blend", 2));
    assert_eq!(harness.state().steps(), (1, 0));
}

#[test]
fn a_wire_held_while_the_graph_changes_is_checked_again() {
    let mut harness = harness();
    let graph = harness.state().graph.text().to_owned();
    let nowhere = harness.state().canvas.to_screen(pos2(900.0, 600.0));
    let wire = |harness: &mut Harness<'static, Host>| {
        let (from, to) =
            (harness.state().port("speed", Side::Output, 0), harness.state().port("blend", Side::Input, 2));
        drag(harness, from, to, false);
        assert_eq!(harness.state().wires()[2], ("speed", 0, "blend", 2));
        harness.state().port("blend", Side::Input, 2)
    };

    // Pulled off blend's weight, and an undo takes that wire away under it: letting go lands nothing.
    let weight = wire(&mut harness);
    hold(&mut harness, weight, nowhere, false);
    assert!(harness.state_mut().graph.undo());
    harness.hover_at(nowhere + vec2(5.0, 0.0));
    harness.run_steps(1);
    assert!(!harness.state().canvas.is_dragging(), "the wire it held is gone");
    let_go(&mut harness, nowhere);
    assert_eq!(harness.state().graph.text(), graph);
    assert_eq!(harness.state().handed.len(), 1, "{:?}", harness.state().handed);

    // Pulled off again, and an edit takes out the wire before it, so it's the graph's second now: the
    // disconnect names it by its key at the frame's revision.
    let weight = wire(&mut harness);
    hold(&mut harness, weight, nowhere, false);
    harness.state_mut().graph.remove("Unwire", &path("wires[0]")).expect("a wire comes out");
    harness.hover_at(nowhere + vec2(5.0, 0.0));
    harness.run_steps(1);
    assert!(harness.state().canvas.is_dragging(), "the wire it held is still there");
    let_go(&mut harness, nowhere);
    let host = harness.state();
    assert_eq!(host.wires(), [("blend", 0, "out", 0)]);
    assert_eq!(host.handed.last(), Some(&(vec![GraphEdit::Disconnect(WireKey(1))], false)));
}

#[test]
fn a_click_selects_a_wire_and_the_panes_delete_disconnects_the_selected_as_one_step() {
    let mut harness = harness();
    let graph = harness.state().graph.text().to_owned();
    // A wire's curve passes halfway between its ends.
    let middle = |harness: &Harness<'static, Host>, from: &str, to: &str| {
        let host = harness.state();
        host.port(from, Side::Output, 0).lerp(host.port(to, Side::Input, 0), 0.5)
    };
    let selected =
        |harness: &Harness<'static, Host>| harness.state().canvas.selected_wires().collect::<Vec<_>>();
    let first = middle(&harness, "clip", "blend");
    click(&mut harness, first, false);
    assert_eq!(selected(&harness), [WireKey(0)]);
    assert_eq!((harness.state().clicked.as_slice(), harness.state().changed), ([WireKey(0)].as_slice(), 1));
    click(&mut harness, first, false);
    assert_eq!(harness.state().changed, 1, "a click on the lone selected wire changes nothing");
    let second = middle(&harness, "blend", "out");
    click(&mut harness, second, true);
    assert_eq!(selected(&harness), [WireKey(0), WireKey(1)], "shift-click adds");
    click(&mut harness, second, true);
    assert_eq!(selected(&harness), [WireKey(0)], "shift-click takes away");
    assert_eq!(
        harness.state().clicked,
        [WireKey(0), WireKey(0), WireKey(1)],
        "a click reports a wire it leaves selected, and a Shift-click that takes it away reports nothing"
    );
    click(&mut harness, second, true);
    assert_eq!(harness.state().changed, 4);
    assert_eq!(harness.state().steps(), (0, 0), "selecting a wire is no step");
    assert!(!harness.ctx.egui_wants_keyboard_input(), "a click on a wire leaves the keyboard to the editor");

    // The canvas reads no Delete of its own: the key is the editor's command, which the pane carries out.
    harness.key_press(Key::Delete);
    harness.run_steps(1);
    assert!(harness.state().handed.is_empty());
    harness.state_mut().delete();
    harness.run_steps(1);
    let host = harness.state();
    assert!(host.wires().is_empty());
    assert_eq!(
        host.handed,
        [(vec![GraphEdit::Disconnect(WireKey(1)), GraphEdit::Disconnect(WireKey(0))], false)],
        "selected first to last, given back latest in the graph first, so a graph keyed by place takes them \
         out one after another"
    );
    assert_eq!(host.steps(), (1, 0), "one step for the two");
    assert!(selected(&harness).is_empty());
    harness.state_mut().delete();
    assert_eq!(harness.state().handed.len(), 1, "with no wire selected, there's nothing to delete");
    assert!(harness.state_mut().graph.undo());
    assert_eq!(harness.state().graph.text(), graph, "undo puts both back");
    harness.run_steps(1);

    // A node clicked selects it alone, wires and all.
    click(&mut harness, first, false);
    let clip = harness.state().title("clip");
    click(&mut harness, clip, false);
    assert!(selected(&harness).is_empty());
    assert_eq!(harness.state().selected(), ["clip"]);
    assert!(!harness.ctx.egui_wants_keyboard_input(), "nor does a click on a node take the keyboard");
    harness.state_mut().delete();
    assert_eq!(harness.state().handed.len(), 1, "the canvas deletes no node");
}

#[test]
fn a_double_click_on_a_node_is_said() {
    let mut harness = harness();
    let clip = harness.state().title("clip");
    tap(&mut harness, clip);
    assert!(harness.state().doubled.is_empty(), "one click is no double-click");
    tap(&mut harness, clip);
    assert_eq!(harness.state().doubled, [key_of("clip")]);
    assert_eq!(harness.state().selected(), ["clip"]);
    // Once the double-click has passed, on empty canvas, it's said of nothing.
    harness.run_steps(4);
    let empty = harness.state().canvas.to_screen(pos2(900.0, 600.0));
    tap(&mut harness, empty);
    tap(&mut harness, empty);
    assert_eq!(harness.state().doubled.len(), 1);
    assert_eq!(harness.state().steps(), (0, 0));
    assert!(harness.state().handed.is_empty());
}

#[test]
fn a_drag_back_to_where_it_began_is_no_edit_off_whole_units() {
    let mut harness = harness();
    harness.state_mut().layout.set_text("Place", &path("nodes[0].at[0]"), "0.4").expect("a place");
    harness.run_steps(1);
    let steps = harness.state().steps();
    let clip = harness.state().title("clip");
    hold(&mut harness, clip, clip + vec2(80.0, 0.0), false);
    harness.hover_at(clip);
    let_go(&mut harness, clip);
    assert_eq!(harness.state().place("clip"), Some([0.4, 0.0]), "not brought onto a whole unit");
    assert_eq!(harness.state().steps(), steps);
    assert!(harness.state().handed.is_empty(), "{:?}", harness.state().handed);
}

#[test]
fn a_view_with_no_zoom_is_refused_and_one_too_far_is_brought_within_bounds() {
    let mut canvas = Canvas::new();
    let start = canvas.view();
    for zoom in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(!canvas.set_view(View { origin: Pos2::ZERO, zoom }), "zoom {zoom}");
    }
    assert!(!canvas.set_view(View { origin: pos2(f32::NAN, 0.0), zoom: 1.0 }));
    assert_eq!(canvas.view(), start, "a refused view leaves the view");
    assert!(canvas.set_view(View { origin: pos2(5.0, 6.0), zoom: 100.0 }));
    assert_eq!(canvas.view(), View { origin: pos2(5.0, 6.0), zoom: ZOOM_MAX });
    assert!(canvas.set_view(View { origin: Pos2::ZERO, zoom: 1e-6 }));
    assert_eq!(canvas.view().zoom, ZOOM_MIN);
}

#[test]
fn a_press_beside_the_pane_is_not_the_canvas_s_though_the_pointer_ends_inside_it() {
    let mut harness = harness_beside(Some(200.0));
    let left = harness.state().canvas.to_screen(harness.state().canvas.view().origin).x;
    assert!(left >= 200.0, "the pane begins after the panel, at {left}");
    let (press, inside) = (pos2(left - 10.0, 300.0), pos2(left + 40.0, 300.0));
    let events = &mut harness.input_mut().events;
    events.push(Event::PointerMoved(press));
    events.push(Event::PointerButton {
        pos: press,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    events.push(Event::PointerMoved(inside));
    harness.run_steps(1);
    for part in 1..=5 {
        harness.hover_at(inside + vec2(30.0 * part as f32, 20.0 * part as f32));
    }
    harness.run_steps(1);
    assert!(!harness.state().canvas.is_dragging(), "no box from beside the pane");
    let_go(&mut harness, inside + vec2(150.0, 100.0));
    let host = harness.state();
    assert_eq!((host.changed, host.steps()), (0, (0, 0)));
    assert!(host.handed.is_empty(), "{:?}", host.handed);
}

#[test]
fn a_press_released_in_the_same_frame_is_tested_where_it_was_pressed() {
    let mut harness = harness();
    // Pressed a unit inside clip's top edge, let go two units above it on empty canvas, within a click's slop.
    let (press, release) = (
        harness.state().canvas.to_screen(pos2(60.0, 1.0)),
        harness.state().canvas.to_screen(pos2(60.0, -1.0)),
    );
    let events = &mut harness.input_mut().events;
    events.push(Event::PointerMoved(press));
    events.push(Event::PointerButton {
        pos: press,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    events.push(Event::PointerMoved(release));
    events.push(Event::PointerButton {
        pos: release,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_steps(1);
    assert_eq!(harness.state().selected(), ["clip"]);
    assert!(!harness.ctx.egui_wants_keyboard_input(), "a click leaves the keyboard to the editor");
}

#[test]
fn a_release_and_a_press_in_one_frame_end_one_click_and_begin_the_next() {
    let mut harness = harness();
    let clip = harness.state().title("clip");
    let button = |pressed| Event::PointerButton {
        pos: clip,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness.input_mut().events.extend([Event::PointerMoved(clip), button(true)]);
    harness.run_steps(1);
    // A slow frame holds the first click's release and the second's press.
    harness.input_mut().events.extend([button(false), button(true)]);
    harness.run_steps(1);
    assert_eq!(harness.state().selected(), ["clip"], "the first click selects");
    harness.input_mut().events.push(button(false));
    harness.run_steps(1);
    assert_eq!(harness.state().doubled, [key_of("clip")], "and the second, taken, makes a double-click");
    assert_eq!(harness.state().steps(), (0, 0));
}

#[test]
fn a_gesture_held_while_the_canvas_was_hidden_lets_go_with_no_edit() {
    let mut harness = harness();
    let layout = harness.state().layout.text().to_owned();
    let clip = harness.state().title("clip");
    let to = clip + vec2(100.0, 40.0);
    hold(&mut harness, clip, to, false);
    assert!(harness.state().canvas.is_dragging());
    // Another tab hides the pane, and the button is let go there.
    harness.state_mut().hidden = true;
    let_go(&mut harness, to);
    // The graph's tab is pressed, and shows the pane in the frame of the release.
    let tab = pos2(600.0, 10.0);
    harness.hover_at(tab);
    harness.drag_at(tab);
    harness.run_steps(1);
    harness.state_mut().hidden = false;
    let_go(&mut harness, tab);
    let host = harness.state();
    assert_eq!(host.layout.text(), layout, "the move lands nothing");
    assert!(host.handed.is_empty(), "{:?}", host.handed);
    assert!(!host.canvas.is_dragging());
}

#[test]
fn a_move_or_a_press_whose_node_goes_under_it_lets_go_with_no_edit() {
    let mut harness = harness();
    let layout = harness.state().layout.text().to_owned();
    // `other` is the graph's fourth node, with no wires: moved with clip, it goes mid-drag, and clip doesn't move.
    let (clip, other) = (harness.state().title("clip"), harness.state().title("other"));
    click(&mut harness, clip, false);
    click(&mut harness, other, true);
    let to = clip + vec2(100.0, 40.0);
    hold(&mut harness, clip, to, false);
    assert!(harness.state().canvas.is_dragging());
    harness.state_mut().graph.remove("Remove", &path("nodes[3]")).expect("a node comes out");
    harness.hover_at(to + vec2(5.0, 0.0));
    harness.run_steps(1);
    assert!(!harness.state().canvas.is_dragging(), "the node it moved is gone");
    let_go(&mut harness, to);
    assert_eq!(harness.state().layout.text(), layout);
    assert!(harness.state().handed.is_empty(), "{:?}", harness.state().handed);
    assert!(harness.state_mut().graph.undo());
    harness.run_steps(1);

    // Pressed, and gone before it's let go: the click selects nothing.
    let empty = harness.state().canvas.to_screen(pos2(900.0, 600.0));
    click(&mut harness, empty, false);
    let changed = harness.state().changed;
    harness.hover_at(other);
    harness.drag_at(other);
    harness.run_steps(1);
    harness.state_mut().graph.remove("Remove", &path("nodes[3]")).expect("a node comes out");
    harness.run_steps(1);
    let_go(&mut harness, other);
    assert_eq!(harness.state().changed, changed, "no node selected, not even for a frame");
    assert!(harness.state_mut().graph.undo());
    harness.run_steps(1);

    // A wire pressed, and an undo takes it away before it's let go: no wire selected.
    let (from, to) =
        (harness.state().port("speed", Side::Output, 0), harness.state().port("blend", Side::Input, 2));
    drag(&mut harness, from, to, false);
    let middle = {
        let host = harness.state();
        host.port("speed", Side::Output, 0).lerp(host.port("blend", Side::Input, 2), 0.5)
    };
    harness.hover_at(middle);
    harness.drag_at(middle);
    harness.run_steps(1);
    assert!(harness.state_mut().graph.undo());
    harness.run_steps(1);
    let changed = harness.state().changed;
    let_go(&mut harness, middle);
    assert_eq!(harness.state().changed, changed, "no wire selected");
    assert!(harness.state().clicked.is_empty());
    assert_eq!(harness.state().canvas.selected_wires().count(), 0);
    assert_eq!(harness.state().handed.len(), 1, "the connect alone: {:?}", harness.state().handed);
}

#[test]
fn the_canvas_never_holds_the_keyboard_not_even_by_tab() {
    let mut harness = harness();
    harness.key_press(Key::Tab);
    harness.run_steps(1);
    assert!(!harness.ctx.egui_wants_keyboard_input(), "the canvas isn't in Tab's cycle");
    let clip = harness.state().title("clip");
    click(&mut harness, clip, false);
    harness.key_press(Key::Tab);
    harness.run_steps(1);
    assert!(!harness.ctx.egui_wants_keyboard_input(), "nor after a click on it");
}

#[test]
fn a_wire_let_go_on_a_port_is_wired_there_though_the_pointer_flicked_on_in_the_same_frame() {
    let mut harness = harness();
    // Pulled off blend's `a`, towards its `b`.
    let (a, b) =
        (harness.state().port("blend", Side::Input, 0), harness.state().port("blend", Side::Input, 1));
    hold(&mut harness, a, a.lerp(b, 0.5) + vec2(-60.0, 0.0), false);
    let events = &mut harness.input_mut().events;
    events.push(Event::PointerMoved(b));
    events.push(Event::PointerButton {
        pos: b,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    events.push(Event::PointerMoved(b + vec2(40.0, 0.0)));
    harness.run_steps(2);
    assert_eq!(
        harness.state().wires(),
        [("blend", 0, "out", 0), ("clip", 0, "blend", 1)],
        "on `b`, where it was let go, not disconnected where the pointer went after"
    );
    assert_eq!(harness.state().steps(), (1, 0));
}

#[test]
fn a_press_a_release_and_a_press_in_one_frame_are_each_taken() {
    let mut harness = harness();
    let (clip, blend) = (harness.state().title("clip"), harness.state().title("blend"));
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::SHIFT,
    };
    harness.input_mut().events.extend([
        Event::ModifiersChanged(Modifiers::SHIFT),
        Event::PointerMoved(clip),
        button(clip, true),
        button(clip, false),
        Event::PointerMoved(blend),
        button(blend, true),
    ]);
    harness.run_steps(1);
    harness.input_mut().events.extend([button(blend, false), Event::ModifiersChanged(Modifiers::NONE)]);
    harness.run_steps(1);
    assert_eq!(harness.state().selected(), ["blend", "clip"], "a Shift-click on each");
    assert!(harness.state().doubled.is_empty(), "two clicks in two places are no double-click");
}

#[test]
fn a_drag_egui_gives_another_widget_lets_the_canvas_s_gesture_go() {
    let mut harness = harness_beside(Some(200.0));
    let clip = harness.state().title("clip");
    click(&mut harness, clip, false);
    let changed = harness.state().changed;
    // Pressed 2 points inside the canvas and moved 20 into the panel in one pass: egui gives the drag to the
    // panel, where the pointer is by the pass's end.
    let left = harness.state().canvas.to_screen(harness.state().canvas.view().origin).x;
    let (press, beside) = (pos2(left + 2.0, 400.0), pos2(left - 18.0, 400.0));
    let events = &mut harness.input_mut().events;
    events.push(Event::PointerMoved(press));
    events.push(Event::PointerButton {
        pos: press,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    events.push(Event::PointerMoved(beside));
    harness.run_steps(1);
    for part in 1..=5 {
        harness.hover_at(beside + vec2(0.0, 20.0 * part as f32));
    }
    harness.run_steps(1);
    assert!(harness.state().beside_dragged, "the panel is dragged");
    assert!(!harness.state().canvas.is_dragging(), "and the canvas lets its box go");
    let_go(&mut harness, beside + vec2(0.0, 100.0));
    let host = harness.state();
    assert_eq!(host.selected(), ["clip"], "a box from there would have cleared it");
    assert_eq!(host.changed, changed);
    assert!(host.handed.is_empty(), "{:?}", host.handed);
}

#[test]
fn a_press_under_a_window_over_the_canvas_is_not_the_canvas_s() {
    let mut harness = harness();
    let clip = harness.state().title("clip");
    harness.state_mut().over = Some(Rect::from_center_size(clip, vec2(60.0, 40.0)));
    harness.run_steps(2);
    tap(&mut harness, clip);
    assert!(harness.state().selected().is_empty(), "the window took the press");
    harness.run_steps(4);
    tap(&mut harness, clip + vec2(60.0, 0.0));
    assert_eq!(harness.state().selected(), ["clip"], "beside the window, clip takes it");
}

#[test]
fn a_button_put_over_the_canvas_in_its_layer_takes_a_click_over_a_node() {
    let mut harness = harness();
    let clip = harness.state().title("clip");
    harness.state_mut().button = Some(Rect::from_center_size(clip, vec2(60.0, 24.0)));
    harness.run_steps(2);
    click(&mut harness, clip, false);
    let host = harness.state();
    assert_eq!(host.button_clicks, 1, "the button took the click");
    assert!(host.selected().is_empty(), "and the node under it wasn't selected");
    assert_eq!(host.changed, 0);
    assert!(host.handed.is_empty(), "{:?}", host.handed);
    // Beside the button, the node takes it.
    click(&mut harness, clip + vec2(50.0, 0.0), false);
    assert_eq!(harness.state().selected(), ["clip"]);
}

#[test]
fn a_shift_double_click_that_takes_a_node_away_is_not_said() {
    let mut harness = harness();
    let clip = harness.state().title("clip");
    harness.input_mut().events.push(Event::ModifiersChanged(Modifiers::SHIFT));
    tap(&mut harness, clip);
    assert_eq!(harness.state().selected(), ["clip"]);
    tap(&mut harness, clip);
    assert!(harness.state().selected().is_empty());
    assert!(harness.state().doubled.is_empty(), "the double-click took it away, so there's nothing to open");
    harness.input_mut().events.push(Event::ModifiersChanged(Modifiers::NONE));
    harness.run_steps(4);
    tap(&mut harness, clip);
    tap(&mut harness, clip);
    assert_eq!(harness.state().doubled, [key_of("clip")], "a plain double-click is");
}

/// A grid of nodes, each with two inputs and an output, wired to its right-hand neighbour and the one below
/// that: built once, so the canvas's own cost is all a frame shows.
struct Lattice {
    nodes: Vec<(NodeKey, String, Pos2)>,
    wires: Vec<Wire>,
}

const PORTS: [Port<'static>; 3] = [
    Port { name: "pose", ty: "pose" },
    Port { name: "weight", ty: "float" },
    Port { name: "pose", ty: "pose" },
];

impl Lattice {
    /// `columns` by `rows` nodes from `origin`, keyed from `first`.
    fn add(&mut self, first: u64, origin: Pos2, columns: usize, rows: usize) {
        let key = |column: usize, row: usize| NodeKey(first + (row * columns + column) as u64);
        for row in 0..rows {
            for column in 0..columns {
                let at = origin + vec2(column as f32 * 240.0, row as f32 * 140.0);
                self.nodes.push((key(column, row), format!("node {row}.{column}"), at));
            }
        }
        for row in 0..rows {
            for column in 0..columns.saturating_sub(1) {
                for (to, input) in [((column + 1, row), 0), ((column + 1, row + 1), 1)] {
                    if to.1 < rows {
                        let key_at = self.wires.len() as u64;
                        self.wires.push(Wire {
                            key: WireKey(key_at),
                            from: PortRef { node: key(column, row), side: Side::Output, index: 0 },
                            to: PortRef { node: key(to.0, to.1), side: Side::Input, index: input },
                            lane: 0,
                        });
                    }
                }
            }
        }
    }

    fn of(parts: &[(u64, Pos2, usize, usize)]) -> Self {
        let mut lattice = Self { nodes: Vec::new(), wires: Vec::new() };
        for &(first, origin, columns, rows) in parts {
            lattice.add(first, origin, columns, rows);
        }
        lattice
    }
}

impl NodeGraph for Lattice {
    fn revision(&self) -> u64 {
        0
    }

    fn node_count(&self) -> usize {
        self.nodes.len()
    }

    fn node(&self, at: usize) -> Node<'_> {
        let (key, title, at) = &self.nodes[at];
        Node { key: *key, title, at: *at, inputs: 2, outputs: 1, ring: None }
    }

    fn port(&self, _: usize, side: Side, index: usize) -> Port<'_> {
        match side {
            Side::Input => PORTS[index],
            Side::Output => PORTS[2],
        }
    }

    fn wire_count(&self) -> usize {
        self.wires.len()
    }

    fn wire(&self, at: usize) -> Wire {
        self.wires[at]
    }

    fn can_connect(&self, _: PortRef, _: PortRef, _: Option<WireKey>) -> Result<(), String> {
        Ok(())
    }
}

const SCREEN: Vec2 = Vec2::new(1600.0, 1000.0);

/// An egui context of [`SCREEN`]'s size drawing `graph` on `canvas`, a frame a call: no window, no accessibility
/// tree, as a real frame's interface pass runs.
struct Rest<'a> {
    context: egui::Context,
    canvas: Canvas,
    graph: &'a dyn NodeGraph,
}

impl<'a> Rest<'a> {
    fn new(graph: &'a dyn NodeGraph, canvas: Canvas) -> Self {
        Self { context: egui::Context::default(), canvas, graph }
    }

    /// One frame with no input: what it drew, what showing the canvas allocated, and how long the interface pass
    /// (egui's whole `run_ui`, its begin and end of pass with the canvas) and then its tessellation took.
    fn frame(&mut self) -> (Drawn, alloc::AllocCounts, [Duration; 2]) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
            ..Default::default()
        };
        let mut drawn = Drawn::default();
        let mut counts = alloc::AllocCounts::default();
        let (canvas, graph) = (&mut self.canvas, self.graph);
        let stopwatch = Stopwatch::start();
        let mut output = self.context.run_ui(input, |ui| {
            let (output, allocated) = alloc::count_in_scope(|| canvas.show(ui, graph));
            drawn = output.drawn;
            counts = allocated;
        });
        let pass = stopwatch.elapsed();
        let stopwatch = Stopwatch::start();
        let primitives = self.context.tessellate(output.shapes, output.pixels_per_point);
        let tessellation = stopwatch.elapsed();
        // The font atlas's deltas have no renderer to go to.
        output.textures_delta.clear();
        assert!(!primitives.is_empty());
        (drawn, counts, [pass, tessellation])
    }
}

/// 500 nodes: a 25 by 20 lattice, 936 wires.
fn five_hundred() -> Lattice {
    Lattice::of(&[(0, Pos2::ZERO, 25, 20)])
}

#[test]
fn a_warm_frame_at_rest_draws_and_allocates_what_a_small_graph_in_the_same_view_does() {
    // The same 4 by 3 in view; the big graph has 488 more nodes and their wires far off the pane.
    let near = (0, Pos2::ZERO, 4, 3);
    let small = Lattice::of(&[near]);
    let big = Lattice::of(&[near, (1_000, pos2(40_000.0, 40_000.0), 61, 8)]);
    assert_eq!(big.nodes.len(), 500);
    let mut rests = [Rest::new(&small, Canvas::new()), Rest::new(&big, Canvas::new())];
    let [small_rest, big_rest] = &mut rests;
    for _ in 0..8 {
        small_rest.frame();
        big_rest.frame();
    }
    let (small_drawn, small_counts, _) = small_rest.frame();
    let (big_drawn, big_counts, _) = big_rest.frame();
    assert_eq!(small_drawn, big_drawn, "culled nodes and wires draw nothing");
    assert_eq!(
        small_drawn,
        Drawn { nodes: 12, wires: 15, ports: 36, labels: 48 },
        "the 12 nodes in view, their 15 wires, 3 ports and 3 port names each and a title"
    );
    if PER_THREAD_COUNTS {
        assert_eq!(
            small_counts, big_counts,
            "a warm frame of 500 nodes allocates what one of 12 does: nothing that grows with the graph"
        );
    }
}

#[test]
#[ignore = "measures a time: an estimate on this machine, in whatever build it's run in (docs/m6-plan.md, T17a's row)"]
fn a_500_node_canvas_draws_at_rest_in_under_2_ms() {
    let graph = five_hundred();
    let looking = |origin: Pos2, zoom: f32| {
        let mut canvas = Canvas::new();
        assert!(canvas.set_view(View { origin, zoom }));
        canvas
    };
    let mut fitted = Canvas::new();
    fitted.frame_all();
    // The worst views first: at 0.3, the least zoom ports are drawn at, nearly the whole lattice is in the pane
    // with its ports; at 0.55, the least zoom text is drawn at, the most titles and port names are.
    let views = [
        ("zoom 0.3", looking(Pos2::ZERO, 0.3)),
        ("zoom 0.55", looking(Pos2::ZERO, 0.55)),
        ("fitted", fitted),
        ("zoom 0.6", looking(pos2(1_000.0, 600.0), 0.6)),
        ("zoom 1", Canvas::new()),
    ];
    let mut report = Vec::new();
    let mut medians = Vec::new();
    for (name, canvas) in views {
        let mut rest = Rest::new(&graph, canvas);
        for _ in 0..30 {
            rest.frame();
        }
        let mut times: [Vec<Duration>; 3] = Default::default();
        let mut drawn = Drawn::default();
        for _ in 0..300 {
            let (frame_drawn, _, [pass, tessellation]) = rest.frame();
            drawn = frame_drawn;
            for (list, took) in times.iter_mut().zip([pass + tessellation, pass, tessellation]) {
                list.push(took);
            }
        }
        let [whole, pass, tessellation] = times.map(|mut list| {
            list.sort_unstable();
            (list[list.len() / 2], list[list.len() * 95 / 100])
        });
        let ms = |took: Duration| took.as_secs_f64() * 1e3;
        report.push(format!(
            "{name}: zoom {:.2}, {drawn:?}, median {:.3} ms (pass {:.3}, tessellation {:.3}), p95 {:.3} ms (pass \
             {:.3}, tessellation {:.3})",
            rest.canvas.view().zoom,
            ms(whole.0),
            ms(pass.0),
            ms(tessellation.0),
            ms(whole.1),
            ms(pass.1),
            ms(tessellation.1)
        ));
        medians.push(whole.0);
    }
    eprintln!("{report:#?}");
    assert!(medians.iter().all(|median| *median < Duration::from_millis(2)), "{report:#?}");
}

const HEROINE: &str = include_str!("../../../content/lookdev/character/character.animgraph.ron");

#[path = "../../../crates/sapphire_body_pose/tests/support/humanoid.rs"]
mod humanoid;

/// The graph pane's view of the heroine's locomotion machine (M6 T17b), as a pane with no layout places it.
fn heroine() -> (AnimGraph, GraphView) {
    let graph = AnimGraph::from_document(HEROINE).expect("the heroine's graph reads");
    let view = GraphView::build(&graph, None, &["locomotion".to_owned()], &[], 1);
    assert_eq!(view.machine(), Some("locomotion"));
    (graph, view)
}

#[test]
fn the_heroines_graph_at_rest_draws_each_node_once_as_t17as_case_does() {
    let (graph, view) = heroine();
    let machine = graph.machines.iter().find(|machine| machine.name == "locomotion").expect("the machine");
    let nodes = u32::try_from(view.node_count()).expect("a count");
    let wires = u32::try_from(machine.transitions.len()).expect("a count");
    assert_eq!(nodes as usize, machine.states.len() + 1, "its states and any state");
    let mut rest = Rest::new(&view, Canvas::new());
    for _ in 0..8 {
        rest.frame();
    }
    let (drawn, counts, _) = rest.frame();
    // Any state has its output; each state an input and an output. A node's labels are its title and its ports'
    // names, as T17a's case; a wire's is its order among its state's.
    let ports = 1 + 2 * (nodes - 1);
    assert_eq!(
        drawn,
        Drawn { nodes, wires, ports, labels: nodes + ports + wires },
        "every node and wire in view"
    );
    // What a warm frame allocates is egui's text, a label at a time, as T17a's 12 nodes in view are drawn: no
    // more a label than they take.
    let small = Lattice::of(&[(0, Pos2::ZERO, 4, 3)]);
    let mut small = Rest::new(&small, Canvas::new());
    for _ in 0..8 {
        small.frame();
    }
    let (small_drawn, small_counts, _) = small.frame();
    if PER_THREAD_COUNTS {
        assert!(
            counts.allocations * u64::from(small_drawn.labels)
                <= small_counts.allocations * u64::from(drawn.labels),
            "a warm frame allocates no more a label than T17a's case: {counts:?} for {drawn:?}, {small_counts:?} \
             for {small_drawn:?}"
        );
    }
}

#[test]
fn reading_the_live_state_allocates_nothing() {
    let (graph, mut view) = heroine();
    let mut resolved = graph.clone();
    resolved.resolve(clip_id);
    let program = resolved.compile_for(Target::COOKED).expect("it compiles");
    let stand_in = humanoid::Humanoid::new(program.clips.iter().map(|clip| clip.id));
    let clips = stand_in.source();
    let mut player = sapphire_anim::GraphPlayer::new(stand_in.bind(&program), stand_in.pose(), 1);
    let mut snapshot = sapphire_anim::GraphSnapshot::default();
    let standing = sapphire_anim::LocomotionInput::default();
    let jumping = sapphire_anim::LocomotionInput { preparing_jump: true, ..standing };
    let mut rings = Vec::new();
    for (tick, locomotion) in [(1.0, standing), (2.0, jumping), (3.0, jumping)] {
        let input = sapphire_anim::GraphInput { ticks: tick, locomotion, ..Default::default() };
        if player.evaluate(&input, clips.as_slice(), 0) {
            player.finish();
        }
        // What the viewport reads each frame (`Scene::graph_snapshot`) and what the pane does with it.
        let ((), counts) = alloc::count_in_scope(|| {
            player.debug_snapshot(&mut snapshot);
            view.show_live(Some(&snapshot));
        });
        if PER_THREAD_COUNTS {
            assert_eq!(counts, alloc::AllocCounts::default(), "tick {tick}");
        }
        rings.push(view.live().and_then(|key| view.state_of(key)).map(str::to_owned));
    }
    assert_eq!(rings[0].as_deref(), Some("ground"));
    assert_eq!(rings[2].as_deref(), Some("jump_prepare"), "{rings:?}");
    assert!(view.fired().is_some(), "the change marks its wire");
}
