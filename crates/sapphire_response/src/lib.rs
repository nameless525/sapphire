//! How people take a blow: what it adds to the pose that their clips and their group give them.
//!
//! **The pose stays the animation's, and the bodies are only what a push adds to it:** a turn a segment and a way for the
//! pelvis ([`Offset`]), which begin with a blow and die away. Between blows there's nothing to step, nothing to pay and
//! nothing that could tremble.
//!
//! # Owns
//!
//! - **The bodies of whoever was pushed,** in a [`Figure`] of the physics crate, from the blow until they're home.
//! - **How they come back.** A part is turned to its pose by its segment's own strength, and the whole person goes home at
//!   2.5 Hz.
//! - **What that adds** to each one's pose, as of the last two ticks ([`Response::pushed`]).
//!
//! # Does not own
//!
//! - **The pose without a push,** which contacts there are, and what's drawn: the group's. It hands both of its last poses
//!   over tick by tick, and what's drawn never comes back as a pose to follow.
//! - **What a segment weighs, how strong it is and how far it bends:** the [`Body`]'s. What a hit is worth as a [`Blow`]: the
//!   game's.
//!
//! # A tick
//!
//! Once, as it begins:
//!
//! 1. *The pose moves on,* to where it is as the tick ends. Bodies that can't follow a jump go, and what they had added fades.
//! 2. *Whose time stands still* is held as they are, against the pose, from the second tick after a blow on. So a hitstop
//!    shows them bent as far as the blow takes them. They get their speeds back when it's over.
//! 3. *All are carried:* what the pose's speed changes by, each part's does. Bodies that only follow trail a clip by
//!    centimetres with nobody pushing.
//! 4. *The blow* gives the trunk, the neck and the head its speed.
//!
//! Then twice, over half a tick each: joints lose some of what they turn beyond the pose, each part is pulled to its turn, the
//! whole person goes home, and the figure solves the joints and their limits. What the pose doesn't let go of
//! ([`Member::led`]) stays with it to the bit, and holds what hangs from it.
//!
//! A person's bodies go once each part is within 5 mm and 3° of the pose and stays there for a tick, or 60 ticks after the
//! last blow. What's left fades over 12 more.
//!
//! **What's drawn is up to a tick late in the push, and never in the animation:** [`Response::pushed`] lays the last two
//! ticks' offsets, blended, on the pose of the frame. So a blow looks the same at any frame rate.
//!
//! # Not built yet
//!
//! Nobody meets anybody: whoever holds somebody who's struck doesn't give way, and neither does what stands around. No grip
//! says how hard it's pulled, and nobody goes limp.

#![forbid(unsafe_code)]

mod person;
mod rig;

/// A plain body with no neck and no clavicles of its own.
#[cfg(test)]
#[path = "../../sapphire_body/tests/plain/mod.rs"]
mod plain;

use std::sync::Arc;

#[cfg(doc)]
use sapphire_body::Offset;
use sapphire_body::{Blow, Body, Frame, SegmentId, Segments};
use sapphire_contact::MemberKey;
use sapphire_math::Vec3;
use sapphire_math::det::quat_nlerp;
use sapphire_physics::dynamics::{
    Figure, FigureDesc, FigureError, FigureRoom, FigureStep, Joint, Led, Part, PartState, REACH,
};

use person::Person;
use rig::PARTS;

/// A pose: a frame a segment under its parent's, and the pelvis's in the space that the tick is in.
pub(crate) type Pose = [Frame; SegmentId::COUNT];

/// A tick, and each of its two steps, in seconds.
const TICK: f32 = 1.0 / 60.0;
const STEP: f32 = TICK / 2.0;

/// The fastest a part goes, in m/s, and turns, in rad/s: whoever falls or is thrown is under it.
const MAX_SPEED: f32 = 40.0;
const MAX_SPIN: f32 = 47.0;

/// Somebody in the tick.
#[derive(Clone, Copy, Debug)]
pub struct Member<'a> {
    pub key: MemberKey,
    /// Theirs at the size they're drawn.
    pub body: &'a Arc<Body>,
    /// Their pose without any push, as the frame began that the tick is in, and as it ended. A frame a segment under its
    /// parent's, and the pelvis's in the tick's space.
    pub was: &'a [Frame; SegmentId::COUNT],
    pub is: &'a [Frame; SegmentId::COUNT],
    /// What the pose doesn't let go of: a foot that stands, a hand that holds. No push moves it.
    pub led: Segments,
    /// Whether their own time stands still while others' goes on.
    pub is_frozen: bool,
    pub blow: Option<Blow>,
}

