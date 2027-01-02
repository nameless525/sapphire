//! What a step gave its props: the blows and the landings worth telling presentation of, and how each slides and rolls.
//!
//! **How hard comes from the velocity,** and not from the solver's contacts. A prop falls freely but for what touches it,
//! so where it's faster or slower after the solver's step than it would be with only its weight, that's what touching
//! something gave it, and times its mass that's the impulse. No contact is read, so in what order they were found, or by
//! how many threads, can't show.
//! The solver's hold on how fast a pushed pile goes up is in that change as well. It only takes back what the same step
//! gave, so a landing can come out softer for it, and none is made up.
//!
//! **What it touched** is asked of the scenery, the other props and the characters, for the strongest alone:
//! the [`MOST`] hardest touches of a step, whether they turn out to be landings, kicks or two props that meet, which are two
//! touches and told as one landing. The rest are lost, since no one hears nine crates at once.
//! A character that sends a prop off, by walking into it or by a push, has knocked it, as a blow does. One it falls on is
//! only something it landed on.
//!
//! Both are published as cues at the end of the step ([`publish_prop_cues`]), after everyone else's, the blows first.

use sapphire_ecs::prelude::*;
use sapphire_math::{Quat, Vec3, det};
use sapphire_physics::rigid::GRAVITY;
use sapphire_physics::{
    BodyId, Group, GroupMask, HitTarget, PhysicsWorld, Pose, QueryFilter, RigidBody, Shape, ShapeHit,
};
use sapphire_time::SimDuration;

use super::{PropId, Props, is_standing, prop_of};
use crate::actors::ActorId;
use crate::controller::CharacterWorld;
use crate::cues::{About, CueEvent, CueFrom, CueQueue, PROP_HIT, PROP_LANDED, PropHitCue, PropLandedCue};

/// How many blows a step tells of, the hardest of them, and how many of its touches it looks into.
pub const MOST: usize = 8;

/// How much a touch changes a prop's velocity, in m/s, for it to be told of: a fall of 5 cm. What lies still, or leans on
/// others in a pile, gets 0.16 a step, which is what holds up its weight.
pub const FELT: f32 = 1.0;

/// Slower than this, in m/s, a prop neither slides nor rolls. The solver lets one go to rest at 0.03.
const CREEPS: f32 = 0.1;

/// How much smaller a prop is for the question what it touched, in metres, on each side. What it merely lies on or leans
/// against isn't in the way of it then, since the solver lets two shapes overlap by 2 cm.
const SKIN: f32 = 0.025;

/// How far past where a prop would have touched, in metres, there's still something to find.
const REACH: f32 = 0.05;

/// The strongest of whatever is offered, the strongest first and of equals the lower prop. So who offers first shows only
/// between two alike of one prop.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Strongest<T> {
    held: [Option<(f32, PropId, T)>; MOST],
}

impl<T: Copy> Strongest<T> {
    const NONE: Self = Self { held: [None; MOST] };

    fn offer(&mut self, impulse: f32, prop: PropId, what: T) {
        let weaker = |held: &Option<(f32, PropId, T)>| {
            held.as_ref().is_none_or(|(other, id, _)| impulse.total_cmp(other).then(id.cmp(&prop)).is_gt())
        };
        if let Some(at) = self.held.iter().position(weaker) {
            self.held[at..].rotate_right(1);
            self.held[at] = Some((impulse, prop, what));
        }
    }

    fn iter(&self) -> impl Iterator<Item = (f32, PropId, T)> + '_ {
        self.held.iter().flatten().copied()
    }
}

/// What a step's props felt, until it's published.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Impacts {
    /// By whom, and where.
    blows: Strongest<(ActorId, Vec3)>,
    /// Where.
    landings: Strongest<Vec3>,
}

impl Impacts {
    pub(crate) const NONE: Self = Self { blows: Strongest::NONE, landings: Strongest::NONE };

    /// A blow of `impulse` kg·m/s at `point`, on a prop of `mass`.
    pub(crate) fn hit(&mut self, by: ActorId, prop: PropId, point: Vec3, impulse: f32) {
        self.blows.offer(impulse, prop, (by, point));
    }

    /// A push, which is a blow if it sent the prop off at once and nothing to tell of if it only kept it going.
    pub(super) fn pushed(&mut self, by: BodyId, prop: PropId, point: Vec3, impulse: f32, mass: f32) {
        if impulse >= FELT * mass
            && let Some(by) = ActorId::from_raw(by.0)
        {
            self.hit(by, prop, point, impulse);
        }
    }
}

/// A touch that was felt, and which way it pushed.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Touched {
    way: Vec3,
    /// How fast the prop was going against [`Self::way`], in m/s.
    came: f32,
    /// How fast it then went along it.
    left: f32,
}

