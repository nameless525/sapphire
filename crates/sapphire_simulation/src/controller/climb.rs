//! A tick on a climbable face (M6 A16a): what the controller does while [`ControllerState::climb`] holds one.
//!
//! # Where it holds
//!
//! The capsule hangs off the face by [`hold_gap`] past its radius (two of the profile's skins), along the
//! face's normal, which is the normal of the face's own triangle (or box side) where the hands' ray last met it,
//! from the colliders. The hands are the capsule's top ([`hands`]): a face is held where they are, so a climb's
//! top is where they come over the face's lip, and a tagged face ends where they find no more of it.
//!
//! # What the stick does
//!
//! The stick is read against the face, with the camera's handedness ([`read`]): its part toward the face (up
//! on the stick, with the camera behind the climber) climbs up the face, its part away climbs down, and its
//! sides go along the face to the left and right as the camera sees them, all in the face's plane at the
//! profile's `climb_speed`, colliding as any move does. Across a corner turn the stick's meaning latches
//! ([`ClimbHold::frame`], [`ClimbHold::latched`]) until it's released or swings more than 45°: a stick held
//! sideways carries round an outside corner and on along an inside one, and never turns into a climb down or
//! a push back into the face it left. Each tick that moves:
//!
//! 1. **The move:** one sweep. If it meets walkable ground on the way down, the climber lets go onto it.
//! 2. **An inside corner it's in:** if it ran sideways into something across its way, a ray along the way it
//!    went looks for a climbable face there, within 45° of facing it
//!    ([`super::super::traversal::APPROACH_COS`]), and the climber turns onto it where it is, over the ticks
//!    after (see the corner below).
//! 3. **The hold:** a ray from the hands into the face, `radius + climb_reach` long, must find a climbable face
//!    within 45° of the one held. The climber takes its normal (so it follows a face that bends gently) and is
//!    swept to the gap off it when it's further than rounding from there. Going sideways, a ray from the hands
//!    along the way looks [`CORNER_ROUND`] past where the capsule would meet a face across it: one there, held
//!    where the turn will end, is an inside corner ahead, which the climber is carried along an arc into.
//! 4. **An outside corner:** with no face for the hands after going sideways, a ray from just inside where the
//!    face was, back along the way it went, looks for the face around the corner, and a ray from the hands where
//!    the turn will end must hold it; the climber is carried round it over the ticks after.
//! 5. **A diagonal past a side end:** with nothing held after a move both up and sideways, the upward part is
//!    tried alone, so brushing a tagged face's side end on the way up still climbs.
//! 6. **Otherwise it stays where it was:** past the tagged face's end or before a part set back too far for the
//!    capsule to follow its hands, or, when the upward part alone found no face, at its top: the hands have
//!    reached the lip ([`Lip::Reached`]), and from there the stick takes it no higher. A top-out is a move, which
//!    [`crate::traversal`] starts from there; a refused one ([`Lip::Refused`]) is tried again once the climber
//!    has moved along the top.
//! 7. **On up from a refused lip:** a stick nearer straight up than a diagonal ([`MOSTLY_UP`]) tries its upward
//!    part again, as from below, so beside a taller part of the wall it climbs on. One that slants further goes
//!    along the top first, since that may lead to where a top-out finds room, and tries its upward part only where
//!    it takes the climber nowhere.
//!
//! # A corner takes ticks (M6 A16c)
//!
//! The tick that finds the new face moves the climber only as far as its sweep along the old one went, and
//! starts a [`ClimbTurn`] on the hold; the ticks after carry it out, and the stick moves nothing until it ends:
//!
//! - **The path.** Round an outside corner the capsule's centre goes round the corner's edge (where the two
//!   faces' planes meet) at the hold's distance off the face it faces, from as far past the edge as the sweep
//!   took it to [`CORNER_ONTO`] onto the new face, the face it faces turning from the old to the new at an even
//!   rate: a quarter circle of about 0.55 m for the heroine at a square corner. Into an inside corner ahead it
//!   cuts the corner along an arc tangent to both faces' planes at the hold's distance off them (a fillet), so it
//!   stays that far off both at any angle the 45° filter lets through; at a square corner the arc's radius is how
//!   far the capsule was from meeting the new face, at most [`CORNER_ROUND`], a path of 0.35 m to 0.39 m for the
//!   heroine. In one it's already in, it turns where it is, carried to the hold's distance off the new face
//!   measured square to it. Its normal, and its yaw with it, turn at an even rate from the old face's to the new
//!   one's.
//! - **How long:** the path's length at `climb_speed`, so a graph reads the climb's own speed round it, and at
//!   most [`CORNER_TURN_PER_TICK`] of turn a tick, whole ticks: 22 or 23 ticks round a square outside corner and
//!   15 or 16 into a square inside one for the heroine (an open inside one, a turn of 46° to 60°, 8 to 15). It
//!   runs on the owner's time, so a corner at half speed takes twice the ticks and lands where it would.
//! - **Each tick sweeps** from where the last left the capsule to the path's next point, so it never passes into
//!   anything. A sweep stopped short (another climber in the way, scenery between the two rays) lets go: the
//!   climber falls from where it stopped, as one whose hands find nothing does. The last tick's hold ray must
//!   find the new face, which it settles to as any tick does, and lets go if it finds none.
//! - **Inputs:** a press lets go mid-corner, as does stamina's end or a move taking the stick, and a top-out
//!   waits for the turn's end. The stick's latch holds through it, and lets go of the old face's meaning if the
//!   stick is released or swings more than 45°, as on a face. A party's swap is refused, as on any face.
//!
//! # What a tick casts
//!
//! A tick hanging still casts the hold's ray, 1 (and a sweep to the gap on a grab's first tick); a tick moving
//! up or down a flat face 2, the sweep and the hold, and 3 when it settles back to the gap; a tick moving along
//! it 1 more, the ray ahead for an inside corner. The tick finding an inside corner ahead casts 4, the sweep, the
//! hold, the ray ahead and the hold where the turn ends; one already in it (a sweep met it) 2, the sweep and the
//! corner's ray; the tick finding an outside corner 6, the sweep, the hold that misses, the corner's ray, the hold
//! where the turn ends and the two sweeps round that find room there. Each tick of a turn casts 1, its sweep, and
//! its last 2 or 3, the sweep, the hold and a settle. A diagonal past a side end, or a push up at a refused lip,
//! casts up to 4 more for its upward part. A tick that tries all of them, a corner ray that misses, an outside
//! corner whose room is taken and the upward part, is at most 11. On a square corner the heroine casts 6 + 24 = 30
//! over an outside one's 23 ticks and the tick before, and 4 + 16 = 20 over an inside one's 15. Only static scenery
//! in [`Group::Climbable`] is held: a face in [`Group::World`] alone is never climbed, and the move's sweep meets
//! whatever the capsule meets.
//!
//! # Letting go
//!
//! [`step`] returns `false` when the climber lets go this tick: its feet came down on ground, its stamina ran
//! out, or a corner's carry was stopped short or found no face at its end. [`ControllerState::stamina_spent`]
//! counts the owner's time on a face; it comes back whole only when the feet next stand on the ground (there is
//! no rate of recovery yet), and with the profile's stamina off it never counts. It's the fighter's own: a
//! party's swap neither hands it on nor takes it away. A press of jump, and a move taking the stick, let go as
//! well, which the caller does.

