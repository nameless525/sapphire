//! People who are pulled toward a pose and hold on to each other, in one solver: what D2's stop lines are held to,
//! and what `sapphire_gameplay`'s `bodies_bench` times. Their bodies are made up.

#![allow(dead_code, reason = "each binary uses part of this")]

use sapphire_math::Vec3;
use sapphire_math::det::{exp, quat_conjugate, quat_from_axis_angle, quat_mul, quat_rotate};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    self, Figure, FigureDesc, FigureRoom, FigureStep, FigureWork, GroundPiece, Hung, Joint, JointLimit, Led,
    MAX_JOINTS, MAX_PARTS, Part, PartShape, PartState, Pull, Push, damp_joint, pull, reach_for, strike,
};

use crate::people::{Crowd, FLOOR, JOINTS, PERSON, step};

pub const SEATS: usize = 6;
pub const PELVIS: usize = 0;
pub const CHEST: usize = 3;
pub const HEAD: usize = 5;
pub const HAND: usize = 8;
pub const FEET: [usize; 2] = [14, 17];
/// What a group is given: more pairs and contacts than six in a heap have.
pub const ROOM: FigureRoom =
    FigureRoom { parts: MAX_PARTS, joints: MAX_JOINTS, limbs: 0, pairs: 512, contacts: 512 };
pub const SECONDS: f32 = 1.0 / 120.0;

/// People who are pulled toward `targets`, in one figure.
pub struct Group {
    pub crowd: Crowd,
    pub grips: Vec<Joint>,
    pub figure: Figure,
    pub states: Vec<PartState>,
    pub targets: Vec<PartState>,
    pub pushes: Vec<Push>,
    pub carried: Vec<f32>,
    /// The parts that are led to their targets.
    pub led: Vec<usize>,
    /// Room for what a step is told of them.
    leads: Vec<Led>,
    /// How stiffly the others are pulled, in Hz. Limp at 0.
    pub frequency: f32,
}

pub fn desc(crowd: &Crowd) -> FigureDesc<'_> {
    FigureDesc { overlap: 0.001, ..crowd.desc() }
}

/// A grip of `parent`'s point on `child`'s, which turns freely.
pub fn grip(parent: (usize, Vec3), child: (usize, Vec3)) -> Joint {
    Joint {
        parent: parent.0,
        child: child.0,
        anchor: [parent.1, child.1],
        axis: [Vec3::Y; 2],
        reference: [Vec3::X; 2],
        limit: JointLimit::Ball { swing: [-3.1, 3.1, -3.1, 3.1], twist: [-3.1, 3.1] },
    }
}

/// The turning mass behind each part's drive: its own and that of all that hangs from it, about its joint. A pelvis has no
/// joint, so it gets one at its middle, with a part beyond the last that weighs nothing.
pub fn carried(crowd: &Crowd) -> Vec<f32> {
    let world = crowd.parts.len();
    let hung = crowd.parts.iter().zip(&crowd.rest).map(|(part, state)| {
        part.map_or(Hung::default(), |part| Hung::new(part.mass, part.inertia, state.position))
    });
    let mut hung: Vec<_> = hung.chain([Hung::default()]).collect();
    let pelvises = (0..SEATS).map(|seat| ([world, seat * PERSON], crowd.rest[seat * PERSON].position));
    let joints = crowd.joints[..crowd.joints.len().min(SEATS * JOINTS)].iter().flatten();
    let joints =
        joints.map(|joint| ([joint.parent, joint.child], crowd.rest[joint.child].position + joint.anchor[1]));
    let joints: Vec<_> = pelvises.chain(joints).collect();
    let mut of_each = vec![0.0; joints.len()];
    dynamics::carried(&mut hung, joints.iter().copied(), &mut of_each);
    let mut carried = vec![0.0; world];
    joints.iter().zip(of_each).for_each(|(([_, child], _), of)| carried[*child] = of);
    carried
}