/// What it touched, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
enum On {
    Nothing,
    Scenery,
    Prop(PropId),
    Someone(BodyId),
}

/// Works out what the solver's step just gave each prop, from where they were and how fast, which the table still has.
/// `each` is one of the solver's `steps`, in seconds.
pub(super) fn feel(physics: &PhysicsWorld, props: &mut Props, impacts: &mut Impacts, steps: u32, each: f32) {
    let mut touched = Strongest::<Touched>::NONE;
    let mut fastest = 0.0_f32;
    let fall = GRAVITY * each;
    for (prop, body) in props.with_bodies(physics) {
        (prop.slides, prop.rolls) = (0.0, 0.0);
        if !body.state.awake {
            continue;
        }
        let keeps = (1.0 - body.desc.damping * each).max(0.0);
        let freely = (0..steps).fold(prop.velocity, |velocity, _| (velocity - Vec3::Y * fall) * keeps);
        let given = body.state.velocity - freely;
        let speed = given.length();
        fastest = fastest.max(body.state.velocity.length());
        if speed >= FELT {
            let way = given / speed;
            let (came, left) = (-freely.dot(way), body.state.velocity.dot(way));
            touched.offer(speed * body.desc.mass, prop.id, Touched { way, came, left });
        }
        // Something bears it, as nothing does in the air.
        if given.y > 0.5 * fall {
            (prop.slides, prop.rolls) = goes_over(physics, body);
        }
    }

    let mut on = [On::Nothing; MOST];
    for (at, (impulse, id, Touched { way, came, left })) in touched.iter().enumerate() {
        let (Some(prop), Some(body)) = (props.get(id), physics.rigid_body(id.slot())) else { continue };
        let time = each * steps as f32;
        // As the step began it may have been as deep in what it touched as a step takes it, so it's cast from as far out.
        let back = way * (came.max(left) * time + SKIN);
        // Everyone else is where the step left them, so they may have bounced away since.
        let reach = REACH + fastest * time;
        // A light one's own groups leave the characters out, whom it meets by a rule of its own.
        let groups = body.desc.groups.filter | Group::Character;
        let ask = |back: Vec3| {
            let from = Pose::new(prop.now.position + back, prop.now.rotation);
            against(physics, body, from, -way, back.length() + reach, groups)
        };
        // Between two things, that far out may be in the other one.
        let found = ask(back).filter(|hit| !hit.started_overlapping).or_else(|| ask(Vec3::ZERO));
        // With nothing found, where the middle of its mass was.
        let middle = prop.now.position - (body.state.position - body.middle()).as_vec3();
        let point = found.map_or(middle, |hit| hit.point);
        on[at] = found.map_or(On::Nothing, |hit| match (prop_of(hit.target), hit.target) {
            (Some(other), _) => props.holder(other).map_or(On::Nothing, On::Prop),
            (None, HitTarget::Body(someone)) => On::Someone(someone),
            (None, HitTarget::Static(_)) => On::Scenery,
        });
        match on[at] {
            // It went off faster than it came, so they did that. The defeated do nothing.
            On::Someone(someone) if left > came && physics.body_groups(someone).is_some_and(is_standing) => {
                if let Some(by) = ActorId::from_raw(someone.0) {
                    impacts.hit(by, id, point, impulse);
                }
            }
            // The other of the two has been told of, and was hit harder.
            On::Prop(other)
                if touched
                    .iter()
                    .zip(&on[..at])
                    .any(|((_, them, _), theirs)| them == other && *theirs == On::Prop(id)) => {}
            _ => impacts.landings.offer(impulse, id, point),
        }
    }
}

/// How fast a prop slides over what it lies on, and how fast it rolls over it, in m/s. A box that tumbles does neither.
fn goes_over(physics: &PhysicsWorld, body: &RigidBody) -> (f32, f32) {
    let level = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
    let (velocity, middle) = (body.state.velocity, body.middle().as_vec3());
    let (under, round) = bears(body, middle);
    let touching = velocity + body.state.spin.cross(under);
    if level(velocity).length().max(level(touching).length()) < CREEPS {
        return (0.0, 0.0);
    }
    // Only another prop moves, so only they are asked.
    let place = Pose::new(body.state.position.as_vec3(), body.state.rotation);
    let carrier = against(physics, body, place, Vec3::NEG_Y, REACH, Group::Prop.mask());
    let carried = carrier
        .and_then(|hit| physics.rigid_body(prop_of(hit.target)?))
        .map_or(Vec3::ZERO, |carrier| carrier.velocity_at(middle + under));
    let slides = level(touching - carried).length();
    let rolls = if round { level(velocity - carried).length() - slides } else { 0.0 };
    let told = |speed: f32| if speed < CREEPS { 0.0 } else { speed };
    (told(slides), told(rolls))
}

