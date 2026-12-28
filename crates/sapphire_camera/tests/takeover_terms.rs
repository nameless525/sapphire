//! What a sequencer asks of a takeover beyond the tuning's blend: its own half-lives, an eye out of the
//! collision's rule, a cut between its shots, nobody on stage, and a blend out with a fight underneath.

mod common;

use common::{Moment, director, eye_overlaps, ground_with, open_ground};
use sapphire_camera::{CameraDirector, CameraFrame, CameraPose, ShotEye, TakeoverTerms};
use sapphire_math::{Quat, Vec2, Vec3};
use sapphire_physics::Shape;

const DT: f32 = 1.0 / 60.0;
const EXACT: TakeoverTerms = TakeoverTerms { eye: ShotEye::Exact, blend_half_life: 0.1 };

fn shot_at(eye: Vec3) -> CameraPose {
    CameraPose { eye, rotation: Quat::from_rotation_y(0.7), fov_y: 0.6 }
}

fn alone() -> CameraFrame {
    Moment::alone(Vec3::ZERO).frame(DT)
}

/// A wall the shot stands in, and a director settled well away from it.
#[test]
fn an_exact_shot_stands_where_its_author_put_it_even_in_a_wall() {
    let inside = Vec3::new(5.0, 2.0, 0.0);
    let world = ground_with(&[(Shape::Box { half_extents: Vec3::ONE }, inside)]);
    let mut camera = director();
    let radius = camera.tuning().collision.radius;
    camera.update(&alone(), &world);
    camera.set_takeover_terms(EXACT);
    camera.set_takeover(Some(shot_at(inside)));
    for _ in 0..120 {
        camera.update(&alone(), &world);
    }
    let pose = camera.pose();
    assert_eq!(pose.eye, inside);
    assert!(eye_overlaps(&world, &pose, radius).is_some(), "it really is in the wall");

    // The same shot and the same wall, by the collision's rule: out of it.
    let mut clear = director();
    clear.update(&alone(), &world);
    clear.set_takeover_terms(TakeoverTerms { eye: ShotEye::Clear, ..EXACT });
    clear.set_takeover(Some(shot_at(inside)));
    for _ in 0..120 {
        clear.update(&alone(), &world);
    }
    assert!(eye_overlaps(&world, &clear.pose(), radius).is_none());
}

/// An exact shot casts nothing for itself, so it costs nothing beyond the rigs beneath it.
#[test]
fn an_exact_shot_takes_no_extra_casts() {
    let world = open_ground();
    let casts = |terms: Option<TakeoverTerms>| {
        let mut camera = director();
        if let Some(terms) = terms {
            camera.set_takeover_terms(terms);
        }
        camera.set_takeover(Some(shot_at(Vec3::new(3.0, 2.0, 0.0))));
        for _ in 0..60 {
            camera.update(&alone(), &world);
        }
        camera.take_stats().casts
    };
    assert!(casts(Some(EXACT)) < casts(None));
}

#[test]
fn a_shorter_half_life_gets_there_sooner() {
    let world = open_ground();
    let share_after = |half_life: f32, frames: u32| {
        let mut camera = director();
        camera.update(&alone(), &world);
        let before = camera.pose();
        let shot = shot_at(before.eye + Vec3::new(4.0, 0.0, 0.0));
        camera.set_takeover_terms(TakeoverTerms { blend_half_life: half_life, ..EXACT });
        camera.set_takeover(Some(shot));
        for _ in 0..frames {
            camera.update(&alone(), &world);
        }
        (camera.pose().eye.x - before.eye.x) / 4.0
    };
    assert!(share_after(0.05, 6) > share_after(0.5, 6));
    assert!(share_after(0.05, 120) > 0.999);
}

