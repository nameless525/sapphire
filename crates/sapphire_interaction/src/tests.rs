//! Calls in an order that nobody would think of, and what has to hold after each.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::PI;

use sapphire_body::{Frame, SegmentId};
use sapphire_contact::{ContactEnd, ContactFlags, ContactKey, GroupKey, MemberKey, Request, Source};
use sapphire_contact_solver::Room;
use sapphire_math::det::{quat_angle_between, quat_from_axis_angle, quat_mul};
use sapphire_math::{Pcg32, Vec3};

use crate::group::{LONGEST_GHOST, Seat, Standing, has_let_go};
use crate::{Caps, Group, GroupEvent, Groups, Kept, Torn, What, Who, Why, Work};

#[path = "../tests/common/mod.rs"]
mod common;
use common::*;

const PEOPLE: u32 = 8;
const CAPS_HERE: Caps = Caps { groups: 3, members: 4, all_members: 7 };

/// What the events have said so far.
#[derive(Default)]
struct Told {
    met: BTreeSet<ContactKey>,
    ended: BTreeSet<ContactKey>,
    /// Every contact that was seen in force.
    seen: BTreeSet<ContactKey>,
    /// Everybody who was seen in a group, by their key there, until they were said to have left.
    inside: BTreeMap<(GroupKey, MemberKey), Who>,
    over: BTreeSet<GroupKey>,
    gave_way: usize,
}

impl Told {
    fn hear(&mut self, events: &[GroupEvent]) {
        for event in events {
            assert!(!self.over.contains(&event.group), "a word from a group that's over: {event:?}");
            match event.what {
                What::Met(key) => {
                    assert!(!self.ended.contains(&key) && self.met.insert(key), "met too often: {key:?}");
                }
                // It made way for another, and is still wanted: it may come back as if it were new. No other may.
                What::Ended(key, Why::GaveWay) => {
                    assert!(!self.ended.contains(&key), "ended twice: {key:?}");
                    self.seen.remove(&key);
                    self.met.remove(&key);
                    self.gave_way += 1;
                }
                What::Ended(key, _) => assert!(self.ended.insert(key), "ended twice: {key:?}"),
                What::Left(member, who, _) => {
                    let gone = self.inside.remove(&(event.group, member));
                    assert!(gone.is_none_or(|gone| gone == who), "{event:?}");
                }
                What::GroupEnded => assert!(self.over.insert(event.group)),
                What::Waits(_) | What::Refused(..) => {}
            }
        }
    }
}

/// What holds after any call.
fn check(groups: &mut Groups) {
    let mut somewhere = BTreeSet::new();
    let mut living = 0;
    for group in groups.groups() {
        let members = group.members().count();
        assert!(members <= usize::from(CAPS_HERE.members));
        assert!(group.seats.iter().flatten().count() <= CAPS_HERE.seats());
        living += members;
        for (_, who) in group.members() {
            assert!(somewhere.insert(who.number), "{who:?} is in two places");
        }
        let seat = |member: MemberKey| group.seats[member.slot()].as_ref().filter(|seat| seat.key == member);
        let on = |end: &ContactEnd| match *end {
            ContactEnd::Anchor { member, .. } => member,
            _ => unreachable!("no group takes these"),
        };
        for spec in group.wishes.all() {
            for member in [&spec.a, &spec.b].map(on) {
                let asked = seat(member).expect("a wish on somebody who's gone");
                assert!(
                    !asked.is_ghost() && asked.standing != Standing::Parting,
                    "a wish on somebody on the way out"
                );
            }
        }
        for row in group.contacts.rows() {
            for member in [&row.contact().spec().a, &row.contact().spec().b].map(on) {
                assert!(seat(member).is_some(), "a contact on nobody");
            }
        }
        for seat in group.seats.iter().flatten() {
            if let Standing::Ghost { since } = seat.standing {
                let has_been = group.clock.tick() - since;
                assert!(has_been <= u64::from(LONGEST_GHOST), "a ghost for {has_been} ticks");
            }
            let is_finite = |f: &Frame| f.translation.is_finite() && f.rotation.is_finite();
            let is_in = matches!(seat.standing, Standing::In | Standing::Parting);
            assert!(!is_in || seat.drawn.iter().all(is_finite), "somebody is drawn nowhere");
        }
    }
    assert!(living <= usize::from(CAPS_HERE.all_members));
}

