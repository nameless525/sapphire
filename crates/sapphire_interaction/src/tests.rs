//! Calls in an order that nobody would think of, and what has to hold after each.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::PI;

use sapphire_body::{Blow, Frame, Offset, SegmentId};
use sapphire_contact::{
    Cap, ContactEnd, ContactFlags, ContactKey, ContactLoad, ContactSet, GroupKey, MemberKey, Motion, Request,
    Source,
};
use sapphire_contact_solver::Room;
use sapphire_math::det::{quat_angle_between, quat_from_axis_angle, quat_mul};
use sapphire_math::{Pcg32, Vec3};

use crate::group::{LONGEST_GHOST, Lead, Seat, Standing, has_let_go};
use crate::push::led_at;
use crate::{Caps, Group, GroupEvent, GroupSize, Groups, Kept, Refusal, Torn, What, Who, Why, Work};

#[path = "../tests/common/mod.rs"]
mod common;
use common::*;

const PEOPLE: u32 = 8;
const CAPS_HERE: Caps = Caps { groups: 3, size: GroupSize::Four, all_members: 7, responses: 1 };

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
        assert!(members <= CAPS_HERE.size.members());
        assert!(group.seats.iter().flatten().count() <= CAPS_HERE.size.seats());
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
            let is_drawn = seat.drawn.is_some_and(|drawn| drawn.iter().all(is_finite));
            assert!(!is_in || is_drawn, "somebody is drawn nowhere");
            assert!(seat.pushed.is_none_or(|drawn| drawn.iter().all(is_finite)), "or pushed there");
        }
    }
    let responding = groups.groups().iter().filter(|group| group.pushes.is_some()).count();
    assert_eq!(
        responding + groups.responses.len(),
        1,
        "a response is lost, or there are more than were made"
    );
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
    let (mut met, mut ghosts, mut gave_way, mut ended_all, mut struck) = (0, 0, 0, 0, 0);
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
            match random.below(74) {
                70..=73 => {
                    let along = [Vec3::X, Vec3::NEG_X, Vec3::Z][random.below(3) as usize];
                    let blow = Blow { velocity: along * (1.0 + random.below(4) as f32), spin: Vec3::Y };
                    let is_posed = stage.groups.seat(person).is_some();
                    let is_answered = stage.groups.strike(person, blow);
                    assert!(is_posed || !is_answered);
                    struck += usize::from(is_answered);
                }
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
    let came_about = [met, ghosts, gave_way, ended_all, struck];
    let least = [100, 200, 10, 200, 200];
    assert!(came_about.iter().zip(least).all(|(&times, least)| times > least), "{came_about:?}");
}