#[test]
fn a_half_life_of_nothing_goes_at_once_both_ways() {
    let world = open_ground();
    let mut camera = director();
    let rigs = camera.update(&alone(), &world);
    let shot = shot_at(Vec3::new(9.0, 2.0, 9.0));
    camera.set_takeover_terms(TakeoverTerms { blend_half_life: 0.0, ..EXACT });
    camera.set_takeover(Some(shot));
    let there = camera.update(&alone(), &world);
    assert_eq!((there.eye, there.rotation, there.fov_y), (shot.eye, shot.rotation, shot.fov_y));
    camera.set_takeover(None);
    let back = camera.update(&alone(), &world);
    assert!(back.eye.distance(rigs.eye) < 1e-3, "{:?} {:?}", back.eye, rigs.eye);
}

#[test]
fn terms_that_arent_numbers_change_nothing() {
    let world = open_ground();
    let run = |half_life: Option<f32>| {
        let mut camera = director();
        camera.set_takeover_terms(EXACT);
        if let Some(blend_half_life) = half_life {
            camera.set_takeover_terms(TakeoverTerms { blend_half_life, ..EXACT });
        }
        camera.set_takeover(Some(shot_at(Vec3::new(4.0, 2.0, 0.0))));
        for _ in 0..5 {
            camera.update(&alone(), &world);
        }
        camera.pose()
    };
    for bad in [f32::NAN, f32::INFINITY, -1.0] {
        assert_eq!(run(Some(bad)), run(None));
    }
}

/// Terms are one takeover's: the next with none gets the tuning's again.
#[test]
fn terms_end_when_the_view_is_the_rigs_again() {
    let inside = Vec3::new(5.0, 2.0, 0.0);
    let world = ground_with(&[(Shape::Box { half_extents: Vec3::ONE }, inside)]);
    let mut camera = director();
    let radius = camera.tuning().collision.radius;
    camera.set_takeover_terms(TakeoverTerms { blend_half_life: 0.0, ..EXACT });
    camera.set_takeover(Some(shot_at(inside)));
    camera.update(&alone(), &world);
    assert_eq!(camera.pose().eye, inside);
    camera.set_takeover(None);
    camera.update(&alone(), &world);
    camera.update(&alone(), &world);
    camera.set_takeover(Some(shot_at(inside)));
    for _ in 0..240 {
        camera.update(&alone(), &world);
    }
    assert!(eye_overlaps(&world, &camera.pose(), radius).is_none());
}

/// A cut between a cinematic's shots lands its eye across a wall it would otherwise stop at, and leaves the
/// rigs' springs running: the view handed back is the same as if no cut had come.
#[test]
fn a_cut_between_shots_lands_the_eye_and_leaves_the_rigs_alone() {
    let wall = (Shape::Box { half_extents: Vec3::new(0.5, 5.0, 60.0) }, Vec3::new(-1.5, 5.0, 0.0));
    let world = ground_with(&[wall]);
    let run = |cut: bool| {
        let mut camera = director();
        let clear = TakeoverTerms { eye: ShotEye::Clear, blend_half_life: 0.05 };
        camera.set_takeover_terms(clear);
        camera.set_takeover(Some(shot_at(Vec3::new(3.0, 2.0, 0.0))));
        // The player runs, so the rigs' springs are mid-move when the shot changes.
        let moving = |t: f32| Moment::alone(Vec3::new(0.0, 0.0, 5.0 * t)).frame(DT);
        for frame in 0..60 {
            camera.update(&moving(frame as f32 * DT), &world);
        }
        let next = shot_at(Vec3::new(-6.0, 2.0, 2.0));
        camera.set_takeover(Some(next));
        if cut {
            camera.cut_takeover();
        }
        let landed = camera.update(&moving(1.0), &world);
        for frame in 61..120 {
            camera.update(&moving(frame as f32 * DT), &world);
        }
        camera.set_takeover_terms(TakeoverTerms { blend_half_life: 0.0, ..clear });
        camera.set_takeover(None);
        for frame in 120..300 {
            camera.update(&moving(frame as f32 * DT), &world);
        }
        (landed.eye, next.eye, camera.pose())
    };
    let (cut_eye, shot_eye, cut_back) = run(true);
    assert_eq!(cut_eye, shot_eye, "landed at once");
    let (slid_eye, shot_eye, slid_back) = run(false);
    assert!(slid_eye.distance(shot_eye) > 1.0, "without a cut it moves there: {slid_eye:?}");
    assert!(cut_back.eye.distance(slid_back.eye) < 1e-3, "and the rigs didn't notice");
}