/// What holds between two frames: whoever nobody holds is gone, and what's no longer in force was said to have ended.
fn check_closed(groups: &mut Groups, told: &mut Told) {
    let mut now = BTreeSet::new();
    let mut inside = BTreeMap::new();
    for group in groups.groups() {
        let goes = |seat: &&Seat| seat.is_ghost() || seat.standing == Standing::Parting;
        for seat in group.seats.iter().flatten().filter(goes) {
            let is_on = |row: &&sapphire_contact::Row| {
                !has_let_go(row) && crate::wishes::names(row.contact().spec(), seat.key)
            };
            assert!(group.contacts.rows().iter().any(|row| is_on(&row)), "{:?} keeps a seat", seat.standing);
        }
        now.extend(group.contacts.rows().iter().filter(|row| !has_let_go(row)).map(|row| row.key()));
        let key = group.key();
        inside.extend(group.members().map(|(member, who)| ((key, member), who)));
    }
    told.seen.extend(&now);
    // One that takes over another's weight can be met and over within one frame, if its group ends in that.
    told.seen.extend(&told.met);
    for key in &told.seen {
        assert_eq!(told.ended.contains(key), !now.contains(key), "{key:?}");
    }
    told.inside.extend(&inside);
    assert_eq!(told.inside, inside, "somebody went without a word");
}

fn some<T: Copy>(random: &mut Pcg32, of: &[T]) -> Option<T> {
    (!of.is_empty()).then(|| of[random.below(of.len() as u32) as usize])
}

/// A list of wishes on `keys`, some of which may be old ones.
fn wishes(
    random: &mut Pcg32,
    groups: &Groups,
    group: GroupKey,
    source: Source,
    keys: &[MemberKey],
) -> Vec<Request> {
    const HANDS: [&str; 2] = ["palm_l", "palm_r"];
    const PARTS: [&str; 6] = ["palm_l", "palm_r", "shoulder_top_l", "shoulder_top_r", "sternum", "mid_back"];
    let mut list = Vec::new();
    // Each has numbers of its own, but now and then one takes another's.
    let of = if random.below(8) == 0 { random.below(3) as u16 } else { source as u16 };
    for number in 6 * of + 1..=6 * of + 6 {
        let (Some(a), Some(b)) = (some(random, keys), some(random, keys)) else { break };
        let (hand, part) = (some(random, &HANDS).expect("two"), some(random, &PARTS).expect("six"));
        // As slowly as may be, now and then.
        let ticks = if random.below(8) == 0 { 300 } else { random.below(40) as u16 };
        if random.below(2) == 0 || (a == b && hand == part) {
            continue;
        }
        let next = groups.next_generation(group, id(number)).unwrap_or(0);
        let back = random.below(2);
        let hold = but(grip(number, (a, hand), (b, part), ticks), |spec| {
            spec.generation = next.saturating_sub(back);
            spec.priority = random.below(3) as u8;
            if random.below(4) == 0 {
                spec.flags = ContactFlags::REQUIRED;
            }
        });
        list.push(hold);
    }
    list
}

