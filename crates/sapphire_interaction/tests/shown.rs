//! What a player sees of a hold as it begins, stays and ends: it closes, no hand jumps, and nobody goes through anybody. At
//! any frame rate, whether people stand still, have a clip playing or walk.

use std::f32::consts::PI;

use sapphire_body::{Body, Frame, Offset, SegmentId};
use sapphire_contact::{GroupKey, MemberKey, Request};
use sapphire_interaction::{Caps, Group, GroupEvent, GroupSize, Groups, Kept, What, Who, Why, Work};
use sapphire_math::det::{quat_from_axis_angle, quat_rotate};
use sapphire_math::{Quat, Vec3};

mod common;
use common::*;

/// How close a hold is, and how deep anybody may be in anybody, in metres.
const HELD: f32 = 0.005;
const DEEP: f32 = 0.010;
/// What a hand may go in a tick beyond its clip, and a little more: what's added to a joint turns with the clip's own.
const PACE: f32 = Offset::MOST_WAY * 1.05;

type Hold = [(usize, &'static str); 2];

/// What people do meanwhile.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Clip {
    Still,
    Plays,
    Walks,
}

struct Play {
    stage: Stage,
    still: Vec<Pose>,
    group: GroupKey,
    members: Vec<MemberKey>,
    holds: Vec<Hold>,
    clip: Clip,
    /// Subticks a frame, and since they came.
    span: u64,
    time: u64,
    /// What the group adds to each acting hand's place in the clip, against their own root.
    added: Vec<Vec3>,
    /// The most that has changed in a frame, and in how many frames it was more than 25 mm a tick.
    fastest: f32,
    fast: usize,
    deepest: f32,
}

impl Play {
    /// Those at `places`, of these sizes, in a group for a few frames.
    fn new(places: &[(f32, f32, f32)], round: bool, holds: &[Hold], clip: Clip, span: u64) -> Self {
        let mut stage = Stage::new(places);
        if round {
            stage.actors.iter_mut().for_each(|actor| arms_round(&mut actor.clip));
        }
        let still = stage.actors.iter().map(|actor| actor.clip).collect();
        let (group, members) = stage.together(&(0..places.len() as u64).collect::<Vec<_>>());
        let added = vec![Vec3::ZERO; holds.len()];
        let mut play = Self {
            stage,
            still,
            group,
            members,
            holds: holds.to_vec(),
            clip,
            span,
            time: 0,
            added,
            fastest: 0.0,
            fast: 0,
            deepest: f32::MIN,
        };
        play.ticks(6);
        (play.fastest, play.fast, play.deepest) = (0.0, 0, f32::MIN);
        play
    }

    fn wishes(&self) -> Vec<Request> {
        let grip = |(number, [a, b]): (u16, &Hold)| {
            grip(number, (self.members[a.0], a.1), (self.members[b.0], b.1), 0)
        };
        (1..).zip(&self.holds).map(grip).collect()
    }

    fn begin(&mut self) -> Vec<Request> {
        let wishes = self.wishes();
        self.stage.want(self.group, &wishes);
        wishes
    }

    fn end(&mut self) {
        self.stage.want(self.group, &[]);
    }

    fn frame(&mut self) {
        let Self { stage, still, holds, span, .. } = self;
        self.time += *span;
        let seconds = self.time as f32 / TICK as f32 / 60.0;
        for (number, (actor, still)) in stage.actors.iter_mut().zip(still).enumerate() {
            match self.clip {
                Clip::Still => {}
                Clip::Plays => {
                    actor.clip = *still;
                    people::sway(&mut actor.clip, number, seconds);
                }
                Clip::Walks => {
                    (actor.clip, actor.stands) = walking(still, seconds / 1.1 + 0.23 * number as f32);
                }
            }
        }
        stage.frame(*span);
        let most = PACE * (*span as f32 / TICK as f32);
        for (was, [(number, place), other]) in self.added.iter_mut().zip(holds) {
            let actor = &stage.actors[*number];
            let anchor = *actor.body.anchor(named(place)).expect("a place");
            let at = |pose: &Pose| Body::in_model(pose)[anchor.segment.index()].point(anchor.point.into());
            let now = at(&actor.drawn) - at(&actor.clip);
            let way = std::mem::replace(was, now).distance(now);
            self.fastest = self.fastest.max(way / most);
            self.fast += usize::from(way > 0.5 * most);
            if other.0 != *number {
                self.deepest = self.deepest.max(stage.depth(*number, other.0));
            }
        }
    }

    fn ticks(&mut self, ticks: u64) {
        let until = self.time + ticks * TICK;
        while self.time + self.span / 2 < until {
            self.frame();
        }
    }

    fn open(&self) -> f32 {
        self.holds.iter().map(|[a, b]| self.stage.gap(*a, *b)).fold(0.0, f32::max)
    }

    /// Goes on until all are held, and gives the ticks that took.
    fn close(&mut self) -> Option<u64> {
        let from = self.time;
        for _ in 0..200 * TICK / self.span {
            if self.open() < HELD {
                return Some((self.time - from) / TICK);
            }
            self.frame();
        }
        None
    }

    fn lost(&self) -> bool {
        self.stage.events.iter().any(|event| matches!(event.what, What::Ended(_, Why::Open | Why::Deep)))
    }
}

const RATES: [u64; 3] = [TICK * 2, TICK, TICK * 60 / 144];

fn facing(far: f32) -> Vec<(f32, f32, f32)> {
    vec![(0.0, 0.0, 0.0), (0.0, far, PI)]
}

/// A name, where they stand, whether their arms are round each other as it begins, and what's held.
type Scene = (&'static str, Vec<(f32, f32, f32)>, bool, Vec<Hold>);

fn scenes() -> Vec<Scene> {
    let ring: Vec<_> = (0..6)
        .map(|at| {
            let round = at as f32 * PI / 3.0;
            let (sin, cos) = sapphire_math::det::sin_cos(round);
            (0.95 * sin, 0.95 * cos, round + PI)
        })
        .collect();
    let each = (0..6).map(|at| [(at, "palm_l"), ((at + 1) % 6, "palm_r")]).collect();
    vec![
        ("hands", facing(0.75), false, vec![[(0, "palm_r"), (1, "palm_r")]]),
        ("a near shoulder", facing(0.5), false, vec![[(0, "palm_r"), (1, "shoulder_top_l")]]),
        ("a far shoulder", facing(0.5), false, vec![[(0, "palm_r"), (1, "shoulder_top_r")]]),
        (
            "a hand round somebody's back",
            vec![(0.0, 0.0, 0.0), (0.5, 0.0, 0.0)],
            false,
            vec![[(1, "palm_r"), (0, "upper_back")]],
        ),
        (
            "a hug",
            facing(0.4),
            true,
            vec![
                [(0, "palm_r"), (1, "upper_back")],
                [(0, "palm_l"), (1, "mid_back")],
                [(1, "palm_r"), (0, "upper_back")],
                [(1, "palm_l"), (0, "mid_back")],
            ],
        ),
        ("a ring of six", ring, false, each),
    ]
}

#[test]
fn held_hands_shoulders_and_a_ring_hold_at_30_60_and_144() {
    for (name, places, round, holds) in scenes() {
        for clip in [Clip::Still, Clip::Plays] {
            let closes = RATES.map(|span| {
                let mut play = Play::new(&places, round, &holds, clip, span);
                play.begin();
                let took =
                    play.close().unwrap_or_else(|| panic!("{name}, {clip:?}, {span}: {} m", play.open()));
                for _ in 0..12 {
                    play.ticks(10);
                    assert!(play.open() < HELD, "{name}, {clip:?}, {span}: {} m", play.open());
                }
                assert!(!play.lost() && play.fastest < 1.0, "{name}, {clip:?}, {span}: {}", play.fastest);
                assert!(play.deepest < DEEP, "{name}, {clip:?}, {span}: {} m deep", play.deepest);
                took
            });
            // By time and not by frame: what a frame of four ticks rounds up is all there is between them.
            let apart = closes.iter().max().unwrap() - closes.iter().min().unwrap();
            assert!(apart <= 5, "{name}, {clip:?}: {closes:?}");
        }
    }
}

/// They come off the way they went on: out from the skin, and round. Then they're as if they had never held anybody.
#[test]
fn parting_goes_through_nobody() {
    for (name, places, round, holds) in scenes() {
        for clip in [Clip::Still, Clip::Plays, Clip::Walks] {
            let mut play = Play::new(&places, round, &holds, clip, TICK);
            let wishes = play.begin();
            let mut beside = Play::new(&places, round, &holds, clip, TICK);
            play.close().unwrap_or_else(|| panic!("{name}, {clip:?}: {} m", play.open()));
            play.ticks(20);
            play.end();
            let is_over =
                |play: &Play, wish| play.stage.happened(What::Ended(key(play.group, wish), Why::Asked));
            for _ in 0..12 {
                play.ticks(10);
            }
            assert!(wishes.iter().all(|wish| is_over(&play, wish)), "{name}, {clip:?}");
            assert!(play.fastest < 1.0 && play.deepest < DEEP, "{name}, {clip:?}: {} deep", play.deepest);
            beside.ticks((play.time - beside.time) / TICK);
            for (actor, other) in play.stage.actors.iter().zip(&beside.stage.actors) {
                let left = people::apart(&actor.drawn, &other.drawn);
                assert!(left < 0.001, "{name}, {clip:?}: {left} m are left");
            }
        }
    }
}

/// For as long as they have their clips.
#[test]
fn standing_nobody_jumps() {
    for (name, places, round, holds) in scenes() {
        let mut play = Play::new(&places, round, &holds, Clip::Plays, TICK);
        play.begin();
        play.close().unwrap_or_else(|| panic!("{name}: {} m", play.open()));
        play.fast = 0;
        play.ticks(600);
        assert!(play.fast == 0 && play.open() < HELD, "{name}: {} frames", play.fast);
    }
}

/// A hug's answer changes with every stride, and is drawn as far as it can go. It isn't let go of, nobody goes through
/// anybody, and what little it's open is made up for within a step.
#[test]
fn who_walks_is_held_too() {
    for (name, places, round, holds) in scenes() {
        for walks_first in [true, false] {
            let clip = if walks_first { Clip::Walks } else { Clip::Still };
            let mut play = Play::new(&places, round, &holds, clip, TICK);
            play.begin();
            play.close().unwrap_or_else(|| panic!("{name}, {clip:?}: {} m", play.open()));
            play.clip = Clip::Walks;
            play.ticks(10);
            let mut open = 0;
            for _ in 0..400 {
                play.frame();
                assert!(play.open() < 0.020, "{name}: {} m", play.open());
                open += usize::from(play.open() > HELD);
            }
            assert!(!play.lost() && open <= 4, "{name}: {open} frames of 400 open");
            assert!(play.deepest < 0.02, "{name}: {} deep", play.deepest);
        }
    }
}

/// Somebody lies on another's arms, a hand under their back and one under their thighs, at any height and nearness that a
/// clip may have them. The clips lie in each other by some centimetres.
#[test]
fn a_carry_isnt_let_go() {
    for near in [0.3, 0.35, 0.45] {
        for high in [1.05, 1.15, 1.25] {
            let holds = [[(0, "palm_l"), (1, "upper_back")], [(0, "palm_r"), (1, "lower_back")]];
            let mut play = Play::new(&[(0.0, 0.0, 0.0), (0.0, 3.0, 0.0)], false, &holds, Clip::Plays, TICK);
            // On their back, the head to the carrier's left.
            let lies = Quat::from_xyzw(-0.5, -0.5, -0.5, 0.5);
            let carried = &mut play.stage.actors[1];
            carried.root = Frame { translation: Vec3::new(-1.0, high, near), rotation: lies };
            carried.stands = [0.0; 4];
            // The palms up.
            for (arm, forearm, side) in [
                (SegmentId::LeftUpperArm, SegmentId::LeftForearm, 1.0),
                (SegmentId::RightUpperArm, SegmentId::RightForearm, -1.0),
            ] {
                people::turn(&mut play.still[0], arm, Vec3::X, -0.2);
                people::turn(&mut play.still[0], forearm, Vec3::Y, side * PI / 2.0);
                people::turn(&mut play.still[0], forearm, Vec3::X, -1.2);
            }
            play.ticks(1);
            play.fastest = 0.0;
            let wishes = play.begin();
            play.ticks(180);
            let is_met = |wish| play.stage.happened(What::Met(key(play.group, wish)));
            assert!(wishes.iter().all(is_met), "{near}, {high}: {:?}", play.stage.events);
            assert!(!play.lost() && play.open() < HELD, "{near}, {high}: {} m", play.open());
            assert!(play.fastest < 1.0, "{near}, {high}: {}", play.fastest);
        }
    }
}

/// With a clip playing they sway past each other now and then, and the hand has to follow.
#[test]
fn two_who_stand_15_cm_apart_come_to_hold() {
    for clip in [Clip::Still, Clip::Plays] {
        for turned in 0..8_u8 {
            let places = [(0.0, 0.0, 0.0), (0.0, 0.15, f32::from(turned) * PI / 4.0)];
            let holds = [[(0, "palm_r"), (1, "shoulder_top_l")]];
            let mut play = Play::new(&places, false, &holds, clip, TICK);
            play.ticks(60);
            play.begin();
            play.ticks(150);
            let is_met = play.stage.happened(What::Met(key(play.group, &play.wishes()[0])));
            assert!(is_met && !play.lost(), "{clip:?}, {turned}: {:?}", play.stage.events);
            // Where both face the same way and their clips play, bodies that near push the hand off and on.
            let most = if clip == Clip::Plays { 0.03 } else { HELD };
            for _ in 0..450 {
                play.ticks(1);
                assert!(play.open() < most, "{clip:?}, {turned}: {} m", play.open());
            }
            assert!(play.fastest < 1.0, "{clip:?}, {turned}: {}", play.fastest);
        }
    }
}

/// Somebody lies still, or nobody looks: no new clip, and only time goes on.
#[test]
fn whoever_is_told_to_part_gets_out_without_a_new_clip() {
    for goes in [Clip::Still, Clip::Plays] {
        let mut play = Play::new(&facing(0.5), false, &[[(0, "palm_r"), (1, "shoulder_top_r")]], goes, TICK);
        play.begin();
        play.close().expect("it's held");
        play.stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
        play.clip = Clip::Still;
        play.stage.groups.part(who(1));
        let took = play.stage.until("out", |stage| stage.groups.seat(who(1)).is_none());
        assert!(took <= 113, "{took} ticks");
        play.stage.frames(2);
        let kept = play.stage.kept.iter().filter(|(who, _)| who.number == 1).count();
        assert!(kept <= 1, "it's handed over once");
    }
}

/// A hand with room to slide lies where in it the clip has it, and one that gets that room while it holds slides there.
#[test]
fn a_hand_slides_as_far_as_it_may() {
    let holds = [[(0, "palm_r"), (1, "shoulder_top_l")]];
    let slides = |request, slide| {
        but(request, |spec| (spec.slide, spec.kind) = (slide, sapphire_contact::ContactKind::Touch))
    };
    for slide in [0.0, 0.04] {
        for later in [false, true] {
            let mut play = Play::new(&facing(0.45), false, &holds, Clip::Plays, TICK);
            let wish = play.wishes()[0];
            let first = slides(wish, if later { 0.0 } else { slide });
            play.stage.want(play.group, &[first]);
            play.ticks(60);
            play.stage.want(play.group, &[slides(wish, slide)]);
            play.ticks(60);
            assert!(play.stage.happened(What::Met(key(play.group, &wish))), "{:?}", play.stage.events);
            for _ in 0..60 {
                play.frame();
                let open = play.open();
                let is_there = if slide > 0.0 { (0.02..0.045).contains(&open) } else { open < HELD };
                assert!(is_there, "{open} m, {slide}, {later}");
            }
            assert!(!play.lost() && play.fastest < 1.0, "{slide}, {later}: {}", play.fastest);
        }
    }
}

/// The way that people cover is their clips', so a pace says nothing about it: a pair hand in hand who walk at 1.5 m/s,
/// straight on and round a corner in a second.
#[test]
fn a_pair_hand_in_hand_walks_and_turns() {
    const SPEED: f32 = 1.5;
    let holds = [[(0, "palm_l"), (1, "palm_r")]];
    for turns in [false, true] {
        for span in RATES {
            let mut play = Play::new(&[(-0.3, 0.0, 0.0), (0.3, 0.0, 0.0)], false, &holds, Clip::Walks, span);
            play.begin();
            play.close().unwrap_or_else(|| panic!("{turns}, {span}: {} m", play.open()));
            play.ticks(10);
            play.fastest = 0.0;
            let from = play.time;
            let mut open = 0.0_f32;
            for _ in 0..180 * TICK / span {
                let seconds = (play.time + span - from) as f32 / TICK as f32 / 60.0;
                // Half a second straight on, a quarter turn in one, and straight on.
                let yaw = if turns { (seconds - 0.5).clamp(0.0, 1.0) * PI / 2.0 } else { 0.0 };
                let step = SPEED * span as f32 / TICK as f32 / 60.0;
                let ahead = quat_rotate(quat_from_axis_angle(Vec3::Y, yaw), Vec3::Z) * step;
                let was = play.stage.actors[0].root.rotation;
                let middle =
                    (play.stage.actors[0].root.translation + play.stage.actors[1].root.translation) * 0.5;
                let now = quat_from_axis_angle(Vec3::Y, yaw);
                for actor in &mut play.stage.actors {
                    let beside = quat_rotate(now * was.inverse(), actor.root.translation - middle);
                    actor.root = Frame { translation: middle + ahead + beside, rotation: now };
                }
                play.frame();
                open = open.max(play.open());
            }
            assert!(!play.lost() && open < 0.010, "{turns}, {span}: {open} m");
            assert!(play.fastest < 1.0, "{turns}, {span}: {}", play.fastest);
            let went = play.stage.actors[0].root.translation.length();
            assert!(went > 3.0, "{went} m");
        }
    }
}

/// Whoever runs off from under a hand at 6 m/s drags nobody along: it's let go as soon as any hold that's open.
#[test]
fn whoever_runs_past_is_let_go() {
    for span in RATES {
        let mut play =
            Play::new(&facing(0.5), false, &[[(0, "palm_r"), (1, "shoulder_top_l")]], Clip::Still, span);
        let wishes = play.begin();
        play.close().unwrap_or_else(|| panic!("{span}: {} m", play.open()));
        play.ticks(10);
        play.fastest = 0.0;
        let from = play.time / TICK;
        let stood = play.stage.actors[0].drawn;
        let mut leant = 0.0_f32;
        for _ in 0..200 * TICK / span {
            play.stage.actors[1].root.translation.x += 6.0 * span as f32 / TICK as f32 / 60.0;
            play.frame();
            let pelvis = play.stage.actors[0].drawn[0].translation;
            leant = leant.max(pelvis.distance(stood[0].translation));
        }
        let ended = play.stage.when(What::Ended(key(play.group, &wishes[0]), Why::Open));
        assert_eq!(ended.len(), 1, "{span}: {:?}", play.stage.events);
        // It's open after a tick or two, for 15, and gone over the ramp that a hand 2 m away has: 112 at most.
        assert!(leant < 0.26 && play.fastest < 1.0, "{span}: {leant} m, {}", play.fastest);
        assert!(ended[0] - from < 20 + 112, "{span}: after {}", ended[0] - from);
    }
}
