//! Groups as a stage runs them, on made-up people: what's taken, held and let go, who waits, and every way of leaving.

use std::f32::consts::PI;

use sapphire_body::{AnchorId, Body, Frame, ProxyId, SegmentId};
use sapphire_contact::{
    ContactEnd, ContactFlags, ContactKind, ContactLoad, GroupKey, LeftOut, MemberKey, Motion, ProbeDir,
    Request, Source,
};
use sapphire_interaction::{
    Caps, Group, GroupError, GroupEvent, GroupSize, Groups, Kept, Refusal, Torn, Unfit, What, Who, Why, Work,
};
use sapphire_math::Vec3;
use sapphire_math::det::{quat_angle_between, sin_cos};

mod common;
use common::people::apart;
use common::*;

/// How close a hold is, in metres, and how near a pose is to a clip that nothing pulls from.
const HELD: f32 = 0.005;
const SAME: f32 = 0.0005;

/// How far a point of the body lies elsewhere in one of these runs than in the other, at most.
fn differ(one: &[[Pose; 2]], other: &[[Pose; 2]]) -> f32 {
    assert_eq!(one.len(), other.len());
    let each = one.iter().flatten().zip(other.iter().flatten());
    each.map(|(one, other)| apart(one, other)).fold(0.0, f32::max)
}

/// A pair whose hands have met.
fn holding(far: f32) -> (Stage, GroupKey, [MemberKey; 2], Request) {
    let (mut stage, group, members) = Stage::pair(far);
    let hands = handshake(members);
    stage.want(group, &[hands]);
    stage.until("met", |stage| stage.happened(What::Met(key(group, &hands))));
    (stage, group, members, hands)
}

#[test]
fn a_handshake_is_taken_held_and_let_go() {
    let (mut stage, group, members) = Stage::pair(0.75);
    let hands = handshake(members);
    let began = stage.hands();
    assert!(began > 0.2, "their hands hang {began} m apart");
    stage.want(group, &[hands]);
    let mut last = began;
    while !stage.happened(What::Met(key(group, &hands))) {
        stage.frame(TICK);
        assert!(stage.hands() < last + 0.001, "it goes one way");
        last = stage.hands();
    }
    for _ in 0..60 {
        assert!(stage.hands() < HELD, "{} m", stage.hands());
        stage.frame(TICK);
    }
    // Nobody asks for it any more.
    stage.want(group, &[]);
    let ended = What::Ended(key(group, &hands), Why::Asked);
    stage.until("ended", |stage| stage.happened(ended));
    stage.frames(1);
    for actor in &stage.actors {
        assert!(apart(&actor.drawn, &actor.clip) < SAME, "each is back in their clip");
    }
    for number in 0..2 {
        stage.groups.part(who(number));
        assert_eq!(stage.groups.seat(who(number)), None);
    }
    stage.frame(TICK);
    assert!(stage.groups.groups().is_empty());
    let whats: Vec<What> = stage.events.iter().map(|event| event.what).collect();
    let [one, other] = members;
    let left = [What::Left(one, who(0), None), What::Left(other, who(1), None), What::GroupEnded];
    assert_eq!(whats, [&[What::Met(key(group, &hands)), ended], &left[..]].concat());
}