#[test]
fn look_and_zoom_dont_reach_the_rigs_during_a_takeover() {
    let world = open_ground();
    let handed_back = |look: Vec2, zoom: f32| {
        let mut camera = director();
        camera.set_takeover_terms(EXACT);
        camera.set_takeover(Some(shot_at(Vec3::new(3.0, 2.0, 0.0))));
        for _ in 0..60 {
            camera.update(&CameraFrame { look, zoom, ..alone() }, &world);
        }
        camera.set_takeover(None);
        for _ in 0..240 {
            camera.update(&alone(), &world);
        }
        camera.pose()
    };
    assert_eq!(handed_back(Vec2::new(0.1, 0.05), 0.2), handed_back(Vec2::ZERO, 0.0));

    // And after, they do.
    let mut camera = director();
    camera.update(&alone(), &world);
    let before = camera.heading();
    for _ in 0..60 {
        camera.update(&CameraFrame { look: Vec2::new(0.05, 0.0), ..alone() }, &world);
    }
    assert!((camera.heading() - before).abs() > 0.5);
}

#[test]
fn nobody_on_stage_is_a_takeover_like_any_other() {
    let world = open_ground();
    let nobody = |dt| CameraFrame { player: None, target: None, ..Moment::alone(Vec3::ZERO).frame(dt) };
    let mut camera = director();
    let shot = shot_at(Vec3::new(3.0, 2.0, 1.0));
    camera.set_takeover_terms(TakeoverTerms { blend_half_life: 0.0, ..EXACT });
    camera.set_takeover(Some(shot));
    let pose = camera.update(&nobody(DT), &world);
    assert_eq!(pose, shot, "from the first frame there's ever been");

    // Someone walked off: the rigs hold on where they were, rather than where nobody isn't.
    let mut camera = director();
    let there = Moment::alone(Vec3::new(10.0, 0.0, 10.0));
    camera.cut();
    let held = camera.update(&there.frame(DT), &world);
    for _ in 0..30 {
        let pose = camera.update(&nobody(DT), &world);
        assert!(pose.eye.is_finite() && pose.eye.distance(held.eye) < 1e-2, "{:?}", pose.eye);
    }
}

/// A blend out with a fight underneath: the rigs have followed it all along, so what the view lands on is
/// exactly what it would have been with no takeover, mid-run and all.
#[test]
fn a_blend_out_lands_exactly_on_a_rig_that_kept_up_with_the_fight() {
    let world = open_ground();
    let moving = |frame: u32| {
        let t = frame as f32 * DT;
        Moment::against(Vec3::new(0.0, 0.0, 4.0 * t), Vec3::new(3.0, 0.0, 4.0 * t + 4.0)).frame(DT)
    };
    let mut plain = common::combat_director();
    let mut cinematic = common::combat_director();
    let mut landed = None;
    for frame in 0..600 {
        let start = frame == 60;
        if start {
            cinematic.set_takeover_terms(EXACT);
            cinematic.set_takeover(Some(shot_at(Vec3::new(-3.0, 3.0, 1.0))));
        }
        if frame == 240 {
            cinematic.set_takeover_terms(TakeoverTerms { blend_half_life: 0.1, ..EXACT });
            cinematic.set_takeover(None);
        }
        let plain_pose = plain.update(&moving(frame), &world);
        let pose = cinematic.update(&moving(frame), &world);
        assert!(pose.eye.is_finite() && pose.rotation.is_finite());
        if frame >= 340 {
            landed = Some((pose, plain_pose));
            assert!(
                pose.eye.distance(plain_pose.eye) < 0.02,
                "at {frame}: {:?} {:?}",
                pose.eye,
                plain_pose.eye
            );
            assert!((pose.fov_y - plain_pose.fov_y).abs() < 1e-3);
        }
    }
    assert!(landed.is_some());
}