use sapphire_math::{Vec2, Vec3, det};
use sapphire_physics::{
    BodyId, Group, GroupMask, HitTarget, PhysicsWorld, Pose, QueryFilter, RayHit, WorldError,
};
use sapphire_time::{SimDuration, TICK_SECONDS};

use super::profile::ResolvedProfile;
use super::{ClimbHold, ClimbTurn, ControllerState, GroundMode, Lip, TraversalMode, horizontal};
use crate::movement::ActorTransform;
use crate::traversal::APPROACH_COS;

/// How far inside a face's plane the outside corner's ray looks back from, in metres.
const CORNER_IN: f32 = 0.1;
/// A face whose normal points further down than this is a ceiling, never climbed: about 30° past vertical.
const OVERHANG: f32 = -0.5;
/// Motion under this is rounding, in metres, as the ground's.
const MIN_MOTION: f32 = 1e-6;
/// A gap off the face this close to [`hold_gap`] is held as it is, in metres.
const SETTLE: f32 = 1e-4;
/// A stick shorter than this is released: it moves nothing and lets go of a latched meaning.
const RELEASED: f32 = 1e-3;
/// The most a corner's turn turns a climber a tick, in radians: 6°, a quarter turn in 15 ticks (360° a second).
const CORNER_TURN_PER_TICK: f32 = std::f32::consts::PI / 30.0;
/// How far onto the new face past an outside corner's edge its carry ends at the least, in metres: far enough
/// that the hands' ray meets the face clear of its edge.
const CORNER_ONTO: f32 = 0.05;
/// A carry's sweep that ends further than this short of where it was going met something, in metres.
const STOPPED: f32 = 1e-3;
/// The most ticks a corner takes, whatever its path: a guard against a profile's speed near nothing.
const MOST_CORNER_TICKS: f32 = 600.0;
/// How far before an inside corner a climber going sideways looks for it, in metres, past where the capsule
/// would meet it: the arc's radius at a square corner, at most, so a square one is a quarter circle of at most
/// about 0.39 m. An open corner's fillet may be wider (0.35 m at a 60° turn).
const CORNER_ROUND: f32 = 0.25;
/// At a refused lip a stick means on up, not along, when its part up the face is over this many times its part
/// along it: within 22.5° of straight up, halfway to a diagonal. No stick held by hand, and none held up with the
/// camera a little to one side, is exactly straight.
const MOSTLY_UP: f32 = 2.414;
/// The chords a turn's arc is measured by: within 0.1% of a square corner's.
const CORNER_CHORDS: u32 = 16;

