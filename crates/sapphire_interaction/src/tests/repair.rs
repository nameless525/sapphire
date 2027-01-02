//! What a push opens is closed again: as it sets in, while it lasts and as it ends, at any frame rate, and for nobody else.

use sapphire_body::Body;
use sapphire_contact_solver::{Obstacle, Solid};

use super::common::people::{apart, between};
use super::pushes::{blow, is_same};
use super::*;
use crate::counts::SolveFor::Mend;
use crate::leave::Pose;

/// How far apart the two stand, in metres.
const FAR: f32 = 0.55;

/// The second's palm on a place of the first one's.
fn palm(from: &str, to: &str) -> HoldContact {
    HoldContact { kind: ContactKind::Touch, facing: true, ..grip((1, from), (0, to), 0) }
}

/// The second's palms on the first one's shoulders, which a heavy push opens by more than it may, and whoever else stands at
/// `others` in the same group. Nobody gives way if there are no `responses`.
fn holding(responses: u8, others: &[(f32, f32, f32)]) -> Stage {
    let palms = [palm("palm_r", "shoulder_top_l"), palm("palm_l", "shoulder_top_r")];
    let (mut stage, hold) = touching(responses, &palms, FAR, others);
    stage.frames(60);
    assert!(stage.is_held(hold));
    stage
}

/// Two who stand `far` from each other and have just been told to touch by `contacts`.
fn touching(
    responses: u8,
    contacts: &[HoldContact],
    far: f32,
    others: &[(f32, f32, f32)],
) -> (Stage, HoldKey) {
    let mut stage = Stage::new(&[&[(0.0, 0.0, 0.0), (0.0, far, PI)], others].concat());
    stage.groups = Groups::new(7, Caps { responses, ..CAPS });
    stage.together(&(0..stage.actors.len()).collect::<Vec<_>>());
    stage.frame(TICK);
    let hold = stage.hold(contacts);
    (stage, hold)
}

/// How the two are drawn, and how the push alone would have them.
fn with_and_without(stage: &mut Stage) -> [[Pose; 2]; 2] {
    let drawn = [0, 1].map(|number| stage.actors[number].drawn);
    let group = &stage.groups.groups()[0];
    let alone = |number: usize| {
        let seat = group.seats[number].as_ref().expect("they're in");
        group.pushed_alone(seat).unwrap_or(drawn[number])
    };
    [drawn, [0, 1].map(alone)]
}

/// From the blow to rest nobody goes much farther in a tick than the push alone would have them go. In its first ticks a push
/// takes them 40 mm in one, and the repair up to 6 more. Later that's a millimetre. And it ends on the answer's own bits.
#[test]
fn a_repair_sets_in_and_ends_without_a_jump() {
    for (struck, way) in (0..2).flat_map(|struck| (0..3).map(move |way| (struck, way))) {
        let (mut stage, mut quiet) = (holding(1, &[]), holding(0, &[]));
        assert!(stage.groups.strike(who(struck), blow(2, way)));
        let (mut before, mut most) = (with_and_without(&mut stage), 0.0_f32);
        for tick in 1..=70 {
            stage.frame(TICK);
            quiet.frame(TICK);
            let now = with_and_without(&mut stage);
            for number in 0..2 {
                let [with, alone] = [0, 1].map(|of| apart(&now[of][number], &before[of][number]));
                let may = if tick <= 5 { 0.007 } else { 0.0015 };
                assert!(with < alone + may, "{struck} from {way}, tick {tick}: {with} m, and {alone} alone");
                most = most.max(apart(&now[0][number], &now[1][number]));
            }
            let is_off = (0..2).any(|number| !is_same(&now[0][number], &quiet.actors[number].drawn));
            let solves = stage.counts.solves(Mend).solves;
            assert_eq!(solves, u32::from(is_off), "{struck} from {way}, tick {tick}: one a frame till rest");
            before = now;
        }
        assert!(most > 0.01, "{struck} from {way}: {most} m, or this shows nothing");
        let is_home = |number: usize| is_same(&stage.actors[number].drawn, &quiet.actors[number].drawn);
        assert!(is_home(0) && is_home(1));
    }
}

