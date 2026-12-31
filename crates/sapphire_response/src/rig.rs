//! A body as parts that a figure moves, with the joints between them.

use std::f32::consts::PI;
use std::iter::successors;

use sapphire_body::{Body, Frame, JointLimit, Link, ProxyId, SegmentId, SegmentStrength};
use sapphire_math::det::{quat_conjugate, quat_rotate};
use sapphire_math::{Quat, Vec3};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    Ball, Hung, Joint, JointLimit as Limit, Limb, MOST_SLACK, Part, PartShape, carried,
};

use crate::Pose;

/// How many parts somebody has at most.
pub(crate) const PARTS: usize = 17;

/// Whose part each is: every segment's but the clavicles', which lie in the chest. Each comes after the one it hangs from.
pub(crate) const SEGMENTS: [SegmentId; PARTS] = [
    SegmentId::Pelvis,
    SegmentId::Abdomen,
    SegmentId::Chest,
    SegmentId::Neck,
    SegmentId::Head,
    SegmentId::LeftUpperArm,
    SegmentId::RightUpperArm,
    SegmentId::LeftForearm,
    SegmentId::RightForearm,
    SegmentId::LeftHand,
    SegmentId::RightHand,
    SegmentId::LeftThigh,
    SegmentId::RightThigh,
    SegmentId::LeftShin,
    SegmentId::RightShin,
    SegmentId::LeftFoot,
    SegmentId::RightFoot,
];

/// The pelvis's place among them.
pub(crate) const PELVIS: usize = 0;

/// The least of a part's moments of inertia, as a share of its greatest. A pull trembles where it's under a half.
const LEAST_INERTIA: f32 = 0.7;

/// The least an elbow may stray, in radians: some, for the solver.
const LEAST_SLACK: f32 = 1e-3;

/// What a figure takes for a part that somebody hasn't.
pub(crate) const NO_PART: Part =
    Part { shape: PartShape::Middle(Shape::Sphere { radius: 0.05 }), mass: 1.0, inertia: Vec3::ONE };

/// A segment as a part.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Piece {
    /// Its middle of mass and the axes of its inertia, in its segment's frame.
    pub own: Frame,
    /// Its capsules, as thick as the skin: a chest has two.
    pub skin: [Option<Limb>; 2],
    /// With the mass of what rides it, such as the clavicles on a chest.
    mass: f32,
    inertia: Vec3,
    pub strength: SegmentStrength,
    /// How heavy it and all that hangs from it are about its joint, kg m². The pelvis has none, so it's about its middle.
    pub carried: f32,
    /// None for the pelvis.
    pub hinge: Option<Hinge>,
}

/// What hangs a part from the one above it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hinge {
    /// The place of the part above.
    pub above: usize,
    link: Link,
    /// Where the socket is in the segment above as the body rests, and how it's turned.
    seat: Frame,
}

impl Piece {
    /// It as a part, each of its capsules thinner by what it `lost`.
    pub fn part(&self, lost: [f32; 2]) -> Part {
        let thinner = |which: usize| {
            self.skin[which].map(|limb| limb.map(|ball| Ball { radius: ball.radius - lost[which], ..ball }))
        };
        let shape = match thinner(0) {
            Some(first) => PartShape::Limbs(first, thinner(1)),
            None => NO_PART.shape,
        };
        Part { shape, mass: self.mass, inertia: self.inertia }
    }
}

/// Somebody's parts, each in its place in [`SEGMENTS`]. A neck without a joint of its own is none.
pub(crate) type Pieces = [Option<Piece>; PARTS];

/// The nearest segment that has a part, from `id` up, by its place.
pub(crate) fn place_of(body: &Body, id: Option<SegmentId>) -> Option<usize> {
    successors(id, |id| id.parent())
        .find_map(|id| SEGMENTS.iter().position(|&part| part == id && body.ride(id).on == id))
}

