//! Contacts that may slide: on the surface, inside their room, and as near to where the clip has the hand as that is.

use std::f32::consts::PI;

use sapphire_body::SegmentId;
use sapphire_contact::{ContactFlags, ContactKind, ContactLoad};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_math::Vec3;

mod common;
use common::*;

const DEGREE: f32 = PI / 180.0;

/// A flat palm comes to rest where a capsule's side goes over into its end, nearly as often as anywhere else: 7 of 1,500
/// didn't, and 24 while the side turned round all at once.
#[test]
fn a_palm_rests_on_the_seam_of_a_capsule() {
    let (mut dice, mut bench) = (Dice(23), Bench::with(Room::FOUR));
    let places = ["shoulder", "chest", "breastbone", "waist", "upper arm", "elbow", "upper back"];
    let mut restless = 0;
    for draw in 0..1500 {
        let (x, z, yaw) = (0.5 * dice.next(), 0.5 + 0.3 * dice.next(), PI * dice.next());
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (x, z, yaw)]);
        let side = if dice.next() > 0.0 { Left } else { Right };
        let hand = scene.grip((0, "palm", Right), (1, places[draw % places.len()], side));
        scene.goals[hand].flags = ContactFlags::ALIGN_NORMAL;
        scene.goals[hand].slide = 0.04 + 0.04 * dice.next();
        restless += usize::from(!bench.solve(&scene, 200).settled);
    }
    assert!(restless <= 12, "{restless} never settle");
}

/// A palm lies on the skin wherever it may slide to, and more room is never dearer: it goes as far as brings it nearest
/// to its clip, and stops at the edge.
#[test]
fn a_hand_slides_on_the_skin() {
    let mut bench = Bench::new();
    let places = ["breastbone", "shoulder", "upper arm", "waist", "elbow"];
    let (mut at_the_edge, mut inside) = (0, 0);
    for (place, flags) in places
        .iter()
        .flat_map(|place| [ContactFlags::NONE, ContactFlags::ALIGN_NORMAL].map(|flags| (*place, flags)))
    {
        let mut dearest = f32::MAX;
        for slide in [0.0, 0.01, 0.03, 0.05, 0.08] {
            // With the arm kept out of the chest there's more than one way to a place, and a longer one may be found.
            let scene = Scene { keep_out: false, ..hand_slides(place, slide, flags) };
            let report = bench.solve(&scene, 200);
            let hand = scene.goals.len() - 1;
            let (met, gap) = (bench.out.goal(hand), bench.gap(&scene, hand));
            assert!(report.settled, "{place}, {slide}: {report:?}");
            assert!(gap < 6e-3 && (met.gap - gap).abs() < 1e-5, "{place}, {slide}: {gap}, {met:?}");
            assert!(met.slid < slide + 6e-3, "{place}, {slide}: {met:?}");
            assert!(report.cost < dearest * 1.001, "{place}, {slide}: {} after {dearest}", report.cost);
            dearest = report.cost;
            if slide > 0.0 {
                *(if met.slid > slide - 1e-4 { &mut at_the_edge } else { &mut inside }) += 1;
            }
            // Round to the back of an elbow a wrist is at its limit. Elsewhere the most of 200 tries a hair apart is 3.16°.
            if flags == ContactFlags::ALIGN_NORMAL && place != "elbow" {
                let turn = bench.turned_off(&scene, hand);
                assert!(turn < 3.4 * DEGREE, "{place}, {slide}: {turn}");
            }
        }
    }
    assert!(at_the_edge > 10 && inside > 2, "{at_the_edge} at the edge and {inside} inside");
}

/// The way the hand faces goes round with the surface: a palm that slid round a back lies flat where it is, not as it
/// would have at the place it was asked at.
#[test]
fn a_hand_lies_flat_where_it_slid_to() {
    let mut bench = Bench::new();
    let scene = hand_slides("elbow", 0.05, ContactFlags::ALIGN_NORMAL);
    assert!(bench.solve(&scene, 200).settled);
    let hand = scene.goals.len() - 1;
    let met = bench.out.goal(hand);
    let [palm, place] = scene.goals[hand].ends.map(|site| whereabouts(&bench.poses(&scene), &site));
    assert!(met.slid > 0.04, "{met:?}");
    let off = |normal: Vec3| angle_between(-palm.normal, normal);
    // An elbow is a ball of 4 cm, so 4 cm round it is a radian.
    let turn = bench.turned_off(&scene, hand);
    assert!(turn < 0.02 && off(place.normal) > 0.8, "{turn}, {} off the place's", off(place.normal));
}

