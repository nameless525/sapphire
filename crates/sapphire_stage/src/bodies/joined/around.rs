//! What stands in a group's way: which walls, furniture and heavy props the group is told of, and as what.
//!
//! - **When it's looked for:** as a group is made, once anybody has gone [`ROOM`] from where they were the last time, and
//!   when something there has moved, or somebody has sat down on it. Otherwise it's only asked whether any of that is so, and
//!   that's what a group at rest costs here. The group poses everybody anew only if it's told something else than before.
//! - **In the world's space.** The group takes its own origin from it.
//! - **The nearest,** if it's more than a solve has room for, which would refuse all of it: by how far each is from the
//!   nearest pelvis, and of equals by their keys. Scenery goes by its collider's ID and a prop by its number, so the order
//!   in which they come up is no matter.
//! - **A thin wall is told as a thick one.** An arm that's in a wall comes out by the nearest face, and past the middle of a
//!   thin one that's the wrong one. So each box goes on behind its far side until it's [`THICK`], if everybody is on its near
//!   side. What people have between them, as a counter or a fence, stays as thick as it is.
//! - **What people step on isn't in their way.** IK has the soles on it. See [`STEP`].
//! - **Neither is what they sit on.** They sink into a cushion, and a sofa or a chair may be one box that goes up to the top of
//!   its back, with them in it. See [`SEAT`]. Nobody sits in what goes over their head, so a wall is told even with somebody's
//!   pelvis in it, and they come out if they're a few centimetres in. Whoever stands with theirs in something lower, a counter
//!   or a garden wall, is taken for sitting in it and stays there. A mover keeps them off, so only a hit's clip takes a
//!   pelvis into either, for a moment.
//!
//! **A mesh and a terrain aren't told.** The solver has no shape for them, and a box round one would hold people off what
//! isn't there. So nobody keeps out of a slope, or of a wall that's a mesh. The shipped zones have neither: all of their
//! colliders are boxes.

use sapphire_body::{Capsule, Frame};
use sapphire_contact::GroupKey;
use sapphire_ground::{Ground, Near, Purpose, Seen};
use sapphire_interaction::{Group, GroupSize, Obstacle, Solid, Whereabouts};
use sapphire_math::det::{quat_conjugate, quat_rotate};
use sapphire_math::{Quat, Vec3};
use sapphire_physics::{Pose, Shape, StaticGeometryView};

use super::MOST_PEOPLE;

#[cfg(test)]
mod tests;

/// How far from their pelvis somebody gets with any of them, in their own height: over their head, the farthest.
const REACH: f32 = 0.75;
/// How far somebody may go before it's looked for again, in metres.
const ROOM: f32 = 0.25;
/// How thick a box is at least, in metres, once it goes on behind. The middle of an arm that reaches through a wall's near
/// face as far as it goes is still nearest to that face.
const THICK: f32 = 1.0;
/// How far over somebody's soles the top of what they step on may be, in metres: as far as the simulation's mover steps up,
/// by its shipped tuning.
const STEP: f32 = 0.3;
/// How far straight under somebody's pelvis the thing may be that they sit on, in metres. Less than a leg, so that nobody sits on
/// what they stand astride of.
const SEAT: f32 = 0.3;
/// How upright an axis of a box may be for the box to go on along it. A tabletop has people over it and under it.
const LEVEL: f32 = 0.5;
/// How far a box may go on from where people are, in metres. The solver takes no place that's over 256 m from a group's
/// origin, and the ground of a zone is one box of hundreds.
const FAR: f32 = 64.0;
/// Props are numbered from here on. Colliders' IDs have 32 bits.
const PROPS: u64 = 1 << 32;

/// What was told of a group's surroundings.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Around {
    pub(super) group: Option<GroupKey>,
    seen: Option<Seen>,
    /// Where everybody's pelvis was then.
    from: [Option<Vec3>; MOST_PEOPLE],
    /// How many were there as well and the group didn't take.
    pub(super) left_out: u32,
}

impl Around {
    pub(super) fn of(group: GroupKey) -> Self {
        Self { group: Some(group), ..Self::default() }
    }