/// Runs a handshake that's asked for, withdrawn and asked for again, in frames of `ticks`, and gives each frame's hands.
fn in_frames_of(ticks: u64) -> (Vec<[Pose; 2]>, Vec<GroupEvent>) {
    let (mut stage, group, members) = Stage::pair(0.75);
    let hands = handshake(members);
    let mut drawn = Vec::new();
    for tick in (0..120).step_by(ticks as usize) {
        match tick {
            0 | 60 => stage.want(group, &[hands]),
            48 => stage.want(group, &[]),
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
    let (mut stage, group, members) = Stage::pair(0.75);
    stage.want(group, &[handshake(members)]);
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
        let (mut stage, group, members) = Stage::pair(0.75);
        stage.want(group, &[handshake(members)]);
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
    let (mut stage, group, _, hands) = holding(0.75);
    let (mut other, ..) = holding(0.75);
    // The first frame still has a tick's weight to blend from.
    assert!(solved_by_time_alone(&mut stage, 50) <= 1);
    other.frames(50);
    let drawn = |stage: &Stage| [stage.actors[0].drawn, stage.actors[1].drawn];
    let differ = differ(&[drawn(&stage)], &[drawn(&other)]);
    assert!(differ < SAME, "{differ} m from what solving gives");
    // Letting go takes its ticks, each of them solved, and is told.
    stage.want(group, &[]);
    let ticks = solved_by_time_alone(&mut stage, 100);
    assert!((9..60).contains(&ticks), "{ticks} frames");
    assert!(stage.happened(What::Ended(key(group, &hands), Why::Asked)));
    assert!(apart(&stage.actors[0].drawn, &stage.actors[0].clip) < 0.0005);
    // One who moves is enough.
    stage.actors[1].root.translation.x += 0.01;
    assert_eq!(solved_by_time_alone(&mut stage, 5), 1);
}

#[test]
fn what_is_counted_goes_on_at_rest() {
    // A hold out of reach is let go after as many ticks, whoever gives a pose.
    let run = |alone: bool| {
        let (mut stage, group, members) = Stage::pair(3.0);
        let hands = handshake(members);
        stage.want(group, &[hands]);
        if alone {
            _ = solved_by_time_alone(&mut stage, 300)
        } else {
            stage.frames(300)
        }
        stage.when(What::Ended(key(group, &hands), Why::Open))
    };
    assert_eq!(run(true).len(), 1);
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
    assert!(solved <= (way / Kept::MOST_WAY) as usize + 3, "{solved} solves for {way} m");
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
            stage.groups.part(who(1))
        } else {
            stage.groups.tear(who(1), Torn::Gone)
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
    let (mut stage, group, members) = Stage::pair(0.75);
    stage.want(group, &[handshake(members)]);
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
    let (mut stage, group, members) = Stage::pair(0.75);
    let hands = handshake(members);
    stage.want(group, &[hands]);
    let Stage { groups, work, actors, .. } = &mut stage;
    for _ in 0..40 {
        groups.settle(|_, _| ());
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
    let is_in_order = |stage: &Stage, group, member, hands: &Request, why| {
        let place = |what| stage.events.iter().position(|event| event.what == what);
        let left = place(What::Left(member, who(1), Some(why))).expect("torn out");
        assert!(left < place(What::Ended(key(group, hands), Why::Torn)).expect("over"));
        let met = place(What::Met(key(group, hands)));
        assert!(met.is_none_or(|met| met < left), "{:?}", stage.events);
        met.map(|met| stage.events[left].tick - stage.events[met].tick)
    };
    // By the group itself, at each tick about the one at which the hold is met.
    let by_itself = |unread_from: i32| {
        let (mut stage, group, members) = Stage::pair(0.75);
        let hands = handshake(members);
        stage.want(group, &[hands]);
        for tick in 1..50 {
            stage.actors[1].clip = if tick < unread_from { standing(1.0) } else { unreadable() };
            stage.frame(TICK);
        }
        is_in_order(&stage, group, members[1], &hands, Torn::Unread)
    };
    let after: Vec<_> = (1..14).map(by_itself).collect();
    assert!(after.contains(&None), "torn out before it's met");
    assert!(after.contains(&Some(0)), "and what's met in that very tick is told: {after:?}");
    // Or when they're told to, with a frame after it that owes no tick yet.
    let told_to = |at: usize| {
        let (mut stage, group, members) = Stage::pair(0.75);
        let hands = handshake(members);
        stage.want(group, &[hands]);
        stage.frames(at);
        stage.frame(TICK / 2);
        stage.groups.tear(who(1), Torn::Gone);
        stage.frame(TICK / 4);
        stage.frame(TICK / 4 - 1);
        stage.frames(30);
        is_in_order(&stage, group, members[1], &hands, Torn::Gone)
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

/// How many ticks a contact takes to let go once it's no longer asked for.
fn lets_go_over(far: f32, hold: impl Fn([MemberKey; 2]) -> Request) -> (u64, f32) {
    let (mut stage, group, members) = Stage::pair(far);
    let hold = hold(members);
    let ends = [hold.contact.spec().a, hold.contact.spec().b].map(|end| match end {
        ContactEnd::Anchor { member, anchor } => (member.slot(), sapphire_body::ANCHORS[anchor.index()]),
        _ => unreachable!(),
    });
    let way = stage.gap(ends[0], ends[1]);
    stage.want(group, &[hold]);
    stage.frames(130);
    assert!(stage.happened(What::Met(key(group, &hold))));
    let first = stage.frames_so_far();
    stage.want(group, &[]);
    let ended = What::Ended(key(group, &hold), Why::Asked);
    stage.until("ended", |stage| stage.happened(ended));
    (stage.when(ended)[0] + 1 - first, way)
}

#[test]
fn a_ramp_is_as_long_as_its_way() {
    let expected = |way: f32| (1.4 * way / 0.025).ceil() as u64;
    // Each hand goes half the way.
    let (ticks, way) = lets_go_over(0.75, handshake);
    assert!(way > 0.4 && ticks == expected(way / 2.0), "{ticks} ticks for {way} m");
    // A hand goes all of it to a shoulder.
    let shoulder = |ticks| move |[a, b]: [MemberKey; 2]| grip(1, (a, "palm_r"), (b, "shoulder_top_l"), ticks);
    let (ticks, way) = lets_go_over(0.5, shoulder(0));
    assert!(ticks == expected(way), "{ticks} ticks for {way} m");
    // Asked for more slowly, it takes that long.
    assert_eq!(lets_go_over(0.5, shoulder(100)).0, 100);
    // Two places on one foot are close, and a touch that's content with that is asked no more.
    let near = |[a, _]: [MemberKey; 2]| {
        let hold = grip(1, (a, "heel_l"), (a, "ball_l"), 0);
        but(hold, |spec| (spec.kind, spec.tolerance) = (ContactKind::Touch, 0.2))
    };
    let (ticks, way) = lets_go_over(0.75, near);
    assert!(expected(way) > 9 && ticks == expected(way), "{ticks} ticks for {way} m");
}

/// Two side by side, whose hands are 0.15 m apart.
fn beside() -> (Stage, GroupKey, [MemberKey; 2]) {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.7, 0.0, 0.0)]);
    let (group, members) = stage.together(&[0, 1]);
    stage.frame(TICK);
    (stage, group, [members[0], members[1]])
}

/// `first` is held, and `next` takes its place. How far `hand` of the second member goes in a tick at most meanwhile, and how
/// many ticks it takes until the first is over.
fn makes_way(
    (mut stage, group, members): (Stage, GroupKey, [MemberKey; 2]),
    hand: &str,
    per_frame: u64,
    first: impl Fn([MemberKey; 2]) -> Request,
    next: impl Fn([MemberKey; 2]) -> Request,
) -> (f32, u64) {
    let (first, next) = (first(members), next(members));
    stage.want(group, &[first]);
    stage.frames(79);
    assert!(stage.happened(What::Met(key(group, &first))));
    let began = stage.frames_so_far();
    stage.want(group, &[next]);
    let ended = What::Ended(key(group, &first), Why::Asked);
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
    // Its number for a touch of one's own feet, the same hand elsewhere, and that on a curve of its own.
    fn own_feet([a, _]: [MemberKey; 2]) -> Request {
        but(grip(1, (a, "heel_l"), (a, "ball_l"), 0), |spec| {
            (spec.generation, spec.kind, spec.tolerance) = (1, ContactKind::Touch, 0.2);
        })
    }
    fn same_hand([a, _]: [MemberKey; 2]) -> Request {
        grip(2, (a, "palm_r"), (a, "thigh_front_r"), 0)
    }
    fn on_a_curve(members: [MemberKey; 2]) -> Request {
        Request { motion: Motion::Follow, ..same_hand(members) }
    }
    let ramp = (1.4 * Stage::pair(0.75).0.hands() / 2.0 / 0.025).ceil() as u64;
    let slow_handshake = |members| Request { let_go_ticks: 60, ..handshake(members) };
    for next in [own_feet as fn([MemberKey; 2]) -> Request, same_hand, on_a_curve] {
        for per_frame in [1, 2, 4] {
            for first in [&handshake as &dyn Fn([MemberKey; 2]) -> Request, &slow_handshake] {
                let (most, ticks) = makes_way(Stage::pair(0.75), "palm_r", per_frame, first, next);
                assert!(most < 0.025, "{most} m a tick");
                assert_eq!(ticks, ramp, "as many as the hands need, in frames of {per_frame}");
            }
        }
    }
    // Side by side their hands have hardly any way: a newcomer that asks for no wait has one in nine ticks, however slowly it
    // was to let go.
    let holds_hands =
        |[a, b]: [MemberKey; 2]| Request { let_go_ticks: 60, ..grip(1, (a, "palm_l"), (b, "palm_r"), 0) };
    let elsewhere = |[a, _]: [MemberKey; 2]| Request {
        motion: Motion::Follow,
        ..grip(2, (a, "palm_l"), (a, "thigh_front_l"), 0)
    };
    let (most, ticks) = makes_way(beside(), "palm_r", 1, holds_hands, elsewhere);
    assert!(most < 0.025, "{most} m a tick");
    assert_eq!(ticks, 9);
}

#[test]
fn a_newcomer_starts_the_same_in_frames_of_one_and_of_four_ticks() {
    // The old one goes in the middle of a frame of four, and the newcomer begins there.
    let run = |per_frame: u64| {
        let (mut stage, group, members) = Stage::pair(0.75);
        let mut drawn = Vec::new();
        for tick in (0..120).step_by(per_frame as usize) {
            match tick {
                0 => stage.want(group, &[handshake(members)]),
                40 => stage.want(group, &[grip(2, (members[0], "palm_r"), (members[0], "thigh_front_r"), 0)]),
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
fn a_wish_asked_for_again_turns_round() {
    let (mut stage, group, _, hands) = holding(0.75);
    stage.want(group, &[]);
    stage.frames(10);
    let half_way = stage.hands();
    assert!(half_way > 0.05, "{half_way}");
    stage.want(group, &[hands]);
    // What's drawn is a tick behind the contacts, so the first of these still goes the old way.
    stage.frames(4);
    assert!(stage.hands() < half_way, "from where it is, not from the clip");
    stage.frames(60);
    assert!(stage.hands() < HELD);
    let hands = key(group, &hands);
    let ends = stage.events.iter().filter(|event| matches!(event.what, What::Ended(..))).count();
    assert_eq!((stage.when(What::Met(hands)).len(), ends), (1, 0), "it's the same hold all along");
}

#[test]
fn a_hold_that_goes_on_under_another_number_never_loosens() {
    let (mut stage, group, _, hands) = holding(0.75);
    let held = stage.actors[0].drawn;
    let other = but(hands, |spec| spec.id = id(2));
    stage.want(group, &[other]);
    // Three frames a tick, so that some are drawn between the tick it's one's and the tick it's the other's.
    for _ in 0..12 {
        stage.frame(TICK / 3);
        assert!(apart(&stage.actors[0].drawn, &held) < 1e-4);
    }
    assert!(stage.happened(What::Ended(key(group, &hands), Why::Asked)));
    assert!(stage.happened(What::Met(key(group, &other))));
}

#[test]
fn what_finds_no_room_gave_way_and_comes_back() {
    let (mut stage, group, members) = Stage::pair(0.75);
    // Twelve supports may hold somebody up.
    let rests = |number: u16| {
        let rest = grip(number, (members[0], "palm_r"), (members[1], "chin"), 0);
        but(rest, |spec| (spec.kind, spec.priority) = (ContactKind::Support, u8::from(number > 1)))
    };
    let all: Vec<_> = (1..=13).map(rests).collect();
    let first = key(group, &all[0]);
    stage.want(group, &all[..1]);
    stage.until("met", |stage| stage.happened(What::Met(first)));
    stage.want(group, &all);
    stage.frames(80);
    assert_eq!(stage.when(What::Ended(first, Why::GaveWay)).len(), 1, "{:?}", stage.events);
    stage.want(group, &all[..1]);
    stage.frames(150);
    assert_eq!(stage.when(What::Met(first)).len(), 2, "it comes back under the same key");
}

/// `request`, which must be had.
fn must(request: Request) -> Request {
    but(request, |spec| spec.flags = spec.flags | ContactFlags::REQUIRED)
}

#[test]
fn a_refused_wish_doesnt_hold_up_the_rest() {
    let (mut stage, group, members) = Stage::pair(0.75);
    let hands = must(handshake(members));
    // The same hand is told to be in two places, and both say they must be had.
    let other = must(grip(2, (members[0], "palm_r"), (members[1], "shoulder_top_l"), 0));
    let left = grip(3, (members[0], "palm_l"), (members[1], "shoulder_top_r"), 0);
    let contacts = [hands, other, left];
    let why = Refusal::Mandatory(LeftOut::Outranked { by: id(1) });
    let refused = What::Refused(key(group, &other), Source::Authored, why);
    for _ in 0..2 {
        stage.want(group, &contacts);
        stage.frames(60);
        assert_eq!(stage.when(refused), [1], "said once, also if the same list comes again");
    }
    for met in [&hands, &left] {
        assert!(stage.happened(What::Met(key(group, met))), "{:?}", stage.events);
    }
    // It comes in by itself once nothing is in its way, and is refused anew once something is.
    stage.want(group, &[other, left]);
    stage.until("met", |stage| stage.happened(What::Met(key(group, &other))));
    let again = but(hands, |spec| spec.generation = 1);
    stage.want(group, &[again, other, left]);
    stage.frames(80);
    assert_eq!(stage.when(refused).len(), 2);
    assert_eq!(stage.when(What::Ended(key(group, &other), Why::GaveWay)).len(), 1);
    assert!(stage.hands() < HELD);
}

#[test]
fn a_mandatory_hold_comes_back_like_an_optional_one() {
    // The game takes a hand elsewhere that the scene has, for so many ticks.
    let run = |ticks: usize, flags: fn(Request) -> Request| {
        let (mut stage, group, members) = Stage::pair(0.75);
        let hands = flags(handshake(members));
        stage.want(group, &[hands]);
        stage.frames(40);
        let elsewhere = flags(grip(2, (members[0], "palm_r"), (members[1], "shoulder_top_r"), 0));
        stage.groups.want(group, Source::Runtime, &[elsewhere]).expect("a list");
        stage.frames(ticks);
        stage.groups.want(group, Source::Runtime, &[]).expect("a list");
        let mut drawn = Vec::new();
        for _ in 0..100 {
            stage.frame(TICK);
            drawn.push(stage.actors[0].drawn);
        }
        assert!(stage.hands() < HELD, "after {ticks} ticks: {} m", stage.hands());
        let is_said = |event: &&GroupEvent| matches!(event.what, What::Refused(..));
        let refused = stage.events.iter().filter(is_said).count();
        stage.events.retain(|event| !is_said(&event));
        (drawn, stage.events, refused)
    };
    for ticks in [1, 40] {
        let (optional, mandatory) = (run(ticks, |request| request), run(ticks, must));
        assert!(optional.0 == mandatory.0, "{ticks} ticks: the same poses, to the bit");
        assert_eq!(optional.1, mandatory.1, "{ticks} ticks");
        assert_eq!((optional.2, mandatory.2), (0, 1), "but that it can't be had is said once");
    }
}

#[test]
fn a_refused_wish_is_the_same_in_frames_of_one_and_of_four_ticks() {
    let run = |ticks: u64| {
        let (mut stage, group, members) = Stage::pair(0.75);
        let other = must(grip(2, (members[0], "palm_r"), (members[1], "shoulder_top_r"), 0));
        let mut drawn = Vec::new();
        for tick in (0..96).step_by(ticks as usize) {
            match tick {
                0 => stage.want(group, &[must(handshake(members)), other]),
                40 => stage.want(group, &[other]),
                _ => {}
            }
            stage.frame(ticks * TICK);
            if (tick + ticks).is_multiple_of(4) {
                drawn.push([stage.actors[0].drawn, stage.actors[1].drawn]);
            }
        }
        drawn
    };
    let differ = differ(&run(1), &run(4));
    assert!(differ < SAME, "{differ} m");
}

#[test]
fn a_number_is_one_sources() {
    let (mut stage, group, members, hands) = holding(0.75);
    let own = |generation| {
        but(grip(1, (members[0], "palm_l"), (members[0], "sternum"), 0), |spec| spec.generation = generation)
    };
    let taken = Err(GroupError::AnothersNumber { contact: id(1), of: Source::Authored });
    let next = stage.groups.next_generation(group, id(1)).expect("a number");
    for request in [hands, own(0), own(next), own(next + 5)] {
        for source in [Source::Runtime, Source::Automatic] {
            assert_eq!(stage.groups.want(group, source, &[request]), taken);
        }
    }
    stage.frames(40);
    assert!(stage.hands() < HELD);
    // Handed from one to the other between two frames, it's the same hold all along.
    stage.want(group, &[]);
    stage.groups.want(group, Source::Runtime, &[hands]).expect("it's free");
    for _ in 0..20 {
        stage.frame(TICK);
        assert!(stage.hands() < HELD);
    }
    assert!(!stage.events.iter().any(|event| matches!(event.what, What::Ended(..))));
}

#[test]
fn a_refusal_says_which_wish_and_whose() {
    let (mut stage, group, members) = Stage::pair(0.75);
    // Two uses of one number. The set goes by the later one.
    let hands = must(handshake(members));
    let elsewhere = |generation| {
        let other = grip(2, (members[0], "palm_r"), (members[1], "shoulder_top_r"), 0);
        must(but(other, |spec| spec.generation = generation))
    };
    let both = [elsewhere(0), elsewhere(1)];
    stage.want(group, &[hands]);
    stage.groups.want(group, Source::Automatic, &both).expect("a list");
    stage.frames(3);
    let refused = |wish: Request, why| What::Refused(key(group, &wish), Source::Automatic, why);
    let why = Refusal::Mandatory(LeftOut::Outranked { by: id(1) });
    assert_eq!(both.map(|wish| stage.when(refused(wish, why)).len()), [0, 1]);
    stage.groups.tear(who(1), Torn::Moved);
    stage.frame(TICK);
    assert_eq!(both.map(|wish| stage.when(refused(wish, Refusal::NotHere)).len()), [1, 1]);
    let whats: Vec<_> = stage.events.iter().map(|event| event.what).collect();
    assert!(whats.contains(&What::Refused(key(group, &hands), Source::Authored, Refusal::NotHere)));
}

#[test]
fn an_open_hold_is_let_go_after_15_ticks_at_15_30_60_and_144() {
    let ended_at = |span: u64, hold: fn([MemberKey; 2]) -> Request| {
        let (mut stage, group, members) = Stage::pair(3.0);
        let hands = hold(members);
        stage.want(group, &[hands]);
        let ended = What::Ended(key(group, &hands), Why::Open);
        let mut home = 0.0_f32;
        for _ in 0..1000 {
            if stage.happened(ended) {
                // It's still wanted, and stays gone.
                for _ in 0..(2 * TICK).div_ceil(span) {
                    stage.frame(span);
                }
                assert!(apart(&stage.actors[0].drawn, &stage.actors[0].clip) < SAME);
                assert!(!stage.happened(What::Met(key(group, &hands))));
                return (stage.when(ended)[0], home);
            }
            // It lies as it does for all of the time that it's open.
            let off = [0, 1].map(|one| {
                let Actor { root, clip, .. } = &stage.actors[one];
                let palm = stage.actors[one].body.anchor(named("palm_r")).expect("a palm");
                let at_rest = root.then(Body::in_model(clip)[palm.segment.index()]).point(palm.point.into());
                stage.at(one, "palm_r").point.distance(at_rest)
            });
            home = off[0].max(off[1]).max(home);
            stage.frame(span);
        }
        panic!("never let go");
    };
    // Both hands go half the way. The other hold is for one hand alone, whose way counts 2 m, however far it is.
    let shoulder: fn([MemberKey; 2]) -> Request = |[a, b]| grip(1, (a, "palm_r"), (b, "shoulder_top_l"), 0);
    let half = Stage::pair(3.0).0.hands() / 2.0;
    for (hold, way) in [(handshake as fn([MemberKey; 2]) -> Request, half), (shoulder, 2.0)] {
        // In from tick 1. The first frame that shows it full is after the tick that follows its last.
        let ramp = (1.4 * way / 0.025_f32).ceil() as u64;
        let (sixty, home) = ended_at(TICK, hold);
        // Back it goes from where it was drawn, which isn't as far.
        let back = (1.4 * home.min(way) / 0.025).ceil() as u64;
        assert!(back < ramp && sixty.abs_diff(1 + ramp + 1 + 15 + back - 1) <= 1, "{sixty}, {ramp}, {back}");
        for span in [4 * TICK, 2 * TICK, (TICK * 60).div_ceil(144)] {
            let (at, _) = ended_at(span, hold);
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
    let (group, members) = stage.together(&[0, 1, 2, 3]);
    stage.frame(TICK);
    let hands = handshake([members[0], members[1]]);
    stage.want(group, &[hands]);
    stage.until("met", |stage| stage.happened(What::Met(key(group, &hands))));
    stage.frames(20);
    let from = stage.frames_so_far();
    for (number, actor) in stage.actors.iter_mut().enumerate() {
        actor.root = root(0.0, 0.01 * number as f32, 0.0);
    }
    let ended = What::Ended(key(group, &hands), Why::Deep);
    stage.until("over", |stage| stage.happened(ended));
    let ticks = stage.when(ended)[0] - from;
    assert!((15..15 + 112).contains(&ticks), "after {ticks}");
    // Whoever is worst off is new again and waits. The two are out of each other then, and hold hands if somebody asks.
    let again = but(hands, |spec| spec.generation = 1);
    stage.want(group, &[again]);
    stage.frames(60);
    assert!(stage.events.iter().any(|event| matches!(event.what, What::Waits(_))), "{:?}", stage.events);
    // They step apart, and it's as if it were the first time.
    for (actor, (x, z, yaw)) in stage.actors.iter_mut().zip(places) {
        actor.root = root(x, z, yaw);
    }
    stage.frames(120);
    assert!(stage.happened(What::Met(key(group, &again))) && stage.hands() < 0.005, "{} m", stage.hands());
}

/// A hand that can't get to its place pulls on all that its body holds. It's let go, and the others stay.
#[test]
fn of_holds_that_are_open_together_the_worst_goes_and_the_others_have_time() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.0, -2.6, 0.0)]);
    let (group, members) = stage.together(&[0, 1, 2]);
    stage.frame(TICK);
    let hands = grip(1, (members[0], "palm_r"), (members[1], "palm_r"), 0);
    let too_far = grip(2, (members[0], "palm_l"), (members[2], "upper_back"), 0);
    stage.want(group, &[hands, too_far]);
    stage.frames(240);
    assert_eq!(stage.when(What::Ended(key(group, &too_far), Why::Open)).len(), 1, "{:?}", stage.events);
    assert!(!stage.happened(What::Ended(key(group, &hands), Why::Open)), "{:?}", stage.events);
    assert!(stage.hands() < 0.005, "{} m", stage.hands());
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
    type Hold = [(usize, &'static str); 2];
    let scenes: [(Vec<_>, Vec<Hold>); 4] = [
        (line(3), to_next(3)),
        (line(6), to_next(6)),
        (behind_one, on_their_back),
        (about_one, on_all_sides),
    ];
    for (scene, (places, holds)) in scenes.iter().enumerate() {
        let mut stage = Stage::new(places);
        let (group, members) = stage.together(&(0..places.len() as u64).collect::<Vec<_>>());
        stage.frame(TICK);
        let wish = |(number, [a, b]): (u16, &[(usize, &str); 2])| {
            grip(number, (members[a.0], a.1), (members[b.0], b.1), 0)
        };
        stage.want(group, &(1..).zip(holds).map(wish).collect::<Vec<_>>());
        stage.frames(70);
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
    let (mut stage, group, members) = Stage::pair(0.4);
    stage.want(group, &[grip(1, (members[0], "palm_r"), (members[1], "mid_back"), 0)]);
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

/// How many of 36 pairs who stand 10 cm apart, turned every way, had bad tries, and how many of those didn't come in within five.
fn on_one_spot(is_cut: bool) -> [usize; 2] {
    let mut found = [0; 2];
    for turn in 0..12_u8 {
        for side in 0..3_u8 {
            let (sin, cos) = sin_cos(f32::from(side) * 0.7);
            let mut stage =
                Stage::new(&[(0.0, 0.0, 0.0), (0.1 * sin, 0.1 * cos, f32::from(turn) * PI / 6.0)]);
            let (_, members) = stage.together(&[0, 1]);
            for _ in 0..5 {
                if is_cut {
                    members.iter().for_each(|&member| stage.groups.groups()[0].cut(member));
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
    let (mut stage, group, members, _) = holding(0.75);
    let behind = |x| Actor { root: root(x, -0.5, 0.0), drawn: standing(1.0), ..stage.actors[0].clone() };
    let (unread, fine) = (behind(0.3 + away), behind(-0.3));
    stage.actors.push(Actor { who: who(2), clip, ..unread });
    stage.actors.push(Actor { who: who(3), ..fine });
    let first = stage.frames_so_far();
    let [waits, comes] = [2, 3].map(|number| stage.join(group, number));
    let mine = grip(5, (comes, "palm_r"), (members[0], "shoulder_top_r"), 0);
    let theirs = grip(6, (waits, "palm_l"), (members[0], "shoulder_top_l"), 0);
    stage.groups.want(group, Source::Runtime, &[mine, theirs]).expect("a list");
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
    assert!(!stage.happened(What::Waits(comes)), "in at the first try");
    // In after the first frame, and taken from the second on.
    let met = stage.when(What::Met(key(group, &mine)))[0];
    assert!((first + ramp..=first + ramp + 3).contains(&met), "{met}, from {first} on");
    // Once they can be read they're tried at once.
    let first = stage.frames_so_far();
    stage.actors[2].clip = standing(1.0);
    stage.actors[2].drawn = standing(1.0);
    stage.actors[2].root = root(0.3, -0.5, 0.0);
    stage.until("met", |stage| stage.happened(What::Met(key(group, &theirs))));
    let met = stage.when(What::Met(key(group, &theirs)))[0];
    assert!((first + ramp..=first + ramp + 3).contains(&met), "{met}, from {first} on with {ramp}");
}

/// Three in a group: the second holds the first's right hand, and the third has a hand on the first's left shoulder.
fn three() -> (Stage, GroupKey, [MemberKey; 3], [Request; 2]) {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.2, -0.5, 0.0)]);
    let (group, members) = stage.together(&[0, 1, 2]);
    stage.frame(TICK);
    let shoulder = grip(2, (members[2], "palm_l"), (members[0], "shoulder_top_l"), 0);
    let holds = [handshake([members[0], members[1]]), shoulder];
    stage.want(group, &holds);
    stage.until("met", |stage| holds.iter().all(|hold| stage.happened(What::Met(key(group, hold)))));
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
            let (mut stage, group, members, [hands, shoulder]) = three();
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
            assert!(stage.happened(What::Ended(key(group, &hands), Why::Torn)));
            assert_eq!(stage.happened(What::Ended(key(group, &shoulder), Why::Torn)), lost == 0);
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
    let (mut stage, group, members, [hands, _]) = three();
    stage.want(group, &[hands]);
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

/// One has walked away from where their group began, and two join on the other side of that. Letting them in moves the group's
/// origin to the two, whom most others are near, and then the first is too far off. Nobody moves meanwhile.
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
    #[derive(Clone, Copy, Debug)]
    enum Way {
        Part,
        Tear(Torn),
    }
    use Way::{Part, Tear};
    for (way, is_kept, ghost_ticks, why) in [
        (Part, false, None, Why::Asked),
        (Tear(Torn::Forced), true, Some(18), Why::Torn),
        (Tear(Torn::Fell), true, Some(18), Why::Torn),
        (Tear(Torn::Gone), false, Some(18), Why::Torn),
        (Tear(Torn::Moved), false, Some(0), Why::Torn),
    ] {
        let (mut stage, group, members, hands) = holding(0.75);
        let first = stage.frames_so_far();
        match way {
            Part => stage.groups.part(who(1)),
            Tear(why) => stage.groups.tear(who(1), why),
        }
        let is_still_in = stage.groups.seat(who(1)).is_some();
        assert_eq!(is_still_in, ghost_ticks.is_none(), "{way:?}");
        stage.kept.clear();
        stage.frame(TICK);
        assert_eq!(stage.kept.len(), usize::from(is_kept), "{way:?}");
        let ended = What::Ended(key(group, &hands), why);
        let how = if let Tear(why) = way { Some(why) } else { None };
        let left = What::Left(members[1], who(1), how);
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
fn no_wish_names_a_ghost() {
    let (mut stage, group, members, hands) = holding(0.75);
    // One in force, and one that waits for the same hand.
    let waits =
        but(grip(2, (members[0], "palm_r"), (members[1], "shoulder_top_l"), 0), |spec| spec.priority = 1);
    let own = grip(3, (members[0], "palm_l"), (members[0], "sternum"), 0);
    stage.want(group, &[hands, waits, own]);
    stage.frame(TICK);
    stage.groups.tear(who(1), Torn::Fell);
    stage.frame(TICK);
    let refused = |hold: Request| What::Refused(key(group, &hold), Source::Authored, Refusal::NotHere);
    assert_eq!([hands, waits, own].map(|hold| stage.when(refused(hold)).len()), [1, 1, 0]);
    // Asked for later, while the ghost is there and afterwards.
    for times in 2..4 {
        stage.want(group, &[hands, waits, own]);
        stage.frames(20);
        assert_eq!([hands, waits, own].map(|hold| stage.when(refused(hold)).len()), [times, times, 0]);
    }
    stage.frames(40);
    assert!(stage.happened(What::Met(key(group, &own))), "and it held up nothing else");
    assert!(!stage.happened(What::Met(key(group, &waits))));
}

#[test]
fn a_ghost_is_gone_after_18_ticks_at_most() {
    // Where the hand has hardly any way it's nine.
    let (mut stage, group, [a, b]) = beside();
    let near = grip(1, (a, "palm_l"), (b, "palm_r"), 0);
    stage.want(group, &[near]);
    stage.frames(40);
    let first = stage.frames_so_far();
    stage.groups.tear(who(1), Torn::Gone);
    stage.frames(20);
    assert_eq!(stage.when(What::Ended(key(group, &near), Why::Torn)), [first + 8]);
    // However slowly the hand was already letting go.
    for was_letting_go in [0, 5] {
        let (mut stage, group, members) = Stage::pair(0.75);
        let hands = Request { let_go_ticks: 100, ..handshake(members) };
        stage.want(group, &[hands]);
        stage.frames(40);
        if was_letting_go > 0 {
            stage.want(group, &[]);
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
        assert_eq!(stage.when(What::Ended(key(group, &hands), Why::Torn)), [first + 17]);
        stage.frame(TICK);
        assert!(apart(&stage.actors[0].drawn, &stage.actors[0].clip) < SAME);
    }
}

#[test]
fn a_ghost_is_in_nobodys_way() {
    // They stand so near that both are pushed aside.
    let (mut stage, group, members) = Stage::pair(0.2);
    let shoulder = grip(1, (members[0], "palm_r"), (members[1], "shoulder_top_l"), 0);
    stage.want(group, &[shoulder]);
    stage.until("met", |stage| stage.happened(What::Met(key(group, &shoulder))));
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
    assert!(!stage.happened(What::Ended(key(group, &shoulder), Why::Torn)), "the ghost is still held");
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
            groups.settle(|_, _| ());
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
    let (mut stage, group, members, hands) = holding(0.75);
    let third = Actor { who: who(2), root: root(-0.5, 0.75, PI), ..stage.actors[0].clone() };
    stage.actors.push(third);
    let already = stage.groups.create_group().expect("room");
    let join = |stage: &mut Stage, group, number| {
        let body = stage.body.clone();
        stage.groups.add_member(group, who(number), &body)
    };
    assert_eq!(join(&mut stage, already, 1), Err(GroupError::AlreadyInGroup(group)));
    stage.groups.tear(who(1), Torn::Forced);
    let moved = join(&mut stage, already, 1).expect("they're free");
    let other = join(&mut stage, already, 2).expect("a place");
    assert_eq!(stage.groups.seat(who(1)), Some((already, moved)));
    stage.frame(TICK);
    let again = grip(1, (moved, "palm_l"), (other, "shoulder_top_r"), 0);
    stage.want(already, &[again]);
    stage.frame(TICK);
    assert!(!stage.happened(What::Ended(key(group, &hands), Why::Torn)), "their ghost still holds the first");
    stage.frames(60);
    assert!(stage.happened(What::Ended(key(group, &hands), Why::Torn)));
    assert!(stage.happened(What::Met(key(already, &again))));

    // Back in the group where their ghost is: that goes first, and the old key isn't theirs.
    let (mut stage, group, members_then, hands) = holding(0.75);
    let first = stage.frames_so_far();
    stage.groups.tear(who(1), Torn::Forced);
    let back = join(&mut stage, group, 1).expect("they're free");
    assert_ne!(back, members_then[1]);
    stage.frame(TICK);
    assert_eq!(stage.when(What::Ended(key(group, &hands), Why::Torn)), [first]);
    let once_more = but(handshake([members[0], back]), |spec| spec.generation = 1);
    assert_eq!(stage.groups.next_generation(group, id(1)), Some(1));
    stage.want(group, &[once_more]);
    stage.until("met", |stage| stage.happened(What::Met(key(group, &once_more))));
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
    let shoulder = |[a, b]: [MemberKey; 2]| grip(1, (a, "palm_r"), (b, "shoulder_top_l"), 0);
    type Hold<'a> = &'a dyn Fn([MemberKey; 2]) -> Request;
    let holds: [(f32, usize, Hold<'_>); 2] = [(0.75, 1, &handshake), (0.5, 0, &shoulder)];
    for (far, leaver, hold) in holds {
        let (mut stage, group, members) = Stage::pair(far);
        stage.want(group, &[hold(members)]);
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
    stage.groups.settle(|who, left| kept.push((who, left)));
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
    let shoulder = |[a, b]: [MemberKey; 2]| grip(1, (a, "palm_r"), (b, "shoulder_top_l"), 0);
    type Hold<'a> = &'a dyn Fn([MemberKey; 2]) -> Request;
    let holds: [(f32, Hold<'_>); 2] = [(0.75, &handshake), (0.5, &shoulder)];
    let back =
        [Goes::Back { holds: false }, Goes::Back { holds: true }, Goes::BackAnotherSize, Goes::BothBack];
    for goes in back.into_iter().chain([Goes::ForSomebodyElse, Goes::Moved]) {
        for ((far, hold), after) in holds.iter().flat_map(|hold| [0, 1, 5, 12].map(|after| (hold, after))) {
            // Two more pairs for whoever needs a full house, and those who come later, all of them far away.
            let pairs = [(4.0, 0.0, 0.0), (4.0, 0.5, PI), (6.0, 0.0, 0.0), (6.0, 0.5, PI)];
            let aside = pairs.into_iter().chain((4..7).map(|place| (2.0 * place as f32, 0.0, 0.0)));
            let places: Vec<_> = [(0.0, 0.0, 0.0), (0.0, *far, PI)].into_iter().chain(aside).collect();
            let mut stage = Stage::new(&places);
            let mut clips: Vec<_> = stage.actors.iter().map(|actor| actor.clip).collect();
            let first = if matches!(goes, Goes::ForSomebodyElse) { 6 } else { 2 };
            let (group, members) = stage.together(&(0..first).collect::<Vec<_>>());
            stage.frame(TICK);
            let held = hold([members[0], members[1]]);
            let mut wishes = vec![held];
            for (number, pair) in (2..).zip(members[2..].chunks(2)) {
                wishes.push(grip(number, (pair[0], "palm_r"), (pair[1], "shoulder_top_l"), 0));
            }
            stage.want(group, &wishes);
            stage.until("met", |stage| stage.happened(What::Met(key(group, &held))));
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
            let ended = What::Ended(key(group, &held), Why::Torn);
            assert!(is_moved || !stage.happened(ended), "the ghost is still held");
            match goes {
                Goes::Moved => {}
                Goes::Back { holds } => {
                    let back = stage.join(group, 1);
                    if holds {
                        let again = but(hold([members[0], back]), |spec| spec.generation = 1);
                        stage.want(group, &[again]);
                    }
                }
                Goes::BackAnotherSize => {
                    kept.clear();
                    stage.resize(1, 0.8);
                    clips[1] = stage.actors[1].clip;
                    let back = stage.join(group, 1);
                    stage.want(group, &[but(hold([members[0], back]), |spec| spec.generation = 1)]);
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
            assert!(fastest < paces * Kept::MOST_WAY, "{goes:?}, {far} m, after {after}: {fastest} m a tick");
        }
    }
}

/// Everybody's pose after a handshake is taken and held, with the two moved by `x` and `z` from where they were.
fn held_at(x: f32, z: f32) -> [Pose; 2] {
    let mut stage = Stage::new(&[(x, z, 0.0), (x, z + 0.75, PI)]);
    let (group, members) = stage.together(&[0, 1]);
    stage.frame(TICK);
    stage.want(group, &[handshake([members[0], members[1]])]);
    stage.frames(40);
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
            for (pair, (group, members)) in &made {
                let shoulder = grip(1, (members[0], "palm_l"), (members[1], "shoulder_top_r"), 0);
                let hold = [handshake([members[0], members[1]]), shoulder][*pair];
                stage.want(*group, &[hold]);
            }
        }
        let Stage { groups, work, actors, .. } = &mut stage;
        groups.settle(|_, _| ());
        groups.groups().iter_mut().for_each(|group| pose(group, actors, TICK));
        solve(groups.groups(), work);
        groups.groups().iter().for_each(|group| read(group, actors));
        groups.close();
        for (pair, _) in &made {
            drawn[*pair].extend(numbers[*pair].map(|number| actors[number as usize].drawn));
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
fn an_old_runs_key_is_stale() {
    let (mut stage, group, members, hands) = holding(0.75);
    stage.groups.tear(who(0), Torn::Fell);
    // Even into the same run again.
    for run in [8, 7] {
        stage.groups.restart(run);
        assert_eq!(stage.groups.seat(who(1)), None);
        let next = stage.groups.create_group().expect("room");
        assert_ne!(next, group);
        let body = stage.body.clone();
        assert_eq!(stage.groups.add_member(group, who(1), &body), Err(GroupError::NoGroup));
        assert_eq!(stage.groups.want(group, Source::Runtime, &[hands]), Err(GroupError::NoGroup));
        assert_eq!(stage.groups.next_generation(group, id(1)), None);
    }
    stage.kept.clear();
    stage.frame(TICK);
    assert!(stage.kept.is_empty() && stage.groups.events().is_empty());
    // A member's key is of its seat, and somebody who left is nobody's.
    let (group, members_now) = stage.together(&[0, 1]);
    assert_eq!(members_now, members, "a new group counts anew, under a key of its own");
    stage.groups.tear(who(0), Torn::Moved);
    stage.join(group, 0);
    stage.want(group, &[hands]);
    stage.frame(TICK);
    let refused = What::Refused(key(group, &hands), Source::Authored, Refusal::NotHere);
    assert!(stage.happened(refused));
}

#[test]
fn what_no_group_can_hold_is_refused_by_name() {
    let (mut stage, group, members, hands) = holding(0.75);
    let [a, b] = members;
    let with = |change: &dyn Fn(&mut sapphire_contact::ContactSpec)| {
        but(grip(9, (a, "palm_l"), (b, "chin"), 9), change)
    };
    let world = ContactEnd::World { dir: ProbeDir::Down, reach: 1.0 };
    let prop = sapphire_contact::PropKey::new(0, 1).expect("a slot");
    let prop =
        ContactEnd::PropAnchor { prop, anchor: sapphire_contact::PropAnchorId::new(0).expect("an anchor") };
    let half = ContactLoad::from_share(0.5).expect("a share");
    let own = ContactEnd::Anchor { member: a, anchor: AnchorId::new(80).expect("a number") };
    let cases: [(Request, Unfit); 8] = [
        (with(&|spec| (spec.kind, spec.effector_end) = (ContactKind::KeepOut, None)), Unfit::KeepOut),
        (with(&|spec| spec.b = world), Unfit::World),
        (with(&|spec| spec.b = prop), Unfit::Prop),
        (with(&|spec| spec.weight = half), Unfit::PartWeight),
        (Request { let_go_ticks: 301, ..with(&|_| ()) }, Unfit::TooSlow),
        (Request { make_way_ticks: 301, ..with(&|_| ()) }, Unfit::TooSlow),
        (Request { motion: Motion::Ramp { ticks: 301 }, ..with(&|_| ()) }, Unfit::TooSlow),
        (with(&|spec| spec.b = own), Unfit::NoAnchor),
    ];
    for (request, why) in cases {
        let refused = stage.groups.want(group, Source::Authored, &[hands, request]);
        assert_eq!(refused, Err(GroupError::CantHold { contact: id(9), why }));
    }
    // A curve may pass through part weight.
    let curve = Request { motion: Motion::Follow, ..with(&|spec| spec.weight = half) };
    let slowest = Request { motion: Motion::Ramp { ticks: 300 }, let_go_ticks: 300, ..with(&|_| ()) };
    let many: Vec<_> = (0..97).map(|number| but(hands, |spec| spec.id = id(100 + number))).collect();
    assert_eq!(stage.groups.want(group, Source::Authored, &many), Err(GroupError::TooMany(Source::Authored)));
    for fine in [curve, slowest] {
        assert_eq!(stage.groups.want(group, Source::Automatic, &[fine]), Ok(()));
    }
    stage.groups.want(group, Source::Automatic, &[]).expect("a list");
    // One generation is one contact.
    let other = but(hands, |spec| spec.priority = 3);
    let twice = stage.groups.want(group, Source::Authored, &[hands, other]);
    assert_eq!(twice, Err(GroupError::AskedTwice(id(1))));
    assert_eq!(stage.groups.want(group, Source::Authored, &[hands, hands]), Ok(()));
    // Through all of it the old lists stood.
    stage.frames(40);
    assert!(stage.hands() < HELD);
    assert!(!stage.events.iter().any(|event| matches!(event.what, What::Ended(..) | What::Refused(..))));
}

#[test]
fn past_a_cap_nobody_joins_and_nobody_is_dropped() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0); 8]);
    let caps = Caps { groups: 2, size: GroupSize::Four, all_members: 6 };
    stage.groups = Groups::new(1, caps);
    let (first, _) = stage.together(&[0, 1, 2, 3]);
    let (second, _) = stage.together(&[4, 5]);
    let body = stage.body.clone();
    assert_eq!(stage.groups.create_group(), Err(GroupError::TooManyGroups));
    assert_eq!(stage.groups.add_member(first, who(6), &body), Err(GroupError::GroupIsFull));
    assert_eq!(stage.groups.add_member(second, who(6), &body), Err(GroupError::TooManyMembers));
    assert!((0..6).all(|number| stage.groups.seat(who(number)).is_some()));
    // A free place is a free place, and a group that ended leaves its slot under a new key.
    stage.groups.tear(who(0), Torn::Moved);
    stage.join(first, 6);
    for number in [4, 5] {
        stage.groups.part(who(number));
    }
    stage.groups.close();
    let third = stage.groups.create_group().expect("its slot is free");
    assert!(third.slot == second.slot && third != second);
}

#[test]
fn a_ghost_makes_room_when_every_place_is_taken() {
    let mut stage = Stage::new(&std::array::from_fn::<_, 10, _>(|place| (0.8 * place as f32, 0.0, 0.0)));
    let (group, members) = stage.together(&[0, 1, 2, 3, 4, 5]);
    stage.frame(TICK);
    // Five hold the first, each somewhere else, and are torn out: two at first, and three a tick later.
    let parts = ["shoulder_top_l", "shoulder_top_r", "sternum", "upper_back", "mid_back"];
    let hold = |(number, part)| grip(number, (members[usize::from(number)], "palm_r"), (members[0], part), 0);
    let holds: Vec<_> = (1..).zip(parts).map(hold).collect();
    stage.want(group, &holds);
    stage.frame(TICK);
    for number in 1..6 {
        if number == 3 {
            stage.frame(TICK);
        }
        stage.groups.tear(who(number), Torn::Forced);
    }
    stage.frame(TICK);
    let torn = |stage: &Stage| {
        let ended = |hold: &Request| stage.happened(What::Ended(key(group, hold), Why::Torn));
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
    let (mut stage, group, members) = Stage::pair(0.6);
    let step = grip(1, (members[0], "ball_l"), (members[1], "ball_r"), 0);
    let stood = [stage.at(0, "ball_l").point, stage.at(0, "ball_r").point];
    let way = stage.gap((0, "ball_l"), (1, "ball_r"));
    stage.want(group, &[step]);
    stage.frames(60);
    let left = stage.gap((0, "ball_l"), (1, "ball_r"));
    assert!(left < way / 2.0, "{left} m are left of {way}");
    // Of two contacts by one foot the firmer says how much of it is taken.
    let lightly = ContactLoad::from_share(0.02).expect("a share");
    let also = grip(2, (members[0], "heel_l"), (members[1], "heel_r"), 0);
    let also = but(also, |spec| (spec.kind, spec.weight) = (ContactKind::Touch, lightly));
    stage.want(group, &[step, Request { motion: Motion::Follow, ..also }]);
    stage.frames(20);
    let with_both = stage.gap((0, "ball_l"), (1, "ball_r"));
    assert!((with_both - left).abs() < 0.01, "{with_both} m against {left}");
    assert!(stage.at(0, "ball_l").point.distance(stood[0]) > 0.1, "the foot goes");
    assert!(stage.at(0, "ball_r").point.distance(stood[1]) < 0.02, "and the other stands");
}

#[test]
fn whoever_parts_is_out_at_the_pace_of_their_hands() {
    // However slowly the hold was asked to let go, and also if it already does.
    for lets_go in [0, 20] {
        let (mut stage, group, members) = Stage::pair(0.75);
        let way = stage.hands() / 2.0;
        let hands = Request { let_go_ticks: 300, ..handshake(members) };
        stage.want(group, &[hands]);
        stage.frames(40);
        if lets_go > 0 {
            stage.want(group, &[]);
            stage.frames(lets_go);
        }
        let first = stage.frames_so_far();
        stage.groups.part(who(1));
        // They come much nearer meanwhile, which doesn't hurry the hands.
        stage.frames(2);
        stage.actors[1].root.translation.z = 0.4;
        stage.until("left", |stage| stage.groups.seat(who(1)).is_none());
        let ended = What::Ended(key(group, &hands), Why::Asked);
        let ticks = stage.when(ended)[0] + 1 - first;
        let ramp = (1.4 * way / 0.025).ceil() as u64;
        assert!((ramp - 2..=ramp).contains(&ticks), "{ticks} ticks for {way} m");
    }
}

/// What the stage does with `Kept` when somebody leaves by themselves.
#[test]
fn whoever_parts_keeps_what_is_left() {
    let (mut stage, _, _, _) = holding(0.75);
    // Held in place by nobody's clip: they part, and as the last tick is drawn there's still some way to go.
    stage.groups.part(who(1));
    stage.until("left", |stage| stage.groups.seat(who(1)).is_none());
    let left = apart(&stage.actors[1].drawn, &stage.actors[1].clip);
    stage.frame(TICK);
    assert_eq!(stage.kept.len(), usize::from(left > 1e-4), "{left} m were left");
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
                assert!(went < 1.05 * Kept::MOST_WAY, "{turn}: {went} m in a tick");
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
            let (group, members) = stage.together(&[0, 1]);
            stage.frame(TICK);
            stage.want(group, &[grip(1, (members[0], hand), (members[1], part), 0)]);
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
        let (group, members) = stage.together(&[0, 1, 2, 3, 4, 5]);
        let hands = handshake([members[0], members[1]]);
        let mut wishes = vec![hands];
        for (number, pair) in (2..).zip(members[2..].windows(2)) {
            wishes.push(grip(number, (pair[0], "palm_r"), (pair[1], "shoulder_top_l"), 0));
        }
        stage.want(group, &wishes);
        stage.until("met", |stage| stage.happened(What::Met(key(group, &hands))));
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
        let (group, members) = stage.together(&[0, 1, 2]);
        stage.frames(3);
        let hand =
            |number, one: usize| grip(number, (members[one], "palm_l"), (members[one + 1], "palm_r"), 0);
        stage.want(group, &[hand(1, 0), hand(2, 1)]);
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

/// Two holds of one member are open, one a few ticks longer. The least important goes first, though it's open no farther, and
/// the other has its time from then, however long it was open before.
#[test]
fn of_open_holds_the_least_important_goes_and_the_others_are_counted_anew() {
    let mut after = [[0_u64; 2]; 2];
    for (least, later) in [(0, 0), (1, 0), (0, 8), (1, 8)] {
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 3.0, PI), (0.0, -3.0, 0.0)]);
        // The longest way has a ramp of 112 ticks.
        let comes = |number| if number == least { 0 } else { 112 + later };
        let (group, members) = stage.together(&[0, 1, 2]);
        stage.frame(TICK);
        let important = |hold, number: usize| but(hold, |spec| spec.priority = u8::from(number != least));
        let holds = [
            important(grip(1, (members[0], "palm_r"), (members[1], "sternum"), comes(0)), 0),
            important(grip(2, (members[0], "palm_l"), (members[2], "mid_back"), comes(1)), 1),
        ];
        stage.want(group, &holds);
        stage.frames(300);
        let ended = holds.map(|hold| stage.when(What::Ended(key(group, &hold), Why::Open)));
        assert!(ended.iter().all(|ended| ended.len() == 1), "{ended:?}");
        let more = ended[1 - least][0] - ended[least][0];
        assert!(more >= 15, "{least}, {later}: {ended:?}");
        after[least][usize::from(later > 0)] = more;
    }
    for [at_once, later] in after {
        // Eight ticks fewer, if what it was open for before counted. Not to the tick: the poses that
        // it's let go from aren't the same.
        assert!(
            at_once.abs_diff(later) <= 3,
            "after the first, the second goes when it would have: {after:?}"
        );
    }
}

/// Two holds of one member are open and matter as much: the one that's farther from its place goes first, whichever number
/// it has.
#[test]
fn of_open_holds_that_matter_as_much_the_widest_goes_first() {
    for widest in [0, 1] {
        let far = |number: usize| if number == widest { 3.0 } else { 2.0 };
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, far(0), PI), (0.0, -far(1), 0.0)]);
        let (group, members) = stage.together(&[0, 1, 2]);
        stage.frame(TICK);
        let holds = [
            grip(1, (members[0], "palm_r"), (members[1], "sternum"), 112),
            grip(2, (members[0], "palm_l"), (members[2], "mid_back"), 112),
        ];
        stage.want(group, &holds);
        stage.frames(300);
        let ended = holds.map(|hold| stage.when(What::Ended(key(group, &hold), Why::Open)));
        assert_eq!(ended[widest].len(), 1, "{ended:?}");
        assert!(ended[1 - widest].iter().all(|&tick| tick >= ended[widest][0] + 15), "{widest}: {ended:?}");
    }
}