/// How far past its radius the capsule hangs off a held face, in metres: two of the profile's skins, so a sweep
/// along the face, which stops a skin short, never touches it.
fn hold_gap(profile: &ResolvedProfile) -> f32 {
    2.0 * profile.authored().skin
}

/// Test the nearest solid face. A climbable tag on a wall behind it cannot supply a hold.
fn climb_filter() -> QueryFilter {
    QueryFilter::new(Group::World | Group::CharacterBlocker).excluding_groups(GroupMask::ALL)
}

/// Where a capsule centred at `center` holds a face: its top. A grab's and a hold's rays start here.
#[must_use]
pub fn hands(profile: &ResolvedProfile, center: Vec3) -> Vec3 {
    center + Vec3::Y * (profile.half_height() + profile.authored().radius)
}

/// How far a grab's and a hold's rays reach from the hands: the capsule's radius and the profile's `climb_reach`.
#[must_use]
pub fn hand_reach(profile: &ResolvedProfile) -> f32 {
    profile.authored().radius + profile.authored().climb_reach
}

/// A climbable face along a ray from `from`, if it meets one a climber can hold: scenery tagged
/// [`Group::Climbable`] alone, static, steep enough not to stand on, and not a ceiling. Whether it's within a
/// grab's approach (`APPROACH_COS` of the facing) or a hold's turn of the held normal is the caller's to ask. The
/// world's stats count its cast, so presentation casts it inside [`PhysicsWorld::uncounted_for_presentation`].
#[must_use]
pub fn face(
    world: &PhysicsWorld,
    profile: &ResolvedProfile,
    from: Vec3,
    direction: Vec3,
    reach: f32,
) -> Option<RayHit> {
    world.cast_ray(from, direction, reach, &climb_filter()).filter(|hit| {
        let HitTarget::Static(id) = hit.target else { return false };
        world.collider_memberships(id).is_some_and(|groups| groups.intersects(Group::Climbable.mask()))
            && hit.distance > 0.0
            && !profile.walkable(hit.normal)
            && hit.normal.y >= OVERHANG
            && horizontal(hit.normal).is_some()
    })
}

/// Holds `normal`'s face: what a press in front of one does to the state (M6 A16a). The character hangs where it
/// is, nothing it was doing in the air or toward a jump carried, until its first tick on the face.
pub(crate) fn grab(state: &mut ControllerState, normal: Vec3) {
    state.traversal = TraversalMode::Climbing;
    state.climb = Some(ClimbHold::on(normal));
    state.mode = GroundMode::Airborne;
    state.velocity = Vec3::ZERO;
    state.coyote = SimDuration::ZERO;
    state.jump_waiting = false;
    if let Some(remaining) = &mut state.jump_preparation {
        *remaining = SimDuration::ZERO;
    }
    state.jump_preparation_moving = false;
}

/// Lets go of a face, in the air from here, with no speed of its own: it falls. What its stamina spent stays.
pub(crate) fn let_go(state: &mut ControllerState) {
    state.traversal = TraversalMode::None;
    state.climb = None;
    state.mode = GroundMode::Airborne;
    state.velocity = Vec3::ZERO;
    state.coyote = SimDuration::ZERO;
}

/// The unit direction into a face, level, from its normal; -Z for a normal with no level part, which
/// [`face`] never returns.
#[must_use]
pub fn into_face(normal: Vec3) -> Vec3 {
    horizontal(-normal).unwrap_or(Vec3::NEG_Z)
}

/// The face's plane's axes: up it, and along it to the climber's right as it faces it.
fn axes(normal: Vec3) -> (Vec3, Vec3) {
    let side = Vec3::Y.cross(normal).try_normalize().unwrap_or(Vec3::X);
    (normal.cross(side), side)
}

/// How the stick reads on a hold's face.
#[derive(Clone, Copy, Debug)]
struct Reading {
    /// The way it climbs, in the held face's plane and at most a unit long.
    way: Vec3,
    /// The face it was read against, and the latch it was read with: see [`ClimbHold::frame`].
    frame: Vec3,
    latched: Vec2,
    /// The stick's own direction, a unit long, or zero when it's released.
    direction: Vec2,
}

