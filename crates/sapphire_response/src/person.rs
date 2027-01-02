//! One person whose bodies are there: how their parts are carried along, struck and pulled home, and what that adds to their
//! pose.

use std::sync::Arc;

use sapphire_body::{Blow, Body, JointLimit, Offset, SegmentId, Segments};
use sapphire_contact::MemberKey;
use sapphire_math::det::{quat_conjugate, quat_mul, quat_nlerp, quat_normalize, quat_rotate, spin};
use sapphire_math::{Quat, Vec3};
#[cfg(doc)]
use sapphire_physics::dynamics::MOST_SLACK;
use sapphire_physics::dynamics::{Joint, Led, Near, Part, PartState, Pull, damp_joints, is_back, pull};

use crate::press::Skin;
use crate::rig::{self, NO_PART, PARTS, PELVIS, Pieces, SEGMENTS};
use crate::{MAX_SPEED, Member, Pose, STEP, TICK};

/// How much of what two jointed parts turn against each other, beyond what the pose has them turn, goes in a step.
const JOINT_DAMPING: f32 = 0.05;
/// How hard the whole person is pulled home, in Hz. Each part's own pull only turns it.
const HOME: f32 = 2.5;
/// Ticks from a blow for as long as somebody whose time stands still goes on: by then they're as far as it takes them.
const RECOIL: u32 = 2;
/// How near its pose every part has to be, and stay for a tick, for somebody's bodies to go.
pub(crate) const HOME_AGAIN: Near = Near { metres: 0.005, radians: 3.0 * std::f32::consts::PI / 180.0 };
/// The same for a hand that holds somebody. It turns with what both arms are off, so it's the last to come home, and what's left
/// of all the others would wait for it.
const HOLDING: Near = Near { radians: 5.0 * std::f32::consts::PI / 180.0, ..HOME_AGAIN };
/// And after so many ticks from the last blow they go wherever they are: a clip that swings twice a second is never near.
const LONGEST: u32 = 60;
/// From so many ticks after the last blow on nothing may keep an arm from home. After [`RECOIL`] a blow has taken them as far as
/// it does, so a tick later they're on their way back. Waiting longer only lets an arm hang: over 1,080 blows on shipped people a
/// hand opened by up to 141 mm with 12 ticks, 100 with 6 and 42 with 3, and went up to 78, 57 and 47 mm deeper.
const TURNED: u32 = 3;
/// Over how many ticks what's left then fades.
const FADE: u32 = 12;
/// How far a part's place in the pose may go against the pelvis's in a tick, in metres, and how far it may turn, in radians a
/// second, that being 45° in a tick. Beyond that the clip was cut, and no body can follow.
const JUMP: f32 = 0.2;
const JUMP_TURN: f32 = 0.25 * std::f32::consts::PI / TICK;
/// What's left after a tick of how far a part was off as the pose took hold of it, such as a foot that comes down in a recoil.
/// And of how far a hand was as it took hold of somebody.
pub(crate) const LEFT: f32 = 0.7;
/// Less than this is none, in metres and in shares of a turn.
pub(crate) const NONE_LEFT: f32 = 1e-5;
/// By how much more than before the pose has to have somebody in another for a capsule to get thinner, in metres. The solver
/// leaves as much be.
const THINNER_BY: f32 = 5e-4;

#[derive(Clone, Copy, Debug)]
enum Phase {
    /// They have bodies.
    Pushed {
        /// Ticks that went by for them since the last blow that they felt.
        since: u32,
    },
    /// They have none any more, and what was left of the push fades, for `gone` ticks by now.
    Fading { gone: u32 },
}

