//! What the hair of somebody in a group is told of the others, from the hold's beginning to whichever end.

use std::collections::BTreeSet;

use sapphire_anim::{MAX_OUTSIDE, Outside};

use super::*;
use crate::scene::joined::EMBRACE;

fn told(stage: &Stage, who: usize) -> Vec<Outside> {
    let driver = stage.scene.world().get::<GraphDriver>(stage.people[who].entity).expect("spawned");
    driver.springs.as_ref().expect("hair").others().to_vec()
}

/// Each part of `who` but their hands as it's drawn, in the world: its ends and how thick it is there.
fn parts(stage: &Stage, who: usize) -> Vec<([Vec3; 2], [f32; 2])> {
    let root = stage.people[who].root;
    let size = root.x_axis.length();
    let hands = [ProxyId::LeftHand, ProxyId::RightHand];
    let parts = ProxyId::ALL.iter().filter(|part| !hands.contains(part)).map(|&part| {
        let proxy = stage.body.proxy(part);
        let joint = root * stage.joint(who, proxy.segment.index());
        let ends = [proxy.a, proxy.b].map(|end| joint.transform_point3(end.into()));
        (ends, [proxy.radius_a, proxy.radius_b].map(|radius| radius * size))
    });
    parts.collect()
}

/// Whether what `who` is told is all of `other` as the frame draws them, for all that either is another size.
fn is_told_of(stage: &Stage, who: usize, other: usize) -> bool {
    let root = stage.people[who].root;
    let size = root.x_axis.length();
    let mut parts = parts(stage, other);
    told(stage, who).iter().all(|one| {
        let ends = one.ends.map(|end| root.transform_point3(end));
        let is_it = |(at, thick): &([Vec3; 2], [f32; 2])| {
            (0..2).all(|end| {
                at[end].distance(ends[end]) < 1e-4 && (thick[end] - one.radii[end] * size).abs() < 1e-4
            })
        };
        parts.iter().position(is_it).map(|at| parts.swap_remove(at)).is_some()
    }) && parts.is_empty()
}

/// In each frame of a hold everybody's hair is told of the other as that frame draws them, also of one who's smaller and while
/// nobody's posed anew, and always by the same keys.
#[test]
fn in_a_hold_hair_is_told_of_the_other_as_theyre_drawn() {
    for small in [None, Some(0), Some(1)] {
        let mut stage = Stage::pairs(SWAYS, 1);
        if let Some(small) = small {
            stage.people[small].root *= Mat4::from_scale(Vec3::splat(0.8));
        }
        stage.people[0].walks = Vec3::new(0.01, 0.0, 0.004);
        stage.people[1].walks = stage.people[0].walks;
        stage.frames(3, 1.0);
        assert!([0, 1].iter().all(|&who| told(&stage, who).is_empty()), "nobody holds anybody");
        stage.shake(0, 1);
        let mut keys = [BTreeSet::new(), BTreeSet::new()];
        for frame in 0..60 {
            let pace = if frame % 3 == 0 { AnimPace::FULL } else { AnimPace::Hold { off_screen: false } };
            stage.people.iter_mut().for_each(|person| person.pace = pace);
            stage.frame(1.0);
            for who in [0, 1] {
                assert!(is_told_of(&stage, who, 1 - who), "{who} in frame {frame}, {small:?} the smaller");
                keys[who].extend(told(&stage, who).iter().map(|one| one.key));
            }
        }
        assert!(keys.iter().all(|keys| keys.len() == MAX_OUTSIDE), "{keys:?}");
        assert!(keys[0].is_disjoint(&keys[1]));
    }
}

/// Somebody without hair is told nothing, and the others in the group are told of them all the same, whoever comes first.
#[test]
fn whoever_has_no_hair_is_told_of_to_the_others() {
    for bald in [0, 1] {
        let mut stage = Stage::pairs(SWAYS, 1);
        let entity = stage.people[bald].entity;
        stage.scene.world_mut().get_mut::<GraphDriver>(entity).expect("spawned").springs = None;
        stage.frames(3, 1.0);
        stage.shake(0, 1);
        stage.frames(3, 1.0);
        assert!(is_told_of(&stage, 1 - bald, bald), "{bald} has none");
    }
}

