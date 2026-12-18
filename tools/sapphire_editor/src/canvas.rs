//! The node canvas (M6 T17a): a graph's nodes, ports and wires on a plane that pans and zooms, drawn by egui's
//! painter, for the panes that edit a graph (T17b's animation graph first, then the audio and effects graphs).
//!
//! It knows no graph. It reads one through [`NodeGraph`] (nodes with titles and typed ports, the wires between
//! them, and where each node sits) and hands back what a person did as edits ([`CanvasOutput`]), which the pane
//! lands through the editor's edit path. The graph's edits ([`GraphEdit`]: a wire connected or disconnected)
//! come apart from the layout's ([`LayoutEdit`]: nodes moved), since a layout is a sidecar no cook reads
//! (`sapphire_document::graph_layout`). A gesture hands back its edits once, as it ends: a drag of any length
//! is one [`LayoutEdit`], and a wire pulled from one input to another is a disconnect and a connect in one
//! output, which the pane lands as one step of undo. While a drag is held the canvas draws it from its own state
//! and asks for nothing. The selection, of nodes and of wires, is the canvas's own, as the zone's is the editor's:
//! it's no edit and no step of undo. Nodes are kept by [`NodeKey`], which the graph keeps the same across edits;
//! wires by their ends and their lane (their place among the wires with the same ends, [`Wire::lane`]), so a
//! selected wire outlives a change to the graph's keys, and of two wires between one pair the one selected stays
//! selected. Wires between one pair are drawn apart by their lanes, and a wire from a node back to itself loops
//! over it. A graph may mark a wire and give it a note ([`NodeGraph::wire_look`]): T17b's transition that fired,
//! and its place in its state's order.
//!
//! What may be wired is the graph's to say ([`NodeGraph::can_connect`]). A pair it refuses can't be wired: while
//! a wire is held over such a port it's drawn red with the graph's reason beside it, and letting go there
//! changes nothing.
//!
//! **Gestures.** The primary button on a node selects it (Shift adds it or takes it away), double-clicked
//! reports it ([`CanvasOutput::double_clicked`]), and dragged, moves the selection, landing on whole canvas
//! units. On a wire a click selects it (Shift adds it or takes it away), and [`Canvas::delete_selected_wires`]
//! disconnects the selected wires as one edit, for a pane's Delete (T17b's bar disconnects by command), since the canvas reads
//! no key but Escape and is never focusable: egui's focus would stop the editor's shortcuts. A click
//! reports a node or wire only when it leaves it selected. On the empty canvas it drags a box that selects the
//! nodes wholly inside it (Shift adds them), and a click clears the selection. On a port it drags a wire to a
//! port of the other side, inside the pane; on an input that has a wire it pulls one off, to another input or to
//! nothing, which disconnects it: the wire selected into it, if one is, else the last into it in the graph's
//! order. Below [`PORT_ZOOM`] ports are neither drawn nor taken, and a
//! press there takes the node. A primary press is the canvas's only where it was pressed inside the pane, with
//! no other layer over it and no other widget egui would give the click to there (a button a pane puts over
//! the canvas in its own layer takes its own clicks), and the pass's presses, moves and releases are taken in order, each where it was:
//! a window hands egui several in one pass. Escape lets go of a drag with no edit, and so does a frame that finds
//! the button up with no release, as the window leaves it when focus goes; the first frame shown after one or
//! more that didn't show the canvas; and a frame in which egui gives the drag to another widget. The middle
//! button or a scroll pans: not a Space-drag, since Space is the editor's Play. A pinch, or a scroll with Cmd or
//! Ctrl, zooms about the pointer between [`ZOOM_MIN`] and [`ZOOM_MAX`], and the canvas point under the pointer
//! stays under it.
//!
//! **Under a held gesture the graph can change** (an undo runs under a drag). [`NodeGraph::revision`] says
//! when, and the canvas then checks what it holds: a pulled wire is found again by its ends and lane, the port under a
//! held wire is asked about again, and a gesture whose node, port or wire has gone lets go with no edit. So
//! the graph is never asked about a node, port or wire it no longer has.
//!
//! **At rest** it draws only what's in view: a node or a wire outside the pane adds no shape, and text and ports
//! go when they'd be too small to read or take. Its one scratch, each node's place by its key, is cleared and
//! refilled each frame in the room it already has, so a warm frame allocates nothing that grows with the graph.
//! It visits every node and wire each frame and keeps no spatial index, which is fine at 500 nodes and is the
//! first thing a graph ten times larger needs. [`Drawn`] counts what a frame drew.

use std::collections::{BTreeSet, HashMap};

use egui::{Event, Key, PointerButton, Pos2, Rect, Response, Sense, Ui, Vec2, vec2};

mod paint;

/// The least and most a canvas unit can be on screen, in points.
pub const ZOOM_MIN: f32 = 0.1;
pub const ZOOM_MAX: f32 = 4.0;
/// Below this zoom a port would be under about 1.6 points across: ports are neither drawn nor taken, and a
/// press on a node's edge takes the node.
pub const PORT_ZOOM: f32 = 0.3;

/// A node's width, in canvas units.
pub const NODE_WIDTH: f32 = 168.0;
const TITLE_HEIGHT: f32 = 26.0;
const ROW_HEIGHT: f32 = 22.0;
const FOOT: f32 = 8.0;
/// A port's drawn radius, in canvas units.
const PORT_RADIUS: f32 = 5.5;
/// How far past a port's drawn edge the pointer still takes it, in points, so a port stays easy to take when the
/// canvas is zoomed out.
const PORT_REACH: f32 = 4.0;
/// How near a wire's curve the pointer takes it, in points.
const WIRE_REACH: f32 = 5.0;
/// The straight pieces a wire's curve is tested in.
const WIRE_PIECES: usize = 16;
/// How far apart, in canvas units, wires between one pair bow: each lane further than the last.
const LANE_APART: f32 = 24.0;
/// How high over its ports, and how far out, a wire from a node back to itself loops, in canvas units.
const SELF_LIFT: f32 = 90.0;
const SELF_REACH: f32 = 60.0;
/// How far the pointer travels from a press, in points, before the press is a drag.
const SLOP: f32 = 3.0;
/// The margin [`Canvas::frame_all`] leaves round the graph, in points.
const FRAME_MARGIN: f32 = 24.0;

/// A node, by the key its graph gives it: the same across edits, so a selection outlives them. T17b's states
/// take theirs from their paths in the graph document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeKey(pub u64);

/// A wire, by the key its graph gives it at one [`NodeGraph::revision`]: it may name another wire after the
/// graph changes (graph v2's transitions are keyed by their place). Every [`WireKey`] the canvas hands back is
/// one the graph gave it at the revision of the frame the edit comes back, which is the frame the pane lands it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WireKey(pub u64);

/// A port's side of its node: inputs on the left, outputs on the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    Input,
    Output,
}

impl Side {
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            Self::Input => Self::Output,
            Self::Output => Self::Input,
        }
    }
}

