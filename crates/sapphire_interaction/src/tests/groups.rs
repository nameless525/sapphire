//! Groups as a stage runs them, on made-up people: what's taken, held and let go, who waits, and every way of leaving.

use std::f32::consts::PI;

use sapphire_body::{AnchorId, Body, Frame, Offset, ProxyId, SegmentId};
use sapphire_contact::{ContactId, ContactKey, ContactKind, GroupKey, MemberKey, Source};
use sapphire_math::Vec3;
use sapphire_math::det::{quat_angle_between, sin_cos};

use super::common::people::apart;
use super::common::*;
use crate::{
    Caps, Ending, Group, GroupEvent, GroupSize, Groups, Hold, HoldContact, HoldFault, HoldKey, HoldNews,
    Kept, NoHold, Torn, What, Who, Why, Work,
};

/// The first's hand on a foot of the second's. Nobody bends down so far, and nobody knows before they've tried.
fn too_low() -> HoldContact {
    grip((0, "palm_r"), (1, "ball_l"), 0)
}

/// How close a hold is, in metres, and how near a pose is to a clip that nothing pulls from.
const HELD: f32 = 0.005;
const SAME: f32 = 0.0005;

/// How far a point of the body lies elsewhere in one of these runs than in the other, at most.
fn differ(one: &[[Pose; 2]], other: &[[Pose; 2]]) -> f32 {
    assert_eq!(one.len(), other.len());
    let each = one.iter().flatten().zip(other.iter().flatten());
    each.map(|(one, other)| apart(one, other)).fold(0.0, f32::max)
}

/// A pair whose hands have met: their hold, and the key its contact has the first time.
fn holding(far: f32) -> (Stage, GroupKey, [MemberKey; 2], (HoldKey, ContactKey)) {
    let (mut stage, group, members) = Stage::pair(far);
    let taken = stage.take(&[handshake()]);
    stage.until_held(taken.0);
    (stage, group, members, taken)
}

#[test]
fn a_hold_needs_one_call_and_its_end_another() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    let (hold, hands) = stage.take(&[handshake()]);
    let members = [0, 1].map(|one| stage.groups.seat(who(one)).expect("they're in").1);
    let mut last = stage.hands();
    assert!(last > 0.2, "their hands hang {last} m apart");
    while !stage.is_held(hold) {
        stage.frame(TICK);
        assert!(stage.hands() < last + 0.001, "it goes one way");
        last = stage.hands();
    }
    for _ in 0..60 {
        assert!(stage.hands() < HELD, "{} m", stage.hands());
        stage.frame(TICK);
    }
    stage.let_go(hold);
    stage.frame(TICK);
    // It's said at once, and long before the last hand is home.
    assert_eq!(stage.told(hold, HoldNews::Ended(Ending::LetGo)), [stage.groups.groups()[0].clock.tick() - 1]);
    let over = What::Left(members[0], who(0), None);
    stage.until("out", |stage| stage.happened(over));
    for number in 0..2 {
        assert_eq!(stage.groups.seat(who(number)), None);
    }
    assert!(stage.groups.groups().is_empty() && stage.kept.is_empty(), "each is back in their clip");
    let whats: Vec<What> = stage.events.iter().map(|event| event.what).collect();
    let left = [over, What::Left(members[1], who(1), None), What::GroupEnded];
    assert_eq!(whats, [&[What::Met(hands), What::Ended(hands, Why::Asked)], &left[..]].concat());
    assert_eq!(stage.said(hold), [HoldNews::Begun, HoldNews::Ended(Ending::LetGo)]);
}

/// Runs a handshake that's asked for, withdrawn and asked for again, in frames of `ticks`, and gives each frame's hands.
fn in_frames_of(ticks: u64) -> (Vec<[Pose; 2]>, Vec<GroupEvent>) {
    let (mut stage, _, _) = Stage::pair(0.75);
    let mut hold = None;
    let mut drawn = Vec::new();
    for tick in (0..120).step_by(ticks as usize) {
        match tick {
            0 | 60 => hold = Some(stage.hold(&[handshake()])),
            48 => stage.let_go(hold.expect("it's asked for")),
            _ => {}
        }
        stage.frame(ticks * TICK);
        if (tick + ticks).is_multiple_of(4) {
            drawn.push([stage.actors[0].drawn, stage.actors[1].drawn]);
        }
    }
    (drawn, stage.events)
}

#[test]
fn four_ticks_in_one_frame_give_the_contacts_of_four_frames() {
    let (one, _) = in_frames_of(1);
    for ticks in [2, 4] {
        let (many, _) = in_frames_of(ticks);
        assert_eq!(one.len(), 30);
        let differ = differ(&one, &many);
        assert!(differ < SAME, "the same weights at the same moment give the same poses: {differ} m");
    }
}

#[test]
fn a_frame_that_owes_nothing_still_moves_the_hand() {
    let (mut stage, _, _) = Stage::pair(0.75);
    stage.hold(&[handshake()]);
    stage.frame(TICK);
    let mut last = stage.hands();
    // Six frames a tick.
    for frame in 0..36 {
        stage.frame(TICK / 6);
        let now = stage.hands();
        // The first tick's weight is still to come in while the first of them are drawn.
        assert!(now < last, "frame {frame}: {now} m after {last}");
        last = now;
    }
}

#[test]
fn nobody_posed_gives_the_same_bytes_for_100_frames() {
    let run = |pause: usize| {
        let (mut stage, _, _) = Stage::pair(0.75);
        stage.hold(&[handshake()]);
        stage.frames(8);
        stage.actors.iter_mut().for_each(|actor| actor.plays = false);
        for _ in 0..pause {
            let before = [stage.actors[0].drawn, stage.actors[1].drawn];
            stage.frame(TICK);
            assert!(before == [stage.actors[0].drawn, stage.actors[1].drawn]);
            assert!(!stage.groups.groups()[0].is_drawn_anew());
        }
        stage.actors.iter_mut().for_each(|actor| actor.plays = true);
        stage.frames(20);
        [stage.actors[0].drawn, stage.actors[1].drawn]
    };
    assert!(run(0) == run(100), "and it goes on where it was");
}

/// How many of `count` frames were solved, in which nobody moves and the clocks alone go on.
fn solved_by_time_alone(stage: &mut Stage, count: usize) -> usize {
    stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    let mut solved = 0;
    for _ in 0..count {
        stage.frame(TICK);
        solved += usize::from(stage.groups.groups()[0].is_drawn_anew());
    }
    stage.actors.iter_mut().for_each(|actor| actor.is_still = false);
    solved
}

#[test]
fn a_group_at_rest_is_solved_no_more_and_a_ramp_is() {
    let (mut stage, _, _, (hold, hands)) = holding(0.75);
    let (mut other, ..) = holding(0.75);
    // The first frame still has a tick's weight to blend from.
    assert!(solved_by_time_alone(&mut stage, 50) <= 1);
    other.frames(50);
    let drawn = |stage: &Stage| [stage.actors[0].drawn, stage.actors[1].drawn];
    let differ = differ(&[drawn(&stage)], &[drawn(&other)]);
    assert!(differ < SAME, "{differ} m from what solving gives");
    // Letting go takes its ticks, each of them solved, and is told.
    stage.let_go(hold);
    let ticks = solved_by_time_alone(&mut stage, 100);
    assert!((9..60).contains(&ticks), "{ticks} frames");
    assert!(stage.happened(What::Ended(hands, Why::Asked)));
    assert!(apart(&stage.actors[0].drawn, &stage.actors[0].clip) < 0.0005);
    // One who moves is enough.
    stage.actors[1].root.translation.x += 0.01;
    assert_eq!(solved_by_time_alone(&mut stage, 5), 1);
}

#[test]
fn what_is_counted_goes_on_at_rest() {
    // A hold that nobody quite reaches is let go after as many ticks, whoever gives a pose, and as often.
    let run = |alone: bool| {
        let (mut stage, _, _) = Stage::pair(0.75);
        stage.hold(&[too_low()]);
        if alone {
            _ = solved_by_time_alone(&mut stage, 300)
        } else {
            stage.frames(300)
        }
        let is_open = |event: &&GroupEvent| matches!(event.what, What::Ended(_, Why::Open));
        stage.events.iter().filter(is_open).map(|event| event.tick).collect::<Vec<_>>()
    };
    assert!(run(true).len() > 2);
    assert_eq!(run(true), run(false));
    // And so is whoever is out of everybody's reach at once.
    let (mut stage, group, members, _) = holding(0.75);
    stage.actors[1].root.translation.x += 300.0;
    solved_by_time_alone(&mut stage, 14);
    let left = What::Left(members[1], who(1), Some(Torn::TooFar));
    assert!(!stage.happened(left) && stage.groups.seat(who(1)).is_some_and(|(of, _)| of == group));
    solved_by_time_alone(&mut stage, 4);
    assert!(stage.happened(left));
}

/// By time alone, no faster than anybody may go, and then the group is at rest.
fn goes_home(stage: &mut Stage, way: f32) {
    let solved = solved_by_time_alone(stage, 20);
    assert!(solved <= (way / Offset::MOST_WAY) as usize + 3, "{solved} solves for {way} m");
    let left = apart(&stage.actors[0].drawn, &stage.actors[0].clip);
    assert!(left < 0.0005, "{left} m");
}

#[test]
fn whoever_is_gone_is_in_nobodys_way_at_rest() {
    let off = |stage: &Stage| apart(&stage.actors[0].drawn, &stage.actors[0].clip);
    for is_told_to_go in [false, true] {
        let (mut stage, _, _) = Stage::pair(0.2);
        stage.frames(40);
        assert!(off(&stage) > 0.005, "{} m", off(&stage));
        assert!(solved_by_time_alone(&mut stage, 5) <= 1);
        if is_told_to_go {
            stage.leave(1);
        } else {
            stage.groups.tear(who(1), Torn::Gone);
        }
        let way = off(&stage);
        goes_home(&mut stage, way);
    }
    // Whom the group itself takes out, in the middle of a solve that still had them.
    type Lose = fn(&mut Actor);
    let ways: [(Torn, Lose); 3] = [
        (Torn::TooFar, |actor| actor.root.translation.x = 300.0),
        (Torn::Unread, |actor| actor.root.translation.x = f32::NAN),
        (Torn::Unread, |actor| actor.clip = unreadable()),
    ];
    for (why, lose) in ways {
        let (mut stage, _, members) = Stage::pair(0.2);
        stage.frames(5);
        lose(&mut stage.actors[1]);
        stage.actors[0].is_still = true;
        let left = What::Left(members[1], who(1), Some(why));
        stage.until("lost", |stage| stage.happened(left));
        assert!(off(&stage) > 0.005, "{why:?}: {} m", off(&stage));
        let way = off(&stage);
        goes_home(&mut stage, way);
    }
}

#[test]
fn a_ghosts_soles_are_free_in_the_next_frame() {
    let (mut stage, ..) = holding(0.75);
    solved_by_time_alone(&mut stage, 5);
    stage.groups.tear(who(1), Torn::Forced);
    stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    // No tick is owed yet, so nobody has begun to let go.
    stage.frame(TICK / 4);
    assert!(stage.groups.groups()[0].is_drawn_anew());
}

/// Nothing can become of them until they give another pose.
#[test]
fn whoever_gives_nothing_to_go_by_lets_the_others_rest() {
    let late = |plays: bool, clip: Pose| {
        let (mut stage, group, _, _) = holding(0.75);
        stage.actors.push(Actor {
            who: who(2),
            root: root(1.5, 0.4, 0.0),
            plays,
            clip,
            ..stage.actors[0].clone()
        });
        stage.join(group, 2);
        stage
    };
    let mut unread = holding(0.75).0;
    unread.actors[1].clip = unreadable();
    let all = [
        ("never gave a pose", late(false, standing(1.0))),
        ("is new and can't be read", late(true, unreadable())),
        ("gave one that can't be read", unread),
    ];
    for (what, mut stage) in all {
        stage.frame(TICK);
        let solved = solved_by_time_alone(&mut stage, 50);
        assert!(solved <= 1, "one who {what}: {solved} solves");
        assert!(stage.hands() < HELD, "one who {what}");
    }
}

#[test]
fn a_place_that_is_no_number_moves_nobody_in_a_pause() {
    let mut stage = holding(0.75).0;
    stage.actors[1].root.translation.x = f32::NAN;
    stage.frame(TICK);
    stage.actors.iter_mut().for_each(|actor| actor.plays = false);
    for _ in 0..20 {
        stage.frame(TICK);
        assert!(!stage.groups.groups()[0].is_drawn_anew(), "nothing runs");
    }
}

#[test]
fn a_member_without_a_pose_goes_along() {
    // One sways and is held by the other, whose clip stands still, whether or not they say so each frame.
    let run = |plays: bool| {
        let mut stage = holding(0.75).0;
        stage.actors[0].plays = plays;
        let mut drawn = Vec::new();
        for step in 0..60 {
            stage.actors[1].root = root(0.03 * sapphire_math::det::sin(step as f32 * 0.2), 0.75, PI);
            stage.frame(TICK);
            assert!(stage.groups.groups()[0].is_drawn_anew(), "they're to be drawn as well");
            assert!(stage.hands() < HELD, "{} m", stage.hands());
            drawn.push([stage.actors[0].drawn, stage.actors[1].drawn]);
        }
        drawn
    };
    let without = run(false);
    assert!(without == run(true));
    assert!(apart(&without[0][0], &without[8][0]) > 0.005, "their arm follows");
}

#[test]
fn a_group_at_rest_still_says_how_its_members_are_drawn() {
    let (mut stage, _, members, _) = holding(0.75);
    solved_by_time_alone(&mut stage, 5);
    let group = &stage.groups.groups()[0];
    assert!(!group.is_drawn_anew());
    for (member, actor) in members.iter().zip([0, 1]) {
        assert!(group.drawn(*member) == Some(&stage.actors[actor].drawn));
    }
    // Whoever is out is no longer the group's to draw, and their partner is.
    stage.groups.tear(who(1), Torn::Forced);
    let group = &stage.groups.groups()[0];
    assert!(group.drawn(members[0]).is_some() && group.drawn(members[1]).is_none());
}

