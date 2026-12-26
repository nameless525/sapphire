//! A cue's tree as a start walks it (M6 U4a): [`CuePlan`], made once as the cue is added, and the sounds a start
//! picks from its one number and the parameters it was asked with; and what its voices follow as they play (M6
//! U4b): its curves, and the shares of the blends above them.
//!
//! The tree is laid out flat, in the order a document names its nodes, each knowing where the nodes under it end,
//! with what each random node and sequence remembers beside it: a start walks it allocating nothing.
//!
//! **The draws.** A start draws the same count of numbers from the caller's [`CueRandom`] whatever its tree, so a
//! cue's shape moves no other cue's picks. Only the pick's number reaches the tree: the first random node the walk
//! reaches takes it as it is, which is how a version 2 cue's list read it, and each later one takes the next
//! number of a [`CueRng`] seeded by it.
//!
//! **Where a parameter's value comes from** ([`Inputs`], M6 U4b), for a switch, a blend and a curve alike: the
//! voice's emitter's own ([`Emitter::parameters`](crate::Emitter::parameters)), or else the frame's
//! ([`AudioFrame::parameters`](crate::AudioFrame::parameters)), or else the start's request's
//! ([`CueRequest::parameters`](crate::CueRequest::parameters)), the first that has one of the kind it reads. With
//! none, a switch plays its default, a blend its first point and a curve reads its own default. What moves while
//! a voice plays wins over what it started with, so a game that sets a parameter on its emitter or its frame is
//! heard whatever the start was asked with.

use sapphire_assets::AssetId;
use sapphire_assets::cue::{
    Cue, CueCurve, CueNode, CurveTarget, LOW_PASS_RANGE, MAX_AVOID_REPEAT, MAX_CUE_CURVES, MAX_CURVE_POINTS,
    MAX_START_SOUNDS, MAX_TREE_DEPTH, MAX_VOLUME_DB, PITCH_RANGE, SILENCE_DB,
};
use sapphire_core::Name;

use crate::rng::{CueRandom, CueRng};

/// The most parameters a cue can be asked for with at once.
pub const MAX_CUE_PARAMETERS: usize = 4;

/// The most parameters an emitter carries at once (M6 U4b): its own, which its voices read first.
pub const MAX_EMITTER_PARAMETERS: usize = 4;

/// The most parameters a frame carries at once (M6 U4b): the game's, every voice's after its emitter's (the
/// weather's wind, gusts, rain and thunder, the ground's wetness, the hour).
pub const MAX_FRAME_PARAMETERS: usize = 16;

/// The parameter a footstep's surface is named by, which the shipped `step` cue switches on: `stone`, `grass`.
/// A foot contact supplies the ground's case when known. An unclassified contact leaves it
/// unset and the switch plays its default.
pub const SURFACE: Name = Name::new("surface");

/// The hour of the day, 0 up to 24, a zone's ambience sets on every frame (M6 U7): what a bed's curves read to
/// thin its birds at dusk.
pub const HOUR: Name = Name::new("hour");
/// How wet the ground is, 0 dry to 1 soaked (M6 U7, Y2's `wetness` as the frame shows it): drips and puddle
/// splashes.
pub const WETNESS: Name = Name::new("wetness");
/// How hard it rains or snows, 0 to 1 (M6 U7, the weather's states' `precipitation`).
pub const PRECIPITATION: Name = Name::new("precipitation");
/// How windy the weather's states say it is, 0 to 1 (M6 U7, their `wind`): the weather's own, apart from the air.
pub const WIND: Name = Name::new("wind");
/// How fast the air moves at the listener (M6 U7, Y3's `wind_speed`): 0 calm, 1 the breeze foliage is authored
/// at, a gale a few.
pub const WIND_SPEED: Name = Name::new("wind_speed");
/// A gust's rise at the listener (M6 U7), Y3's `gust` weighted by the air's speed up to the breeze's (1): so a gust
/// in calm air is 0, whatever the swell's share says.
pub const GUST: Name = Name::new("gust");
/// How much thunder the weather's states hold, 0 to 1 (M6 U7, their `thunder`).
pub const THUNDER: Name = Name::new("thunder");
/// How far the listener is inside a room that isn't outdoors, 0 out to 1 in (M6 U7, U5's rooms), moving over the
/// room's fade.
pub const INDOORS: Name = Name::new("indoors");

/// A parameter's value: a number for a blend or a curve, a case's name for a switch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParameterValue {
    Number(f32),
    Case(Name),
}

/// Named parameters, `N` at most: plain data, so a request, an emitter and a frame stay copies, and nothing
/// allocates. See [`CueParameters`], [`EmitterParameters`] and [`FrameParameters`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parameters<const N: usize> {
    entries: [Option<(Name, ParameterValue)>; N],
}

/// The parameters a cue is asked for with, by name, [`MAX_CUE_PARAMETERS`] at most: what its switches and blends
/// read at the start, and its curves and blends after, when nothing live names them.
pub type CueParameters = Parameters<MAX_CUE_PARAMETERS>;

/// An emitter's own parameters (M6 U4b), [`MAX_EMITTER_PARAMETERS`] at most: read first by its voices.
pub type EmitterParameters = Parameters<MAX_EMITTER_PARAMETERS>;

/// A frame's parameters (M6 U4b), [`MAX_FRAME_PARAMETERS`] at most: the game's, read by every voice after its
/// emitter's.
pub type FrameParameters = Parameters<MAX_FRAME_PARAMETERS>;

impl<const N: usize> Parameters<N> {
    /// None: every switch plays its default, every blend its first point and every curve its default.
    pub const NONE: Self = Self { entries: [None; N] };

    /// These, with `name` set to `value`. Building a set past its `N` is a mistake in the caller: a debug build
    /// says so, and a release build leaves the value out, as [`Self::set`] does.
    #[must_use]
    pub fn with(mut self, name: Name, value: ParameterValue) -> Self {
        let set = self.set(name, value);
        debug_assert!(set, "no room for another parameter: {N} at most");
        self
    }

    /// Sets `name` to `value`, in place of what it was: whether there was room for it.
    pub fn set(&mut self, name: Name, value: ParameterValue) -> bool {
        let slot = self
            .entries
            .iter()
            .position(|entry| entry.is_some_and(|(held, _)| held == name))
            .or_else(|| self.entries.iter().position(Option::is_none));
        if let Some(slot) = slot {
            self.entries[slot] = Some((name, value));
        }
        slot.is_some()
    }

    /// `name`'s value, if it has one.
    #[must_use]
    pub fn get(&self, name: Name) -> Option<ParameterValue> {
        self.entries.iter().flatten().find(|(held, _)| *held == name).map(|&(_, value)| value)
    }