/// A shake moves an exact shot without asking the world, and a full-weight shot without one is the pose.
#[test]
fn a_shake_moves_an_exact_shot_without_casting() {
    let inside = Vec3::new(5.0, 2.0, 0.0);
    let world = ground_with(&[(Shape::Box { half_extents: Vec3::ONE }, inside)]);
    let mut camera = director();
    camera.set_takeover_terms(TakeoverTerms { blend_half_life: 0.0, ..EXACT });
    camera.set_takeover(Some(shot_at(inside)));
    assert_eq!(camera.update(&alone(), &world).eye, inside);
    let presets = camera.tuning().shakes.presets.len();
    assert!(presets > 0);
    camera.fire_shake(sapphire_camera::ShakeId(0), 1.0);
    let mut moved = false;
    for _ in 0..20 {
        let pose = camera.update(&alone(), &world);
        assert!(pose.eye.distance(inside) < 1.0, "it stays by the shot, in the wall: {:?}", pose.eye);
        moved |= pose.eye != inside;
    }
    assert!(moved, "the shake reached it");
}

#[test]
fn simultaneous_cuts_are_consumed_on_the_same_frame() {
    let wall = (Shape::Box { half_extents: Vec3::new(0.5, 5.0, 60.0) }, Vec3::new(-1.5, 5.0, 0.0));
    let world = ground_with(&[wall]);
    let mut camera = director();
    camera.set_takeover_terms(TakeoverTerms { eye: ShotEye::Clear, blend_half_life: 0.0 });
    camera.set_takeover(Some(shot_at(Vec3::new(3.0, 2.0, 0.0))));
    camera.cut();
    camera.cut_takeover();
    camera.update(&alone(), &world);
    let next = shot_at(Vec3::new(-6.0, 2.0, 2.0));
    camera.set_takeover(Some(next));
    let moved = camera.update(&alone(), &world);
    assert!(moved.eye.distance(next.eye) > 1.0, "no second cut: {moved:?}");
    camera.cut_takeover();
    let paused = camera.update(&CameraFrame { dt: 0.0, ..alone() }, &world);
    assert_eq!(paused.eye, next.eye, "an explicit cut also works while paused");
}

#[test]
fn a_stationary_return_releases_the_outgoing_blend_on_the_same_frame() {
    let world = open_ground();
    for residual in [0.0, 5e-6, 2e-5] {
        let mut camera = director();
        let home = camera.update(&alone(), &world).eye;
        camera.set_takeover_terms(TakeoverTerms { eye: ShotEye::Clear, blend_half_life: 0.0 });
        camera.set_takeover(Some(shot_at(home + Vec3::X * residual)));
        camera.cut_takeover();
        camera.update(&alone(), &world);
        camera.set_takeover(None);
        camera.update(&alone(), &world);
        camera.set_takeover(Some(shot_at(home + Vec3::X * 3.0)));
        let next = camera.update(&alone(), &world);
        assert!(next.eye.distance(home) < 0.1, "{residual}: {:?}", next.eye);
    }
}

#[test]
fn invalid_shots_cannot_replace_a_playing_takeover() {
    let world = open_ground();
    let mut camera = director();
    let shot = shot_at(Vec3::new(5.0, 2.0, 1.0));
    camera.set_takeover(Some(shot));
    for bad in [
        CameraPose { rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), ..shot },
        CameraPose { fov_y: 0.0, ..shot },
        CameraPose { fov_y: std::f32::consts::PI, ..shot },
    ] {
        camera.set_takeover(Some(bad));
        camera.cut();
        assert_eq!(camera.update(&alone(), &world), shot);
    }
}