impl Member<'_> {
    /// Their pose `share` of the way through the frame.
    fn pose(&self, share: f32) -> Pose {
        std::array::from_fn(|s| {
            let (was, is) = (self.was[s], self.is[s]);
            // What stands still keeps its bits, and so a blow does the same however the frames fall.
            let rotation = if share >= 1.0 || was.rotation == is.rotation {
                is.rotation
            } else {
                quat_nlerp(was.rotation, is.rotation, share)
            };
            let way = is.translation - was.translation;
            let translation = if share >= 1.0 { is.translation } else { was.translation + way * share };
            Frame { translation, rotation }
        })
    }
}

/// One tick of a group.
#[derive(Clone, Copy, Debug)]
pub struct Tick<'a> {
    /// How much of the frame that it's in had gone by as it ended, over 0 and up to 1.
    pub share: f32,
    /// A tick of another epoch than the last doesn't go on from it.
    pub epoch: u32,
    /// Where the space of all poses begins in the world. Its axes are the world's.
    pub origin: Vec3,
    /// By their keys' slots. Whoever isn't here any more is forgotten.
    pub members: &'a [Option<Member<'a>>; MemberKey::SLOTS],
}

impl Tick<'_> {
    fn member(&self, key: MemberKey) -> Option<&Member<'_>> {
        self.members[key.slot()].as_ref().filter(|member| member.key == key)
    }
}

/// The people of one group who were pushed.
#[derive(Debug)]
pub struct Response {
    figure: Figure,
    people: Vec<Option<Person>>,
    /// As many for each of them, and so in the figure, one after the other.
    parts: Vec<[Option<Part>; PARTS]>,
    /// By the part that each hangs.
    joints: Vec<[Option<Joint>; PARTS]>,
    states: Vec<[PartState; PARTS]>,
    /// Those who come in a tick.
    new: Vec<[Option<PartState>; PARTS]>,
    led: Vec<Led>,
    /// Where all of them lie for the figure to tell who overlaps: on one spot, so that nobody ever meets.
    rest: Vec<[PartState; PARTS]>,
    origin: Vec3,
    epoch: u32,
}

impl Response {
    /// Room for a group of `members`, with all the memory it will ever need. An error if this machine has no solver, or
    /// there are too many figures.
    pub fn new(members: usize) -> Result<Self, FigureError> {
        let parts = vec![[None; PARTS]; members];
        let joints = vec![[None; PARTS]; members];
        let rest = vec![[PartState::default(); PARTS]; members];
        let count = members * PARTS;
        let room = FigureRoom { parts: count, joints: count, limbs: 0, pairs: 4, contacts: 64 };
        let figure = Figure::with_room(room, &describe(&parts, &joints), rest.as_flattened())?;
        Ok(Self {
            figure,
            people: (0..members).map(|_| None).collect(),
            parts,
            joints,
            states: rest.clone(),
            new: vec![[None; PARTS]; members],
            led: Vec::with_capacity(count),
            rest,
            origin: Vec3::ZERO,
            epoch: 0,
        })
    }

    /// Whether anything of a push is left. Whoever draws the group has something new to draw for as long.
    #[must_use]
    pub fn is_awake(&self) -> bool {
        self.people.iter().any(Option::is_some)
    }

    /// `pose`, which is `member`'s as it's drawn without a push, with what the last two ticks did to them, `fraction` of the
    /// way from the one to the other. None for whoever nothing was done to.
    #[must_use]
    pub fn pushed(
        &self,
        member: MemberKey,
        fraction: f32,
        pose: &[Frame; SegmentId::COUNT],
    ) -> Option<[Frame; SegmentId::COUNT]> {
        let person = self.people.iter().flatten().find(|person| person.key == member)?;
        let [before, now] = &person.offsets;
        Some(if before == now { now.on(pose) } else { before.blend(now, fraction).on(pose) })
    }

    /// Forgets everybody, for another group.
    pub fn clear(&mut self) {
        self.people.fill_with(|| None);
    }

    /// One tick.
    pub fn step(&mut self, tick: &Tick<'_>) {
        let goes_on = std::mem::replace(&mut self.epoch, tick.epoch) == tick.epoch;
        let goes_on = self.go_to(tick.origin) && goes_on;
        self.new.fill([None; PARTS]);
        for place in &mut self.people {
            let Some(person) = place else { continue };
            match tick.member(person.key) {
                Some(member) => person.follow(member, tick.share, goes_on),
                None => *place = None,
            }
        }
        for member in tick.members.iter().flatten().filter(|member| member.blow.is_some()) {
            self.wake(member, tick);
        }
        let is_good = self.seat() && self.solve(tick);
        for (place, states) in self.people.iter_mut().zip(&self.states) {
            let Some(person) = place else { continue };
            if person.has_bodies() && is_good && person.end(states) {
                continue;
            }
            // Of a tick that isn't good nothing is drawn, and what came before it fades.
            person.let_go();
            if !person.fade(tick.member(person.key).is_some_and(|member| member.is_frozen)) {
                *place = None;
            }
        }
    }

