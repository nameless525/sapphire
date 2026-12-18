//! The animation graph pane's graph (M6 T17b): a graph v2 document and its layout sidecar as the node canvas
//! reads them ([`GraphView`]), what's live on them from a [`GraphSnapshot`], and the pane's edits, each written
//! through the editor's edit path as the property pane's commands write it.
//!
//! **What the canvas shows** is one part of the graph at a time ([`Scope`]): the layers, bottom first, or one
//! machine, reached by the machines opened to get there, outermost first. A machine shows each state as a node
//! with an input and an output, its "any state" as a node with an output alone, and each transition as a wire
//! from its state (or the any node) to the state it enters, noted with its place among its state's transitions
//! (the first that holds wins, in the machine's order). A node is keyed by its path in the document, as a layout
//! names it and the compiler names a refusal ([`AnimGraph::node_paths`]): the any node by its machine's own path.
//! A node the layout doesn't place goes in a row below those it does, in the document's order.
//!
//! **A transition's identity** on the canvas is its ends and its place among the transitions with the same ends
//! (its [`Wire::lane`]), which an edit elsewhere in the machine leaves as it is: a wire held keeps to its
//! transition across an edit that renumbers the machine's list (the canvas finds it again by both). Of two between
//! one pair, the one that goes first in the list is lane 0. The pane's selection keeps to its transitions by
//! [`TransitionId`] instead. A [`WireKey`] is the transition's place in its machine's list, good for one revision.
//! No ID enters the document, so its format stays as it is.
//!
//! **Edits** are the property pane's own steps, in a set gesture of one step, or in the gesture under way (a
//! script's `Begin … End`): a connect adds a transition at the end of the machine's list (blank, as `AddEntry`
//! makes one) and sets its `from`, `to` and `when`, [`NEW_WHEN`], a condition that never holds, so a new wire
//! changes nothing that plays until its condition is written; a disconnect removes transitions, the latest first;
//! a rewire sets a transition's `to`, keeping its condition and its place; a reorder moves a transition past its
//! state's next or last one (`Document::reorder`); a move sets each node's place in the layout (`nodes[i].at[0]`
//! and `[1]`, or a new place added as `AddEntry` adds one, then its `node` and `at`), making the sidecar first if
//! there is none. The graph and its layout are documents of their own, each with its own history, and no edit
//! here changes both: a move is a step of the layout's, an edit of the wires one of the graph's.

use egui::{Color32, Pos2, Rect, pos2};
use sapphire_anim::GraphSnapshot;
use sapphire_assets::AssetId;
use sapphire_assets::graph::v2::{ANY_STATE, AnimGraph, LayerMotion, Motion};
use sapphire_core::Name;
use sapphire_document::graph_layout::GraphLayout;
use sapphire_document::{DocumentSet, PropertyPath, Step};

use crate::canvas::{Node, NodeGraph, NodeKey, Port, PortRef, Side, Wire, WireKey, WireLook, node_size};

/// The condition a new transition starts with: it never holds, so a connect changes nothing that plays until its
/// condition is written. The compiler takes it.
pub const NEW_WHEN: &str = "false";

/// A live state's ring, a problem's, and the wire of the transition that brought the live state in.
pub const LIVE: Color32 = Color32::from_rgb(120, 210, 140);
pub const PROBLEM: Color32 = Color32::from_rgb(255, 130, 115);
pub const FIRED: Color32 = Color32::from_rgb(245, 200, 90);

/// Where a node the layout doesn't place goes: in a row below those it does, this far apart.
const UNPLACED_STEP: [f32; 2] = [220.0, 120.0];
const UNPLACED_COLUMNS: usize = 4;

/// The part of the graph the pane shows: the machines opened to reach it, outermost first, or none for the
/// layers.
pub type Scope = Vec<String>;

/// A node of the view.
#[derive(Clone, Debug)]
struct ViewNode {
    key: NodeKey,
    /// Its path in the document.
    path: String,
    title: String,
    at: Pos2,
    inputs: usize,
    outputs: usize,
    /// The state it is, by name, in the machine shown; `None` for the any node and for a layer.
    state: Option<String>,
    /// The machine a double-click opens: a machine layer's, or a state's nested one.
    opens: Option<String>,
    /// What's wrong under it, a line each.
    problems: Vec<String>,
}

/// A machine's place in the document: the state of another machine that plays it, for a live state in a
/// nested machine to ring the state that holds it.
#[derive(Clone, Copy, Debug)]
struct Parent {
    machine: Name,
    of: Name,
    state: Name,
}

