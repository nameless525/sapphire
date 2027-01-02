//! Hair against other people's capsules (M7 R1): what [`SpringBones::set_others`] promises.

use super::*;

/// The strand hangs here, behind the head, with its tails 10 cm apart from 1.3 m down to 1.
const STRAND_Z: f32 = -0.1;
/// How thick the arm is at its two ends.
const ARM_RADII: [f32; 2] = [0.045, 0.035];

/// Somebody's arm across the strand at `height`, its middle at `z`.
pub(super) fn arm_at(height: f32, z: f32) -> Outside {
    let middle = Vec3::new(0.0, height, z);
    Outside { key: 7, ends: [middle - Vec3::X * 0.15, middle + Vec3::X * 0.15], radii: ARM_RADII }
}

/// An arm that comes up behind the strand from 10 cm off and leans 3 cm into it, at the height of its second tail:
/// there after a second, and still.
fn leans_in(ticks: f64) -> Outside {
    let u = (ticks as f32 / 60.0).clamp(0.0, 1.0);
    let eased = u * u * (3.0 - 2.0 * u);
    arm_at(1.2, STRAND_Z - 0.05 - 0.1 + 0.13 * eased)
}

fn shipped() -> SpringTuning {
    CharacterMotion::shipped().springs
}

fn hair_with(tuning: SpringTuning, substeps: Substeps) -> Character {
    let mut character = Character::new(&hair(), substeps);
    character.springs.set_tuning(tuning);
    character
}

impl Character {
    /// A frame at `ticks` of `motion` with `others` there.
    fn among(&mut self, others: &[Outside], motion: Motion, ticks: f64) -> SpringWork {
        self.springs.set_others(others);
        self.frame(motion, ticks)
    }

    /// A frame at `ticks` with `others` there and nothing else new.
    fn idle_among(&mut self, others: &[Outside], ticks: f64) -> SpringWork {
        self.springs.set_others(others);
        let frame = self.frame_at(ticks, false, true);
        self.springs.update(&mut self.pose, &frame)
    }

    /// Every tail in the model's space.
    fn own_tails(&self) -> Vec<Vec3> {
        let model_from_world = self.world.inverse();
        self.springs.tails().map(|tail| model_from_world.transform_point3(tail.position)).collect()
    }

    /// How far the deepest tail is in any of `others`, its hit radius included.
    fn depth_in(&self, others: &[Outside]) -> f32 {
        let tails = self.own_tails();
        let depths =
            self.springs.tails().zip(&tails).flat_map(|(tail, &at)| {
                others.iter().map(move |outside| tail.hit_radius - outside.distance(at))
            });
        depths.fold(f32::MIN, f32::max)
    }
}

/// An arm goes through the strand between two steps, clear of it at both: half a metre in a tick, a stride, and with
/// frames that wait between. The strand goes along ahead of it. Told where it was at the last frame rather than the last
/// step, one that waited would miss it.
#[test]
fn an_arm_that_goes_through_between_two_steps_takes_the_strand_along() {
    for substeps in [Substeps::One, Substeps::Two, Substeps::Four] {
        for tuning in [SpringTuning::VRM, shipped()] {
            for every in [1, 2, 4] {
                let mut character = hair_with(tuning, substeps);
                character.springs.set_pace(SpringPace::Step);
                let (from, to) = (arm_at(1.2, STRAND_Z - 0.35), arm_at(1.2, STRAND_Z + 0.15));
                for tick in 0..8 {
                    character.among(&[from], still, f64::from(tick));
                }
                let before = character.own_tails();
                for frame in 1..=every {
                    character.springs.set_pace(if frame == every {
                        SpringPace::Step
                    } else {
                        SpringPace::Wait
                    });
                    // All of the way in the first frame: by the one that steps it has stood there since the last.
                    character.among(&[to], still, f64::from(7 + frame));
                    assert!(from.distance(before[1]) > 0.05 && to.distance(before[1]) > 0.05);
                }
                let went = character.own_tails()[1].z - before[1].z;
                // The limits let it through once it has turned the strand as far as it may go (`hair` bends 20°).
                let most = if tuning == SpringTuning::VRM { 0.08 } else { 0.03 };
                assert!(went > most, "{substeps:?} every {every}, {tuning:?}: it went {went} m");
            }
        }
    }
}