/// Reads the stick, which is in the world's plane as for walking, against `hold`'s face: its part into the
/// frame's face is up and its part along it to the right is right, applied to the held face's own axes. The
/// frame is the held face, or the face a corner turn latched while the stick still points within 45° of how it
/// pointed then.
fn read(stick: Vec2, hold: &ClimbHold) -> Reading {
    let stick = if stick.is_finite() { stick.clamp_length_max(1.0) } else { Vec2::ZERO };
    let length = stick.length();
    if length < RELEASED {
        let (frame, latched, direction) = (hold.normal, Vec2::ZERO, Vec2::ZERO);
        return Reading { way: Vec3::ZERO, frame, latched, direction };
    }
    let direction = stick / length;
    let kept = hold.latched != Vec2::ZERO && direction.dot(hold.latched) >= APPROACH_COS;
    let (frame, latched) = if kept { (hold.frame, hold.latched) } else { (hold.normal, Vec2::ZERO) };
    let flat = Vec3::new(stick.x, 0.0, stick.y);
    let (_, frame_side) = axes(frame);
    let (right, rise) = (flat.dot(frame_side), flat.dot(into_face(frame)));
    let (up, side) = axes(hold.normal);
    Reading { way: (up * rise + side * right).clamp_length_max(1.0), frame, latched, direction }
}

/// Whether the stick asks a climber holding `hold` to go higher.
pub(crate) fn wants_up(stick: Vec2, hold: &ClimbHold) -> bool {
    read(stick, hold).way.y > 0.0
}

/// Where a move on the face took the climber.
enum Went {
    /// Its feet came down on walkable ground.
    Ground,
    /// It holds a face at `at`, `normal`'s.
    Held { at: Vec3, normal: Vec3 },
    /// It found a corner's face and starts to turn onto it, from where its sweep left it.
    Turning(ClimbTurn),
    /// Something stopped the capsule short of the hold, and it had none where it was: a grab across something.
    Blocked,
    /// It found nothing to hold, or nothing the capsule can follow its hands onto.
    Missed,
}

/// Where a tick of a corner's carry took the climber.
enum Carried {
    /// On along the turn, at `at` facing `normal`'s way.
    On { at: Vec3, normal: Vec3 },
    /// At the turn's end, holding `normal`'s face at `at`.
    Done { at: Vec3, normal: Vec3 },
    /// Stopped short, or no face to hold at the end: it lets go.
    Lost,
}

struct Climb<'a> {
    legacy: bool,
    world: &'a mut PhysicsWorld,
    body: BodyId,
    profile: &'a ResolvedProfile,
    casts: &'a mut u32,
}