    /// `name`'s value if it's a number, and a finite one: what a curve reads, and a score's intensity (M6 U9).
    pub(crate) fn number(&self, name: Name) -> Option<f32> {
        match self.get(name) {
            Some(ParameterValue::Number(value)) if value.is_finite() => Some(value),
            _ => None,
        }
    }

    /// `name`'s value if it's a case.
    fn case(&self, name: Name) -> Option<Name> {
        match self.get(name) {
            Some(ParameterValue::Case(case)) => Some(case),
            _ => None,
        }
    }
}

impl<const N: usize> Default for Parameters<N> {
    fn default() -> Self {
        Self::NONE
    }
}

/// Where a voice's parameters come from, in the order they're read (M6 U4b; see the [module docs](self)).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Inputs<'a> {
    /// The voice's emitter's own, if it's on one.
    pub(crate) emitter: Option<&'a EmitterParameters>,
    pub(crate) frame: &'a FrameParameters,
    /// What its start was asked with.
    pub(crate) start: &'a CueParameters,
}

impl Inputs<'_> {
    /// `name`'s number from the first that has one.
    fn number(&self, name: Name) -> Option<f32> {
        self.emitter
            .and_then(|emitter| emitter.number(name))
            .or_else(|| self.frame.number(name))
            .or_else(|| self.start.number(name))
    }

    /// `name`'s case from the first that has one.
    fn case(&self, name: Name) -> Option<Name> {
        self.emitter
            .and_then(|emitter| emitter.case(name))
            .or_else(|| self.frame.case(name))
            .or_else(|| self.start.case(name))
    }
}

/// The blends above a sound a start picked (M6 U4b): each by its node and the node under it on the way to the
/// sound, so the sound's share can follow each blend's parameter as it plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BlendPath {
    steps: [(u16, u16); MAX_TREE_DEPTH],
    len: u8,
}

impl BlendPath {
    pub(crate) const NONE: Self = Self { steps: [(0, 0); MAX_TREE_DEPTH], len: 0 };

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The path, through one more blend: past [`MAX_TREE_DEPTH`] it's left as it is, which a checked cue never
    /// reaches.
    fn through(mut self, blend: usize, child: usize) -> Self {
        if let Some(step) = self.steps.get_mut(usize::from(self.len)) {
            *step = (blend as u16, child as u16);
            self.len += 1;
        }
        self
    }

    fn steps(&self) -> &[(u16, u16)] {
        &self.steps[..usize::from(self.len)]
    }
}

/// A sound a start plays: with what the tree takes off its gain in decibels (its blends' shares) and the blends
/// that took it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pick {
    pub(crate) sound: AssetId,
    pub(crate) tree_db: f32,
    pub(crate) blends: BlendPath,
}

/// The sounds a start plays, in the order the walk reached them: [`MAX_START_SOUNDS`] at most.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Picks {
    sounds: [Pick; MAX_START_SOUNDS],
    len: usize,
}

impl Picks {
    const NONE: Self = Self {
        sounds: [Pick { sound: AssetId::from_bytes([0; 16]), tree_db: 0.0, blends: BlendPath::NONE };
            MAX_START_SOUNDS],
        len: 0,
    };

    pub(crate) fn as_slice(&self) -> &[Pick] {
        &self.sounds[..self.len]
    }

    /// Past [`MAX_START_SOUNDS`] a sound is left out: a checked cue never reaches it.
    fn push(&mut self, pick: Pick) {
        if let Some(slot) = self.sounds.get_mut(self.len) {
            *slot = pick;
            self.len += 1;
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Sound(AssetId),
    Random {
        avoid: u8,
    },
    Sequence,
    Layer,
    /// The case played with no value, or one it hasn't, by its place among the cases.
    Switch {
        on: Name,
        default: usize,
    },
    Blend {
        on: Name,
    },
}

/// What a node's parent reads of it.
#[derive(Clone, Copy, Debug)]
enum Edge {
    None,
    /// Its chance in a random node.
    Weight(u32),
    /// Its case in a switch.
    Case(Name),
    /// Its point in a blend.
    At(f32),
}

#[derive(Clone, Copy, Debug)]
struct Node {
    kind: Kind,
    edge: Edge,
    /// One past the last of the nodes under it.
    end: usize,
}

/// What a node remembers from start to start.
#[derive(Clone, Copy, Debug, Default)]
struct Memory {
    /// A random node's last picks, by place among the nodes under it, the latest first.
    recent: [u16; MAX_AVOID_REPEAT as usize],
    /// How many of `recent` there are yet.
    kept: u8,
    /// A sequence's next, by place.
    next: u16,
}

impl Memory {
    fn remember(&mut self, place: u16) {
        self.recent.copy_within(..usize::from(MAX_AVOID_REPEAT) - 1, 1);
        self.recent[0] = place;
        self.kept = (self.kept + 1).min(MAX_AVOID_REPEAT);
    }
}

/// Only decisions along the paths to a start's sounds can move its history.
pub(crate) struct Choices {
    nodes: [(u16, u16); MAX_TREE_DEPTH * MAX_START_SOUNDS],
    len: usize,
}

/// A cue's curve, laid out for reading a frame (M6 U4b): its points, a low-pass's along the log of frequency.
#[derive(Clone, Copy, Debug)]
struct CurvePlan {
    on: Name,
    target: CurveTarget,
    points: [(f32, f32); MAX_CURVE_POINTS],
    len: usize,
    default: f32,
}

impl CurvePlan {
    fn new(curve: &CueCurve) -> Self {
        let mut points = [(0.0, 0.0); MAX_CURVE_POINTS];
        let len = curve.points.len().min(MAX_CURVE_POINTS);
        for (slot, point) in points.iter_mut().zip(&curve.points) {
            let value = if curve.target == CurveTarget::LowPass { point.value.log2() } else { point.value };
            *slot = (point.at, value);
        }
        Self { on: Name::new(&curve.on), target: curve.target, points, len, default: curve.default }
    }

    /// Its value at `x`, straight between points and held past its ends; a low-pass's as a log of hertz. None with
    /// no points, which a checked cue hasn't.
    fn at(&self, x: f32) -> Option<f32> {
        let points = &self.points[..self.len];
        let (&first, &last) = (points.first()?, points.last()?);
        if x <= first.0 {
            return Some(first.1);
        }
        if x >= last.0 {
            return Some(last.1);
        }
        let pair = points.windows(2).find(|pair| x <= pair[1].0)?;
        let ((from, low), (to, high)) = (pair[0], pair[1]);
        Some(low + (high - low) * ((x - from) / (to - from)))
    }
}

/// What a voice's curves and blends make of it now (M6 U4b), on top of what it started with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Followed {
    /// Its blends' shares, in decibels: what [`Pick::tree_db`] was at the start.
    pub(crate) tree_db: f32,
    /// The volume curves' decibels, added, [`MAX_VOLUME_DB`] at most.
    pub(crate) gain_db: f32,
    /// The pitch curves' rates, multiplied, within the pitch a cue may ask for.
    pub(crate) pitch: f32,
    /// The lowest of the low-pass curves' cutoffs, [`f32::INFINITY`] for open.
    pub(crate) low_pass_hz: f32,
    /// The send curves' decibels, added, [`MAX_VOLUME_DB`] at most.
    pub(crate) send_db: f32,
}

impl Followed {
    /// Nothing followed: the voice as it started.
    pub(crate) const NONE: Self =
        Self { tree_db: 0.0, gain_db: 0.0, pitch: 1.0, low_pass_hz: f32::INFINITY, send_db: 0.0 };
}

/// A low-pass this near the voice filter's top, or above it, is open: what rounding through the log of hertz
/// leaves of a point at the top.
const OPEN_SHARE: f32 = 1.0 - 1e-5;

/// A cue's tree, laid out for starts, and its curves. See the [module docs](self).
#[derive(Clone, Debug)]
pub(crate) struct CuePlan {
    nodes: Vec<Node>,
    /// What each node remembers from the starts let in.
    memory: Vec<Memory>,
    /// Provisional history lets later requests in the same update see earlier picks.
    pending: Vec<Memory>,
    /// The nodes the last pick moved on: each at most once, so never more than the nodes.
    touched: Vec<(usize, Memory)>,
    frame: u64,
    /// A loop's blends play every point, so a share can move across them all (M6 U4b).
    every_point: bool,
    curves: [Option<CurvePlan>; MAX_CUE_CURVES],
}

impl CuePlan {
    /// The plan of `cue`'s tree and curves, remembering nothing yet. Load-time work.
    pub(crate) fn new(cue: &Cue) -> Self {
        let mut nodes = Vec::new();
        lay_out(&cue.play, Edge::None, &mut nodes);
        let memory = vec![Memory::default(); nodes.len()];
        let touched = Vec::with_capacity(nodes.len());
        let mut curves = [None; MAX_CUE_CURVES];
        for (slot, curve) in curves.iter_mut().zip(&cue.curves) {
            *slot = Some(CurvePlan::new(curve));
        }
        Self { nodes, pending: memory.clone(), memory, touched, frame: 0, every_point: cue.looped, curves }
    }