/// A character that goes past an arm between two steps leaves its strand on the side it was: what it hangs from takes a
/// tail along (`SpringTuning::anchor_inertia`), and the arm, which that doesn't take along, is in the way.
#[test]
fn a_strand_taken_past_an_arm_stays_behind_it() {
    fn leap(ticks: f64) -> Posed {
        Posed { root: Vec3::Z * if ticks < 30.0 { 0.0 } else { -0.15 }, ..Posed::default() }
    }
    let felt = SpringTuning { anchor_inertia: shipped().anchor_inertia, ..SpringTuning::VRM };
    // By the strand's end, which has the length to hang back.
    let arm = arm_at(1.03, STRAND_Z - 0.06);
    for substeps in [Substeps::One, Substeps::Two, Substeps::Four] {
        let mut character = hair_with(felt, substeps);
        for tick in 0..=30 {
            let root = leap(f64::from(tick)).root;
            let there = [Outside { ends: arm.ends.map(|end| end - root), ..arm }];
            character.among(&there, leap, f64::from(tick));
        }
        let tail = character.springs.tails().last().expect("it has four").position;
        assert!(tail.z > arm.ends[0].z + 0.03, "{substeps:?}: it went through, to {tail}");
    }
}

/// A strand at rest wakes in the very step in which somebody beside it starts to move into it, and only then; once they
/// stop it's at rest again within a second, and clear of them.
#[test]
fn a_strand_at_rest_wakes_for_somebody_who_moves_into_it_and_rests_again() {
    for substeps in [Substeps::One, Substeps::Two] {
        let mut character = hair_with(shipped(), substeps);
        let reach = ARM_RADII[0] + 0.01;
        let at = |into: f32| [arm_at(1.2, STRAND_Z - reach + into)];
        let mut ticks = 0.0;
        character.among(&at(-0.002), still, ticks);
        while !character.springs.is_resting() {
            ticks += 1.0;
            character.idle_among(&at(-0.002), ticks);
            assert!(ticks < 300.0);
        }
        // Two millimetres off it, then into it by a millimetre a tick.
        for (step, into) in (-2..=20).map(|step| (step, step as f32 * 1e-3)) {
            ticks += 1.0;
            let others = at(into);
            character.springs.set_others(&others);
            let due = character.springs.is_due(ticks, &character.world, Vec3::ZERO);
            let work = character.idle_among(&others, ticks);
            assert_eq!(due, work.wrote_pose, "{substeps:?} at step {step}");
            // The arm is thinner toward one end, so it meets the strand a few millimetres later than at its thickest.
            if step < 2 {
                assert!(!due, "{substeps:?}: awake at step {step}, clear of it");
            }
            assert!(character.depth_in(&others) < 1e-3, "{substeps:?} at step {step}");
        }
        assert!(!character.springs.is_resting());
        let others = at(0.02);
        let rested = (1..=60).find(|_| {
            ticks += 1.0;
            !character.idle_among(&others, ticks).wrote_pose
        });
        assert!(rested.is_some(), "{substeps:?}: awake a second after they stopped");
        assert!(character.depth_in(&others) < 1e-3);
        // And stays so while they stand there, or go away.
        let bits = character.bits();
        for _ in 0..30 {
            ticks += 1.0;
            assert!(!character.idle_among(&others, ticks).wrote_pose);
        }
        assert_eq!(character.bits(), bits);
        ticks += 1.0;
        assert!(character.idle_among(&[], ticks).wrote_pose, "{substeps:?}: nothing holds it there any more");
    }
}

/// Somebody who breathes, walks past or comes and goes out of a tail's reach wakes nobody, and what they did meanwhile
/// isn't taken for a way through the strand once they do come near. So it is for who asks with each frame whether there's
/// anything to do, and for who has each frame done.
#[test]
fn who_stays_out_of_reach_wakes_nobody() {
    for asks in [false, true] {
        stays_out_of_reach(asks);
    }
}