impl Climb<'_> {
    fn sweep(&mut self, motion: Vec3) -> Result<(Vec3, Option<(HitTarget, Vec3)>), WorldError> {
        *self.casts += 1;
        let outcome = super::step::sweep(self.world, self.body, motion, self.profile, self.legacy)?;
        Ok((outcome.position, outcome.hits().first().map(|hit| (hit.target, hit.normal))))
    }

    fn face(&mut self, from: Vec3, direction: Vec3) -> Option<RayHit> {
        *self.casts += 1;
        let reach = hand_reach(self.profile);
        face(self.world, self.profile, from, direction, reach)
    }

    /// The face the hands hold from `center` into `normal`'s face, within 45° of it.
    fn hold(&mut self, center: Vec3, normal: Vec3) -> Option<RayHit> {
        let held = self.face(hands(self.profile, center), into_face(normal))?;
        (held.normal.dot(normal) >= APPROACH_COS).then_some(held)
    }

    /// Sweeps the capsule to the gap off a face met `distance` along its level inward direction.
    fn settle(&mut self, center: Vec3, normal: Vec3, distance: f32) -> Result<Option<Vec3>, WorldError> {
        let gap = distance - want(self.profile);
        if gap.abs() <= SETTLE {
            return Ok(Some(center));
        }
        let motion = into_face(normal) * gap;
        let (at, _) = self.sweep(motion)?;
        Ok((at.distance(center + motion) <= STOPPED).then_some(at))
    }

    /// Round an outside corner from `center` on `normal`'s face, going `way` along it: the face round it, seen
    /// from just inside where the old one was, back along the way, the hands' hold on it where the turn will
    /// end, and room for the capsule there, by two sweeps round (along, then in) that leave it where it was. The
    /// turn, if there's a face to turn onto and room on it.
    fn round(&mut self, center: Vec3, normal: Vec3, way: Vec3) -> Result<Option<ClimbTurn>, WorldError> {
        let Some(turn) = self.round_to(center, normal, way) else { return Ok(None) };
        let pose = self.world.body_pose(self.body).ok_or(WorldError::UnknownBody(self.body))?;
        let (along, _) = self.sweep(way * (turn.end - center).dot(way))?;
        let (there, _) = self.sweep(turn.end - along)?;
        self.world.set_body_pose(self.body, Pose::new(center, pose.rotation))?;
        Ok(((there - turn.end).length() <= STOPPED).then_some(turn))
    }

    /// [`Self::round`]'s face and its hold, with no room asked for.
    fn round_to(&mut self, center: Vec3, normal: Vec3, way: Vec3) -> Option<ClimbTurn> {
        let want = want(self.profile);
        let inside = hands(self.profile, center) + into_face(normal) * (want + CORNER_IN);
        let round = self.face(inside, -way).filter(|round| round.normal.dot(way) >= APPROACH_COS)?;
        let (from, onto) = (-into_face(normal), horizontal(round.normal)?);
        // The edge: where the old face's plane, `want` behind the centre, meets the new one's, in the level.
        let along = Vec3::Y.cross(from);
        let (on_old, on_new) = (center - from * want, round.point);
        let across = cross_y(along, Vec3::Y.cross(onto));
        if across.abs() < 1e-3 {
            return None;
        }
        let reach = cross_y(on_new - on_old, Vec3::Y.cross(onto)) / across;
        let edge = Vec3::new(on_old.x + along.x * reach, center.y, on_old.z + along.z * reach);
        // As far onto the new face as it was past the edge, and at least `CORNER_ONTO`.
        let past = (center - edge).dot(way).max(0.0);
        let end = edge + onto * want + det::rotate_y(way, turn_angle(from, onto)) * past.max(CORNER_ONTO);
        let held = self.hold(end, round.normal)?;
        let end = end + into_face(held.normal) * (held.distance - want);
        Some(ClimbTurn::new(self.profile, normal, held.normal, center, end, Some(edge)))
    }

    /// An inside corner ahead of `center` on `normal`'s face, going `way` along it: a climbable face across the
    /// way within [`CORNER_ROUND`] of where the capsule would meet it, by a ray from the hands, and the hands' hold
    /// on it where a turn cutting the corner would end. The turn, if there's one to turn onto: an arc tangent to
    /// both faces' planes at the hold's distance off them, from `center` round to the new face's, so it stays that
    /// far off both faces whatever the corner's angle (at a square corner, a quarter circle as far from the corner
    /// as the capsule is from meeting the new face).
    fn ahead(&mut self, center: Vec3, normal: Vec3, way: Vec3) -> Option<ClimbTurn> {
        let want = want(self.profile);
        *self.casts += 1;
        let corner = face(self.world, self.profile, hands(self.profile, center), way, want + CORNER_ROUND)
            .filter(|face| -face.normal.dot(way) >= APPROACH_COS)?;
        let from = -into_face(normal);
        let onto = horizontal(corner.normal)?;
        // The arc's radius: its centre is `radius` out from `center`, and as far off the new face's plane at the
        // hold's distance. Over 45° of turn, `1 - onto·from` is over 0.29.
        let radius = ((center - corner.point).dot(onto) - want) / (1.0 - onto.dot(from));
        if radius <= SETTLE {
            // Already in it: the sweep into it turns it where it is.
            return None;
        }
        let pivot = center + from * radius;
        let end = pivot - onto * radius;
        let held = self.hold(end, corner.normal)?;
        let end = end + into_face(held.normal) * (held.distance - want);
        Some(ClimbTurn::new(self.profile, normal, held.normal, center, end, Some(pivot)))
    }

    /// Moves by `motion` from `start` on `normal`'s face, `sideways` the way along it if it goes along it: the
    /// steps 1 to 4 of the [module docs](self).
    fn go(
        &mut self,
        start: Vec3,
        normal: Vec3,
        motion: Vec3,
        sideways: Option<Vec3>,
    ) -> Result<Went, WorldError> {
        let moving = motion.length_squared() >= MIN_MOTION * MIN_MOTION;
        let (center, hit) = if moving { self.sweep(motion)? } else { (start, None) };
        if let Some((target, hit)) = hit {
            if matches!(target, HitTarget::Static(_)) && motion.y < 0.0 && self.profile.walkable(hit) {
                // Climbed down onto the ground: the feet take it from here.
                return Ok(Went::Ground);
            }
            if let Some(way) = sideways.filter(|way| hit.dot(*way) < -APPROACH_COS) {
                // An inside corner: a face across the way it went, which it turns onto where it is.
                let corner = self
                    .face(hands(self.profile, center), way)
                    .filter(|face| -face.normal.dot(way) >= APPROACH_COS);
                if let Some(corner) = corner
                    && let Some(onto) = horizontal(corner.normal)
                {
                    // To the hold's distance off the new face, measured square to it: the ray met it along the
                    // way, which is further off unless the corner is square.
                    let off = (center - corner.point).dot(onto);
                    let end = center - onto * (off - want(self.profile));
                    let turn = ClimbTurn::new(self.profile, normal, corner.normal, center, end, None);
                    return Ok(Went::Turning(turn));
                }
            }
        }
        if let Some(held) = self.hold(center, normal) {
            let Some(at) = self.settle(center, held.normal, held.distance)? else {
                // A face set back too far to follow the hands onto is none, if it had a hold to stay on.
                let stays = !self.legacy
                    && self.hold(start, normal).is_some_and(|held| held.distance <= follows(self.profile));
                return Ok(if stays { Went::Missed } else { Went::Blocked });
            };
            if let Some(way) = sideways
                && let Some(turn) = self.ahead(at, held.normal, way)
            {
                return Ok(Went::Turning(turn));
            }
            return Ok(Went::Held { at, normal: held.normal });
        }
        if let Some(way) = sideways
            && let Some(turn) = self.round(center, normal, way)?
        {
            return Ok(Went::Turning(turn));
        }
        Ok(Went::Missed)
    }

    /// On up `normal`'s face by `rise` from `start`, at a lip that refused a top-out, wherever the capsule was left, if
    /// the face goes on there. If it doesn't, the capsule is back at `start`.
    fn on_up(&mut self, start: Pose, normal: Vec3, rise: Vec3) -> Result<Option<Went>, WorldError> {
        self.world.set_body_pose(self.body, start)?;
        let higher = self.go(start.position, normal, rise, None)?;
        if matches!(higher, Went::Held { at, .. } if at.y > start.position.y + MIN_MOTION) {
            return Ok(Some(higher));
        }
        self.world.set_body_pose(self.body, start)?;
        Ok(None)
    }

    /// A tick of `turn`'s carry from `start`, `delta` on: a sweep to the turn's next point, and at its end the
    /// hold on the new face.
    fn carry(
        &mut self,
        start: Vec3,
        turn: &mut ClimbTurn,
        delta: SimDuration,
    ) -> Result<Carried, WorldError> {
        turn.taken = (turn.taken + delta).min(turn.lasts);
        let (target, normal) = turn.at(turn.share());
        let motion = target - start;
        let center = if motion.length_squared() >= MIN_MOTION * MIN_MOTION {
            let (moved, _) = self.sweep(motion)?;
            if (moved - target).length() > STOPPED {
                return Ok(Carried::Lost);
            }
            moved
        } else {
            start
        };
        if turn.taken < turn.lasts {
            return Ok(Carried::On { at: center, normal });
        }
        let Some(held) = self.hold(center, turn.onto) else { return Ok(Carried::Lost) };
        let Some(at) = self.settle(center, held.normal, held.distance)? else { return Ok(Carried::Lost) };
        Ok(Carried::Done { at, normal: held.normal })
    }
}