#[test]
fn whoever_never_gave_a_pose_has_none_to_be_drawn() {
    let (mut stage, group, _, _) = holding(0.75);
    let late = Actor { who: who(2), root: root(1.5, 0.4, 0.0), plays: false, ..stage.actors[0].clone() };
    stage.actors.push(late);
    let member = stage.join(group, 2);
    stage.frames(3);
    assert!(
        stage.groups.groups()[0].drawn(member).is_none(),
        "the others were solved, and there's nothing of them"
    );
    stage.actors[2].plays = true;
    stage.frame(TICK);
    assert!(stage.groups.groups()[0].drawn(member).is_some());
}

/// How far each right palm of a pair goes in each of `frames` ticks from when a handshake is asked for. Before the tick with
/// that number `disturb` is called, the first being 1.
fn palms(frames: usize, mut disturb: impl FnMut(&mut Stage, usize)) -> Vec<[f32; 2]> {
    let (mut stage, _, _) = Stage::pair(0.75);
    stage.hold(&[handshake()]);
    let palms = |stage: &Stage| [0, 1].map(|one| stage.at(one, "palm_r").point);
    let step = |tick| {
        disturb(&mut stage, tick);
        let was = palms(&stage);
        stage.frame(TICK);
        let now = palms(&stage);
        [now[0].distance(was[0]), now[1].distance(was[1])]
    };
    (1..=frames).map(step).collect()
}

#[test]
fn no_hand_jumps_when_a_partner_has_no_pose_for_a_frame() {
    let calm = palms(50, |_, _| ());
    // Not on the way in, nor once it's held.
    for at in [1, 3, 6, 12, 18, 40] {
        for one in [0, 1] {
            assert!(calm == palms(50, |stage, tick| stage.actors[one].plays = tick != at), "none at {at}");
            let cant_be_read = |stage: &mut Stage, tick| {
                stage.actors[one].clip = if tick == at { unreadable() } else { standing(1.0) };
            };
            assert!(calm == palms(50, cant_be_read), "unreadable at {at}");
        }
    }
    // Drawn every other frame, all the way.
    for odd in [0, 1] {
        assert!(calm == palms(50, |stage, tick| stage.actors[1].plays = tick % 2 == odd));
    }
}

#[test]
fn whoever_walks_without_a_new_pose_is_where_they_walk() {
    // A slow walk and a run, in metres a second.
    for speed in [1.5, 5.0] {
        let walk = |stage: &mut Stage| {
            stage.actors.iter_mut().for_each(|actor| actor.root.translation.x += speed / 60.0);
        };
        let calm = palms(50, |stage, _| walk(stage));
        for at in [6, 12, 40] {
            let missed = palms(50, |stage, tick| {
                walk(stage);
                stage.actors[1].plays = tick != at;
            });
            assert!(calm == missed, "none at {at}, at {speed} m/s");
            let cant_be_read = palms(50, |stage, tick| {
                walk(stage);
                stage.actors[1].clip = if tick == at { unreadable() } else { standing(1.0) };
            });
            assert!(calm == cant_be_read, "unreadable at {at}, at {speed} m/s");
        }
        // One of them only moves, and nobody has a new pose.
        let (mut stage, _, _, _) = holding(0.75);
        stage.actors.iter_mut().for_each(|actor| actor.plays = false);
        for step in 0..5 {
            stage.actors[1].root.translation.x += 0.01;
            stage.frame(TICK);
            assert!(stage.hands() < HELD, "step {step}: {} m", stage.hands());
        }
    }
}

#[test]
fn a_hold_comes_in_by_time_alone() {
    // Both are drawn in steps, and between two of them their clocks go on.
    let (mut stage, _, members) = Stage::pair(0.75);
    stage.hold(&[handshake()]);
    let Stage { groups, work, actors, .. } = &mut stage;
    for _ in 0..40 {
        groups.settle(TICK, |_, _| ());
        for group in groups.groups() {
            for (member, actor) in members.into_iter().zip(&*actors) {
                group.pose(member, actor.root, None, TICK);
            }
            group.solve(work);
            read(group, actors);
        }
        groups.close();
    }
    assert!(stage.hands() < HELD, "{} m", stage.hands());
}

#[test]
fn a_place_that_is_none_counts_without_a_new_pose_too() {
    let nowhere = Frame { translation: Vec3::NAN, ..Frame::IDENTITY };
    for (place, why) in [(nowhere, Torn::Unread), (root(300.0, 0.0, 0.0), Torn::TooFar)] {
        let (mut stage, _, members, _) = three();
        let first = stage.frames_so_far();
        stage.actors[1].plays = false;
        stage.actors[1].root = place;
        stage.frames(20);
        assert_eq!(stage.when(What::Left(members[1], who(1), Some(why))), [first + 16]);
    }
}

#[test]
fn nothing_is_met_with_who_has_left() {
    let is_in_order = |stage: &Stage, member, hands: ContactKey, why| {
        let place = |what| stage.events.iter().position(|event| event.what == what);
        let left = place(What::Left(member, who(1), Some(why))).expect("torn out");
        assert!(left < place(What::Ended(hands, Why::Torn)).expect("over"));
        let met = place(What::Met(hands));
        assert!(met.is_none_or(|met| met < left), "{:?}", stage.events);
        met.map(|met| stage.events[left].tick - stage.events[met].tick)
    };
    // By the group itself, at each tick about the one at which the hold is met.
    let by_itself = |unread_from: i32| {
        let (mut stage, _, members) = Stage::pair(0.75);
        let (_, hands) = stage.take(&[handshake()]);
        for tick in 1..50 {
            stage.actors[1].clip = if tick < unread_from { standing(1.0) } else { unreadable() };
            stage.frame(TICK);
        }
        is_in_order(&stage, members[1], hands, Torn::Unread)
    };
    let after: Vec<_> = (1..14).map(by_itself).collect();
    assert!(after.contains(&None), "torn out before it's met");
    assert!(after.contains(&Some(0)), "and what's met in that very tick is told: {after:?}");
    // Or when they're told to, with a frame after it that owes no tick yet.
    let told_to = |at: usize| {
        let (mut stage, _, members) = Stage::pair(0.75);
        let (_, hands) = stage.take(&[handshake()]);
        stage.frames(at);
        stage.frame(TICK / 2);
        stage.groups.tear(who(1), Torn::Gone);
        stage.frame(TICK / 4);
        stage.frame(TICK / 4 - 1);
        stage.frames(30);
        is_in_order(&stage, members[1], hands, Torn::Gone)
    };
    let after: Vec<_> = (15..30).map(told_to).collect();
    assert!(after.contains(&None) && after.contains(&Some(1)), "{after:?}");
}

#[test]
fn no_hand_jumps_when_a_partner_is_torn_out() {
    let most = |palms: &[[f32; 2]]| palms.iter().map(|both| both[0]).fold(0.0, f32::max);
    let calm = most(&palms(60, |_, _| ()));
    for at in [1, 3, 6, 12, 18, 40] {
        for why in [Torn::Forced, Torn::Gone] {
            let torn = palms(60, |stage, tick| {
                if tick == at {
                    stage.groups.tear(who(1), why);
                }
            });
            let most = most(&torn);
            assert!(most < calm + 0.005, "torn out at {at}: {most} m in a tick, and {calm} otherwise");
        }
    }
}

/// How many ticks the first two take to let go once nobody asks for the contact any more, and how far its ends were apart.
fn lets_go_over(far: f32, contact: HoldContact) -> (u64, f32) {
    let (mut stage, _, _) = Stage::pair(far);
    let ends = [contact.from, contact.to].map(|(one, on)| (one, sapphire_body::ANCHORS[on.index()]));
    let way = stage.gap(ends[0], ends[1]);
    let (hold, key) = stage.take(&[contact]);
    stage.frames(130);
    assert!(stage.is_held(hold));
    let first = stage.frames_so_far();
    stage.let_go(hold);
    let ended = What::Ended(key, Why::Asked);
    stage.until("ended", |stage| stage.happened(ended));
    (stage.when(ended)[0] + 1 - first, way)
}

#[test]
fn a_ramp_is_as_long_as_its_way() {
    let expected = |way: f32| (1.4 * way / 0.025).ceil() as u64;
    // Each hand goes half the way.
    let (ticks, way) = lets_go_over(0.75, handshake());
    assert!(way > 0.4 && ticks == expected(way / 2.0), "{ticks} ticks for {way} m");
    // A hand goes all of it to a shoulder.
    let shoulder = |ticks| grip((0, "palm_r"), (1, "shoulder_top_l"), ticks);
    let (ticks, way) = lets_go_over(0.5, shoulder(0));
    assert!(ticks == expected(way), "{ticks} ticks for {way} m");
    // Asked for more slowly, it takes that long.
    assert_eq!(lets_go_over(0.5, shoulder(100)).0, 100);
}

/// Two side by side, whose hands are 0.15 m apart.
fn beside() -> Stage {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.7, 0.0, 0.0)]);
    stage.together(&[0, 1]);
    stage.frame(TICK);
    stage
}

/// `first` is held, and `next` takes its place, once that's let go of or without. How far `hand` of the second member goes in
/// a tick at most meanwhile, and how many ticks it takes until the first is over.
fn makes_way(
    mut stage: Stage,
    hand: &str,
    per_frame: u64,
    [first, next]: [HoldContact; 2],
    is_let_go: bool,
) -> (f32, u64) {
    let (hold, key) = stage.take(&[first]);
    stage.frames(79);
    assert!(stage.is_held(hold));
    let began = stage.frames_so_far();
    if is_let_go {
        stage.let_go(hold);
    }
    stage.hold(&[next]);
    let ended = What::Ended(key, if is_let_go { Why::Asked } else { Why::GaveWay });
    let mut most = 0.0_f32;
    while !stage.happened(ended) {
        let was = stage.at(1, hand).point;
        stage.frame(per_frame * TICK);
        most = most.max(stage.at(1, hand).point.distance(was) / per_frame as f32);
        assert!(stage.frames_so_far() < began + 200, "{:?}", stage.events);
    }
    (most, stage.when(ended)[0] + 1 - began)
}

#[test]
fn a_newcomer_hurries_no_hand_past_25_mm_a_tick() {
    let elsewhere = grip((0, "palm_r"), (0, "thigh_front_r"), 0);
    let ramp = (1.4 * Stage::pair(0.75).0.hands() / 2.0 / 0.025).ceil() as u64;
    for is_let_go in [true, false] {
        for per_frame in [1, 2, 4] {
            for first in [handshake(), HoldContact { goes: 60, ..handshake() }] {
                let stage = Stage::pair(0.75).0;
                let (most, ticks) = makes_way(stage, "palm_r", per_frame, [first, elsewhere], is_let_go);
                assert!(most < 0.025, "{most} m a tick");
                assert_eq!(ticks, ramp, "as many as the hands need, in frames of {per_frame}");
            }
        }
        // Side by side their hands have hardly any way, and the newcomer has a longer one. That says how soon it's over,
        // however slowly it was to let go.
        let hands = HoldContact { goes: 60, ..grip((0, "palm_l"), (1, "palm_r"), 0) };
        let elsewhere = grip((0, "palm_l"), (0, "thigh_front_l"), 0);
        let (most, ticks) = makes_way(beside(), "palm_r", 1, [hands, elsewhere], is_let_go);
        assert!(most < 0.025, "{most} m a tick");
        let way = beside().gap((0, "palm_l"), (0, "thigh_front_l"));
        assert_eq!(ticks, (1.4 * way / 0.025).ceil() as u64);
    }
}

#[test]
fn a_newcomer_starts_the_same_in_frames_of_one_and_of_four_ticks() {
    // The old one goes in the middle of a frame of four, and the newcomer begins there.
    let run = |per_frame: u64| {
        let (mut stage, _, _) = Stage::pair(0.75);
        let mut drawn = Vec::new();
        for tick in (0..120).step_by(per_frame as usize) {
            match tick {
                0 => _ = stage.hold(&[handshake()]),
                40 => _ = stage.hold(&[grip((0, "palm_r"), (0, "thigh_front_r"), 0)]),
                _ => {}
            }
            stage.frame(per_frame * TICK);
            if (tick + per_frame).is_multiple_of(4) {
                drawn.push([stage.actors[0].drawn, stage.actors[1].drawn]);
            }
        }
        drawn
    };
    let one = run(1);
    for other in [run(2), run(4)] {
        // The arm swings over to the thigh as fast as it may, and in frames of four it's a frame behind in that.
        let apart: Vec<_> = one.iter().zip(&other).map(|(one, other)| differ(&[*one], &[*other])).collect();
        let differ = apart.iter().filter(|&&apart| apart > 0.002).count();
        assert!(
            differ <= 4 && apart.iter().all(|&apart| apart < 0.06),
            "{differ} of {} frames: {apart:?}",
            one.len()
        );
        assert!(apart[29] < 0.002);
    }
}

#[test]
fn a_second_hold_right_after_the_first_turns_the_hand_round() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    let first = stage.hold(&[handshake()]);
    stage.until_held(first);
    let seats = [0, 1].map(|one| stage.groups.seat(who(one)));
    stage.let_go(first);
    stage.frames(10);
    let half_way = stage.hands();
    assert!(half_way > 0.05, "{half_way}");
    let second = stage.hold(&[handshake()]);
    assert_ne!(first, second);
    assert_eq!([0, 1].map(|one| stage.groups.seat(who(one))), seats, "they were still in");
    // What's drawn is a tick behind the contacts, so the first of these still goes the old way.
    stage.frames(4);
    assert!(stage.hands() < half_way, "from where it is, not from the clip");
    stage.until_held(second);
    assert!(stage.hands() < HELD);
}

#[test]
fn a_hold_that_goes_on_as_another_never_loosens() {
    let (mut stage, _, _, (hold, hands)) = holding(0.75);
    let held = stage.actors[0].drawn;
    stage.let_go(hold);
    let (other, others) = stage.take(&[handshake()]);
    assert_ne!(hands, others);
    // Three frames a tick, so that some are drawn between the tick it's one's and the tick it's the other's.
    for _ in 0..12 {
        stage.frame(TICK / 3);
        assert!(apart(&stage.actors[0].drawn, &held) < 1e-4);
    }
    assert!(stage.happened(What::Ended(hands, Why::Asked)) && stage.is_held(other));
}