/// One part of a graph as the canvas reads it: built once a revision of the graph or its layout, never once a
/// frame. Its rings and its fired wire are set each frame from a snapshot ([`Self::show_live`]), which allocates
/// nothing.
#[derive(Clone, Debug)]
pub struct GraphView {
    revision: u64,
    /// The machine shown, or `None` for the layers.
    machine: Option<String>,
    machine_name: Name,
    nodes: Vec<ViewNode>,
    /// Each node's state's name, for a snapshot's names to meet.
    names: Vec<Option<Name>>,
    wires: Vec<Wire>,
    notes: Vec<String>,
    /// Each wire's transition's `from` node and `to` node, by place.
    ends: Vec<(usize, usize)>,
    parents: Vec<Parent>,
    rings: Vec<Option<Color32>>,
    live: Option<usize>,
    fired: Option<usize>,
    /// The machine's start state's node, which a first fit too small for titles centres on.
    focus: Option<usize>,
    /// The places the layout has that the graph doesn't, in the layout's order.
    stale: Vec<String>,
}

/// A node's key: its path, hashed (FNV-1a, so it's the same in every run).
#[must_use]
pub fn key_of(path: &str) -> NodeKey {
    NodeKey(path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    }))
}

/// `list["name"]`, as the compiler, `AnimGraph::node_paths` and so a layout name an entry: with the name as it
/// is, never escaped.
fn named(list: &str, name: &str) -> String {
    format!("{list}[\"{name}\"]")
}

/// A machine's path.
#[must_use]
pub fn machine_path(machine: &str) -> String {
    named("machines", machine)
}

/// A state's path.
#[must_use]
pub fn state_path(machine: &str, state: &str) -> String {
    named(&format!("{}.states", machine_path(machine)), state)
}

/// The path of a machine's list of transitions, built from its steps so any name is the machine's own: where
/// the pane's edits are made.
#[must_use]
pub fn transitions_path(machine: &str) -> PropertyPath {
    PropertyPath::root()
        .join(Step::Field("machines".to_owned()))
        .join(Step::Key(machine.to_owned()))
        .join(Step::Field("transitions".to_owned()))
}

/// Field `field` of the entry at `at` of the list `list`.
fn entry_field(list: &PropertyPath, at: usize, field: &str) -> PropertyPath {
    list.join(Step::Index(at)).join(Step::Field(field.to_owned()))
}

impl GraphView {
    /// The part of `graph` that `scope` reaches, placed by `layout`, with `problems` (each a path in the document
    /// and a message) on the nodes they fall under. A scope through a machine the graph doesn't have, or a state
    /// that doesn't play the next, stops at the last that it reaches: [`Self::machine`] says which.
    #[must_use]
    pub fn build(
        graph: &AnimGraph,
        layout: Option<&GraphLayout>,
        scope: &[String],
        problems: &[(String, String)],
        revision: u64,
    ) -> Self {
        let machine = reached(graph, scope).last().cloned();
        let mut view = Self {
            revision,
            machine_name: Name::new(""),
            machine: machine.clone(),
            nodes: Vec::new(),
            names: Vec::new(),
            wires: Vec::new(),
            notes: Vec::new(),
            ends: Vec::new(),
            parents: parents(graph),
            rings: Vec::new(),
            live: None,
            fired: None,
            focus: None,
            stale: layout
                .map(|layout| layout.stale(graph).into_iter().map(str::to_owned).collect())
                .unwrap_or_default(),
        };
        match machine.as_deref().and_then(|name| graph.machines.iter().find(|machine| machine.name == name)) {
            None => view.layers(graph),
            Some(shown) => {
                view.machine_name = Name::intern(&shown.name);
                view.machine_nodes(graph, &shown.name);
            }
        }
        view.place(layout);
        for (path, message) in problems {
            if let Some(at) = view.node_under(graph, path) {
                view.nodes[at].problems.push(message.clone());
            }
        }
        view.names = view.nodes.iter().map(|node| node.state.as_deref().map(Name::intern)).collect();
        view.rings = vec![None; view.nodes.len()];
        view.show_live(None);
        view
    }

    fn layers(&mut self, graph: &AnimGraph) {
        for layer in &graph.layers {
            let (what, opens) = match &layer.plays {
                LayerMotion::Machine(playing) => {
                    (format!("machine {}", playing.machine), Some(playing.machine.clone()))
                }
                LayerMotion::Combat(_) => ("the moves".to_owned(), None),
                LayerMotion::Additive(_) => ("additive".to_owned(), None),
                LayerMotion::Reactions(_) => ("reactions".to_owned(), None),
            };
            let path = named("layers", &layer.name);
            self.nodes.push(ViewNode {
                key: key_of(&path),
                path,
                title: format!("{}: {what}", layer.name),
                at: Pos2::ZERO,
                inputs: 0,
                outputs: 0,
                state: None,
                opens,
                problems: Vec::new(),
            });
        }
    }

