//! What six people in one solver have to keep to, D2's stop lines: grips, pushes, blows, jitter, ten minutes and memory.
//! Their bodies are made up, and pulled toward a pose as the ragdoll pulls its own.

#[path = "common/people.rs"]
mod people;

use glam::{Quat, Vec3};
use people::{Crowd, FLOOR, JOINTS, PERSON, step};
use sapphire_math::det::{exp, quat_conjugate, quat_from_axis_angle, quat_mul, quat_rotate, sin_cos};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{
    self, Figure, FigureDesc, FigureRoom, FigureStep, FigureWork, GroundPiece, Hung, Joint, JointLimit, Led,
    MAX_JOINTS, MAX_PARTS, Met, Part, PartShape, PartState, Pull, Push, damp_joint, pull, reach_for, strike,
};

const SEATS: usize = 6;
const PELVIS: usize = 0;
const CHEST: usize = 3;
const HEAD: usize = 5;
const HAND: usize = 8;
const FEET: [usize; 2] = [14, 17];
/// What a group is given: more pairs and contacts than six in a heap have.
const ROOM: FigureRoom =
    FigureRoom { parts: MAX_PARTS, joints: MAX_JOINTS, limbs: 0, pairs: 512, contacts: 512 };
const SECONDS: f32 = 1.0 / 120.0;

/// People who are pulled toward `targets`, in one figure.
struct Group {
    crowd: Crowd,
    grips: Vec<Joint>,
    figure: Figure,
    states: Vec<PartState>,
    targets: Vec<PartState>,
    pushes: Vec<Push>,
    carried: Vec<f32>,
    /// The parts that are led to their targets.
    led: Vec<usize>,
    /// How stiffly the others are pulled, in Hz. Limp at 0.
    frequency: f32,
}

fn desc(crowd: &Crowd) -> FigureDesc<'_> {
    FigureDesc { overlap: 0.001, ..crowd.desc() }
}