    /// Has `group` told what stands around it, if that may be otherwise than it was told last. It's called once everybody has
    /// given their pose. Allocates nothing.
    pub(super) fn tell(&mut self, group: &mut Group, ground: &Ground) {
        let from = pelvises(group);
        let is_known =
            self.seen.is_some_and(|seen| are_near(&self.from, &from) && !ground.moved_since(&seen));
        if is_known && !group.around().iter().any(|obstacle| is_sat_on(obstacle, group)) {
            return;
        }
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for Whereabouts { pelvis, body, .. } in group.whereabouts() {
            let reach = Vec3::splat(REACH * body.measures().stature + ROOM);
            (low, high) = (low.min(pelvis - reach), high.max(pelvis + reach));
        }
        if !low.is_finite() {
            return;
        }
        let mut nearest = Nearest::default();
        let seen = ground.near(Purpose::Body, low, high, |near| {
            let (shape, pose, key) = match near {
                Near::Static(view) => {
                    let StaticGeometryView::Convex(shape) = view.geometry else { return };
                    (shape, view.pose, view.id.0.into())
                }
                Near::Prop(prop) => (prop.shape, prop.pose, prop.number.0.wrapping_add(PROPS)),
            };
            let obstacle = obstacle(shape, pose, key);
            if !is_stepped_on(&obstacle, group) && !is_sat_on(&obstacle, group) {
                let far = group.whereabouts().map(|one| distance(&obstacle, one.pelvis));
                nearest.offer(far.fold(f32::INFINITY, f32::min), obstacle);
            }
        });
        let Nearest { count, lost, .. } = nearest;
        let told = &mut nearest.obstacles[..count];
        for obstacle in &mut *told {
            to_size(obstacle, group);
        }
        // Who's nearer may change as people move about, and that alone is nothing new.
        told.sort_unstable_by_key(|obstacle| obstacle.key);
        group.stand_among(told);
        let left_out = lost + (count - group.around().len()) as u32;
        (self.seen, self.from, self.left_out) = (Some(seen), from, left_out);
    }
}

/// Everybody's pelvis, in the group's order.
fn pelvises(group: &Group) -> [Option<Vec3>; MOST_PEOPLE] {
    let mut all = group.whereabouts();
    std::array::from_fn(|_| all.next().map(|one| one.pelvis))
}

/// Whether everybody is still where they were, with [`ROOM`], and nobody else is there.
fn are_near(was: &[Option<Vec3>], is: &[Option<Vec3>]) -> bool {
    was.iter().zip(is).all(|pair| match pair {
        (Some(was), Some(is)) => was.distance(*is) <= ROOM,
        (was, is) => was.is_none() && is.is_none(),
    })
}

fn obstacle(shape: Shape, pose: Pose, key: u64) -> Obstacle {
    let shape = match shape {
        Shape::Box { half_extents } => Solid::Box { half: half_extents },
        Shape::Sphere { radius } => Solid::Capsule { half: 0.0, radius },
        Shape::Capsule { half_height, radius } => Solid::Capsule { half: half_height, radius },
    };
    Obstacle { shape, at: Frame { translation: pose.position, rotation: pose.rotation }, key }
}

/// Whether anybody has their soles on it, or may step onto it from where they are.
fn is_stepped_on(obstacle: &Obstacle, group: &Group) -> bool {
    group.whereabouts().any(|Whereabouts { stands, .. }| top(obstacle, stands) - stands.y <= STEP)
}

/// Whether anybody's pelvis is in it, or over it by no more than [`SEAT`], and it goes no higher there than their head does as
/// they sit up.
fn is_sat_on(obstacle: &Obstacle, group: &Group) -> bool {
    let Obstacle { shape, at, .. } = obstacle;
    let turn = quat_conjugate(at.rotation);
    let down = quat_rotate(turn, Vec3::NEG_Y * SEAT);
    group.whereabouts().any(|one| {
        let from = quat_rotate(turn, one.pelvis - at.translation);
        let is_over = match *shape {
            Solid::Box { half } => {
                // Which part of the way down is between each two of its sides, and so between all of them.
                let (mut first, mut last) = (0.0_f32, 1.0_f32);
                for ((from, down), half) in
                    from.to_array().into_iter().zip(down.to_array()).zip(half.to_array())
                {
                    if down.abs() > 1e-6 {
                        let sides = [-half, half].map(|side| (side - from) / down);
                        first = first.max(sides[0].min(sides[1]));
                        last = last.min(sides[0].max(sides[1]));
                    } else if from.abs() > half {
                        last = -1.0;
                    }
                }
                first <= last
            }
            Solid::Capsule { half, radius } => {
                let line = |a: Vec3, b: Vec3| Capsule { a: a.into(), b: b.into(), ..Capsule::default() };
                let own = line(Vec3::NEG_Y * half, Vec3::Y * half);
                line(from, from + down).nearest(&own).gap <= radius.into()
            }
        };
        is_over && top(obstacle, one.pelvis) <= one.sits_up_to()
    })
}