/// Runs a script of whatever may happen to people who mostly stand still. Gives all that was told, in how many frames a group was
/// at rest, and how far a point of anybody went meanwhile at most. If it's `restless`, they're solved then too.
fn rests(seed: u64, restless: bool) -> (Vec<GroupEvent>, usize, f32) {
    let random = &mut Pcg32::new(seed, 2);
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.7, PI), (0.3, 0.1, 0.0), (0.45, 0.6, PI)]);
    let places = stage.actors.clone();
    let (mut group, mut rested, mut farthest) = (None, 0, 0.0_f32);
    // How they were drawn when the group came to rest.
    let mut resting: Option<Vec<(MemberKey, Pose)>> = None;
    for _ in 0..160 {
        let key = *group.get_or_insert_with(|| {
            let (group, members) = stage.together(&[0, 1, 2]);
            stage.want(group, &[handshake([members[0], members[1]])]);
            group
        });
        let one = random.below(4) as usize;
        let person = who(one as u64);
        match random.below(80) {
            0..=1 => {
                let members: Vec<_> = stage.groups.groups().iter().flat_map(Group::members).collect();
                let keys: Vec<_> = members.iter().map(|&(key, _)| key).collect();
                let list = wishes(random, &stage.groups, key, Source::Authored, &keys);
                let _ = stage.groups.want(key, Source::Authored, &list);
            }
            2..=4 => _ = stage.groups.add_member(key, person, &stage.body),
            5 => stage.groups.part(person),
            6..=7 => {
                let why = [Torn::Forced, Torn::Fell, Torn::Moved, Torn::Gone][random.below(4) as usize];
                stage.groups.tear(person, why);
            }
            8 => stage.actors[one].plays ^= true,
            9 => stage.actors[one].root.translation.x = [300.0, f32::NAN, 0.2][random.below(3) as usize],
            10 => (stage.actors[one].clip, stage.actors[one].is_still) = (unreadable(), false),
            11..=13 => stage.actors[one] = places[one].clone(),
            _ => {}
        }
        let span = [TICK / 4, TICK, TICK, 2 * TICK][random.below(4) as usize];
        let Stage { groups, work, actors, events, .. } = &mut stage;
        groups.settle(TICK, |_, _| ());
        for group in groups.groups() {
            pose(group, actors, span);
            group.solve(work);
            let is_at_rest = !group.is_drawn_anew();
            let drawn = |group: &Group| {
                group.members().filter_map(|(member, _)| Some((member, *group.drawn(member)?))).collect()
            };
            resting = if is_at_rest { resting.or_else(|| Some(drawn(group))) } else { None };
            // While no time goes by, nobody goes on to where they were going either.
            if is_at_rest && restless && !group.is_stale {
                let told = group.events.len();
                (group.has_news, group.is_stale) = (true, true);
                group.solve(work);
                assert_eq!(group.events.len(), told, "there was something to tell");
            }
            read(group, actors);
            if let Some(before) = &resting {
                rested += 1;
                for (member, before) in before {
                    let Some(now) = group.drawn(*member) else { continue };
                    // One who can't be read and waits is drawn as they are, by their bits.
                    let bits = |frame: &Frame| {
                        (
                            frame.rotation.to_array().map(f32::to_bits),
                            frame.translation.to_array().map(f32::to_bits),
                        )
                    };
                    if now.iter().map(bits).ne(before.iter().map(bits)) {
                        let way = people::apart(now, before);
                        assert!(way.is_finite());
                        farthest = farthest.max(way);
                    }
                }
                // Nor does it go on for that.
                group.is_stale = false;
            }
        }
        groups.close();
        events.extend(groups.events());
        if groups.groups().is_empty() {
            group = None;
        }
        // Each gives a clip once, and then nothing new.
        stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    }
    (stage.events, rested, farthest)
}

/// Not solving a group at rest shows nowhere. A solve that goes on from a settled one still moves by a hair.
#[test]
fn a_group_at_rest_is_as_if_it_were_solved_every_frame() {
    let mut rested = 0;
    // Few scripts come upon a mistake, so each known one has a test of its own.
    for seed in 100..124 {
        let ((told, frames, nothing), (all_told, as_many, way)) = (rests(seed, false), rests(seed, true));
        assert!(told == all_told, "seed {seed}");
        assert!(frames.abs_diff(as_many) <= 1, "seed {seed}: {frames} and {as_many} frames");
        assert_eq!(nothing, 0.0);
        assert!(way < 0.001, "seed {seed}: {way} m");
        rested += frames;
    }
    assert!(rested > 500, "only {rested} frames were at rest");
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
fn a_newcomer_has_five_tries_in_a_row_and_then_waits_six_ticks_and_more() {
    let (mut stage, group, [_, _, third]) = one_too_many();
    assert_eq!(tries(&mut stage, 104), [0, 1, 2, 3, 4, 10, 16, 28, 52, 100]);
    assert!(stage.hands() < 0.005, "the others hold on");
    let waits = GroupEvent { group, tick: stage.events[1].tick, what: What::Waits(third) };
    assert_eq!(stage.events[1..], [waits], "said once");
    // Once there's room for them the next try is good.
    stage.work = Work::new(CAPS.size);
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
        assert_eq!(tries(&mut stage, 62), [0, 1, 2, 3, 4, 10, 16, 28, 52]);
        way(&mut stage);
        assert_eq!(tries(&mut stage, 40), expected, "way {place}");
    }
}