fn stays_out_of_reach(asks: bool) {
    let mut character = hair_with(shipped(), Substeps::Two);
    let breath = |ticks: f64| {
        let out = (ticks as f32 * 0.1).sin() * 0.01;
        [arm_at(1.2, STRAND_Z - 0.08 + out)]
    };
    let mut ticks = 0.0;
    character.among(&breath(ticks), still, ticks);
    while !character.springs.is_resting() {
        ticks += 1.0;
        character.idle_among(&breath(ticks), ticks);
        assert!(ticks < 300.0, "a breath out of reach keeps the strand awake");
    }
    let tails = character.springs.tails.clone();
    for _ in 0..120 {
        ticks += 1.0;
        character.springs.set_others(&breath(ticks));
        assert!(!character.springs.schedule(ticks, &character.world, Vec3::ZERO));
    }
    // Round the character from behind to the front, a metre off, and back to the strand from there.
    for turn in 0..=60 {
        ticks += 1.0;
        let (sin, cos) = (std::f32::consts::PI * turn as f32 / 60.0).sin_cos();
        let arm = arm_at(1.2, 0.0);
        let place = |end: Vec3| end + Vec3::new(sin, 0.0, -cos);
        let others = [Outside { ends: arm.ends.map(place), ..arm }];
        let wakes = if asks {
            character.springs.set_others(&others);
            character.springs.schedule(ticks, &character.world, Vec3::ZERO)
        } else {
            character.idle_among(&others, ticks).wrote_pose
        };
        assert!(!wakes, "at {turn}");
    }
    assert_eq!(character.springs.tails, tails);
    ticks += 1.0;
    // From the front, so it's pushed backward.
    let others = [arm_at(1.2, STRAND_Z + 0.04)];
    assert!(character.idle_among(&others, ticks).wrote_pose);
    for _ in 0..30 {
        ticks += 1.0;
        character.idle_among(&others, ticks);
    }
    assert!(character.own_tails()[1].z < STRAND_Z - 0.01, "{:?}", character.own_tails());
}

/// One who creeps slower than what counts as still is noticed once they've come a millimetre.
#[test]
fn a_creeping_arm_is_noticed() {
    let mut character = hair_with(shipped(), Substeps::Two);
    // A fifth of a millimetre a second, over a minute.
    let at = |ticks: f64| [arm_at(1.2, STRAND_Z - 0.053 + ticks as f32 * 0.0002 / 60.0)];
    let mut slept = 0;
    for tick in 0..3_600 {
        let others = at(f64::from(tick));
        let work = if tick == 0 {
            character.among(&others, still, 0.0)
        } else {
            character.idle_among(&others, f64::from(tick))
        };
        slept += u32::from(!work.wrote_pose);
        let depth = character.depth_in(&others);
        assert!(depth < 2e-3, "{depth} m in it at {tick}");
    }
    assert!(slept > 1_000, "it slept through {slept} frames");
}

/// [`hair`] with an arm of its own, 30 cm across and as thick at one end as at the other, which a test moves about: the
/// collider that [`plain_arm`] is when it's somebody else's.
fn armed() -> CharacterRig {
    let shape = ColliderShape::Capsule { offset: [-0.15, 0.0, 0.0], radius: 0.04, tail: [0.15, 0.0, 0.0] };
    CharacterRig {
        colliders: vec![RigCollider { joint: ARM as u16, shape }],
        collider_groups: vec![ColliderGroup { name: "arm".into(), colliders: vec![0] }],
        ..rig(vec![Spring { collider_groups: vec![0], ..strand(0.5, 0.4, 0.1) }])
    }
}

fn plain_arm(height: f32, z: f32) -> Outside {
    Outside { radii: [0.04; 2], ..arm_at(height, z) }
}

/// Where [`armed`]'s arm is on its chest when it's where [`plain_arm`] is.
fn on_the_chest(height: f32, z: f32) -> Vec3 {
    Vec3::new(0.0, height - 1.0, z)
}