    /// Whether it has curves: its voices follow them as they play.
    pub(crate) fn has_curves(&self) -> bool {
        self.curves[0].is_some()
    }

    /// Reset only plans used this update, once per plan. Rejected starts leave no history.
    pub(crate) fn begin_frame(&mut self, frame: u64) {
        if self.frame != frame {
            self.pending.copy_from_slice(&self.memory);
            self.touched.clear();
            self.frame = frame;
        }
    }

    /// Save the choices made by this request until the mixer decides which starts survive.
    pub(crate) fn propose(&mut self) -> Choices {
        let mut choices = Choices { nodes: [(0, 0); MAX_TREE_DEPTH * MAX_START_SOUNDS], len: 0 };
        for (slot, &(at, _)) in choices.nodes.iter_mut().zip(&self.touched) {
            let selected = self.pending[at];
            let next = match self.nodes[at].kind {
                Kind::Sequence => selected.next,
                _ => selected.recent[0],
            };
            *slot = (at as u16, next);
            choices.len += 1;
        }
        self.touched.clear();
        choices
    }

    pub(crate) fn confirm(&mut self, choices: &Choices) {
        for &(at, selected) in &choices.nodes[..choices.len] {
            let at = usize::from(at);
            match self.nodes[at].kind {
                Kind::Sequence => self.memory[at].next = selected,
                _ => self.memory[at].remember(selected),
            }
        }
    }

    /// What a start plays, with `number` its pick's draw and its parameters read from `inputs`. The random nodes
    /// and sequences it reaches remember what they played only once [`Self::confirm`] accepts the start.
    /// Allocates nothing.
    pub(crate) fn pick(&mut self, number: u32, inputs: &Inputs<'_>) -> Picks {
        self.settle(false);
        let mut walk = Walk {
            nodes: &self.nodes,
            memory: &mut self.pending,
            touched: &mut self.touched,
            inputs,
            every_point: self.every_point,
            numbers: Numbers { first: Some(number), rest: CueRng::new(u64::from(number)) },
            picks: Picks::NONE,
        };
        if !walk.nodes.is_empty() {
            walk.walk(0, 0.0, BlendPath::NONE);
        }
        walk.picks
    }

    /// Keeps what the last pick's nodes remember if its start was `let_in`, and otherwise forgets it, so a start
    /// refused moves no sequence on and counts toward no avoid-repeat.
    pub(crate) fn settle(&mut self, let_in: bool) {
        for &(at, before) in &self.touched {
            if let_in {
                self.memory[at] = self.pending[at];
            } else {
                self.pending[at] = before;
            }
        }
        self.touched.clear();
    }

    /// What the voice of a sound under `blends` makes of its curves and blends with `inputs` now (M6 U4b): its
    /// blends' shares, each at its parameter's value, summed in the order the start's walk summed them, so the
    /// same values give the start's own decibels exactly; and its curves combined by target. Allocates nothing.
    pub(crate) fn follow(&self, blends: &BlendPath, inputs: &Inputs<'_>) -> Followed {
        let mut followed = Followed::NONE;
        for &(blend, child) in blends.steps() {
            let (blend, child) = (usize::from(blend), usize::from(child));
            let Some(node) = self.nodes.get(blend) else { continue };
            let Kind::Blend { on } = node.kind else { continue };
            let share = sounding(&self.nodes, blend, value_of(inputs, on))
                .into_iter()
                .flatten()
                .find_map(|(sounding, share_db)| (sounding == child).then_some(share_db))
                .unwrap_or(SILENCE_DB);
            followed.tree_db += share;
        }
        let (mut gain_db, mut pitch, mut low_pass, mut send_db) = (0.0, 1.0, f32::INFINITY, 0.0);
        // A curve at the floor is no amplitude at all, which no other curve's boost can bring back.
        let level = |value: f32| if value > SILENCE_DB { value } else { f32::NEG_INFINITY };
        for curve in self.curves.iter().flatten() {
            let x = inputs.number(curve.on).unwrap_or(curve.default);
            let Some(value) = curve.at(x) else { continue };
            match curve.target {
                CurveTarget::Volume => gain_db += level(value),
                CurveTarget::Pitch => pitch *= value,
                CurveTarget::LowPass => low_pass = low_pass.min(value.exp2()),
                CurveTarget::Send => send_db += level(value),
            }
        }
        followed.gain_db = gain_db.clamp(SILENCE_DB, MAX_VOLUME_DB);
        followed.send_db = send_db.clamp(SILENCE_DB, MAX_VOLUME_DB);
        followed.pitch = pitch.clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end());
        let open = *LOW_PASS_RANGE.end();
        followed.low_pass_hz =
            if low_pass >= open * OPEN_SHARE { f32::INFINITY } else { low_pass.max(*LOW_PASS_RANGE.start()) };
        followed
    }
}