#[test]
fn a_cut_and_a_crossing_make_the_next_solve_begin_at_the_clips() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (1.5, 0.4, 0.0)]);
    let (group, members) = stage.together(&[0, 1, 2]);
    let goes_on = |group: &Group| group.living().map(|seat| seat.start.is_some()).collect::<Vec<_>>();
    assert_eq!(goes_on(&stage.groups.groups()[0]), [false; 3]);
    stage.frame(TICK);
    stage.want(group, &[handshake([members[0], members[1]])]);
    stage.frames(3);
    let group = &mut stage.groups.groups()[0];
    assert_eq!(goes_on(group), [true; 3]);
    // Whoever they hold is where they are for them.
    group.cut(members[1]);
    assert_eq!(goes_on(group), [false, false, true]);
    assert!(group.is_stale);
    stage.frame(TICK);
    let group = &mut stage.groups.groups()[0];
    assert_eq!(goes_on(group), [true; 3]);
    let mut lanes = [None; MemberKey::SLOTS];
    (lanes[0], lanes[1], lanes[2]) = (Some(0), Some(1), Some(2));
    // Whoever is in and whose limb went through somebody goes on from before that: here from their clip. The others go on.
    group.seats.iter_mut().flatten().for_each(|seat| seat.start = None);
    group.keep_starts(&stage.work.scratch, &lanes, [0b011, 0], false);
    assert_eq!(goes_on(group), [false, false, true]);
    // Of somebody new that's their clip as well, and a try that was bad moves nobody else.
    group.seats[1].as_mut().expect("the second").standing = Standing::New { told: true, tried_at: None };
    group.keep_starts(&stage.work.scratch, &lanes, [0, 0], true);
    assert_eq!(goes_on(group), [false, true, true]);
    group.keep_starts(&stage.work.scratch, &lanes, [0b010, 0], true);
    assert_eq!(goes_on(group), [false, false, true]);
    group.keep_starts(&stage.work.scratch, &lanes, [0b010, 0b010], true);
    assert_eq!(goes_on(group), [false, true, true]);
}

/// What's kept is against each one's clip, so it stays what it is. All the same it shouldn't happen every other frame.
#[test]
fn the_origin_follows_whoever_walks_once_in_eleven_seconds() {
    let (mut stage, group, members) = Stage::pair(0.75);
    // Somebody far off, who stays, neither holds it back nor has it go with every step.
    stage.actors.push(Actor { who: who(2), root: root(40.0, 0.0, 0.0), ..stage.actors[0].clone() });
    stage.join(group, 2);
    stage.want(group, &[handshake(members)]);
    stage.frames(60);
    let (mut moves, mut origin) = (0, stage.groups.groups()[0].origin);
    for _ in 0..3000 {
        for actor in &mut stage.actors[..2] {
            actor.root.translation.z += 1.4 / 60.0;
        }
        stage.frame(TICK);
        let now = stage.groups.groups()[0].origin;
        moves += usize::from(std::mem::replace(&mut origin, now) != now);
        assert!(stage.hands() < 0.005, "{} m", stage.hands());
    }
    // 70 m.
    assert_eq!(moves, 4);
}

/// While a hold comes in or goes, its goal hangs on its weight alone, whatever people do meanwhile.
#[test]
fn how_far_out_a_hand_comes_from_is_settled_as_its_ramp_begins() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.5, PI)]);
    let (group, members) = stage.together(&[0, 1]);
    stage.frame(TICK);
    let shoulder = |number| grip(number, (members[0], "palm_r"), (members[1], "shoulder_top_r"), 0);
    // The goal's distance from the skin at the end of the last tick, and the weight it goes by.
    let out = |stage: &mut Stage| {
        let group = &stage.groups.groups()[0];
        let row = group.contacts.rows().first().expect("it's in force");
        (group.approaches.out(row, row.weight().share()), row.weight().share())
    };
    stage.want(group, &[shoulder(1)]);
    stage.frame(TICK);
    let (first, weight) = out(&mut stage);
    let whole = first / (1.0 - weight * weight);
    let way = goals_way(&stage);
    assert!((whole - (0.5 * way).min(0.3)).abs() < 0.01, "{whole} for a way of {way}");
    let follows = |(out, weight): (f32, f32)| (out - whole * (1.0 - weight * weight)).abs() < 1e-5;
    // The other comes nearer, the contact goes on under another number, and it's let go of and asked for again.
    for tick in 0..30 {
        match tick {
            5 => stage.actors[1].root.translation.z = 0.4,
            10 => stage.want(group, &[shoulder(2)]),
            15 => stage.want(group, &[]),
            18 => stage.want(group, &[shoulder(2)]),
            _ => {}
        }
        stage.frame(TICK);
        let now = out(&mut stage);
        assert!(follows(now), "tick {tick}: {now:?}");
    }
    stage.until("met", |stage| stage.happened(What::Met(key(group, &shoulder(2)))));
    // It stays there when more is asked of it, and goes out as far as its way is by then.
    let half = |request| Request {
        motion: Motion::Follow,
        ..but(request, |spec| spec.weight = ContactLoad::from_share(0.5).expect("a share"))
    };
    stage.want(group, &[half(shoulder(2))]);
    stage.frames(30);
    stage.want(group, &[shoulder(2)]);
    for _ in 0..30 {
        stage.frame(TICK);
        assert_eq!(out(&mut stage).0, 0.0);
    }
    stage.want(group, &[]);
    let mut last = 0.0;
    while stage.groups.groups()[0].contacts.rows().first().is_some_and(|row| row.weight().share() > 0.1) {
        let now = out(&mut stage).0;
        assert!(now >= last, "it only goes out");
        last = now;
        stage.frame(TICK);
    }
    assert!(last > 0.1, "{last} m");
}