/// With nothing kept from one frame to the next, a tick's end is drawn alike whatever frames led there, a frame solved twice is
/// one, and a pause holds what was drawn.
#[test]
fn a_repair_is_the_same_at_any_frame_rate() {
    /// The ticks at which a frame ends at 30, 60 and 144 a second.
    const SHARED: u64 = 10;
    let run = |many: u64, of: u64, times: usize| {
        let mut stage = holding(1, &[]);
        assert!(stage.groups.strike(who(0), blow(2, 0)));
        let begins = |frame: u64| frame * TICK * of / many;
        let mut seen = Vec::new();
        for frame in 0..30 * many / of {
            stage.frame_solved(begins(frame + 1) - begins(frame), times);
            if begins(frame + 1) % (SHARED * TICK) == 0 {
                seen.push([0, 1].map(|number| stage.actors[number].drawn));
            }
            let drawn = stage.actors[0].drawn;
            stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
            stage.frame(0);
            stage.actors.iter_mut().for_each(|actor| actor.is_still = false);
            assert!(is_same(&stage.actors[0].drawn, &drawn), "a pause, frame {frame}");
        }
        seen
    };
    let at_60 = run(1, 1, 1);
    assert!(
        at_60.len() == 3
            && run(1, 1, 2)
                .iter()
                .zip(&at_60)
                .all(|(twice, once)| { is_same(&twice[0], &once[0]) && is_same(&twice[1], &once[1]) })
    );
    for other in [run(1, 2, 1), run(12, 5, 1)] {
        for (one, other) in at_60.iter().zip(&other) {
            let most = apart(&one[0], &other[0]).max(apart(&one[1], &other[1]));
            assert!(most < 3e-4, "{most} m");
        }
    }
}

/// Somebody who holds nobody stands close behind whoever is struck. They keep their bits, and the repair keeps the others out of
/// them as they stand, and doesn't count on them to make room.
#[test]
fn whoever_isnt_pushed_isnt_moved_by_a_repair() {
    let run = |is_struck: bool| {
        let mut stage = holding(1, &[(0.0, -0.21, 0.0)]);
        assert!(!is_struck || stage.groups.strike(who(0), blow(2, 0)));
        let frames = (0..40).map(|_| {
            stage.frame(TICK);
            (stage.actors[2].drawn, stage.depth(0, 2), stage.counts.solves(Mend).solves)
        });
        frames.collect::<Vec<_>>()
    };
    let (struck, quiet) = (run(true), run(false));
    assert!(struck.iter().any(|frame| frame.2 > 0));
    for (tick, (now, without)) in struck.iter().zip(&quiet).enumerate() {
        assert!(is_same(&now.0, &without.0), "tick {tick}");
        assert!(now.1 < 1e-4, "tick {tick}: {} m deep in them", now.1);
    }
}

/// Torn out in a heavy recoil they're drawn on from where they were drawn, mended, and fade from there by no more than they may.
/// Whoever stays doesn't jump either.
#[test]
fn whoever_leaves_takes_the_repair_along() {
    for (leaves, after) in [(0, 2), (0, 4), (1, 3), (1, 7)] {
        let mut stage = holding(1, &[]);
        assert!(stage.groups.strike(who(0), blow(2, 0)));
        stage.frames(after);
        let [drawn, alone] = with_and_without(&mut stage);
        let mends = apart(&drawn[leaves], &alone[leaves]);
        assert!(mends > 0.006, "{leaves} after {after}: {mends} m, or this shows nothing");
        stage.groups.tear(who(leaves as u64), Torn::Forced);
        stage.frame(TICK);
        let [(_, kept)] = &mut stage.kept[..] else { panic!("they keep something") };
        let (clip, mut was) = (stage.actors[leaves].clip, drawn[leaves]);
        for tick in 0..40 {
            let mut pose = clip;
            let goes_on = kept.lay_on(&stage.body, &mut pose, if tick == 0 { 0 } else { TICK });
            let most = if tick == 0 { 1e-5 } else { 0.0501 };
            assert!(
                apart(&pose, &was) < most,
                "{leaves} after {after}, tick {tick}: {} m",
                apart(&pose, &was)
            );
            let turned = |(now, was): (&Frame, &Frame)| between(now.rotation, was.rotation).to_degrees();
            assert!(pose.iter().zip(&was).all(|pair| turned(pair) < 10.1));
            was = pose;
            if !goes_on {
                break;
            }
        }
        let stays = 1 - leaves;
        let mut before = drawn[stays];
        for tick in 1..=30 {
            let now = stage.actors[stays].drawn;
            let most = apart(&now, &before);
            assert!(most < 0.05, "{leaves} after {after}: whoever stays goes {most} m in tick {tick}");
            before = now;
            stage.frame(TICK);
        }
    }
}

