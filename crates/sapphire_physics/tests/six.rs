//! What six people in one solver have to keep to, D2's stop lines: grips, pushes, blows, jitter, ten minutes and memory.
//! Their bodies are made up, and pulled toward a pose as the ragdoll pulls its own.

#[path = "common/held.rs"]
mod held;
#[path = "common/people.rs"]
mod people;

use glam::{Quat, Vec3};
use held::{CHEST, DOWN, FEET, Group, HAND, HEAD, PELVIS, SEATS, SECONDS, blow, grip, heap, seconds, stress};
use people::{Crowd, FLOOR, PERSON};
use sapphire_math::det::{quat_from_axis_angle, quat_rotate, sin_cos};
use sapphire_physics::Shape;
use sapphire_physics::dynamics::{FigureWork, GroundPiece, Met, Part, PartState, strike};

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

/// Six who push each other: a blow every second, grips, one of them on sixty times its mass, and two feet that are led.
fn push_each_other(length: f32) {
    let mut group = stress();
    let (mut fastest, mut widest) = (0.0_f32, 0.0_f32);
    let mut most = FigureWork::default();
    for number in 0..seconds(length) {
        if number % seconds(1.0) == 0 {
            blow(&mut group, number / seconds(1.0));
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