/// A port: its node, its side, and its place among that side's ports, from the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PortRef {
    pub node: NodeKey,
    pub side: Side,
    pub index: usize,
}

/// A node, as its graph shows it to the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node<'a> {
    pub key: NodeKey,
    pub title: &'a str,
    /// Its top-left corner, in canvas units: the layout's word, which the graph reads from its sidecar or gives
    /// a node the sidecar doesn't place.
    pub at: Pos2,
    pub inputs: usize,
    pub outputs: usize,
    /// A ring the graph draws round it, in its own colour: T17b's live state, or a node with a problem.
    pub ring: Option<egui::Color32>,
}

/// A port, as its graph names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Port<'a> {
    pub name: &'a str,
    /// What it carries. The canvas colours a port by it and knows nothing else of it: what may meet what is
    /// [`NodeGraph::can_connect`]'s to say.
    pub ty: &'a str,
}

/// A wire, from an output to an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wire {
    pub key: WireKey,
    pub from: PortRef,
    pub to: PortRef,
    /// Its place among the graph's wires with the same ends, from 0 in the graph's order: wires between one pair
    /// are drawn apart by it, and a wire held or selected across a change of the graph is found again by its ends
    /// and its lane, which an edit elsewhere in the graph leaves as it was.
    pub lane: u32,
}

/// How a graph shows a wire beyond its ends: a colour that marks it (T17b's transition that fired), and a short
/// note drawn near its start (its place in its state's order), empty for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WireLook<'a> {
    pub mark: Option<egui::Color32>,
    pub note: &'a str,
}

/// A graph, as the canvas reads it: nodes and wires by their places, `0..count`, in the graph's order, which is
/// the order nodes are drawn in (later ones on top). Each is asked for every frame, so each answer should be a
/// lookup: a pane builds what it needs once a document revision, never once a call.
pub trait NodeGraph {
    /// A number that changes whenever the nodes, ports or wires do: T17b's is its document's
    /// `Document::revision()`. Whenever it changes, what the canvas holds is checked against the graph again.
    fn revision(&self) -> u64;
    fn node_count(&self) -> usize;
    /// The node at `at`, below [`Self::node_count`].
    fn node(&self, at: usize) -> Node<'_>;
    /// Port `index` on `side` of the node at `node`, below that side's count in its [`Node`].
    fn port(&self, node: usize, side: Side, index: usize) -> Port<'_>;
    /// The node [`Canvas::frame_all`] centres on when the whole graph would show too small for its titles to
    /// draw (T17b: a machine's start state): the fit's zoom then stays at the zoom titles draw at. `None`, the
    /// default, fits the whole graph at whatever zoom that takes (T17a's).
    fn focus(&self) -> Option<usize> {
        None
    }
    fn wire_count(&self) -> usize;
    /// The wire at `at`, below [`Self::wire_count`].
    fn wire(&self, at: usize) -> Wire;
    /// How the wire at `at` looks beyond its ends: unmarked, with no note, unless the graph says otherwise.
    fn wire_look(&self, _at: usize) -> WireLook<'_> {
        WireLook::default()
    }
    /// Whether a wire may run from output `from` to input `to`, or the graph's reason it may not, in a person's
    /// words. `replacing` is the wire this one would take the place of, when one is pulled from an input to
    /// another: a rule that counts (the inputs an output feeds, the wires in the graph) shouldn't count it.
    /// Asked only about ports the graph has at this revision: while a wire is held over a port, once a port and
    /// revision, and again as it's let go.
    ///
    /// # Errors
    ///
    /// The reason, when the graph won't take the wire.
    fn can_connect(&self, from: PortRef, to: PortRef, replacing: Option<WireKey>) -> Result<(), String>;
}

/// An edit of the graph, from the canvas. A pane lands one output's edits, in order, as one step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphEdit {
    /// A new wire, from an output to an input, which [`NodeGraph::can_connect`] took as it was let go.
    Connect { from: PortRef, to: PortRef },
    /// Several come latest in the graph's order first, so a graph that keys its wires by place can take them out
    /// one after another.
    Disconnect(WireKey),
}

/// An edit of the layout: where nodes now sit, in the graph's order, each a top-left corner on whole canvas
/// units. One step of undo, however long the drag.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutEdit {
    pub moved: Vec<(NodeKey, Pos2)>,
}

/// What a frame drew, after culling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    pub nodes: u32,
    pub wires: u32,
    pub ports: u32,
    pub labels: u32,
}

/// What a frame of the canvas hands back.
#[derive(Debug)]
pub struct CanvasOutput {
    pub response: Response,
    /// The graph's edits of the gesture that ended this frame, in order, to land as one step.
    pub graph: Vec<GraphEdit>,
    /// The layout's edit of the drag that ended this frame, to land as one step.
    pub layout: Option<LayoutEdit>,
    /// Whether [`Canvas::selection`] or [`Canvas::selected_wires`] changed.
    pub selection_changed: bool,
    /// The node double-clicked this frame, when the click leaves it selected: T17b opens a nested machine on it.
    pub double_clicked: Option<NodeKey>,
    /// The wire clicked this frame, when the click leaves it selected: T17b shows its transition's conditions.
    pub wire_clicked: Option<WireKey>,
    pub drawn: Drawn,
}

/// Where the canvas looks: the canvas point at the pane's top-left corner, and how many points on screen a
/// canvas unit takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub origin: Pos2,
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        Self { origin: Pos2::new(-FRAME_MARGIN, -FRAME_MARGIN), zoom: 1.0 }
    }
}

impl View {
    /// Where canvas point `point` is on screen, in a pane at `rect`.
    #[must_use]
    pub fn to_screen(self, rect: Rect, point: Pos2) -> Pos2 {
        rect.min + (point - self.origin) * self.zoom
    }

    /// The canvas point at `at` on screen, in a pane at `rect`.
    #[must_use]
    pub fn to_canvas(self, rect: Rect, at: Pos2) -> Pos2 {
        self.origin + (at - rect.min) / self.zoom
    }

    /// Zooms by `factor` about `at` on screen, within [`ZOOM_MIN`] and [`ZOOM_MAX`]: the canvas point under `at`
    /// stays under it. A factor that isn't a finite positive number does nothing.
    pub fn zoom_about(&mut self, rect: Rect, at: Pos2, factor: f32) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let under = self.to_canvas(rect, at);
        self.zoom = (self.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        self.origin = under - (at - rect.min) / self.zoom;
    }

    /// Moves what's shown by `by` on screen: the canvas follows the pointer.
    pub fn pan(&mut self, by: Vec2) {
        if by.is_finite() {
            self.origin -= by / self.zoom;
        }
    }

    /// The view that shows all of `bounds` in a pane of `size`, centred, as near as the zoom's bounds allow.
    #[must_use]
    pub fn fitting(size: Vec2, bounds: Rect) -> Self {
        let room = (size - Vec2::splat(2.0 * FRAME_MARGIN)).max(Vec2::splat(1.0));
        let zoom =
            (room.x / bounds.width().max(1.0)).min(room.y / bounds.height().max(1.0)).clamp(ZOOM_MIN, 1.0);
        Self { origin: bounds.center() - size / (2.0 * zoom), zoom }
    }
}

