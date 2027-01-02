//! More contacts than there's room for. From outside nobody can ask for so little room, and no crowd of made-up people fills
//! what there is.

use std::sync::Arc;

use sapphire_body::{Blow, Body, SegmentId, Segments};
use sapphire_contact::MemberKey;
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_math::Vec3;

use crate::{Lost, Pose, Response, Tick, Went};

#[path = "../../sapphire_contact_solver/tests/common/mod.rs"]
mod people;

/// Room for the contacts of two, whose limbs come near their own trunks, and not for those of three.
const ROOM: usize = 12;

/// How far any joint is from one pose to the other, in metres.
fn apart(one: &Pose, other: &Pose) -> f32 {
    let [one, other] = [one, other].map(Body::in_model);
    one.iter().zip(&other).map(|(one, other)| one.translation.distance(other.translation)).fold(0.0, f32::max)
}

/// Three who stand far from each other, of whom `strikes` says who is struck in which tick. How far each is drawn off their pose
/// after each tick, how far that went in it, whether anybody has bodies, and whether it was lost for want of room.
fn run(contacts: usize, strikes: &[(usize, usize)]) -> Vec<([[f32; 2]; 3], [bool; 2])> {
    let body = Arc::new(people::person(1.0));
    let stands = [0.0, 3.0, 6.0].map(|x| people::moved(&people::standing(1.0), x, 0.0, 0.0));
    let key = |slot: usize| MemberKey::new(slot as u8, 1).expect("a slot");
    let mut response = Response::with_room(3, contacts).expect("a solver");
    let mut drawn = stands;
    let ticks = (0..60).map(|tick| {
        let members = std::array::from_fn(|slot| {
            let pose = stands.get(slot)?;
            Some(crate::Member {
                key: key(slot),
                body: &body,
                was: pose,
                is: pose,
                led: Segments::NONE.with(SegmentId::LeftFoot).with(SegmentId::RightFoot),
                is_frozen: false,
                blow: strikes
                    .contains(&(tick, slot))
                    .then(|| Blow { velocity: Vec3::Z * 5.0, ..Blow::default() }),
            })
        });
        let Went { lost } = response.step(&Tick {
            share: 1.0,
            epoch: 0,
            origin: Vec3::ZERO,
            members: &members,
            ties: &[],
            ground: &[],
        });
        let went = std::array::from_fn(|slot| {
            let now = response.pushed(key(slot), 1.0, &stands[slot]).unwrap_or(stands[slot]);
            let before = std::mem::replace(&mut drawn[slot], now);
            [apart(&now, &stands[slot]), apart(&now, &before)]
        });
        (went, [response.people.iter().flatten().any(crate::Person::has_bodies), lost == Some(Lost::NoRoom)])
    });
    let ticks = ticks.collect();
    assert!(!response.is_awake() && drawn == stands);
    ticks
}

/// A third is struck while two are in their recoil: that blow is lost, all bodies go, and the two fade from where they were.
/// The next one finds whoever it hits.
#[test]
fn one_contact_too_many_fades() {
    const FULL: usize = 4;
    const NEXT: usize = 9;
    let both = [(0, 0), (0, 1)];
    let ample = run(3 * crate::MEETS, &both);
    let full = run(ROOM, &[both[0], both[1], (FULL, 2)]);
    assert!(full[..FULL] == ample[..FULL], "there's room for two");
    let from = full[FULL - 1].0;
    for tick in FULL..60 {
        let (went, [has_bodies, _]) = full[tick];
        assert!(!has_bodies && went[2] == [0.0; 2], "tick {tick}: {went:?}");
        for ((from, before), [off, moved]) in from.iter().zip(&full[tick - 1].0).zip(went).take(2) {
            // A fifth of the way is more than any tick of a fade goes.
            assert!(from[0] > 0.02 && moved < 0.2 * from[0], "tick {tick}: {moved} m of {}", from[0]);
            assert!(off <= before[0], "tick {tick}: {off} m off, after {}", before[0]);
        }
    }
    let lost = |ticks: &[([[f32; 2]; 3], [bool; 2])]| {
        let is_lost = ticks.iter().enumerate().filter(|(_, (_, [_, is_lost]))| *is_lost);
        is_lost.map(|(tick, _)| tick).collect::<Vec<_>>()
    };
    assert_eq!((lost(&ample), lost(&full)), (vec![], vec![FULL]), "it's said of that tick alone");
    let again = run(ROOM, &[both[0], both[1], (FULL, 2), (NEXT, 2)]);
    for (tick, (late, early)) in again[NEXT..].iter().zip(&ample).enumerate().take(20) {
        let [late, early] = [late.0[2][0], early.0[0][0]];
        assert!((late - early).abs() < 2e-4, "{tick} ticks after the next: {late} m, and {early} at first");
    }
}