/// What a body is made of, all of it as the body says: nothing here is tuned.
pub(crate) fn pieces(body: &Body) -> Pieces {
    let mut masses = [0.0; PARTS];
    for &id in SegmentId::ALL {
        if let Some(place) = place_of(body, Some(id)) {
            masses[place] += body.segment(id).mass;
        }
    }
    let rest = body.rest();
    let under_parents: Pose = std::array::from_fn(|index| {
        let above = SegmentId::ALL[index].parent().map(|id| rest[id.index()]);
        above.map_or(rest[index], |above| above.inverse().then(rest[index]))
    });
    let mut hung = [Hung::default(); PARTS + 1];
    // The pelvis hangs from nothing, about its own middle.
    let mut joints = [([PARTS, PELVIS], Vec3::ZERO); PARTS];
    let mut count = 0;
    let mut pieces: Pieces = std::array::from_fn(|place| {
        let id = SEGMENTS[place];
        let segment = (body.ride(id).on == id).then(|| body.segment(id))?;
        // What rides it lies close, so it's taken for more of the same.
        let mass = masses[place];
        let moments = Vec3::from_array(segment.inertia) * (mass / segment.mass);
        let own = Frame {
            translation: Vec3::from_array(segment.com_offset),
            rotation: Quat::from_array(segment.inertia_turn),
        };
        let at = rest[id.index()];
        let middle = at.point(own.translation);
        hung[place] = Hung::new(mass, moments, middle);
        let hinge = place_of(body, id.parent()).and_then(|above| {
            let link = body.link(SEGMENTS[above], id)?;
            Some(Hinge { above, link, seat: link.seat(&under_parents) })
        });
        joints[count] =
            hinge.map_or(([PARTS, place], middle), |hinge| ([hinge.above, place], at.translation));
        count += 1;
        let inertia = moments.max(Vec3::splat(LEAST_INERTIA * moments.max_element()));
        let middle = own.inverse();
        // A neck that rides a chest has a capsule of its own, which is left out.
        let mut capsules = ProxyId::ALL.iter().map(|&proxy| body.proxy(proxy)).filter(|it| it.segment == id);
        let skin = std::array::from_fn(|_| {
            let proxy = capsules.next()?;
            let ball = |end, radius| Ball { center: middle.point(Vec3::from_array(end)), radius };
            Some([ball(proxy.a, proxy.radius_a), ball(proxy.b, proxy.radius_b)])
        });
        Some(Piece { own, skin, mass, inertia, strength: segment.strength, carried: 0.0, hinge })
    });
    let mut weights = [0.0; PARTS];
    carried(&mut hung, joints[..count].iter().copied(), &mut weights);
    for (&([_, child], _), &weight) in joints[..count].iter().zip(&weights) {
        if let Some(piece) = &mut pieces[child] {
            piece.carried = weight;
        }
    }
    pieces
}

/// The joint that hangs `place` from the part above it, in a pose, with how far it goes there. `first` is where the figure has
/// somebody's first part.
pub(crate) fn joint(
    pieces: &Pieces,
    place: usize,
    first: usize,
    pose: &Pose,
    limit: &JointLimit,
) -> Option<Joint> {
    let piece = pieces[place].as_ref()?;
    let Hinge { above, link, seat } = piece.hinge?;
    let parent = pieces[above].as_ref()?.own;
    // Where nothing can move the socket it stays to the bit, and so does what the solver keeps for the joint.
    let seat = if link.moves() { link.seat(pose) } else { seat };
    let axes = limit.axes(seat.rotation).unwrap_or([[Vec3::Y; 2], [Vec3::X; 2]]);
    let into = |frame: Frame, v: Vec3| quat_rotate(quat_conjugate(frame.rotation), v);
    let [axis, reference] =
        axes.map(|[above, own]| [into(parent, above).normalize(), into(piece.own, own).normalize()]);
    let joint = Joint {
        parent: first + above,
        child: first + place,
        anchor: [
            into(parent, seat.translation - parent.translation),
            into(piece.own, -piece.own.translation),
        ],
        axis,
        reference,
        limit: match *limit {
            JointLimit::SwingTwist { swing, twist, .. } => Limit::Ball { swing, twist },
            JointLimit::Hinge { range: [min, max], slack, turn, .. } => {
                Limit::LooseHinge { min, max, slack: slack.clamp(LEAST_SLACK, MOST_SLACK), turn }
            }
            // A body bounds how far a hand is turned from the upper arm, and no joint of a figure sees that. The pull holds it.
            JointLimit::Wrist { swing: [a, b, c, d], .. } => {
                Limit::Ball { swing: [-b, -a, -d, -c], twist: [-PI, PI] }
            }
            JointLimit::Free => Limit::Ball { swing: [-PI, PI, -PI, PI], twist: [-PI, PI] },
        },
    };
    // A hand swings and then turns, where a figure's child turns and then swings. As the hand sees it, that's what its forearm
    // does, each the other way: so the forearm is the child.
    Some(if matches!(limit, JointLimit::Wrist { .. }) { turned_about(joint) } else { joint })
}

/// The same joint with its child for the parent.
fn turned_about(joint: Joint) -> Joint {
    let Joint { parent, child, anchor: [a, b], axis: [c, d], reference: [e, f], limit } = joint;
    Joint { parent: child, child: parent, anchor: [b, a], axis: [d, c], reference: [f, e], limit }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything that a body weighs is in some part, whether it has a neck or not, and every part but the pelvis hangs from
    /// one that comes before it.
    #[test]
    fn a_body_is_whole_in_its_parts() {
        let body = crate::tests::somebody();
        let pieces = pieces(&body);
        let all: f32 = SegmentId::ALL.iter().map(|&id| body.segment(id).mass).sum();
        let parts: f32 = pieces.iter().flatten().map(|piece| piece.mass).sum();
        assert!((parts / all - 1.0).abs() < 1e-5, "{parts} of {all} kg");
        for (place, piece) in pieces.iter().enumerate() {
            let Some(piece) = piece else {
                assert_eq!(SEGMENTS[place], SegmentId::Neck, "this one has no joint for it");
                continue;
            };
            assert_eq!(piece.hinge.is_none(), place == PELVIS);
            assert!(piece.hinge.is_none_or(|hinge| hinge.above < place && pieces[hinge.above].is_some()));
            let [least, most] = [piece.inertia.min_element(), piece.inertia.max_element()];
            assert!(least >= 0.69 * most, "part {place} would tremble");
            let count = piece.skin.iter().flatten().count();
            assert_eq!(count, if SEGMENTS[place] == SegmentId::Chest { 2 } else { 1 }, "part {place}");
        }
    }
}