/// How big a node with `inputs` and `outputs` is, in canvas units.
#[must_use]
pub fn node_size(inputs: usize, outputs: usize) -> Vec2 {
    vec2(NODE_WIDTH, TITLE_HEIGHT + ROW_HEIGHT * inputs.max(outputs) as f32 + FOOT)
}

/// The centre of port `index` on `side` of a node whose top-left corner is `at`, in canvas units.
#[must_use]
pub fn port_point(at: Pos2, side: Side, index: usize) -> Pos2 {
    let x = match side {
        Side::Input => at.x,
        Side::Output => at.x + NODE_WIDTH,
    };
    Pos2::new(x, at.y + TITLE_HEIGHT + ROW_HEIGHT * (index as f32 + 0.5))
}

fn node_rect(at: Pos2, node: &Node<'_>) -> Rect {
    Rect::from_min_size(at, node_size(node.inputs, node.outputs))
}

/// A wire's curve from an output at `start` to an input at `end`, on screen, leaving and arriving level.
fn curve(start: Pos2, end: Pos2, zoom: f32) -> [Pos2; 4] {
    let reach = ((end.x - start.x).abs() * 0.5).max(40.0 * zoom);
    [start, start + vec2(reach, 0.0), end - vec2(reach, 0.0), end]
}

/// The point at `t` along a cubic curve.
fn along(points: [Pos2; 4], t: f32) -> Pos2 {
    let u = 1.0 - t;
    let [a, b, c, d] = points.map(Pos2::to_vec2);
    (a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)).to_pos2()
}