    fn machine_nodes(&mut self, graph: &AnimGraph, name: &str) {
        let Some(machine) = graph.machines.iter().find(|machine| machine.name == name) else { return };
        let path = machine_path(name);
        self.nodes.push(ViewNode {
            key: key_of(&path),
            path,
            title: "Any state".to_owned(),
            at: Pos2::ZERO,
            inputs: 0,
            outputs: 1,
            state: None,
            opens: None,
            problems: Vec::new(),
        });
        for state in &machine.states {
            let path = state_path(name, &state.name);
            if state.name == machine.start {
                self.focus = Some(self.nodes.len());
            }
            let start = if state.name == machine.start { " (start)" } else { "" };
            let (what, opens) = match &state.plays {
                Motion::Machine(nested) => (format!(": machine {nested}"), Some(nested.clone())),
                Motion::Blend1D(_) => (": 1D blend".to_owned(), None),
                Motion::Blend2D(_) => (": 2D blend".to_owned(), None),
                _ => (String::new(), None),
            };
            self.nodes.push(ViewNode {
                key: key_of(&path),
                path,
                title: format!("{}{start}{what}", state.name),
                at: Pos2::ZERO,
                inputs: 1,
                outputs: 1,
                state: Some(state.name.clone()),
                opens,
                problems: Vec::new(),
            });
        }
        let node_of = |state: &str| {
            if state == ANY_STATE {
                Some(0)
            } else {
                machine.states.iter().position(|each| each.name == state).map(|at| at + 1)
            }
        };
        for (place, transition) in machine.transitions.iter().enumerate() {
            let (Some(from), Some(to)) = (node_of(&transition.from), node_of(&transition.to)) else {
                continue;
            };
            if to == 0 {
                continue;
            }
            let lane = self.ends.iter().filter(|&&ends| ends == (from, to)).count() as u32;
            let rank =
                machine.transitions[..place].iter().filter(|earlier| earlier.from == transition.from).count();
            self.wires.push(Wire {
                key: WireKey(place as u64),
                from: PortRef { node: self.nodes[from].key, side: Side::Output, index: 0 },
                to: PortRef { node: self.nodes[to].key, side: Side::Input, index: 0 },
                lane,
            });
            self.ends.push((from, to));
            self.notes.push((rank + 1).to_string());
        }
    }

    /// Places each node where the layout says, and the rest in a row below those.
    fn place(&mut self, layout: Option<&GraphLayout>) {
        let mut below = f32::MIN;
        let mut unplaced = Vec::new();
        for (at, node) in self.nodes.iter_mut().enumerate() {
            match layout.and_then(|layout| layout.place(&node.path)) {
                Some([x, y]) if x.is_finite() && y.is_finite() => {
                    node.at = pos2(x, y);
                    below = below.max(y + node_size(node.inputs, node.outputs).y);
                }
                _ => unplaced.push(at),
            }
        }
        let top = if below == f32::MIN { 0.0 } else { below + UNPLACED_STEP[1] * 0.5 };
        for (count, at) in unplaced.into_iter().enumerate() {
            let (column, row) = (count % UNPLACED_COLUMNS, count / UNPLACED_COLUMNS);
            self.nodes[at].at = pos2(column as f32 * UNPLACED_STEP[0], top + row as f32 * UNPLACED_STEP[1]);
        }
    }