/// The first's right hand, to somebody's shoulder.
fn to_shoulder(whose: usize) -> HoldContact {
    grip((0, "palm_r"), (whose, "shoulder_top_l"), 0)
}

#[test]
fn the_newer_hold_has_the_hand_whatever_is_required() {
    // What each does without, and who asks for the older and the newer.
    let game_goes_first = [(Source::Runtime, Source::Runtime), (Source::Authored, Source::Runtime)];
    for (older_by, newer_by) in [(Source::Authored, Source::Authored)].into_iter().chain(game_goes_first) {
        for [older_needs, newer_needs] in [[true, true], [true, false], [false, true], [false, false]] {
            let mut stage = Stage::pair(0.75).0;
            // Each has another contact, a hand's own, so that the one for the right hand needn't be required.
            let own = |whose| HoldContact {
                kind: ContactKind::Touch,
                slide: 0.3,
                ..grip((whose, "hand_back_l"), (whose, "fingertips_l"), 0)
            };
            let hands = [HoldContact { required: older_needs, ..handshake() }, own(0)];
            let older = stage.hold_by(older_by, &hands).expect("a hold");
            stage.until_held(older);
            stage.frames(30);
            assert!(stage.hands() < HELD);
            let elsewhere = HoldContact { required: newer_needs, ..to_shoulder(1) };
            let newer = stage.hold_by(newer_by, &[elsewhere, own(1)]).expect("a hold");
            stage.frames(80);
            let what = format!("{older_by:?}, {newer_by:?}, {older_needs}, {newer_needs}");
            assert!(stage.gap((0, "palm_r"), (1, "shoulder_top_l")) < HELD, "{what}");
            assert!(stage.is_held(newer), "{what}");
            assert_eq!(stage.is_held(older), !older_needs, "{what}: {:?}", stage.news);
        }
    }
    // What a scene asks for later doesn't take a hand from the game.
    let mut stage = Stage::pair(0.75).0;
    let game = stage.hold_by(Source::Runtime, &[handshake()]).expect("a hold");
    stage.until_held(game);
    let scene = stage.hold(&[to_shoulder(1)]);
    stage.frames(60);
    assert!(stage.is_held(game) && stage.hands() < HELD);
    assert_eq!(stage.told(scene, HoldNews::Waits).len(), 1);
}

/// Its hand is taken for so many ticks. In frames of one tick and of four it comes back the same.
#[test]
fn an_older_hold_says_that_it_waits_and_comes_back() {
    for ticks in [4, 40] {
        let run = |per_frame: u64| {
            let mut stage = Stage::pair(0.75).0;
            let (older, hands) = stage.take(&[handshake()]);
            let mut newer = None;
            let mut drawn = Vec::new();
            for tick in (0..200).step_by(per_frame as usize) {
                if tick == 40 {
                    newer = Some(stage.hold_by(Source::Runtime, &[to_shoulder(1)]).expect("a hold"));
                } else if tick == 40 + ticks {
                    stage.let_go(newer.expect("it's asked for"));
                }
                stage.frame(per_frame * TICK);
                if (tick + per_frame).is_multiple_of(4) {
                    drawn.push([stage.actors[0].drawn, stage.actors[1].drawn]);
                }
            }
            let opened = stage.told(older, HoldNews::Opened);
            assert_eq!(opened, [41], "in the tick that gives the hand away");
            assert_eq!(stage.told(older, HoldNews::Begun).len(), 2, "{:?}", stage.news);
            assert!(stage.told(older, HoldNews::Waits).is_empty(), "it was held, and that says it");
            assert_eq!(stage.when(What::Ended(hands, Why::GaveWay)).len(), 1);
            assert!(stage.hands() < HELD, "{} m", stage.hands());
            drawn
        };
        let (one, four) = (run(1), run(4));
        // Once both have come to rest.
        let differ = differ(&one[40..], &four[40..]);
        assert!(differ < SAME, "{differ} m");
    }
}

#[test]
fn a_required_contact_that_opens_takes_the_others_along_and_all_come_back() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.2, -0.5, 0.0)]);
    let (hold, _) = stage.take(&[handshake(), grip((2, "palm_l"), (0, "shoulder_top_l"), 0)]);
    stage.until_held(hold);
    stage.frames(10);
    let shoulder = |stage: &Stage| stage.gap((2, "palm_l"), (0, "shoulder_top_l"));
    assert!(shoulder(&stage) < HELD);
    let way = stage.actors[1].root.translation;
    stage.actors[1].root.translation.z += 2.25;
    stage.until("open", |stage| !stage.is_held(hold));
    stage.frames(15);
    // Nobody walked away from this one.
    assert!(shoulder(&stage) > 0.05, "{} m", shoulder(&stage));
    stage.actors[1].root.translation = way;
    stage.until_held(hold);
    stage.frames(5);
    assert!(stage.hands() < HELD && shoulder(&stage) < HELD);
    assert_eq!(stage.said(hold), [HoldNews::Begun, HoldNews::Opened, HoldNews::Begun]);
}

#[test]
fn after_a_stumble_of_18_ticks_the_hands_find_each_other() {
    let (mut stage, _, _, (hold, _)) = holding(0.75);
    stage.actors[1].root.translation.z += 2.25;
    stage.frames(18);
    stage.actors[1].root.translation.z -= 2.25;
    let took = stage.until("back", |stage| stage.is_held(hold) && stage.hands() < HELD);
    assert!(took < 80, "{took} ticks");
    assert!(stage.told(hold, HoldNews::Opened).len() == 1);
}

/// At which ticks a hold's first contact began, and at which it was let go of for being open. Whoever it's on takes a step to
/// and fro meanwhile, if they do that.
fn tries_of(stage: &mut Stage, hold: HoldKey, count: usize, steps: bool) -> Vec<[u64; 2]> {
    let number = stage.key(hold).contact;
    let (mut tries, mut is_on) = (Vec::new(), false);
    for frame in 0..count {
        if steps && frame % 20 == 0 {
            stage.actors[1].root.translation.x = 0.12 - stage.actors[1].root.translation.x;
        }
        stage.frame(TICK);
        let group = &stage.groups.groups()[0];
        let tick = group.clock.tick();
        let now = group.contacts.rows().iter().any(|row| row.key().contact == number && !row.is_leaving());
        match (is_on, now) {
            // It began with the last tick that has run. It's let go of after a frame, for the next.
            (false, true) => tries.push([tick - 1, 0]),
            (true, false) => tries.last_mut().expect("it began")[1] = tick,
            _ => {}
        }
        is_on = now;
    }
    tries.retain(|[_, to]| *to > 0);
    tries
}

#[test]
fn an_open_hold_tries_after_6_6_12_24_and_48_ticks() {
    let (mut stage, _, _) = Stage::pair(0.75);
    let hold = stage.hold(&[too_low()]);
    // Without the steps it wouldn't be tried again after the longest.
    let tries = tries_of(&mut stage, hold, 800, true);
    let waits: Vec<_> = tries.windows(2).map(|two| two[1][0] - two[0][1]).collect();
    assert!(waits.starts_with(&[6, 6, 12, 24, 48]), "{tries:?}");
    assert_eq!(stage.told(hold, HoldNews::Waits).len(), 1, "that's said once");
}

#[test]
fn whoever_stands_still_isnt_tried_again_at_48() {
    let (mut stage, _, _) = Stage::pair(0.75);
    let hold = stage.hold(&[too_low()]);
    let tries = tries_of(&mut stage, hold, 800, false);
    assert_eq!(tries.len(), 5, "{tries:?}");
    // A step of 5 cm isn't worth one, and one of 12 cm is.
    stage.actors[1].root.translation.x += 0.05;
    assert!(tries_of(&mut stage, hold, 200, false).is_empty());
    stage.actors[1].root.translation.x += 0.07;
    assert_eq!(tries_of(&mut stage, hold, 400, false).len(), 1);
}

/// A clip that moves somebody's foot has the hand tried again that's to go there, if they stand still, and nothing else.
#[test]
fn what_a_clip_moves_is_tried_again_at_48() {
    let low = grip((0, "palm_l"), (1, "ball_l"), 0);
    let can_do_without = |contact| HoldContact { required: false, ..contact };
    // It's the one that the hold can do without, and then the other is.
    for contacts in [[can_do_without(low), handshake()], [low, can_do_without(handshake())]] {
        let (mut stage, _, _) = Stage::pair(0.75);
        let hold = stage.hold(&contacts);
        assert_eq!(tries_of(&mut stage, hold, 800, false).len(), 5);
        for (segment, tries) in [(SegmentId::RightUpperArm, 0), (SegmentId::LeftThigh, 1)] {
            people::turn(&mut stage.actors[1].clip, segment, Vec3::X, 0.4);
            assert_eq!(tries_of(&mut stage, hold, 400, false).len(), tries, "{contacts:?}, {segment:?}");
        }
    }
}

/// They have nobody who could move, and their own clip does.
#[test]
fn what_somebody_does_with_themselves_is_tried_again_at_48() {
    let (mut stage, _, _) = Stage::pair(0.75);
    let hold = stage.hold(&[grip((0, "palm_r"), (0, "ball_r"), 0)]);
    let tries = tries_of(&mut stage, hold, 800, false);
    assert!(tries.len() > 6, "{tries:?}");
}

/// The older one would only lose the hand again.
#[test]
fn an_open_hold_keeps_its_hands_from_an_older_one() {
    let (mut stage, _, _) = Stage::pair(0.75);
    // It has another hand as well, and doesn't come with that alone.
    let older = stage.hold(&[handshake(), grip((1, "palm_l"), (0, "shoulder_top_r"), 0)]);
    stage.until_held(older);
    let newer = stage.hold(&[too_low()]);
    stage.until("open", |stage| !stage.told(newer, HoldNews::Waits).is_empty());
    let newers = stage.key(newer).contact;
    let mut open = 0;
    loop {
        stage.frame(TICK);
        let rows = stage.groups.groups()[0].contacts.rows();
        let on: Vec<_> = rows.iter().filter(|row| !row.is_leaving()).map(|row| row.key().contact).collect();
        if on.len() == 2 {
            break;
        }
        assert!(on.is_empty() || on == [newers], "{on:?}");
        open = if on.is_empty() { open + 1 } else { 0 };
        assert!(open < 100, "nobody has it");
    }
    assert!(open >= 48, "after {open} ticks, and the newer one would have had it again");
    assert_eq!(stage.told(older, HoldNews::Begun).len(), 1);
    // That's at rest for good now.
    stage.until_held(older);
    stage.frames(100);
    assert!(stage.is_held(older) && stage.hands() < HELD);
}

#[test]
fn a_hold_out_of_reach_isnt_tried_and_gives_its_hands_back() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.0, -3.0, 0.0)]);
    stage.together(&[0, 1, 2]);
    let older = stage.hold(&[handshake()]);
    stage.until_held(older);
    let newer = stage.hold(&[grip((0, "palm_r"), (2, "sternum"), 0)]);
    for _ in 0..200 {
        stage.frame(TICK);
        assert!(stage.is_held(older) && stage.hands() < HELD, "{} m", stage.hands());
    }
    assert_eq!(stage.told(newer, HoldNews::Waits).len(), 1);
    // They come, and it has the hand at once.
    stage.actors[2].root = root(0.3, 0.5, PI);
    stage.until_held(newer);
    assert!(!stage.is_held(older));
}

/// Somebody is too far off for what a hold can do without. It's held all the same, and that hand stays where it is until
/// they come.
#[test]
fn what_a_hold_can_do_without_isnt_tried_out_of_reach() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.0, -3.0, 0.0)]);
    let left = HoldContact { required: false, ..grip((0, "palm_l"), (2, "sternum"), 0) };
    let hold = stage.hold(&[handshake(), left]);
    let begun =
        |stage: &mut Stage| stage.groups.groups().first().map_or(0, |group| group.contacts.rows().len());
    stage.until_held(hold);
    for _ in 0..60 {
        stage.frame(TICK);
        assert_eq!(begun(&mut stage), 1);
    }
    stage.actors[2].root = root(0.3, 0.5, PI);
    stage.frames(80);
    assert!(stage.is_held(hold) && stage.gap((0, "palm_l"), (2, "sternum")) < HELD);
}

/// It's held at last after many tries. When it opens the first wait is the shortest again.
#[test]
fn what_was_held_is_soon_tried_again_however_often_it_had_failed() {
    let (mut stage, _, _) = Stage::pair(0.75);
    let hold = stage.hold(&[handshake()]);
    let steps = |stage: &mut Stage, by: f32| stage.actors[1].root.translation.z += by;
    for _ in 0..6 {
        stage.frames(5);
        steps(&mut stage, 2.25);
        stage.frames(50);
        steps(&mut stage, -2.25);
    }
    assert!(!stage.said(hold).contains(&HoldNews::Begun));
    stage.until_held(hold);
    steps(&mut stage, 2.25);
    stage.until("open", |stage| !stage.is_held(hold));
    steps(&mut stage, -2.25);
    assert_eq!(stage.said(hold), [HoldNews::Waits, HoldNews::Begun, HoldNews::Opened]);
    let took = stage.until_held(hold);
    assert!(took < 48, "{took} ticks");
}

/// Each needs a hand that another has. The newest takes its two, the one in the middle can't have both, and the oldest gets
/// the hand which that would have had.
#[test]
fn three_holds_on_two_hands_leave_none_free() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.5, PI)]);
    let [right, left] = [("palm_r", "shoulder_top_l"), ("palm_l", "shoulder_top_r")]
        .map(|(hand, on)| grip((0, hand), (1, on), 0));
    let oldest = stage.hold(&[left]);
    let middle = stage.hold(&[
        HoldContact { to: (1, named("upper_arm_r")), ..left },
        HoldContact { to: (1, named("upper_arm_l")), ..right },
    ]);
    let newest = stage.hold(&[right]);
    stage.frames(100);
    assert_eq!([oldest, middle, newest].map(|hold| stage.is_held(hold)), [true, false, true]);
    assert_eq!(stage.told(middle, HoldNews::Waits).len(), 1);
    stage.let_go(newest);
    stage.until_held(middle);
    assert!(!stage.is_held(oldest));
}