fn lay_out(node: &CueNode, edge: Edge, nodes: &mut Vec<Node>) {
    let at = nodes.len();
    let kind = match node {
        CueNode::Sound(sound) => Kind::Sound(*sound),
        CueNode::Random(random) => Kind::Random { avoid: random.avoid_repeat },
        CueNode::Sequence(_) => Kind::Sequence,
        CueNode::Layer(_) => Kind::Layer,
        CueNode::Switch(switch) => Kind::Switch {
            on: Name::new(&switch.on),
            default: switch.cases.iter().position(|case| case.when == switch.default).unwrap_or(0),
        },
        CueNode::Blend(blend) => Kind::Blend { on: Name::new(&blend.on) },
    };
    nodes.push(Node { kind, edge, end: at + 1 });
    match node {
        CueNode::Sound(_) => {}
        CueNode::Random(random) => {
            for (index, child) in random.of.iter().enumerate() {
                let weight = random.weights.get(index).map_or(1, |&weight| u32::from(weight));
                lay_out(child, Edge::Weight(weight), nodes);
            }
        }
        CueNode::Sequence(children) | CueNode::Layer(children) => {
            for child in children {
                lay_out(child, Edge::None, nodes);
            }
        }
        CueNode::Switch(switch) => {
            for case in &switch.cases {
                lay_out(&case.play, Edge::Case(Name::new(&case.when)), nodes);
            }
        }
        CueNode::Blend(blend) => {
            for point in &blend.points {
                lay_out(&point.play, Edge::At(point.at), nodes);
            }
        }
    }
    nodes[at].end = nodes.len();
}

/// The numbers a start's random nodes take: its pick's draw, then a stream seeded by it.
struct Numbers {
    first: Option<u32>,
    rest: CueRng,
}

impl Numbers {
    fn next(&mut self) -> u32 {
        self.first.take().unwrap_or_else(|| self.rest.next_u32())
    }
}

/// The places of the nodes right under the node at `at`, in order.
fn children(nodes: &[Node], at: usize) -> impl Iterator<Item = usize> + '_ {
    let end = nodes[at].end;
    let within = move |child: usize| Some(child).filter(|&child| child < end);
    std::iter::successors(within(at + 1), move |&child| within(nodes[child].end))
}

/// A blend's parameter as `inputs` give it: with no number, below every point, so the first plays.
fn value_of(inputs: &Inputs<'_>, on: Name) -> f32 {
    inputs.number(on).unwrap_or(f32::NEG_INFINITY)
}

/// The nodes under the blend at `at` that sound at `value`, each with its share in decibels: the points either
/// side of it by equal power, or the nearest alone at 0. A share of nothing is [`SILENCE_DB`].
fn sounding(nodes: &[Node], at: usize, value: f32) -> [Option<(usize, f32)>; 2] {
    let point = |child: usize| match nodes[child].edge {
        Edge::At(point) => point,
        _ => 0.0,
    };
    // The last point below the value, and the first at or above it.
    let mut below = None;
    let above = children(nodes, at).find(|&child| {
        let reached = value <= point(child);
        if !reached {
            below = Some(child);
        }
        reached
    });
    match (below, above) {
        (Some(only), None) | (None, Some(only)) => [Some((only, 0.0)), None],
        (Some(below), Some(above)) => {
            let (from, to) = (point(below), point(above));
            let angle = ((value - from) / (to - from)).clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
            let share_db =
                |share: f32| if share > 0.0 { (20.0 * share.log10()).max(SILENCE_DB) } else { SILENCE_DB };
            [Some((below, share_db(angle.cos()))), Some((above, share_db(angle.sin())))]
        }
        (None, None) => [None, None],
    }
}

struct Walk<'a> {
    nodes: &'a [Node],
    memory: &'a mut [Memory],
    touched: &'a mut Vec<(usize, Memory)>,
    inputs: &'a Inputs<'a>,
    /// Every point of a blend plays, the ones its value is away from silent.
    every_point: bool,
    numbers: Numbers,
    picks: Picks,
}