/// How far the first one's hand has to go to the other's far shoulder, by their clips.
fn goals_way(stage: &Stage) -> f32 {
    let of = |number: usize, anchor: &str| {
        let actor = &stage.actors[number];
        let place = stage.body.anchor(named(anchor)).expect("everybody has it");
        let frame = actor.root.then(sapphire_body::Body::in_model(&actor.clip)[place.segment.index()]);
        frame.point(Vec3::from_array(place.point))
    };
    of(0, "palm_r").distance(of(1, "shoulder_top_r"))
}

/// A step to the side for everybody but one.
fn aside_but_for(stage: &mut Stage, one: usize, by: f32) {
    for (number, actor) in stage.actors.iter_mut().enumerate() {
        actor.root.translation.x += if number == one { 0.0 } else { by };
    }
}

#[test]
fn what_is_bad_is_borne_no_longer_when_nobody_moves() {
    for is_still in [false, true] {
        let (mut stage, group, members) = Stage::pair(0.75);
        let hands = handshake(members);
        stage.want(group, &[hands]);
        stage.frames(40);
        // Nobody has an answer from here on.
        stage.work = Work::with_room(Room { members: 1, ..Room::EIGHT });
        let first = stage.groups.groups()[0].clock.tick();
        stage.frame(TICK);
        stage.actors.iter_mut().for_each(|actor| actor.is_still = is_still);
        let ended = What::Ended(key(group, &hands), Why::Deep);
        stage.frames(60);
        let ticks: Vec<_> = stage.when(ended).iter().map(|tick| tick - first).collect();
        assert_eq!(ticks.len(), 1, "still: {is_still}");
        assert!((16 + 9..16 + 30).contains(&ticks[0]), "still: {is_still}, {ticks:?}");
    }
}

#[test]
fn who_waits_is_tried_when_nobody_moves_too() {
    let (mut stage, ..) = one_too_many();
    stage.frame(TICK);
    stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    assert_eq!(tries(&mut stage, 60), [0, 1, 2, 3, 9, 15, 27, 51]);
}

#[test]
fn only_those_who_are_in_count_for_the_waits() {
    // Somebody joins, whom nobody can read, so that nothing else changes.
    let (mut stage, group, _) = one_too_many();
    assert_eq!(tries(&mut stage, 62), [0, 1, 2, 3, 4, 10, 16, 28, 52]);
    stage.actors.push(Actor { who: who(3), clip: unreadable(), ..stage.actors[2].clone() });
    stage.join(group, 3);
    assert_eq!(tries(&mut stage, 40), [0, 1, 2, 3, 4, 10, 16, 28]);

    // Of two who wait one moves. The other has it nearer or farther for that, and waits no less long.
    let (mut stage, group, _) = one_too_many();
    stage.actors.push(Actor { who: who(3), root: root(-1.5, 0.4, 0.0), ..stage.actors[2].clone() });
    stage.join(group, 3);
    assert_eq!(tries(&mut stage, 62), [0, 1, 2, 3, 4, 10, 16, 28, 52]);
    stage.actors[2].root.translation.x += 0.2;
    assert_eq!(tries(&mut stage, 40), [0, 6, 12, 24]);

    // All go on together but for a ghost. That it's gone makes them begin afresh, and not that it stayed behind.
    let (mut stage, _, _) = one_too_many();
    assert_eq!(tries(&mut stage, 62), [0, 1, 2, 3, 4, 10, 16, 28, 52]);
    stage.work = Work::with_room(Room { members: 1, ..Room::EIGHT });
    stage.groups.tear(who(1), Torn::Fell);
    aside_but_for(&mut stage, 1, 0.2);
    assert_eq!(tries(&mut stage, 29), [18, 24]);

    // While nobody is in, those who wait are all there is.
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (1.5, 0.4, 0.0)]);
    stage.work = Work::with_room(Room { members: 0, ..Room::EIGHT });
    stage.together(&[0, 1, 2]);
    assert_eq!(tries(&mut stage, 62), [0, 1, 2, 3, 4, 10, 16, 28, 52]);
    aside_but_for(&mut stage, 1, 0.2);
    assert_eq!(tries(&mut stage, 6)[0], 0);
}

