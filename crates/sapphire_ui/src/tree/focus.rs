//! Focus: the one thing a keyboard, a gamepad, a mouse and a finger all move, over plain values, so this
//! crate needs nothing of `sapphire_input` and a test needs no device. `sapphire_controls`' `MenuControls`
//! makes a [`UiInput`] from the input layer's actions and pointers.
//!
//! A direction searches [`UiTree::rect`]s, where layout put things, not where a tween or a scroll has
//! them this frame, so where a press goes doesn't depend on when it comes. A pointer's hit test goes by
//! what was last drawn: placed and masked, last on top.

use sapphire_assets::ui::UiLook;
use sapphire_math::Vec2;
use sapphire_platform::Timestamp;

use super::{UiNodeId, UiTree};
use crate::layout::Rect;

/// How far a pointer goes along a scroller, or across an inset, in points, before it's dragging it and
/// not pressing what's under it.
const DRAG_SLOP: f32 = 8.0;

/// How much room a reveal leaves past a focused node, in points.
const REVEAL_ROOM: f32 = 8.0;

/// A release this long after a drag's last move, in seconds, has stopped first and flings nothing.
const FLICK_GONE: f32 = 0.05;

/// How much a later sample of a drag's speed counts.
const FLICK_SMOOTHING: f32 = 0.5;

/// The least time a sample of a drag's speed is taken over, in seconds, however often the pointer reports: a 120 Hz
/// screen's touches, and a 125 Hz mouse's moves, are a sample each.
const FLICK_SAMPLE: f32 = 0.0079;

/// A direction focus moves in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiStep {
    Up,
    Down,
    Left,
    Right,
}

impl UiStep {
    /// Parses a walk's step.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    /// How far `to` is this way from `from`, or none if it isn't this way: the gap between them, the gap
    /// across (0 if they overlap), and how far apart their centers are across.
    fn distance(self, from: Rect, to: Rect) -> Option<(f32, f32, f32)> {
        let (a, b) = (from.center(), to.center());
        // All of it past this one's middle, so what's beside it isn't that way.
        let (ahead, gap) = match self {
            Self::Up => (to.max.y <= a.y, from.min.y - to.max.y),
            Self::Down => (to.min.y >= a.y, to.min.y - from.max.y),
            Self::Left => (to.max.x <= a.x, from.min.x - to.max.x),
            Self::Right => (to.min.x >= a.x, to.min.x - from.max.x),
        };
        if !ahead {
            return None;
        }
        let (across, centers) = match self {
            Self::Up | Self::Down => ((from.min.x - to.max.x).max(to.min.x - from.max.x), a.x - b.x),
            Self::Left | Self::Right => ((from.min.y - to.max.y).max(to.min.y - from.max.y), a.y - b.y),
        };
        Some((gap.max(0.0), across.max(0.0), centers.abs()))
    }
}

/// What a pointer is, for what hovering means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiPointerKind {
    Mouse,
    Touch,
}

/// What a pointer did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiPointerPhase {
    Down,
    Move,
    Up,
    /// It's gone, and nothing it was doing happens: the OS took the finger, or focus was lost.
    Cancel,
}

/// One thing a pointer did, in UI points from the frame's top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiPointer {
    /// Tells fingers apart.
    pub id: u32,
    pub kind: UiPointerKind,
    pub phase: UiPointerPhase,
    pub position: Vec2,
    pub at: Timestamp,
}

/// What a frame's player asked of a screen, however they asked it.
#[derive(Clone, Copy, Debug, Default)]
pub struct UiInput<'a> {
    pub step: Option<UiStep>,
    pub confirm: bool,
    pub back: bool,
    /// Points to go through what scrolls, +y further down it.
    pub scroll: Vec2,
    /// A stick or page key scrolls around focus even while the cursor is over another list.
    pub scroll_focus: bool,
    pub pointers: &'a [UiPointer],
}