#[test]
fn every_hold_ends_exactly_once() {
    type End = fn(&mut Stage, HoldKey);
    let let_go: End = |stage, hold| stage.let_go(hold);
    let tear: End = |stage, _| stage.groups.tear(who(1), Torn::Fell);
    for (end, how) in [(let_go, Ending::LetGo), (tear, Ending::Left)] {
        // Before a frame has gone by, on its way, held, and while it waits.
        for (far, after) in [(0.75, 0), (0.75, 5), (0.75, 60), (3.0, 60)] {
            let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, far, PI)]);
            let hold = stage.hold(&[handshake()]);
            stage.frames(after);
            end(&mut stage, hold);
            assert!(!stage.groups.let_go(hold), "it's over");
            let ends = |stage: &Stage| {
                stage.news.iter().filter(|event| matches!(event.what, HoldNews::Ended(_))).count()
            };
            stage.frames(1);
            assert_eq!(ends(&stage), 1, "with that frame, and not once the hands are home");
            stage.frames(300);
            let ends = ends(&stage);
            assert_eq!((ends, stage.told(hold, HoldNews::Ended(how)).len()), (1, 1), "{far} m, {after}");
            assert!(stage.groups.groups().is_empty(), "{far} m, {after}");
        }
    }
}

#[test]
fn a_third_joins_the_group_that_one_of_them_is_in() {
    let (mut stage, group, members, (hold, _)) = holding(0.75);
    stage.actors.push(Actor { who: who(2), root: root(0.2, -0.5, 0.0), ..stage.actors[0].clone() });
    let third = stage.hold(&[grip((2, "palm_l"), (0, "shoulder_top_l"), 0)]);
    assert_eq!(third.group, group);
    assert_eq!(stage.groups.seat(who(0)), Some((group, members[0])));
    stage.until_held(third);
    assert!(stage.is_held(hold) && stage.hands() < HELD);
}

#[test]
fn people_of_two_groups_are_told_not_now() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (1.0, 0.0, 0.0), (1.0, 0.75, PI)]);
    let pairs = [[0, 1], [2, 3]].map(|[a, b]| stage.hold(&[grip((a, "palm_r"), (b, "palm_r"), 0)]));
    let between = [grip((0, "palm_l"), (2, "shoulder_top_r"), 0)];
    assert_eq!(stage.hold_by(Source::Runtime, &between), Err(NoHold::TwoGroups));
    // Once one of them is out of theirs it can be had.
    stage.let_go(pairs[1]);
    stage.until("out", |stage| stage.groups.seat(who(2)).is_none());
    let hold = stage.hold_by(Source::Runtime, &between).expect("they're in one");
    assert_eq!(hold.group, pairs[0].group);
}

#[test]
fn a_hold_without_room_waits_and_comes_back() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)]);
    let caps = Caps { size: GroupSize::Four, ..CAPS };
    (stage.groups, stage.work) = (Groups::new(1, caps), Work::new(caps.size));
    stage.together(&[0, 1]);
    // Each takes all the room there is.
    let older = stage.hold(&super::feathers(0));
    stage.until_held(older);
    let newer = stage.hold(&super::feathers(1));
    stage.until_held(newer);
    assert_eq!(stage.told(older, HoldNews::Opened).len(), 1);
    stage.let_go(newer);
    stage.until_held(older);
}

/// Out it goes until it's as far as it gets, stays for 15 ticks, and comes back.
#[test]
fn an_open_hold_is_let_go_after_15_ticks_at_15_30_60_and_144() {
    let opens_at = |span: u64, contact: HoldContact| {
        let (mut stage, _, _) = Stage::pair(0.75);
        let ends = [contact.from, contact.to].map(|(one, on)| (one, sapphire_body::ANCHORS[on.index()]));
        let way = stage.gap(ends[0], ends[1]);
        let hold = stage.hold(&[contact]);
        while stage.told(hold, HoldNews::Waits).is_empty() {
            assert!(stage.frames_so_far() < 1000);
            stage.frame(span);
        }
        (stage.told(hold, HoldNews::Waits)[0], way)
    };
    for contact in [too_low(), HoldContact { to: (1, named("heel_r")), ..too_low() }] {
        let (sixty, way) = opens_at(TICK, contact);
        // In from tick 1. The first frame that shows it full is after the tick that follows its last, and then the hand is
        // still on its way for a few: an arm that gives easily is stretched for longer.
        let ramp = (1.4 * way / 0.025).ceil() as u64;
        assert!((0..=6).contains(&(sixty - (1 + ramp + 1 + 15))), "{sixty}, {ramp}");
        for span in [4 * TICK, 2 * TICK, (TICK * 60).div_ceil(144)] {
            let (at, _) = opens_at(span, contact);
            // A frame of four ticks can see it three late, and its end as well.
            assert!((sixty..=sixty + 6).contains(&at), "tick {at} against {sixty}");
        }
    }
}

/// Two who hold hands come to stand in each other and in two more, which no solve can put right.
#[test]
fn fifteen_ticks_deep_let_go() {
    let places = [(0.0, 0.0, 0.0), (0.0, 0.75, PI), (1.0, 0.0, 0.0), (1.0, 0.75, PI)];
    let mut stage = Stage::new(&places);
    stage.together(&[0, 1, 2, 3]);
    stage.frame(TICK);
    let (hold, hands) = stage.take(&[handshake()]);
    stage.until_held(hold);
    stage.frames(20);
    let from = stage.frames_so_far();
    for (number, actor) in stage.actors.iter_mut().enumerate() {
        actor.root = root(0.0, 0.01 * number as f32, 0.0);
    }
    let ended = What::Ended(hands, Why::Deep);
    stage.until("over", |stage| stage.happened(ended));
    let ticks = stage.when(ended)[0] - from;
    assert!((15..15 + 112).contains(&ticks), "after {ticks}");
    assert_eq!(stage.told(hold, HoldNews::Opened).len(), 1, "it's said once: {:?}", stage.news);
    // Whoever is worst off is new again and waits. The two are out of each other then, and hold hands again.
    stage.frames(60);
    assert!(stage.events.iter().any(|event| matches!(event.what, What::Waits(_))), "{:?}", stage.events);
    // They step apart, and it's as if it were the first time.
    for (actor, (x, z, yaw)) in stage.actors.iter_mut().zip(places) {
        actor.root = root(x, z, yaw);
    }
    stage.frames(120);
    assert!(stage.is_held(hold) && stage.hands() < 0.005, "{} m", stage.hands());
}

/// A hand that can't get to its place pulls on all that its body holds. It's let go, and the others stay: here it's one
/// that the hold can do without, so nobody is told either. It's tried again by itself.
#[test]
fn of_what_is_open_together_the_worst_goes_and_the_others_have_time() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.7, 0.0, 0.0)]);
    let hands = grip((0, "palm_r"), (1, "palm_r"), 0);
    let too_far = HoldContact { required: false, ..grip((0, "palm_l"), (2, "ball_r"), 0) };
    let (hold, key) = stage.take(&[hands, too_far]);
    stage.frames(240);
    let is_open = |event: &&GroupEvent| matches!(event.what, What::Ended(_, Why::Open));
    let open: Vec<_> = stage.events.iter().filter(is_open).map(|event| event.what).collect();
    assert!(open.len() > 1 && !open.contains(&What::Ended(key, Why::Open)), "{:?}", stage.events);
    assert_eq!(stage.said(hold), [HoldNews::Begun], "that's all");
    assert!(stage.is_held(hold) && stage.hands() < 0.005, "{} m", stage.hands());
}

#[test]
fn many_hold_each_other_as_well_as_two() {
    let line = |count: usize| (0..count).map(|place| (0.0, 0.5 * place as f32, 0.0)).collect::<Vec<_>>();
    let to_next =
        |count: usize| (1..count).map(|next| [(next - 1, "palm_r"), (next, "shoulder_top_r")]).collect();
    let behind_one = vec![(0.0, 0.0, 0.0), (-0.3, -0.45, 0.0), (0.3, -0.45, 0.0)];
    let on_their_back = vec![[(1, "palm_r"), (0, "mid_back")], [(2, "palm_l"), (0, "upper_back")]];
    let about_one = vec![(0.0, 0.0, 0.0), (0.0, 0.6, PI), (-0.3, -0.5, 0.0), (0.3, -0.5, 0.0)];
    let on_all_sides = vec![
        [(1, "palm_r"), (0, "palm_r")],
        [(2, "palm_r"), (0, "shoulder_top_r")],
        [(3, "palm_l"), (0, "shoulder_top_l")],
    ];
    type Hands = [(usize, &'static str); 2];
    let scenes: [(Vec<_>, Vec<Hands>); 4] = [
        (line(3), to_next(3)),
        (line(6), to_next(6)),
        (behind_one, on_their_back),
        (about_one, on_all_sides),
    ];
    for (scene, (places, holds)) in scenes.iter().enumerate() {
        let mut stage = Stage::new(places);
        stage.hold(&holds.iter().map(|[a, b]| grip(*a, *b, 0)).collect::<Vec<_>>());
        stage.frames(71);
        for _ in 0..60 {
            stage.frame(TICK);
            for [a, b] in holds {
                let gap = stage.gap(*a, *b);
                assert!(gap < HELD, "scene {scene}: {a:?} is {gap} m from {b:?}");
            }
        }
    }
}

#[test]
fn an_arm_goes_through_nobody() {
    // The straight way to the other's back goes through their chest.
    let (mut stage, _, _) = Stage::pair(0.4);
    stage.hold(&[grip((0, "palm_r"), (1, "mid_back"), 0)]);
    // Places along the middle of a capsule.
    let along = |stage: &Stage, number: usize, id| {
        let (actor, proxy) = (&stage.actors[number], stage.body.proxy(id));
        let frame = actor.root.then(Body::in_model(&actor.drawn)[proxy.segment.index()]);
        let [a, b] = [proxy.a, proxy.b].map(|end| frame.point(Vec3::from_array(end)));
        (0..=20).map(move |step| a.lerp(b, step as f32 / 20.0)).collect::<Vec<_>>()
    };
    let radius = |stage: &Stage, id| stage.body.proxy(id).radius_b;
    for frame in 0..90 {
        stage.frame(TICK);
        for (arm, trunk) in [ProxyId::RightForearm, ProxyId::RightUpperArm]
            .into_iter()
            .flat_map(|arm| [ProxyId::LowerChest, ProxyId::UpperChest, ProxyId::Abdomen].map(|id| (arm, id)))
        {
            let (arm_at, trunk_at) = (along(&stage, 0, arm), along(&stage, 1, trunk));
            let between = arm_at.iter().flat_map(|a| trunk_at.iter().map(|b| a.distance(*b)));
            let deep = radius(&stage, arm) + radius(&stage, trunk) - between.fold(f32::MAX, f32::min);
            assert!(deep < 0.02, "frame {frame}: {arm:?} is {deep} m in {trunk:?}");
        }
    }
}

/// How many of 36 pairs who stand 10 cm apart, turned every way, had bad tries, and how many of those didn't come in within
/// five.
fn on_one_spot(from_the_clips: bool) -> [usize; 2] {
    let mut found = [0; 2];
    for turn in 0..12_u8 {
        for side in 0..3_u8 {
            let (sin, cos) = sin_cos(f32::from(side) * 0.7);
            let mut stage =
                Stage::new(&[(0.0, 0.0, 0.0), (0.1 * sin, 0.1 * cos, f32::from(turn) * PI / 6.0)]);
            stage.together(&[0, 1]);
            for _ in 0..5 {
                if from_the_clips {
                    stage.groups.groups()[0].seats.iter_mut().flatten().for_each(|seat| seat.start = None);
                }
                stage.frame(TICK);
            }
            let is_bad = stage.events.iter().any(|event| matches!(event.what, What::Waits(_)));
            // Whoever waits is drawn as their clip has them, and in each other they'd be bent aside.
            let waits = stage.actors.iter().all(|actor| actor.drawn == actor.clip);
            found[0] += usize::from(is_bad);
            found[1] += usize::from(is_bad && waits);
        }
    }
    found
}

#[test]
fn a_try_goes_on_from_the_last() {
    let [bad, out] = on_one_spot(false);
    assert!(bad >= 5 && out == 0, "{out} of {bad} are still out");
    // From their clips a try comes to what the first one did.
    let [bad, out] = on_one_spot(true);
    assert!(bad >= 5 && out == bad, "only {out} of {bad} are out");
}

#[test]
fn a_bad_try_shows_on_nobody() {
    // Two hold hands while one of them slides to the side, and a third turns up in the middle of the first.
    let (mut stage, group, _, _) = holding(0.75);
    let (mut alone, ..) = holding(0.75);
    stage.actors.push(Actor { who: who(2), ..stage.actors[0].clone() });
    stage.join(group, 2);
    let mut waited = 0;
    for _ in 0..5 {
        for stage in [&mut stage, &mut alone] {
            stage.actors[1].root.translation.x += 0.01;
            stage.frame(TICK);
        }
        if stage.actors[2].drawn != stage.actors[2].clip {
            break;
        }
        waited += 1;
        assert!(stage.hands() < HELD, "{} m", stage.hands());
        assert!((0..2).all(|one| stage.actors[one].drawn == alone.actors[one].drawn), "to the bit");
    }
    assert!(waited >= 2, "only {waited} bad tries");
}

#[test]
fn whoever_cant_be_read_waits_and_keeps_nobody_up() {
    // Their clip is none, or they're farther off than a solve reaches.
    for (clip, away) in [(unreadable(), 0.0), (standing(1.0), 300.0)] {
        unread_beside_a_pair(clip, away);
    }
}

fn unread_beside_a_pair(clip: Pose, away: f32) {
    let (mut stage, group, _, _) = holding(0.75);
    let behind = |x| Actor { root: root(x, -0.5, 0.0), drawn: standing(1.0), ..stage.actors[0].clone() };
    let (unread, fine) = (behind(0.3 + away), behind(-0.3));
    stage.actors.push(Actor { who: who(2), clip, ..unread });
    stage.actors.push(Actor { who: who(3), ..fine });
    let first = stage.frames_so_far();
    let [waits, _] = [2, 3].map(|number| stage.join(group, number));
    let mut hold = |hand| stage.hold_by(Source::Runtime, &[hand]).expect("a hold");
    let mine = hold(grip((3, "palm_r"), (0, "shoulder_top_r"), 0));
    let theirs = hold(grip((2, "palm_l"), (0, "shoulder_top_l"), 0));
    // As the clips have them, whom nobody holds. It's as far on the other side.
    let way = Stage::new(&[(0.0, 0.0, 0.0), (0.3, -0.5, 0.0)]).gap((1, "palm_l"), (0, "shoulder_top_l"));
    let ramp = (1.4 * way / 0.025).ceil() as u64;
    for step in 0..90_i32 {
        // One of the two who hold each other slides along, so a frame that isn't solved would show.
        stage.actors[1].root.translation.x = 0.01 * ((step + 5) % 20 - 10).abs() as f32;
        stage.frame(TICK);
        assert!(stage.hands() < HELD, "the others hold on: {}", stage.hands());
    }
    assert_eq!(stage.when(What::Waits(waits)), [first + 1], "said once");
    assert_eq!(stage.told(theirs, HoldNews::Waits), [first + 1], "and by the hold on them");
    assert!(stage.told(mine, HoldNews::Waits).is_empty(), "in at the first try");
    // In after the first frame, and taken from the second on.
    let met = stage.told(mine, HoldNews::Begun)[0];
    assert!((first + ramp..=first + ramp + 3).contains(&met), "{met}, from {first} on");
    // Once they can be read they're tried at once.
    let first = stage.frames_so_far();
    stage.actors[2].clip = standing(1.0);
    stage.actors[2].drawn = standing(1.0);
    stage.actors[2].root = root(0.3, -0.5, 0.0);
    stage.until_held(theirs);
    let met = stage.told(theirs, HoldNews::Begun)[0];
    assert!((first + ramp..=first + ramp + 3).contains(&met), "{met}, from {first} on with {ramp}");
}

/// Three in a group: the second holds the first's right hand, and the third has a hand on the first's left shoulder.
fn three() -> (Stage, GroupKey, [MemberKey; 3], [(HoldKey, ContactKey); 2]) {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.2, -0.5, 0.0)]);
    let (group, members) = stage.together(&[0, 1, 2]);
    stage.frame(TICK);
    let holds = [handshake(), grip((2, "palm_l"), (0, "shoulder_top_l"), 0)].map(|hand| stage.take(&[hand]));
    stage.until("met", |stage| holds.iter().all(|&(hold, _)| stage.is_held(hold)));
    (stage, group, [members[0], members[1], members[2]], holds)
}