    /// The node a problem at `path` falls under: a transition's by its `from`, or, when that names no state (a
    /// typo the compiler refuses, whose wire isn't drawn), by its `to`, or else the machine's any node; anything
    /// else by the longest node path that leads to it.
    fn node_under(&self, graph: &AnimGraph, path: &str) -> Option<usize> {
        if let Some(machine) = &self.machine {
            let list = format!("{}.transitions", machine_path(machine));
            if let Some(rest) = path.strip_prefix(&format!("{list}[")) {
                let place: usize = rest.split(']').next()?.parse().ok()?;
                let transition =
                    graph.machines.iter().find(|each| &each.name == machine)?.transitions.get(place)?;
                let node = |state: &str| {
                    let at =
                        if state == ANY_STATE { machine_path(machine) } else { state_path(machine, state) };
                    self.nodes.iter().position(|each| each.path == at)
                };
                return node(&transition.from).or_else(|| node(&transition.to)).or_else(|| node(ANY_STATE));
            }
        }
        let under = |node: &str| {
            path == node
                || path.strip_prefix(node).is_some_and(|rest| rest.starts_with('.') || rest.starts_with('['))
        };
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| under(&node.path))
            .max_by_key(|(_, node)| node.path.len())
            .map(|(at, _)| at)
    }

    /// The machine shown, or `None` for the layers.
    #[must_use]
    pub fn machine(&self) -> Option<&str> {
        self.machine.as_deref()
    }

    /// The places the layout has for nodes the graph doesn't, in the layout's order.
    #[must_use]
    pub fn stale(&self) -> &[String] {
        &self.stale
    }

    /// The path of the node keyed `key`.
    #[must_use]
    pub fn path_of(&self, key: NodeKey) -> Option<&str> {
        self.nodes.iter().find(|node| node.key == key).map(|node| node.path.as_str())
    }

    /// The node at `path`, or the one a field at `path` falls under: where a problem's row goes.
    #[must_use]
    pub fn node_at_path(&self, graph: &AnimGraph, path: &str) -> Option<NodeKey> {
        self.node_under(graph, path).map(|at| self.nodes[at].key)
    }

    /// The state of the node keyed `key`, by name, in the machine shown.
    #[must_use]
    pub fn state_of(&self, key: NodeKey) -> Option<&str> {
        self.nodes.iter().find(|node| node.key == key)?.state.as_deref()
    }

    /// The name a transition from the node keyed `key` gives its `from`: its state's, or `*` for the any node.
    #[must_use]
    pub fn from_name(&self, key: NodeKey) -> Option<&str> {
        let node = self.nodes.iter().find(|node| node.key == key)?;
        match &node.state {
            Some(state) => Some(state),
            None => (node.outputs == 1).then_some(ANY_STATE),
        }
    }

    /// The machine a double-click on the node keyed `key` opens.
    #[must_use]
    pub fn opens(&self, key: NodeKey) -> Option<&str> {
        self.nodes.iter().find(|node| node.key == key)?.opens.as_deref()
    }

    /// What's wrong under the node keyed `key`, a line each.
    #[must_use]
    pub fn problems_of(&self, key: NodeKey) -> &[String] {
        self.nodes.iter().find(|node| node.key == key).map_or(&[], |node| &node.problems)
    }

    /// Where each node is drawn, by key: the layout's place, or the one the pane gave it.
    pub fn places(&self) -> impl Iterator<Item = (NodeKey, &str, Pos2)> + '_ {
        self.nodes.iter().map(|node| (node.key, node.path.as_str(), node.at))
    }

    /// The node ringed live, by key, as of the last [`Self::show_live`].
    #[must_use]
    pub fn live(&self) -> Option<NodeKey> {
        self.live.map(|at| self.nodes[at].key)
    }

    /// The transition whose wire shows it fired, by its place in the machine's list.
    #[must_use]
    pub fn fired(&self) -> Option<usize> {
        self.fired.map(|at| self.wires[at].key.0 as usize)
    }

    /// The canvas's bounds of the nodes, for the plot to sit beside.
    #[must_use]
    pub fn bounds(&self) -> Option<Rect> {
        self.nodes
            .iter()
            .map(|node| Rect::from_min_size(node.at, node_size(node.inputs, node.outputs)))
            .reduce(Rect::union)
    }

    /// Rings the state the machine shown is in, by `snapshot` (each machine layer's leaf state, walked up to the
    /// machine shown through the states that play nested machines), and marks the wire of the transition that
    /// brought it in when the ringed state changes: the first, in the machine's order, from the state before or
    /// any state to this one. `None` rings what's wrong alone. Allocates nothing.
    pub fn show_live(&mut self, snapshot: Option<&GraphSnapshot>) {
        for (ring, node) in self.rings.iter_mut().zip(&self.nodes) {
            *ring = (!node.problems.is_empty()).then_some(PROBLEM);
        }
        let live = snapshot.and_then(|snapshot| {
            snapshot.layers().iter().find_map(|trace| self.shown_state(trace.machine, trace.state))
        });
        if live != self.live {
            self.fired = match (self.live, live) {
                (Some(before), Some(now)) => (0..self.ends.len()).find(|&wire| {
                    let (from, to) = self.ends[wire];
                    to == now && (from == before || from == 0)
                }),
                _ => None,
            };
            self.live = live;
        }
        if let Some(at) = self.live {
            self.rings[at] = Some(LIVE);
        }
    }

    /// The node of the machine shown that a layer in `state` of `machine` is in: that state, or the state that
    /// plays its machine, and so on up.
    fn shown_state(&self, mut machine: Name, mut state: Name) -> Option<usize> {
        self.machine.as_ref()?;
        for _ in 0..=self.parents.len() {
            if machine == self.machine_name {
                return self.names.iter().position(|name| *name == Some(state));
            }
            let parent = self.parents.iter().find(|parent| parent.machine == machine)?;
            (machine, state) = (parent.of, parent.state);
        }
        None
    }
}

/// The machines `scope` reaches in `graph`, in order: each one a machine layer plays (the first) or a state of the
/// one before plays. A scope through what isn't one stops at the last that is.
#[must_use]
pub fn reached(graph: &AnimGraph, scope: &[String]) -> Vec<String> {
    let mut reached: Vec<String> = Vec::new();
    for name in scope {
        let ok = match reached.last() {
            None => graph.layers.iter().any(
                |layer| matches!(&layer.plays, LayerMotion::Machine(playing) if &playing.machine == name),
            ),
            Some(outer) => {
                graph.machines.iter().find(|machine| &machine.name == outer).is_some_and(|machine| {
                    machine
                        .states
                        .iter()
                        .any(|state| matches!(&state.plays, Motion::Machine(nested) if nested == name))
                })
            }
        };
        if !ok || !graph.machines.iter().any(|machine| &machine.name == name) {
            break;
        }
        reached.push(name.clone());
    }
    reached
}

/// Each nested machine and the state that plays it.
fn parents(graph: &AnimGraph) -> Vec<Parent> {
    graph
        .machines
        .iter()
        .flat_map(|machine| {
            machine.states.iter().filter_map(|state| match &state.plays {
                Motion::Machine(nested) => Some(Parent {
                    machine: Name::intern(nested),
                    of: Name::intern(&machine.name),
                    state: Name::intern(&state.name),
                }),
                _ => None,
            })
        })
        .collect()
}