/// Hands that may lie up to 5 cm from their place, and do by more than 1. In a recoil each stays where the answer has it on the
/// other, and neither goes to its place nor lies wherever in those 5 cm the push takes it.
#[test]
fn a_hand_goes_back_to_where_the_answer_has_it() {
    let palms = [palm("palm_r", "shoulder_top_l"), palm("palm_l", "shoulder_top_r")]
        .map(|palm| HoldContact { slide: 0.05, ..palm });
    for (struck, way) in (0..2).flat_map(|struck| (0..3).map(move |way| (struck, way))) {
        let [mut stage, mut quiet] = [1, 0].map(|responses| {
            let (mut stage, _) = touching(responses, &palms, FAR, &[]);
            stage.frames(61);
            stage
        });
        // Where a palm is from its place, by whoever has the place.
        let lies = |stage: &Stage, palm: &HoldContact| {
            let [(hand, on_hand), (held, place)] = [palm.from, palm.to].map(|(number, anchor)| {
                let Actor { body, drawn, root, .. } = &stage.actors[number];
                let anchor = body.anchor(anchor).expect("a standard anchor");
                let segment = Body::in_model(drawn)[anchor.segment.index()];
                (root.then(segment), Vec3::from_array(anchor.point))
            });
            held.inverse().point(hand.point(on_hand)) - place
        };
        assert!(palms.iter().any(|palm| lies(&quiet, palm).length() > 0.01), "or this shows less");
        assert!(stage.groups.strike(who(struck), blow(2, way)));
        for tick in 1..=60 {
            stage.frame(TICK);
            quiet.frame(TICK);
            for palm in &palms {
                let off = lies(&stage, palm).distance(lies(&quiet, palm));
                assert!(off < 0.0015, "{struck} from {way}, tick {tick}: {off} m off");
            }
        }
    }
}

/// While a hold comes in, over 105 ticks, the repair is laid on by as much as the hold weighs: all at once, somebody would go
/// 8 mm farther in a tick than the push takes them. And where a mend finds a way that's 35 mm long, it goes only so far along it.
#[test]
fn a_repair_comes_in_with_the_hold() {
    let palms = [palm("palm_r", "shoulder_top_l"), palm("palm_l", "shoulder_top_r")];
    let chest = [palm("palm_r", "sternum")];
    // How far apart they stand, after how many ticks one is hit, how much farther in a tick than with the push alone anybody may
    // go, and how far from there they may be taken.
    for (contacts, far, after, jumps, takes) in
        [(&palms[..], FAR, 61, 0.005, 0.014), (&chest[..], 0.45, 80, 0.015, 0.02)]
    {
        let contacts: Vec<_> = contacts.iter().map(|palm| HoldContact { comes: 105, ..*palm }).collect();
        let (mut jumped, mut taken) = (0.0_f32, 0.0_f32);
        for (struck, way) in (0..2).flat_map(|struck| (0..3).map(move |way| (struck, way))) {
            let (mut stage, _) = touching(1, &contacts, far, &[]);
            stage.frames(after);
            assert!(stage.groups.strike(who(struck), blow(2, way)));
            let mut before = with_and_without(&mut stage);
            for _ in 0..60 {
                stage.frame(TICK);
                let now = with_and_without(&mut stage);
                for number in 0..2 {
                    let [with, alone] = [0, 1].map(|of| apart(&now[of][number], &before[of][number]));
                    jumped = jumped.max(with - alone);
                    taken = taken.max(apart(&now[0][number], &now[1][number]));
                }
                before = now;
            }
        }
        assert!(
            jumped < jumps && (0.005..takes).contains(&taken),
            "after {after}: {jumped} m, and {taken} m"
        );
    }
}