#[test]
fn enabling_collision_keeps_a_clear_shot_across_a_wall_and_frees_an_embedded_one() {
    let world = ground_with(&[(Shape::Box { half_extents: Vec3::new(0.2, 20.0, 20.0) }, Vec3::X * 2.0)]);
    for x in [4.0, 2.0] {
        let mut camera = director();
        camera.update(&alone(), &world);
        let shot = shot_at(Vec3::new(x, 2.0, 0.0));
        camera.set_takeover_terms(TakeoverTerms { eye: ShotEye::Exact, blend_half_life: 0.0 });
        camera.set_takeover(Some(shot));
        assert_eq!(camera.update(&alone(), &world).eye, shot.eye);
        camera.set_takeover_terms(TakeoverTerms { eye: ShotEye::Clear, blend_half_life: 0.0 });
        let pose = camera.update(&alone(), &world);
        assert!(eye_overlaps(&world, &pose, camera.tuning().collision.radius).is_none());
        if x > 2.0 {
            assert_eq!(pose.eye, shot.eye);
        }
    }
}

/// A cinematic's eye held by a wall, short of its shot on the other side, as a cutscene that goes through walls
/// takes over. With the cutscene over again while the eye's still on its way, the view goes home as smoothly.
#[test]
fn an_exact_shot_over_a_held_eye_eases_from_where_the_eye_was() {
    let wall = (Shape::Box { half_extents: Vec3::new(0.5, 40.0, 60.0) }, Vec3::new(-1.5, 0.0, 0.0));
    let world = ground_with(&[wall]);
    // A cut in goes at once, and so does the way back from one.
    for (blend_half_life, ends_after, most) in [(0.1, 200, 1.5), (0.1, 3, 1.5), (0.0, 200, f32::INFINITY)] {
        let mut camera = director();
        camera.update(&alone(), &world);
        camera.set_takeover_terms(TakeoverTerms { eye: ShotEye::Clear, blend_half_life: 0.0 });
        camera.set_takeover(Some(shot_at(Vec3::new(3.0, 2.0, 0.0))));
        camera.cut_takeover();
        camera.update(&alone(), &world);
        let across = shot_at(Vec3::new(-8.0, 2.0, 0.0));
        camera.set_takeover(Some(across));
        let mut last = camera.update(&alone(), &world).eye;
        assert!(last.distance(across.eye) > 7.0, "the wall holds it: {last}");

        camera.set_takeover(None);
        camera.set_takeover_terms(TakeoverTerms { eye: ShotEye::Exact, blend_half_life });
        let next = shot_at(Vec3::new(-8.0, 3.0, 1.0));
        camera.set_takeover(Some(next));
        for frame in 0..400 {
            if frame == ends_after {
                assert!(ends_after < 100 || camera.pose().eye == next.eye, "it gets there: {last}");
                camera.set_takeover(None);
            }
            let eye = camera.update(&alone(), &world).eye;
            assert!(
                eye.distance(last) < most,
                "{} m at frame {frame} of {blend_half_life}",
                eye.distance(last)
            );
            last = eye;
            if frame == 0 && blend_half_life == 0.0 {
                assert_eq!(eye, next.eye);
            }
        }
        let mut plain = director();
        let mut home = plain.update(&alone(), &world);
        for _ in 0..400 {
            home = plain.update(&alone(), &world);
        }
        assert!(last.distance(home.eye) < 0.02, "home: {last} for {}", home.eye);
    }
}