/// From the middle of a prop's mass to what it lies on, and whether that's round. One of several parts lies on each that goes
/// as low as the lowest of them, give or take the skin, and that's their middle.
fn bears(body: &RigidBody, middle: Vec3) -> (Vec3, bool) {
    let round = |shape: &Shape| !matches!(shape, Shape::Box { .. });
    if let [only] = &body.desc.parts[..] {
        return (underside(&only.shape, body.state.rotation), round(&only.shape));
    }
    let lows = body.desc.parts.iter().map(|part| {
        let at = part.place(body.state.position, body.state.rotation);
        (at.position - middle + underside(&part.shape, at.rotation), round(&part.shape))
    });
    let lowest = lows.clone().map(|(low, _)| low.y).fold(f32::INFINITY, f32::min);
    let on = lows.filter(|(low, _)| low.y <= lowest + SKIN);
    let (sum, count, rolls) = on.fold((Vec3::ZERO, 0.0, true), |(sum, count, rolls), (low, round)| {
        (sum + low, count + 1.0, rolls && round)
    });
    (sum / count, rolls)
}

/// From a shape's middle to the lowest of it. Where an edge or a face of it is as low all along, to the middle of that.
fn underside(shape: &Shape, rotation: Quat) -> Vec3 {
    let along = |axis: Vec3, half: f32| {
        let axis = det::quat_rotate(rotation, axis);
        // Level to within 6° is lying flat.
        axis * (-half * (axis.y * 10.0).clamp(-1.0, 1.0))
    };
    match *shape {
        Shape::Sphere { radius } => Vec3::NEG_Y * radius,
        Shape::Capsule { half_height, radius } => along(Vec3::Y, half_height) - Vec3::Y * radius,
        Shape::Box { half_extents } => {
            along(Vec3::X, half_extents.x) + along(Vec3::Y, half_extents.y) + along(Vec3::Z, half_extents.z)
        }
    }
}

/// What a prop meets from `place` on, `toward` there and within `reach`, but for what it only lies on or leans against: the
/// nearest to any of its parts, and of equals the earlier part's.
fn against(
    physics: &PhysicsWorld,
    body: &RigidBody,
    place: Pose,
    toward: Vec3,
    reach: f32,
    groups: GroupMask,
) -> Option<ShapeHit> {
    let less = |half: f32| half - SKIN.min(half * 0.5);
    let filter = QueryFilter::new(groups).excluding(body.id.body());
    let mut nearest = None::<ShapeHit>;
    for part in body.desc.parts.iter() {
        let shape = match part.shape {
            Shape::Box { half_extents } => Shape::Box { half_extents: half_extents.map(less) },
            Shape::Sphere { radius } => Shape::Sphere { radius: less(radius) },
            Shape::Capsule { half_height, radius } => Shape::Capsule { half_height, radius: less(radius) },
        };
        let from = part.place(place.position.into(), place.rotation);
        // A face it comes at aslant is further off by more than the skin.
        let hit = physics.cast_shape(&shape, from, toward, reach + 2.0 * SKIN, &filter);
        nearest = match (nearest, hit) {
            (Some(known), Some(hit)) if known.distance <= hit.distance => Some(known),
            (known, hit) => hit.or(known),
        };
    }
    nearest
}

/// [`CombatSet::Cues`](crate::CombatSet::Cues), after the hits': what this step's props felt.
pub(crate) fn publish_prop_cues(
    clock: Res<'_, WorldClock>,
    mut characters: ResMut<'_, CharacterWorld>,
    mut cues: ResMut<'_, CueQueue>,
) {
    if characters.impacts == Impacts::NONE {
        return;
    }
    let Impacts { blows, landings } = std::mem::replace(&mut characters.impacts, Impacts::NONE);
    // A prop has no clock of its own. It goes by the world's, and plays no move.
    let cue = |prop: PropId, cue, about| CueEvent {
        from: CueFrom::Prop(prop),
        cue,
        tick: clock.0.ticks(),
        local_time: clock.0.now(),
        move_time: SimDuration::ZERO,
        about,
    };
    for (impulse, prop, (by, point)) in blows.iter() {
        cues.push(cue(prop, PROP_HIT, About::PropHit(PropHitCue { by, point, impulse })));
    }
    for (impulse, prop, point) in landings.iter() {
        cues.push(cue(prop, PROP_LANDED, About::PropLanded(PropLandedCue { point, impulse })));
    }
}
