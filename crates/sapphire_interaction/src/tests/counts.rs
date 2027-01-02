//! What a frame is said to have done is what it did, each thing under its own name.

use sapphire_contact_solver::{Obstacle, Solid};

use super::pushes::shaking;
use super::*;
use crate::counts::SolveCounts;
use crate::counts::SolveFor::{Answer, BadTry, Look, Walk};

/// The counts of `count` frames of a tick, each by itself.
fn counted(stage: &mut Stage, count: usize) -> Vec<GroupCounts> {
    let frame = |_| {
        stage.frame(TICK);
        stage.counts
    };
    (0..count).map(frame).collect()
}

#[test]
fn a_bad_try_is_no_answer() {
    let (mut stage, ..) = one_too_many();
    let frames = counted(&mut stage, 12);
    let tries: Vec<_> = frames.iter().map(|counts| counts.solves(BadTry).solves).collect();
    // Five in a row, and then six ticks between two.
    assert_eq!(tries, [1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 1, 0]);
    for counts in frames {
        let (answer, tried) = (counts.solves(Answer), *counts.solves(BadTry));
        // The one with the third had no room, and the other came to rest.
        assert_eq!(
            tried,
            SolveCounts { solves: tried.solves, without_room: tried.solves, ..SolveCounts::default() }
        );
        assert_eq!((answer.solves, answer.settled, answer.without_room), (1, 1, 0));
        assert_eq!((answer.refused, answer.spent, answer.gave_up), (0, 0, 0));
        assert_eq!((counts.groups, counts.members, counts.ticks), (1, 3, 1));
        assert_eq!([Look, Walk].map(|other| *counts.solves(other)), [SolveCounts::default(); 2]);
    }
}

/// Somebody comes among three who stand hand in hand. Those make room, and where their hands would open a solve takes them.
#[test]
fn a_walk_is_no_answer() {
    let newcomer = (0.1, 0.05, -1.7);
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.75, 0.0, 0.0), (1.5, 0.0, 0.0), newcomer]);
    let (group, _) = stage.together(&[0, 1, 2]);
    stage.frames(3);
    for one in [0, 1] {
        stage.hold(&[grip((one, "palm_l"), (one + 1, "palm_r"), 0)]);
    }
    for counts in counted(&mut stage, 90) {
        assert_eq!((counts.solves(Look).solves, counts.solves(Walk).solves), (0, 0), "nobody jumps");
    }
    stage.join(group, 3);
    let (mut looks, mut walks) = (0, 0);
    for counts in counted(&mut stage, 30) {
        let [answer, look, walk] = [Answer, Look, Walk].map(|purpose| counts.solves(purpose));
        assert!(answer.solves <= 1 && look.solves <= 1 && walk.solves <= look.solves, "{counts:?}");
        assert!(look.steps == 0 && walk.steps >= walk.solves, "{counts:?}");
        (looks, walks) = (looks + look.solves, walks + walk.solves);
    }
    assert!(walks >= 2 && looks >= walks, "{walks} walks of {looks}");
}

#[test]
fn whoever_is_at_rest_counts_and_costs_no_solve() {
    let (mut stage, _) = shaking(1);
    stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    stage.until("at rest", |stage| stage.rests > 1);
    let holds = stage.groups.groups()[0].holds.listed().count() as u32;
    let at_rest = GroupCounts { groups: 1, members: 2, holds, ticks: 1, ..GroupCounts::default() };
    assert_eq!(counted(&mut stage, 3), [at_rest; 3]);
    stage.frame(4 * TICK);
    assert_eq!(stage.counts, GroupCounts { ticks: 4, ..at_rest });
    stage.frame(0);
    assert_eq!(stage.counts, GroupCounts { ticks: 0, ..at_rest }, "a pause");
}

#[test]
fn with_nobody_in_a_group_all_is_nothing() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    assert_eq!(counted(&mut stage, 2), [GroupCounts::default(); 2]);
    let hold = stage.hold(&[handshake()]);
    stage.until_held(hold);
    stage.let_go(hold);
    stage.until("gone", |stage| stage.happened(What::GroupEnded));
    assert_eq!(counted(&mut stage, 2), [GroupCounts::default(); 2]);
}