/// A cutscene skipped a frame or two after it took over from a cinematic that was handing back, whose eye a wall
/// had held far from its shot: none of the view is left to blend, and the eye still has most of the way to go.
#[test]
fn a_brief_exact_shot_over_a_held_eye_doesnt_drop_it_home() {
    let wall = (Shape::Box { half_extents: Vec3::new(0.5, 40.0, 60.0) }, Vec3::new(-1.5, 0.0, 0.0));
    let world = ground_with(&[wall]);
    for shown in 1..4 {
        let mut camera = director();
        let home = camera.update(&alone(), &world).eye;
        camera.set_takeover_terms(TakeoverTerms { eye: ShotEye::Clear, blend_half_life: 0.05 });
        camera.set_takeover(Some(shot_at(Vec3::new(-8.0, 2.0, 0.0))));
        camera.cut();
        camera.update(&alone(), &world);
        let across = shot_at(Vec3::new(8.0, 2.0, 6.0));
        camera.set_takeover(Some(across));
        let mut last = camera.update(&alone(), &world).eye;
        assert!(last.x < -2.0, "the wall holds it: {last}");
        camera.set_takeover(None);
        for _ in 0..4 {
            last = camera.update(&alone(), &world).eye;
        }
        camera.set_takeover_terms(TakeoverTerms { eye: ShotEye::Exact, blend_half_life: 0.3 });
        camera.set_takeover(Some(across));
        for frame in 0..400 {
            if frame == shown {
                camera.set_takeover(None);
            }
            let eye = camera.update(&alone(), &world).eye;
            assert!(eye.distance(last) < 3.0, "{} m at frame {frame} of {shown}", eye.distance(last));
            last = eye;
        }
        assert!(last.distance(home) < 0.02, "home: {last} for {home}");
    }
}

/// Such an eye, still on its way when the next shot's a cinematic's again, goes on from there.
#[test]
fn a_clear_shot_after_an_exact_one_whose_eye_was_on_its_way_doesnt_jump() {
    let wall = (Shape::Box { half_extents: Vec3::new(0.5, 40.0, 60.0) }, Vec3::new(-1.5, 0.0, 0.0));
    let world = ground_with(&[wall]);
    let mut camera = director();
    let clear = TakeoverTerms { eye: ShotEye::Clear, ..EXACT };
    camera.set_takeover_terms(clear);
    camera.set_takeover(Some(shot_at(Vec3::new(3.0, 2.0, 0.0))));
    camera.cut();
    camera.update(&alone(), &world);
    let across = shot_at(Vec3::new(-8.0, 2.0, 0.0));
    camera.set_takeover(Some(across));
    camera.update(&alone(), &world);
    camera.set_takeover_terms(EXACT);
    let mut last = camera.pose().eye;
    while last.x > -3.0 {
        last = camera.update(&alone(), &world).eye;
    }
    assert!(last.distance(across.eye) > 2.0, "past the wall, and not there yet: {last}");
    camera.set_takeover_terms(clear);
    for frame in 0..120 {
        let eye = camera.update(&alone(), &world).eye;
        assert!(eye.distance(last) < 1.5, "{} m at frame {frame}", eye.distance(last));
        last = eye;
    }
    assert!(last.distance(across.eye) < 1e-3, "it gets there: {last}");
}

/// The most the view moves and turns in one frame of `frames`, each a look input to give it.
fn most_moved(camera: &mut CameraDirector, frames: impl Iterator<Item = Vec2>) -> (f32, f32) {
    let world = open_ground();
    let mut last = camera.pose();
    frames.fold((0.0, 0.0), |(moved, turned): (f32, f32), look| {
        let pose = camera.update(&CameraFrame { look, ..alone() }, &world);
        let most =
            (moved.max(pose.eye.distance(last.eye)), turned.max(last.rotation.angle_between(pose.rotation)));
        last = pose;
        most
    })
}

