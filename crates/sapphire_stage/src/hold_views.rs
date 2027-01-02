//! The view of holds (M7 I7): who holds whom as it's drawn, what people who do so keep out of, and which holds somebody wants.
//! `dev` builds alone have it: a shipping build compiles none of this, and its `--debug-draw holds` is refused.
//!
//! `--debug-draw holds` turns it on, and so does the cvar `combat.view_holds`, which the overlay's combat panel lists.
//!
//! - **Each contact** is a ball on the place that comes and a line from there to the place it comes to, whose colour says how it
//!   stands ([`palette`]). The line is as long as the two are drawn apart, a push included. In a hold that's met that's nothing,
//!   and the ball is all there is to see. Its label says the gap.
//! - **What a group keeps out of** ([`Group::around`]), as it was told. So a wall that's told thicker than it is stands there as
//!   it was told.
//! - **Over each group** a label with its people, its holds and what stands around it, and beneath it over the first what the
//!   frame did for all of them ([`GroupCounts`]).
//! - **Each hold that a [`HoldKeeper`](crate::scene::joined::HoldKeeper) is asked for** is a line over its people's heads, whose
//!   colour says what came of it ([`Wish`]), with its name. So it's there for a hold that no group has.
//!
//! It reads what was drawn and tells nobody anything, so everybody stands as they would without it.

use std::fmt::{self, Display};

use sapphire_core::Name;
use sapphire_core::cvar::Cvar;
use sapphire_core::debug_draw::{self, Shape, Style};
use sapphire_ecs::prelude::*;
use sapphire_interaction::{Group, GroupCounts, Solid, SolveFor, TouchState};
use sapphire_math::Vec3;

use crate::scene::Scene;
use crate::scene::joined::Wish;

/// The view's colours.
pub mod palette {
    use sapphire_core::debug_draw::Color;

    /// A contact that comes, one that's held, one that's drawn open, and one that's let go.
    pub const COMES: Color = Color::YELLOW;
    pub const MET: Color = Color::GREEN;
    pub const OPEN: Color = Color::RED;
    pub const GOES: Color = Color::BLUE;
    /// What a group keeps out of.
    pub const AROUND: Color = Color::ORANGE;
    /// A hold that's wanted and is on, one that waits, one that can't be had, and one that the last frame ended.
    pub const ON: Color = Color::CYAN;
    pub const WAITS: Color = Color::MAGENTA;
    pub const NEVER: Color = Color::BLACK;
    pub const ENDED: Color = Color::WHITE;
}

/// The ball on a contact, in metres.
const BALL: f32 = 0.02;
/// How high over where somebody stands a wanted hold is drawn and a group has its label, in metres.
const OVER: f32 = 1.65;
const HIGHER: f32 = 0.06;

pub(crate) static HOLDS: Cvar<bool> = Cvar::new(
    "combat.view_holds",
    false,
    "The view of holds: contacts and how far open they're drawn, what people who hold each other keep out of, and the holds \
     somebody wants (M7 I7).",
);

/// Turns the view on, for `--debug-draw holds`.
pub fn turn_on() {
    HOLDS.set(true).expect("a boolean has no range");
}

/// One thing that the view draws.
pub(crate) enum Mark<'a> {
    Shape(Shape, Style),
    Label(Vec3, Style, fmt::Arguments<'a>),
}

fn put(mark: Mark<'_>) {
    match mark {
        Mark::Shape(shape, style) => debug_draw::shape(shape, style),
        Mark::Label(at, style, text) => debug_draw::label(at, style, text),
    }
}

/// Draws the groups of the frame that `scene` has finished, if the view is on.
pub(crate) fn draw(scene: &Scene) {
    if HOLDS.get() && debug_draw::enabled() {
        groups(scene, &mut put);
    }
}

/// Draws a hold that somebody wants, if the view is on.
pub(crate) fn draw_wish(scene: &Scene, hold: Name, who: &[Entity], wish: Wish) {
    if HOLDS.get() && debug_draw::enabled() {
        wanted(scene, (hold, who, wish), &mut put);
    }
}

