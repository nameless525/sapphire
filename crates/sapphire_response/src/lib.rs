//! How people take a blow: what it adds to the pose that their clips and their group give them.
//!
//! **The pose stays the animation's, and the bodies are only what a push adds to it:** a turn a segment and a way for the
//! pelvis ([`Offset`]), which begin with a blow and die away. Between blows there's nothing to step, nothing to pay and
//! nothing that could tremble.
//!
//! # Owns
//!
//! - **The bodies of a group,** in one [`Figure`] of the physics crate, from a blow until everybody's home.
//! - **Who feels a blow:** whoever is struck, whoever holds them or is held by them, and so on. Nobody goes through anybody
//!   else either, and that's all: they stay with their pose to the bit.
//! - **What holds them up on the way:** the walls and furniture that the tick names ([`Tick::ground`]). A part that the pose
//!   has in place goes through them, as the pose does.
//! - **How they come back.** A part is turned to its pose by its segment's own strength, and the whole person goes home at
//!   2.5 Hz.
//! - **What that adds** to each one's pose, as of the last two ticks ([`Response::pushed`]).
//!
//! # Does not own
//!
//! - **The pose without a push,** which contacts there are, what stands around, and what's drawn: the group's. It hands both
//!   of its last poses over tick by tick, and what's drawn never comes back as a pose to follow.
//! - **What a segment weighs, how strong it is and how far it bends:** the [`Body`]'s. What a hit is worth as a [`Blow`]: the
//!   game's.
//!
//! # A tick
//!
//! Once, as it begins:
//!
//! 1. *The pose moves on,* to where it is as the tick ends. Bodies that can't follow a jump go, and what they had added fades.
//! 2. *What the pose has in each other the bodies don't have.* An answer lets flesh give, and bodies as thick as the skin would
//!    push each other out of an embrace. So the thicker of two people's capsules is thinner by what they overlap, and two parts
//!    of one's own don't meet once they did. Neither changes back until everybody's home (`press`). Nor do they have what the
//!    pose has in a wall (`walls`). From 3 ticks after a blow on an arm goes through whomever it would have to go through to
//!    get home.
//! 3. *Who holds whom* has a joint for it ([`Tie`]), where the pose has the hand and turned as it has it, give or take 10°. So
//!    nothing tugs at what the pose has open. A hand doesn't meet what it's on, and one that grips an arm none of that arm, nor
//!    does its forearm. The arms of two hands that hold each other do meet.
//! 4. *Whose time stands still* is held as they are, against the pose, from the second tick after a blow on. So a hitstop
//!    shows them bent as far as the blow takes them. They get their speeds back when it's over.
//! 5. *All are carried:* what the pose's speed changes by, each part's does. Bodies that only follow trail a clip by
//!    centimetres with nobody pushing.
//! 6. *The blow* gives the trunk, the neck and the head its speed.
//!
//! Then twice, over half a tick each: joints lose some of what they turn beyond the pose, each part is pulled to its turn, each
//! whole person goes home, and the figure solves contacts, joints and their limits. What the pose doesn't let go of
//! ([`Member::led`]) stays with it to the bit, and holds what hangs from it.
//!
//! **All bodies go together,** once each part of whoever feels it is within 5 mm and 3° of the pose, a hand that holds somebody
//! within 5°, and stays there for a tick, or 60 ticks after the last blow. What's left fades over 12 more, at first as fast as they were coming home.
//!
//! **What's drawn is up to a tick late in the push, and never in the animation:** [`Response::pushed`] lays the last two
//! ticks' offsets, blended, on the pose of the frame. So a blow looks the same at any frame rate.
//!
//! **It costs no more than there's room for.** Of a group's members at most 6 × 18 capsules are looked at against each other
//! once a tick, and twice from 3 ticks after a blow on. A step takes 64 contacts a member. If more meet, that tick isn't drawn,
//! what was there fades, and [`Response::step`] says so ([`Lost::NoRoom`]).
//!
//! # Not built yet
//!
//! No grip says how hard it's pulled, and nobody goes limp.

#![forbid(unsafe_code)]