#[test]
fn whatever_is_called_everybody_gets_out_and_every_end_is_told() {
    let (mut met, mut ghosts, mut gave_way, mut ended_all) = (0, 0, 0, 0);
    for seed in 0..60 {
        let random = &mut Pcg32::new(seed, 1);
        // Two rows that face each other, all within reach of somebody.
        let place = |n: u32| (0.45 * (n / 2) as f32, 0.6 * (n % 2) as f32, PI * (n % 2) as f32);
        let mut stage = Stage::new(&(0..PEOPLE).map(place).collect::<Vec<_>>());
        stage.groups = Groups::new(seed, CAPS_HERE);
        // In every other run a third or a fourth is too many for a solve, so tries are bad, and groups too.
        let room = Room { members: if seed % 2 == 0 { 8 } else { 3 }, ..Room::EIGHT };
        stage.work = Work::with_room(room);
        let mut told = Told::default();
        let mut groups: Vec<GroupKey> = Vec::new();
        let mut keys: Vec<MemberKey> = Vec::new();
        for _ in 0..400 {
            let anyone = random.below(PEOPLE);
            let person = who(u64::from(anyone));
            match random.below(70) {
                0..=2 => groups.extend(stage.groups.create_group().ok()),
                3..=8 => {
                    if let Some(group) = some(random, &groups) {
                        let body = stage.body.clone();
                        keys.extend(stage.groups.add_member(group, person, &body).ok());
                    }
                }
                9..=14 => {
                    let source =
                        [Source::Runtime, Source::Authored, Source::Automatic][random.below(3) as usize];
                    if let Some(group) = some(random, &groups) {
                        // Mostly those who are there, and now and then whoever has been.
                        let old = random.below(6) == 0;
                        let there = |all: &mut Groups| {
                            let group = all.groups().iter().find(|other| other.key() == group);
                            group.map_or(Vec::new(), |group| group.members().map(|(key, _)| key).collect())
                        };
                        let of = if old { keys.clone() } else { there(&mut stage.groups) };
                        let list = wishes(random, &stage.groups, group, source, &of);
                        let _ = stage.groups.want(group, source, &list);
                    }
                }
                15 => stage.groups.part(person),
                16 => {
                    let why = [Torn::Forced, Torn::Fell, Torn::Moved, Torn::Gone][random.below(4) as usize];
                    stage.groups.tear(person, why);
                }
                17 => stage.actors[anyone as usize].plays ^= true,
                18 => {
                    let actor = &mut stage.actors[anyone as usize];
                    actor.clip = if random.below(3) == 0 { unreadable() } else { standing(1.0) };
                }
                19 if random.below(8) == 0 => {
                    stage.groups.restart(seed + u64::from(random.below(2)));
                    // Nothing is told of what went, and nothing of it may come back.
                    told.over.extend(groups.drain(..));
                    (told.seen, told.met, told.inside) = Default::default();
                }
                _ => {
                    let span = [0, TICK / 3, TICK, TICK, 4 * TICK, 9 * TICK][random.below(6) as usize];
                    stage.frame(span);
                    let events = std::mem::take(&mut stage.events);
                    told.hear(&events);
                    check_closed(&mut stage.groups, &mut told);
                }
            }
            check(&mut stage.groups);
            ghosts += stage
                .groups
                .groups()
                .iter()
                .flat_map(|group| group.seats.iter().flatten())
                .filter(|seat| seat.is_ghost())
                .count();
        }
        // Everybody is told to go. The longest a hand takes is 112 ticks.
        for actor in &mut stage.actors {
            (actor.plays, actor.clip) = (true, standing(1.0));
        }
        (0..PEOPLE).for_each(|number| stage.groups.part(who(u64::from(number))));
        for _ in 0..114 {
            stage.frame(TICK);
            let events = std::mem::take(&mut stage.events);
            told.hear(&events);
            check(&mut stage.groups);
            check_closed(&mut stage.groups, &mut told);
        }
        for group in stage.groups.groups() {
            assert!(group.generations.iter().all(|&taken| taken == 0), "a group that somebody was in stays");
        }
        assert!(told.met.is_subset(&told.ended) && told.inside.is_empty());
        met += told.met.len();
        (gave_way, ended_all) = (gave_way + told.gave_way, ended_all + told.over.len());
    }
    // It's no use if none of it came about.
    let came_about = [met, ghosts, gave_way, ended_all];
    let least = [100, 200, 10, 200];
    assert!(came_about.iter().zip(least).all(|(&times, least)| times > least), "{came_about:?}");
}