/// How far `point` is from the segment `a` to `b`.
fn from_segment(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let span = b - a;
    let t =
        if span.length_sq() > 0.0 { ((point - a).dot(span) / span.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
    point.distance(a + span * t)
}

/// A primary press, a move or a primary release, as the pass's events had it, each where it was.
#[derive(Clone, Copy)]
enum Step {
    Move(Pos2),
    Press(Pos2),
    Release(Pos2),
}

/// What's under a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Port(PortRef),
    Node(NodeKey),
    Wire(Wire),
    Empty,
}

/// A wire held by its loose end.
#[derive(Clone, Debug, PartialEq)]
struct HeldWire {
    /// The end that stays where it is.
    fixed: PortRef,
    /// The wire pulled off an input, which letting go on nothing disconnects.
    pulled: Option<Wire>,
    /// Where the loose end is, on the canvas.
    end: Pos2,
    /// The port of the other side under the loose end, and what the graph says of wiring it.
    over: Option<(PortRef, Result<(), String>)>,
}

impl HeldWire {
    /// The wire it would make to `port`, as an output and an input.
    fn ends(&self, port: PortRef) -> (PortRef, PortRef) {
        match self.fixed.side {
            Side::Output => (self.fixed, port),
            Side::Input => (port, self.fixed),
        }
    }
}

/// What the pointer is doing.
#[derive(Clone, Debug, PartialEq)]
enum Gesture {
    /// The middle button pans.
    Pan,
    /// Pressed at `at` on screen, not yet travelled far enough to be a drag.
    Press {
        at: Pos2,
        on: Hit,
        shift: bool,
    },
    /// The selection, moved `by` from where the graph has it.
    Move {
        grab: Pos2,
        by: Vec2,
    },
    Wire(HeldWire),
    /// A box from `from` to `to` on the canvas.
    Box {
        from: Pos2,
        to: Pos2,
        adding: bool,
    },
}

impl Gesture {
    /// Whether the primary button holds it.
    const fn is_primary(&self) -> bool {
        !matches!(self, Self::Pan)
    }
}

/// A graph's canvas: its view, its selection and the gesture under way. A pane keeps one a graph it shows, and
/// [`Self::show`] draws it each frame.
#[derive(Debug)]
pub struct Canvas {
    view: View,
    selection: BTreeSet<NodeKey>,
    /// The selected wires, each as the graph gave it at [`Self::revision`].
    wires: Vec<Wire>,
    gesture: Option<Gesture>,
    /// The port under the pointer while nothing's held.
    hovered: Option<PortRef>,
    /// Each node's place in the graph by its key, refilled each frame in the room it has.
    places: HashMap<NodeKey, usize>,
    /// The graph's revision as of last frame.
    revision: Option<u64>,
    /// The egui pass the canvas was last shown in: a gesture held across a pass it missed lets go.
    pass: Option<u64>,
    /// Whether the selection changed outside a frame, by [`Self::delete_selected_wires`], to say on the next.
    changed: bool,
    /// Where the pane was last frame, which turns the view's points into the screen's.
    rect: Rect,
    frame_all: bool,
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas {
    #[must_use]
    pub fn new() -> Self {
        Self {
            view: View::default(),
            selection: BTreeSet::new(),
            wires: Vec::new(),
            gesture: None,
            hovered: None,
            places: HashMap::new(),
            revision: None,
            pass: None,
            changed: false,
            rect: Rect::ZERO,
            frame_all: false,
        }
    }

    #[must_use]
    pub const fn view(&self) -> View {
        self.view
    }

    /// Looks through `view`, its zoom brought within [`ZOOM_MIN`] and [`ZOOM_MAX`]: what a pane does to restore a
    /// saved view. A view whose zoom isn't a finite positive number, or whose origin isn't finite, is refused,
    /// and the view stays as it was.
    pub fn set_view(&mut self, view: View) -> bool {
        let takes = view.zoom.is_finite() && view.zoom > 0.0 && view.origin.is_finite();
        if takes {
            self.view = View { origin: view.origin, zoom: view.zoom.clamp(ZOOM_MIN, ZOOM_MAX) };
        }
        takes
    }

    /// Fits the view to the whole graph on the next frame, when the pane's size is known; a graph with a
    /// [`NodeGraph::focus`] too big to fit at the zoom titles draw at is shown at that zoom round its focus.
    pub const fn frame_all(&mut self) {
        self.frame_all = true;
    }

    #[must_use]
    pub const fn selection(&self) -> &BTreeSet<NodeKey> {
        &self.selection
    }

    /// The selected wires' keys, at the graph's revision as of the last frame.
    pub fn selected_wires(&self) -> impl Iterator<Item = WireKey> + '_ {
        self.wires.iter().map(|wire| wire.key)
    }

    /// Selects `wires` alone, by their keys at the graph's revision of the frame last shown, clearing the nodes
    /// selected: what a click on one wire does, for a test to set a selection with no pointer. A key the graph
    /// doesn't have is passed over.
    pub fn select_wires<G: NodeGraph + ?Sized>(
        &mut self,
        graph: &G,
        wires: impl IntoIterator<Item = WireKey>,
    ) {
        self.selection.clear();
        self.wires.clear();
        for key in wires {
            if let Some(at) = wire_place(graph, key) {
                self.wires.push(graph.wire(at));
            }
        }
        self.changed = true;
    }

    /// Selects `wires`, by their keys at `graph`'s revision, in place of the wires selected, keeping the nodes
    /// selected: what a pane does when it finds its selected wires again after an edit (T17b keeps a transition by
    /// its content, which outlives a swap of lanes). A key the graph doesn't have is passed over.
    pub fn reselect_wires<G: NodeGraph + ?Sized>(
        &mut self,
        graph: &G,
        wires: impl IntoIterator<Item = WireKey>,
    ) {
        let before = std::mem::take(&mut self.wires);
        for key in wires {
            if let Some(at) = wire_place(graph, key) {
                self.wires.push(graph.wire(at));
            }
        }
        self.changed |= self.wires != before;
    }

    /// Disconnects the selected wires: what a pane's Delete would do with the canvas's selection, as one
    /// step, each wire once. They come latest in the graph's order first, so a graph that keys its wires by place
    /// can take them out one after another. When `graph` has changed since the last frame they're found again by
    /// their ends and lanes. The wire selection is cleared, which the next frame's [`CanvasOutput::selection_changed`]
    /// says. Nothing while a gesture is held, as of the last frame shown: a pane calls it on a frame it shows the
    /// canvas.
    pub fn delete_selected_wires<G: NodeGraph + ?Sized>(&mut self, graph: &G) -> Vec<GraphEdit> {
        if self.gesture.is_some() || self.wires.is_empty() {
            return Vec::new();
        }
        let mut wires = std::mem::take(&mut self.wires);
        self.changed = true;
        if self.revision != Some(graph.revision()) {
            wires = wires.iter().filter_map(|wire| wire_again(graph, wire)).collect();
        }
        wires.sort_by_key(|wire| std::cmp::Reverse(wire_place(graph, wire.key)));
        wires.dedup_by_key(|wire| wire.key);
        wires.iter().map(|wire| GraphEdit::Disconnect(wire.key)).collect()
    }

    /// Selects `nodes` alone: what a pane does when a problem's row names a node.
    pub fn select(&mut self, nodes: impl IntoIterator<Item = NodeKey>) {
        let selection = nodes.into_iter().collect();
        self.changed |= !self.wires.is_empty() || self.selection != selection;
        self.selection = selection;
        self.wires.clear();
    }

    /// Whether a drag is held, as of the last frame shown: a pane that would change the graph under one waits
    /// for its end, and asks only on frames it shows the canvas, since a gesture whose release came while it
    /// wasn't shown is let go by the next frame that shows it.
    #[must_use]
    pub const fn is_dragging(&self) -> bool {
        matches!(
            self.gesture,
            Some(Gesture::Pan | Gesture::Move { .. } | Gesture::Wire(_) | Gesture::Box { .. })
        )
    }

    /// The graph's reason it won't take the wire held over a port, while one is, as of the last frame shown:
    /// drawn beside the wire, and there for a pane's status line.
    #[must_use]
    pub fn refusal(&self) -> Option<&str> {
        match &self.gesture {
            Some(Gesture::Wire(HeldWire { over: Some((_, Err(why))), .. })) => Some(why),
            _ => None,
        }
    }

    /// Where the canvas was on screen last frame.
    #[must_use]
    pub const fn rect(&self) -> Rect {
        self.rect
    }

    /// Where canvas point `point` was on screen last frame.
    #[must_use]
    pub fn to_screen(&self, point: Pos2) -> Pos2 {
        self.view.to_screen(self.rect, point)
    }

    /// The canvas point at `at` on screen, as of last frame.
    #[must_use]
    pub fn to_canvas(&self, at: Pos2) -> Pos2 {
        self.view.to_canvas(self.rect, at)
    }

    /// The node at `at` on screen, as last drawn, on its body or a port: what a pane's hover asks about.
    #[must_use]
    pub fn node_at<G: NodeGraph + ?Sized>(&self, graph: &G, at: Pos2) -> Option<NodeKey> {
        match self.hit(graph, at) {
            Hit::Node(key) | Hit::Port(PortRef { node: key, .. }) => Some(key),
            Hit::Wire(_) | Hit::Empty => None,
        }
    }

    /// Where the wire keyed `key` passes halfway along, on screen, as last drawn: where a test or a pane points
    /// at it.
    #[must_use]
    pub fn wire_middle<G: NodeGraph + ?Sized>(&self, graph: &G, key: WireKey) -> Option<Pos2> {
        let wire = graph.wire(wire_place(graph, key)?);
        Some(along(self.wire_curve(graph, &wire)?, 0.5))
    }

    /// Draws `graph` in all the room `ui` has, takes this frame's input and hands back what it made of it.
    pub fn show<G: NodeGraph + ?Sized>(&mut self, ui: &mut Ui, graph: &G) -> CanvasOutput {
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::CLICK | Sense::DRAG);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "Node canvas"));
        self.rect = response.rect;
        self.places.clear();
        for at in 0..graph.node_count() {
            self.places.insert(graph.node(at).key, at);
        }
        let mut output = CanvasOutput {
            response,
            graph: Vec::new(),
            layout: None,
            selection_changed: false,
            double_clicked: None,
            wire_clicked: None,
            drawn: Drawn::default(),
        };
        let revision = graph.revision();
        if self.revision.is_some_and(|seen| seen != revision) {
            self.recheck(graph, &mut output);
        }
        self.revision = Some(revision);
        // A pass that didn't show the canvas may have held the release, and this one's would land the gesture
        // wherever the pointer is now.
        let pass = ui.ctx().cumulative_pass_nr();
        if self.pass.is_some_and(|last| pass > last + 1) {
            self.gesture = None;
        }
        self.pass = Some(pass);
        output.selection_changed |= std::mem::take(&mut self.changed);
        // A node an edit or an undo took away leaves the selection.
        let before = self.selection.len();
        self.selection.retain(|key| self.places.contains_key(key));
        output.selection_changed |= self.selection.len() != before;
        if std::mem::take(&mut self.frame_all) {
            self.fit(graph);
        }
        let over = output.response.contains_pointer();
        self.navigate(ui, over);
        self.interact(ui, over, graph, &mut output);
        output.drawn = paint::paint(&painter, self, graph, ui.visuals());
        output
    }

    /// Checks what's held against a graph that changed: the selected wires and a pulled one are found again by
    /// their ends and lanes, the port under a held wire is asked about again, and a gesture whose node, port or wire has
    /// gone lets go with no edit.
    fn recheck<G: NodeGraph + ?Sized>(&mut self, graph: &G, output: &mut CanvasOutput) {
        let before = self.wires.clone();
        self.wires = before.iter().filter_map(|wire| wire_again(graph, wire)).collect();
        output.selection_changed |= self.wires != before;
        let keeps = match &mut self.gesture {
            None | Some(Gesture::Pan | Gesture::Box { .. }) => true,
            Some(Gesture::Press { on, .. }) => match on {
                Hit::Empty => true,
                Hit::Node(key) => self.places.contains_key(key),
                Hit::Port(port) => has_port(graph, &self.places, *port),
                Hit::Wire(wire) => match wire_again(graph, wire) {
                    Some(found) => {
                        *wire = found;
                        true
                    }
                    None => false,
                },
            },
            Some(Gesture::Move { .. }) => self.selection.iter().all(|key| self.places.contains_key(key)),
            Some(Gesture::Wire(held)) => {
                held.over = None;
                has_port(graph, &self.places, held.fixed)
                    && match held.pulled {
                        Some(wire) => match wire_again(graph, &wire) {
                            Some(found) => {
                                held.pulled = Some(found);
                                true
                            }
                            None => false,
                        },
                        None => true,
                    }
            }
        };
        if !keeps {
            self.gesture = None;
        }
    }

    fn fit<G: NodeGraph + ?Sized>(&mut self, graph: &G) {
        let bounds = (0..graph.node_count()).map(|at| {
            let node = graph.node(at);
            node_rect(node.at, &node)
        });
        let size = self.rect.size();
        self.view = match bounds.reduce(Rect::union) {
            Some(bounds) => {
                let fit = View::fitting(size, bounds);
                match graph.focus().filter(|&at| at < graph.node_count()) {
                    // Too big to show whole with its titles: at the zoom they draw at, round its focus.
                    Some(at) if fit.zoom < paint::TEXT_ZOOM => {
                        let node = graph.node(at);
                        let centre = node_rect(node.at, &node).center();
                        View { origin: centre - size / (2.0 * paint::TEXT_ZOOM), zoom: paint::TEXT_ZOOM }
                    }
                    _ => fit,
                }
            }
            None => View::default(),
        };
    }

    /// Pans and zooms, the pointer `over` the canvas or not.
    fn navigate(&mut self, ui: &mut Ui, over: bool) {
        let rect = self.rect;
        let (zoom, scroll, pointer, delta, middle_pressed, middle_down) = ui.input(|input| {
            (
                input.zoom_delta(),
                input.smooth_scroll_delta,
                input.pointer.latest_pos(),
                input.pointer.delta(),
                input.pointer.button_pressed(PointerButton::Middle),
                input.pointer.button_down(PointerButton::Middle),
            )
        });
        if over {
            if zoom != 1.0
                && let Some(at) = pointer
            {
                self.view.zoom_about(rect, at, zoom);
            }
            if scroll != Vec2::ZERO {
                self.view.pan(scroll);
                // A pane inside a scroll area doesn't scroll with the canvas.
                ui.input_mut(|input| input.smooth_scroll_delta = Vec2::ZERO);
            }
            if middle_pressed && self.gesture.is_none() {
                self.gesture = Some(Gesture::Pan);
            }
        }
        if self.gesture == Some(Gesture::Pan) {
            if middle_down {
                self.view.pan(delta);
            } else {
                self.gesture = None;
            }
        }
    }

    /// Selects, moves and wires, the pointer `over` the canvas or not.
    fn interact<G: NodeGraph + ?Sized>(&mut self, ui: &Ui, over: bool, graph: &G, output: &mut CanvasOutput) {
        // The pass's primary presses, moves and releases, in order: a window hands egui several in one pass, and
        // each is taken where it was. None at rest, so nothing is allocated.
        let (steps, released, down, pointer, shift, escape, double): (Vec<Step>, _, _, _, _, _, _) = ui
            .input(|input| {
                let steps = input
                    .events
                    .iter()
                    .filter_map(|event| match *event {
                        Event::PointerMoved(at) => Some(Step::Move(at)),
                        Event::PointerButton { pos, button: PointerButton::Primary, pressed, .. } => {
                            Some(if pressed { Step::Press(pos) } else { Step::Release(pos) })
                        }
                        _ => None,
                    })
                    .collect();
                (
                    steps,
                    input.pointer.primary_released(),
                    input.pointer.primary_down(),
                    input.pointer.latest_pos(),
                    input.modifiers.shift,
                    input.key_pressed(Key::Escape),
                    input.pointer.button_double_clicked(PointerButton::Primary),
                )
            });
        let held = self.gesture.as_ref().is_some_and(Gesture::is_primary);
        // The window lets go of a button when focus goes with no release (`window.rs`), so a frame that finds it
        // up lets go of the gesture, with no edit: a release now would land it wherever the pointer then is.
        if held && (escape || (!down && !released)) {
            self.gesture = None;
        }
        self.yield_to_egui(ui, &output.response);
        // egui says whether the pass's clicks were double once; it's the last release's.
        let last_release = steps.iter().rposition(|step| matches!(step, Step::Release(_)));
        for (place, step) in steps.iter().enumerate() {
            match *step {
                Step::Move(at) => self.follow(graph, at, output),
                Step::Press(at) => {
                    if self.gesture.is_none() && self.takes(ui, &output.response, at) {
                        self.gesture = Some(Gesture::Press { at, on: self.hit(graph, at), shift });
                    }
                }
                Step::Release(at) => {
                    self.follow(graph, at, output);
                    self.let_go(graph, double && Some(place) == last_release, output);
                }
            }
        }
        // With no pointer event, a pan or a zoom may still have moved the canvas under a held gesture.
        if steps.is_empty()
            && let Some(at) = pointer
        {
            self.follow(graph, at, output);
        }
        self.yield_to_egui(ui, &output.response);
        self.hovered = match (&self.gesture, pointer) {
            (None, Some(at)) if over => match self.hit(graph, at) {
                Hit::Port(port) => Some(port),
                _ => None,
            },
            _ => None,
        };
    }

    /// Whether a press at `at` on screen is the canvas's: inside the part of the pane egui doesn't clip, with no
    /// other layer over it there, and no other widget egui would give a click there. egui hit-tests the pointer
    /// where it is as the pass starts, against the last pass's widgets, so that last is asked only of a press
    /// where the pointer is: a button a pane puts over the canvas in the canvas's own layer, which `ui.put` does,
    /// takes its own clicks, and the canvas, under it in egui's order, doesn't take them too (T17a's review).
    fn takes(&self, ui: &Ui, response: &Response, at: Pos2) -> bool {
        let ctx = ui.ctx();
        let over_another = || {
            let here = ctx
                .input(|input| input.pointer.latest_pos())
                .is_some_and(|pointer| pointer.distance(at) < 0.5);
            here && ctx.viewport(|viewport| viewport.hits.click.is_some_and(|hit| hit.id != response.id))
        };
        response.interact_rect.contains(at)
            && ctx.layer_id_at(at).is_none_or(|layer| layer == response.layer_id)
            && !over_another()
    }

    /// Lets a held primary gesture go with no edit when egui has given the pointer's drag to another widget,
    /// which then acts on it: egui picks a drag's owner where the pointer is by the pass's end.
    fn yield_to_egui(&mut self, ui: &Ui, response: &Response) {
        if self.gesture.as_ref().is_some_and(Gesture::is_primary)
            && ui.ctx().dragged_id().is_some_and(|id| id != response.id)
        {
            self.gesture = None;
        }
    }

    /// The wire a drag from input `port` pulls off: the one selected into it (the last selected, of several),
    /// since an input carries every wire into its node and the one aimed at is the one picked; else the last into
    /// it in the graph's order. The selected wires are the graph's as of this frame ([`Self::recheck`]).
    fn wire_to_pull<G: NodeGraph + ?Sized>(&self, graph: &G, port: PortRef) -> Option<Wire> {
        self.wires.iter().rev().find(|wire| wire.to == port).copied().or_else(|| last_wire_into(graph, port))
    }

    /// Follows the pointer at `at` on screen: a press that has travelled becomes a drag, and a drag moves.
    fn follow<G: NodeGraph + ?Sized>(&mut self, graph: &G, at: Pos2, output: &mut CanvasOutput) {
        let point = self.to_canvas(at);
        if let Some(Gesture::Press { at: pressed, on, shift }) = self.gesture
            && at.distance(pressed) > SLOP
        {
            let from = self.to_canvas(pressed);
            self.gesture = Some(match on {
                Hit::Port(port) => {
                    let pulled = (port.side == Side::Input).then(|| self.wire_to_pull(graph, port)).flatten();
                    let fixed = pulled.map_or(port, |wire| wire.from);
                    Gesture::Wire(HeldWire { fixed, pulled, end: point, over: None })
                }
                Hit::Node(key) => {
                    if !self.selection.contains(&key) {
                        if !shift {
                            self.selection.clear();
                            self.wires.clear();
                        }
                        self.selection.insert(key);
                        output.selection_changed = true;
                    }
                    Gesture::Move { grab: from, by: Vec2::ZERO }
                }
                Hit::Wire(_) | Hit::Empty => Gesture::Box { from, to: point, adding: shift },
            });
        }
        // A wire's end takes only a port in the pane, where its ring is drawn.
        let over = match &self.gesture {
            Some(Gesture::Wire(held)) if self.rect.contains(at) => {
                self.port_under(graph, at, held.fixed.side.other())
            }
            _ => None,
        };
        match &mut self.gesture {
            Some(Gesture::Move { grab, by }) => *by = point - *grab,
            Some(Gesture::Box { to, .. }) => *to = point,
            Some(Gesture::Wire(held)) => {
                held.end = point;
                if held.over.as_ref().map(|(port, _)| *port) != over {
                    held.over = over.map(|port| {
                        // Back where it came from is the wire as it was.
                        let verdict = if held.pulled.is_some_and(|wire| wire.to == port) {
                            Ok(())
                        } else {
                            let (from, to) = held.ends(port);
                            graph.can_connect(from, to, held.pulled.map(|wire| wire.key))
                        };
                        (port, verdict)
                    });
                }
            }
            Some(Gesture::Pan | Gesture::Press { .. }) | None => {}
        }
    }

    /// Ends the gesture as the primary button is let go, with its edits.
    fn let_go<G: NodeGraph + ?Sized>(&mut self, graph: &G, double: bool, output: &mut CanvasOutput) {
        let gesture = match self.gesture.take() {
            Some(Gesture::Pan) => {
                self.gesture = Some(Gesture::Pan);
                return;
            }
            Some(gesture) => gesture,
            None => return,
        };
        match gesture {
            Gesture::Pan => {}
            Gesture::Press { on: Hit::Node(key), shift, .. } => {
                let (before, wires) = (self.selection.clone(), self.wires.len());
                if shift {
                    if !self.selection.remove(&key) {
                        self.selection.insert(key);
                    }
                } else {
                    self.select([key]);
                }
                output.selection_changed |= self.selection != before || self.wires.len() != wires;
                // Like a wire's click, a double-click is reported only of a node it leaves selected.
                if double && self.selection.contains(&key) {
                    output.double_clicked = Some(key);
                }
            }
            Gesture::Press { on: Hit::Wire(wire), shift, .. } => {
                let (nodes, wires) = (self.selection.len(), self.wires.clone());
                if shift {
                    match self.wires.iter().position(|each| each.key == wire.key) {
                        Some(place) => {
                            self.wires.remove(place);
                        }
                        None => self.wires.push(wire),
                    }
                } else {
                    self.selection.clear();
                    self.wires.clear();
                    self.wires.push(wire);
                }
                output.selection_changed |= self.selection.len() != nodes || self.wires != wires;
                // A Shift-click that takes it away reports nothing: there's no transition to show.
                if self.wires.iter().any(|each| each.key == wire.key) {
                    output.wire_clicked = Some(wire.key);
                }
            }
            Gesture::Press { on: Hit::Empty, shift: false, .. } => {
                output.selection_changed |= !self.selection.is_empty() || !self.wires.is_empty();
                self.selection.clear();
                self.wires.clear();
            }
            Gesture::Press { .. } => {}
            Gesture::Move { by, .. } => {
                // A drag that comes back to where it began is no edit, wherever its nodes sit.
                let moved: Vec<(NodeKey, Pos2)> = if by.round() == Vec2::ZERO {
                    Vec::new()
                } else {
                    (0..graph.node_count())
                        .map(|at| graph.node(at))
                        .filter(|node| self.selection.contains(&node.key))
                        .filter_map(|node| {
                            let to = moved_to(node.at, by);
                            (to != node.at).then_some((node.key, to))
                        })
                        .collect()
                };
                if !moved.is_empty() {
                    output.layout = Some(LayoutEdit { moved });
                }
            }
            Gesture::Wire(held) => match &held.over {
                Some((port, Ok(()))) if held.pulled.is_some_and(|wire| wire.to == *port) => {}
                Some((port, Ok(()))) => {
                    let (from, to) = held.ends(*port);
                    // Asked again: the graph may have changed under a held wire.
                    if graph.can_connect(from, to, held.pulled.map(|wire| wire.key)).is_ok() {
                        output.graph.extend(held.pulled.map(|wire| GraphEdit::Disconnect(wire.key)));
                        output.graph.push(GraphEdit::Connect { from, to });
                    }
                }
                Some((_, Err(_))) => {}
                None => output.graph.extend(held.pulled.map(|wire| GraphEdit::Disconnect(wire.key))),
            },
            Gesture::Box { from, to, adding } => {
                let area = Rect::from_two_pos(from, to);
                let (before, wires) = (self.selection.clone(), self.wires.len());
                if !adding {
                    self.selection.clear();
                    self.wires.clear();
                }
                for at in 0..graph.node_count() {
                    let node = graph.node(at);
                    if area.contains_rect(node_rect(node.at, &node)) {
                        self.selection.insert(node.key);
                    }
                }
                output.selection_changed |= self.selection != before || self.wires.len() != wires;
            }
        }
    }

    /// Where `node` is drawn this frame: moved with the selection while a drag holds it.
    fn drawn_at(&self, node: &Node<'_>) -> Pos2 {
        match self.gesture {
            Some(Gesture::Move { by, .. }) if self.selection.contains(&node.key) => moved_to(node.at, by),
            _ => node.at,
        }
    }

    /// Whether ports are drawn, and so taken, at this zoom.
    fn ports_shown(&self) -> bool {
        self.view.zoom >= PORT_ZOOM
    }

    /// Where `port` is drawn this frame, on screen. `None` for a port its graph doesn't have.
    fn port_on_screen<G: NodeGraph + ?Sized>(&self, graph: &G, port: PortRef) -> Option<Pos2> {
        let node = graph.node(*self.places.get(&port.node)?);
        let count = match port.side {
            Side::Input => node.inputs,
            Side::Output => node.outputs,
        };
        (port.index < count).then(|| self.to_screen(port_point(self.drawn_at(&node), port.side, port.index)))
    }

    /// A wire's curve on screen, as drawn this frame: apart from the others between its pair by its lane, and
    /// looped over its node when it runs back to it. `None` for a wire whose ports its graph doesn't have.
    fn wire_curve<G: NodeGraph + ?Sized>(&self, graph: &G, wire: &Wire) -> Option<[Pos2; 4]> {
        let start = self.port_on_screen(graph, wire.from)?;
        let end = self.port_on_screen(graph, wire.to)?;
        let zoom = self.view.zoom;
        let lane = wire.lane as f32;
        if wire.from.node == wire.to.node {
            let lift = (SELF_LIFT + LANE_APART * lane) * zoom;
            let reach = (SELF_REACH + LANE_APART * 0.5 * lane) * zoom;
            return Some([start, start + vec2(reach, -lift), end + vec2(-reach, -lift), end]);
        }
        let [a, b, c, d] = curve(start, end, zoom);
        // Lane 0 runs as one wire would; the next ones bow further down, so each stays apart to be taken.
        let bow = vec2(0.0, LANE_APART * 1.3 * lane * zoom);
        Some([a, b + bow, c + bow, d])
    }

    /// What's under `at` on screen, the topmost first: the selection is drawn over the rest, later nodes over
    /// earlier ones, and nodes over wires.
    fn hit<G: NodeGraph + ?Sized>(&self, graph: &G, at: Pos2) -> Hit {
        let point = self.to_canvas(at);
        let reach = PORT_RADIUS + PORT_REACH / self.view.zoom;
        let ports = self.ports_shown();
        for selected in [true, false] {
            for place in (0..graph.node_count()).rev() {
                let node = graph.node(place);
                if self.selection.contains(&node.key) != selected {
                    continue;
                }
                let corner = self.drawn_at(&node);
                for (side, count) in [(Side::Input, node.inputs), (Side::Output, node.outputs)] {
                    if let Some(index) = (0..count)
                        .filter(|_| ports)
                        .find(|&index| port_point(corner, side, index).distance(point) <= reach)
                    {
                        return Hit::Port(PortRef { node: node.key, side, index });
                    }
                }
                if node_rect(corner, &node).contains(point) {
                    return Hit::Node(node.key);
                }
            }
        }
        (0..graph.wire_count())
            .rev()
            .map(|place| graph.wire(place))
            .find(|wire| {
                self.wire_curve(graph, wire).is_some_and(|points| {
                    Rect::from_points(&points).expand(WIRE_REACH).contains(at)
                        && (0..WIRE_PIECES).any(|piece| {
                            let t = |piece: usize| piece as f32 / WIRE_PIECES as f32;
                            from_segment(at, along(points, t(piece)), along(points, t(piece + 1)))
                                <= WIRE_REACH
                        })
                })
            })
            .map_or(Hit::Empty, Hit::Wire)
    }

    /// The port on `side` under `at` on screen, where ports are shown.
    fn port_under<G: NodeGraph + ?Sized>(&self, graph: &G, at: Pos2, side: Side) -> Option<PortRef> {
        if !self.ports_shown() {
            return None;
        }
        let point = self.to_canvas(at);
        let reach = PORT_RADIUS + PORT_REACH / self.view.zoom;
        (0..graph.node_count()).rev().find_map(|place| {
            let node = graph.node(place);
            let count = match side {
                Side::Input => node.inputs,
                Side::Output => node.outputs,
            };
            let corner = self.drawn_at(&node);
            (0..count)
                .find(|&index| port_point(corner, side, index).distance(point) <= reach)
                .map(|index| PortRef { node: node.key, side, index })
        })
    }
}