/// Somebody who was pushed, or who stands by whoever was, until nothing of it is left.
#[derive(Clone, Debug)]
pub(crate) struct Person {
    pub key: MemberKey,
    /// Whether a push may move them: they were struck, or somebody who was has them or is had by them. All of anybody else goes
    /// where the pose has it, though nobody goes through them.
    pub is_free: bool,
    /// By how much each part's capsules are thinner than the skin.
    lost: [[f32; 2]; PARTS],
    body: Arc<Body>,
    pieces: Pieces,
    /// The pose without the push as the last tick ended, and the joints' limits opened as far as it goes.
    pose: Pose,
    limits: [JointLimit; SegmentId::COUNT],
    /// Where that pose has each part, and how fast it went there: a tick before, and as that tick ended.
    from: [PartState; PARTS],
    to: [PartState; PARTS],
    /// The pose doesn't let go of these.
    led: Segments,
    phase: Phase,
    /// What the push had added as their bodies went.
    left: Offset,
    /// Whether they're held as they are, since their time stands still.
    pub is_stopped: bool,
    /// How each part that's held is against the pose: places, turns and speeds as differences. It dies away in one that the
    /// pose has, and stays while their time stands still. None for a part that's free.
    held: [Option<PartState>; PARTS],
    /// What the push had added to the pose as the tick before the last ended, and what it had as the last did.
    pub offsets: [Offset; 2],
}

/// How `state` is against `target`.
fn against(state: &PartState, target: &PartState) -> PartState {
    PartState {
        position: state.position - target.position,
        rotation: quat_normalize(quat_mul(state.rotation, quat_conjugate(target.rotation))),
        velocity: state.velocity - target.velocity,
        spin: state.spin - target.spin,
    }
}

/// `off`, as [`against`] has it, on `target`.
fn beside(target: &PartState, off: &PartState) -> PartState {
    PartState {
        position: target.position + off.position,
        rotation: quat_normalize(quat_mul(off.rotation, target.rotation)),
        velocity: target.velocity + off.velocity,
        spin: target.spin + off.spin,
    }
}

/// What's left of `off` a tick later.
fn lessened(off: &PartState) -> PartState {
    let turn = quat_nlerp(Quat::IDENTITY, off.rotation, LEFT);
    if off.position.length() < NONE_LEFT && turn.xyz().length() < NONE_LEFT {
        return PartState::default();
    }
    PartState {
        position: off.position * LEFT,
        rotation: turn,
        velocity: off.velocity * LEFT,
        spin: off.spin * LEFT,
    }
}

impl Person {
    /// Who gets bodies as this tick begins, whose end is `share` of the way through the frame. For them the pose stands where it
    /// is as the tick ends, and the next one gives their parts its speed.
    pub fn new(member: &Member<'_>, share: f32) -> Self {
        let pieces = rig::pieces(member.body);
        let pose = member.pose(share);
        let mut person = Self {
            key: member.key,
            is_free: false,
            lost: [[0.0; 2]; PARTS],
            body: Arc::clone(member.body),
            limits: member.body.limits_widened_to(&pose),
            pose,
            from: [PartState::default(); PARTS],
            to: [PartState::default(); PARTS],
            led: member.led,
            phase: Phase::Fading { gone: 0 },
            left: Offset::NOTHING,
            is_stopped: false,
            held: [None; PARTS],
            offsets: [Offset::NOTHING, Offset::NOTHING],
            pieces,
        };
        person.to = person.places(&person.pose);
        person.from = person.to;
        person
    }

    /// Whether the pose goes farther in this tick than any body could.
    fn jumps(&self) -> bool {
        let pelvis = self.to[PELVIS].velocity;
        // Asked so that what isn't a number jumps too.
        let keeps_up =
            |to: &PartState| (to.velocity - pelvis).length() * TICK <= JUMP && to.spin.length() <= JUMP_TURN;
        !(pelvis.length() <= MAX_SPEED && self.to.iter().all(keeps_up))
    }

    /// Where `pose` has each part. It says nothing of how that moves.
    fn places(&self, pose: &Pose) -> [PartState; PARTS] {
        let model = Body::in_model(pose);
        std::array::from_fn(|place| {
            let at = self.pieces[place].map(|piece| model[SEGMENTS[place].index()].then(piece.own));
            at.map_or(PartState::default(), |at| PartState {
                position: at.translation,
                rotation: at.rotation,
                ..PartState::default()
            })
        })
    }