#[test]
fn an_unreadable_member_is_torn_out_after_15_ticks_and_the_others_stay() {
    // A clip that nobody can read, a place that's none, and one that's so far off that a solve can't reach it.
    let nowhere = Frame { translation: Vec3::NAN, ..Frame::IDENTITY };
    for (clip, place, why) in [
        (unreadable(), None, Torn::Unread),
        (standing(1.0), Some(nowhere), Torn::Unread),
        (unreadable(), Some(root(300.0, 0.0, 0.0)), Torn::Unread),
        (standing(1.0), Some(root(300.0, 0.0, 0.0)), Torn::TooFar),
    ] {
        // Whoever it is, the first of the group too.
        for lost in [1, 0] {
            let (mut stage, group, members, [(_, hands), (_, shoulder)]) = three();
            // The last of the ramp settles.
            stage.frames(5);
            let held = stage.actors[lost].drawn;
            let was = stage.at(2, "palm_l").point;
            let first = stage.frames_so_far();
            stage.actors[lost].clip = clip;
            // Where they're drawn as long as their own place is none.
            let stood = stage.actors[lost].root;
            for _ in 0..15 {
                stage.actors[lost].root = place.unwrap_or(stood);
                stage.frame(TICK);
                stage.actors[lost].root = stood;
                assert!(
                    apart(&stage.actors[lost].drawn, &held) < 1e-5,
                    "their clip stands still, and so do they"
                );
                assert!(stage.hands() < HELD, "and are held: {}", stage.hands());
                assert!(stage.at(2, "palm_l").point.distance(was) < HELD);
                assert!(stage.groups.seat(who(lost as u64)).is_some());
            }
            stage.actors[lost].root = place.unwrap_or(stood);
            stage.frame(TICK);
            let left = What::Left(members[lost], who(lost as u64), Some(why));
            assert_eq!(stage.when(left), [first + 16], "{why:?}");
            stage.frames(20);
            assert!(stage.happened(What::Ended(hands, Why::Torn)));
            assert_eq!(stage.happened(What::Ended(shoulder, Why::Torn)), lost == 0);
            assert_eq!(stage.groups.seat(who(2)), Some((group, members[2])), "the others stay");
            if lost == 1 {
                assert!(stage.gap((2, "palm_l"), (0, "shoulder_top_l")) < HELD, "and hold on");
            }
            assert!(stage.kept.is_empty(), "nobody is drawn on from there");
        }
    }
}

#[test]
fn an_unreadable_member_who_walks_on_is_held_where_they_are() {
    let (mut stage, _, _, _) = three();
    stage.actors[1].clip = unreadable();
    for step in 0..15 {
        stage.actors[1].root.translation.x = 0.004 * step as f32;
        stage.frame(TICK);
        assert!(stage.hands() < HELD, "step {step}: {}", stage.hands());
    }
}

#[test]
fn a_member_who_is_unreadable_now_and_then_stays() {
    let (mut stage, group, members, _) = three();
    for tick in 0..60 {
        stage.actors[1].clip = if tick % 15 == 14 { standing(1.0) } else { unreadable() };
        stage.frame(TICK);
        assert!(stage.hands() < HELD);
    }
    assert_eq!(stage.groups.seat(who(1)), Some((group, members[1])));
}

#[test]
fn only_new_poses_that_cant_be_read_count() {
    // Two of them with a long rest between: how long the rest was says nothing of the pose.
    let (mut stage, group, members, _) = three();
    for _ in 0..4 {
        for (clip, plays, frames) in [(unreadable(), true, 1), (unreadable(), false, 100)] {
            (stage.actors[1].clip, stage.actors[1].plays) = (clip, plays);
            stage.frames(frames);
            assert!(stage.hands() < HELD);
        }
    }
    assert_eq!(stage.groups.seat(who(1)), Some((group, members[1])));
    // Every other frame brings one, as with a clip that's drawn in steps, and none of them can be read.
    let (mut stage, _, members, _) = three();
    let first = stage.frames_so_far();
    stage.actors[1].clip = unreadable();
    for frame in 0..60 {
        stage.actors[1].plays = frame % 2 == 0;
        stage.frame(TICK);
    }
    assert_eq!(stage.when(What::Left(members[1], who(1), Some(Torn::Unread))), [first + 31]);
}

#[test]
fn whoever_walks_off_is_told_to_be_too_far() {
    // Of two it's the second, whoever walks and whether or not the first has a new pose.
    for (walks, the_other_plays) in [(1, true), (1, false), (0, true), (0, false)] {
        let (mut stage, _, members) = Stage::pair(0.75);
        stage.actors[1 - walks].plays = the_other_plays;
        for _ in 1..300 {
            stage.actors[walks].root.translation.z += if walks == 1 { 1.0 } else { -1.0 };
            stage.frame(TICK);
        }
        let left = What::Left(members[1], who(1), Some(Torn::TooFar));
        assert_eq!(stage.when(left).len(), 1, "{:?}", stage.events);
        assert_eq!(stage.groups.seat(who(0)).map(|(_, member)| member), Some(members[0]));
    }
    // Two walk off together. The third, who stands and has no new pose, is the one that's far from most.
    let (mut stage, _, members, [_, (shoulder, _)]) = three();
    stage.let_go(shoulder);
    stage.frames(80);
    stage.actors[2].plays = false;
    for step in 1..300 {
        for (actor, z) in stage.actors.iter_mut().zip([0.0, 0.75]) {
            actor.root = root(step as f32, z, actor_yaw(z));
        }
        stage.frame(TICK);
        assert!(stage.hands() < HELD, "step {step}");
    }
    assert_eq!(stage.when(What::Left(members[2], who(2), Some(Torn::TooFar))).len(), 1);
}

/// One has walked away from where their group began, and two join on the other side of that. Letting them in moves the
/// group's origin to the two, whom most others are near, and then the first is too far off. Nobody moves meanwhile.
#[test]
fn whoever_is_too_far_once_let_in_leaves_at_rest_too() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (-245.0, 0.0, 0.0), (-245.0, 0.75, PI)]);
    let (group, first) = stage.together(&[0]);
    for step in 0..=15 {
        stage.actors[0].root.translation.x = step as f32;
        stage.frame(TICK);
    }
    (1..3).for_each(|number| _ = stage.join(group, number));
    stage.frame(TICK);
    stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    stage.frames(40);
    let left = What::Left(first[0], who(0), Some(Torn::TooFar));
    assert_eq!(stage.when(left).len(), 1, "{:?}", stage.events);
}

#[test]
fn a_group_that_is_somewhere_else_at_once_holds_on() {
    let (mut stage, _, _, _) = three();
    let was = [0, 1, 2].map(|one| stage.actors[one].drawn);
    for actor in &mut stage.actors {
        actor.root.translation.x += 1024.0;
    }
    stage.frames(20);
    for (actor, was) in stage.actors.iter().zip(&was) {
        assert!(apart(&actor.drawn, was) < SAME);
    }
    assert!(!stage.events.iter().any(|event| matches!(event.what, What::Left(..) | What::Ended(..))));
}

#[test]
fn each_way_of_leaving() {
    for (way, is_kept, ghost_ticks) in [
        (None, false, None),
        (Some(Torn::Forced), true, Some(18)),
        (Some(Torn::Fell), true, Some(18)),
        (Some(Torn::Gone), false, Some(18)),
        (Some(Torn::Moved), false, Some(0)),
    ] {
        let (mut stage, _, members, (hold, hands)) = holding(0.75);
        let first = stage.frames_so_far();
        if let Some(why) = way {
            stage.groups.tear(who(1), why);
        } else {
            stage.leave(1);
            stage.let_go(hold);
        }
        assert_eq!(stage.groups.seat(who(1)).is_some(), ghost_ticks.is_none(), "{way:?}");
        stage.kept.clear();
        stage.frame(TICK);
        assert_eq!(stage.kept.len(), usize::from(is_kept), "{way:?}");
        let how = if way.is_some() { Ending::Left } else { Ending::LetGo };
        assert_eq!(stage.told(hold, HoldNews::Ended(how)), [first], "{way:?}: it's over at once");
        let ended = What::Ended(hands, if way.is_some() { Why::Torn } else { Why::Asked });
        let left = What::Left(members[1], who(1), way);
        if let Some(ticks) = ghost_ticks {
            assert_eq!(stage.when(left), [first], "at once");
            stage.frames(20);
            assert_eq!(stage.when(ended), [first + u64::saturating_sub(ticks, 1)], "{way:?}");
        } else {
            let ran = stage.until("left", |stage| stage.happened(left));
            assert!(ran > 9, "at the pace of their hands");
            assert_eq!(stage.when(ended)[0] + 1, stage.when(left)[0], "with the last contact");
        }
        assert!(!stage.happened(What::GroupEnded), "the other is still there");
        stage.frame(TICK);
        assert!(apart(&stage.actors[0].drawn, &stage.actors[0].clip) < SAME, "{way:?}");
        stage.groups.tear(who(0), Torn::Gone);
        stage.frame(TICK);
        assert!(stage.happened(What::GroupEnded));
    }
}

#[test]
fn whoever_is_torn_out_ends_every_hold_theyre_in_and_no_other() {
    let (mut stage, _, _, (hands, _)) = holding(0.75);
    // One that has taken the hand from that, and one of the other's alone.
    let takes = stage.hold(&[grip((0, "palm_r"), (1, "shoulder_top_l"), 0)]);
    let own = stage.hold(&[grip((0, "palm_l"), (0, "sternum"), 0)]);
    stage.frame(TICK);
    stage.groups.tear(who(1), Torn::Fell);
    stage.frame(TICK);
    let ended = HoldNews::Ended(Ending::Left);
    assert_eq!([hands, takes, own].map(|hold| stage.told(hold, ended).len()), [1, 1, 0]);
    stage.until_held(own);
    assert!(![hands, takes].iter().any(|&hold| stage.groups.let_go(hold)), "they're over");
    assert_eq!([hands, takes, own].map(|hold| stage.told(hold, ended).len()), [1, 1, 0]);
}

#[test]
fn a_ghost_is_gone_after_18_ticks_at_most() {
    // Where the hand has hardly any way it's nine.
    let mut stage = beside();
    let (_, near) = stage.take(&[grip((0, "palm_l"), (1, "palm_r"), 0)]);
    stage.frames(40);
    let first = stage.frames_so_far();
    stage.groups.tear(who(1), Torn::Gone);
    stage.frames(20);
    assert_eq!(stage.when(What::Ended(near, Why::Torn)), [first + 8]);
    // However slowly the hand was already letting go.
    for was_letting_go in [0, 5] {
        let (mut stage, _, _) = Stage::pair(0.75);
        let (hold, hands) = stage.take(&[HoldContact { goes: 100, ..handshake() }]);
        stage.frames(40);
        if was_letting_go > 0 {
            stage.let_go(hold);
            stage.frames(was_letting_go);
        }
        let hand = stage.at(1, "palm_r").point;
        let first = stage.frames_so_far();
        stage.groups.tear(who(1), Torn::Fell);
        for tick in 0..18 {
            // The one who fell is drawn by others now. What's held is where they were.
            stage.frame(TICK);
            let to_ghost = stage.at(0, "palm_r").point.distance(hand);
            assert!(to_ghost < 0.03 * (tick + 1) as f32, "tick {tick}: {to_ghost} m");
        }
        assert_eq!(stage.when(What::Ended(hands, Why::Torn)), [first + 17]);
        stage.frame(TICK);
        assert!(apart(&stage.actors[0].drawn, &stage.actors[0].clip) < SAME);
    }
}