/// Where a node at `at` lands moved `by`: on whole canvas units, so a sidecar reads cleanly.
fn moved_to(at: Pos2, by: Vec2) -> Pos2 {
    (at + by).round()
}

/// The last wire, in the graph's order, into input `port`: the one a drag from it pulls off when none into it is
/// selected.
fn last_wire_into<G: NodeGraph + ?Sized>(graph: &G, port: PortRef) -> Option<Wire> {
    (0..graph.wire_count()).rev().map(|at| graph.wire(at)).find(|wire| wire.to == port)
}

/// The wire with `wire`'s ends and lane, as the graph has it now: how a wire held or selected across a change is
/// found again.
fn wire_again<G: NodeGraph + ?Sized>(graph: &G, wire: &Wire) -> Option<Wire> {
    (0..graph.wire_count())
        .map(|at| graph.wire(at))
        .find(|each| each.from == wire.from && each.to == wire.to && each.lane == wire.lane)
}

/// The place in the graph of the wire keyed `key`.
fn wire_place<G: NodeGraph + ?Sized>(graph: &G, key: WireKey) -> Option<usize> {
    (0..graph.wire_count()).find(|&at| graph.wire(at).key == key)
}

/// Whether the graph has `port`.
fn has_port<G: NodeGraph + ?Sized>(graph: &G, places: &HashMap<NodeKey, usize>, port: PortRef) -> bool {
    places.get(&port.node).is_some_and(|&at| {
        let node = graph.node(at);
        port.index
            < match port.side {
                Side::Input => node.inputs,
                Side::Output => node.outputs,
            }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: Rect = Rect { min: Pos2::new(40.0, 30.0), max: Pos2::new(840.0, 630.0) };

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_and_stays_in_bounds() {
        let mut view = View { origin: Pos2::new(-120.0, 75.0), zoom: 0.8 };
        let pointer = Pos2::new(512.0, 233.0);
        let under = view.to_canvas(PANE, pointer);
        for factor in [1.25, 3.0, 0.5, 0.05, 40.0, 0.9] {
            view.zoom_about(PANE, pointer, factor);
            assert!((ZOOM_MIN..=ZOOM_MAX).contains(&view.zoom), "zoom {} by {factor}", view.zoom);
            let now = view.to_canvas(PANE, pointer);
            assert!(now.distance(under) < 1e-3, "{now:?} drifted from {under:?} by {factor}");
            assert!(view.to_screen(PANE, under).distance(pointer) < 1e-3);
        }
        assert_eq!(view.zoom, ZOOM_MAX * 0.9, "the last factor applies from the bound");
        let before = view;
        for factor in [0.0, -2.0, f32::NAN, f32::INFINITY] {
            view.zoom_about(PANE, pointer, factor);
        }
        assert_eq!(view, before, "a factor that isn't a finite positive number does nothing");
    }

    #[test]
    fn panning_moves_the_canvas_with_the_pointer() {
        let mut view = View { origin: Pos2::new(10.0, -20.0), zoom: 2.5 };
        let grabbed = Pos2::new(300.0, 200.0);
        let under = view.to_canvas(PANE, grabbed);
        let by = vec2(-37.0, 52.5);
        view.pan(by);
        assert!(view.to_canvas(PANE, grabbed + by).distance(under) < 1e-4);
        view.pan(vec2(f32::NAN, 0.0));
        assert!(view.origin.is_finite());
    }

    #[test]
    fn a_fitted_view_shows_all_of_its_bounds_centred() {
        let bounds = Rect::from_min_max(Pos2::new(-500.0, 100.0), Pos2::new(3000.0, 1900.0));
        let view = View::fitting(PANE.size(), bounds);
        let shown = Rect::from_two_pos(view.to_screen(PANE, bounds.min), view.to_screen(PANE, bounds.max));
        assert!(PANE.shrink(FRAME_MARGIN - 0.01).contains_rect(shown), "{shown:?}");
        assert!((shown.center() - PANE.center()).length() < 1e-3);
        let small = View::fitting(PANE.size(), Rect::from_min_size(Pos2::ZERO, vec2(10.0, 10.0)));
        assert_eq!(small.zoom, 1.0, "a small graph is shown at its size, not blown up");
    }

    #[test]
    fn ports_sit_on_their_sides_one_row_apart() {
        let at = Pos2::new(100.0, 50.0);
        let size = node_size(3, 1);
        assert_eq!(size, vec2(NODE_WIDTH, TITLE_HEIGHT + 3.0 * ROW_HEIGHT + FOOT));
        assert_eq!(port_point(at, Side::Input, 0).x, at.x);
        assert_eq!(port_point(at, Side::Output, 0).x, at.x + NODE_WIDTH);
        assert_eq!(port_point(at, Side::Input, 2).y - port_point(at, Side::Input, 1).y, ROW_HEIGHT);
        assert!(port_point(at, Side::Input, 2).y < at.y + size.y);
        assert_eq!(moved_to(Pos2::new(10.4, -3.6), vec2(0.2, 0.0)), Pos2::new(11.0, -4.0));
    }

    /// Two nodes with two wires between the same pair, as graph v2's transitions may be.
    struct Parallel;

    const PARALLEL: [Wire; 2] = {
        let from = PortRef { node: NodeKey(1), side: Side::Output, index: 0 };
        let to = PortRef { node: NodeKey(2), side: Side::Input, index: 0 };
        [Wire { key: WireKey(0), from, to, lane: 0 }, Wire { key: WireKey(1), from, to, lane: 1 }]
    };

    impl NodeGraph for Parallel {
        fn revision(&self) -> u64 {
            7
        }

        fn node_count(&self) -> usize {
            2
        }

        fn node(&self, at: usize) -> Node<'_> {
            let key = NodeKey(at as u64 + 1);
            Node {
                key,
                title: "node",
                at: Pos2::new(at as f32 * 300.0, 0.0),
                inputs: at,
                outputs: 1 - at,
                ring: None,
            }
        }

        fn port(&self, _: usize, _: Side, _: usize) -> Port<'_> {
            Port { name: "pose", ty: "pose" }
        }

        fn wire_count(&self) -> usize {
            PARALLEL.len()
        }

        fn wire(&self, at: usize) -> Wire {
            PARALLEL[at]
        }

        fn can_connect(&self, _: PortRef, _: PortRef, _: Option<WireKey>) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn replacing_a_wire_with_a_node_notifies_once() {
        let mut canvas = Canvas::new();
        let ctx = egui::Context::default();
        let draw = |canvas: &mut Canvas| {
            let mut changed = false;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                changed |= canvas.show(ui, &Parallel).selection_changed;
            });
            changed
        };
        draw(&mut canvas);
        canvas.select_wires(&Parallel, [WireKey(0)]);
        assert!(draw(&mut canvas));
        canvas.select([NodeKey(1)]);
        assert!(draw(&mut canvas));
        assert!(!draw(&mut canvas));
        canvas.select([NodeKey(1)]);
        assert!(!draw(&mut canvas));
        assert_eq!(canvas.selected_wires().count(), 0);
    }

    /// A drag from an input pulls the wire selected into it, the last selected of several, and with none into it
    /// selected the last into it in the graph's order.
    #[test]
    fn a_pull_from_an_input_takes_the_selected_wire_into_it_else_the_last() {
        let mut canvas = Canvas::new();
        let input = PARALLEL[0].to;
        assert_eq!(canvas.wire_to_pull(&Parallel, input), Some(PARALLEL[1]), "nothing selected: the last in");
        canvas.wires = vec![PARALLEL[0]];
        assert_eq!(
            canvas.wire_to_pull(&Parallel, input),
            Some(PARALLEL[0]),
            "the selected one, though earlier"
        );
        canvas.wires = vec![PARALLEL[0], PARALLEL[1]];
        assert_eq!(canvas.wire_to_pull(&Parallel, input), Some(PARALLEL[1]), "of several, the last selected");
        let elsewhere = PortRef { node: NodeKey(1), side: Side::Input, index: 0 };
        canvas.wires = vec![Wire { to: elsewhere, ..PARALLEL[0] }];
        assert_eq!(
            canvas.wire_to_pull(&Parallel, input),
            Some(PARALLEL[1]),
            "one into another input: the last in"
        );
        assert_eq!(canvas.wire_to_pull(&Parallel, elsewhere), canvas.wires.first().copied());
    }

    #[test]
    fn deleting_the_selected_wires_keeps_their_keys_at_the_revision_they_were_selected_at() {
        let mut canvas = Canvas::new();
        canvas.revision = Some(Parallel.revision());
        canvas.wires = vec![PARALLEL[0]];
        assert_eq!(
            canvas.delete_selected_wires(&Parallel),
            [GraphEdit::Disconnect(WireKey(0))],
            "the earlier of two parallel wires, by its lane"
        );
        assert!(canvas.wires.is_empty() && std::mem::take(&mut canvas.changed), "cleared, to say next frame");
        canvas.wires = vec![PARALLEL[0], PARALLEL[1], PARALLEL[0]];
        assert_eq!(
            canvas.delete_selected_wires(&Parallel),
            [GraphEdit::Disconnect(WireKey(1)), GraphEdit::Disconnect(WireKey(0))],
            "each once, the latest first"
        );
        canvas.changed = false;
        assert!(canvas.delete_selected_wires(&Parallel).is_empty());
        assert!(!canvas.changed, "nothing selected, nothing changed");
    }
}