impl ClimbTurn {
    /// A turn from `from`'s face onto `onto`'s, from `start` to `end`, round `pivot` if it has one: as long as its
    /// path at the profile's climbing speed, and at most [`CORNER_TURN_PER_TICK`] of turn a tick.
    fn new(
        profile: &ResolvedProfile,
        from: Vec3,
        onto: Vec3,
        start: Vec3,
        end: Vec3,
        pivot: Option<Vec3>,
    ) -> Self {
        let mut turn = Self {
            from,
            onto,
            start,
            end,
            pivot,
            lasts: SimDuration::from_ticks(1),
            taken: SimDuration::ZERO,
        };
        let angle = turn_angle(-into_face(from), -into_face(onto)).abs();
        let length = match pivot {
            None => (end - start).length(),
            // Round its pivot, by the path's chords: a spiral has no length in closed form.
            Some(_) => {
                let mut last = start;
                let mut length = 0.0;
                for step in 1..=CORNER_CHORDS {
                    let (at, _) = turn.at(step as f32 / CORNER_CHORDS as f32);
                    length += (at - last).length();
                    last = at;
                }
                length
            }
        };
        // Whole ticks, rounding up what rounding leaves over a whole one.
        let whole = |ticks: f32| (ticks - 1e-3).ceil();
        let speed = profile.authored().climb_speed;
        let by_length = if speed > 0.0 { whole(length / (speed * TICK_SECONDS)) } else { MOST_CORNER_TICKS };
        let by_turn = whole(angle / CORNER_TURN_PER_TICK);
        let ticks = by_length.max(by_turn).clamp(1.0, MOST_CORNER_TICKS);
        // Whole, and within 1 to `MOST_CORNER_TICKS`, so it fits.
        turn.lasts = SimDuration::from_ticks(ticks as u64);
        turn
    }

    /// How much of the turn has passed, 0 to 1.
    fn share(&self) -> f32 {
        self.taken.as_subticks() as f32 / self.lasts.as_subticks().max(1) as f32
    }

    /// Where `at` is from the pivot, level: out of `normal`'s face, and along it to the right of a climber
    /// facing it.
    fn offsets(&self, at: Vec3, normal: Vec3) -> [f32; 2] {
        let pivot = self.pivot.unwrap_or(self.start);
        let out = -into_face(normal);
        let from = Vec3::new(at.x - pivot.x, 0.0, at.z - pivot.z);
        [from.dot(out), from.dot(Vec3::Y.cross(out))]
    }