impl Group {
    pub fn new(mut crowd: Crowd, ground: &[GroundPiece]) -> Self {
        // A long thin part turns about its length by a touch, and a heap of them never comes to rest. So none turns more than
        // twice as easily one way as another.
        for part in crowd.parts.iter_mut().flatten() {
            part.inertia = part.inertia.max(Vec3::splat(0.5 * part.inertia.max_element()));
        }
        let mut figure = Figure::with_room(ROOM, &desc(&crowd), &crowd.rest).unwrap();
        figure.set_ground(ground.iter().copied()).unwrap();
        figure.start(&desc(&crowd), &crowd.states).unwrap();
        let (states, targets) = (crowd.states.clone(), crowd.states.clone());
        let grips = crowd.joints.iter().skip(SEATS * JOINTS).flatten().copied().collect();
        let carried = carried(&crowd);
        Self {
            crowd,
            grips,
            figure,
            states,
            targets,
            pushes: Vec::with_capacity(ROOM.contacts),
            carried,
            led: Vec::new(),
            leads: Vec::with_capacity(MAX_PARTS),
            frequency: 6.0,
        }
    }

    /// Damps the joints, pulls everybody and steps.
    pub fn step(&mut self, gravity: Vec3) -> FigureWork {
        self.drive();
        self.solve(gravity)
    }

    /// Damps the joints and pulls everybody to their targets.
    pub fn drive(&mut self) {
        let Self { crowd, states, targets, .. } = self;
        let parts = &crowd.parts;
        for &Joint { parent, child, .. } in crowd.joints.iter().take(SEATS * JOINTS).flatten() {
            let pair = states.get_disjoint_mut([parent, child]).unwrap();
            damp_joint([parts[parent].as_ref().unwrap(), parts[child].as_ref().unwrap()], pair, 0.05);
        }
        let share = 1.0 - exp(-2.0 * std::f32::consts::TAU * self.frequency * SECONDS);
        for (index, part) in parts.iter().enumerate().filter(|_| self.frequency > 0.0) {
            let Some(part) = part.as_ref().filter(|_| index < SEATS * PERSON) else { continue };
            let drive =
                Pull { frequency: self.frequency, share, carried: self.carried[index], most: f32::INFINITY };
            if index % PERSON == PELVIS {
                // Its place too, softly: the group's own, as `pull` only turns.
                let way = (targets[index].position - states[index].position) * (0.25 / SECONDS);
                let velocity = targets[index].velocity + way.clamp_length_max(1.0);
                pull(part, &mut states[index], &PartState { velocity, ..targets[index] }, &drive, SECONDS);
            } else {
                pull(part, &mut states[index], &targets[index], &drive, SECONDS);
            }
        }
    }

    pub fn solve(&mut self, gravity: Vec3) -> FigureWork {
        let Self { states, targets, leads, .. } = self;
        leads.clear();
        leads.extend(self.led.iter().map(|&part| Led {
            part,
            position: targets[part].position,
            rotation: targets[part].rotation,
        }));
        let fastest = states.iter().map(|state| state.velocity.length()).fold(0.0, f32::max);
        let reach = reach_for(fastest, SECONDS);
        let request = FigureStep { gravity, velocity_passes: 10, position_passes: 2, reach, ..step(leads) };
        let work = self.figure.step(&request, states, Some(&mut self.pushes)).unwrap();
        assert!(!work.overflowed, "{work:?}");
        work
    }

    /// The widest a grip is open.
    pub fn gap(&self) -> f32 {
        let at = |part: usize, anchor: Vec3| {
            self.states[part].position + quat_rotate(self.states[part].rotation, anchor)
        };
        let gap =
            |joint: &Joint| at(joint.parent, joint.anchor[0]).distance(at(joint.child, joint.anchor[1]));
        self.grips.iter().map(gap).fold(0.0, f32::max)
    }

    /// The root mean square of everybody's speeds.
    pub fn speed(&self) -> f32 {
        let filled = self.states.iter().zip(&self.crowd.parts).filter(|(_, part)| part.is_some());
        let (sum, count) = filled.fold((0.0, 0.0), |(sum, count), (state, _)| {
            (sum + state.velocity.length_squared(), count + 1.0)
        });
        (sum / count as f32).sqrt()
    }