/// Somebody who walks along with a character at 3 m/s is to its hair what a collider of its own is, which has always
/// come along: the hair trails against them and stays out. And where it feels none of its character's motion, it does
/// what it does standing.
#[test]
fn who_walks_along_is_as_if_both_stood() {
    fn walk(ticks: f64) -> Posed {
        Posed { root: Vec3::Z * (ticks as f32 * 0.05), ..standing(ticks) }
    }
    fn standing(_: f64) -> Posed {
        Posed { arm: on_the_chest(1.2, STRAND_Z - 0.055), ..Posed::default() }
    }
    let theirs = [plain_arm(1.2, STRAND_Z - 0.055)];
    let unmoved = SpringTuning { root_inertia: 0.0, ..shipped() };
    for (hz, substeps) in
        [(30, Substeps::One), (30, Substeps::Two), (60, Substeps::Two), (120, Substeps::Two)]
    {
        let run = |rig: &CharacterRig, others: &[Outside], tuning, motion: Motion| {
            let mut character = Character::new(rig, substeps);
            character.springs.set_tuning(tuning);
            let mut path = Vec::new();
            for frame in 0..3 * hz {
                character.among(others, motion, f64::from(frame) * 60.0 / f64::from(hz));
                let depth = character.depth_in(others);
                assert!(depth < 1e-3, "{hz} Hz {substeps:?}: {depth} m in them at {frame}");
                path.extend(character.own_tails());
            }
            path
        };
        let together = run(&hair(), &theirs, shipped(), walk);
        let own = run(&armed(), &[], shipped(), walk);
        // Once the strand has come to trail. Its own holds it a little further off than its surface.
        let half = own.len() / 2;
        let apart = furthest_apart(&together[half..], &own[half..]);
        assert!(apart < 2e-3, "{hz} Hz {substeps:?}: {apart} m from where one of its own holds it");
        let pushed = furthest_apart(&together[half..], &run(&hair(), &[], shipped(), walk)[half..]);
        assert!(pushed > 0.01, "they're in its way: {pushed} m");
        let walks = run(&hair(), &theirs, unmoved, walk);
        let apart = furthest_apart(&walks, &run(&hair(), &theirs, unmoved, standing));
        assert!(apart < 1e-4, "{hz} Hz {substeps:?}: {apart} m from where it is standing");
    }
}

/// Somebody who leans into a strand moves it the same at every frame rate and taking turns, within what springs keep to
/// on their own (`springs_at_30_60_and_120_hz`, `springs_take_turns_at_30_20_and_15_hz`).
#[test]
fn the_strand_goes_the_same_way_at_every_rate_and_pace() {
    let run = |substeps, hz: u32, every: u32| {
        let mut character = hair_with(shipped(), substeps);
        let mut path = Vec::new();
        for frame in 0..=2 * hz {
            character.springs.set_pace(match every {
                1 => SpringPace::Lead,
                _ if frame.is_multiple_of(every) => SpringPace::Step,
                _ => SpringPace::Wait,
            });
            let ticks = f64::from(frame) * 60.0 / f64::from(hz);
            character.among(&[leans_in(ticks)], still, ticks);
            // At every fifth of a second, which every rate here draws and every rotation has just stepped at.
            if (frame * 5).is_multiple_of(hz) {
                path.extend(character.own_tails());
            }
        }
        path
    };
    for substeps in [Substeps::One, Substeps::Two] {
        let reference = run(substeps, 120, 1);
        for (hz, every, most) in [(30, 1, 2.5e-3), (60, 1, 1e-3), (60, 2, 0.02), (60, 4, 0.03)] {
            let apart = furthest_apart(&run(substeps, hz, every), &reference);
            assert!(apart <= most, "{substeps:?} at {hz} Hz every {every}: {apart} m off");
        }
        // 144 frames a second draw a fifth of a second at no frame's tick, so the solver's own steps are compared.
        let mut character = hair_with(shipped(), substeps);
        for frame in 0..=288 {
            let ticks = f64::from(frame) * 60.0 / 144.0;
            character.among(&[leans_in(ticks)], still, ticks);
        }
        let apart = furthest_apart(&character.own_tails(), &reference[reference.len() - 4..]);
        assert!(apart <= 1e-3, "{substeps:?} at 144 Hz: {apart} m off");
    }
}

/// One that appears around a tail grows out to it: the tail goes at most 5 mm a tick, whichever pace it's taken at, and
/// ends up clear. One that appears clear of every tail is whole at once.
#[test]
fn an_arm_that_appears_in_a_strand_pushes_it_out_gently() {
    for substeps in [Substeps::One, Substeps::Two] {
        for tuning in [SpringTuning::VRM, shipped()] {
            for every in [1_u32, 2, 4] {
                // By the strand's second tail, a centimetre and three into it.
                for into in [0.01, 0.03] {
                    let mut character = hair_with(tuning, substeps);
                    for tick in 0..60 {
                        character.frame(still, f64::from(tick));
                    }
                    let others = [arm_at(1.2, STRAND_Z - 0.04 - 0.01 + into)];
                    assert!(character.depth_in(&others) > into * 0.9);
                    character.springs.set_pace(SpringPace::Step);
                    let mut last = character.own_tails()[1];
                    let mut clear = None;
                    for turn in 0..60 / every {
                        character.among(&others, still, f64::from(59 + (turn + 1) * every));
                        if character.depth_in(&others) < 1e-3 {
                            clear = clear.or(Some((turn + 1) * every));
                        }
                        let now = character.own_tails()[1];
                        let went = now.distance(last) / every as f32;
                        assert!(went < 5.2e-3, "{substeps:?} every {every}: {went} m a tick at {turn}");
                        last = now;
                    }
                    assert!(character.depth_in(&others) < 1e-3, "{substeps:?} every {every}");
                    // As soon for who takes turns.
                    assert!(clear.is_some_and(|ticks| ticks <= 10), "{substeps:?} every {every}: {clear:?}");
                }
            }
        }
    }
    let mut character = hair_with(shipped(), Substeps::Two);
    character.frame(still, 0.0);
    character.among(&[arm_at(1.2, STRAND_Z - 0.06)], still, 1.0);
    assert_eq!(character.springs.others.expect("somebody").thinner(), 0.0);
}

