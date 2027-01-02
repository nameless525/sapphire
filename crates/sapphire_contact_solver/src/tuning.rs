//! Every number that was chosen, with its unit and why it is that.
//!
//! They were measured on shipped bodies and clips. One that changes moves answers: hold the comparison with the shipped
//! bodies (`contact_poses` in the pipeline's tests) and the prices ([`crate`]'s `operations` test) to it.

use sapphire_contact::ContactKind;

/// What a radian of a joint's turning counts for, in metres, against moving the pelvis. It sets how a body shares a
/// reach between its joints and its hips.
pub(crate) const LEVER: f32 = 0.3;

/// How much more easily an arm turns than its pose weights say while its hand holds somebody within reach, and how much
/// less easily the belly and chest that carry it.
///
/// Of 900 drawn holds, how many are held, and how far the chest of whoever holds is tilted from its clip: in the middle for
/// places within 0.9 of an arm's length, in the middle and in the worst tenth for all. The last is the chest of whoever is
/// held, in the worst tenth:
///
/// | Arm, trunk | Held | Near | All | Who is held |
/// |---|---|---|---|---|
/// | 1, 1 | 853 | 22.5° | 20.3°, 47.0° | 32.6° |
/// | 4, 1 | 858 | 15.1° | 15.5°, 42.5° | |
/// | 1, 1/6 | 858 | 11.1° | 9.6°, 20.0° | 42.7° |
/// | 3, 0.4 | 855 | 10.6° | | |
/// | **4, 0.4** | 855 | 9.0° | 9.9°, 28.7° | 37.4° |
///
/// The second was tried with an arm that gives as much out of its reach. With a little more or less of either a pose that's
/// held may shiver.
pub(crate) const ARM_GIVES: f32 = 4.0;
pub(crate) const TRUNK_GIVES: f32 = 0.4;
/// Up to where the place is in the arm's reach, and from where it's wholly out of it: from the shoulder, as the clips have
/// both, in lengths of the arm to the palm. In between the arm gives less and less.
pub(crate) const IN_REACH: [f32; 2] = [1.0, 1.4];

/// How firmly a contact holds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hold {
    /// How much it gives way, as a share of what its own bodies give under the same pull. Of two that can't both be
    /// met, the softer takes nearly all of the error: a planted foot stays put and a hand's touch comes off.
    pub softness: f32,
    /// The most it pulls at full weight, in the unit that moves a pelvis of pose weight 1 by a metre. Past that it
    /// stays open. A support pulls ten times as hard as the rest: two who hold hands 3 m apart keep their feet.
    pub pull: f32,
}

/// How firmly each kind does. A keep-out isn't held at a place, and has no rows of its own.
pub(crate) fn hold(kind: ContactKind) -> Hold {
    match kind {
        ContactKind::Support => Hold { softness: 1e-5, pull: 30.0 },
        ContactKind::Grip => Hold { softness: 1e-4, pull: 3.0 },
        ContactKind::Touch | ContactKind::KeepOut => Hold { softness: 1e-3, pull: 3.0 },
    }
}

/// [`Hold::softness`] of a contact's facing, whatever its kind: a hand that can't both be there and lie flat is there.
pub(crate) const FACING_SOFTNESS: f32 = 1e-3;
/// [`Hold::pull`] of a contact's facing, a quarter of a grip's. With no end to it, a facing that no wrist can give drags
/// the hand off its place, and a hand that floats off a shoulder shows where a palm a few degrees askew doesn't. Of 2,038
/// hands asked to lie flat as well:
///
/// | The most it pulls | Over 5° askew | Over 5 mm off the place |
/// |---|---|---|
/// | 0.7 | 776 | 14 |
/// | 1 | 659 | 137 |
pub(crate) const FACING_PULL: f32 = 0.7;
/// A contact that may slide less than this is pinned, in metres.
pub(crate) const LEAST_SLIDE: f32 = 1e-3;
/// How near a place's normal is to its capsule's way out, as the cosine, for the capsule to be its surface: 45°. The
/// skin of a back or a palm is flatter than its capsule, by up to that.
pub(crate) const ROUND_ENOUGH: f32 = 0.707;
/// So near its end a capsule's side counts as round along it too, more and more up to the end's ball, in metres. If that
/// came all at once, a palm that lies flat right there would go to and fro over the seam for ever. Of 1,500 flat palms
/// that may slide, this many don't settle in 200 steps:
///
/// | At once | 1 cm | 2 cm | 4 cm | 8 cm |
/// |---|---|---|---|---|
/// | 24 | 11 | 7 | 5 | 13 |
pub(crate) const SEAM: f32 = 0.02;
/// Along a round surface that is less stiff than this, a step needs no holding back: the force over the way, in the unit
/// in which a pelvis of pose weight 1 has 1.
pub(crate) const LEAST_STIFFNESS: f32 = 1e-3;
/// Within how much of -1 the cosine of a turn makes it a half turn, about an axis that's given: 0.08°. Nearer than
/// that, `f32` can't say from the sine how long the turn is.
pub(crate) const HALF_TURN: f32 = 1e-6;