impl NodeGraph for GraphView {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn node_count(&self) -> usize {
        self.nodes.len()
    }

    fn node(&self, at: usize) -> Node<'_> {
        let node = &self.nodes[at];
        Node {
            key: node.key,
            title: &node.title,
            at: node.at,
            inputs: node.inputs,
            outputs: node.outputs,
            ring: self.rings[at],
        }
    }

    fn port(&self, _: usize, side: Side, _: usize) -> Port<'_> {
        match side {
            Side::Input => Port { name: "enter", ty: "state" },
            Side::Output => Port { name: "leave", ty: "state" },
        }
    }

    fn focus(&self) -> Option<usize> {
        self.focus
    }

    fn wire_count(&self) -> usize {
        self.wires.len()
    }

    fn wire(&self, at: usize) -> Wire {
        self.wires[at]
    }

    fn wire_look(&self, at: usize) -> WireLook<'_> {
        WireLook { mark: (self.fired == Some(at)).then_some(FIRED), note: &self.notes[at] }
    }

    fn can_connect(&self, from: PortRef, to: PortRef, _: Option<WireKey>) -> Result<(), String> {
        let state = |key: NodeKey| self.nodes.iter().find(|node| node.key == key);
        match (state(from.node), state(to.node)) {
            (Some(_), Some(to)) if to.state.is_some() => Ok(()),
            _ => Err("a transition enters a state of this machine".to_owned()),
        }
    }
}

/// An edit of a graph's wires, from the canvas, as the pane's command says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireEdit {
    Connect { from: String, to: String },
    Disconnect(Vec<usize>),
    Rewire { transition: usize, to: String },
}

impl GraphView {
    /// What the canvas's edits of one gesture amount to: a wire pulled from one state onto another is a rewire of
    /// its transition, which keeps its condition and its place; anything else connects or disconnects.
    #[must_use]
    pub fn wire_edits(&self, edits: &[crate::canvas::GraphEdit]) -> Vec<WireEdit> {
        use crate::canvas::GraphEdit;
        let place = |key: WireKey| key.0 as usize;
        match edits {
            [GraphEdit::Disconnect(pulled), GraphEdit::Connect { from, to }]
                if self.wires.iter().any(|wire| wire.key == *pulled && wire.from == *from) =>
            {
                self.state_of(to.node)
                    .map(|to| vec![WireEdit::Rewire { transition: place(*pulled), to: to.to_owned() }])
                    .unwrap_or_default()
            }
            _ => {
                let mut out = Vec::new();
                let disconnected: Vec<usize> = edits
                    .iter()
                    .filter_map(|edit| match edit {
                        GraphEdit::Disconnect(key) => Some(place(*key)),
                        GraphEdit::Connect { .. } => None,
                    })
                    .collect();
                if !disconnected.is_empty() {
                    out.push(WireEdit::Disconnect(disconnected));
                }
                for edit in edits {
                    if let GraphEdit::Connect { from, to } = edit
                        && let (Some(from), Some(to)) = (self.from_name(from.node), self.state_of(to.node))
                    {
                        out.push(WireEdit::Connect { from: from.to_owned(), to: to.to_owned() });
                    }
                }
                out
            }
        }
    }
}

fn path(text: &str) -> Result<PropertyPath, String> {
    text.parse::<PropertyPath>().map_err(|error| format!("`{text}` isn't a path: {error}"))
}

/// A string as RON spells it: RON's own writer, since Rust's `{:?}` escapes what RON reads otherwise.
fn quoted(text: &str) -> String {
    ron::to_string(text).unwrap_or_else(|_| format!("{text:?}"))
}

/// A canvas coordinate as RON spells it.
fn number(value: f32) -> String {
    format!("{value:?}")
}

/// Runs `edit` on `id` as one set step under `label`, or takes it all back: through [`DocumentSet::together`], as
/// the editor's other edits of several steps go, so inside a gesture already under way (a script's `Begin … End`)
/// it's part of that gesture's step rather than ending it.
fn one_step(
    set: &mut DocumentSet,
    id: AssetId,
    label: &str,
    edit: impl FnOnce(&mut dyn sapphire_document::AnyDocument) -> Result<(), String>,
) -> Result<(), String> {
    set.together(label, |set| edit(set.edit(id).ok_or_else(|| "the document isn't open as text".to_owned())?))
}

/// The machine called `machine` in the graph `id`.
pub(crate) fn machine_of<'a>(
    set: &'a DocumentSet,
    id: AssetId,
    machine: &str,
) -> Result<&'a sapphire_assets::graph::v2::Machine, String> {
    let graph =
        set.get::<AnimGraph>(id).and_then(|document| document.value()).ok_or("the graph doesn't read")?;
    graph
        .machines
        .iter()
        .find(|each| each.name == machine)
        .ok_or_else(|| format!("the graph has no machine `{machine}`"))
}