pub(crate) fn groups(scene: &Scene, put: &mut impl FnMut(Mark<'_>)) {
    let mut counts = Some(scene.hold_counts());
    for group in scene.groups() {
        one(group, put);
        let stands = |at: fn(Vec3, Vec3) -> Vec3| group.whereabouts().map(|who| who.stands).reduce(at);
        if let (Some(low), Some(high)) = (stands(Vec3::min), stands(Vec3::max)) {
            let at = (low + high) / 2.0 + Vec3::Y * (OVER + HIGHER);
            let GroupCounts { members, holds, responses, obstacles, .. } = group.counts();
            let style = Style::new(palette::MET).on_top();
            let text =
                format_args!("{members} people, {holds} holds, {responses} pushed, {obstacles} around");
            put(Mark::Label(at, style, text));
            if let Some(counts) = counts.take() {
                put(Mark::Label(at + Vec3::Y * HIGHER, style, format_args!("{}", Did(&counts))));
            }
        }
    }
}

fn one(group: &Group, put: &mut impl FnMut(Mark<'_>)) {
    group.touches(|touch| {
        let style = Style::new(match touch.state {
            TouchState::Comes => palette::COMES,
            TouchState::Met => palette::MET,
            TouchState::Open => palette::OPEN,
            TouchState::Goes => palette::GOES,
        });
        let [from, to] = touch.ends;
        put(Mark::Shape(Shape::Sphere { center: from, radius: BALL }, style.on_top()));
        put(Mark::Shape(Shape::Line { from, to }, style.on_top()));
        put(Mark::Label(from, style, format_args!("{:.1} mm", touch.gap * 1e3)));
    });
    for obstacle in group.around() {
        let at = obstacle.at;
        let shape = match obstacle.shape {
            Solid::Box { half } => {
                Shape::OrientedBox { center: at.translation, half_extents: half, rotation: at.rotation }
            }
            Solid::Capsule { half, radius } => {
                let [from, to] = [-half, half].map(|y| at.point(Vec3::Y * y));
                Shape::Capsule { from, to, radius }
            }
        };
        put(Mark::Shape(shape, Style::new(palette::AROUND)));
    }
}

pub(crate) fn wanted(
    scene: &Scene,
    (hold, who, wish): (Name, &[Entity], Wish),
    put: &mut impl FnMut(Mark<'_>),
) {
    let style = Style::new(match wish {
        Wish::On => palette::ON,
        Wish::Waits(_) => palette::WAITS,
        Wish::Never(_) => palette::NEVER,
        Wish::Ended(_) => palette::ENDED,
    });
    // Whoever isn't drawn stands nowhere.
    let stands = |who: &Entity| Some(scene.finished()?.root_of(*who)?.w_axis.truncate() + Vec3::Y * OVER);
    let mut places = who.iter().filter_map(stands);
    let Some(first) = places.next() else { return };
    for other in places {
        put(Mark::Shape(Shape::Line { from: first, to: other }, style.on_top()));
    }
    put(Mark::Label(first, style, format_args!("{hold}: {}", Came(wish))));
}

/// What a frame did, in a line.
struct Did<'a>(&'a GroupCounts);

impl Display for Did<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(counts) = self;
        let answers = counts.solves(SolveFor::Answer);
        let [walks, mends] = [SolveFor::Walk, SolveFor::Mend].map(|what| counts.solves(what).solves);
        let (solves, steps, gave_up) = (answers.solves, answers.steps, answers.gave_up);
        write!(f, "{solves} solves, {steps} steps, {gave_up} gave up, {walks} walks, {mends} mends")
    }
}

/// What came of a hold that's wanted.
struct Came(Wish);

impl Display for Came {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Wish::On => f.write_str("on"),
            Wish::Waits(why) => write!(f, "waits, {why:?}"),
            Wish::Never(why) => write!(f, "never, {why:?}"),
            Wish::Ended(how) => write!(f, "ended, {how:?}"),
        }
    }
}