/// A pair who hold hands, and a third beside them who's one too many for the solve.
fn one_too_many() -> (Stage, GroupKey, [MemberKey; 3]) {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (1.5, 0.4, 0.0)]);
    let (group, pair) = stage.together(&[0, 1]);
    stage.work = Work::with_room(Room { members: 2, ..Room::EIGHT });
    stage.frame(TICK);
    stage.want(group, &[handshake([pair[0], pair[1]])]);
    stage.frames(40);
    let third = stage.join(group, 2);
    (stage, group, [pair[0], pair[1], third])
}

/// Runs `count` frames of a tick, and gives how many ticks after the first of them there was a try.
fn tries(stage: &mut Stage, count: u64) -> Vec<u64> {
    let begun = stage.groups.groups()[0].clock.tick();
    let mut found = Vec::new();
    for _ in 0..count {
        let before = stage.groups.groups()[0].tries;
        stage.frame(TICK);
        let group = &stage.groups.groups()[0];
        if group.tries != before && group.tries.last().is_none_or(|last| last == group.clock.tick()) {
            found.push(group.clock.tick() - begun - 1);
        }
    }
    found
}

#[test]
fn a_newcomer_waits_and_is_tried_every_six_ticks() {
    let (mut stage, group, [_, _, third]) = one_too_many();
    assert_eq!(tries(&mut stage, 100), [0, 6, 12, 24, 48, 96]);
    assert!(stage.hands() < 0.005, "the others hold on");
    let waits = GroupEvent { group, tick: stage.events[1].tick, what: What::Waits(third) };
    assert_eq!(stage.events[1..], [waits], "said once");
    // Once there's room for them the next try is good.
    stage.work = Work::new(CAPS);
    assert_eq!(tries(&mut stage, 60), [44]);
    assert!(stage.groups.groups()[0].tries.last().is_none(), "nobody waits");
}

#[test]
fn the_waits_begin_afresh_when_it_may_go_better() {
    // Who waits moves, whoever is in their way moves, and that isn't the first who's in. Then somebody goes.
    let step = |stage: &mut Stage, one: usize, by: f32| stage.actors[one].root.translation.x += by;
    type Way<'a> = (&'a dyn Fn(&mut Stage), &'a [u64]);
    let ways: [Way<'_>; 6] = [
        (&|_| (), &[38]),
        (&|stage| step(stage, 2, 0.09), &[38]),
        (&|stage| step(stage, 2, 0.11), &[0, 6, 12, 24]),
        (&|stage| step(stage, 1, 0.11), &[0, 6, 12, 24]),
        (&|stage| stage.groups.tear(who(3), Torn::Gone), &[0, 6, 12, 24]),
        // Whoever couldn't be read can be now.
        (&|stage| stage.actors[3].clip = standing(1.0), &[0, 6, 12, 24]),
    ];
    for (place, (way, expected)) in ways.into_iter().enumerate() {
        let (mut stage, group, _) = one_too_many();
        // One who can't be read, and so is in no try.
        let unread = Actor { who: who(3), clip: unreadable(), ..stage.actors[2].clone() };
        stage.actors.push(unread);
        stage.join(group, 3);
        assert_eq!(tries(&mut stage, 58), [0, 6, 12, 24, 48]);
        way(&mut stage);
        assert_eq!(tries(&mut stage, 40), expected, "way {place}");
    }
}

/// A step to the side for everybody but one.
fn aside_but_for(stage: &mut Stage, one: usize, by: f32) {
    for (number, actor) in stage.actors.iter_mut().enumerate() {
        actor.root.translation.x += if number == one { 0.0 } else { by };
    }
}