    /// How deep two parts that may meet are in each other at the most.
    pub fn depth(&self) -> f32 {
        let parts: Vec<_> =
            (0..self.crowd.parts.len()).filter(|&part| self.crowd.parts[part].is_some()).collect();
        let mut deepest = 0.0_f32;
        for (index, &a) in parts.iter().enumerate() {
            for &b in &parts[..index] {
                let jointed = |joint: &Joint| {
                    [joint.parent, joint.child] == [a, b] || [joint.parent, joint.child] == [b, a]
                };
                let [far, near] = [a, b].map(|part| match middle(&self.crowd.parts[part].unwrap()) {
                    Shape::Box { half_extents } => half_extents.length(),
                    Shape::Capsule { half_height, radius } => half_height + radius,
                    Shape::Sphere { radius } => radius,
                });
                if self.states[a].position.distance(self.states[b].position) > far + near {
                    continue;
                }
                let are_led = self.led.contains(&a) && self.led.contains(&b);
                if are_led
                    || self.crowd.joints.iter().flatten().any(jointed)
                    || self.overlap(&self.crowd.rest, a, b) >= 0.0
                {
                    continue;
                }
                deepest = deepest.max(self.overlap(&self.states, a, b));
            }
        }
        deepest
    }

    /// How deep two are in each other as `states` has them, or minus how far apart they are. Never less than it is: it's the
    /// least of what they'd have to move by along each of many ways.
    pub fn overlap(&self, states: &[PartState], a: usize, b: usize) -> f32 {
        let [first, second] = [a, b].map(|part| (middle(&self.crowd.parts[part].unwrap()), states[part]));
        let along = |way: Vec3| {
            let apart = (second.1.position - first.1.position).dot(way);
            reach(first, way) + reach(second, way) - apart
        };
        let axes = [first, second].map(|(_, state)| Vec3::AXES.map(|axis| quat_rotate(state.rotation, axis)));
        let crossed = axes[0].iter().flat_map(|a| axes[1].map(|b| a.cross(b)));
        let between = second.1.position - first.1.position;
        let ways = axes.into_iter().flatten().chain(crossed).chain([between]).filter_map(Vec3::try_normalize);
        let mut best =
            ways.flat_map(|way| [way, -way]).min_by(|a, b| along(*a).total_cmp(&along(*b))).unwrap();
        // From there, downhill.
        let mut stride = 0.3;
        while stride > 1e-4 {
            // Many ways round, since the least often lies along a crease that few of them follow.
            let side = best.any_orthonormal_vector();
            let near = (0..16).map(|index| {
                let turn = quat_from_axis_angle(best, std::f32::consts::TAU / 16.0 * index as f32);
                (best + quat_rotate(turn, side) * stride).normalize()
            });
            let next = near.min_by(|a, b| along(*a).total_cmp(&along(*b))).unwrap();
            if along(next) < along(best) { best = next } else { stride *= 0.5 }
        }
        along(best)
    }
}

/// The shape of a part that has one in its middle, as all of theirs do.
pub fn middle(part: &Part) -> Shape {
    match part.shape {
        PartShape::Middle(shape) => shape,
        PartShape::Limbs(..) => unreachable!("nobody here has limbs"),
    }
}

/// How far a shape reaches from its middle along `way`, as the figure has it: a box with its edges rounded by 1 cm.
pub fn reach((shape, state): (Shape, PartState), way: Vec3) -> f32 {
    let own = quat_rotate(quat_conjugate(state.rotation), way).abs();
    match shape {
        Shape::Box { half_extents } => {
            let round = (0.5 * half_extents.min_element()).min(0.01);
            (half_extents - round).dot(own) + round
        }
        Shape::Capsule { half_height, radius } => half_height * own.y + radius,
        Shape::Sphere { radius } => radius,
    }
}

pub const DOWN: Vec3 = Vec3::new(0.0, -9.81, 0.0);