/// Less than a millimetre of room is none, and so is any that the contact says not to use.
#[test]
fn a_pin_is_a_pin() {
    let mut bench = Bench::new();
    let mut pinned = hand_slides("breastbone", 0.0, ContactFlags::ALIGN_NORMAL);
    let mut answer = |scene: &Scene| {
        let report = bench.solve(scene, 40);
        bits(scene, &bench, &report)
    };
    let wanted = answer(&pinned);
    assert_eq!(answer(&hand_slides("breastbone", 0.0009, ContactFlags::ALIGN_NORMAL)), wanted);
    let flags = ContactFlags::ALIGN_NORMAL | ContactFlags::PIN_TANGENT;
    assert_eq!(answer(&hand_slides("breastbone", 0.05, flags)), wanted);
    pinned.goals.last_mut().expect("the hand").slide = 0.05;
    assert_ne!(answer(&pinned), wanted);
}

/// One that asks for nothing yet moves nobody, and still says how far off it is.
#[test]
fn a_hand_may_slide_at_no_weight() {
    let mut bench = Bench::new();
    let mut scene = hand_slides("breastbone", 0.05, ContactFlags::ALIGN_NORMAL);
    let hand = scene.goals.len() - 1;
    scene.goals[hand].weight = ContactLoad::ZERO;
    let report = bench.solve(&scene, 200);
    let met = bench.out.goal(hand);
    assert!(report.settled && met.gap > 0.1, "{met:?}, {report:?}");
    assert!(apart(&scene.targets[0], &bench.pose(0)) < 1e-3);
}

/// On what isn't a body it slides on the plane, at the height it's asked at.
#[test]
fn a_hand_slides_on_a_table() {
    let mut bench = Bench::new();
    for gap in [0.0, 0.03, -0.01] {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
        let table = Place { point: Vec3::new(-0.2, 0.95, 0.4), normal: Vec3::Y, tangent: Vec3::Z };
        let ends = [on(0, 1.0, "palm", Right), Site::At(table)];
        let hand = scene.add(Goal { gap, slide: 0.1, ..goal(ContactKind::Touch, ends) });
        assert!(bench.solve(&scene, 200).settled);
        let met = bench.out.goal(hand);
        let palm = whereabouts(&bench.poses(&scene), &scene.goals[hand].ends[0]);
        assert!((palm.point.y - table.point.y - gap).abs() < 1e-3, "{gap}: {} high", palm.point.y);
        assert!(met.gap < 1e-3 && (met.slid - 0.1).abs() < 1e-3, "{gap}: {met:?}");
    }
}

/// What a hand carries has no capsule: a place on it slides on its own plane.
#[test]
fn a_hand_slides_on_what_another_carries() {
    let mut bench = Bench::new();
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.7, PI)]);
    let tray = Place { point: Vec3::new(0.0, -0.3, 0.02), normal: Vec3::Z, tangent: Vec3::NEG_Y };
    let ends = [on(0, 1.0, "palm", Right), Site::On { member: 1, segment: SegmentId::LeftHand, place: tray }];
    let hand = scene.add(Goal { slide: 0.02, ..goal(ContactKind::Touch, ends) });
    assert!(bench.solve(&scene, 200).settled);
    let [palm, tray] = scene.goals[hand].ends.map(|site| whereabouts(&bench.poses(&scene), &site));
    let (over, met) = ((palm.point - tray.point).dot(tray.normal), bench.out.goal(hand));
    assert!(over.abs() < 1e-3 && met.gap < 1e-3 && (met.slid - 0.02).abs() < 1e-3, "{over}: {met:?}");
}