/// Somebody else begins to take hold of whoever is struck, in the middle of it. That hold weighs next to nothing, and the repair
/// of the two who hold each other goes on all the same.
#[test]
fn a_repair_stays_when_somebody_else_takes_hold() {
    let run = |takes: bool| {
        let mut stage = holding(1, &[(0.0, -0.5, 0.0)]);
        assert!(stage.groups.strike(who(0), blow(2, 0)));
        stage.frames(3);
        if takes {
            stage.hold(&[HoldContact {
                from: (2, named("palm_r")),
                comes: 40,
                ..palm("palm_r", "scapula_r")
            }]);
        }
        let mut taken = Vec::new();
        for _ in 0..6 {
            stage.frame(TICK);
            let [drawn, alone] = with_and_without(&mut stage);
            taken.push(apart(&drawn[1], &alone[1]));
        }
        taken
    };
    let (two, three) = (run(false), run(true));
    assert!(
        two[0] > 0.01 && three.iter().zip(&two).all(|(three, two)| *three > 0.5 * two),
        "{three:?} of {two:?}"
    );
}

/// Whoever is pushed into a wall is taken out of it again while whoever held them is torn out, and not left in it from that tick on.
#[test]
fn whoever_stays_is_still_mended() {
    let palms = [palm("palm_r", "shoulder_top_l"), palm("palm_l", "shoulder_top_r")];
    let (mut stage, _) = touching(1, &palms, FAR, &[]);
    let wall = Obstacle {
        shape: Solid::Box { half: Vec3::new(0.5, 2.0, 2.0) },
        at: Frame { translation: Vec3::new(-0.64, 1.0, 0.0), ..Frame::IDENTITY },
        key: 0,
    };
    stage.groups.groups()[0].stand_among(&[wall]);
    stage.frames(60);
    assert!(stage.groups.strike(who(0), blow(2, 2)));
    stage.frames(3);
    let mended = |stage: &mut Stage| {
        let group = &stage.groups.groups()[0];
        let alone = group.seats[0].as_ref().and_then(|seat| group.pushed_alone(seat));
        apart(&stage.actors[0].drawn, &alone.expect("they're pushed"))
    };
    let before = mended(&mut stage);
    stage.groups.tear(who(1), Torn::Forced);
    stage.frame(TICK);
    let after = mended(&mut stage);
    assert!(before > 0.02 && after > 0.015, "{before} m, and {after} m once they're gone");
}

/// What a solve gives that gave up isn't to be shown. This one may hardly work, and one of the two is 20 cm nearer than
/// the other's arms leave room for.
#[test]
fn a_repair_that_gives_up_isnt_laid_on() {
    let mut stage = holding(1, &[]);
    assert!(stage.groups.strike(who(0), blow(2, 0)));
    stage.frames(3);
    let group = &mut stage.groups.groups()[0];
    let pushed = [0, 1].map(|slot| group.pushed_alone(group.seats[slot].as_ref()?));
    let [Some(mut first), Some(second)] = pushed else { panic!("both are pushed") };
    first[0].translation.z += 0.2;
    for (seat, pushed) in group.seats.iter_mut().flatten().zip([first, second]) {
        seat.pushed = Some(pushed);
    }
    let mut work = Work::with_room(Room { work: 1, ..Room::FOUR });
    group.mend(&group.answers(), &mut work);
    let solves = work.counts.solves(Mend);
    assert_eq!((solves.gave_up, solves.crossing), (1, 0), "or this shows nothing");
    for (seat, pushed) in group.seats.iter().flatten().zip([first, second]) {
        assert!(seat.pushed.is_some_and(|now| is_same(&now, &pushed)));
    }
}