    /// The parts somebody has, by their place.
    pub fn parts(&self) -> impl Iterator<Item = usize> + '_ {
        (0..PARTS).filter(|&place| self.pieces[place].is_some())
    }

    pub fn has_bodies(&self) -> bool {
        matches!(self.phase, Phase::Pushed { .. })
    }

    /// Whether they have bodies that are on their way back.
    pub fn is_going_home(&self) -> bool {
        matches!(self.phase, Phase::Pushed { since } if since > TURNED)
    }

    /// How far it is from a point of a part at `state` to where the pose has that point as this tick ends.
    pub fn way_home(&self, place: usize, state: &PartState, point: Vec3) -> Vec3 {
        let (to, own) =
            (&self.to[place], quat_rotate(quat_conjugate(state.rotation), point - state.position));
        to.position + quat_rotate(to.rotation, own) - point
    }

    /// Goes along with the pose to where it is as this tick ends. If that jumps, or the tick doesn't go on from the last one,
    /// the bodies go, and what they had added fades. False then.
    pub fn follow(&mut self, member: &Member<'_>, share: f32, goes_on: bool) -> bool {
        self.pose = member.pose(share);
        self.led = member.led;
        let ends = self.places(&self.pose);
        self.from = std::mem::replace(&mut self.to, ends);
        for (to, from) in self.to.iter_mut().zip(&self.from) {
            to.velocity = (to.position - from.position) / TICK;
            to.spin = spin(from.rotation, to.rotation, TICK);
        }
        let goes_on = goes_on && !self.jumps();
        if !goes_on {
            // It stands where it ends, as for somebody new.
            for to in &mut self.to {
                (to.velocity, to.spin) = (Vec3::ZERO, Vec3::ZERO);
            }
            self.from = self.to;
            self.let_go();
        }
        goes_on
    }

    /// The space of all poses begins elsewhere, `by` from where it did as seen from there.
    pub fn shift(&mut self, by: Vec3) {
        self.pose[0].translation += by;
        for state in self.from.iter_mut().chain(&mut self.to) {
            state.position += by;
        }
    }

    /// The bodies go, and what they've added fades from the next tick on.
    pub fn let_go(&mut self) {
        if self.has_bodies() {
            (self.is_stopped, self.held) = (false, [None; PARTS]);
            self.left = self.offsets[1].clone();
            self.phase = Phase::Fading { gone: 0 };
        }
    }

    /// Gives them bodies, as this tick begins: where they're drawn, as fast as their pose.
    pub fn wake(&mut self) -> [PartState; PARTS] {
        let drawn = self.places(&self.offsets[1].on(&self.pose));
        let bare = self.places(&self.pose);
        self.phase = Phase::Pushed { since: 0 };
        (self.is_free, self.lost) = (false, [[0.0; 2]; PARTS]);
        std::array::from_fn(|place| {
            let off = against(&drawn[place], &bare[place]);
            let still = PartState { velocity: Vec3::ZERO, spin: Vec3::ZERO, ..off };
            beside(&self.from[place], &still)
        })
    }

    /// A push may move them from here on.
    pub fn free(&mut self) {
        if !std::mem::replace(&mut self.is_free, true) {
            self.limits = self.body.limits_widened_to(&self.pose);
        }
    }

    pub fn part(&self, place: usize) -> Option<Part> {
        self.pieces[place].map(|piece| piece.part(self.lost[place]))
    }

    /// Each capsule of theirs, as thick as the skin, where the pose has it as this tick ends. `first` is as in [`Self::joints`].
    pub fn skins(&self, first: usize) -> impl Iterator<Item = Skin> + '_ {
        self.skins_at(first, &self.to)
    }

    /// The same where `states` have it.
    pub fn skins_at<'a>(
        &'a self,
        first: usize,
        states: &'a [PartState; PARTS],
    ) -> impl Iterator<Item = Skin> + 'a {
        self.parts().flat_map(move |place| {
            let skin = self.pieces[place].map_or([None; 2], |piece| piece.skin);
            skin.into_iter().enumerate().filter_map(move |(which, limb)| {
                let lost = self.lost[place][which];
                Some(Skin::new([first + place, which], &limb?, &states[place], lost, self.is_free))
            })
        })
    }

    /// Whether the pose keeps a part where it is, so that no wall does anything to it.
    pub fn is_led(&self, place: usize) -> bool {
        !self.is_free || self.led.has(SEGMENTS[place])
    }

    /// Has a capsule of theirs thinner than the skin by `over`, if that's more than it is.
    pub fn lose(&mut self, [place, which]: [usize; 2], over: f32) {
        let lost = &mut self.lost[place][which];
        if over > *lost + THINNER_BY {
            *lost = over;
        }
    }

    /// Where the pose had a part as the tick began, and where it has it as that ends.
    pub fn way(&self, place: usize) -> [&PartState; 2] {
        [&self.from[place], &self.to[place]]
    }

    /// The part that a segment moves with, and where a point of the segment is on it, both in their own spaces.
    pub fn on_part(&self, segment: SegmentId, point: Vec3) -> Option<(usize, Vec3)> {
        let place = rig::place_of(&self.body, Some(segment))?;
        let own = self.pieces[place]?.own;
        // One that has no part of its own lies in another's, a little otherwise in each pose.
        let on = if SEGMENTS[place] == segment {
            own
        } else {
            let model = Body::in_model(&self.pose);
            model[segment.index()].inverse().then(model[SEGMENTS[place].index()]).then(own)
        };
        Some((place, on.inverse().point(point)))
    }

    /// Their joints as this tick has them, by the part that each hangs. `first` is where the figure has their first part. None
    /// is ever between a part and where it's pulled: it goes as far as the pose does as the tick begins and as it ends. But an
    /// elbow or a knee that a pose holds over [`MOST_SLACK`] off its plane is drawn back to that. Whoever no push moves needs
    /// none.
    pub fn joints(&mut self, first: usize) -> [Option<Joint>; PARTS] {
        if !self.is_free {
            return [None; PARTS];
        }
        let limits = self.body.limits_widened_to(&self.pose);
        let before = std::mem::replace(&mut self.limits, limits);
        std::array::from_fn(|place| {
            let id = SEGMENTS[place].index();
            rig::joint(&self.pieces, place, first, &self.pose, &before[id].either(&self.limits[id]))
        })
    }

    fn is_held(&self, place: usize) -> bool {
        self.held[place].is_some()
    }

    /// Their time goes on by a tick, or stands still. A blow that they feel begins with it, if `is_struck`.
    pub fn go_on(&mut self, is_struck: bool, is_frozen: bool) {
        if let Phase::Pushed { since } = &mut self.phase {
            *since = if is_struck { 0 } else { *since };
            self.is_stopped = is_frozen && *since >= RECOIL;
            *since += u32::from(!self.is_stopped);
        }
    }

    /// What a tick does once, before its steps: takes hold of what the pose has and of whose time stands still, carries all
    /// other parts along with the pose, and strikes them.
    pub fn begin(&mut self, states: &mut [PartState; PARTS], blow: Option<Blow>) {
        let pelvis = states[PELVIS].position;
        for (place, held) in self.held.iter_mut().enumerate() {
            let (state, from, to) = (&mut states[place], &self.from[place], &self.to[place]);
            if self.is_stopped || !self.is_free || self.led.has(SEGMENTS[place]) {
                let off = held.get_or_insert_with(|| against(state, from));
                if !self.is_stopped {
                    *off = lessened(off);
                }
                continue;
            }
            if let Some(off) = held.take() {
                (state.velocity, state.spin) = (from.velocity + off.velocity, from.spin + off.spin);
            }
            // Bodies that only follow would trail a clip with nobody pushing.
            state.velocity += to.velocity - from.velocity;
            state.spin += to.spin - from.spin;
            if let Some(blow) = blow.filter(|_| Blow::strikes(SEGMENTS[place])) {
                [state.velocity, state.spin] = blow.on([state.velocity, state.spin], state.position - pelvis);
            }
        }
    }

    /// Where the pose has a part `share` of the way through the tick.
    fn target(&self, place: usize, share: f32) -> PartState {
        let (from, to) = (&self.from[place], &self.to[place]);
        PartState {
            position: from.position + (to.position - from.position) * share,
            rotation: if from.rotation == to.rotation {
                to.rotation
            } else {
                quat_nlerp(from.rotation, to.rotation, share)
            },
            ..*to
        }
    }

    /// What pulls them over one step, at whose end the tick is `share` over.
    pub fn pull(&self, states: &mut [PartState; PARTS], share: f32) {
        let targets: [PartState; PARTS] = std::array::from_fn(|place| self.target(place, share));
        let parts: [Part; PARTS] = std::array::from_fn(|place| self.part(place).unwrap_or(NO_PART));
        // What the pose has two parts turn against each other isn't damped, so it's taken out meanwhile.
        for (state, target) in states.iter_mut().zip(&targets) {
            state.spin -= target.spin;
        }
        let hinges = self.parts().filter_map(|place| Some([self.pieces[place]?.hinge?.above, place]));
        damp_joints(&parts, hinges, states, JOINT_DAMPING, |place| self.is_held(place));
        for (state, target) in states.iter_mut().zip(&targets) {
            state.spin += target.spin;
        }
        let loose = || self.parts().filter(|&place| !self.is_held(place));
        for place in loose() {
            let Some(piece) = &self.pieces[place] else { continue };
            let strength = piece.strength;
            let drive = Pull::damped(strength.frequency_hz, strength.damping_ratio, piece.carried, STEP);
            pull(&parts[place], &mut states[place], &targets[place], &drive, STEP);
        }
        if self.is_held(PELVIS) {
            return;
        }
        // The pulls only turn. The whole person goes home at one speed, by how far the pelvis is off as the step begins.
        let (mut mass, mut ahead) = (0.0, Vec3::ZERO);
        for place in loose() {
            mass += parts[place].mass;
            ahead += (states[place].velocity - targets[place].velocity) * parts[place].mass;
        }
        let ahead = ahead / mass;
        let target = &targets[PELVIS];
        let off = states[PELVIS].position - (target.position - target.velocity * STEP);
        let omega = std::f32::consts::TAU * HOME;
        let k = omega * STEP;
        let more = (ahead - off * (omega * k)) / (1.0 + 2.0 * k + k * k) - ahead;
        for place in loose() {
            states[place].velocity += more;
        }
    }

    /// The parts that go where they're told in a step that ends with the tick `share` over. `first` is as in [`Self::joints`].
    pub fn led(&self, first: usize, share: f32) -> impl Iterator<Item = Led> + '_ {
        self.parts().filter_map(move |place| {
            let off = self.held[place]?;
            let target = self.target(place, share);
            // To the bit where the pose has it.
            let at = if off == PartState::default() { target } else { beside(&target, &off) };
            Some(Led { part: first + place, position: at.position, rotation: at.rotation })
        })
    }

    /// Whether they're as near the pose as they need to be, or had their time. `states` are their parts' as a tick ended, and
    /// `holds` says of a part whether it's a hand that holds somebody.
    pub fn is_home(&self, states: &[PartState; PARTS], holds: impl Fn(usize) -> bool) -> bool {
        let Phase::Pushed { since } = self.phase else { return true };
        let is_near = |place: usize| {
            let near = if holds(place) { HOLDING } else { HOME_AGAIN };
            is_back(std::iter::once((&states[place], self.to[place])), near, TICK)
        };
        let are_near = || self.parts().filter(|&place| !self.is_held(place)).all(is_near);
        !self.is_free || !self.is_stopped && (since >= LONGEST || are_near())
    }

    /// Whether they stand where the pose has them, to the bit.
    fn is_as_told(&self) -> bool {
        self.parts().all(|place| self.held[place] == Some(PartState::default()))
    }

    /// Takes how the parts stand as the tick ends. False if that's no pose.
    pub fn end(&mut self, states: &[PartState; PARTS]) -> bool {
        if self.is_as_told() {
            self.offsets.swap(0, 1);
            self.offsets[1] = Offset::NOTHING;
            return true;
        }
        let mut turns = [Quat::IDENTITY; SegmentId::COUNT];
        let mut drawn = self.pose;
        for &id in SegmentId::ALL {
            let above = id.parent().map(|above| turns[above.index()]);
            let place = SEGMENTS.iter().position(|&part| part == id);
            let part = place.and_then(|place| Some((self.pieces[place]?.own, &states[place])));
            let own = &mut drawn[id.index()];
            // What has no part keeps its turn under its parent.
            turns[id.index()] = match (&part, above) {
                (Some((frame, state)), _) => quat_mul(state.rotation, quat_conjugate(frame.rotation)),
                (None, above) => above.map_or(own.rotation, |above| quat_mul(above, own.rotation)),
            };
            let turn = turns[id.index()];
            own.rotation = quat_normalize(above.map_or(turn, |above| quat_mul(quat_conjugate(above), turn)));
            if let (None, Some((frame, state))) = (above, part) {
                own.translation = state.position - quat_rotate(turn, frame.translation);
            }
        }
        if !drawn.iter().all(|frame| frame.translation.is_finite() && frame.rotation.is_finite()) {
            return false;
        }
        self.offsets.swap(0, 1);
        self.offsets[1] = Offset::between(&self.pose, &drawn);
        true
    }

    /// A tick of whoever has no bodies any more. False once nothing is left of the push.
    pub fn fade(&mut self, is_frozen: bool) -> bool {
        let Phase::Fading { gone } = &mut self.phase else { return true };
        self.offsets.swap(0, 1);
        self.offsets[1] = if is_frozen {
            self.offsets[0].clone()
        } else {
            *gone += 1;
            // It begins as fast as they were coming home, a twelfth of the way a tick, is quickest in the third and ends slowly:
            // so nothing jolts, and what's near is soon home.
            let ahead = 1.0 - *gone as f32 / FADE as f32;
            let square = ahead * ahead;
            let share = 1.0 - square * square * (4.0 - 3.0 * ahead);
            let to = if ahead > 0.0 { self.left.blend(&Offset::NOTHING, share) } else { Offset::NOTHING };
            self.offsets[0].toward(&to, 1.0, &self.body, &self.pose)
        };
        self.offsets != [Offset::NOTHING, Offset::NOTHING]
    }
}