#[cfg(test)]
mod crowded;
mod grip;
mod person;
mod press;
mod rig;
mod walls;

/// A plain body with no neck and no clavicles of its own.
#[cfg(test)]
#[path = "../../sapphire_body/tests/plain/mod.rs"]
mod plain;

use std::sync::Arc;

use sapphire_body::{Blow, Body, Frame, Offset, SegmentId, Segments};
use sapphire_contact::MemberKey;
use sapphire_math::Vec3;
use sapphire_math::det::quat_nlerp;
/// Something that stands around, in the space that the tick is in.
pub use sapphire_physics::dynamics::GroundPiece;
use sapphire_physics::dynamics::{
    Figure, FigureDesc, FigureError, FigureRoom, FigureStep, Joint, Led, Part, PartShape, PartState,
    reach_for,
};

use grip::Grips;
pub use grip::{MAX_TIES, Tie};
use person::{HOME_AGAIN, Person};
use press::{Pairs, Skin};
use rig::{PARTS, PELVIS};
use walls::Walls;

/// A pose: a frame a segment under its parent's, and the pelvis's in the space that the tick is in.
pub(crate) type Pose = [Frame; SegmentId::COUNT];

/// A tick, and each of its two steps, in seconds.
const TICK: f32 = 1.0 / 60.0;
const STEP: f32 = TICK / 2.0;

/// The fastest a part goes, in m/s, and turns, in rad/s: whoever falls or is thrown is under it.
const MAX_SPEED: f32 = 40.0;
const MAX_SPIN: f32 = 47.0;

/// How many pairs of parts a member may have near each other, and how many contacts, both on average.
const MEETS: usize = 64;
/// How many capsules somebody has at most: the chest's two and one for each other part.
const SKINS: usize = PARTS + 1;

/// The most of what stands around that a tick takes.
pub const MAX_GROUND: usize = 16;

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
    /// What the pose doesn't let go of: a foot that stands, a hand on a wall. No push moves it.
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
    /// Who has whom, at most [`MAX_TIES`]. What's past them isn't held.
    pub ties: &'a [Tie],
    /// What stands around: walls, furniture and heavy props, in the tick's space, at most [`MAX_GROUND`]. Give each the place
    /// that it had in the last tick. Nobody is in a box, a ball, a capsule or a plane for what the pose has in it, and they
    /// don't go in deeper.
    pub ground: &'a [GroundPiece],
}

impl Tick<'_> {
    fn member(&self, key: MemberKey) -> Option<&Member<'_>> {
        self.members[key.slot()].as_ref().filter(|member| member.key == key)
    }

    fn ties(&self) -> &[Tie] {
        &self.ties[..self.ties.len().min(MAX_TIES)]
    }
}

/// Why a tick came to nothing that could be drawn. Everybody's bodies are gone then, and what was there fades.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// More met than there's room for. A group of other people or a larger room has it.
    NoRoom,
    /// The solver had none of it: a blow, a wall or a limit that's no number or past what it takes. It's a fault of whoever
    /// gave that.
    Refused,
}

/// What came of a tick. Nothing in it is needed to draw anybody.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Went {
    pub lost: Option<Lost>,
}

/// The people of one group, for as long as a push moves any of them.
#[derive(Debug)]
pub struct Response {
    figure: Figure,
    people: Vec<Option<Person>>,
    /// As many for each of them, and so in the figure, one after the other.
    parts: Vec<[Option<Part>; PARTS]>,
    /// Everybody's own, by the part that each hangs, and after them the grips'.
    joints: Vec<Option<Joint>>,
    grips: Grips,
    /// Which parts don't meet. None is taken out while its two are there.
    apart: Pairs,
    /// Everybody's capsules where the pose has them as the tick ends.
    skins: Vec<Skin>,
    states: Vec<[PartState; PARTS]>,
    /// Those who come in a tick.
    new: Vec<[Option<PartState>; PARTS]>,
    led: Vec<Led>,
    walls: Walls,
    /// Where all of them lie for the figure to tell who overlaps: nobody, as [`Self::apart`] says who doesn't meet.
    rest: Vec<[PartState; PARTS]>,
    origin: Vec3,
    epoch: u32,
}