/// Six who fell in a heap, each from `higher` than the one before, and lie there. Each has a hand on whoever is nearest, and
/// is pulled toward how they came to lie.
pub fn heap(higher: f32) -> Group {
    let mut crowd = Crowd::new(SEATS, SEATS);
    for seat in 0..SEATS {
        let around = quat_from_axis_angle(Vec3::Y, 1.05 * seat as f32);
        let out = quat_rotate(around, Vec3::Z);
        // Most of the way to lying down, heads to the middle.
        let turn = quat_mul(around, quat_from_axis_angle(Vec3::X, -1.2));
        crowd.sit(seat, out * 1.25 + Vec3::Y * (0.15 + higher * seat as f32), turn, Vec3::ZERO);
    }
    let mut group = Group::new(crowd, &[FLOOR]);
    group.frequency = 0.0;
    for _ in 0..600 {
        group.step(DOWN);
        for state in &mut group.states {
            state.velocity *= 0.97;
            state.spin *= 0.95;
        }
    }
    // Now each takes hold of what's nearest to a hand of theirs.
    for seat in 0..SEATS {
        let hand = seat * PERSON + HAND;
        let others = (0..SEATS * PERSON).filter(|part| part / PERSON != seat);
        let nearest = others.min_by(|&a, &b| {
            let [a, b] = [a, b].map(|part| -group.overlap(&group.states, hand, part));
            a.total_cmp(&b)
        });
        let held = nearest.unwrap();
        let point = (group.states[hand].position + group.states[held].position) * 0.5;
        let own = |part: usize| {
            let PartState { position, rotation, .. } = group.states[part];
            (part, quat_rotate(quat_conjugate(rotation), point - position))
        };
        let joint = grip(own(hand), own(held));
        group.crowd.joints[SEATS * JOINTS + seat] = Some(joint);
        group.grips.push(joint);
    }
    // A drive never pulls against a limit. Where one does, the limb falls free for a step now and then, and is caught again.
    for joint in group.crowd.joints[..SEATS * JOINTS].iter_mut().flatten() {
        const MORE: f32 = 0.3;
        match &mut joint.limit {
            JointLimit::Ball { swing: [a, b, c, d], twist: [e, f] } => {
                [a, c, e].into_iter().for_each(|least| *least -= MORE);
                [b, d, f].into_iter().for_each(|most| *most += MORE);
            }
            JointLimit::Hinge { min, max } => (*min, *max) = (*min - MORE, *max + MORE),
            JointLimit::LooseHinge { .. } => unreachable!("nobody has one"),
        }
    }
    group.figure.change(&desc(&group.crowd), &group.crowd.rest, &vec![None; SEATS * PERSON]).unwrap();
    group.targets.clone_from(&group.states);
    for target in &mut group.targets {
        (target.velocity, target.spin) = (Vec3::ZERO, Vec3::ZERO);
    }
    group.frequency = 4.0;
    group
}

pub fn seconds(seconds: f32) -> usize {
    (seconds / SECONDS).round() as usize
}

/// Puts 30 kg in the first one's free hand, of 0.5 kg.
pub fn load(group: &mut Group) {
    let hand = HAND + 3;
    let load = Part { shape: Shape::Sphere { radius: 0.05 }.into(), mass: 30.0, inertia: Vec3::splat(0.27) };
    let PartState { position, rotation, .. } = group.states[hand];
    let fingers = Vec3::NEG_Y * 0.06;
    let tip = position + quat_rotate(rotation, fingers);
    // It lies on the floor.
    let position = Vec3::new(tip.x, 0.05, tip.z);
    let held = grip((hand, fingers), (group.crowd.parts.len(), tip - position));
    let state = PartState { position, ..PartState::default() };
    let mut new = vec![None; group.crowd.parts.len()];
    new.push(Some(state));
    group.crowd.parts.push(Some(load));
    group.crowd.rest.push(PartState { position: Vec3::X * 100.0, ..PartState::default() });
    group.crowd.joints.push(Some(held));
    group.states.push(state);
    group.targets.push(state);
    group.grips.push(held);
    group.figure.change(&desc(&group.crowd), &group.crowd.rest, &new).unwrap();
}

/// The `number`th of the blows that one of them after another gets, as hard as a push.
pub fn blow(group: &mut Group, number: usize) {
    let part = number % SEATS * PERSON + [CHEST, HEAD, PELVIS, HAND, CHEST][number % 5];
    let hit = group.crowd.parts[part].unwrap();
    let way = quat_rotate(quat_from_axis_angle(Vec3::Y, 2.4 * number as f32), Vec3::new(1.0, 0.3, 0.0));
    let at = group.states[part].position - way * 0.05;
    strike(&hit, &mut group.states[part], way * (hit.mass * 4.0).min(30.0), at);
}

/// Six in a heap who hold on to each other, one of them to sixty times the mass of a hand, and two feet that are led:
/// what [`blow`] then moves.
pub fn stress() -> Group {
    let mut group = heap(0.12);
    load(&mut group);
    group.led = FEET.to_vec();
    group
}