#[test]
fn a_ghost_is_in_nobodys_way() {
    // They stand so near that both are pushed aside.
    let (mut stage, group, _) = Stage::pair(0.2);
    let (hold, shoulder) = stage.take(&[grip((0, "palm_r"), (1, "shoulder_top_l"), 0)]);
    stage.until_held(hold);
    let pelvis =
        |stage: &Stage| stage.actors[0].drawn[0].translation.distance(stage.actors[0].clip[0].translation);
    let pushed = pelvis(&stage);
    assert!(pushed > 0.02, "only {pushed} m");
    // Somebody else joins on the very spot of the one who goes, while the hand still holds on to their ghost.
    stage.actors.push(Actor { who: who(2), ..stage.actors[1].clone() });
    stage.groups.tear(who(1), Torn::Gone);
    stage.frame(TICK);
    let third = stage.join(group, 2);
    stage.frames(5);
    assert!(!stage.happened(What::Ended(shoulder, Why::Torn)), "the ghost is still held");
    assert!(!stage.happened(What::Waits(third)), "a ghost kept somebody out");
    stage.frames(30);
    assert!(!stage.happened(What::Waits(third)));
    let pushed = pelvis(&stage);
    assert!(pushed > 0.01, "the living do keep out of each other: {pushed} m");
}

#[test]
fn a_ghost_is_where_they_were_solved_last_and_not_where_they_were_posed_since() {
    for away in [0.3, 300.0] {
        for torn in [0, 1] {
            let (mut stage, group, _, _) = holding(0.75);
            let hand = stage.at(torn, "palm_r").point;
            stage.actors[torn].root.translation.x += away;
            let Stage { groups, work, actors, .. } = &mut stage;
            groups.settle(TICK, |_, _| ());
            groups.groups().iter_mut().for_each(|group| pose(group, actors, TICK));
            // The frame's poses are in, and nobody has solved.
            groups.tear(who(torn as u64), Torn::Fell);
            for group in groups.groups() {
                group.solve(work);
                read(group, actors);
            }
            groups.close();
            let other = 1 - torn;
            let left = stage.at(other, "palm_r").point.distance(hand);
            assert!(left < 0.06, "{away} m, {torn}: {left} m");
            assert_eq!(stage.groups.seat(who(other as u64)).map(|(group, _)| group), Some(group));
            // And the other lets go of it meanwhile.
            stage.frames(5);
            let left = stage.at(other, "palm_r").point.distance(hand);
            assert!(left > 0.1, "{away} m, {torn}: {left} m");
        }
    }
}

#[test]
fn the_torn_may_join_another_group_at_once() {
    let (mut stage, group, _, (_, hands)) = holding(0.75);
    let third = Actor { who: who(2), root: root(-0.5, 0.75, PI), ..stage.actors[0].clone() };
    stage.actors.push(third);
    let (other, _) = stage.together(&[2]);
    let shoulder = [grip((1, "palm_l"), (2, "shoulder_top_r"), 0)];
    assert_eq!(stage.hold_by(Source::Authored, &shoulder), Err(NoHold::TwoGroups));
    stage.groups.tear(who(1), Torn::Forced);
    let again = stage.hold(&shoulder);
    assert_eq!(stage.groups.seat(who(1)).map(|(group, _)| group), Some(other), "they're free");
    stage.frames(2);
    assert!(!stage.happened(What::Ended(hands, Why::Torn)), "their ghost still holds the first");
    stage.frames(60);
    assert!(stage.happened(What::Ended(hands, Why::Torn)) && stage.is_held(again));

    // Back in the group where their ghost is: that goes first, and the old key isn't theirs.
    let (mut stage, _, members_then, (_, hands)) = holding(0.75);
    let first = stage.frames_so_far();
    stage.groups.tear(who(1), Torn::Forced);
    let once_more = stage.hold(&[handshake()]);
    let (now_in, back) = stage.groups.seat(who(1)).expect("they're in");
    assert!(now_in == group && back != members_then[1]);
    stage.frame(TICK);
    assert_eq!(stage.when(What::Ended(hands, Why::Torn)), [first]);
    stage.until_held(once_more);
}

/// How far the point goes that goes farthest between two poses of a body: an anchor or an end of a capsule.
fn farthest(stage: &Stage, one: &Pose, other: &Pose) -> f32 {
    let [one, other] = [one, other].map(Body::in_model);
    let anchors = (0..72).filter_map(AnchorId::new).filter_map(|id| stage.body.anchor(id));
    let anchors = anchors.map(|anchor| (anchor.segment, anchor.point));
    let ends = ProxyId::ALL.iter().flat_map(|&id| {
        let proxy = stage.body.proxy(id);
        [(proxy.segment, proxy.a), (proxy.segment, proxy.b)]
    });
    let way = |(segment, point): (SegmentId, [f32; 3])| {
        let point = Vec3::from_array(point);
        one[segment.index()].point(point).distance(other[segment.index()].point(point))
    };
    anchors.chain(ends).map(way).fold(0.0, f32::max)
}

#[test]
fn what_a_leaver_keeps_fades() {
    let shoulder = grip((0, "palm_r"), (1, "shoulder_top_l"), 0);
    for (far, leaver, contact) in [(0.75, 1, handshake()), (0.5, 0, shoulder)] {
        let (mut stage, _, _) = Stage::pair(far);
        stage.hold(&[contact]);
        stage.frames(80);
        let (clip, drawn) = (stage.actors[leaver].clip, stage.actors[leaver].drawn);
        let way = farthest(&stage, &clip, &drawn);
        assert!(way > 0.3, "{way} m");
        stage.groups.tear(who(leaver as u64), Torn::Fell);
        stage.frame(TICK);
        let (_, kept) = stage.kept.pop().expect("they were drawn away from their clip");
        // While no time goes by it's whole.
        let mut whole = kept.clone();
        for _ in 0..3 {
            let mut pose = clip;
            assert!(whole.lay_on(&stage.body, &mut pose, 0));
            assert!(apart(&pose, &drawn) < 1e-5);
        }
        for (span, ticks) in [(TICK, 1.0), (TICK / 3, 1.0 / 3.0), (4 * TICK, 4.0)] {
            let (mut kept, mut last) = (kept.clone(), drawn);
            let mut goes_on = true;
            let mut frames = 0;
            while goes_on {
                let mut pose = clip;
                goes_on = kept.lay_on(&stage.body, &mut pose, span);
                let went = farthest(&stage, &last, &pose);
                assert!(went < 0.0501 * ticks, "{went} m in {ticks} ticks");
                let turn = |s: usize| quat_angle_between(last[s].rotation, pose[s].rotation).to_degrees();
                let turned = (0..19).map(turn).fold(0.0, f32::max);
                assert!(turned < 10.01 * ticks, "{turned} degrees in {ticks} ticks");
                last = pose;
                frames += 1;
            }
            assert!(apart(&last, &clip) < SAME, "nothing is left");
            let took = frames as f32 * ticks;
            assert!(took < 2.0 * way / 0.05 + 2.0 * ticks, "{took} ticks for {way} m");
        }
    }
}

/// A frame as the stage has it: what somebody keeps is laid on their clip, one of `clips`, before they're posed. Gives how
/// far each went.
fn frame_with_kept(stage: &mut Stage, clips: &[Pose], kept: &mut Vec<(Who, Kept)>) -> Vec<f32> {
    let before: Vec<_> = stage.actors.iter().map(|actor| actor.drawn).collect();
    stage.groups.settle(TICK, |who, left| kept.push((who, left)));
    kept.retain_mut(|(who, kept)| {
        let actor = &mut stage.actors[who.number as usize];
        actor.clip = clips[who.number as usize];
        kept.lay_on(&actor.body, &mut actor.clip, TICK)
    });
    stage.frame(TICK);
    // Whoever is in no group is drawn as they're posed.
    for (number, actor) in stage.actors.iter_mut().enumerate() {
        if stage.groups.seat(who(number as u64)).is_none() {
            actor.drawn = actor.clip;
        }
    }
    stage.actors.iter().zip(&before).map(|(actor, before)| farthest(stage, before, &actor.drawn)).collect()
}

/// The hand that held them is still letting go of their ghost, and that goes early: they come back to the group, with a new
/// hold or without and perhaps at another size, or both of them do, or somebody else needs the ghost's place. Or there's none
/// at all, as they're somewhere else at once.
#[test]
fn nobody_jumps_when_a_ghost_goes_early() {
    #[derive(Clone, Copy, Debug)]
    enum Goes {
        Back { holds: bool },
        BackAnotherSize,
        BothBack,
        ForSomebodyElse,
        Moved,
    }
    let holds = [(0.75, handshake()), (0.5, grip((0, "palm_r"), (1, "shoulder_top_l"), 0))];
    let back =
        [Goes::Back { holds: false }, Goes::Back { holds: true }, Goes::BackAnotherSize, Goes::BothBack];
    for goes in back.into_iter().chain([Goes::ForSomebodyElse, Goes::Moved]) {
        for ((far, contact), after) in holds.iter().flat_map(|hold| [0, 1, 5, 12].map(|after| (hold, after)))
        {
            // Two more pairs for whoever needs a full house, and those who come later, all of them far away.
            let pairs = [(4.0, 0.0, 0.0), (4.0, 0.5, PI), (6.0, 0.0, 0.0), (6.0, 0.5, PI)];
            let aside = pairs.into_iter().chain((4..7).map(|place| (2.0 * place as f32, 0.0, 0.0)));
            let places: Vec<_> = [(0.0, 0.0, 0.0), (0.0, *far, PI)].into_iter().chain(aside).collect();
            let mut stage = Stage::new(&places);
            let mut clips: Vec<_> = stage.actors.iter().map(|actor| actor.clip).collect();
            let first = if matches!(goes, Goes::ForSomebodyElse) { 6 } else { 2 };
            let (group, _) = stage.together(&(0..first).collect::<Vec<_>>());
            stage.frame(TICK);
            let (hold, held) = stage.take(&[*contact]);
            for number in (2..first).step_by(2) {
                stage.hold(&[grip((number, "palm_r"), (number + 1, "shoulder_top_l"), 0)]);
            }
            stage.until_held(hold);
            stage.frames(5);
            let mut kept = Vec::new();
            let mut went = Vec::new();
            let is_moved = matches!(goes, Goes::Moved);
            stage.groups.tear(who(1), if is_moved { Torn::Moved } else { Torn::Forced });
            if is_moved {
                stage.actors[1].root = root(0.0, -20.0, 0.0);
            }
            for _ in 0..after {
                went.push(frame_with_kept(&mut stage, &clips, &mut kept));
            }
            let ended = What::Ended(held, Why::Torn);
            assert!(is_moved || !stage.happened(ended), "the ghost is still held");
            match goes {
                Goes::Moved => {}
                Goes::Back { holds } => {
                    stage.join(group, 1);
                    if holds {
                        stage.hold(&[*contact]);
                    }
                }
                Goes::BackAnotherSize => {
                    kept.clear();
                    stage.resize(1, 0.8);
                    clips[1] = stage.actors[1].clip;
                    stage.hold(&[*contact]);
                }
                Goes::BothBack => {
                    stage.groups.tear(who(0), Torn::Forced);
                    let _ = [0, 1].map(|number| stage.join(group, number));
                }
                Goes::ForSomebodyElse => {
                    // Eight places: three ghosts, those who held them, and two who are new. None is left for the last.
                    [3, 5].into_iter().for_each(|number| stage.groups.tear(who(number), Torn::Forced));
                    (6..9).for_each(|number| _ = stage.join(group, number));
                }
            }
            for tick in after..20 {
                went.push(frame_with_kept(&mut stage, &clips, &mut kept));
                assert!(tick > after || stage.happened(ended), "{goes:?}: the ghost has gone");
            }
            // Who's somewhere else at once, or another size, does jump. Two who are both back, one with a hand still on the
            // other, are parted while what they kept fades.
            let (watched, paces) = match goes {
                Goes::Moved | Goes::BackAnotherSize => (1, 1.05),
                Goes::BothBack => (2, 1.7),
                _ => (places.len(), 1.05),
            };
            let fastest = went.iter().flat_map(|went| &went[..watched]).copied().fold(0.0, f32::max);
            assert!(
                fastest < paces * Offset::MOST_WAY,
                "{goes:?}, {far} m, after {after}: {fastest} m a tick"
            );
        }
    }
}

/// Everybody's pose after a handshake is taken and held, with the two moved by `x` and `z` from where they were.
fn held_at(x: f32, z: f32) -> [Pose; 2] {
    let mut stage = Stage::new(&[(x, z, 0.0), (x, z + 0.75, PI)]);
    stage.hold(&[handshake()]);
    stage.frames(41);
    assert!(stage.hands() < 2.0 * HELD);
    [stage.actors[0].drawn, stage.actors[1].drawn]
}

#[test]
fn far_from_the_origin_is_the_same() {
    // Three quarters of a metre is a whole number of what `f32` counts by at 4 km.
    assert!(held_at(0.0, 0.0) == held_at(4096.0, -4096.0));

    // They walk 300 m, farther than any solve reaches from where they began.
    let (mut stage, group, _, _) = holding(0.75);
    let still = [stage.actors[0].drawn, stage.actors[1].drawn];
    for step in 1..=300 {
        for (actor, z) in stage.actors.iter_mut().zip([0.0, 0.75]) {
            actor.root = root(step as f32, z, actor_yaw(z));
        }
        stage.frame(TICK);
        let now = [stage.actors[0].drawn, stage.actors[1].drawn];
        let off = apart(&now[0], &still[0]).max(apart(&now[1], &still[1]));
        assert!(off < SAME, "{off} m off after {step} m");
    }
    assert_eq!(stage.groups.seat(who(0)).map(|(group, _)| group), Some(group));
}

fn actor_yaw(z: f32) -> f32 {
    if z == 0.0 { 0.0 } else { PI }
}

/// Two pairs that do different things, for 60 frames. `solve` runs the groups.
fn two_pairs(alone: Option<usize>, solve: impl Fn(&mut [Group], &mut Work)) -> Vec<Vec<Pose>> {
    let places = [(0.0, 0.0, 0.0), (0.0, 0.75, PI), (5.0, 0.0, 0.0), (5.0, 0.5, PI)];
    let mut stage = Stage::new(&places);
    let numbers = [[0, 1], [2, 3]];
    let made: Vec<_> = (0..2)
        .filter(|pair| alone.is_none_or(|alone| alone == *pair))
        .map(|pair| (pair, stage.together(&numbers[pair])))
        .collect();
    let mut drawn = vec![Vec::new(); 2];
    for frame in 0..60 {
        if frame == 1 {
            for (pair, _) in &made {
                let [a, b] = numbers[*pair];
                let shoulder = grip((a, "palm_l"), (b, "shoulder_top_r"), 0);
                stage.hold(&[[handshake(), shoulder][*pair]]);
            }
        }
        let Stage { groups, work, actors, .. } = &mut stage;
        groups.settle(TICK, |_, _| ());
        groups.groups().iter_mut().for_each(|group| pose(group, actors, TICK));
        solve(groups.groups(), work);
        groups.groups().iter().for_each(|group| read(group, actors));
        groups.close();
        for (pair, _) in &made {
            drawn[*pair].extend(numbers[*pair].map(|number| actors[number].drawn));
        }
    }
    drawn
}