/// What happened on a screen, for its game to act on: see [`UiTree::drain_events`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    /// A node was chosen: a press of confirm while focused, or a pointer let go on it.
    Activated(UiNodeId),
    /// Focus went somewhere else.
    FocusMoved { from: Option<UiNodeId>, to: Option<UiNodeId> },
    /// The player asked to go back. The machine has seen it too, as the event `back`.
    Back,
}

/// What's under a point, as a hit test finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiHit {
    /// Nothing: it belongs to whatever is behind the screen.
    Nothing,
    /// Something that shows, which takes the pointer and does nothing with it.
    Surface,
    /// Something that takes focus, or something on it.
    Focusable(UiNodeId),
}

/// Only the foremost hit and its ancestors can own a press or drag.
#[derive(Default)]
struct Targets {
    hit: Option<UiHit>,
    inset: Option<u32>,
    scroller: Option<u32>,
}

/// A pointer held down.
#[derive(Clone, Copy, Debug)]
pub(super) struct Hold {
    id: u32,
    kind: UiPointerKind,
    start: Vec2,
    last: Vec2,
    last_at: Timestamp,
    /// Where and when the speed was last sampled.
    sampled: Vec2,
    sampled_at: Timestamp,
    /// The same of the sample before that.
    before: Vec2,
    before_at: Timestamp,
    /// Along the scroller, in points a second.
    velocity: f32,
    /// What it pressed.
    node: Option<u32>,
    scroller: Option<u32>,
    start_offset: f32,
    /// The inset it turns, how far that was turned when it started, and where across it started turning.
    inset: Option<(u32, f32, f32)>,
    dragging: bool,
}

impl Hold {
    /// Where and when to measure its speed from: its last sample or, where that came over `gap` seconds after the
    /// one before with more moves close behind it, the one before. A hitch held those moves up along with the
    /// sample, so they took the gap too, and not only the moment since.
    fn measured_from(&self, gap: f32) -> (Vec2, Timestamp) {
        let before = self.sampled_at.saturating_duration_since(self.before_at).as_secs_f32();
        if self.last != self.sampled && before > gap {
            (self.before, self.before_at)
        } else {
            (self.sampled, self.sampled_at)
        }
    }
}

impl UiTree {
    /// Takes a frame's input. Call it before [`Self::update`], which draws what it did. A hit test goes
    /// by the last frame's picture, the one the player was looking at.
    pub fn input(&mut self, input: &UiInput<'_>, now: Timestamp) {
        self.input_until(input, now, |_, _| false);
    }

    /// [`Self::input`], taking nothing more once a node is chosen that `ends` it: one that opens another screen,
    /// say, which what the player did next was meant for.
    pub fn input_until(
        &mut self,
        input: &UiInput<'_>,
        now: Timestamp,
        ends: impl Fn(&Self, UiNodeId) -> bool,
    ) {
        profiling::scope!("UiTree::input");
        self.player.advance(now, &mut self.nodes);
        if !self.player.accepts_input() {
            self.cancel_pointer();
            return;
        }
        for &pointer in input.pointers {
            let seen = self.events.len();
            self.pointer(pointer);
            if !self.player.accepts_input() || self.chose(seen, &ends) {
                self.cancel_pointer();
                return;
            }
        }
        if let Some(step) = input.step {
            self.focus_shown = true;
            self.step(step, now);
        }
        if input.confirm
            && let Some(focus) = self.focus
        {
            self.focus_shown = true;
            // A wheel or a finger can leave focus behind. The first confirm brings it back.
            if !self.focus_in_view() {
                self.reveal(focus, now);
            }
            if self.focus_in_view() || self.is_out_of_reach(focus) {
                let seen = self.events.len();
                self.activate(focus, now);
                if !self.player.accepts_input() || self.chose(seen, &ends) {
                    self.cancel_pointer();
                    return;
                }
            }
        }
        if input.scroll.is_finite() && input.scroll != Vec2::ZERO {
            self.scroll_by(input.scroll, input.scroll_focus, now);
        }
        if input.back {
            self.events.push(UiEvent::Back);
            self.fire("back", now);
        }
    }