    /// Where the capsule's centre is `share` of the way through the turn, and the normal it faces then.
    fn at(&self, share: f32) -> (Vec3, Vec3) {
        let normal = det::slerp_direction(self.from, self.onto, share);
        let Some(pivot) = self.pivot else { return (self.start.lerp(self.end, share), normal) };
        let (from, onto) = (-into_face(self.from), -into_face(self.onto));
        let ([a0, b0], [a1, b1]) = (self.offsets(self.start, self.from), self.offsets(self.end, self.onto));
        let turned = turn_angle(from, onto) * share;
        let (out, along) = (det::rotate_y(from, turned), det::rotate_y(Vec3::Y.cross(from), turned));
        let (a, b) = (a0 + (a1 - a0) * share, b0 + (b1 - b0) * share);
        let level = pivot + out * a + along * b;
        (Vec3::new(level.x, self.start.y + (self.end.y - self.start.y) * share, level.z), normal)
    }
}

/// How far a capsule's centre holds off a face: its radius and the hold's gap.
fn want(profile: &ResolvedProfile) -> f32 {
    profile.authored().radius + hold_gap(profile)
}

/// How far a held face may be from a capsule's centre for it to follow its hands there: the hold's gap is two
/// skins and a sweep stops one short, so a skin further back than it holds. Further, what it hung on stops it.
fn follows(profile: &ResolvedProfile) -> f32 {
    want(profile) + profile.authored().skin + SETTLE
}

/// The yaw from level direction `from` to level direction `to`, the short way round.
fn turn_angle(from: Vec3, to: Vec3) -> f32 {
    det::wrap_angle(det::yaw_of_direction(to) - det::yaw_of_direction(from))
}

/// The height of the level cross product of `a` and `b`: `a.x b.z − a.z b.x`.
fn cross_y(a: Vec3, b: Vec3) -> f32 {
    a.x * b.z - a.z * b.x
}

/// Clock time used by the part of a straight sweep that reached its destination or a blocker.
fn swept_time(budget: SimDuration, requested: Vec3, moved: Vec3) -> SimDuration {
    if requested.length_squared() < MIN_MOTION * MIN_MOTION {
        return SimDuration::ZERO;
    }
    let share = (moved.dot(requested) / requested.length_squared()).clamp(0.0, 1.0);
    SimDuration::from_subticks((share * budget.as_subticks() as f32).round() as u64)
}

/// One tick of a climber holding `hold`. On release, returns the time left after any descent or corner sweep.
#[allow(clippy::too_many_arguments, reason = "the controller's step, with the face it holds")]
pub(super) fn step(
    world: &mut PhysicsWorld,
    body: BodyId,
    transform: &mut ActorTransform,
    state: &mut ControllerState,
    mut hold: ClimbHold,
    profile: &ResolvedProfile,
    stick: Vec2,
    delta: SimDuration,
    casts: &mut u32,
    legacy: bool,
) -> Result<Option<SimDuration>, WorldError> {
    let pose = world.body_pose(body).ok_or(WorldError::UnknownBody(body))?;
    if super::tires(state, profile, delta) {
        return Ok(Some(delta));
    }
    let start = pose.position;
    let dt = delta.as_secs_f32();
    let reading = read(stick, &hold);
    let mut climb = Climb { world, body, profile, casts, legacy };
    let center = match hold.turn {
        Some(mut turn) => {
            if reading.latched == Vec2::ZERO {
                // Released, or swung: the stick means what it would on the face the turn ends on.
                hold.frame = turn.onto;
                hold.latched = Vec2::ZERO;
            }
            let before = turn.taken;
            match climb.carry(start, &mut turn, delta)? {
                Carried::Lost => {
                    let moved =
                        climb.world.body_pose(body).ok_or(WorldError::UnknownBody(body))?.position - start;
                    let requested = turn.at(turn.share()).0 - start;
                    return Ok(Some(delta - swept_time(turn.taken - before, requested, moved)));
                }
                Carried::On { at, normal } => {
                    hold.normal = normal;
                    hold.turn = Some(turn);
                    at
                }
                Carried::Done { at, normal } => {
                    hold.normal = normal;
                    hold.turn = None;
                    // A lip reached on the face it left isn't this one's (M6 A18, from A16c's review: the top of a
                    // 3 m face turned onto a 6 m wing). The next tick up finds this face's own, by its own ray.
                    hold.lip = Lip::Below;
                    if hold.latched == Vec2::ZERO {
                        hold.frame = normal;
                    }
                    at
                }
            }
        }
        None => match on_face(&mut climb, start, pose, &mut hold, reading, dt)? {
            Some(center) => center,
            None => {
                let moved =
                    climb.world.body_pose(body).ok_or(WorldError::UnknownBody(body))?.position - start;
                let requested = reading.way * (profile.authored().climb_speed * dt);
                return Ok(Some(delta - swept_time(delta, requested, moved)));
            }
        },
    };

    let yaw = det::yaw_of_direction(into_face(hold.normal));
    transform.yaw = yaw;
    let rotation = det::quat_from_rotation_y(yaw);
    if rotation != pose.rotation || center != start {
        climb.world.set_body_pose(body, Pose::new(center, rotation))?;
    }
    state.climb = Some(hold);
    state.traversal = TraversalMode::Climbing;
    state.mode = GroundMode::Airborne;
    state.velocity = (center - start) / dt;
    transform.position = center - profile.feet_to_center();
    Ok(None)
}