/// What's asked for between two frames counts with the next one, each time, and with that alone.
#[test]
fn what_is_refused_counts_by_its_own_name() {
    let places = [(0.0, 0.0, 0.0), (0.0, 0.75, PI), (3.0, 0.0, 0.0), (3.0, 0.75, PI), (6.0, 0.0, 0.0)];
    let mut stage = Stage::new(&places);
    stage.groups = Groups::new(7, Caps { groups: 2, ..CAPS });
    let pairs = [(0, 1), (2, 3)].map(|(one, other)| grip((one, "palm_r"), (other, "palm_r"), 0));
    pairs.iter().for_each(|pair| _ = stage.hold(&[*pair]));
    let refused = |counts: GroupCounts| (counts.holds_without_room, counts.blows_without_bodies);
    let hit = Blow { velocity: Vec3::X * 2.0, ..Blow::default() };
    // They still wait to come in, and another is in no group: nobody has taken the bodies from them.
    assert!(!stage.groups.strike(who(0), hit) && !stage.groups.strike(who(4), hit));
    assert!(counted(&mut stage, 40).into_iter().all(|counts| refused(counts) == (0, 0)));

    let third = [grip((4, "palm_r"), (4, "thigh_front_l"), 0)];
    for _ in 0..3 {
        assert_eq!(stage.hold_by(Source::Authored, &third), Err(NoHold::NoRoom));
    }
    let between = [grip((0, "palm_l"), (2, "palm_l"), 0)];
    assert_eq!(stage.hold_by(Source::Authored, &between), Err(NoHold::TwoGroups), "that's no want of room");
    assert!(stage.groups.strike(who(0), hit) && !stage.groups.strike(who(2), hit));
    assert!(!stage.groups.strike(who(3), hit));
    let frames = counted(&mut stage, 2);
    assert_eq!(frames.iter().copied().map(refused).collect::<Vec<_>>(), [(3, 2), (0, 0)]);
    assert!(
        frames
            .iter()
            .all(|counts| (counts.responses, counts.ticks_without_room, counts.ticks_refused) == (1, 0, 0))
    );
    assert!(frames.iter().all(|counts| counts.solves(Answer).without_room == 0), "nor is it a solve");

    // Nothing is left of it after a restart.
    assert_eq!(stage.hold_by(Source::Authored, &third), Err(NoHold::NoRoom));
    stage.groups.restart(8);
    assert_eq!(counted(&mut stage, 1), [GroupCounts::default()]);
}

/// Two holds of twelve contacts each, where there's room for twelve. The older gives way, is asked for with every tick from then
/// on, and none of it finds room.
#[test]
fn a_contact_without_room_counts_once_a_tick() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)]);
    let caps = Caps { size: GroupSize::Four, ..CAPS };
    (stage.groups, stage.work) = (Groups::new(1, caps), Work::new(caps.size));
    stage.together(&[0, 1]);
    let older = stage.hold(&feathers(0));
    stage.until_held(older);
    assert_eq!(stage.counts.contacts_without_room, 0);
    let newer = stage.hold(&feathers(1));
    stage.until_held(newer);
    let short: Vec<_> = counted(&mut stage, 4).iter().map(|counts| counts.contacts_without_room).collect();
    assert_eq!(short, [12; 4]);
    stage.frame(3 * TICK);
    assert_eq!(stage.counts.contacts_without_room, 3 * 12);
    assert_eq!(stage.counts.solves(Answer).without_room, 0);
    stage.let_go(newer);
    stage.until_held(older);
    assert_eq!(counted(&mut stage, 1)[0].contacts_without_room, 0);
}

/// Three holds of twelve, where there's room for one: each of the other two is taken back, and its contacts count once.
#[test]
fn a_contact_counts_once_however_many_holds_are_taken_back() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0)]);
    let caps = Caps { size: GroupSize::Four, ..CAPS };
    (stage.groups, stage.work) = (Groups::new(1, caps), Work::new(caps.size));
    stage.together(&[0, 1, 2]);
    for one in 0..3 {
        let hold = stage.hold(&feathers(one));
        stage.until_held(hold);
    }
    let short: Vec<_> = counted(&mut stage, 2).iter().map(|counts| counts.contacts_without_room).collect();
    assert_eq!(short, [24; 2]);
}

/// Whoever has left is a ghost for some ticks, and no member.
#[test]
fn a_ghost_is_no_member() {
    let (mut stage, _) = shaking(1);
    stage.groups.tear(who(1), Torn::Fell);
    stage.frame(TICK);
    assert!(stage.groups.groups()[0].seats.iter().flatten().any(|seat| seat.is_ghost()));
    assert_eq!((stage.counts.groups, stage.counts.members), (1, 1));
}