/// [`Hold::softness`] of a joint's limit and of the root's, firmer than any contact.
pub(crate) const LIMIT_SOFTNESS: f32 = 1e-6;

/// The arm that a contact's facing turns on, in metres. It makes an angle a length, so that rows of both kinds are met
/// alike: [`SETTLED_GAP`] on it is 0.03°.
pub(crate) const FACING_ARM: f32 = 0.1;

/// The farthest a solve moves a pelvis from its clip, in metres.
pub(crate) const ROOT_REACH: f32 = 0.25;
/// The most it turns one from its clip, in radians: 20°.
pub(crate) const ROOT_LEAN: f32 = 20.0 * DEGREE;
/// How far past those two a step may leave it, as a factor. Their rows have to see that they are pressed.
pub(crate) const ROOT_REACH_HELD: f32 = 1.004;
pub(crate) const ROOT_LEAN_HELD: f32 = 1.02;
/// The share of the two at which a root counts as stopped: 1.3 mm short of the one, or 0.1° of the other.
pub(crate) const ROOT_STOPPED: f32 = 0.995;
/// The share of [`ROOT_REACH`] and [`ROOT_LEAN`] from which they have a row.
pub(crate) const ROOT_NEAR: f32 = 0.5;

/// How much a pair of capsules gives way, against what its push meets: as a limit does.
pub(crate) const KEEP_SOFTNESS: f32 = 1e-6;
/// A pair has a row from this near on, in metres, while steps are long.
pub(crate) const CLOSE: f32 = 0.03;
/// The same once nothing moves. Between the two it's twice as far as the last step took anything, and this.
pub(crate) const CLOSE_STILL: f32 = 0.002;
/// How much farther off than that the list of pairs begins with, in metres.
pub(crate) const LISTED_BY: f32 = 0.1;
/// How much less far the list goes each time it has no room, as a factor.
pub(crate) const LISTED_LESS: f32 = 0.7;
/// How often a step is taken back for what it would take through each other. In 528 close groups of shipped bodies 3 were
/// used up in a quarter, nearly always in the first step, and some limbs went through. With 6 none did, and 7 of 144 groups
/// of eight in a file still used them up. With 8 none do.
pub(crate) const MOST_CROSSINGS: u8 = 8;
/// A capsule this near the place that a contact touches doesn't keep out what touches it, in metres.
pub(crate) const BESIDE: f32 = 0.02;
/// A contact of at least this weight joins its two capsules wholly.
pub(crate) const JOINED: f32 = 0.999;
/// How far from a pair's nearest place an end of the stretch they lie side by side for is a place of its own, in metres.
pub(crate) const ENDS_APART: f32 = 0.01;

/// How near its bound a joint is when it gets a row, in radians.
pub(crate) const LIMIT_NEAR: f32 = 0.15;
/// How much faster than its joint a limit's reading can change, at most. See `sapphire_body::LimitReading`: it's more
/// only near a half turn, and there the next reading says so.
pub(crate) const READING_RATE: f32 = 2.0;

/// The share of the curvature's bound that stiffens a joint. The whole bound makes every step safe and slow, and this
/// much was measured to do: the rest of the matrix stiffens a step too.
pub(crate) const CURVATURE: f32 = 0.15;

/// How near its place a contact in full force is one that holds, in metres: a pace doesn't open it. Farther off it's still
/// on its way.
pub(crate) const HOLDS: f32 = 0.05;
/// How far a step that a pace cuts short may leave it open before the step is taken in another order, in metres. That order
/// costs up to two more matrices. In hugs, which are drawn as far as they can go, people come deeper with half as much, and
/// with twice as much go a fiftieth past their pace.
pub(crate) const MAY_OPEN: f32 = 0.01;

/// The most one step moves a pelvis, in metres, and turns a joint, in radians. Its slopes hold for a small step only.
pub(crate) const STEP_MOVE: f32 = 0.25;
pub(crate) const STEP_TURN: f32 = 0.5;
/// The least and the most a step is scaled by how the last two agreed.
pub(crate) const RELAXATION: [f32; 2] = [0.2, 1.5];
/// How far the final step of a solve may go past a limit or into somebody by going farther than it was solved for, in
/// metres and in radians.
pub(crate) const MAY_PASS: f32 = 0.001;
/// A step longer than this isn't one, in metres or radians: the numbers have run away.
pub(crate) const STEP_ABSURD: f32 = 1e3;