/// An arm that goes on through the strand, further than its bones bend, lets it slip by: pushed out of it in full, a tail
/// whose way out flips as the arm's middle goes by would be thrown 5 cm and more in a tick.
#[test]
fn an_arm_that_goes_on_through_lets_the_strand_slip_by() {
    for substeps in [Substeps::One, Substeps::Two] {
        for height in [1.1, 1.2, 1.28, 1.32] {
            for (speed, most) in [(0.001, 0.02), (0.002, 0.02), (0.005, 0.02), (0.01, 0.03)] {
                let mut character = hair_with(shipped(), substeps);
                let mut last: Option<Vec<Vec3>> = None;
                for tick in 0..(0.3 / speed) as u32 {
                    let arm = arm_at(height, STRAND_Z - 0.1 + speed * tick as f32);
                    character.among(&[arm], still, f64::from(tick));
                    let now = character.own_tails();
                    let went = last.map_or(0.0, |last| furthest_apart(&now, &last));
                    assert!(went < most, "{substeps:?} at {height}, {speed} m a tick: {went} m at {tick}");
                    last = Some(now);
                }
                let still_in = character.depth_in(&[arm_at(height, STRAND_Z + 0.2)]);
                assert!(still_in < 0.0, "it's through");
            }
        }
    }
}

/// A character drawn small or large keeps its strand out of an arm as large to it, and its rest goes by how fast the arm is
/// in the world.
#[test]
fn a_small_or_large_character_keeps_out_as_well() {
    for (scale, pace, wakes) in [(0.5, 1.5, false), (2.0, 0.7, true)] {
        let mut character = hair_with(shipped(), Substeps::Two);
        character.world = Affine3A::from_scale(Vec3::splat(scale));
        let told = |character: &mut Character, arm: Outside, ticks: f64| {
            character.springs.set_others(&[arm]);
            let frame = character.frame_at(ticks, ticks == 0.0, true);
            let work = character.springs.update(&mut character.pose, &frame);
            let depth = character.depth_in(&[arm]);
            assert!(depth < 1e-3, "at {scale}: {depth} m in it at {ticks}");
            work.wrote_pose
        };
        let mut ticks = 0.0;
        while ticks < 60.0 || !character.springs.is_resting() {
            told(&mut character, leans_in(ticks), ticks);
            ticks += 1.0;
            assert!(ticks < 400.0);
        }
        let pushed = character.own_tails()[1].z - STRAND_Z;
        assert!(pushed > 0.02, "at {scale}: {pushed} m");
        // A little slower or quicker than what counts as still, in its own space the other way round.
        let step = STILL_SPEED * pace / SPRING_TICK_HZ as f32;
        let arm = leans_in(ticks);
        let arm = Outside { ends: arm.ends.map(|end| end + Vec3::Z * step), ..arm };
        assert_eq!(told(&mut character, arm, ticks), wakes, "at {scale}");
    }
}