impl Response {
    /// Room for a group of `members`, with all the memory it will ever need. An error if this machine has no solver, or
    /// there are too many figures.
    pub fn new(members: usize) -> Result<Self, FigureError> {
        Self::with_room(members, members * MEETS)
    }

    /// The same with room for so many contacts.
    fn with_room(members: usize, contacts: usize) -> Result<Self, FigureError> {
        let count = members * PARTS;
        let parts = vec![[None; PARTS]; members];
        let joints = vec![None; count + MAX_TIES];
        // Each 10 m from the next, which is longer than anybody's part.
        let at =
            |place: usize| PartState { position: Vec3::X * (10.0 * place as f32), ..PartState::default() };
        let rest: Vec<_> =
            (0..members).map(|person| std::array::from_fn(|part| at(person * PARTS + part))).collect();
        let pairs = members * MEETS;
        let room = FigureRoom { parts: count, joints: joints.len(), limbs: count, pairs, contacts };
        let figure = Figure::with_room(room, &describe(&parts, &joints), rest.as_flattened())?;
        Ok(Self {
            figure,
            people: (0..members).map(|_| None).collect(),
            parts,
            joints,
            grips: Grips::default(),
            apart: Pairs::with_room(members),
            skins: Vec::with_capacity(members * SKINS),
            states: rest.clone(),
            new: vec![[None; PARTS]; members],
            led: Vec::with_capacity(count),
            walls: Walls::new(),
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
    /// way from the one to the other. None for whoever nothing was done to: they stand as they would.
    #[must_use]
    pub fn pushed(
        &self,
        member: MemberKey,
        fraction: f32,
        pose: &[Frame; SegmentId::COUNT],
    ) -> Option<[Frame; SegmentId::COUNT]> {
        let person = self.people.iter().flatten().find(|person| person.key == member)?;
        let [before, now] = &person.offsets;
        if *before == Offset::NOTHING && *now == Offset::NOTHING {
            return None;
        }
        Some(if before == now { now.on(pose) } else { before.blend(now, fraction).on(pose) })
    }

    /// Forgets everybody, for another group, and which walls they were too deep in.
    pub fn clear(&mut self) {
        self.people.fill_with(|| None);
        self.walls.forget();
    }

    /// One tick.
    pub fn step(&mut self, tick: &Tick<'_>) -> Went {
        let goes_on = std::mem::replace(&mut self.epoch, tick.epoch) == tick.epoch;
        let goes_on = self.go_to(tick.origin) && goes_on;
        self.new.fill([None; PARTS]);
        for (number, place) in self.people.iter_mut().enumerate() {
            let Some(person) = place else { continue };
            match tick.member(person.key) {
                Some(member) if person.follow(member, tick.share, goes_on) => {}
                Some(_) => self.grips.cut(number),
                None => *place = None,
            }
        }
        self.gather(tick);
        self.grips.settle(tick.ties(), &self.people, self.states.as_flattened(), &mut self.apart);
        self.let_home();
        self.make_room(tick.ground);
        let lost = if self.seat() { self.solve(tick).err() } else { Some(Lost::Refused) };
        self.end(tick, lost.is_none());
        Went { lost }
    }

    /// How deep the last tick left anybody's bodies in what stands around ([`Tick::ground`]) at most, as thick as the skin, in
    /// metres: with what the pose has there already, for all that flesh gives, and in a wall that's left out too. What the pose
    /// keeps in place doesn't count. 0 with nobody's bodies there, so also once they're gone and what they added fades.
    ///
    /// It's measured anew with each call, for about a seventh of what a tick costs, so it's for whoever looks at it and not for
    /// a game that plays.
    #[must_use]
    pub fn in_ground(&self) -> f32 {
        if self.walls.are_none() {
            return 0.0;
        }
        let mut most = 0.0_f32;
        for (person, states) in self.people.iter().zip(&self.states) {
            let Some(person) = person.as_ref().filter(|person| person.has_bodies()) else { continue };
            let loose = person.skins_at(0, states).filter(|skin| !person.is_led(skin.part));
            most = loose.map(|skin| self.walls.deepest(&skin)).fold(most, f32::max);
        }
        most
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

    /// Finds out who feels a push. A blow gives everybody bodies who has none, and whoever joins while there are some gets
    /// theirs too.
    fn gather(&mut self, tick: &Tick<'_>) {
        let is_struck = tick.members.iter().flatten().any(|member| member.blow.is_some());
        if !is_struck && !self.people.iter().flatten().any(Person::has_bodies) {
            return;
        }
        for member in tick.members.iter().flatten() {
            let place = person_of(&self.people, member.key);
            // Whoever's clip was cut has none until the next blow, or until what a push had added is gone.
            if place.is_none() || is_struck {
                self.wake(member, place, tick);
            }
        }
        let mut struck = [false; MemberKey::SLOTS];
        let mut free = [false; MemberKey::SLOTS];
        for (place, person) in self.people.iter().enumerate() {
            let Some(person) = person.as_ref().filter(|person| person.has_bodies()) else { continue };
            struck[place] = tick.member(person.key).is_some_and(|member| member.blow.is_some());
            free[place] = person.is_free || struck[place];
        }
        // Whoever holds them or is held by them feels it with them, and so on: from one to the next each time.
        for _ in 1..self.people.len() {
            for tie in tick.ties() {
                let [Some(a), Some(b)] = tie.ends.map(|(key, ..)| person_of(&self.people, key)) else {
                    continue;
                };
                for feels in [&mut struck, &mut free] {
                    let either = feels[a] || feels[b];
                    (feels[a], feels[b]) = (either, either);
                }
            }
        }
        for (place, person) in self.people.iter_mut().enumerate() {
            let Some(person) = person.as_mut().filter(|person| person.has_bodies()) else { continue };
            if free[place] {
                person.free();
            }
            let is_frozen = tick.member(person.key).is_some_and(|member| member.is_frozen);
            person.go_on(struck[place], is_frozen);
        }
    }

    /// Gives somebody bodies, if they have none.
    fn wake(&mut self, member: &Member<'_>, place: Option<usize>, tick: &Tick<'_>) {
        let Some(place) = place.or_else(|| self.people.iter().position(Option::is_none)) else { return };
        let person = self.people[place].get_or_insert_with(|| Person::new(member, tick.share));
        if !person.has_bodies() {
            let states = person.wake();
            self.states[place] = states;
            self.new[place] = std::array::from_fn(|part| person.part(part).map(|_| states[part]));
            self.apart.forget(place);
        }
    }

    /// Lets arms through whomever a blow has put them on the wrong side of, once all are on their way back.
    fn let_home(&mut self) {
        self.skins.clear();
        for (place, (person, states)) in self.people.iter().zip(&self.states).enumerate() {
            let Some(person) = person.as_ref().filter(|person| person.is_going_home()) else { continue };
            self.skins.extend(person.skins_at(place * PARTS, states));
        }
        let home = |part: usize, point| {
            let (place, part) = (part / PARTS, part % PARTS);
            let person = self.people[place].as_ref();
            person.map_or(Vec3::ZERO, |person| person.way_home(part, &self.states[place][part], point))
        };
        press::let_home(&self.skins, HOME_AGAIN.metres, home, &mut self.apart);
    }

    /// Takes away what the pose has in each other as the tick ends, and in what stands around.
    fn make_room(&mut self, ground: &[GroundPiece]) {
        self.skins.clear();
        for (place, person) in self.people.iter().enumerate() {
            let Some(person) = person.as_ref().filter(|person| person.has_bodies()) else { continue };
            self.skins.extend(person.skins(place * PARTS));
        }
        press::find(&mut self.skins, &mut self.apart);
        if self.skins.is_empty() {
            self.walls.forget();
            return;
        }
        self.walls.hear(ground);
        for skin in &mut self.skins {
            let person = self.people[skin.part / PARTS].as_ref();
            if person.is_some_and(|person| !person.is_led(skin.part % PARTS)) {
                skin.over = skin.over.max(self.walls.over(skin));
            }
        }
        for skin in &self.skins {
            if let Some(person) = &mut self.people[skin.part / PARTS] {
                person.lose([skin.part % PARTS, skin.which], skin.over);
            }
        }
    }

    /// Tells the figure who's in it, how thick they are, how far their joints go and who doesn't meet. False if it won't have
    /// that.
    fn seat(&mut self) -> bool {
        let mut is_other = self.new.as_flattened().iter().any(Option::is_some);
        let (own, grips) = self.joints.split_at_mut(self.people.len() * PARTS);
        let own = own.as_chunks_mut::<PARTS>().0;
        for (place, ((person, parts), joints)) in
            self.people.iter_mut().zip(&mut self.parts).zip(own).enumerate()
        {
            let Some(person) = person.as_mut().filter(|person| person.has_bodies()) else {
                if parts.iter().any(Option::is_some) {
                    is_other = true;
                    self.apart.forget(place);
                    (*parts, *joints) = ([None; PARTS], [None; PARTS]);
                }
                continue;
            };
            for (part, was) in parts.iter_mut().enumerate() {
                let is = person.part(part);
                // Somebody new comes with theirs.
                if *was != is
                    && self.new[place][part].is_none()
                    && let Some(Part { shape: PartShape::Limbs(first, second), .. }) = &is
                    && self.figure.set_limbs(place * PARTS + part, first, second.as_ref()).is_err()
                {
                    return false;
                }
                *was = is;
            }
            is_other |= put(joints, person.joints(place * PARTS));
        }
        is_other |= put(grips, self.grips.joints(&self.people));
        let told = if is_other {
            let (rest, new) = (self.rest.as_flattened(), self.new.as_flattened());
            self.figure.change(&describe(&self.parts, &self.joints), rest, new)
        } else {
            self.figure.set_joints(&self.joints).map(|_| ())
        };
        let told = if self.apart.has_news() {
            told.and_then(|()| self.figure.set_apart(self.apart.iter()))
        } else {
            told
        };
        told.is_ok() && self.walls.tell(&mut self.figure).is_ok()
    }

    /// The tick of all who have bodies.
    fn solve(&mut self, tick: &Tick<'_>) -> Result<(), Lost> {
        let mut first = None;
        for (person, states) in self.people.iter_mut().zip(&mut self.states) {
            let Some(person) = person.as_mut().filter(|person| person.has_bodies()) else { continue };
            person.begin(states, tick.member(person.key).and_then(|member| member.blow));
            first.get_or_insert(person.way(PELVIS)[1].velocity);
        }
        let Some(first) = first else { return Ok(()) };
        for share in [0.5, 1.0] {
            self.led.clear();
            // Against the first one: a group that runs or falls together closes in on nobody.
            let mut fastest = 0.0_f32;
            let people = self.people.iter().zip(&mut self.states);
            for (place, (person, states)) in people.enumerate() {
                let Some(person) = person.as_ref().filter(|person| person.has_bodies()) else { continue };
                person.pull(states, share);
                self.led.extend(person.led(place * PARTS, share));
                fastest =
                    person.parts().map(|part| states[part].velocity.distance(first)).fold(fastest, f32::max);
            }
            let step = FigureStep {
                seconds: STEP,
                // Their pose stands up already.
                gravity: Vec3::ZERO,
                velocity_passes: 10,
                position_passes: 2,
                led: &self.led,
                reach: reach_for(fastest, STEP),
            };
            match self.figure.step(&step, self.states.as_flattened_mut(), None) {
                Ok(work) if !work.overflowed => {}
                Ok(_) => return Err(Lost::NoRoom),
                Err(_) => return Err(Lost::Refused),
            }
        }
        Ok(())
    }

    /// Takes what came of the tick, and lets go of everybody once all are home. Of a tick that isn't good nothing is drawn, and
    /// what came before it fades.
    fn end(&mut self, tick: &Tick<'_>, is_good: bool) {
        let mut are_home = true;
        for (number, (place, states)) in self.people.iter_mut().zip(&self.states).enumerate() {
            let Some(person) = place else { continue };
            if person.has_bodies() && is_good && person.end(states) {
                are_home &= person.is_home(states, |part| self.grips.holds(number * PARTS + part));
                continue;
            }
            person.let_go();
            if !person.fade(tick.member(person.key).is_some_and(|member| member.is_frozen)) {
                *place = None;
            }
        }
        if are_home {
            self.people.iter_mut().flatten().for_each(Person::let_go);
        }
    }
}

/// Where somebody has their place.
fn person_of(people: &[Option<Person>], key: MemberKey) -> Option<usize> {
    people.iter().position(|person| person.as_ref().is_some_and(|person| person.key == key))
}

/// Puts `new` joints in place of others. Whether they hold other parts together than those did.
fn put(joints: &mut [Option<Joint>], new: impl IntoIterator<Item = Option<Joint>>) -> bool {
    let holds = |joint: &Option<Joint>| joint.map(|joint| [joint.parent, joint.child]);
    joints.iter_mut().zip(new).fold(false, |is_other, (joint, new)| {
        let was = std::mem::replace(joint, new);
        is_other | (holds(&was) != holds(&new))
    })
}

/// The figure of all who have bodies.
fn describe<'a>(parts: &'a [[Option<Part>; PARTS]], joints: &'a [Option<Joint>]) -> FigureDesc<'a> {
    FigureDesc {
        parts: parts.as_flattened(),
        joints,
        friction: 0.5,
        restitution: 0.0,
        overlap: 0.001,
        // Nobody waits to meet: who doesn't once, doesn't until all bodies go.
        parting: 0.0,
        max_speed: MAX_SPEED,
        max_spin: MAX_SPIN,
    }
}

#[cfg(test)]
mod tests {
    use sapphire_body::Joints;
    use sapphire_contact::{ContactId, ContactKey, GroupKey};
    use sapphire_math::Transform;
    use sapphire_serialize::AssetId;

    use super::*;

    /// A made-up body without a neck of its own.
    pub(crate) fn somebody() -> Arc<Body> {
        let rig = AssetId::from_bytes([7; 16]);
        let (profile, parents) = plain::body(rig);
        let rest = vec![Transform { translation: Vec3::NEG_Y * 0.1, ..Transform::IDENTITY }; parents.len()];
        let joints = Joints { parents: &parents, rest: &rest };
        Arc::new(Body::new(profile, rig, joints).expect("made for it").expect("a body"))
    }

    /// Each has the next one's hand, and a fifth nobody's: all four feel a blow in its very tick, in whatever order the holds are
    /// told.
    #[test]
    fn a_blow_reaches_all_who_hold_each_other_at_once() {
        let body = somebody();
        let who = |slot| MemberKey::new(slot, 1).expect("a slot");
        let mut ties = [0, 1, 2].map(|number| Tie {
            key: ContactKey {
                group: GroupKey { run: 1, slot: 0, generation: 1 },
                contact: ContactId::new(number).expect("a number"),
                generation: 0,
            },
            ends: [
                (who(number as u8), SegmentId::LeftHand, Vec3::ZERO),
                (who(number as u8 + 1), SegmentId::RightHand, Vec3::ZERO),
            ],
            tolerance: 0.02,
            is_firm: false,
        });
        for _ in 0..2 {
            let poses: [Pose; 5] = std::array::from_fn(|at| {
                let mut pose = [Frame::IDENTITY; SegmentId::COUNT];
                pose[0].translation = Vec3::X * 3.0 * at as f32;
                pose
            });
            let members = std::array::from_fn(|slot| {
                Some(Member {
                    key: who(slot as u8),
                    body: &body,
                    was: poses.get(slot)?,
                    is: poses.get(slot)?,
                    led: Segments::NONE,
                    is_frozen: false,
                    blow: (slot == 0).then(|| Blow { velocity: Vec3::X, ..Blow::default() }),
                })
            });
            let mut response = Response::new(6).expect("a solver");
            response.step(&Tick {
                share: 1.0,
                epoch: 0,
                origin: Vec3::ZERO,
                members: &members,
                ties: &ties,
                ground: &[],
            });
            let free: Vec<_> = response.people.iter().flatten().map(|person| person.is_free).collect();
            assert_eq!(free, [true, true, true, true, false]);
            ties.reverse();
        }
    }
}