/// A row that only pushes is let go when it pulls by more than this share of the largest force. Less is rounding.
pub(crate) const LET_GO: f32 = 1e-3;
/// It's taken up when it's broken by more than this, in metres or radians: what [`SETTLED_GAP`] lets pass.
pub(crate) const TAKE_UP: f32 = 5e-5;
/// From a cold start it's taken up at once when it has less room than this, in metres or radians.
pub(crate) const TOUCHING: f32 = 1e-6;
/// How many pairs that push a member's start remembers. The softest that there's no room for begin anew. In the held poses
/// of six shipped bodies, up to eight people with clips playing, no member had more than 19.
pub(crate) const MOST_PUSHES: usize = 24;
/// How many obstacles that push it remembers.
pub(crate) const MOST_OBSTACLES: usize = 4;
/// How often a whole solve may solve its rows again with others in force: this often, and so much more an iteration and a
/// member. The same groups took at most 137 of 160 in four iterations and 158 of 192 in eight, both for eight people.
pub(crate) const SPARE_ROUNDS: usize = 64;
pub(crate) const ROUNDS_A_STEP: usize = 8;
pub(crate) const ROUNDS_A_MEMBER: usize = 8;
/// How often all wrong rows change at once without getting fewer, before they go one by one.
pub(crate) const ROUNDS_WITHOUT_GAIN: u8 = 1;
/// Up to this round it's the one that's most wrong, and from then on the last. 39 rounds were enough for 6,000 solves of
/// groups that people could stand in. Some that stand deep in each other go round in a circle by the first rule, and the
/// second gets out of it.
pub(crate) const WORST_FIRST: usize = 60;

/// A solve is settled when each row is met within this, in metres and in radians (0.05°) …
pub(crate) const SETTLED_GAP: f32 = 5e-5;
pub(crate) const SETTLED_TURN: f32 = 0.05 * DEGREE;
/// … and its last step was shorter than this, in metres …
pub(crate) const SETTLED_STEP: f32 = 2e-4;
/// … and the way that's left is shorter than this, if each step shrinks as the last did. Rows alone can be met far from
/// the pose that costs least, and steps that hardly shrink go far however short they are.
pub(crate) const SETTLED_WAY: f32 = 1e-3;
/// What a turn counts for in both lengths, in metres for a radian.
pub(crate) const SETTLED_ARM: f32 = 0.5;

/// A row that brings its two ends together by less than this share of what it moves them can't be met by moving them: a
/// head and a collarbone, say, that would have to go straight through the joints between them.
pub(crate) const LEAST_GIVE: f32 = 1e-4;

/// An elbow or a knee is straight within this, in radians: 5°. Asked back along itself, nothing bends it.
pub(crate) const STRAIGHT: f32 = 5.0 * DEGREE;
/// How far the wrong way it may be bent and still count, as the sine: past that its limit bends it.
pub(crate) const STRAIGHT_BACK: f32 = 0.2;
/// How much nearer than it is a hand or foot must be asked for that to matter, in metres.
pub(crate) const STRAIGHT_ASKED: f32 = 0.01;
/// The most a straight limb is bent to begin with, in radians: 20°.
pub(crate) const STRAIGHT_BEND: f32 = 20.0 * DEGREE;

/// How far the squared length of a rotation or a direction may be from 1. What a caller has turned by a few rotations
/// is off by far less, and a direction that nobody filled in by all of it.
pub(crate) const OFF_UNIT: f32 = 0.01;
/// How far from square a place's normal and tangent may be, as the cosine, where a facing goes by both.
pub(crate) const OFF_SQUARE: f32 = 0.05;
/// The farthest that anything may be from the group's origin along an axis, in metres. Out to there `f32` has a
/// sixtieth of a millimetre left, and cases settle as they do at the origin. At 1 km 14 of 24 do, at 10 one.
pub(crate) const FARTHEST: f32 = 256.0;

/// From how far a solve takes a free arm that lies against an obstacle on, it's a jump, as a share of its pace: 15 mm a tick.
/// Half as far would make for fewer jumps, and slow arms down that go round at their own pace and that nobody would call a
/// jump (`swing`). Of 100 quiet handshakes beside a wall it moves one, and with the limit at [`ARM_ROUND`] at once it was 6, by
/// up to 8.7 mm. An arm whose clip goes faster may go as fast as that.
pub(crate) const ARM_JUMPS: f32 = 0.3;
/// Where the pull on an arm that jumps begins, as a share of its pace, and how firm it is, as a share of what its joints' own
/// weights are. They settle from a third past it on, at 10 to 15 mm a tick.
///
/// Three pairs of shipped bodies in a handshake, 0.25 to 0.40 m from a wall, at 30, 60 and 144 frames a second. A jump is a
/// run of ticks in which a free hand goes over 15 mm beyond its clip, and these had the pull begin at once:
///
/// | Begins at, firmness | Jumps, arms swinging by up to 9° | By 17° and 26° |
/// |---|---|---|
/// | none | 40 | 111 |
/// | 0.3, 30 | 25 | 104 |
/// | 0.2, 30 | 2 | 53 |
/// | 0.2, 60 | 2 | 38 |
/// | 0.15, 30 | 2 | 33 |
/// | **0.15, 60** | 0 | 23 |
/// | 0.15, 120 | 0 | 16 |
/// | 0.1, 60 | 0 | 20 |
///
/// The last two have hands come farther out of each other. From [`ARM_JUMPS`] on it's 1 and 27, and 1 and 67 since an arm
/// may go as fast as its clip, most of them short ones.
pub(crate) const ARM_ROUND: f32 = 0.15;
pub(crate) const ARM_FIRM: f32 = 60.0;

const DEGREE: f32 = std::f32::consts::PI / 180.0;