/// A grip of `parent`'s point on `child`'s, which turns freely.
fn grip(parent: (usize, Vec3), child: (usize, Vec3)) -> Joint {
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
fn carried(crowd: &Crowd) -> Vec<f32> {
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
    fn new(mut crowd: Crowd, ground: &[GroundPiece]) -> Self {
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
            pushes: Vec::new(),
            carried,
            led: Vec::new(),
            frequency: 6.0,
        }
    }

    /// Damps the joints, pulls everybody and steps.
    fn step(&mut self, gravity: Vec3) -> FigureWork {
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
        let led: Vec<Led> = self
            .led
            .iter()
            .map(|&part| Led { part, position: targets[part].position, rotation: targets[part].rotation })
            .collect();
        let fastest = states.iter().map(|state| state.velocity.length()).fold(0.0, f32::max);
        let reach = reach_for(fastest, SECONDS);
        let request = FigureStep { gravity, velocity_passes: 10, position_passes: 2, reach, ..step(&led) };
        let work = self.figure.step(&request, &mut self.states, Some(&mut self.pushes)).unwrap();
        assert!(!work.overflowed, "{work:?}");
        work
    }

    /// The widest a grip is open.
    fn gap(&self) -> f32 {
        let at = |part: usize, anchor: Vec3| {
            self.states[part].position + quat_rotate(self.states[part].rotation, anchor)
        };
        let gap =
            |joint: &Joint| at(joint.parent, joint.anchor[0]).distance(at(joint.child, joint.anchor[1]));
        self.grips.iter().map(gap).fold(0.0, f32::max)
    }

    /// The root mean square of everybody's speeds.
    fn speed(&self) -> f32 {
        let filled = self.states.iter().zip(&self.crowd.parts).filter(|(_, part)| part.is_some());
        let (sum, count) = filled.fold((0.0, 0.0), |(sum, count), (state, _)| {
            (sum + state.velocity.length_squared(), count + 1.0)
        });
        (sum / count as f32).sqrt()
    }

    /// How deep two parts that may meet are in each other at the most.
    fn depth(&self) -> f32 {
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
    fn overlap(&self, states: &[PartState], a: usize, b: usize) -> f32 {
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
fn middle(part: &Part) -> Shape {
    match part.shape {
        PartShape::Middle(shape) => shape,
        PartShape::Limbs(..) => unreachable!("nobody here has limbs"),
    }
}

/// How far a shape reaches from its middle along `way`, as the figure has it: a box with its edges rounded by 1 cm.
fn reach((shape, state): (Shape, PartState), way: Vec3) -> f32 {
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

const DOWN: Vec3 = Vec3::new(0.0, -9.81, 0.0);

/// Six who fell in a heap, each from `higher` than the one before, and lie there. Each has a hand on whoever is nearest, and
/// is pulled toward how they came to lie.
fn heap(higher: f32) -> Group {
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

fn seconds(seconds: f32) -> usize {
    (seconds / SECONDS).round() as usize
}

/// A hand of 0.5 kg holds 30 kg, while who holds it bobs up and down.
#[test]
fn a_grip_on_sixty_times_its_mass_opens_by_under_5_mm() {
    let mut crowd = Crowd::new(SEATS, 1);
    crowd.sit(0, Vec3::Y, Quat::IDENTITY, Vec3::ZERO);
    let hand = crowd.states[HAND].position;
    let load = Part { shape: Shape::Sphere { radius: 0.05 }.into(), mass: 30.0, inertia: Vec3::splat(0.27) };
    crowd.parts.push(Some(load));
    crowd.rest.push(PartState { position: Vec3::X * 100.0, ..PartState::default() });
    let position = hand - Vec3::Y * 0.26;
    crowd.states.push(PartState { position, ..PartState::default() });
    let held = grip((HAND, Vec3::NEG_Y * 0.06), (SEATS * PERSON, Vec3::Y * 0.2));
    *crowd.joints.last_mut().unwrap() = Some(held);
    let mut group = Group::new(crowd, &[FLOOR]);
    group.led = vec![PELVIS, FEET[0], FEET[1]];
    let start = group.targets.clone();
    let mut widest = 0.0_f32;
    for number in 1..=seconds(10.0) {
        let (sin, cos) = sin_cos(std::f32::consts::TAU * number as f32 * SECONDS);
        for (target, start) in group.targets.iter_mut().zip(&start) {
            target.position.y = start.position.y + 0.05 * sin;
            target.velocity.y = 0.05 * std::f32::consts::TAU * cos;
        }
        group.step(DOWN);
        if number > seconds(1.0) {
            widest = widest.max(group.gap());
        }
    }
    eprintln!("a grip on 60 times its mass: {:.2} mm", widest * 1e3);
    assert!(widest < 0.005, "{widest} m");
}

/// Two whose poses have them breast to breast, who sway together, are where they're told.
#[test]
fn two_who_touch_where_they_are_told_stay_within_1_5_mm() {
    let mut crowd = Crowd::new(SEATS, 0);
    crowd.sit(0, Vec3::ZERO, Quat::IDENTITY, Vec3::ZERO);
    let facing = quat_from_axis_angle(Vec3::Y, std::f32::consts::PI);
    crowd.sit(1, Vec3::Z * 0.1995, facing, Vec3::ZERO);
    let mut group = Group::new(crowd, &[FLOOR]);
    group.led = (0..2).flat_map(|seat| FEET.map(|foot| seat * PERSON + foot)).collect();
    let start = group.targets.clone();
    let mut farthest = (0.0_f32, 0);
    for number in 1..=seconds(6.0) {
        let (sin, cos) = sin_cos(0.5 * std::f32::consts::TAU * number as f32 * SECONDS);
        for (target, start) in group.targets.iter_mut().zip(&start) {
            target.position.z = start.position.z + 0.02 * sin;
            target.velocity.z = 0.02 * 0.5 * std::f32::consts::TAU * cos;
        }
        group.step(Vec3::ZERO);
        for seat in 0..2 {
            for part in [PELVIS, CHEST, HEAD].map(|part| seat * PERSON + part) {
                let off = group.states[part].position.distance(group.targets[part].position);
                if number > seconds(1.0) && off > farthest.0 {
                    farthest = (off, part);
                }
            }
        }
    }
    eprintln!("two who touch: part {} is {:.2} mm off", farthest.1, farthest.0 * 1e3);
    assert!(farthest.0 < 0.0015, "{farthest:?}");
}

/// Three who stand close and reel, and one is hit, now here and now there, as hard as a fist or a boot hits.
#[test]
fn a_blow_drives_no_part_2_mm_into_another() {
    let mut crowd = Crowd::new(SEATS, 0);
    for seat in 0..3 {
        let turn = quat_from_axis_angle(Vec3::Y, std::f32::consts::PI * seat as f32);
        crowd.sit(seat, Vec3::Z * (0.205 * seat as f32), turn, Vec3::ZERO);
    }
    let mut group = Group::new(crowd, &[FLOOR]);
    group.led = (0..3).flat_map(|seat| FEET.map(|foot| seat * PERSON + foot)).collect();
    group.frequency = 2.0;
    let apart = group.overlap(&group.states, CHEST, PERSON + CHEST);
    assert!((apart + 0.005).abs() < 1e-5, "their chests are 5 mm apart, not {apart} m");
    let (mut deepest, mut hardest) = (0.0_f32, 0.0_f32);
    for number in 0..seconds(8.0) {
        if number % seconds(0.5) == 0 {
            let part = [CHEST, HEAD, PERSON + CHEST, HAND - 1][number / seconds(0.5) % 4];
            let hit = group.crowd.parts[part].unwrap();
            let impulse = Vec3::Z * (hit.mass * 6.0).min(60.0);
            let at = group.states[part].position + Vec3::new(0.02, 0.03, -0.05);
            strike(&hit, &mut group.states[part], impulse, at);
        }
        group.step(DOWN);
        deepest = deepest.max(group.depth());
        let others = group.pushes.iter().filter(|push| match push.met {
            Met::Part(other) => other / PERSON != push.part / PERSON,
            Met::Ground => false,
        });
        hardest = others.map(|push| push.impulse).fold(hardest, f32::max);
    }
    eprintln!("a blow: {:.2} mm deep, passed on with {hardest} N s", deepest * 1e3);
    assert!(hardest > 10.0, "nobody is driven into anybody: {hardest} N s");
    assert!(deepest < 0.002, "{deepest} m");
}

/// Six in a heap who hold on to each other and keep still, on ground that stays and on ground that changes each tick, as
/// when a prop rolls past. Then the origin moves, and all their contacts with the ground are found anew.
#[test]
fn six_held_still_are_still() {
    for (higher, changes) in [(0.08, false), (0.12, true), (0.16, false), (0.2, true)] {
        let mut group = heap(higher);
        let ground = |number: usize| {
            let center = Vec3::new(3.0, 0.2, 0.01 * number as f32);
            [FLOOR, GroundPiece::Sphere { center, radius: 0.2 }]
        };
        let (mut sum, mut count, mut widest) = (0.0, 0, 0.0_f32);
        for number in 0..seconds(13.0) {
            if changes && number % 2 == 0 {
                group.figure.set_ground(ground(number).into_iter()).unwrap();
            }
            group.step(DOWN);
            if number >= seconds(3.0) {
                sum += group.speed() * group.speed();
                count += 1;
                widest = widest.max(group.gap());
            }
        }
        let still = (sum / count as f32).sqrt();
        let by = Vec3::new(64.0, 0.0, -64.0);
        group.figure.shift(by).unwrap();
        for state in group.states.iter_mut().chain(&mut group.targets) {
            state.position += by;
        }
        let ground = GroundPiece::Sphere { center: by + Vec3::X * 3.0, radius: 0.2 };
        group.figure.set_ground([FLOOR, ground].into_iter()).unwrap();
        let mut shifted = 0.0_f32;
        for _ in 0..seconds(1.0) {
            group.step(DOWN);
            shifted = shifted.max(group.gap());
        }
        let [still_by, grip, after] = [still, widest, shifted].map(|value| value * 1e3);
        eprintln!(
            "{higher}, ground changes: {changes}: {still_by:.3} mm/s, grips {grip:.2} mm, shifted {after:.2} mm"
        );
        assert!(still < 0.002, "{still} m/s, on ground that changes: {changes}");
        assert!(widest < 0.005 && shifted < 0.005, "{widest} m, and {shifted} m once shifted");
    }
}

/// A fist or a boot, into six who lie on each other: there's room for the contacts of every step, and nobody stays inside
/// another. The solver lets parts lie 1 mm in each other, and now and then one is caught 3 to 5 mm in, by how the heap came
/// to lie. So none is over 6 mm after a blow, and after half of them the deepest is under 2 mm.
#[test]
fn a_blow_into_a_heap_overflows_nothing_and_leaves_nobody_inside_another() {
    let mut lie: Vec<f32> = std::thread::scope(|scope| {
        let heaps = [(0.08, 6.0), (0.12, 12.0), (0.16, 12.0), (0.2, 6.0)]
            .map(|(higher, speed)| scope.spawn(move || struck_heap(higher, speed)));
        heaps.into_iter().flat_map(|heap| heap.join().unwrap()).collect()
    });
    lie.sort_by(f32::total_cmp);
    let [half, most] = [lie[lie.len() / 2], lie[lie.len() - 1]];
    eprintln!(
        "after half of {} blows under {:.2} mm in, {:.2} mm at most",
        lie.len(),
        half * 1e3,
        most * 1e3
    );
    assert!(most < 0.006, "somebody stays {most} m inside another");
    assert!(half < 0.002, "after half of {} blows somebody lies {half} m inside another", lie.len());
}

/// Strikes a heap twelve times at `speed`: how deep the deepest part lies in another 2 s after each, in metres.
fn struck_heap(higher: f32, speed: f32) -> Vec<f32> {
    let mut group = heap(higher);
    for _ in 0..seconds(2.0) {
        group.step(DOWN);
    }
    let before = group.depth();
    let (mut contacts, mut deepest) = (0, 0.0_f32);
    let blows = (0..2 * SEATS).map(|blow| {
        let part = blow % SEATS * PERSON + [CHEST, HEAD, PELVIS, HAND][blow % 4];
        let hit = group.crowd.parts[part].unwrap();
        let way = quat_rotate(quat_from_axis_angle(Vec3::Y, 2.4 * blow as f32), Vec3::new(0.8, -0.6, 0.0));
        let at = group.states[part].position - way * 0.05;
        strike(&hit, &mut group.states[part], way * (hit.mass * speed), at);
        for _ in 0..seconds(2.0) {
            contacts = contacts.max(group.step(DOWN).contacts);
            deepest = deepest.max(group.depth());
        }
        group.depth()
    });
    let left: Vec<f32> = blows.collect();
    eprintln!(
        "{speed} m/s into a heap from {higher} m: {contacts} contacts, {:.2} mm deep, then {:.2} mm, and {:.2} mm before",
        deepest * 1e3,
        left.iter().copied().fold(0.0, f32::max) * 1e3,
        before * 1e3
    );
    left
}

/// Puts 30 kg in the first one's free hand, of 0.5 kg.
fn load(group: &mut Group) {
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

/// Six who push each other: a blow every second, grips, one of them on sixty times its mass, and two feet that are led.
fn push_each_other(length: f32) {
    let mut group = heap(0.12);
    load(&mut group);
    group.led = FEET.to_vec();
    let (mut fastest, mut widest) = (0.0_f32, 0.0_f32);
    let mut most = FigureWork::default();
    for number in 0..seconds(length) {
        if number % seconds(1.0) == 0 {
            let blow = number / seconds(1.0);
            let part = blow % SEATS * PERSON + [CHEST, HEAD, PELVIS, HAND, CHEST][blow % 5];
            let hit = group.crowd.parts[part].unwrap();
            let way = quat_rotate(quat_from_axis_angle(Vec3::Y, 2.4 * blow as f32), Vec3::new(1.0, 0.3, 0.0));
            let at = group.states[part].position - way * 0.05;
            strike(&hit, &mut group.states[part], way * (hit.mass * 4.0).min(30.0), at);
        }
        let work = group.step(DOWN);
        most.contacts = most.contacts.max(work.contacts);
        most.memory_used = most.memory_used.max(work.memory_used);
        (fastest, widest) = (fastest.max(group.speed()), widest.max(group.gap()));
        assert!(group.speed() < 2.0, "{} m/s at step {number}", group.speed());
        let far = |state: &PartState| state.position.length() > 4.0 || state.position.y < -0.05;
        assert!(!group.states[..SEATS * PERSON].iter().any(far), "somebody left at step {number}");
    }
    eprintln!("{length} s: {fastest} m/s rms at most, grips {:.1} mm, {most:?}", widest * 1e3);
    group.led.clear();
    for _ in 0..seconds(3.0) {
        group.step(DOWN);
    }
    eprintln!("and then {:.2} mm/s, grips {:.2} mm", group.speed() * 1e3, group.gap() * 1e3);
    assert!(widest < 0.005, "a grip opens by {widest} m");
    assert!(group.speed() < 0.02 && group.gap() < 0.005, "it doesn't come to rest: {} m/s", group.speed());
}

#[test]
fn six_push_each_other_for_ten_seconds() {
    push_each_other(10.0);
}

#[test]
#[ignore = "ten minutes of six people: run it after a change to the solver's settings"]
fn ten_minutes_of_six_pushing_each_other() {
    push_each_other(600.0);
}

#[test]
fn a_step_of_six_fits_in_512_kib() {
    let mut group = heap(0.12);
    let work = group.step(DOWN);
    eprintln!("{work:?}");
    assert!(work.memory <= 512 * 1024, "{work:?}");
}