/// A tick on `hold`'s face with no turn carrying it, from `pose`, the stick read as `reading`: where it ends, or
/// `None` if it let go.
fn on_face(
    climb: &mut Climb<'_>,
    start: Vec3,
    pose: Pose,
    hold: &mut ClimbHold,
    reading: Reading,
    dt: f32,
) -> Result<Option<Vec3>, WorldError> {
    let (up, side) = axes(hold.normal);
    let mut way = reading.way;
    if hold.lip != Lip::Below && way.y > 0.0 {
        // At the top the hands go no higher: what's left is a top-out's, which is a move.
        way -= up * way.dot(up);
    }
    // On losing the hold at a lip we return to the previous pose. Keep the last rise
    // inside the range checked by ControllerProfile::can_top_out, even under haste.
    let p = climb.profile.authored();
    let capped = |way: Vec3| {
        let motion = way * (p.climb_speed * dt);
        if motion.y > p.climb_rise_limit() { motion * (p.climb_rise_limit() / motion.y) } else { motion }
    };
    let motion = capped(way);
    let moving = motion.length_squared() >= MIN_MOTION * MIN_MOTION;
    // The way it goes along the face, if it goes along it: what a corner turns from.
    let along = motion.dot(side);
    let sideways = (moving && along.abs() > MIN_MOTION).then(|| side * along.signum());
    let rising = motion.dot(up);
    // Asked for higher at a top that refused a top-out, where the face may go on up beside it.
    let higher = (hold.lip == Lip::Refused && reading.way.y > 0.0 && !climb.legacy)
        .then(|| up * capped(reading.way).dot(up));
    let mostly_up = reading.way.dot(up) > MOSTLY_UP * reading.way.dot(side).abs();
    let climbed = match higher {
        Some(rise) if mostly_up => climb.on_up(pose, hold.normal, rise)?,
        _ => None,
    };
    let mut went = match climbed {
        Some(higher) => {
            hold.lip = Lip::Below;
            higher
        }
        None => climb.go(start, hold.normal, motion, sideways)?,
    };
    if matches!(went, Went::Missed) && sideways.is_some() && rising > MIN_MOTION {
        // Up and sideways past a side end: the upward part alone may still hold, and only if that misses too
        // is it the top.
        climb.world.set_body_pose(climb.body, Pose::new(start, pose.rotation))?;
        went = climb.go(start, hold.normal, up * rising, None)?;
    }
    if let Some(rise) = higher
        && !mostly_up
    {
        // Along the top may lead to where a top-out finds room. Where it leads nowhere, up is tried after all.
        let stayed = match &went {
            Went::Held { at, .. } => (at.distance(start) <= SETTLE).then_some(*at),
            Went::Missed => moving.then_some(start),
            _ => None,
        };
        if let Some(stayed) = stayed {
            if let Some(higher) = climb.on_up(pose, hold.normal, rise)? {
                hold.lip = Lip::Below;
                went = higher;
            } else {
                climb.world.set_body_pose(climb.body, Pose::new(stayed, pose.rotation))?;
            }
        }
    }
    let cornered = matches!(went, Went::Turning(_));
    let center = match went {
        Went::Ground | Went::Blocked => return Ok(None),
        Went::Held { at, normal } => {
            hold.normal = normal;
            at
        }
        Went::Turning(turn) => {
            // The turn starts where the sweep left it, on the face it leaves; the ticks after carry it round.
            hold.turn = Some(turn);
            turn.start
        }
        // Hanging still with nothing to hold, which only a world changing under it does: it falls.
        Went::Missed if !moving => return Ok(None),
        Went::Missed => {
            // Past the tagged face's end, or its top: it stays where it held.
            climb.world.set_body_pose(climb.body, Pose::new(start, pose.rotation))?;
            if rising > MIN_MOTION {
                hold.lip = Lip::Reached;
            }
            hold.frame = reading.frame;
            hold.latched = reading.latched;
            return Ok(Some(start));
        }
    };
    if motion.y < 0.0 {
        hold.lip = Lip::Below;
    } else if sideways.is_some() && hold.lip == Lip::Refused {
        // Along the top to somewhere else on it, where a top-out may find room.
        hold.lip = Lip::Reached;
    }
    if cornered {
        // The stick keeps the meaning it had on the face it left until it's released or swings.
        hold.frame = reading.frame;
        hold.latched = if reading.latched == Vec2::ZERO { reading.direction } else { reading.latched };
    } else if reading.latched == Vec2::ZERO {
        hold.frame = hold.normal;
        hold.latched = Vec2::ZERO;
    }
    Ok(Some(center))
}