/// A second shot while the first is still blending out: an ultimate's cinematic right after another's.
#[test]
fn a_new_takeover_comes_in_over_the_one_blending_out() {
    let mut camera = director();
    camera.update(&alone(), &open_ground());
    camera.set_takeover_terms(EXACT);
    camera.set_takeover(Some(shot_at(Vec3::new(8.0, 2.0, 0.0))));
    most_moved(&mut camera, [Vec2::ZERO; 120].into_iter());
    camera.set_takeover(None);
    most_moved(&mut camera, [Vec2::ZERO; 5].into_iter());
    let next = CameraPose { rotation: Quat::from_rotation_y(-1.2), ..shot_at(Vec3::new(-8.0, 2.0, 0.0)) };
    camera.set_takeover(Some(next));
    let (moved, turned) = most_moved(&mut camera, [Vec2::ZERO; 120].into_iter());
    assert!(moved < 2.0 && turned < 0.3, "{moved} m and {turned} rad in a frame");
    assert_eq!(camera.pose(), next);
}

/// A shot that faces the player, handing back as a thumb turns the view past opposite to it.
#[test]
fn a_blend_out_past_opposite_keeps_going_round_the_same_way() {
    let mut camera = director();
    camera.look_from(-0.15, 0.2);
    camera.update(&alone(), &open_ground());
    camera.set_takeover_terms(EXACT);
    let facing = Quat::from_rotation_y(std::f32::consts::PI);
    camera.set_takeover(Some(CameraPose { rotation: facing, ..shot_at(Vec3::new(0.0, 1.5, 3.0)) }));
    most_moved(&mut camera, [Vec2::ZERO; 120].into_iter());
    camera.set_takeover(None);
    let (_, turned) = most_moved(&mut camera, [Vec2::X * 0.03; 120].into_iter());
    // A blend this quick turns half way round at up to 0.45 rad a frame.
    assert!(turned < 0.6, "the view turned {turned} rad in a frame");
}

/// A shot that looks up a little, handing back as a flick takes the view right round and past it again: with the
/// two alike once more, the way between them still has a whole turn in it.
#[test]
fn a_blend_out_past_a_whole_turn_keeps_going_round_the_same_way() {
    let mut camera = director();
    camera.look_from(2.8, 0.2);
    camera.update(&alone(), &open_ground());
    camera.set_takeover_terms(TakeoverTerms { blend_half_life: 0.4, ..EXACT });
    let shot = CameraPose { rotation: Quat::from_rotation_x(0.3), ..shot_at(Vec3::new(0.0, 1.5, 3.0)) };
    camera.set_takeover(Some(shot));
    most_moved(&mut camera, [Vec2::ZERO; 240].into_iter());
    camera.set_takeover(None);
    let (_, turned) = most_moved(&mut camera, [Vec2::X * 0.15; 240].into_iter());
    // The whole turn unwinds at up to 0.2 rad a frame, over the flick's own 0.15.
    assert!(turned < 0.4, "the view turned {turned} rad in a frame");
}

/// A cut between shots while the blend in is still going, the first having turned past opposite the view.
#[test]
fn a_cut_during_the_blend_takes_the_short_way_to_the_new_shot() {
    let world = open_ground();
    let blended = |cut_from: Option<[f32; 2]>| {
        let mut camera = director();
        let home = camera.update(&alone(), &world).rotation;
        let turned = |yaw: f32| CameraPose {
            rotation: (home * Quat::from_rotation_y(yaw)).normalize(),
            ..shot_at(Vec3::new(3.0, 2.0, 0.0))
        };
        camera.set_takeover_terms(EXACT);
        for frame in 0..8 {
            let yaw = cut_from.map_or(-1.7, |[first, then]| if frame < 4 { first } else { then });
            camera.set_takeover(Some(turned(yaw)));
            camera.update(&alone(), &world);
        }
        camera.set_takeover(Some(turned(-1.7)));
        camera.cut_takeover();
        camera.update(&alone(), &world)
    };
    assert_eq!(blended(Some([2.9, 3.4])), blended(None));
}