/// How far `point` is from it, in metres, and 0 in it.
fn distance(Obstacle { shape, at, .. }: &Obstacle, point: Vec3) -> f32 {
    let own = quat_rotate(quat_conjugate(at.rotation), point - at.translation);
    match *shape {
        Solid::Box { half } => own.distance(own.clamp(-half, half)),
        Solid::Capsule { half, radius } => {
            (own.distance(Vec3::Y * own.y.clamp(-half, half)) - radius).max(0.0)
        }
    }
}

/// How high its upper side is where `at` is, carried on past its edges: a ramp is level with whoever stands at its foot.
fn top(Obstacle { shape, at, .. }: &Obstacle, here: Vec3) -> f32 {
    match *shape {
        Solid::Box { half } => {
            let (mut up, mut thick) = (Vec3::ZERO, 0.0);
            for (axis, half) in axes(at.rotation).into_iter().zip(half.to_array()) {
                if axis.y.abs() > up.y {
                    (up, thick) = (axis * axis.y.signum(), half);
                }
            }
            let off = here - at.translation;
            at.translation.y + (thick - off.x * up.x - off.z * up.z) / up.y
        }
        Solid::Capsule { half, radius } => {
            at.translation.y + (quat_rotate(at.rotation, Vec3::Y).y * half).abs() + radius
        }
    }
}

fn axes(rotation: Quat) -> [Vec3; 3] {
    [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| quat_rotate(rotation, axis))
}

/// A box as the group is told of it: not thinner than [`THICK`] where that's away from everybody, and no farther on than
/// [`FAR`].
fn to_size(obstacle: &mut Obstacle, group: &Group) {
    let Solid::Box { half } = &mut obstacle.shape else { return };
    let middle = obstacle.at.translation;
    for (k, axis) in axes(obstacle.at.rotation).into_iter().enumerate() {
        let sides = group.whereabouts().map(|one| (one.pelvis - middle).dot(axis));
        let (least, most) = sides.fold((f32::INFINITY, f32::NEG_INFINITY), |(least, most), side| {
            (least.min(side), most.max(side))
        });
        let (mut from, mut to) = (-half[k], half[k]);
        if to > FAR {
            // By steps, so that it stays the same box while people walk about.
            let near = (least.clamp(from, to) / (0.5 * FAR)).round() * (0.5 * FAR);
            (from, to) = (from.max(near - FAR), to.min(near + FAR));
        } else if 2.0 * to < THICK && axis.y.abs() < LEVEL {
            if least > to {
                from = to - THICK;
            } else if most < from {
                to = from + THICK;
            }
        }
        if (from, to) != (-half[k], half[k]) {
            half[k] = 0.5 * (to - from);
            obstacle.at.translation += axis * (0.5 * (from + to));
        }
    }
}

/// The nearest of what's offered, whatever comes first.
struct Nearest {
    far: [f32; GroupSize::MOST_AROUND],
    obstacles: [Obstacle; GroupSize::MOST_AROUND],
    count: usize,
    /// How many there was no room for.
    lost: u32,
}

impl Default for Nearest {
    fn default() -> Self {
        let nothing = Obstacle { shape: Solid::Box { half: Vec3::ZERO }, at: Frame::IDENTITY, key: 0 };
        Self {
            far: [0.0; GroupSize::MOST_AROUND],
            obstacles: [nothing; GroupSize::MOST_AROUND],
            count: 0,
            lost: 0,
        }
    }
}

impl Nearest {
    /// Puts it in its place, and whatever there's no room for any more falls off the end.
    fn offer(&mut self, far: f32, obstacle: Obstacle) {
        let goes_before = |at: &usize| {
            let (other, key) = (self.far[*at], self.obstacles[*at].key);
            far.total_cmp(&other).then(obstacle.key.cmp(&key)).is_lt()
        };
        let place = (0..self.count).find(goes_before).unwrap_or(self.count);
        // It or the last of them.
        self.lost += u32::from(self.count == GroupSize::MOST_AROUND);
        if place == GroupSize::MOST_AROUND {
            return;
        }
        self.count = (self.count + 1).min(GroupSize::MOST_AROUND);
        self.far[place..self.count].rotate_right(1);
        self.obstacles[place..self.count].rotate_right(1);
        (self.far[place], self.obstacles[place]) = (far, obstacle);
    }
}