/// `count` touches of `who` by themselves, faced and as light as can be: they take their rows, and move nobody.
fn feathers(who: MemberKey, count: u16) -> impl Iterator<Item = Request> {
    (0..count).map(move |place| {
        let on = sapphire_body::AnchorId::new(place as u8 + 1).expect("an anchor");
        let number = 100 + 24 * who.slot() as u16 + place;
        let touch = but(grip(number, (who, "palm_r"), (who, "mid_back"), 0), |spec| {
            spec.kind = sapphire_contact::ContactKind::Touch;
            spec.effector_end = None;
            spec.b = ContactEnd::Anchor { member: who, anchor: on };
            spec.a = ContactEnd::Anchor { member: who, anchor: named("palm_r") };
            spec.flags = ContactFlags::ALIGN_NORMAL;
            spec.weight = ContactLoad::from_share(0.0001).expect("a weight");
        });
        Request { motion: Motion::Follow, ..touch }
    })
}

#[test]
fn a_full_group_that_stands_fits_its_work() {
    // As many as may be, each on both feet, and far more contacts than a solve has room for.
    for (size, rows, fit) in [(GroupSize::Four, 73, 14), (GroupSize::Six, 83, 16)] {
        assert_eq!(size.budget().most, rows, "{size:?}");
        let members = size.members();
        let place = |n: usize| (0.75 * (n / 2) as f32, 0.75 * (n % 2) as f32, PI * (n % 2) as f32);
        let mut stage = Stage::new(&(0..members).map(place).collect::<Vec<_>>());
        let caps = Caps { groups: 1, size, all_members: members as u8, responses: 0 };
        (stage.groups, stage.work) = (Groups::new(1, caps), Work::new(size));
        let (group, keys) = stage.together(&(0..members as u64).collect::<Vec<_>>());
        let room = stage.work.goals.capacity();
        stage.frame(TICK);
        let hands = but(handshake([keys[0], keys[1]]), |spec| spec.priority = 9);
        let mut all = vec![hands];
        all.extend(keys.iter().skip(2).flat_map(|&who| feathers(who, 24)));
        all.truncate(ContactSet::MAX_ROWS);
        stage.want(group, &all);
        stage.frames(40);
        assert!(stage.happened(What::Met(key(group, &hands))), "{size:?}: the others cost nobody their pose");
        assert!(stage.hands() < 0.005, "{} m", stage.hands());
        let in_force = stage.groups.groups()[0].contacts.rows().len();
        assert_eq!(in_force, fit, "{size:?}");
        let no_room = |event: &GroupEvent| {
            matches!(event.what, What::Refused(_, Source::Authored, Refusal::NoRoom(Cap::Budget)))
        };
        let left_out = stage.events.iter().filter(|event| no_room(event)).count();
        assert_eq!(left_out, all.len() - in_force, "{size:?}: each is told of once");
        assert_eq!(stage.work.goals.len(), in_force + 4 * members);

        // Two are torn out, and others have their places at once. Their feet stand on nothing more.
        for gone in 0..2 {
            let comes = (members + gone) as u64;
            stage.groups.tear(who(gone as u64), Torn::Gone);
            let beside = root(0.75 * comes as f32, 0.0, 0.0);
            stage.actors.push(Actor { who: who(comes), root: beside, ..stage.actors[0].clone() });
            stage.join(group, comes);
        }
        stage.frame(TICK);
        let seats = &stage.groups.groups()[0].seats;
        let ghosts = seats.iter().flatten().filter(|seat| seat.is_ghost()).count();
        assert_eq!((ghosts, seats.iter().flatten().count()), (2, size.seats()));
        // A solve that had no room for all would leave them waiting.
        let newcomers = seats.iter().flatten().filter(|seat| seat.who.number >= members as u64);
        assert_eq!(newcomers.filter(|seat| seat.standing == Standing::In).count(), 2, "{size:?}");
        assert_eq!(stage.work.goals.len(), in_force + 4 * members, "{size:?} and two ghosts");
        assert_eq!(stage.work.goals.capacity(), room, "{size:?}");
    }
}