/// Who can't come near any tail in a frame is left out of its sub-steps, and nobody else is: every tail is in the box that
/// decides it, where a step finds it and where it leaves it, however far the body went meanwhile.
#[test]
fn only_who_no_tail_can_reach_is_left_out() {
    // Thrown about from one step to the next.
    fn tumbles(ticks: f64) -> Posed {
        let turn = |by: f32| (ticks as f32 * by).sin() * 3.0;
        Posed {
            chest: Quat::from_rotation_x(turn(1.3)) * Quat::from_rotation_z(turn(0.9)),
            head: Quat::from_rotation_z(turn(2.1)),
            ..Posed::default()
        }
    }
    for substeps in [Substeps::One, Substeps::Two] {
        for every in [0.4, 1.0, 4.0] {
            let mut character = hair_with(SpringTuning::VRM, substeps);
            character.springs.set_pace(SpringPace::Step);
            for frame in 0..200 {
                let before = character.own_tails();
                character.among(&[arm_at(1.2, 5.0)], tumbles, f64::from(frame) * every);
                let others = character.springs.others.as_ref().expect("somebody");
                let (near, (low, high)) = others.near();
                assert_eq!(near, 0);
                for tail in character.own_tails().into_iter().chain(before) {
                    let is_in =
                        (tail - 0.01).cmpge(low - 1e-4).all() && (tail + 0.01).cmple(high + 1e-4).all();
                    assert!(
                        frame == 0 || is_in,
                        "{substeps:?} every {every}, {frame}: {tail} in {low} to {high}"
                    );
                }
                assert!((high - low).max_element() < 2.0, "{} is more than it takes", high - low);
            }
        }
    }
    let mut character = hair_with(shipped(), Substeps::Two);
    for tick in 0..10 {
        character.among(&[arm_at(1.2, STRAND_Z - 0.1)], still, f64::from(tick));
        assert_eq!(character.springs.others.as_ref().expect("somebody").near().0, 1);
    }
}

/// The order they're told in changes nothing, nor does one that can't be placed, one too many, or one told twice.
#[test]
fn the_order_they_are_told_in_changes_nothing() {
    let crowd: Vec<Outside> = (0..MAX_OUTSIDE as u64)
        .map(|key| Outside {
            key,
            ..arm_at(1.35 - key as f32 * 0.025, STRAND_Z - 0.04 - (key % 3) as f32 * 0.01)
        })
        .collect();
    let mut turned: Vec<Outside> = crowd.iter().rev().copied().collect();
    turned.rotate_left(5);
    // The first of a key counts, and the other takes nobody's room.
    turned.push(Outside { key: 97, ..arm_at(1.2, STRAND_Z) });
    let first = turned[0];
    turned.insert(1, Outside { ends: first.ends.map(|end| end + Vec3::Z * 0.05), ..first });
    turned.insert(3, Outside { key: 99, ends: [Vec3::NAN, Vec3::ZERO], radii: [0.1; 2] });
    turned.insert(4, Outside { key: 98, ends: [Vec3::Y; 2], radii: [0.1, -0.1] });
    let [mut one, mut other] = [(); 2].map(|()| hair_with(shipped(), Substeps::Two));
    for tick in 0..90 {
        one.among(&crowd, sway, f64::from(tick));
        other.among(&turned, sway, f64::from(tick));
        assert_eq!(one.bits(), other.bits(), "at {tick}");
    }
    assert_eq!(other.springs.others(), crowd);
}

/// Nobody there changes nothing, to the bit, and nor does somebody no tail comes near, who comes and goes.
#[test]
fn nobody_near_changes_nothing() {
    for (hz, substeps, every) in
        [(30, Substeps::One, 1), (60, Substeps::Two, 1), (144, Substeps::Two, 1), (60, Substeps::Two, 2)]
    {
        let [mut alone, mut told, mut far] = [(); 3].map(|()| hair_with(shipped(), substeps));
        for frame in 0..5 * hz {
            let ticks = f64::from(frame) * 60.0 / f64::from(hz);
            let pace = match every {
                1 => SpringPace::Lead,
                _ if frame % every == 0 => SpringPace::Step,
                _ => SpringPace::Wait,
            };
            let off = [arm_at(1.2, 2.0 + (ticks as f32 * 0.1).sin())];
            for (character, others) in [
                (&mut alone, None),
                (&mut told, Some(&[][..])),
                (&mut far, Some(if frame % 50 < 40 { &off[..] } else { &[] })),
            ] {
                character.springs.set_pace(pace);
                if let Some(others) = others {
                    character.springs.set_others(others);
                }
                if ticks < 120.0 {
                    character.frame(strike, ticks);
                } else {
                    let frame = character.frame_at(ticks, false, true);
                    character.springs.update(&mut character.pose, &frame);
                }
            }
            assert_eq!(alone.bits(), told.bits(), "{hz} Hz at {frame}");
            assert_eq!(alone.bits(), far.bits(), "{hz} Hz at {frame}");
            assert_eq!(alone.springs.is_resting(), far.springs.is_resting(), "{hz} Hz at {frame}");
        }
        assert!(far.springs.is_resting());
    }
}