/// Hair is told of nobody from the frame on in which its owner is out of the group or alone in it, by whichever way.
#[test]
fn out_of_a_hold_hair_is_told_of_nobody() {
    use Leaves::*;
    for way in [LetsGo, Forced, Jumps, Rewinds, Dies, SwapsBody, StartsOver] {
        let (mut stage, hold) = Stage::shaking_by(SWAYS);
        assert!([0, 1].iter().all(|&who| !told(&stage, who).is_empty()));
        let entity = stage.people[0].entity;
        match way {
            LetsGo => assert!(stage.scene.let_go(hold)),
            Forced => stage.tear(0, Torn::Forced),
            Jumps => stage.people[0].cut = true,
            Rewinds => stage.people[0].ticks -= 60.0,
            Dies => {
                stage.scene.world_mut().despawn(entity);
                stage.people.remove(0);
            }
            SwapsBody => {
                let mut entity = stage.scene.world_mut().entity_mut(entity);
                let copy = entity.get::<GraphDriver>().expect("spawned").clone();
                entity.insert(copy);
            }
            StartsOver => stage.scene.start_run_over(),
        }
        let told_any = |stage: &Stage| (0..stage.people.len()).any(|who| !told(stage, who).is_empty());
        let both_in = |stage: &mut Stage| (0..stage.people.len()).filter(|&who| stage.is_in(who)).count() > 1;
        // A hold that's let go of ends with a frame's end, and that frame still had them in it.
        for _ in 0..60 {
            stage.frame(1.0);
            if way != LetsGo || !both_in(&mut stage) {
                break;
            }
            assert!(told_any(&stage), "{way:?}");
        }
        if way == LetsGo {
            stage.frame(1.0);
        }
        assert!(!both_in(&mut stage) && !told_any(&stage), "{way:?}");
    }
}

/// Hair is told of where the other is before its springs run in that frame, and not for the next: forgetting it after each frame
/// changes nothing that's drawn.
#[test]
fn hair_is_told_before_its_springs_run() {
    let [mut stage, mut forgets] = [(); 2].map(|()| {
        let mut stage = Stage::pairs(SWAYS, 1);
        // Close enough behind for their chest to be in the hair.
        stage.people[1].root = Mat4::from_translation(Vec3::new(0.0, 0.0, -0.14));
        stage.frames(3, 1.0);
        stage.shake(0, 1);
        stage
    });
    for frame in 0..30 {
        stage.frame(1.0);
        forgets.frame(1.0);
        assert_eq!(stage.drawn(0), forgets.drawn(0), "frame {frame}");
        let hair = forgets.people[0].entity;
        let mut driver = forgets.scene.world_mut().get_mut::<GraphDriver>(hair).expect("spawned");
        driver.springs.as_mut().expect("hair").set_others(&[]);
    }
}

/// The room for what hair is told is made with the hold: no frame of it takes anything from the heap, not the first either.
#[test]
fn telling_hair_takes_nothing_from_the_heap() {
    let mut stage = Stage::pairs(SWAYS, 2);
    stage.frames(3, 1.0);
    // The first hold of all makes what groups are solved in.
    stage.shake(0, 1);
    stage.frames(3, 1.0);
    stage.shake(2, 3);
    for frame in 0..10 {
        let ((), heap) = sapphire_core::alloc::count_in_scope(|| stage.frame(1.0));
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(heap.allocations, 0, "frame {frame}");
        }
        assert!([2, 3].iter().all(|&who| told(&stage, who).len() == MAX_OUTSIDE));
    }
}

/// The look-dev scene's embrace: each has their hands on the other, whose body their hair is told of, until they let go.
#[test]
fn the_look_dev_pair_embraces_and_lets_go() {
    let clip = clip(SWAYS);
    let table = ClipTable::new(0, [(TURNS, Clip::read(&clip).ok())].into_iter());
    let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
    scene.play_graph(driver(&table), GraphShow::new(GraphScript::Embrace));
    scene.add_partner(driver(&table)).expect("they're alike");
    let body = body();
    let book = HoldBook::shipped();
    let hold = book.find(EMBRACE).expect("it ships");
    for frame in 0..200 {
        scene.step();
        scene.animate_graph(&table, 1.0);
        let mut drawn = scene.world_mut().query::<(&GraphDriver, &RenderTransform)>();
        let mut both: Vec<_> = drawn.iter(scene.world()).collect();
        // The character stands behind.
        both.sort_by(|(_, a), (_, b)| a.0.w_axis.z.total_cmp(&b.0.w_axis.z));
        let place = |(who, anchor): (usize, AnchorId)| {
            let (driver, place) = both[who];
            let at = body.anchor(anchor).expect("everybody's");
            let joint = driver.pose_to_fit().model()[at.segment.index()];
            place.0.transform_point3(joint.transform_point3(Vec3::from_array(at.point)))
        };
        let apart = hold.contacts().iter().map(|one| place(one.from).distance(place(one.to)));
        let apart = apart.fold(0.0, f32::max);
        let told = both.iter().filter(|(driver, _)| {
            driver.springs.as_ref().is_some_and(|springs| springs.others().len() == MAX_OUTSIDE)
        });
        match (frame, told.count()) {
            (..18 | 180.., told) => assert!(apart > 0.2 && told == 0, "{frame}: {apart} m, {told}"),
            (80..138, told) => assert!(apart < 0.06 && told == 2, "{frame}: {apart} m, {told}"),
            _ => {}
        }
    }
}