    /// Whether a node that `ends` the input was chosen since there were `seen` events.
    fn chose(&self, seen: usize, ends: &impl Fn(&Self, UiNodeId) -> bool) -> bool {
        self.events[seen..].iter().any(|event| matches!(event, UiEvent::Activated(node) if ends(self, *node)))
    }

    /// What's happened since this was last called. A screen nobody reads this of keeps it all, so one
    /// that takes [`Self::input`] drains it each frame.
    pub fn drain_events(&mut self) -> std::vec::Drain<'_, UiEvent> {
        self.events.drain(..)
    }

    /// The node with focus.
    #[must_use]
    pub fn focus(&self) -> Option<UiNodeId> {
        self.focus.map(UiNodeId)
    }

    /// Whether any of the focused row is in view, after scrolling, clipping and placement.
    #[must_use]
    pub fn focus_in_view(&self) -> bool {
        self.focus.is_some_and(|at| {
            let node = &self.nodes[at as usize];
            node.visible
                && node.final_opacity > 0.0
                && super::paint::on_screen(node.screen, node.own_mask, self.size)
        })
    }

    /// Whether a pointer press or drag is still in progress on this screen.
    #[must_use]
    pub fn holds_pointer(&self) -> bool {
        self.hold.is_some()
    }

    /// A different screen owns the pointers now. Their releases won't reach this tree.
    pub fn cancel_pointer(&mut self) {
        self.hold = None;
        self.hover = None;
    }

    /// The name of the node with focus.
    #[must_use]
    pub fn focus_name(&self) -> Option<&str> {
        self.focus.map(|at| &*self.nodes[at as usize].name)
    }

    /// Moves focus to `node`, which a game does on opening a screen where the player left it. Whether it
    /// takes focus and is shown.
    pub fn set_focus(&mut self, node: UiNodeId, now: Timestamp) -> bool {
        if self.nodes[node.0 as usize].focus.is_none() || !self.can_focus(node.0) {
            return false;
        }
        self.move_focus(Some(node.0), now);
        true
    }

    /// Whether focus draws its look. A finger's press hides it, and a key or a pad's press shows it
    /// again, so a game starting on a phone turns it off.
    pub fn set_focus_shown(&mut self, shown: bool) {
        self.focus_shown = shown;
    }

    /// What's at `point`, by the last frame's picture: see [`UiHit`].
    #[must_use]
    pub fn hit(&self, point: Vec2) -> UiHit {
        self.targets(point).hit.unwrap_or(UiHit::Nothing)
    }

    fn targets(&self, point: Vec2) -> Targets {
        for at in (0..self.nodes.len()).rev() {
            let node = &self.nodes[at];
            let shows = node.look.is_some()
                || node.text.is_some()
                || node.focus.is_some()
                || node.inset.is_some()
                || node.scroll.is_some_and(|scroll| scroll.extent > 0.);
            if !shows
                || !node.visible
                || node.final_opacity <= 0.0
                || !node.screen.contains(point)
                || !super::paint::on_screen(node.screen, node.own_mask, self.size)
            {
                continue;
            }
            if node
                .own_mask
                .is_some_and(|[x0, y0, x1, y1]| point.x < x0 || point.y < y0 || point.x > x1 || point.y > y1)
            {
                continue;
            }
            let mut targets = Targets::default();
            let mut walk = Some(at as u32);
            while let Some(index) = walk {
                let over = &self.nodes[index as usize];
                if over.focus.is_some() {
                    targets.hit.get_or_insert(UiHit::Focusable(UiNodeId(index)));
                }
                if over.screen.contains(point) {
                    if over.inset.is_some() {
                        targets.inset.get_or_insert(index);
                    }
                    if over.scroll.is_some_and(|scroll| scroll.extent > 0.) {
                        targets.scroller.get_or_insert(index);
                    }
                }
                walk = over.parent;
            }
            targets.hit.get_or_insert(UiHit::Surface);
            return targets;
        }
        Targets::default()
    }

    fn pointer(&mut self, pointer: UiPointer) {
        let UiPointer { id, kind, phase, position, at } = pointer;
        if kind == UiPointerKind::Mouse {
            self.hover = Some(position);
        }
        let held = self.hold.is_some_and(|hold| hold.id == id && hold.kind == kind);
        match phase {
            UiPointerPhase::Down if self.hold.is_none() => self.press(pointer),
            UiPointerPhase::Move if held => self.drag(position, at),
            // Hovering is the mouse's: a finger is only anywhere while it's down.
            UiPointerPhase::Move if kind == UiPointerKind::Mouse && self.hold.is_none() => {
                if let UiHit::Focusable(node) = self.hit(position) {
                    self.focus_shown = true;
                    self.move_focus(Some(node.0), at);
                }
            }
            UiPointerPhase::Up if held => self.release(position, at),
            UiPointerPhase::Cancel if held => self.hold = None,
            _ => {}
        }
    }

    fn press(&mut self, pointer: UiPointer) {
        let UiPointer { id, kind, position, at, .. } = pointer;
        let targets = self.targets(position);
        let node = match targets.hit {
            Some(UiHit::Focusable(node)) => Some(node.0),
            _ => None,
        };
        if let Some(node) = node {
            // A finger on a phone shows what it's pressing, and no highlight stays behind it.
            self.focus_shown = kind == UiPointerKind::Mouse;
            self.move_focus(Some(node), at);
        }
        // An inset under a finger takes its drag, to turn what stands in it, over a scroller it's in.
        let inset = targets.inset.and_then(|inset| Some((inset, self.inset_yaw(inset)?, position.x)));
        let scroller = if inset.is_some() { None } else { targets.scroller };
        if node.is_none() && inset.is_none() && scroller.is_none() {
            // A finger working the fight under a HUD must leave the HUD's buttons free.
            return;
        }
        let start_offset = scroller.map_or(0.0, |scroller| {
            self.nodes[scroller as usize].scroll.as_ref().map_or(0.0, |scroll| scroll.offset(at))
        });
        if let Some(scroller) = scroller
            && let Some(scroll) = &mut self.nodes[scroller as usize].scroll
        {
            // A finger on a moving list stops it.
            scroll.hold_at(start_offset);
        }
        self.hold = Some(Hold {
            id,
            kind,
            start: position,
            last: position,
            last_at: at,
            sampled: position,
            sampled_at: at,
            before: position,
            before_at: at,
            velocity: 0.0,
            node,
            scroller,
            start_offset,
            inset,
            dragging: false,
        });
    }

    fn drag(&mut self, position: Vec2, at: Timestamp) {
        if let Some(hold) = &mut self.hold
            && let Some((inset, yaw, from)) = &mut hold.inset
        {
            if !hold.dragging && (position.x - *from).abs() >= DRAG_SLOP {
                // It turns from where the drag became one, so the slop doesn't jump it.
                hold.dragging = true;
                *from = position.x;
            }
            let (inset, yaw, moved) = (*inset, *yaw, position.x - *from);
            hold.last = position;
            hold.last_at = at;
            if hold.dragging {
                self.drag_inset(inset, yaw, moved);
            }
            return;
        }
        let Some(hold) = &mut self.hold else { return };
        let Some(scroller) = hold.scroller else { return };
        let node = &mut self.nodes[scroller as usize];
        let scale = node.placed.scale;
        if scale <= f32::EPSILON {
            return;
        }
        let Some(scroll) = &mut node.scroll else { return };
        let moved = scroll.along(position - hold.start);
        if !hold.dragging && moved.abs() >= DRAG_SLOP {
            hold.dragging = true;
        }
        if hold.dragging {
            scroll.hold_at(hold.start_offset - moved / scale);
        }
        // Events can arrive only microseconds apart, batched by the OS: those too close share a sample.
        let since_sample = at.saturating_duration_since(hold.sampled_at).as_secs_f32();
        if !hold.dragging {
            (hold.before, hold.before_at) = (position, at);
            (hold.sampled, hold.sampled_at) = (position, at);
        } else if since_sample >= FLICK_SAMPLE {
            let (from, from_at) = hold.measured_from(2.0 * since_sample);
            let seconds = at.saturating_duration_since(from_at).as_secs_f32();
            let velocity = -scroll.along(position - from) / scale / seconds;
            // The first sample has nothing to smooth with, nor has one after a stop: a twitch on letting go
            // of a list held still mustn't fling it at half its old speed.
            let fresh = hold.velocity == 0.0 || seconds > FLICK_GONE;
            let smoothing = if fresh { 1.0 } else { FLICK_SMOOTHING };
            hold.velocity += (velocity - hold.velocity) * smoothing;
            (hold.before, hold.before_at) = (hold.sampled, hold.sampled_at);
            (hold.sampled, hold.sampled_at) = (position, at);
        }
        hold.last = position;
        hold.last_at = at;
    }

    fn release(&mut self, position: Vec2, at: Timestamp) {
        let Some(hold) = self.hold.take() else { return };
        if hold.dragging {
            if let Some(scroller) = hold.scroller {
                let node = &mut self.nodes[scroller as usize];
                let scale = node.placed.scale;
                if let Some(scroll) = &mut node.scroll {
                    let stopped = at.saturating_duration_since(hold.last_at).as_secs_f32() > FLICK_GONE;
                    let (from, from_at) = hold.measured_from(FLICK_GONE);
                    let velocity = if stopped {
                        0.0
                    } else if scale > f32::EPSILON && (hold.velocity == 0.0 || from_at < hold.sampled_at) {
                        // Let go before a sample, or in the burst after a hitch. A whole flick can come in one burst
                        // too, whose times say nothing of how fast it went: take it for a flick, not for a launch.
                        let seconds = hold.last_at.saturating_duration_since(from_at).as_secs_f32();
                        -scroll.along(hold.last - from) / scale / seconds.max(FLICK_GONE)
                    } else {
                        hold.velocity
                    };
                    scroll.fling(velocity, at);
                }
            }
            return;
        }
        if let Some(node) = hold.node
            && self.hit(position) == UiHit::Focusable(UiNodeId(node))
        {
            self.activate(node, at);
        }
    }

    /// The node pressed right now, which draws its pressed look.
    pub(super) fn pressed(&self) -> Option<u32> {
        self.hold.filter(|hold| !hold.dragging).and_then(|hold| hold.node)
    }

    fn activate(&mut self, node: u32, now: Timestamp) {
        self.events.push(UiEvent::Activated(UiNodeId(node)));
        // Lent out for the call, which moves what the node belongs to.
        let rule = self.nodes[node as usize].focus.as_mut().and_then(|focus| focus.fires.take());
        if let Some(event) = rule {
            self.fire(&event, now);
            if let Some(focus) = &mut self.nodes[node as usize].focus {
                focus.fires = Some(event);
            }
        }
    }

    fn step(&mut self, step: UiStep, now: Timestamp) {
        let Some(from) = self.focus else {
            self.settle_focus();
            return;
        };
        if let Some(to) = self.neighbour(from, step) {
            self.move_focus(Some(to), now);
        }
    }

    /// Where `step` goes from `from`: the node a document names, if it's shown, or the nearest one that
    /// way, counting a gap across twice so a straight line wins over a diagonal. The drawing order
    /// settles a tie, so a walk comes out the same every time.
    pub(super) fn neighbour(&self, from: u32, step: UiStep) -> Option<u32> {
        let rule = self.nodes[from as usize].focus.as_ref()?;
        let named = match step {
            UiStep::Up => rule.up,
            UiStep::Down => rule.down,
            UiStep::Left => rule.left,
            UiStep::Right => rule.right,
        };
        if let Some(named) = named
            && self.can_focus(named)
        {
            return Some(named);
        }
        let rect = self.nodes[from as usize].rect;
        let mut best = None;
        for &at in &self.focusable {
            let node = &self.nodes[at as usize];
            if at == from || !self.can_focus(at) {
                continue;
            }
            let Some((gap, across, centers)) = step.distance(rect, node.rect) else { continue };
            let score = (gap + across * 2.0, centers);
            if best.is_none_or(|(known, _)| score < known) {
                best = Some((score, at));
            }
        }
        best.map(|(_, at)| at)
    }

    fn move_focus(&mut self, to: Option<u32>, now: Timestamp) {
        if self.focus == to {
            return;
        }
        self.events.push(UiEvent::FocusMoved { from: self.focus.map(UiNodeId), to: to.map(UiNodeId) });
        self.focus = to;
        if let Some(to) = to {
            self.reveal(to, now);
        }
    }

    /// Brings `node` into view in every scroller it's in.
    pub(super) fn reveal(&mut self, node: u32, now: Timestamp) {
        let rect = self.nodes[node as usize].rect;
        let (mut near, mut far) = (rect.min, rect.max);
        let mut walk = self.nodes[node as usize].parent;
        while let Some(at) = walk {
            let over = &mut self.nodes[at as usize];
            walk = over.parent;
            let Some(scroll) = &mut over.scroll else { continue };
            let start = scroll.along(over.rect.min);
            let view = scroll.along(over.rect.max) - start;
            let (first, last) = (scroll.along(near) - start, scroll.along(far) - start);
            // Only the room there is, and one longer than the view from its start, so asking again stays put.
            let room = REVEAL_ROOM.min(((view - (last - first)) * 0.5).max(0.0));
            let (first, last) = (first - room, last + room);
            let target = scroll.target();
            let wanted = if first < target {
                first
            } else if last > target + view {
                (last - view).min(first)
            } else {
                target
            };
            if wanted != target {
                scroll.go_to(wanted, now);
            }
            // As an outer scroller would see it, from where this one is going.
            let moved = scroll.vector(scroll.target());
            near -= moved;
            far -= moved;
        }
    }

    /// Whether `node`, just asked into view, stays out of it: the last picture has all it's in where it will
    /// rest, and the frame has no room for it. A confirm that only ever scrolled would leave a player stuck on
    /// a screen that asks for an answer. Time alone doesn't tell: a late frame can outlast a scroll no picture
    /// has shown yet. One faded out isn't: what plays may yet show it.
    fn is_out_of_reach(&self, node: u32) -> bool {
        if self.dirty {
            return false;
        }
        let mut walk = Some(node);
        while let Some(at) = walk {
            let over = &self.nodes[at as usize];
            let scrolling = over.scroll.is_some_and(|scroll| {
                over.child_placed != scroll.place(over.placed, scroll.target(), self.scale)
            });
            if scrolling || self.player.moves(at, over) {
                return false;
            }
            walk = over.parent;
        }
        let node = &self.nodes[node as usize];
        node.visible && node.final_opacity > 0.0
    }

    /// Goes through what the pointer is over, or else what holds focus, or else the first thing that
    /// scrolls.
    fn scroll_by(&mut self, amount: Vec2, focus: bool, now: Timestamp) {
        let active = |node: &super::Node| {
            node.visible && node.final_opacity > 0. && node.scroll.is_some_and(|scroll| scroll.extent > 0.)
        };
        let around_focus = || {
            let mut walk = self.focus;
            while let Some(at) = walk {
                let node = &self.nodes[at as usize];
                if active(node) {
                    return Some(at);
                }
                walk = node.parent;
            }
            None
        };
        let scroller = self
            .hover
            .filter(|_| !focus)
            .and_then(|point| self.targets(point).scroller)
            .or_else(around_focus)
            .or_else(|| self.nodes.iter().position(active).map(|at| at as u32));
        let Some(scroller) = scroller else { return };
        let Some(scroll) = &mut self.nodes[scroller as usize].scroll else { return };
        let along = scroll.along(amount);
        // A wheel with one axis still moves a list on the other.
        let along = if along == 0.0 { amount.x + amount.y } else { along };
        scroll.go_to(scroll.target() + along, now);
    }

    /// A fade can start at zero, but structural opacity is independent of its timeline.
    fn can_focus(&self, at: u32) -> bool {
        let mut walk = Some(at);
        while let Some(index) = walk {
            let node = &self.nodes[index as usize];
            if !node.visible || node.opacity <= 0. || node.bound_opacity <= 0. {
                return false;
            }
            walk = node.parent;
        }
        true
    }

    /// Keeps focus on something shown: what held it may have just gone away.
    pub(super) fn settle_focus(&mut self) {
        let good = self.focus.is_some_and(|at| self.can_focus(at));
        if good {
            return;
        }
        let from = self.focus;
        let visible = |at: &&u32| self.can_focus(**at);
        let next =
            from.and_then(|from| self.focusable.iter().filter(visible).find(|at| **at > from))
                .or_else(|| {
                    self.first.filter(|at| self.can_focus(*at)).as_ref().map(|_| {
                        self.focusable.iter().find(|at| Some(**at) == self.first).expect("one of them")
                    })
                })
                .or_else(|| self.focusable.iter().find(visible))
                .copied();
        if next != from {
            self.events.push(UiEvent::FocusMoved { from: from.map(UiNodeId), to: next.map(UiNodeId) });
            self.focus = next;
        }
    }

    /// What a node draws behind its children right now.
    pub(super) fn look_of(&self, at: usize) -> Option<&UiLook> {
        let node = &self.nodes[at];
        let Some(focus) = &node.focus else { return node.look.as_ref() };
        let index = Some(at as u32);
        if self.pressed() == index
            && let Some(pressed) = &focus.pressed
        {
            return Some(pressed);
        }
        if self.focus_shown
            && self.focus == index
            && let Some(focused) = &focus.focused
        {
            return Some(focused);
        }
        node.look.as_ref()
    }

    /// Runs a walk of steps, however a test or a capture wrote them, and says where focus was after each.
    /// `confirm` activates; the rest are [`UiStep`]s by name. A walk runs whatever the machine's state.
    ///
    /// # Errors
    ///
    /// A step that's neither.
    pub fn walk<'a>(
        &mut self,
        steps: impl IntoIterator<Item = &'a str>,
        now: Timestamp,
    ) -> Result<Vec<String>, String> {
        let mut seen = Vec::new();
        for name in steps {
            if name == "confirm" {
                if let Some(focus) = self.focus {
                    self.activate(focus, now);
                }
            } else {
                let step = UiStep::from_name(name)
                    .ok_or_else(|| format!("`{name}` isn't a step: up, down, left, right or confirm"))?;
                self.focus_shown = true;
                self.step(step, now);
            }
            seen.push(self.focus_name().unwrap_or_default().to_owned());
        }
        Ok(seen)
    }

    /// The shown nodes that take focus and that directions alone can't reach from where focus is: a
    /// screen with any has a player on a pad stuck out of them. What a scripted walk's test holds at
    /// each aspect a screen ships at.
    #[must_use]
    pub fn unreachable(&self) -> Vec<&str> {
        let mut reached: Vec<u32> = self.focus.into_iter().collect();
        let mut next = 0;
        while let Some(&from) = reached.get(next) {
            next += 1;
            for step in [UiStep::Up, UiStep::Down, UiStep::Left, UiStep::Right] {
                if let Some(to) = self.neighbour(from, step)
                    && !reached.contains(&to)
                {
                    reached.push(to);
                }
            }
        }
        self.focusable
            .iter()
            .filter(|at| self.can_focus(**at) && !reached.contains(at))
            .map(|at| &*self.nodes[*at as usize].name)
            .collect()
    }
}