impl Walk<'_> {
    /// Plays the node at `at`, its sounds `gain_db` down, under `blends`.
    fn walk(&mut self, at: usize, gain_db: f32, blends: BlendPath) {
        let nodes = self.nodes;
        match nodes[at].kind {
            Kind::Sound(sound) => self.picks.push(Pick { sound, tree_db: gain_db, blends }),
            Kind::Layer => {
                for child in children(nodes, at) {
                    self.walk(child, gain_db, blends);
                }
            }
            Kind::Random { avoid } => {
                if let Some(child) = self.pick_random(at, avoid) {
                    self.walk(child, gain_db, blends);
                }
            }
            Kind::Sequence => {
                let count = children(nodes, at).count();
                // A walk reaches each node once, so each is touched at most once.
                self.touched.push((at, self.memory[at]));
                let memory = &mut self.memory[at];
                let place = usize::from(memory.next) % count.max(1);
                memory.next = ((place + 1) % count.max(1)) as u16;
                if let Some(child) = children(nodes, at).nth(place) {
                    self.walk(child, gain_db, blends);
                }
            }
            Kind::Switch { on, default } => {
                let case = self.inputs.case(on).and_then(|case| {
                    children(nodes, at)
                        .find(|&child| matches!(nodes[child].edge, Edge::Case(name) if name == case))
                });
                if let Some(child) = case.or_else(|| children(nodes, at).nth(default)) {
                    self.walk(child, gain_db, blends);
                }
            }
            Kind::Blend { on } => self.blend(at, on, gain_db, blends),
        }
    }

    /// The random node at `at`'s pick, by weight among the nodes under it but its last `avoid`, remembered.
    fn pick_random(&mut self, at: usize, avoid: u8) -> Option<usize> {
        let nodes = self.nodes;
        let count = children(nodes, at).count();
        self.touched.push((at, self.memory[at]));
        let memory = &mut self.memory[at];
        // Never so many that nothing is left to pick.
        let avoid = usize::from(avoid.min(MAX_AVOID_REPEAT))
            .min(count.saturating_sub(1))
            .min(usize::from(memory.kept));
        let recent = &memory.recent[..avoid];
        let weight = |child: usize| match nodes[child].edge {
            Edge::Weight(weight) => weight,
            _ => 1,
        };
        let open = || children(nodes, at).enumerate().filter(|(place, _)| !recent.contains(&(*place as u16)));
        let total: u32 = open().map(|(_, child)| weight(child)).sum();
        if total == 0 {
            return None;
        }
        let mut target = self.numbers.next() % total;
        let (place, child) = open().find(|&(_, child)| {
            let weight = weight(child);
            let here = target < weight;
            target = target.wrapping_sub(weight);
            here
        })?;
        memory.remember(place as u16);
        Some(child)
    }

    /// Plays the blend at `at`: the points either side of `on`'s value by equal power, or the nearest alone; in a
    /// loop, every point, those away from the value silent until it reaches them.
    fn blend(&mut self, at: usize, on: Name, gain_db: f32, blends: BlendPath) {
        let nodes = self.nodes;
        let sounding = sounding(nodes, at, value_of(self.inputs, on));
        if self.every_point {
            for child in children(nodes, at) {
                let share_db = sounding
                    .into_iter()
                    .flatten()
                    .find_map(|(node, share_db)| (node == child).then_some(share_db))
                    .unwrap_or(SILENCE_DB);
                self.walk(child, gain_db + share_db, blends.through(at, child));
            }
            return;
        }
        for (node, share_db) in sounding.into_iter().flatten() {
            if share_db > SILENCE_DB {
                self.walk(node, gain_db + share_db, blends.through(at, node));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::cue::{BlendNode, BlendPoint, CurvePoint, RandomNode, SwitchCase, SwitchNode};

    use super::*;

    fn sound(n: u8) -> AssetId {
        AssetId::from_bytes([n; 16])
    }

    fn sounds(picks: &Picks) -> Vec<AssetId> {
        picks.as_slice().iter().map(|pick| pick.sound).collect()
    }

    /// Each sound picked, with what the tree takes off its gain.
    fn shares(picks: &Picks) -> Vec<(AssetId, f32)> {
        picks.as_slice().iter().map(|pick| (pick.sound, pick.tree_db)).collect()
    }

    /// The plan of a one-shot cue playing `node`.
    fn plan_of(node: &CueNode) -> CuePlan {
        CuePlan::new(&Cue { play: node.clone(), ..Cue::default() })
    }

    /// What a start asked with `parameters` alone picks, left to settle.
    fn pick(plan: &mut CuePlan, number: u32, parameters: &CueParameters) -> Picks {
        let frame = FrameParameters::NONE;
        plan.pick(number, &Inputs { emitter: None, frame: &frame, start: parameters })
    }

    /// A start let in: what it picks, remembered.
    fn play(plan: &mut CuePlan, number: u32, parameters: &CueParameters) -> Picks {
        let picks = pick(plan, number, parameters);
        plan.settle(true);
        picks
    }

    fn random(of: Vec<CueNode>, weights: Vec<u16>, avoid_repeat: u8) -> CueNode {
        CueNode::Random(RandomNode { of, weights, avoid_repeat })
    }

    /// A list read as a random node picks the sound its number's remainder names, as version 2 did.
    #[test]
    fn an_even_random_node_picks_by_the_remainder() {
        let list: Vec<AssetId> = (1..=5).map(sound).collect();
        let mut plan = plan_of(&CueNode::one_of(list.clone()));
        let mut rng = CueRng::new(9);
        for _ in 0..500 {
            let number = rng.next_u32();
            assert_eq!(
                sounds(&play(&mut plan, number, &CueParameters::NONE)),
                [list[number as usize % list.len()]]
            );
        }
    }

    /// Over 1,000 draws a random node never picks one of its last `avoid_repeat`, by weight or evenly, and still
    /// picks every one it has.
    #[test]
    fn avoid_repeat_holds_over_a_thousand_draws() {
        for (count, weights, avoid) in
            [(2, vec![], 1), (5, vec![], 1), (5, vec![], 3), (5, vec![9, 1, 1, 1, 1], 2), (9, vec![], 8)]
        {
            let of = (0..count).map(|n| CueNode::Sound(sound(n))).collect();
            let mut plan = plan_of(&random(of, weights.clone(), avoid));
            let mut rng = CueRng::new(u64::from(avoid) * 31 + u64::from(count));
            let draws: Vec<AssetId> = (0..1000)
                .map(|_| sounds(&play(&mut plan, rng.next_u32(), &CueParameters::NONE))[0])
                .collect();
            for (at, pick) in draws.iter().enumerate() {
                let window = &draws[at.saturating_sub(usize::from(avoid))..at];
                assert!(
                    !window.contains(pick),
                    "{count} of {weights:?}, avoiding {avoid}: draw {at} repeats"
                );
            }
            for n in 0..count {
                assert!(draws.contains(&sound(n)), "{count} of {weights:?}, avoiding {avoid}: never {n}");
            }
        }
    }

    #[test]
    fn weights_share_the_picks_out() {
        let mut plan =
            plan_of(&random(vec![CueNode::Sound(sound(1)), CueNode::Sound(sound(2))], vec![3, 1], 0));
        let mut rng = CueRng::new(4);
        let firsts = (0..4000)
            .filter(|_| sounds(&play(&mut plan, rng.next_u32(), &CueParameters::NONE))[0] == sound(1))
            .count();
        assert!((2900..3100).contains(&firsts), "{firsts} of 4000 at three to one");
    }

    #[test]
    fn a_sequence_goes_round_and_a_layer_plays_all() {
        let three = || (1..=3).map(|n| CueNode::Sound(sound(n))).collect::<Vec<_>>();
        let mut plan = plan_of(&CueNode::Sequence(three()));
        let played: Vec<_> = (0..7).map(|n| sounds(&play(&mut plan, n, &CueParameters::NONE))[0]).collect();
        assert_eq!(played, [1, 2, 3, 1, 2, 3, 1].map(sound));
        let mut plan = plan_of(&CueNode::Layer(three()));
        assert_eq!(sounds(&play(&mut plan, 0, &CueParameters::NONE)), [1, 2, 3].map(sound));
    }

    /// M6 U4a: a start refused after its pick moves no sequence on and counts toward no avoid-repeat.
    #[test]
    fn a_refused_start_is_forgotten() {
        let three = || (1..=3).map(|n| CueNode::Sound(sound(n))).collect::<Vec<_>>();
        let mut plan = plan_of(&CueNode::Sequence(three()));
        let mut played = Vec::new();
        for n in 0..6 {
            let picks = pick(&mut plan, n, &CueParameters::NONE);
            // Every other start is refused, and the next plays what it would have.
            plan.settle(n % 2 == 1);
            played.push(sounds(&picks)[0]);
        }
        assert_eq!(played, [1, 1, 2, 2, 3, 3].map(sound));

        // Avoid-repeat over two of two: a refused pick doesn't stop the next from taking it.
        let mut plan = plan_of(&random(vec![CueNode::Sound(sound(1)), CueNode::Sound(sound(2))], vec![], 1));
        assert_eq!(sounds(&play(&mut plan, 0, &CueParameters::NONE)), [sound(1)]);
        assert_eq!(sounds(&pick(&mut plan, 1, &CueParameters::NONE)), [sound(2)]);
        plan.settle(false);
        assert_eq!(
            sounds(&play(&mut plan, 1, &CueParameters::NONE)),
            [sound(2)],
            "not barred by the refused"
        );
        assert_eq!(sounds(&play(&mut plan, 1, &CueParameters::NONE)), [sound(1)], "barred by the kept");
        // A pick never settled is forgotten by the next.
        let _ = pick(&mut plan, 0, &CueParameters::NONE);
        assert_eq!(sounds(&play(&mut plan, 0, &CueParameters::NONE)), [sound(2)]);
    }

    /// Two random nodes in a layer take different numbers: the first the draw, the second one made from it.
    #[test]
    fn random_nodes_after_the_first_take_numbers_made_from_the_draw() {
        let pair = || random((1..=8).map(|n| CueNode::Sound(sound(n))).collect(), Vec::new(), 0);
        let mut plan = plan_of(&CueNode::Layer(vec![pair(), pair()]));
        let mut rng = CueRng::new(2);
        let mut differ = 0;
        for _ in 0..200 {
            let number = rng.next_u32();
            let picks = sounds(&play(&mut plan, number, &CueParameters::NONE));
            assert_eq!(picks[0], sound(1 + (number % 8) as u8));
            assert_eq!(picks[1], sound(1 + (CueRng::new(u64::from(number)).next_u32() % 8) as u8));
            differ += usize::from(picks[0] != picks[1]);
        }
        assert!(differ > 150, "{differ}");
    }

    #[test]
    fn a_switch_plays_the_case_asked_for_or_its_default() {
        let case = |when: &str, n| SwitchCase { when: when.to_owned(), play: CueNode::Sound(sound(n)) };
        let switch = CueNode::Switch(SwitchNode {
            on: "surface".to_owned(),
            cases: vec![case("grass", 1), case("stone", 2)],
            default: "stone".to_owned(),
        });
        let mut plan = plan_of(&switch);
        let on = |case: &str| CueParameters::NONE.with(SURFACE, ParameterValue::Case(Name::new(case)));
        assert_eq!(sounds(&play(&mut plan, 0, &on("grass"))), [sound(1)]);
        assert_eq!(sounds(&play(&mut plan, 0, &on("stone"))), [sound(2)]);
        assert_eq!(sounds(&play(&mut plan, 0, &on("sand"))), [sound(2)], "a case it hasn't");
        assert_eq!(sounds(&play(&mut plan, 0, &CueParameters::NONE)), [sound(2)], "no value");
        let number = CueParameters::NONE.with(SURFACE, ParameterValue::Number(1.0));
        assert_eq!(sounds(&play(&mut plan, 0, &number)), [sound(2)], "a number is no case");
    }

    #[test]
    fn a_blend_crossfades_its_neighbours_by_equal_power() {
        let point = |at, n| BlendPoint { at, play: CueNode::Sound(sound(n)) };
        let blend = CueNode::Blend(BlendNode {
            on: "speed".to_owned(),
            points: vec![point(0.0, 1), point(4.0, 2), point(8.0, 3)],
        });
        let mut plan = plan_of(&blend);
        let at = |plan: &mut CuePlan, speed| {
            play(plan, 0, &CueParameters::NONE.with(Name::new("speed"), ParameterValue::Number(speed)))
        };
        assert_eq!(shares(&at(&mut plan, -3.0)), [(sound(1), 0.0)]);
        assert_eq!(shares(&at(&mut plan, 0.0)), [(sound(1), 0.0)]);
        assert_eq!(sounds(&at(&mut plan, 4.0)), [sound(2)], "on a point, it alone");
        assert_eq!(shares(&at(&mut plan, 9.0)), [(sound(3), 0.0)]);
        assert_eq!(
            shares(&play(&mut plan, 0, &CueParameters::NONE)),
            [(sound(1), 0.0)],
            "no value: the first"
        );
        let half = at(&mut plan, 6.0);
        let [(lower, lower_db), (upper, upper_db)] = shares(&half)[..] else { panic!("{half:?}") };
        assert_eq!((lower, upper), (sound(2), sound(3)));
        assert!(
            (lower_db + 3.0103).abs() < 1e-3 && (upper_db + 3.0103).abs() < 1e-3,
            "{lower_db} {upper_db}"
        );
        // Equal power all the way across.
        for step in 1..40 {
            let picks = at(&mut plan, 4.0 + 4.0 * step as f32 / 40.0);
            let power: f32 = picks.as_slice().iter().map(|pick| 10f32.powf(pick.tree_db / 10.0)).sum();
            assert!((power - 1.0).abs() < 1e-4, "{step}: {power}");
        }
    }

    #[test]
    fn parameters_hold_four_and_a_set_replaces() {
        let mut parameters = CueParameters::NONE;
        for n in 0..MAX_CUE_PARAMETERS {
            assert!(parameters.set(Name::new(&n.to_string()), ParameterValue::Number(n as f32)));
        }
        assert!(!parameters.set(Name::new("one more"), ParameterValue::Number(9.0)));
        assert!(parameters.set(Name::new("2"), ParameterValue::Number(7.0)));
        assert_eq!(parameters.get(Name::new("2")), Some(ParameterValue::Number(7.0)));
        assert_eq!(parameters.get(Name::new("one more")), None);
    }

    /// An unchecked tree plays what it can and never panics: nothing to pick plays nothing.
    #[test]
    fn a_tree_with_nothing_to_pick_plays_nothing() {
        let mut plan = plan_of(&CueNode::one_of(Vec::new()));
        assert_eq!(play(&mut plan, 3, &CueParameters::NONE).as_slice(), []);
        let mut plan = plan_of(&random(vec![CueNode::Sound(sound(1))], vec![0], 4));
        assert_eq!(play(&mut plan, 3, &CueParameters::NONE).as_slice(), []);
        // An empty node last of all.
        let mut plan =
            plan_of(&CueNode::Layer(vec![CueNode::Sound(sound(1)), CueNode::Sequence(Vec::new())]));
        assert_eq!(sounds(&play(&mut plan, 3, &CueParameters::NONE)), [sound(1)]);
        let mut plan = plan_of(&CueNode::Layer((0..12).map(|n| CueNode::Sound(sound(n))).collect()));
        assert_eq!(play(&mut plan, 3, &CueParameters::NONE).as_slice().len(), MAX_START_SOUNDS);
    }

    fn curve(on: &str, target: CurveTarget, points: &[(f32, f32)]) -> CueCurve {
        CueCurve {
            on: on.to_owned(),
            target,
            points: points.iter().map(|&(at, value)| CurvePoint { at, value }).collect(),
            default: 0.0,
        }
    }

    fn curved(curves: Vec<CueCurve>) -> CuePlan {
        CuePlan::new(&Cue { play: CueNode::Sound(sound(1)), curves, ..Cue::default() })
    }

    /// What `plan`'s curves make of `parameters` given at the start, nothing live.
    fn followed(plan: &CuePlan, parameters: &CueParameters) -> Followed {
        let frame = FrameParameters::NONE;
        plan.follow(&BlendPath::NONE, &Inputs { emitter: None, frame: &frame, start: parameters })
    }

    fn at(name: &str, value: f32) -> CueParameters {
        CueParameters::NONE.with(Name::new(name), ParameterValue::Number(value))
    }

    /// M6 U4b: each target follows its curve exactly at its points, straight between them (a low-pass along the
    /// log of hertz) and held past its ends.
    #[test]
    fn each_target_follows_its_curve() {
        let volume = curved(vec![curve("v", CurveTarget::Volume, &[(0.0, -12.0), (1.0, 0.0), (3.0, 6.0)])]);
        for (x, db) in
            [(-5.0, -12.0), (0.0, -12.0), (0.25, -9.0), (1.0, 0.0), (2.0, 3.0), (3.0, 6.0), (9.0, 6.0)]
        {
            assert_eq!(followed(&volume, &at("v", x)).gain_db, db, "volume at {x}");
        }
        let pitch = curved(vec![curve("p", CurveTarget::Pitch, &[(0.0, 0.5), (2.0, 1.5)])]);
        for (x, rate) in [(-1.0, 0.5), (1.0, 1.0), (1.5, 1.25), (4.0, 1.5)] {
            assert_eq!(followed(&pitch, &at("p", x)).pitch, rate, "pitch at {x}");
        }
        let send = curved(vec![curve("s", CurveTarget::Send, &[(0.0, -60.0), (1.0, -6.0)])]);
        assert_eq!(followed(&send, &at("s", 0.5)).send_db, -33.0);
        let low_pass = curved(vec![curve(
            "w",
            CurveTarget::LowPass,
            &[(0.0, 20_000.0), (1.0, 5_000.0), (2.0, 1_250.0)],
        )]);
        assert_eq!(followed(&low_pass, &at("w", -1.0)).low_pass_hz, f32::INFINITY, "the top is open");
        assert_eq!(followed(&low_pass, &at("w", 0.0)).low_pass_hz, f32::INFINITY);
        for (x, hz) in [(0.5, 10_000.0), (1.0, 5_000.0), (1.5, 2_500.0), (2.0, 1_250.0), (7.0, 1_250.0)] {
            let heard = followed(&low_pass, &at("w", x)).low_pass_hz;
            assert!((heard / hz - 1.0).abs() < 1e-5, "low-pass at {x}: {heard}, not {hz}");
        }
        // With no value anywhere, its default; a case is no number, and nor is one that isn't a value.
        let defaulted = curved(vec![CueCurve {
            default: 1.0,
            ..curve("v", CurveTarget::Volume, &[(0.0, -12.0), (2.0, 0.0)])
        }]);
        assert_eq!(followed(&defaulted, &CueParameters::NONE).gain_db, -6.0);
        let case = CueParameters::NONE.with(Name::new("v"), ParameterValue::Case(Name::new("x")));
        assert_eq!(followed(&defaulted, &case).gain_db, -6.0);
        assert_eq!(followed(&defaulted, &at("v", f32::NAN)).gain_db, -6.0);
    }

    /// M6 U4b: curves on one target combine, volumes and sends adding, pitches multiplying and the lowest cutoff
    /// winning; and together they stay within what a cue may ask for.
    #[test]
    fn curves_on_one_target_combine() {
        let plan = curved(vec![
            curve("a", CurveTarget::Volume, &[(0.0, -3.0)]),
            curve("b", CurveTarget::Volume, &[(0.0, -4.5)]),
            curve("a", CurveTarget::Pitch, &[(0.0, 2.0)]),
            curve("b", CurveTarget::Pitch, &[(0.0, 0.75)]),
        ]);
        let both = followed(&plan, &CueParameters::NONE);
        assert_eq!((both.gain_db, both.pitch), (-7.5, 1.5));
        let plan = curved(vec![
            curve("a", CurveTarget::LowPass, &[(0.0, 4_000.0), (1.0, 500.0)]),
            curve("b", CurveTarget::LowPass, &[(0.0, 2_000.0)]),
            curve("a", CurveTarget::Send, &[(0.0, -6.0)]),
            curve("b", CurveTarget::Send, &[(0.0, -6.0)]),
        ]);
        let low = |a: f32| followed(&plan, &at("a", a)).low_pass_hz;
        assert!((low(0.0) - 2_000.0).abs() < 0.01, "b's is lower: {}", low(0.0));
        assert!((low(1.0) - 500.0).abs() < 0.01, "a's is lower: {}", low(1.0));
        assert_eq!(followed(&plan, &CueParameters::NONE).send_db, -12.0);
        let loud = curved(vec![
            curve("a", CurveTarget::Volume, &[(0.0, 24.0)]),
            curve("a", CurveTarget::Volume, &[(0.0, 24.0)]),
            curve("a", CurveTarget::Pitch, &[(0.0, 8.0)]),
            curve("a", CurveTarget::Pitch, &[(0.0, 8.0)]),
        ]);
        let held = followed(&loud, &CueParameters::NONE);
        assert_eq!((held.gain_db, held.pitch), (MAX_VOLUME_DB, *PITCH_RANGE.end()));
        assert_eq!(followed(&plan_of(&CueNode::Sound(sound(1))), &CueParameters::NONE), Followed::NONE);
    }

    /// A curve at the silence floor mutes its target, whichever order the curves come in: rain that's silent in dry
    /// weather stays so as a gust raises it.
    #[test]
    fn a_curve_at_the_floor_silences_whatever_the_others_add() {
        let muted = |target| curve("rain", target, &[(0.0, SILENCE_DB), (1.0, 0.0)]);
        let raised = |target| curve("gust", target, &[(0.0, 0.0), (1.0, 6.0)]);
        let level = |curves: Vec<CueCurve>, rain: f32| {
            let parameters = at("rain", rain).with(Name::new("gust"), ParameterValue::Number(1.0));
            let followed = followed(&curved(curves), &parameters);
            (followed.gain_db, followed.send_db)
        };
        let (volume, send) = (CurveTarget::Volume, CurveTarget::Send);
        assert_eq!(level(vec![muted(volume), raised(volume)], 0.0), (SILENCE_DB, 0.0));
        assert_eq!(level(vec![raised(volume), muted(volume)], 0.0), (SILENCE_DB, 0.0));
        assert_eq!(level(vec![muted(send), raised(send)], 0.0), (0.0, SILENCE_DB));
        assert_eq!(level(vec![muted(volume), raised(volume)], 0.5), (-24.0, 0.0), "over the floor they add");
        // Two that only add up to the floor are quiet, not silent: a third still raises them.
        let low = |on| curve(on, CurveTarget::Volume, &[(0.0, -40.0)]);
        assert_eq!(level(vec![low("a"), low("b"), curve("c", volume, &[(0.0, 24.0)])], 0.0), (-56.0, 0.0));
    }

    /// M6 U4b: a value is read from the emitter first, then the frame, then the start, then the curve's default;
    /// a switch at the start reads the same order, each source by the kind it holds.
    #[test]
    fn parameters_are_read_emitter_frame_start_then_default() {
        let plan = curved(vec![CueCurve {
            default: 4.0,
            ..curve("v", CurveTarget::Volume, &[(0.0, 0.0), (10.0, -10.0)])
        }]);
        let heard = |emitter: Option<f32>, frame: Option<f32>, start: Option<f32>| {
            let emitter = emitter.map(|value| at("v", value));
            let frame = frame.map_or(FrameParameters::NONE, |value| {
                FrameParameters::NONE.with(Name::new("v"), ParameterValue::Number(value))
            });
            let start = start.map_or(CueParameters::NONE, |value| at("v", value));
            let inputs = Inputs { emitter: emitter.as_ref(), frame: &frame, start: &start };
            plan.follow(&BlendPath::NONE, &inputs).gain_db
        };
        assert_eq!(heard(Some(1.0), Some(2.0), Some(3.0)), -1.0, "the emitter's");
        assert_eq!(heard(None, Some(2.0), Some(3.0)), -2.0, "the frame's");
        assert_eq!(heard(Some(f32::INFINITY), Some(2.0), Some(3.0)), -2.0, "past one that isn't a value");
        assert_eq!(heard(None, None, Some(3.0)), -3.0, "the start's");
        assert_eq!(heard(None, None, None), -4.0, "its default");

        let case = |n: &str| ParameterValue::Case(Name::new(n));
        let switch = CueNode::Switch(SwitchNode {
            on: "surface".to_owned(),
            cases: ["stone", "grass", "sand"]
                .iter()
                .zip(1..)
                .map(|(when, n)| SwitchCase { when: (*when).to_owned(), play: CueNode::Sound(sound(n)) })
                .collect(),
            default: "stone".to_owned(),
        });
        let mut plan = plan_of(&switch);
        let start = CueParameters::NONE.with(SURFACE, case("grass"));
        let sand = FrameParameters::NONE.with(SURFACE, case("sand"));
        let numbered = CueParameters::NONE.with(SURFACE, ParameterValue::Number(1.0));
        let stone = CueParameters::NONE.with(SURFACE, case("stone"));
        let mut picked = |emitter: Option<&EmitterParameters>, frame: &FrameParameters| {
            sounds(&plan.pick(0, &Inputs { emitter, frame, start: &start }))
        };
        assert_eq!(picked(None, &FrameParameters::NONE), [sound(2)], "the start's");
        assert_eq!(picked(None, &sand), [sound(3)], "the frame's over the start's");
        assert_eq!(picked(Some(&numbered), &sand), [sound(3)], "a number is no case: on to the frame's");
        assert_eq!(picked(Some(&stone), &sand), [sound(1)], "the emitter's over all");
    }

    /// M6 U4b: a blend's voices follow its parameter as they play, by equal power, giving the start's own decibels
    /// for the start's value; in a one-shot only the neighbours started play, and in a loop every point does.
    #[test]
    fn a_blends_share_follows_its_parameter() {
        let point = |at, n| BlendPoint { at, play: CueNode::Sound(sound(n)) };
        let blend = CueNode::Blend(BlendNode {
            on: "speed".to_owned(),
            points: vec![point(0.0, 1), point(4.0, 2), point(8.0, 3)],
        });
        let frame = FrameParameters::NONE;
        let follow = |plan: &CuePlan, pick: &Pick, speed: f32| {
            let start = at("speed", speed);
            plan.follow(&pick.blends, &Inputs { emitter: None, frame: &frame, start: &start }).tree_db
        };
        let mut plan = plan_of(&blend);
        let picks = play(&mut plan, 0, &at("speed", 1.0));
        assert_eq!(sounds(&picks), [sound(1), sound(2)], "a one-shot plays the neighbours");
        for pick in picks.as_slice() {
            assert_eq!(follow(&plan, pick, 1.0), pick.tree_db, "the start's own decibels");
        }
        let [low, high] = picks.as_slice() else { panic!("{picks:?}") };
        assert_eq!((follow(&plan, low, 0.0), follow(&plan, high, 0.0)), (0.0, SILENCE_DB));
        assert_eq!((follow(&plan, low, 4.0), follow(&plan, high, 4.0)), (SILENCE_DB, 0.0));
        let half = (follow(&plan, low, 2.0), follow(&plan, high, 2.0));
        assert!((half.0 + 3.0103).abs() < 1e-3 && (half.1 + 3.0103).abs() < 1e-3, "{half:?}");
        // Within a few ulps: the cos and log10 a test is built with can round differently from the libm the
        // code runs on (x86-64's glibc and Apple's differ in the last place).
        let quarter = follow(&plan, high, 6.0);
        assert!((quarter - 20.0 * std::f32::consts::FRAC_PI_4.cos().log10()).abs() < 1e-5, "{quarter}");
        assert_eq!(follow(&plan, low, 6.0), SILENCE_DB, "away from its neighbours, silent");

        let mut looped = CuePlan::new(&Cue { play: blend, looped: true, ..Cue::default() });
        let picks = play(&mut looped, 0, &at("speed", 1.0));
        assert_eq!(sounds(&picks), [sound(1), sound(2), sound(3)], "a loop plays every point");
        assert_eq!(picks.as_slice()[2].tree_db, SILENCE_DB, "the far one silent");
        for step in 0..=40 {
            let speed = 8.0 * step as f32 / 40.0;
            let power: f32 =
                picks.as_slice().iter().map(|pick| 10f32.powf(follow(&looped, pick, speed) / 10.0)).sum();
            assert!((power - 1.0).abs() < 2e-3, "at {speed}: {power}");
        }
        assert_eq!(follow(&looped, &picks.as_slice()[2], 8.0), 0.0, "the far one alone at its point");
        assert!(
            pick(&mut plan_of(&CueNode::Sound(sound(1))), 0, &CueParameters::NONE).as_slice()[0]
                .blends
                .is_empty()
        );
    }
}