#[test]
fn only_those_who_are_in_count_for_the_waits() {
    // Somebody joins, whom nobody can read, so that nothing else changes.
    let (mut stage, group, _) = one_too_many();
    assert_eq!(tries(&mut stage, 58), [0, 6, 12, 24, 48]);
    stage.actors.push(Actor { who: who(3), clip: unreadable(), ..stage.actors[2].clone() });
    stage.join(group, 3);
    assert_eq!(tries(&mut stage, 40), [0, 6, 12, 24]);

    // Of two who wait one moves. The other has it nearer or farther for that, and waits no less long.
    let (mut stage, group, _) = one_too_many();
    stage.actors.push(Actor { who: who(3), root: root(-1.5, 0.4, 0.0), ..stage.actors[2].clone() });
    stage.join(group, 3);
    assert_eq!(tries(&mut stage, 58), [0, 6, 12, 24, 48]);
    stage.actors[2].root.translation.x += 0.2;
    assert_eq!(tries(&mut stage, 40), [0, 6, 12, 24]);

    // All go on together but for a ghost. That it's gone makes them begin afresh, and not that it stayed behind.
    let (mut stage, _, _) = one_too_many();
    assert_eq!(tries(&mut stage, 58), [0, 6, 12, 24, 48]);
    stage.work = Work::with_room(Room { members: 1, ..Room::EIGHT });
    stage.groups.tear(who(1), Torn::Fell);
    aside_but_for(&mut stage, 1, 0.2);
    assert_eq!(tries(&mut stage, 29), [18, 24]);

    // While nobody is in, those who wait are all there is.
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (1.5, 0.4, 0.0)]);
    stage.work = Work::with_room(Room { members: 0, ..Room::EIGHT });
    stage.together(&[0, 1, 2]);
    assert_eq!(tries(&mut stage, 58), [0, 6, 12, 24, 48]);
    aside_but_for(&mut stage, 1, 0.2);
    assert_eq!(tries(&mut stage, 6)[0], 0);
}

#[test]
fn work_has_room_for_ghosts_too() {
    let seats = |members| Caps { groups: 1, members, all_members: 8 }.seats();
    assert_eq!([2, 4, 5, 6, 8].map(seats), [4, 6, 7, 8, 8]);
}

#[test]
fn a_full_group_that_stands_fits_its_work() {
    // As many as may be, each on both feet, and as many contacts as a member may have. None is left out, and nothing grows.
    for members in [4_u8, 6] {
        let caps = Caps { groups: 1, members, all_members: members };
        let mut stage = Stage::new(&(0..members).map(|n| (f32::from(n), 0.0, 0.0)).collect::<Vec<_>>());
        (stage.groups, stage.work) = (Groups::new(1, caps), Work::new(caps));
        let (group, keys) = stage.together(&(0..u64::from(members)).collect::<Vec<_>>());
        stage.frame(TICK);
        let all: Vec<_> = (0..24 * u16::from(members))
            .take(sapphire_contact::ContactSet::MAX_ROWS)
            .map(|number| {
                let who = keys[usize::from(number / 24)];
                let touch = grip(number + 1, (who, "sternum"), (who, "mid_back"), 0);
                but(touch, |spec| {
                    let on = sapphire_body::AnchorId::new((number % 24) as u8 + 1).expect("an anchor");
                    spec.kind = sapphire_contact::ContactKind::Touch;
                    spec.effector_end = None;
                    spec.b = ContactEnd::Anchor { member: who, anchor: on };
                    spec.a = ContactEnd::Anchor { member: who, anchor: named("palm_r") };
                })
            })
            .collect();
        stage.want(group, &all);
        stage.frames(3);
        let work = &stage.work;
        let soles = 4 * usize::from(members);
        assert_eq!(work.goals.len(), all.len() + soles, "{members} members");
        assert_eq!(work.goals.capacity(), work.goals.len(), "and there's room for no more");

        // Two are torn out, and others have their places at once. Their contacts are still there and their feet aren't.
        for (gone, comes) in [(0, members), (1, members + 1)] {
            stage.groups.tear(who(gone), Torn::Gone);
            let beside = root(f32::from(comes), 0.0, 0.0);
            stage.actors.push(Actor { who: who(comes.into()), root: beside, ..stage.actors[0].clone() });
            stage.join(group, comes.into());
        }
        stage.frame(TICK);
        let seats = &stage.groups.groups()[0].seats;
        let ghosts = seats.iter().flatten().filter(|seat| seat.is_ghost()).count();
        assert_eq!((ghosts, seats.iter().flatten().count()), (2, usize::from(members) + 2));
        let work = &stage.work;
        assert_eq!(work.goals.len(), all.len() + soles, "{members} members and two ghosts");
        assert_eq!(work.goals.capacity(), work.goals.len());
    }
}