/// Adds a transition from `from` (a state, or `*`) to `to` at the end of `machine`'s list, its condition
/// [`NEW_WHEN`]: an `AddEntry` of the list and a `SetProperty` of each, as one step. Its place is returned.
pub fn connect(
    set: &mut DocumentSet,
    id: AssetId,
    machine: &str,
    from: &str,
    to: &str,
) -> Result<usize, String> {
    let shown = machine_of(set, id, machine)?;
    let known = |state: &str| shown.states.iter().any(|each| each.name == state);
    if !(from == ANY_STATE || known(from)) || !known(to) {
        return Err(format!("`{machine}` has no state `{}`", if known(to) { from } else { to }));
    }
    let at = shown.transitions.len();
    let list = transitions_path(machine);
    one_step(set, id, "connect", |document| {
        document.insert_blank("add an entry", &list).map_err(|error| error.to_string())?;
        for (field, value) in [("from", quoted(from)), ("to", quoted(to)), ("when", quoted(NEW_WHEN))] {
            let field = entry_field(&list, at, field);
            document
                .set_spelled(&format!("edit {}", field), &field, &value)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    })?;
    Ok(at)
}

/// Removes `machine`'s transitions at `places`, the latest first, as one step.
pub fn disconnect(set: &mut DocumentSet, id: AssetId, machine: &str, places: &[usize]) -> Result<(), String> {
    let count = machine_of(set, id, machine)?.transitions.len();
    let mut places = places.to_vec();
    places.sort_unstable_by(|a, b| b.cmp(a));
    places.dedup();
    if let Some(&missing) = places.iter().find(|&&place| place >= count) {
        return Err(format!("`{machine}` has no transition {missing}"));
    }
    let list = transitions_path(machine);
    one_step(set, id, "disconnect", |document| {
        for place in places {
            document
                .remove_entry("remove an entry", &list.join(Step::Index(place)))
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    })
}

/// Sends `machine`'s transition at `place` to `to`, keeping its condition and its place: a `SetProperty` of its
/// `to`.
pub fn rewire(
    set: &mut DocumentSet,
    id: AssetId,
    machine: &str,
    place: usize,
    to: &str,
) -> Result<(), String> {
    let shown = machine_of(set, id, machine)?;
    if place >= shown.transitions.len() {
        return Err(format!("`{machine}` has no transition {place}"));
    }
    if !shown.states.iter().any(|state| state.name == to) {
        return Err(format!("`{machine}` has no state `{to}`"));
    }
    let field = entry_field(&transitions_path(machine), place, "to");
    one_step(set, id, "rewire", |document| {
        document.set_spelled("edit to", &field, &quoted(to)).map(drop).map_err(|error| error.to_string())
    })
}

/// A transition as the pane's selection keeps it across edits, undo and redo (M6 T17b): its whole content (ends,
/// condition, decay and rules), its place among the machine's transitions with the same content, and the place it
/// was read at, with how many transitions the machine had then. It's found first at that place while the machine
/// has as many transitions and either the one there has its content or the list differs from the one it was read
/// from at that place alone: an edit of its own in place and its undo and redo, even one that made it another's
/// twin, and a twin made ahead of it doesn't take its place. Then by its content, which outlives a reorder and its
/// undo, where its place in the list and its lane don't. Last, when no transition has that content, at the place
/// it was read at while the machine has as many transitions as then: it and another place both changed between
/// two reads (a reload, or two edits with no draw between).
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionId {
    pub content: sapphire_assets::graph::v2::Transition,
    pub nth: usize,
    /// Where it was when read, and how many transitions the machine had then.
    pub place: usize,
    pub count: usize,
}

impl TransitionId {
    /// The transition at `place` of `machine`.
    #[must_use]
    pub fn of(machine: &sapphire_assets::graph::v2::Machine, place: usize) -> Option<Self> {
        let at = machine.transitions.get(place)?;
        let nth = machine.transitions[..place].iter().filter(|other| *other == at).count();
        Some(Self { content: at.clone(), nth, place, count: machine.transitions.len() })
    }

    /// Its place in `machine`, if it has one. `read` must be the machine's transitions as they were when this id
    /// was read ([`TransitionId::of`]), which the first rule holds the list against.
    #[must_use]
    pub fn place_in(
        &self,
        machine: &sapphire_assets::graph::v2::Machine,
        read: &[sapphire_assets::graph::v2::Transition],
    ) -> Option<usize> {
        let transitions = &machine.transitions;
        let counted = transitions.len() == self.count && self.place < self.count;
        let only_here = || {
            read.len() == transitions.len()
                && transitions
                    .iter()
                    .zip(read)
                    .enumerate()
                    .all(|(at, (now, was))| at == self.place || now == was)
        };
        if counted && (transitions[self.place] == self.content || only_here()) {
            return Some(self.place);
        }
        transitions
            .iter()
            .enumerate()
            .filter(|(_, each)| **each == self.content)
            .nth(self.nth)
            .map(|(at, _)| at)
            .or_else(|| counted.then_some(self.place))
    }
}

/// Where `machine`'s transition at `place` goes moved `by` places among its state's transitions (−1 is one
/// earlier): the place in the machine's list of the one it passes. `None` when it's first or last already.
pub fn reordered(machine: &sapphire_assets::graph::v2::Machine, place: usize, by: i32) -> Option<usize> {
    let from = &machine.transitions.get(place)?.from;
    let same: Vec<usize> = machine
        .transitions
        .iter()
        .enumerate()
        .filter(|(_, each)| &each.from == from)
        .map(|(at, _)| at)
        .collect();
    let rank = same.iter().position(|&at| at == place)?;
    let target = i64::try_from(rank).ok()? + i64::from(by);
    let target = usize::try_from(target).ok().filter(|&target| target < same.len() && target != rank)?;
    Some(same[target])
}

/// Moves `machine`'s transition at `place` one place (`by` is −1 or 1) among its state's transitions by swapping
/// it with the one it passes, so every transition between them (another state's, or `*`'s, which the player tries
/// in the same list) keeps its place: two `Document::reorder`s, one step. Its new place is returned. Any other
/// `by` is refused: a swap of two that aren't neighbours among the state's would move the one passed as well.
pub fn reorder(
    set: &mut DocumentSet,
    id: AssetId,
    machine: &str,
    place: usize,
    by: i32,
) -> Result<usize, String> {
    if !matches!(by, -1 | 1) {
        return Err(format!("a reorder moves a transition one place, by -1 or 1, not {by}"));
    }
    let shown = machine_of(set, id, machine)?;
    let to = reordered(shown, place, by)
        .ok_or_else(|| format!("transition {place} of `{machine}` can't move {by} among its state's"))?;
    let list = transitions_path(machine);
    let (low, high) = (place.min(to), place.max(to));
    one_step(set, id, "reorder", |document| {
        let document = document
            .as_any_mut()
            .downcast_mut::<sapphire_document::Document<AnimGraph>>()
            .ok_or("the document isn't a graph")?;
        document.reorder("reorder", &list, low, high).map_err(|error| error.to_string())?;
        // The one at `high` is a place earlier now: it goes where `low`'s was.
        document.reorder("reorder", &list, high - 1, low).map(drop).map_err(|error| error.to_string())
    })?;
    Ok(to)
}

/// Check the entire command before the first move creates a layout and its sidecar.
pub(crate) fn check_move(moved: &[(String, [f32; 2])]) -> Result<(), String> {
    if moved.is_empty() {
        return Err("a move names at least one node".into());
    }
    if let Some((node, _)) = moved.iter().find(|(_, at)| !at.iter().all(|value| value.is_finite())) {
        return Err(format!("`{node}`'s place must be numbers"));
    }
    Ok(())
}

/// Puts each node of `moved` (a path and a corner) where it says in the layout `id`: its place's `at[0]` and
/// `at[1]` where the layout has one, or a new place at the end of `nodes`, as one step.
pub fn move_nodes(set: &mut DocumentSet, id: AssetId, moved: &[(String, [f32; 2])]) -> Result<(), String> {
    check_move(moved)?;
    let layout =
        set.get::<GraphLayout>(id).and_then(|document| document.value()).ok_or("the layout doesn't read")?;
    let mut places: Vec<String> = layout.nodes.iter().map(|place| place.node.clone()).collect();
    one_step(set, id, "move", |document| {
        let spell = |document: &mut dyn sapphire_document::AnyDocument, field: &str, value: String| {
            let field = path(field)?;
            document
                .set_spelled(&format!("edit {field}"), &field, &value)
                .map(drop)
                .map_err(|error| error.to_string())
        };
        for (node, [x, y]) in moved {
            let at = match places.iter().position(|place| place == node) {
                Some(at) => at,
                None => {
                    document
                        .insert_blank("add an entry", &path("nodes")?)
                        .map_err(|error| error.to_string())?;
                    places.push(node.clone());
                    let at = places.len() - 1;
                    spell(document, &format!("nodes[{at}].node"), quoted(node))?;
                    at
                }
            };
            spell(document, &format!("nodes[{at}].at[0]"), number(*x))?;
            spell(document, &format!("nodes[{at}].at[1]"), number(*y))?;
        }
        Ok(())
    })
}

/// Takes the layout's places for nodes its graph doesn't have out of it, the latest first, as one step.
pub fn drop_stale(set: &mut DocumentSet, graph: AssetId, layout: AssetId) -> Result<usize, String> {
    let value =
        set.get::<AnimGraph>(graph).and_then(|document| document.value()).ok_or("the graph doesn't read")?;
    let places = set
        .get::<GraphLayout>(layout)
        .and_then(|document| document.value())
        .ok_or("the layout doesn't read")?;
    let stale: Vec<usize> = {
        let gone = places.stale(value);
        places
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, place)| gone.contains(&place.node.as_str()))
            .map(|(at, _)| at)
            .rev()
            .collect()
    };
    if stale.is_empty() {
        return Ok(0);
    }
    one_step(set, layout, "drop stale places", |document| {
        for at in &stale {
            document
                .remove_entry("remove an entry", &path(&format!("nodes[{at}]"))?)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    })?;
    Ok(stale.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The selected transition and another both changed between two reads (a reload, or two edits with no draw
    /// between): no transition has its content and the list changed at more than its place, so the place it was
    /// read at stands for it while the count holds, and nothing does once it changes.
    #[test]
    fn a_transition_changed_with_another_between_reads_is_found_at_its_place() {
        let graph =
            AnimGraph::from_document(include_str!("../tests/graphs/pair.animgraph.ron")).expect("it reads");
        let machine = &graph.machines[0];
        let id = TransitionId::of(machine, 0).expect("transition 0");
        let mut changed = machine.clone();
        changed.transitions[0].when = "!grounded && true".to_owned();
        changed.transitions[1].when = "grounded && true".to_owned();
        assert_eq!(id.place_in(&changed, &machine.transitions), Some(0), "at its place");
        changed.transitions.pop();
        assert_eq!(id.place_in(&changed, &machine.transitions), None, "the count changed");
    }

    /// A state whose name has a quote in it is keyed as the compiler and `node_paths` spell it, so a problem at
    /// it rings it and a place the pane writes for it isn't stale.
    #[test]
    fn a_name_with_a_quote_is_spelled_as_node_paths_spell_it() {
        let text = include_str!("../tests/graphs/pair.animgraph.ron").replace("\"land\"", r#""la\"nd""#);
        let graph = AnimGraph::from_document(&text).expect("it reads");
        let path = graph.node_paths().find(|path| path.ends_with(r#"la"nd"]"#)).expect("the state's path");
        let problems = [(path.clone(), "a problem".to_owned())];
        let view = GraphView::build(&graph, None, &["locomotion".to_owned()], &problems, 1);
        let key = view.node_at_path(&graph, &path).expect("the node");
        assert_eq!(view.problems_of(key), ["a problem"]);
        assert_eq!(view.path_of(key), Some(path.as_str()));
        let layout = GraphLayout {
            nodes: vec![sapphire_document::graph_layout::NodePlace { node: path, at: [0.0, 0.0] }],
            ..GraphLayout::default()
        };
        assert!(layout.stale(&graph).is_empty(), "{:?}", layout.stale(&graph));
        // Its transitions' edits go to a path the property pane reads.
        assert!(transitions_path("lo\"co").to_string().parse::<PropertyPath>().is_ok());
    }

    /// A transition whose `from` names no state (the compiler's refusal is at its `from`) stands on its `to`
    /// state's node, or on the any node when that names none either: its problem rings a node and its row finds
    /// one, though its wire isn't drawn.
    #[test]
    fn a_transition_from_no_state_falls_under_its_to_state_else_the_any_node() {
        let text = include_str!("../tests/graphs/pair.animgraph.ron").replacen(
            "from: \"air\",\n                        to: \"land\"",
            "from: \"aer\",\n                        to: \"land\"",
            1,
        );
        let graph = AnimGraph::from_document(&text).expect("it reads");
        let scope = ["locomotion".to_owned()];
        let at = |field: &str| format!("{}.transitions[1].{field}", machine_path("locomotion"));
        let problems = [(at("from"), "`aer`: no such state".to_owned())];
        let view = GraphView::build(&graph, None, &scope, &problems, 1);
        let key = view.node_at_path(&graph, &at("from")).expect("a node");
        assert_eq!(view.path_of(key), Some(state_path("locomotion", "land").as_str()), "its `to` state");
        assert_eq!(view.problems_of(key), ["`aer`: no such state"]);
        let ringed = (0..view.node_count()).find(|&at| view.node(at).key == key).map(|at| view.node(at).ring);
        assert_eq!(ringed, Some(Some(PROBLEM)), "ringed");
        assert_eq!(view.wire_count(), 4, "its wire isn't drawn");
        // Neither end a state: the any node.
        let text = text.replacen(
            "to: \"land\",\n                        when: \"grounded\"",
            "to: \"lnd\",\n                        when: \"grounded\"",
            1,
        );
        let graph = AnimGraph::from_document(&text).expect("it reads");
        let view = GraphView::build(&graph, None, &scope, &problems, 1);
        let key = view.node_at_path(&graph, &at("from")).expect("a node");
        assert_eq!(view.path_of(key), Some(machine_path("locomotion").as_str()), "the any node");
        assert_eq!(view.problems_of(key), ["`aer`: no such state"]);
    }

    /// A machine and states named with a combining mark and a control character are edited where they are, and
    /// their names written as they are: paths from steps, values by RON's writer.
    #[test]
    fn names_with_a_combining_mark_and_a_control_character_are_edited_as_named() {
        let name = "e\u{301}\u{7}";
        let path = transitions_path(name);
        assert_eq!(path.steps()[1], Step::Key(name.to_owned()));
        assert_eq!(path.to_string().parse::<PropertyPath>().as_ref(), Ok(&path), "it reads back as itself");
        assert_eq!(entry_field(&path, 2, "to").steps()[3..], [Step::Index(2), Step::Field("to".to_owned())]);
        assert_eq!(ron::from_str::<String>(&quoted(name)).as_deref(), Ok(name), "{}", quoted(name));
    }
}