#[test]
fn what_gives_way_for_room_is_told_once_and_comes_back() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (1.5, 0.0, 0.0), (1.5, 0.75, PI)]);
    let caps = Caps { size: GroupSize::Four, ..CAPS };
    (stage.groups, stage.work) = (Groups::new(1, caps), Work::new(caps.size));
    let (group, keys) = stage.together(&[0, 1, 2, 3]);
    // Fourteen faced touches of five rows are all that fit in 73.
    let feathers: Vec<_> = feathers(keys[2], 15).collect();
    let hands = |generation| {
        but(handshake([keys[0], keys[1]]), |spec| (spec.priority, spec.generation) = (9, generation))
    };
    let [last, one_more] = [13, 14].map(|place| key(group, &feathers[place]));
    let no_room = |wish| What::Refused(wish, Source::Authored, Refusal::NoRoom(Cap::Budget));
    let gave_way = What::Ended(last, Why::GaveWay);
    stage.frame(TICK);
    stage.want(group, &feathers);
    // Several ticks in the first frame say no more than one.
    stage.frame(3 * TICK);
    stage.frames(20);
    for time in 1..=2 {
        let mut all = feathers.clone();
        all.push(hands(time as u32));
        stage.want(group, &all);
        stage.frames(60);
        assert_eq!(stage.when(gave_way).len(), time, "it goes for the hands");
        stage.want(group, &feathers);
        stage.frames(40);
        let rows = stage.groups.groups()[0].contacts.rows();
        assert!(rows.iter().any(|row| row.key() == last), "and is back once they've let go");
    }
    assert!(!stage.happened(no_room(last)), "that says it all");
    assert_eq!(stage.when(no_room(one_more)).len(), 1, "never in, and never had room since it was told");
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
    stage.work = Work::new(CAPS.size);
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
    let mut kept = Kept(Offset::between(&clip, &drawn));
    for tick in 1..=10 {
        let mut pose = clip;
        assert_eq!(kept.lay_on(&body, &mut pose, TICK), tick < 10, "tick {tick}");
        let left = quat_angle_between(pose[hand].rotation, clip[hand].rotation).to_degrees();
        assert!((left - (94.0 - 10.0 * tick as f32).max(0.0)).abs() < 0.05, "{left} degrees after {tick}");
    }
}

#[test]
fn a_group_has_two_places_more_than_members() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    stage.groups = Groups::new(1, Caps { groups: 1, size: GroupSize::Four, all_members: 2, responses: 0 });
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
    assert_eq!((GroupSize::Four.members(), most), (4, 6));
    assert_eq!((GroupSize::Six.members(), GroupSize::Six.seats()), (6, 8));
}

/// Whoever waits is drawn as if there were no group, so there's nothing that a blow could go into.
#[test]
fn whoever_waits_is_struck_by_nobody() {
    let (mut stage, _, [.., third]) = one_too_many();
    stage.frame(TICK);
    let blow = Blow { velocity: Vec3::X, ..Blow::default() };
    assert!(stage.groups.groups()[0].drawn(third).is_some());
    assert!(!stage.groups.strike(who(2), blow));
    assert!(stage.groups.strike(who(1), blow));
}

/// In a frame of several ticks each has the contacts of its own end.
#[test]
fn a_hand_holds_from_the_tick_on_that_has_it() {
    let (mut stage, group, members) = Stage::pair(0.75);
    let hand = |stage: &Stage| {
        let of = |leads: &[Lead], at| led_at(leads, at)[members[0].slot()].has(SegmentId::RightHand);
        (0..=4).map(|tick| of(&stage.work.leads, tick * TICK)).collect::<Vec<_>>()
    };
    // Kept awake by a blow a frame.
    let frame = |stage: &mut Stage| {
        assert!(stage.groups.strike(who(0), Blow { velocity: Vec3::X, ..Blow::default() }));
        stage.frame(4 * TICK);
        let weight = stage.groups.groups()[0].contacts.rows().first().map_or(0.0, |row| row.weight().share());
        (hand(stage), weight)
    };
    assert_eq!(frame(&mut stage).0, [false; 5]);
    stage.want(group, &[handshake(members)]);
    let frames: Vec<_> = (0..8).map(|_| frame(&mut stage)).collect();
    let begins = frames.iter().position(|(held, _)| held[4]).expect("they hold hands");
    let before = if begins == 0 { 0.0 } else { frames[begins - 1].1 };
    assert!(before < 0.5 && frames[begins].1 >= 0.5, "{frames:?}");
    // The weight goes up evenly, a ninth or less a tick, so half of it comes within a frame and not at its end.
    let held = frames[begins].0.iter().filter(|&&held| held).count();
    assert!((2..5).contains(&held), "{frames:?}");
    assert!(frames[begins + 1..].iter().all(|(held, _)| held == &[true; 5]));
}