#[test]
fn two_groups_give_the_same_alone_together_and_swapped() {
    let in_order =
        |groups: &mut [Group], work: &mut Work| groups.iter_mut().for_each(|group| group.solve(work));
    let together = two_pairs(None, in_order);
    for (pair, together) in together.iter().enumerate() {
        assert!(*together == two_pairs(Some(pair), in_order)[pair], "pair {pair} alone");
    }
    let swapped = |groups: &mut [Group], work: &mut Work| {
        groups.iter_mut().rev().for_each(|group| group.solve(work));
    };
    assert!(together == two_pairs(None, swapped));
    let at_once = |groups: &mut [Group], _: &mut Work| {
        std::thread::scope(|scope| {
            for group in groups {
                scope.spawn(|| group.solve(&mut Work::new(CAPS.size)));
            }
        });
    };
    assert!(together == two_pairs(None, at_once), "a job each");
}

#[test]
fn a_stale_key_lets_go_of_nothing() {
    let (mut stage, group, members, (hold, _)) = holding(0.75);
    // One that has been let go of, one of whose people is gone, and one that nobody ever gave out.
    stage.let_go(hold);
    let second = stage.hold(&[handshake()]);
    assert!(!stage.groups.let_go(hold) && !stage.groups.let_go(HoldKey { number: 99, ..second }));
    stage.until_held(second);
    stage.groups.tear(who(0), Torn::Fell);
    assert!(!stage.groups.let_go(second));
    // A trip to another zone, and even a start over into the same run.
    for run in [8, 7] {
        let old = stage.hold(&[handshake()]);
        stage.groups.restart(run);
        assert_eq!(stage.groups.seat(who(1)), None);
        stage.kept.clear();
        stage.news.clear();
        stage.events.clear();
        let new = stage.hold(&[handshake()]);
        assert!(new.group != group && !stage.groups.let_go(old), "it isn't the new one's");
        stage.until_held(new);
        assert!(
            stage.kept.is_empty() && stage.news.len() == 1,
            "nothing is said of what was: {:?}",
            stage.news
        );
        assert_eq!(stage.groups.seat(who(0)), Some((new.group, members[0])), "a new group counts anew");
        assert!(stage.groups.let_go(new));
        assert!(!stage.groups.let_go(new), "it's over already");
    }
}

#[test]
fn what_no_hold_can_be_is_refused_by_name() {
    let good = handshake();
    let cases = [
        (HoldContact { to: (2, good.to.1), ..good }, HoldFault::NoSuchPerson),
        (HoldContact { kind: ContactKind::KeepOut, ..good }, HoldFault::KeepOut),
        (HoldContact { from: (0, AnchorId::new(80).expect("a number")), ..good }, HoldFault::NothingActs),
        (HoldContact { comes: 301, ..good }, HoldFault::TooSlow),
        (HoldContact { goes: 301, ..good }, HoldFault::TooSlow),
        (HoldContact { required: false, ..good }, HoldFault::NothingRequired),
        (HoldContact { to: good.from, ..good }, HoldFault::Contact(sapphire_contact::ContactError::SameEnds)),
    ];
    for (contact, why) in cases {
        assert_eq!(Hold::new(2, vec![contact]), Err(why));
    }
    assert!(Hold::new(2, vec![HoldContact { comes: 300, goes: 300, ..good }]).is_ok());

    // The same hand by its back, at somebody's chin: it can lie against both, and grip only one.
    let place = |name| AnchorId::named(name).expect("a standard anchor");
    let chin = HoldContact { from: (0, place("hand_back_r")), to: (1, place("chin")), ..good };
    assert_eq!(Hold::new(2, vec![good, chin]), Err(HoldFault::Exclude));
    assert_eq!(Hold::new(2, vec![good, good]), Err(HoldFault::Exclude));
    let touches = HoldContact { kind: ContactKind::Touch, ..chin };
    assert!(Hold::new(2, vec![good, touches]).is_ok());
    let left = HoldContact { from: (0, place("palm_l")), ..chin };
    assert!(Hold::new(2, vec![good, left]).is_ok());

    assert!(Hold::new(6, vec![good]).is_ok());
    assert_eq!(Hold::new(7, vec![good]), Err(HoldFault::TooMany));
    assert!(Hold::new(2, touches_of(24)).is_ok());
    assert_eq!(Hold::new(2, touches_of(25)), Err(HoldFault::TooMany));

    // Nor more of one's supports, or more grips though nobody has too many contacts.
    let supports = |many| {
        let support = |touch| HoldContact { kind: ContactKind::Support, ..touch };
        Hold::new(2, touches_of(many).into_iter().map(support).collect())
    };
    assert!(supports(12).is_ok());
    assert_eq!(supports(13), Err(HoldFault::TooMany));
    let grips = |many: usize| {
        let hands = ["palm_l", "palm_r", "heel_l"].map(place);
        let of = |one: usize| {
            hands.map(|hand| HoldContact { from: (one, hand), to: ((one + 1) % 6, hand), ..good })
        };
        Hold::new(6, (0..6).flat_map(of).take(many).collect())
    };
    assert!(grips(16).is_ok());
    assert_eq!(grips(17), Err(HoldFault::TooMany));
}

/// So many different places of the second, that the first touches with one hand.
fn touches_of(many: usize) -> Vec<HoldContact> {
    let touch = |to| HoldContact { to: (1, to), kind: ContactKind::Touch, facing: false, ..handshake() };
    AnchorId::standard().take(many).map(touch).collect()
}

/// Whatever the reason, those who were in a group stay as they were, and so does the ghost whose place somebody would have
/// taken.
#[test]
fn with_an_error_nobody_is_taken_in_and_no_ghost_is_gone() {
    let (mut stage, group, members, (held, hands)) = holding(0.75);
    let beside = |number: u64| Actor { who: who(number), ..stage.actors[1].clone() };
    let more = [2, 3].map(beside);
    stage.actors.extend(more);
    stage.together(&[3]);
    stage.groups.tear(who(1), Torn::Forced);
    let hold = Hold::new(2, vec![handshake()]).expect("a hold");
    let lacks = {
        // A chin of one's own, by a number that no body has a place for.
        let own = (1, AnchorId::new(80).expect("a number"));
        Hold::new(2, vec![HoldContact { to: own, ..handshake() }]).expect("a hold")
    };
    let body = stage.body.clone();
    let of = |numbers: &[u64]| numbers.iter().map(|&number| (who(number), &body)).collect::<Vec<_>>();
    let by = Source::Authored;
    let groups = &mut stage.groups;
    for (hold, people, why) in [
        (&hold, of(&[0]), NoHold::WrongPeople),
        (&hold, of(&[1, 1]), NoHold::WrongPeople),
        (&hold, of(&[0, 1, 2]), NoHold::WrongPeople),
        (&lacks, of(&[0, 1]), NoHold::NoAnchor),
        (&hold, of(&[0, 3]), NoHold::TwoGroups),
    ] {
        assert_eq!(groups.hold(hold, &people, by), Err(why));
    }
    assert_eq!([1, 2].map(|number| groups.seat(who(number))), [None; 2]);
    assert_eq!(groups.seat(who(0)), Some((group, members[0])));
    assert_eq!(groups.groups().len(), 2, "nor was a group made");
    stage.frames(2);
    assert!(!stage.happened(What::Ended(hands, Why::Torn)), "the ghost is still held");
    // With as many contacts as it may have, 96, it has no room for one more until some go.
    let groups = &mut stage.groups;
    let many = Hold::new(2, touches_of(24)).expect("a hold");
    let all = [(); 4].map(|()| groups.hold(&many, &of(&[0, 1]), by).expect("a hold"));
    assert_eq!(groups.hold(&hold, &of(&[0, 1]), by), Err(NoHold::NoRoom));
    assert!(groups.let_go(all[0]) && groups.hold(&hold, &of(&[0, 1]), by).is_ok());

    assert_eq!(stage.said(held).len(), 2);
}

#[test]
fn past_a_cap_nobody_joins_and_nobody_is_dropped() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0); 8]);
    let caps = Caps { groups: 2, size: GroupSize::Four, all_members: 6, responses: 0 };
    stage.groups = Groups::new(1, caps);
    let (first, _) = stage.together(&[0, 1, 2, 3]);
    let (second, _) = stage.together(&[4, 5]);
    // The group of four is full, there are six in all, and there's no third group.
    let hold =
        |stage: &mut Stage, a, b| stage.hold_by(Source::Authored, &[grip((a, "palm_r"), (b, "chin"), 0)]);
    for (a, b) in [(0, 6), (4, 6), (6, 7)] {
        assert_eq!(hold(&mut stage, a, b), Err(NoHold::NoRoom));
    }
    assert!((0..6).all(|number| stage.groups.seat(who(number)).is_some()));
    // A free place is a free place, and a group that ended leaves its slot under a new key.
    stage.groups.tear(who(0), Torn::Moved);
    let sixth = hold(&mut stage, 6, 1).expect("there's room again");
    assert_eq!(sixth.group, first);
    [4, 5].into_iter().for_each(|number| stage.leave(number));
    assert_eq!(hold(&mut stage, 0, 7), Err(NoHold::NoRoom), "they're still there");
    // Five have no room in a group of four whoever leaves, and no one is taken in for it.
    let five: Vec<_> = (0..5).map(|number| (who(number), &stage.body)).collect();
    let all_five = Hold::new(5, vec![handshake()]).expect("a hold");
    assert_eq!(stage.groups.hold(&all_five, &five, Source::Authored), Err(NoHold::TooMany));
    stage.groups.close();
    let third = hold(&mut stage, 0, 7).expect("their slot is free");
    assert!(third.group.slot == second.slot && third.group != second);
}

#[test]
fn a_ghost_makes_room_when_every_place_is_taken() {
    // Five round the first, and others farther off.
    let mut stage = Stage::new(&std::array::from_fn::<_, 10, _>(|place| {
        let (sin, cos) = sin_cos(place as f32 * 0.4 * PI);
        let far = if place == 0 { 0.0 } else { 0.7 + (place / 6) as f32 };
        (far * sin, far * cos, 0.0)
    }));
    let (group, _) = stage.together(&[0, 1, 2, 3, 4, 5]);
    stage.frame(TICK);
    // Five hold the first, each somewhere else, and are torn out: two at first, and three a tick later.
    let parts = ["shoulder_top_l", "shoulder_top_r", "sternum", "upper_back", "mid_back"];
    let holds: Vec<_> =
        (1..).zip(parts).map(|(one, part)| stage.take(&[grip((one, "palm_r"), (0, part), 0)]).1).collect();
    stage.frame(TICK);
    for number in 1..6 {
        if number == 3 {
            stage.frame(TICK);
        }
        stage.groups.tear(who(number), Torn::Forced);
    }
    stage.frame(TICK);
    let torn = |stage: &Stage| {
        let ended = |hold: &ContactKey| stage.happened(What::Ended(*hold, Why::Torn));
        holds.iter().map(ended).collect::<Vec<_>>()
    };
    // Eight places: one who's there, five ghosts and two who are new.
    stage.join(group, 6);
    stage.join(group, 7);
    stage.frame(TICK);
    assert_eq!(torn(&stage), [false; 5]);
    // The one that has been a ghost for longest goes at once, and no other.
    stage.join(group, 8);
    stage.frame(TICK);
    assert_eq!(torn(&stage), [true, false, false, false, false]);
    stage.join(group, 9);
    stage.frame(TICK);
    assert_eq!(torn(&stage), [true, true, false, false, false]);
}

#[test]
fn feet_stay_where_they_stand_and_a_contact_takes_a_foot_away() {
    let (mut stage, _, _, _) = holding(1.2);
    let clip = |stage: &Stage, anchor| {
        let mut as_clip = stage.actors[0].clone();
        as_clip.drawn = as_clip.clip;
        let drawn = stage.at(0, anchor).point;
        let mut other = Stage::new(&[(0.0, 0.0, 0.0)]);
        other.actors = vec![as_clip];
        drawn.distance(other.at(0, anchor).point)
    };
    stage.frames(20);
    for sole in ["heel_l", "ball_l", "heel_r", "ball_r"] {
        assert!(clip(&stage, sole) < HELD, "{sole} went {} m", clip(&stage, sole));
    }
    // With both feet in the air the reach takes them along.
    stage.actors[0].stands = [0.0; 4];
    stage.frames(20);
    assert!(clip(&stage, "heel_l") > HELD, "{}", clip(&stage, "heel_l"));
    stage.actors[0].stands = [f32::NAN, 7.0, -1.0, 0.0];
    stage.frames(20);
    assert!(clip(&stage, "ball_l") < HELD, "more than all is all, and what's no number is nothing");

    // Whoever stands on both feet can still be led by one of them.
    let (mut stage, _, _) = Stage::pair(0.6);
    let stood = [stage.at(0, "ball_l").point, stage.at(0, "ball_r").point];
    let way = stage.gap((0, "ball_l"), (1, "ball_r"));
    stage.hold(&[grip((0, "ball_l"), (1, "ball_r"), 0)]);
    stage.frames(60);
    let left = stage.gap((0, "ball_l"), (1, "ball_r"));
    assert!(left < way / 2.0, "{left} m are left of {way}");
    assert!(stage.at(0, "ball_l").point.distance(stood[0]) > 0.1, "the foot goes");
    assert!(stage.at(0, "ball_r").point.distance(stood[1]) < 0.02, "and the other stands");
}