#[test]
fn a_group_without_an_answer_stays_as_it_was_and_lets_go_after_15_ticks() {
    let (mut stage, group, members) = Stage::pair(0.75);
    let hands = handshake(members);
    stage.want(group, &[hands]);
    stage.frames(40);
    let held = [stage.actors[0].drawn, stage.actors[1].drawn];
    let first = stage.groups.groups()[0].clock.tick();
    stage.work = Work::with_room(Room { members: 1, ..Room::EIGHT });
    for _ in 0..16 {
        stage.frame(TICK);
        assert!(people::apart(&stage.actors[0].drawn, &held[0]) < 1e-5);
        assert!(people::apart(&stage.actors[1].drawn, &held[1]) < 1e-5);
    }
    stage.work = Work::new(CAPS);
    let ended = What::Ended(key(group, &hands), Why::Deep);
    stage.until("let go", |stage| stage.happened(ended));
    // Both hands go half of the way at 25 mm a tick.
    let ticks = stage.when(ended)[0] - first;
    assert!((16 + 9..16 + 30).contains(&ticks), "{ticks} ticks");
    stage.frame(TICK);
    assert!(people::apart(&stage.actors[0].drawn, &stage.actors[0].clip) < 0.0005);
    assert_eq!(stage.groups.seat(who(0)), Some((group, members[0])), "the group stays");
}

#[test]
fn a_joint_goes_home_at_ten_degrees_a_tick() {
    // A turn of the hand about its own length moves no point far.
    let body = people::person(1.0);
    let clip = standing(1.0);
    let mut drawn = clip;
    let hand = SegmentId::RightHand.index();
    let twist = quat_from_axis_angle(Vec3::Y, 94.0_f32.to_radians());
    drawn[hand].rotation = quat_mul(twist, clip[hand].rotation);
    let mut kept = Kept::between(&clip, &drawn);
    for tick in 1..=10 {
        let mut pose = clip;
        assert_eq!(kept.lay_on(&body, &mut pose, TICK), tick < 10, "tick {tick}");
        let left = quat_angle_between(pose[hand].rotation, clip[hand].rotation).to_degrees();
        assert!((left - (94.0 - 10.0 * tick as f32).max(0.0)).abs() < 0.05, "{left} degrees after {tick}");
    }
}

#[test]
fn a_group_has_places_for_two_ghosts_more_than_members() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    stage.groups = Groups::new(1, Caps { groups: 1, members: 2, all_members: 2 });
    let (group, first) = stage.together(&[0, 1]);
    let mut other = first[1];
    stage.frame(TICK);
    let mut most = 0;
    // Torn out and back under another name every two ticks, so more than two would still be let go of.
    let parts = ["shoulder_top_l", "shoulder_top_r", "sternum", "upper_back", "mid_back", "lower_back"];
    for (number, part) in (1..).zip(parts) {
        let hold = |(number, part)| grip(number, (other, "palm_r"), (first[0], part), 0);
        stage.want(group, &[hold((number, part))]);
        stage.frame(TICK);
        stage.groups.tear(who(u64::from(number)), Torn::Forced);
        // Where no ghost stands.
        let root = root(0.8 * f32::from(number), 0.75, PI);
        let next = Actor { who: who(u64::from(number) + 1), root, ..stage.actors[1].clone() };
        stage.actors.push(next);
        other = stage.join(group, u64::from(number) + 1);
        stage.frame(TICK);
        most = most.max(stage.groups.groups()[0].seats.iter().flatten().count());
    }
    assert_eq!(most, 4);
}