/// Somebody is struck against a wall. How deep that has them in it is there for whoever asked, and how they give way is the
/// same. A blow that's no number is a tick refused, and none without room.
#[test]
fn a_depth_is_measured_for_who_asks() {
    let play = |asks: bool| {
        let (mut stage, _) = shaking(1);
        if asks {
            stage.work.measure_depth();
        }
        let wall = Obstacle {
            shape: Solid::Box { half: Vec3::new(2.0, 2.0, 0.5) },
            at: Frame { translation: Vec3::new(0.0, 1.0, -0.62), ..Frame::IDENTITY },
            key: 0,
        };
        stage.groups.groups()[0].stand_among(&[wall]);
        stage.frames(30);
        assert!(stage.groups.strike(who(0), Blow { velocity: Vec3::Z * -5.0, ..Blow::default() }));
        let frames = counted(&mut stage, 20);
        assert!(frames.iter().all(|counts| (counts.ticks_without_room, counts.ticks_refused) == (0, 0)));
        let drawn = stage.actors[0].drawn;
        assert!(stage.groups.strike(who(0), Blow { velocity: Vec3::splat(f32::NAN), ..Blow::default() }));
        let refused = counted(&mut stage, 1)[0];
        assert_eq!((refused.ticks_without_room, refused.ticks_refused), (0, 1));
        (frames.iter().map(|counts| counts.pushed_in_um).max(), drawn)
    };
    let ((asked, drawn), (unasked, same)) = (play(true), play(false));
    assert!(asked > Some(100) && unasked == Some(0), "{asked:?} and {unasked:?}");
    assert_eq!(drawn, same);
}

/// Of what stands around it counts what a solve could read. What's told and too far off for that is left out.
#[test]
fn what_stands_around_counts_where_it_can_be_read() {
    let (mut stage, _) = shaking(1);
    let post = |key: u64, x: f32| Obstacle {
        shape: Solid::Capsule { half: 1.0, radius: 0.1 },
        at: Frame { translation: Vec3::new(x, 1.0, 0.0), ..Frame::IDENTITY },
        key,
    };
    let around = |stage: &Stage| {
        let answers = stage.counts.solves(Answer);
        [stage.counts.obstacles, stage.counts.obstacles_left_out, answers.solves, answers.among_obstacles]
    };
    stage.frame(TICK);
    assert_eq!(around(&stage), [0, 0, 1, 0]);
    stage.groups.groups()[0].stand_among(&[post(0, 2.0), post(1, 300.0), post(2, -2.0)]);
    stage.frame(TICK);
    assert_eq!(around(&stage), [2, 1, 1, 1]);
    // At rest they stand there as well.
    stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    stage.until("at rest", |stage| stage.rests > 1);
    assert_eq!(around(&stage), [2, 1, 0, 0]);
}

/// Two groups in the same memory, and each in its own: the same, whichever was first.
#[test]
fn groups_add_up_the_same_in_one_memory_and_in_two() {
    let play = |works: usize, is_last_first: bool| {
        let places = [(0.0, 0.0, 0.0), (0.0, 0.75, PI), (9.0, 0.0, 0.0), (9.0, 0.5, PI)];
        let mut stage = Stage::new(&places);
        let mut works: Vec<_> = (0..works).map(|_| Work::new(CAPS.size)).collect();
        stage.hold(&[handshake()]);
        stage.frames(3);
        // The second pair reaches farther up, and comes later.
        stage.hold(&[grip((2, "palm_r"), (3, "shoulder_top_r"), 0)]);
        let frame = |tick: u64| {
            if tick == 50 {
                let blow = Blow { velocity: Vec3::X * 5.0, ..Blow::default() };
                assert!(stage.groups.strike(who(2), blow));
            }
            stage.groups.settle(TICK, |_, _| ());
            let mut order: Vec<_> = stage.groups.groups().iter_mut().enumerate().collect();
            if is_last_first {
                order.reverse();
            }
            for (place, group) in order {
                pose(group, &stage.actors, TICK);
                let work = place % works.len();
                group.solve(&mut works[work]);
            }
            let counts = stage.groups.take_counts(&mut works);
            stage.groups.close();
            counts
        };
        (0..100).map(frame).collect::<Vec<_>>()
    };
    let one = play(1, false);
    for (works, is_last_first) in [(1, true), (2, false), (2, true)] {
        assert_eq!(play(works, is_last_first), one, "{works}, {is_last_first}");
    }
    assert!(one.iter().all(|counts| (counts.groups, counts.members, counts.ticks) == (2, 4, 2)));
    assert!(one.iter().any(|counts| counts.solves(Answer).solves > 1 && counts.solves(Answer).held_back > 0));
}