/// A reset, a sleep and a new version of the character begin with everybody where they are: no way through the strand from
/// where they were before.
#[test]
fn a_fresh_start_begins_with_everybody_where_they_are() {
    let (behind, before) = ([arm_at(1.2, STRAND_Z - 0.3)], [arm_at(1.2, STRAND_Z + 0.2)]);
    for start in 0..3 {
        let mut character = hair_with(shipped(), Substeps::Two);
        for tick in 0..30 {
            character.among(&behind, still, f64::from(tick));
        }
        match start {
            0 => character.springs.reset(),
            1 => character.springs.sleep(),
            _ => {
                let mut next = hair_with(shipped(), Substeps::Two).springs;
                next.continue_from(&character.springs);
                assert_eq!(next.others(), behind);
                character.springs = next;
            }
        }
        let rest = character.own_tails();
        for tick in 30..40 {
            character.among(&before, still, f64::from(tick));
        }
        assert!(furthest_apart(&character.own_tails(), &rest) < 1e-4, "start {start}");
    }
}

/// Its own body has the last word: a strand between somebody's arm and its own goes into theirs rather than its own.
#[test]
fn its_own_body_has_the_last_word() {
    let own =
        collided(ColliderShape::Capsule { offset: [-0.15, 0.0, 0.0], radius: 0.05, tail: [0.15, 0.0, 0.0] });
    let mut character = Character::new(&own, Substeps::Two);
    character.springs.set_tuning(shipped());
    // Its own in front of the strand's first tail, theirs behind, 2 cm nearer than it fits between.
    fn squeezed(_: f64) -> Posed {
        Posed { arm: Vec3::new(0.0, 0.3, STRAND_Z + 0.055), ..Posed::default() }
    }
    let theirs = [Outside { radii: [0.05; 2], ..arm_at(1.3, STRAND_Z - 0.045) }];
    character.among(&theirs, squeezed, 0.0);
    for tick in 1..60 {
        character.among(&theirs, squeezed, f64::from(tick));
        let tail = character.springs.tails().next().expect("it has tails");
        let mine = character.springs.colliders().next().expect("it has one").distance(tail.position);
        assert!(mine > tail.hit_radius - 1e-3, "{mine} m from its own at {tick}");
    }
    assert!(character.depth_in(&theirs) > 0.01);
}

/// Where a tail still goes into somebody: the limits come after them, so a strand goes as far as its bones bend and the
/// rest of an arm that leans on it harder is in it, as deep as a collider of its own would be. Here, by the second of
/// 10 cm bones that each bend 20° at most: nothing at 2 cm, and centimetres at 6.
#[test]
fn the_limits_leave_a_tail_in_an_arm_that_leans_on_it_too_hard() {
    for substeps in [Substeps::One, Substeps::Two] {
        for (into, least, most) in [(0.02, -1e-3, 1e-3), (0.04, 2e-3, 8e-3), (0.06, 0.02, 0.03)] {
            let [mut theirs, mut own] = [(); 2].map(|()| 0.0_f32);
            let mut with_theirs = hair_with(shipped(), substeps);
            let mut with_own = Character::new(&armed(), substeps);
            with_own.springs.set_tuning(shipped());
            for tick in 0..180 {
                let u = (tick as f32 / 60.0).min(1.0);
                let z = STRAND_Z - 0.05 - 0.05 * (1.0 - u) + into * u;
                let arm = [plain_arm(1.2, z)];
                with_theirs.among(&arm, still, f64::from(tick));
                theirs = theirs.max(with_theirs.depth_in(&arm));
                with_own.set_pose(Posed { arm: on_the_chest(1.2, z), ..Posed::default() });
                let frame = with_own.frame_at(f64::from(tick), true, true);
                with_own.springs.update(&mut with_own.pose, &frame);
                own = own.max(with_own.depth_in(&arm));
            }
            assert!((least..most).contains(&theirs), "{substeps:?}, {into} m into it: {theirs} m");
            assert!((theirs - own).abs() < 1e-3, "{substeps:?}, {into} m into it: {theirs} m, and {own} m");
        }
    }
}