#[test]
fn whoever_has_no_hold_left_is_out_once_the_hand_has_let_go() {
    // Not before, and as slowly as the hold says. A hand never goes faster than its way takes.
    for goes in [0, 100] {
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.2, -0.5, 0.0)]);
        let way = stage.hands() / 2.0;
        let (hold, hands) = stage.take(&[HoldContact { goes, ..handshake() }]);
        let shoulder = stage.hold(&[grip((2, "palm_l"), (0, "shoulder_top_l"), 0)]);
        stage.frames(60);
        let first = stage.frames_so_far();
        stage.let_go(hold);
        // They come much nearer meanwhile, which doesn't hurry the hands.
        stage.frames(2);
        stage.actors[1].root.translation.z = 0.4;
        stage.until("left", |stage| stage.groups.seat(who(1)).is_none());
        let ticks = stage.when(What::Ended(hands, Why::Asked))[0] + 1 - first;
        let ramp = (1.4 * way / 0.025).ceil() as u64;
        assert_eq!(ticks, ramp.max(goes.into()), "for {way} m");
        // Whoever is in another stays, and goes with that.
        assert!(stage.is_held(shoulder) && stage.groups.seat(who(0)).is_some());
        stage.let_go(shoulder);
        stage.until("out", |stage| stage.groups.seat(who(0)).is_none());
    }
}

/// What the stage does with `Kept` when somebody leaves by themselves.
#[test]
fn whoever_leaves_keeps_what_is_left() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    let hold = stage.hold(&[handshake()]);
    stage.until_held(hold);
    stage.let_go(hold);
    // The last tick draws them where they were a tick before, so there may be some way to go.
    let mut last = 0.0;
    while stage.groups.seat(who(1)).is_some() {
        stage.frame(TICK);
        if let Some(drawn) =
            stage.groups.groups().first().and_then(|group| Some(*group.drawn(group.members().nth(1)?.0)?))
        {
            last = apart(&drawn, &stage.actors[1].clip);
        }
    }
    stage.frame(TICK);
    assert!(stage.kept.len() <= 2 && last < 0.05, "{last} m were left");
}

/// Two who only stand there join in each other, and what moves them apart begins at their clips.
#[test]
fn whoever_joins_comes_from_their_clip() {
    let mut came_in = 0;
    for turn in 0..12_u8 {
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.15, f32::from(turn) * PI / 6.0)]);
        stage.together(&[0, 1]);
        for _ in 0..40 {
            let before = [0, 1].map(|one| stage.actors[one].drawn);
            stage.frame(TICK);
            for (actor, before) in stage.actors.iter().zip(&before) {
                let went = farthest(&stage, before, &actor.drawn);
                assert!(went < 1.05 * Offset::MOST_WAY, "{turn}: {went} m in a tick");
            }
        }
        came_in += usize::from(stage.actors.iter().any(|actor| apart(&actor.drawn, &actor.clip) > 0.05));
    }
    assert!(came_in > 6, "only {came_in} were moved at all");
}

/// The same with no new clip after the first frame: the group doesn't rest before what's drawn is where the answer is.
///
/// A solve stops with about a millimetre to go, so two ways there end up to 2.5 mm apart, by changes that mean nothing. A
/// group that rests while what's drawn is behind ends 57 mm off, and one that rests before its solves do 30 cm.
#[test]
fn whoever_joins_arrives_without_a_new_clip() {
    for turn in 0..12_u8 {
        let run = |is_still: bool| {
            let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.15, f32::from(turn) * PI / 6.0)]);
            stage.together(&[0, 1]);
            stage.frame(TICK);
            stage.actors.iter_mut().for_each(|actor| actor.is_still = is_still);
            stage.frames(60);
            [stage.actors[0].drawn, stage.actors[1].drawn]
        };
        let (still, anew) = (run(true), run(false));
        for (one, other) in still.iter().zip(&anew) {
            assert!(apart(one, other) < 5e-3, "{turn}: {} m from there", apart(one, other));
        }
    }
}

/// A hand is on its way round somebody as a third joins, metres away: that's no matter of theirs, to the bit.
#[test]
fn whoever_joins_far_away_moves_nobody() {
    let ways = [
        ((0.5, 0.0, 0.0), "palm_l", "upper_back"),
        ((0.0, 0.5, PI), "palm_r", "shoulder_top_r"),
        ((0.0, 0.4, PI), "palm_r", "mid_back"),
    ];
    for (place, hand, part) in ways {
        let run = |joins: Option<usize>| {
            let mut stage = Stage::new(&[(0.0, 0.0, 0.0), place, (5.0, 0.0, 0.0)]);
            let (group, _) = stage.together(&[0, 1]);
            stage.frame(TICK);
            stage.hold(&[grip((0, hand), (1, part), 0)]);
            let mut drawn = Vec::new();
            for tick in 0..60 {
                if joins == Some(tick) {
                    stage.join(group, 2);
                }
                stage.frame(TICK);
                drawn.push([stage.actors[0].drawn, stage.actors[1].drawn]);
            }
            drawn
        };
        let alone = run(None);
        for tick in (2..50).step_by(4) {
            assert!(run(Some(tick)) == alone, "{part}: who joined after {tick} ticks moved them");
        }
    }
}

/// Four who hold on to each other come to stand in each other, bent and turned as they may be, and two shake hands beside
/// them.
#[test]
fn a_heap_costs_nobody_beside_it_their_hold() {
    let mut dice = people::Dice(9);
    let mut trouble = 0;
    for run in 0..30 {
        let places = [(0.0, 0.0), (0.0, 0.75), (4.0, 0.0), (5.0, 0.0), (6.0, 0.0), (7.0, 0.0)];
        let mut stage = Stage::new(&places.map(|(x, z)| (x, z, if z > 0.0 { PI } else { 0.0 })));
        stage.together(&[0, 1, 2, 3, 4, 5]);
        let hands = stage.hold(&[handshake()]);
        for one in 2..5 {
            stage.hold(&[grip((one, "palm_r"), (one + 1, "shoulder_top_l"), 0)]);
        }
        stage.until_held(hands);
        stage.frames(60);
        for actor in &mut stage.actors[2..] {
            actor.root = root(4.0 + 0.12 * dice.next(), 0.12 * dice.next(), PI * dice.next());
            people::turn(&mut actor.clip, SegmentId::Chest, Vec3::X, 0.6 * dice.next());
            people::turn(&mut actor.clip, SegmentId::LeftThigh, Vec3::X, 1.2 * dice.next());
        }
        stage.frames(60);
        trouble += usize::from(stage.events.iter().any(|event| matches!(event.what, What::Waits(_))));
        assert!(stage.hands() < HELD, "{run}: {:?}", stage.events);
    }
    assert!(trouble > 5, "only {trouble} heaps were any");
}

/// How far past its limit the joint is that's farthest, in radians. A clip that's past one itself widens it.
fn past_a_limit(actor: &Actor) -> f32 {
    let limits = actor.body.limits_widened_to(&actor.clip);
    let read = actor.body.read_limits(&actor.drawn);
    let own = |s: usize| limits[s] == actor.body.segment(SegmentId::ALL[s]).limit;
    let past = (0..read.len()).filter(|&s| own(s)).filter_map(|s| read[s]).map(|read| read.past());
    past.fold(0.0, f32::max)
}

/// Somebody joins 10 to 60 cm from one of three who stand hand in hand. Those near make room and take the others along by the
/// hand, and those stay closed on the way, with clips that stand still and that play. Everybody gets there too: no two stay
/// on the wrong side of their hands. And no joint pays for it: one may be past its limit for a moment, but it comes back.
#[test]
fn hands_stay_together_while_somebody_is_made_room_for() {
    let mut dice = people::Dice(21);
    let (mut moved, mut widest) = (0, 0.0_f32);
    // Of these somebody comes to rest on the other side of their hands.
    let turns_back = (true, 2.694_476_6, 0.117_584_586, -1.696_452_1);
    // And of these an ankle, whose limit is broken in every tick by the step that goes first.
    let drifts = (true, 0.367_463_68, 0.162_264_08, 2.100_014_2);
    let drawn = (0..80).map(|run| {
        let (round, share) = (PI * dice.next(), dice.next());
        (run % 2 == 1, round, 0.10 + 0.50 * share * share, PI * dice.next())
    });
    for (run, (plays, round, far, yaw)) in [turns_back, drifts].into_iter().chain(drawn).enumerate() {
        let (sine, cosine) = sin_cos(round);
        let newcomer = (far * sine, far * cosine, yaw);
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.75, 0.0, 0.0), (1.5, 0.0, 0.0), newcomer]);
        let still: Vec<Pose> = stage.actors.iter().map(|actor| actor.clip).collect();
        let mut time = 0.0;
        let mut frame = |stage: &mut Stage| {
            time += 1.0 / 60.0;
            if plays {
                for (member, (actor, still)) in stage.actors.iter_mut().zip(&still).enumerate() {
                    actor.clip = *still;
                    people::sway(&mut actor.clip, member, time);
                }
            }
            stage.frame(TICK);
        };
        let (group, _) = stage.together(&[0, 1, 2]);
        stage.frames(3);
        for one in [0, 1] {
            stage.hold(&[grip((one, "palm_l"), (one + 1, "palm_r"), 0)]);
        }
        (0..90).for_each(|_| frame(&mut stage));
        let before = stage.actors[0].drawn;
        let joins = stage.join(group, 3);
        let mut in_a_row = 0;
        for tick in 0..90 {
            frame(&mut stage);
            let gap = |one: usize| stage.gap((one, "palm_l"), (one + 1, "palm_r"));
            let open = gap(0).max(gap(1));
            assert!(open < 0.02, "{run}, {far} m away, {tick}: {open} m");
            widest = widest.max(open);
            let bent = stage.actors[..3].iter().map(past_a_limit).fold(0.0, f32::max);
            assert!(bent < 0.35, "{run}, {far} m away, {tick}: {bent} past a limit");
            // How far it is for a single tick hangs on next to nothing. That it lasts doesn't.
            in_a_row = if bent > 0.05 { in_a_row + 1 } else { 0 };
            assert!(in_a_row < 4, "{run}, {far} m away, {tick}: {bent} past a limit, for {in_a_row} ticks");
        }
        moved += usize::from(apart(&stage.actors[0].drawn, &before) > 0.05);
        if !plays && !stage.happened(What::Waits(joins)) {
            let deep = (0..3).map(|member| stage.depth(member, 3)).fold(0.0, f32::max);
            assert!(deep < 0.005, "{run}, {far} m away: still {deep} m deep");
        }
    }
    assert!(moved > 30, "only {moved} made room, and hands opened by {widest} m");
}

/// Two holds of one member are open, one a few ticks longer. The oldest goes first, though it's open no farther, and the
/// other has its time from then, however long it was open before.
#[test]
fn of_open_holds_the_oldest_goes_and_the_others_are_counted_anew() {
    let mut second = Vec::new();
    for (oldest, later) in [(0, 0), (1, 0), (0, 8), (1, 8)] {
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (-0.7, 0.0, 0.0), (0.7, 0.0, 0.0)]);
        stage.together(&[0, 1, 2]);
        // Slowly enough that neither hand is still on its way once its ramp is over.
        let comes = |number| if number == oldest { 112 } else { 112 + later };
        let mut contacts =
            [grip((0, "palm_r"), (1, "ball_l"), comes(0)), grip((0, "palm_l"), (2, "ball_r"), comes(1))];
        contacts.rotate_left(oldest);
        let [older, newer] = contacts.map(|contact| stage.hold(&[contact]));
        stage.frames(400);
        let [first, then] = [older, newer].map(|hold| stage.told(hold, HoldNews::Waits)[0]);
        assert!(then >= first + 15, "{oldest}, {later}: {first}, {then}");
        second.push(then);
    }
    assert_eq!(second[0], second[2], "open eight ticks longer or not, it goes when it would have");
}

/// Two that one hold can do without are open: the one that's farther from its place goes first, whichever number it has.
#[test]
fn of_what_one_hold_has_open_the_widest_goes_first() {
    for widest in [0, 1] {
        let far = |number: usize| if number == widest { 0.9 } else { 0.7 };
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (-far(0), 0.0, 0.0), (far(1), 0.0, 0.0)]);
        let can_do_without = |a, b| HoldContact { required: false, ..grip(a, b, 112) };
        let hands =
            [can_do_without((0, "palm_r"), (1, "ball_l")), can_do_without((0, "palm_l"), (2, "ball_r"))];
        let (hold, first) = stage.take(&[hands[0], hands[1], grip((1, "palm_l"), (1, "sternum"), 0)]);
        stage.frames(400);
        let second = ContactKey { contact: ContactId::new(2).expect("a number"), ..first };
        let ended = [first, second].map(|key| stage.when(What::Ended(key, Why::Open))[0]);
        assert!(ended[1 - widest] >= ended[widest] + 15, "{widest}: {ended:?}");
        assert!(stage.is_held(hold));
    }
}

/// A hand goes round somebody whose clip has their arms in the other's, and some of these ways end at the wrong side of one.
/// The next try has another.
#[test]
fn a_hand_that_went_the_wrong_way_finds_another() {
    let mut later = 0;
    for offset in 0..40 {
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.5, 0.0, 0.0)]);
        let still = stage.actors[0].clip;
        let hold = stage.hold(&[grip((1, "palm_r"), (0, "upper_back"), 0)]);
        for frame in 0..150 {
            for (number, actor) in stage.actors.iter_mut().enumerate() {
                actor.clip = still;
                people::sway(&mut actor.clip, number, 0.11 * offset as f32 + frame as f32 / 30.0);
            }
            stage.frame(2 * TICK);
        }
        assert!(stage.is_held(hold), "{offset}: {:?}", stage.news);
        later += usize::from(stage.said(hold).len() > 1);
    }
    assert!(later > 0, "all of them went the right way at once");
}

/// They run off as the hand is on its way, or holds. It doesn't stay out after them.
#[test]
fn a_hand_doesnt_go_after_somebody_who_runs_off() {
    for held in [false, true] {
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.5, PI)]);
        let hold = stage.hold(&[to_shoulder(1)]);
        stage.frames(20);
        if held {
            stage.until_held(hold);
        }
        // At 6 m/s.
        for _ in 0..100 {
            stage.actors[1].root.translation.x += 0.1;
            stage.frame(TICK);
        }
        let left = apart(&stage.actors[0].drawn, &stage.actors[0].clip);
        assert!(left < SAME, "{held}: still {left} m out");
    }
}