    /// Moves everybody to a space that begins at `origin`. False if that's too far.
    fn go_to(&mut self, origin: Vec3) -> bool {
        let by = std::mem::replace(&mut self.origin, origin) - origin;
        if by == Vec3::ZERO || !self.is_awake() {
            return true;
        }
        for person in self.people.iter_mut().flatten() {
            person.shift(by);
        }
        for state in self.states.as_flattened_mut() {
            state.position += by;
        }
        self.figure.shift(by).is_ok()
    }

    /// Gives somebody who's struck bodies, if they have none.
    fn wake(&mut self, member: &Member<'_>, tick: &Tick<'_>) {
        let is_theirs =
            |place: &Option<Person>| place.as_ref().is_some_and(|person| person.key == member.key);
        let place = self.people.iter().position(is_theirs);
        let Some(place) = place.or_else(|| self.people.iter().position(Option::is_none)) else { return };
        let person = self.people[place].get_or_insert_with(|| Person::new(member, tick.share));
        if !person.has_bodies() {
            let states = person.wake();
            self.states[place] = states;
            self.new[place] = std::array::from_fn(|part| person.part(part).map(|_| states[part]));
        }
    }

    /// Tells the figure who's in it and how far their joints go. False if it won't have them.
    fn seat(&mut self) -> bool {
        let mut is_other = self.new.as_flattened().iter().any(Option::is_some);
        let places = self.people.iter_mut().zip(&mut self.parts).zip(&mut self.joints);
        for (place, ((person, parts), joints)) in places.enumerate() {
            let Some(person) = person.as_mut().filter(|person| person.has_bodies()) else {
                is_other |= parts.iter().any(Option::is_some);
                (*parts, *joints) = ([None; PARTS], [None; PARTS]);
                continue;
            };
            *parts = std::array::from_fn(|part| person.part(part));
            *joints = person.joints(place * PARTS);
        }
        let told = if is_other {
            let (rest, new) = (self.rest.as_flattened(), self.new.as_flattened());
            self.figure.change(&describe(&self.parts, &self.joints), rest, new)
        } else {
            self.figure.set_joints(self.joints.as_flattened()).map(|_| ())
        };
        told.is_ok()
    }

    /// The tick of all who have bodies. False if it came to nothing that could be drawn.
    fn solve(&mut self, tick: &Tick<'_>) -> bool {
        let mut has_any = false;
        for (person, states) in self.people.iter_mut().zip(&mut self.states) {
            let Some(person) = person.as_mut().filter(|person| person.has_bodies()) else { continue };
            has_any = true;
            if let Some(member) = tick.member(person.key) {
                person.begin(states, member.is_frozen, member.blow);
            }
        }
        for share in [0.5, 1.0] {
            if !has_any {
                break;
            }
            self.led.clear();
            let people = self.people.iter().zip(&mut self.states);
            for (place, (person, states)) in people.enumerate() {
                let Some(person) = person.as_ref().filter(|person| person.has_bodies()) else { continue };
                person.pull(states, share);
                self.led.extend(person.led(place * PARTS, share));
            }
            let step = FigureStep {
                seconds: STEP,
                // Their pose stands up already.
                gravity: Vec3::ZERO,
                velocity_passes: 10,
                position_passes: 2,
                led: &self.led,
                reach: REACH,
            };
            match self.figure.step(&step, self.states.as_flattened_mut(), None) {
                Ok(work) if !work.overflowed => {}
                _ => return false,
            }
        }
        true
    }
}

/// The figure of all who have bodies.
fn describe<'a>(parts: &'a [[Option<Part>; PARTS]], joints: &'a [[Option<Joint>; PARTS]]) -> FigureDesc<'a> {
    FigureDesc {
        parts: parts.as_flattened(),
        joints: joints.as_flattened(),
        friction: 0.5,
        restitution: 0.0,
        overlap: 0.001,
        // Nobody meets anybody yet.
        parting: 0.0,
        max_speed: MAX_SPEED,
        max_spin: MAX_SPIN,
    }
}