#[cfg(test)]
mod tests {
    use sapphire_physics::dynamics::PartShape;

    use super::*;

    /// By as much as the pose has ever had somebody in them, whatever it has now, and by nothing that the solver would leave be.
    #[test]
    fn a_part_gets_thinner_and_never_thicker() {
        let body = crate::tests::somebody();
        let pose = [sapphire_body::Frame::IDENTITY; SegmentId::COUNT];
        let mut person = Person::new(
            &Member {
                key: MemberKey::new(0, 1).expect("a slot"),
                body: &body,
                was: &pose,
                is: &pose,
                led: Segments::NONE,
                is_frozen: false,
                blow: None,
            },
            1.0,
        );
        let radius = |person: &Person| match person.part(PELVIS).expect("a pelvis").shape {
            PartShape::Limbs([a, _], _) => a.radius,
            PartShape::Middle(_) => panic!("a limb"),
        };
        let whole = radius(&person);
        for (over, lost) in [(0.0004, 0.0), (0.004, 0.004), (0.0043, 0.004), (0.002, 0.004), (0.006, 0.006)] {
            person.lose([PELVIS, 0], over);
            assert!((whole - radius(&person) - lost).abs() < 1e-6, "{over}: {} m", whole - radius(&person));
        }
        // With new bodies it's all there again.
        person.wake();
        assert_eq!(radius(&person), whole);
        // A part that only turned has its ends to bring home.
        let to = person.to[PELVIS];
        let turn =
            Quat::from_xyzw(0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
        let turned = PartState { rotation: quat_mul(turn, to.rotation), ..to };
        let way = person.way_home(PELVIS, &turned, to.position + Vec3::X * 0.1);
        assert!((way - Vec3::new(-0.1, -0.1, 0.0)).length() < 1e-5, "{way}");
        // Nobody is on their way there while a blow still takes them.
        for _ in 0..RECOIL {
            person.go_on(false, false);
            assert!(person.has_bodies() && !person.is_going_home());
        }
        (0..2).for_each(|_| person.go_on(false, false));
        assert!(person.is_going_home());
    }
}
