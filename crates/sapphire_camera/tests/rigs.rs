//! What each rig does with look input, and what a shake does to the finished pose.

#![allow(clippy::print_stdout, reason = "with --nocapture, the measurements the crate's docs quote")]

mod common;

use common::{Moment, combat_director, director, fight, lock_on_director, open_ground, run};
use sapphire_camera::{CameraDirector, CameraFrame, CameraPose, CameraTuning, MAX_BYSTANDERS, Rig};
use sapphire_math::{Vec2, Vec3};

/// The view's yaw: from +Z toward +X.
fn yaw_of(pose: &CameraPose) -> f32 {
    let forward = pose.forward();
    forward.x.atan2(forward.z)
}

/// The view's pitch: above zero looks down.
fn pitch_of(pose: &CameraPose) -> f32 {
    (-pose.forward().y).asin()
}

fn wrapped(angle: f32) -> f32 {
    sapphire_math::det::wrap_angle(angle)
}

#[test]
fn a_cut_lands_on_the_rigs_goal_even_across_a_large_turn() {
    let world = open_ground();
    for rig in [Rig::Glide, Rig::Swim, Rig::Climb, Rig::LockOn, Rig::Combat] {
        let moment = match rig {
            Rig::LockOn | Rig::Combat => Moment::against(Vec3::ZERO, Vec3::Z * 10.0),
            Rig::Climb => Moment::climbing(Vec3::ZERO, Vec3::NEG_Z),
            _ => Moment::alone(Vec3::ZERO),
        };
        for rate in common::RATES {
            let mut frame = moment.frame(1.0 / rate as f32);
            frame.aspect = 4.0 / 3.0;
            let mut camera = director();
            camera.set_rig(rig, true);
            for yaw in [-3.0, -0.9, 1.1, 3.0, 3.3] {
                camera.look_from(yaw, 0.2);
                camera.cut();
                let pose = camera.update(&frame, &world);
                if let Some(target) = frame.target {
                    let point = pose.view().transform_point3(target.position + Vec3::Y);
                    assert!(
                        point.x.abs() < -point.z * (pose.fov_y * 0.5).tan() * frame.aspect,
                        "{rig:?} at {yaw}: {point}"
                    );
                } else {
                    assert!(yaw_of(&pose).abs() < 1e-4, "{rig:?} at {yaw}");
                }
            }
        }
    }
}

/// Look input adds to the yaw and pitch, as `CombatControls::look` gives them: a stick pushed right is a
/// negative yaw, which turns the view right.
#[test]
fn look_input_turns_the_yaw_and_pitch() {
    let world = open_ground();
    let mut camera = director();
    run(&mut camera, &world, 60, (0.0, 0.5), |_| Moment::alone(Vec3::ZERO), |_, _, _| {});

    // A second at 0.5 rad/s of yaw, and 0.1 rad/s of pitch, each way.
    for sign in [-1.0, 1.0] {
        let (yaw, pitch) = (yaw_of(&camera.pose()), pitch_of(&camera.pose()));
        let script = |t: f32| Moment {
            look_rate: if t < 1.5 { Vec2::new(0.5, 0.1) * sign } else { Vec2::ZERO },
            ..Moment::alone(Vec3::ZERO)
        };
        run(&mut camera, &world, 60, (0.5, 2.0), script, |_, _, _| {});
        let pose = camera.pose();
        assert!((wrapped(yaw_of(&pose) - yaw) - 0.5 * sign).abs() < 0.01, "{}", yaw_of(&pose) - yaw);
        assert!((pitch_of(&pose) - pitch - 0.1 * sign).abs() < 0.01, "{}", pitch_of(&pose) - pitch);
    }
}

/// The raw stick as a world direction, as `CombatControls::next_tick` turns it (`world_stick` in
/// `sapphire_controls`).
fn world_stick(raw: Vec2, camera_yaw: f32) -> Vec3 {
    sapphire_math::det::rotate_y(Vec3::new(-raw.x, 0.0, raw.y), camera_yaw)
}

/// What the app hands the mapping is the view it draws: forward walks away from the view and right walks
/// to the picture's right, read from the view matrix itself, as I1's `a_push_goes_where_the_view_goes`
/// does for the sandbox's camera. Every rig, with a wall bending the arm, and with a takeover.
#[test]
fn a_push_goes_where_the_view_goes() {
    let world = common::ground_with(&[(
        sapphire_physics::Shape::Box { half_extents: Vec3::new(30.0, 5.0, 1.0) },
        Vec3::new(0.0, 5.0, -3.5),
    )]);
    let moment = Moment::against(Vec3::ZERO, Vec3::new(5.0, 0.0, 3.0));
    let makers: [fn() -> CameraDirector; 3] = [director, combat_director, lock_on_director];
    for make in makers {
        for yaw in [0.0_f32, 0.35, 1.0, std::f32::consts::FRAC_PI_2, 2.5, -2.0, 40.0] {
            let mut camera = make();
            camera.look_from(yaw, 0.2);
            run(&mut camera, &world, 60, (0.0, 3.0), |_| moment, |_, _, _| {});
            assert_push_follows_the_view(&camera, yaw);
        }
    }

    let mut camera = director();
    let shot = CameraPose {
        eye: Vec3::new(3.0, 2.0, -1.0),
        rotation: sapphire_math::Quat::from_rotation_y(2.2) * sapphire_math::Quat::from_rotation_x(0.3),
        fov_y: 0.6,
    };
    camera.set_takeover(Some(shot));
    run(&mut camera, &world, 60, (0.0, 3.0), |_| moment, |_, _, _| {});
    assert_eq!(camera.pose(), shot);
    assert_push_follows_the_view(&camera, 2.2);
}

fn assert_push_follows_the_view(camera: &CameraDirector, yaw: f32) {
    let view = camera.pose().view();
    let right = view.row(0).truncate();
    let forward = -view.row(2).truncate();
    let ground = Vec3::new(forward.x, 0.0, forward.z).normalize();
    for (raw, want) in [(Vec2::Y, ground), (Vec2::X, right), (Vec2::NEG_Y, -ground)] {
        let got = world_stick(raw, camera.heading());
        assert!(got.distance(want) < 0.001, "{raw} from yaw {yaw}: {got}, the view's {want}");
    }
    let forward_yaw = sapphire_math::det::yaw_of_direction(forward);
    assert!(wrapped(camera.heading() - forward_yaw).abs() < 1e-4, "{} vs {forward_yaw}", camera.heading());
}

/// A shake moves the view and not the stick.
#[test]
fn a_shake_doesnt_move_the_heading() {
    let world = open_ground();
    let (mut quiet, mut shaken) = (director(), director());
    let moment = Moment::alone(Vec3::ZERO);
    let id = shaken.tuning().shake_id("finish").expect("a shipped preset");
    shaken.fire_shake(id, 1.0);
    let mut moved = 0.0_f32;
    for _ in 0..12 {
        let (a, b) = (
            quiet.update(&moment.frame(1.0 / 60.0), &world),
            shaken.update(&moment.frame(1.0 / 60.0), &world),
        );
        moved = moved.max(a.rotation.angle_between(b.rotation));
        assert_eq!(quiet.heading(), shaken.heading());
    }
    assert!(moved > 1e-3, "it shook by {moved} rad");
}

/// Zoom builds up as a log factor on the distance, within its limits, as `CombatControls::camera_zoom`
/// gives it: below zero moves closer.
#[test]
fn zoom_scales_the_distance_within_its_limits() {
    let world = open_ground();
    let tuning = CameraTuning::default_tuning();
    let at_rest = |camera: &mut CameraDirector, zoom: f32| {
        let moment = Moment::alone(Vec3::ZERO);
        for frame in 0..240 {
            let zoom = if frame < 60 { zoom / 60.0 } else { 0.0 };
            let frame = CameraFrame { zoom, ..moment.frame(1.0 / 60.0) };
            camera.update(&frame, &world);
        }
        camera.pose().eye.distance(Vec3::Y * 1.7 * tuning.explore.pivot_height)
    };
    let mut camera = director();
    assert!((at_rest(&mut camera, 0.0) - tuning.explore.distance).abs() < 0.01);
    let closer = at_rest(&mut camera, -0.2);
    assert!((closer - tuning.explore.distance * (-0.2_f32).exp()).abs() < 0.01, "{closer}");
    let further = at_rest(&mut camera, 0.2);
    assert!((further - tuning.explore.distance).abs() < 0.01, "{further}");

    let least = at_rest(&mut camera, -9.0);
    assert!((least - tuning.explore.distance * tuning.look.zoom_min.exp()).abs() < 0.01, "{least}");
    let most = at_rest(&mut camera, 9.0);
    assert!((most - tuning.explore.distance * tuning.look.zoom_max.exp()).abs() < 0.01, "{most}");
}

/// Zoom moves combat's preferred distance too, and can't bring it closer than fits both fighters.
#[test]
fn zoom_stays_inside_what_fits_both_fighters() {
    let world = open_ground();
    let moment = Moment::against(Vec3::ZERO, Vec3::new(6.0, 0.0, 8.0));
    let mut camera = combat_director();
    let mut worst = Vec2::ZERO;
    for frame in 1..=300 {
        let zoom = if frame < 60 { -1.0 / 60.0 } else { 0.0 };
        let pose = camera.update(&CameraFrame { zoom, ..moment.frame(1.0 / 60.0) }, &world);
        worst = worst
            .max(common::frame_use(&pose, &moment.player))
            .max(common::frame_use(&pose, &moment.target.expect("it has one")));
    }
    assert!(worst.max_element() < 0.9, "{worst}");
}

#[test]
fn the_pitch_stays_within_its_limits() {
    let world = open_ground();
    let tuning = CameraTuning::default_tuning();
    for (rate, limit) in [(8.0, tuning.look.pitch_min), (-8.0, tuning.look.pitch_max)] {
        let mut camera = director();
        let script = |_| Moment { look_rate: Vec2::new(0.0, -rate), ..Moment::alone(Vec3::ZERO) };
        let mut last = 0.0;
        run(&mut camera, &world, 60, (0.0, 3.0), script, |_, pose, _| last = pitch_of(pose));
        assert!((last - limit).abs() < 0.02, "{last} against {limit}");
    }
}

#[test]
fn a_high_target_cannot_store_a_pitch_turn_beyond_the_limit() {
    let world = common::ground_with_at(&[], -100.0);
    // Isolate lock-on. Combat would also pull the pitch toward its own, narrower limits.
    let mut camera = director();
    camera.set_rig(Rig::LockOn, true);
    let mut frame = Moment::against(Vec3::ZERO, Vec3::new(0.0, 20.0, 1.0)).frame(1.0 / 60.0);
    camera.update(&frame, &world);
    frame.look.y = -0.12;
    for _ in 0..240 {
        camera.update(&frame, &world);
    }
    let held = pitch_of(&camera.pose());
    assert!((held - camera.tuning().look.pitch_min).abs() < 0.01, "{held}");
    frame.look.y = 0.0;
    for _ in 0..60 {
        let released = pitch_of(&camera.update(&frame, &world));
        assert!(released >= held - 0.01, "released {released} from {held}");
    }
}

#[test]
fn a_spawn_heading_supersedes_a_pending_recenter_and_ignores_invalid_pairs() {
    let world = open_ground();
    let mut camera = lock_on_director();
    let frame = Moment::against(Vec3::ZERO, Vec3::X * 5.0).frame(1.0 / 60.0);
    camera.recenter();
    for _ in 0..240 {
        camera.update(&frame, &world);
    }
    camera.set_rig(Rig::LockOn, false);
    camera.recenter();
    camera.look_from(1.0, 0.1);
    for (yaw, pitch) in [(f32::NAN, 0.0), (0.0, f32::NAN)] {
        camera.look_from(yaw, pitch);
        camera.cut();
        let pose = camera.update(&Moment::alone(Vec3::ZERO).frame(1.0 / 60.0), &world);
        assert!((yaw_of(&pose) - 1.0).abs() < 1e-4);
        assert!((pitch_of(&pose) - 0.1).abs() < 1e-4);
    }
}

/// A recentre asked for as a rig that owned the heading fades out still turns the view: only a rig that's on
/// has a heading of its own to keep.
#[test]
fn a_recentre_asked_as_a_rig_fades_out_is_kept() {
    let world = open_ground();
    let facing = 2.0_f32;
    let on_the_face = Moment { player_yaw: facing, ..Moment::climbing(Vec3::ZERO, Vec3::Z) };
    let let_go = Moment { player_yaw: facing, ..Moment::alone(Vec3::ZERO) };
    let locked = Moment { player_yaw: facing, ..Moment::against(Vec3::ZERO, Vec3::NEG_Z * 5.0) };
    for (rig, on, off, stays_set) in [
        (Rig::LockOn, locked, locked, false),
        // One whose target or face went is as good as off, though it's still asked for.
        (Rig::LockOn, locked, let_go, true),
        (Rig::Climb, on_the_face, let_go, true),
        (Rig::Glide, let_go, let_go, false),
        (Rig::Swim, let_go, let_go, false),
    ] {
        let mut camera = director();
        camera.set_rig(rig, true);
        run(&mut camera, &world, 60, (0.0, 3.0), |_| on, |_, _, _| {});
        camera.set_rig(rig, stays_set);
        camera.look_from(-0.5, 0.2);
        run(&mut camera, &world, 60, (3.0, 3.0 + 1.0 / 60.0), |_| off, |_, _, _| {});
        assert!(camera.weight(rig) > 0.0, "{rig:?} is still fading out");
        camera.recenter();
        run(&mut camera, &world, 60, (3.1, 5.1), |_| off, |_, _, _| {});
        let yaw = yaw_of(&camera.pose());
        assert!(wrapped(yaw - facing).abs() < 0.05, "{rig:?}: {yaw} for {facing}");
    }
}

/// Recentring turns the view behind the player and levels it, and any input ends it.
#[test]
fn recentring_turns_behind_the_player() {
    let world = open_ground();
    let tuning = CameraTuning::default_tuning();
    let facing = 2.0_f32;
    let moment = Moment { player_yaw: facing, ..Moment::alone(Vec3::ZERO) };
    let mut camera = director();
    camera.look_from(-0.5, 0.9);
    camera.update(&moment.frame(1.0 / 60.0), &world);

    camera.recenter();
    run(&mut camera, &world, 60, (0.0, 2.0), |_| moment, |_, _, _| {});
    let pose = camera.pose();
    assert!(wrapped(yaw_of(&pose) - facing).abs() < 0.03, "{}", yaw_of(&pose));
    assert!((pitch_of(&pose) - tuning.explore.pitch).abs() < 0.03, "{}", pitch_of(&pose));

    // Interrupted by input, it stops where it got to.
    camera.look_from(-0.5, 0.9);
    camera.update(&moment.frame(1.0 / 60.0), &world);
    camera.recenter();
    run(&mut camera, &world, 60, (0.0, 0.05), |_| moment, |_, _, _| {});
    let nudge = Moment { look_rate: Vec2::new(0.1, 0.0), ..moment };
    camera.update(&nudge.frame(1.0 / 60.0), &world);
    let stopped = yaw_of(&camera.pose());
    run(&mut camera, &world, 60, (0.0, 1.0), |_| moment, |_, _, _| {});
    assert!(wrapped(yaw_of(&camera.pose()) - stopped).abs() < 0.3, "it stopped turning");
    assert!(wrapped(yaw_of(&camera.pose()) - facing).abs() > 1.0, "well short of behind them");
}

/// With no input for a while, a moving player gets the view back behind them, and a player standing still
/// only gets the pitch back.
#[test]
fn the_view_drifts_back_when_idle() {
    let world = open_ground();
    let tuning = CameraTuning::default_tuning();
    let facing = 1.0_f32;

    let mut camera = director();
    camera.look_from(-1.0, 0.8);
    let walking = move |t: f32| Moment { player_yaw: facing, ..Moment::alone(Vec3::new(3.0 * t, 0.0, 0.0)) };
    let mut last = camera.pose();
    run(&mut camera, &world, 60, (0.0, 12.0), walking, |_, pose, _| last = *pose);
    assert!(wrapped(yaw_of(&last) - facing).abs() < 0.05, "{}", yaw_of(&last));
    assert!((pitch_of(&last) - tuning.explore.pitch).abs() < 0.05, "{}", pitch_of(&last));

    let mut camera = director();
    camera.look_from(-1.0, 0.8);
    let standing = move |_| Moment { player_yaw: facing, ..Moment::alone(Vec3::ZERO) };
    run(&mut camera, &world, 60, (0.0, 12.0), standing, |_, pose, _| last = *pose);
    assert!(wrapped(yaw_of(&last) + 1.0).abs() < 0.01, "standing still keeps the yaw: {}", yaw_of(&last));
    assert!((pitch_of(&last) - tuning.explore.pitch).abs() < 0.05, "{}", pitch_of(&last));
}

/// Combat leaves look input free while the target stays in frame.
#[test]
fn combat_leaves_look_input_free_inside_the_frame() {
    let world = open_ground();
    let mut camera = combat_director();
    let moment = Moment::against(Vec3::ZERO, Vec3::new(0.0, 0.0, 3.0));
    run(&mut camera, &world, 60, (0.0, 1.0), |_| moment, |_, _, _| {});
    let start = yaw_of(&camera.pose());
    let script =
        |t: f32| Moment { look_rate: if t < 1.3 { Vec2::new(1.0, 0.0) } else { Vec2::ZERO }, ..moment };
    run(&mut camera, &world, 60, (1.0, 2.0), script, |_, _, _| {});
    assert!((wrapped(yaw_of(&camera.pose()) - start) - 0.3).abs() < 0.02, "{}", yaw_of(&camera.pose()));
}

/// Pushing past the limit turns the view back to it.
#[test]
fn combat_turns_back_past_its_limit() {
    let world = open_ground();
    let mut camera = combat_director();
    let far = Moment::against(Vec3::ZERO, Vec3::new(0.0, 0.0, 30.0));
    let script = |t: f32| Moment { look_rate: if t < 2.0 { Vec2::new(2.0, 0.0) } else { Vec2::ZERO }, ..far };
    run(&mut camera, &world, 60, (0.0, 5.0), script, |_, _, _| {});
    let off = wrapped(yaw_of(&camera.pose())).abs();
    println!("settled {off} rad off the line");
    assert!(off < 0.75, "{off} rad off a far target's line");
}

/// Lock-on: input only leans the view, within limits, and it returns when input lets go.
#[test]
fn lock_on_input_only_leans() {
    let world = open_ground();
    let tuning = CameraTuning::default_tuning().lock_on;
    let moment = Moment::against(Vec3::ZERO, Vec3::new(0.0, 0.0, 6.0));
    let mut camera = lock_on_director();
    run(&mut camera, &world, 60, (0.0, 2.0), |_| moment, |_, _, _| {});
    let held = camera.pose();
    assert!((wrapped(yaw_of(&held)).abs() - tuning.side_angle).abs() < 0.02, "{}", yaw_of(&held));

    // Pushed hard one way, as far as it goes and no further: the lean's limit.
    let (mut most, mut pushed) = (0.0_f32, 0.0_f32);
    for rate in [5.0_f32, -5.0] {
        let script = |_| Moment { look_rate: Vec2::new(rate, 0.0), ..moment };
        let start = yaw_of(&camera.pose());
        run(&mut camera, &world, 60, (0.0, 2.0), script, |_, pose, _| {
            pushed = pushed.max(wrapped(yaw_of(pose) - start).abs());
        });
        most = most.max(wrapped(yaw_of(&camera.pose()) - yaw_of(&held)).abs());
    }
    println!("leaned {most} rad, pushed {pushed} rad");
    assert!(most <= tuning.lean_yaw + 0.02, "{most}");
    assert!(most > tuning.lean_yaw * 0.8, "{most}");

    // Let go, it returns.
    run(&mut camera, &world, 60, (0.0, 3.0), |_| moment, |_, _, _| {});
    let back = camera.pose();
    assert!(wrapped(yaw_of(&back) - yaw_of(&held)).abs() < 0.02, "{}", yaw_of(&back));
    assert!((pitch_of(&back) - pitch_of(&held)).abs() < 0.02, "{}", pitch_of(&back));
}

/// Lock-on holds its side as the target goes all the way round the player.
#[test]
fn lock_on_keeps_its_side_as_the_target_circles() {
    let world = open_ground();
    let tuning = CameraTuning::default_tuning().lock_on;
    let radius = 4.0_f32;
    let script = move |t: f32| {
        let angle = 0.7 * t;
        Moment::against(Vec3::ZERO, Vec3::new(radius * angle.sin(), 0.0, radius * angle.cos()))
    };
    let mut camera = lock_on_director();
    let mut first_side = None;
    run(&mut camera, &world, 60, (0.0, 12.0), script, |time, pose, moment| {
        if time < 1.0 {
            return;
        }
        let target = moment.target.expect("it has one").position;
        let line = target.x.atan2(target.z);
        let off = wrapped(yaw_of(pose) - line);
        let side = *first_side.get_or_insert(off.signum());
        assert_eq!(off.signum(), side, "at {time}: {off} off the line");
    });
    assert!(tuning.side_angle > 0.0);
}

/// Letting go of a rig leaves the view where it was: it doesn't swing back to an old yaw.
#[test]
fn letting_go_of_a_rig_leaves_the_view_where_it_was() {
    let world = open_ground();
    let moment = Moment::against(Vec3::ZERO, Vec3::new(9.0, 0.0, 0.0));
    let mut camera = lock_on_director();
    camera.look_from(0.0, 0.2);
    run(&mut camera, &world, 60, (0.0, 3.0), |_| moment, |_, _, _| {});
    let held = yaw_of(&camera.pose());
    camera.set_rig(Rig::LockOn, false);
    camera.set_rig(Rig::Combat, false);
    let alone = Moment::alone(Vec3::ZERO);
    run(&mut camera, &world, 60, (0.0, 2.0), |_| alone, |_, _, _| {});
    assert!(wrapped(yaw_of(&camera.pose()) - held).abs() < 0.02, "{} from {held}", yaw_of(&camera.pose()));
}

/// The base rig can't be turned off, and a takeover can't be started by `set_rig`.
#[test]
fn set_rig_only_moves_the_framing_rigs() {
    let world = open_ground();
    let mut camera = director();
    camera.set_rig(Rig::Explore, false);
    camera.set_rig(Rig::Takeover, true);
    run(&mut camera, &world, 60, (0.0, 1.0), |_| Moment::alone(Vec3::ZERO), |_, _, _| {});
    assert_eq!(camera.weight(Rig::Explore), 1.0);
    assert_eq!(camera.weight(Rig::Takeover), 0.0);

    // A framing rig with no one to frame stays off, and the climb's rig with no face.
    camera.set_rig(Rig::Combat, true);
    camera.set_rig(Rig::Climb, true);
    run(&mut camera, &world, 60, (1.0, 2.0), |_| Moment::alone(Vec3::ZERO), |_, _, _| {});
    assert_eq!(camera.weight(Rig::Combat), 0.0);
    assert_eq!(camera.weight(Rig::Climb), 0.0);
}

/// A face facing -Z, which a climber at the origin faces into, looking along +Z.
const FACE: Vec3 = Vec3::new(0.0, 0.0, -1.0);

/// The climb's rig (M6 A16b): on a face, the view comes round square to it from wherever it was, stands its
/// distance back along the normal and looks up the face by its pitch.
#[test]
fn the_climb_rig_stands_off_the_face_square_to_it() {
    let world = open_ground();
    let tuning = CameraTuning::default_tuning().climb;
    let mut camera = director();
    camera.look_from(1.2, 0.2);
    let on_face = Moment::climbing(Vec3::new(0.0, 2.0, 0.0), FACE);
    run(&mut camera, &world, 60, (0.0, 0.5), |_| Moment::alone(on_face.player.position), |_, _, _| {});
    camera.set_rig(Rig::Climb, true);
    run(&mut camera, &world, 60, (0.0, 4.0), |_| on_face, |_, _, _| {});
    let pose = camera.pose();
    assert_eq!(camera.weight(Rig::Climb), 1.0);
    assert!(wrapped(yaw_of(&pose)).abs() < 0.01, "looks into the face: {}", yaw_of(&pose));
    assert!((pitch_of(&pose) - tuning.pitch).abs() < 0.01, "{}", pitch_of(&pose));
    let back = on_face.player.position.z - pose.eye.z;
    assert!((back - tuning.distance * tuning.pitch.cos()).abs() < 0.05, "{back} off the face");
    // Off it, the rig lets go and leaves the view where it was.
    let held = yaw_of(&pose);
    run(&mut camera, &world, 60, (0.0, 3.0), |_| Moment::alone(on_face.player.position), |_, _, _| {});
    assert_eq!(camera.weight(Rig::Climb), 0.0);
    assert!(wrapped(yaw_of(&camera.pose()) - held).abs() < 0.02, "{}", yaw_of(&camera.pose()));
}

/// Climbing along the face at the rig's lead speed, either way, the view stays square to the face: a held
/// sideways stick, read against the view (A16a's rule, by the camera's heading), climbs level along the face, with
/// nothing of it into or out of the face, which A16a would read as up or down. The next test holds the lead.
#[test]
fn the_climb_rig_stays_square_to_the_face_and_a_sideways_stick_climbs_level() {
    let world = open_ground();
    let tuning = CameraTuning::default_tuning().climb;
    assert!(tuning.lead > 0.0, "the tuned lead");
    for (way, sign) in [(Vec3::X, 1.0_f32), (Vec3::NEG_X, -1.0)] {
        let mut camera = director();
        camera.set_rig(Rig::Climb, true);
        let speed = tuning.lead_speed;
        let script = |t: f32| Moment::climbing(Vec3::new(0.0, 2.0, 0.0) + way * (speed * t), FACE);
        run(&mut camera, &world, 60, (0.0, 4.0), script, |_, _, _| {});
        let pose = camera.pose();
        assert!(wrapped(yaw_of(&pose)).abs() < 0.02, "square to the face: {} going {way}", yaw_of(&pose));
        assert!(pose.forward().z > 0.0, "still into the face");
        // The stick held the way the climber goes, read against this view, is level along the face.
        let stick = world_stick(Vec2::new(-sign, 0.0), camera.heading());
        assert!(stick.x * sign > 0.99 && stick.z.abs() < 0.02, "{stick} going {way}");
    }
}

/// Where the climb's rig puts the eye after four seconds climbing from 2 m up along `way` at the rig's lead
/// speed, with the climb tuning's lead set to `lead`.
fn climb_eye(way: Vec3, lead: f32) -> Vec3 {
    let world = open_ground();
    let mut camera = director();
    let mut tuning = camera.tuning().clone();
    tuning.climb.lead = lead;
    camera.set_tuning(tuning).expect("a lead of 0 or more is valid");
    camera.set_rig(Rig::Climb, true);
    let speed = camera.tuning().climb.lead_speed;
    let script = |t: f32| Moment::climbing(Vec3::new(0.0, 2.0, 0.0) + way * (speed * t), FACE);
    run(&mut camera, &world, 60, (0.0, 4.0), script, |_, _, _| {});
    camera.pose().eye
}

/// The pivot's lead itself: climbing along the face at the lead speed, the eye stands the tuned lead further
/// along the way she goes than with no lead, either way, and climbing straight up it leads nowhere. Against the
/// same run with a lead of 0, so the pivot's own lag behind a moving climber cancels out.
#[test]
fn the_climb_rigs_pivot_leads_the_climber_along_the_face_by_its_tuned_lead() {
    let lead = CameraTuning::default_tuning().climb.lead;
    for way in [Vec3::X, Vec3::NEG_X] {
        let ahead = (climb_eye(way, lead) - climb_eye(way, 0.0)).dot(way);
        assert!((ahead - lead).abs() < 0.05, "{ahead} m ahead going {way}, against {lead}");
    }
    let (eye, unled) = (climb_eye(Vec3::Y, lead), climb_eye(Vec3::Y, 0.0));
    assert!((eye - unled).x.abs() < 0.01, "no lead across the face climbing straight up: {eye} {unled}");
}

/// The level way into a face from its normal, as A16a's `into_face` has it: what the face-square heading looks along.
fn into_yaw(normal: Vec3) -> f32 {
    (-normal.x).atan2(-normal.z)
}

/// How far a held right stick, turned into the world by `camera_yaw`, climbs up or down a face whose normal is
/// `normal`: its part into the face, which A16a's `read` takes as up (out of it, down), at most 1.
fn rise_of_a_sideways_stick(camera_yaw: f32, normal: Vec3) -> f32 {
    world_stick(Vec2::X, camera_yaw).dot(Vec3::new(-normal.x, 0.0, -normal.z).normalize())
}

/// The heading while the climb's rig holds (M6 A20): look input holding the view 17° off square, against the rig's
/// pull, turns the view and not the heading, so a held sideways stick, read by it, climbs level along the face, where
/// read by the view's own heading it would climb 29% of the way up or down it (A16b's limit, 30% at 17°). Off the
/// face it's the view's again on the first frame.
#[test]
fn on_a_face_the_heading_stays_square_to_it_whatever_look_input_does() {
    let world = open_ground();
    let mut camera = director();
    camera.set_rig(Rig::Climb, true);
    let on_face = Moment::climbing(Vec3::new(0.0, 2.0, 0.0), FACE);
    run(&mut camera, &world, 60, (0.0, 3.0), |_| on_face, |_, _, _| {});
    assert_eq!(camera.weight(Rig::Climb), 1.0);

    // A thumb holding the view off square: each frame it pushes by a share of what's left to 17°, and a little
    // more against the rig's pull back.
    let off = 17.0_f32.to_radians();
    let dt = 1.0 / 60.0;
    let mut held = (f32::MAX, f32::MIN);
    for frame in 0..300 {
        let view = wrapped(yaw_of(&camera.pose()));
        let look = Vec2::new((off - view) * 0.5 + 0.01, 0.0);
        let pose = camera.update(&CameraFrame { look, ..on_face.frame(dt) }, &world);
        if frame < 120 {
            continue;
        }
        let view = wrapped(yaw_of(&pose));
        held = (held.0.min(view), held.1.max(view));
        assert!(wrapped(camera.heading() - into_yaw(FACE)).abs() < 1e-6, "square: {}", camera.heading());
        let level = rise_of_a_sideways_stick(camera.heading(), FACE);
        assert!(level.abs() < 1e-6, "a sideways stick climbs level: {level} up the face");
        let by_the_view = rise_of_a_sideways_stick(view, FACE);
        assert!(by_the_view.abs() > 0.27, "by the view's heading it would climb {by_the_view} up or down");
    }
    let degrees = (held.0.to_degrees(), held.1.to_degrees());
    println!("the view held {degrees:?}° off square");
    assert!(degrees.0 > 16.0 && degrees.1 < 18.5, "the view held {degrees:?}° off square, against 17°");

    // Off the face, the view's heading at once.
    let pose = camera.update(&Moment::alone(on_face.player.position).frame(dt), &world);
    assert!(
        wrapped(camera.heading() - yaw_of(&pose)).abs() < 1e-4,
        "{} vs {}",
        camera.heading(),
        yaw_of(&pose)
    );
}

/// The heading goes square when the rig is turned on with a face, before its blend has the view, so a grab's first
/// tick reads square, and back to the view's when it's turned off, whatever its weight. On with no face named, it
/// stays the view's.
#[test]
fn the_face_square_heading_follows_the_rigs_switch_not_its_blend() {
    let world = open_ground();
    let dt = 1.0 / 60.0;
    let mut camera = director();
    camera.look_from(0.6, 0.2);
    let at = Vec3::new(0.0, 2.0, 0.0);
    run(&mut camera, &world, 60, (0.0, 1.0), |_| Moment::alone(at), |_, _, _| {});
    camera.set_rig(Rig::Climb, true);
    let pose = camera.update(&Moment::alone(at).frame(dt), &world);
    assert!(wrapped(camera.heading() - yaw_of(&pose)).abs() < 1e-4, "no face named: the view's");

    camera.update(&Moment::climbing(at, FACE).frame(dt), &world);
    assert!(camera.weight(Rig::Climb) < 0.05, "the blend has barely begun: {}", camera.weight(Rig::Climb));
    assert!(wrapped(camera.heading() - into_yaw(FACE)).abs() < 1e-6, "square at once: {}", camera.heading());

    run(&mut camera, &world, 60, (0.0, 0.2), |_| Moment::climbing(at, FACE), |_, _, _| {});
    camera.set_rig(Rig::Climb, false);
    let pose = camera.update(&Moment::climbing(at, FACE).frame(dt), &world);
    let weight = camera.weight(Rig::Climb);
    assert!(weight > 0.0 && weight < 1.0, "still blending: {weight}");
    assert!(wrapped(camera.heading() - yaw_of(&pose)).abs() < 1e-4, "off: the view's");
}

/// Round a corner the controller turns the held face's normal tick by tick (M6 A16c's carry), and the heading turns
/// with it, square to whichever way the climber faces, however far the view lags.
#[test]
fn round_a_corner_the_heading_turns_with_the_carry() {
    let world = open_ground();
    let mut camera = director();
    camera.set_rig(Rig::Climb, true);
    let at = Vec3::new(0.0, 2.0, 0.0);
    let normal = |t: f32| {
        let turned = (t / 0.4).clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
        Vec3::new(-turned.sin(), 0.0, -turned.cos())
    };
    run(&mut camera, &world, 60, (0.0, 2.0), |_| Moment::climbing(at, FACE), |_, _, _| {});
    let dt = 1.0 / 60.0;
    let mut lag = 0.0_f32;
    for frame in 1..=60 {
        let t = frame as f32 * dt;
        let pose = camera.update(&Moment::climbing(at, normal(t)).frame(dt), &world);
        lag = lag.max(wrapped(yaw_of(&pose) - into_yaw(normal(t))).abs());
        let square = into_yaw(normal(t));
        assert!(
            wrapped(camera.heading() - square).abs() < 1e-6,
            "{t} s: {} against {square}",
            camera.heading()
        );
    }
    assert!(lag > 0.2, "the view lags the carry ({lag} rad), the heading doesn't");
}

/// A glider: from 30 m up facing +Z at the heroine's 6 m/s, sinking at 2 m/s, turning left (toward +X) at the
/// glide's 120° a second for a quarter turn from 3 s, then straight on.
fn gliding(t: f32) -> Moment {
    const STEP: f32 = 1.0 / 600.0;
    let yaw_at = |t: f32| ((t - 3.0) / 0.75).clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    let mut across = Vec3::ZERO;
    let steps = (t / STEP).round() as u32;
    for step in 0..steps {
        let yaw = yaw_at((step as f32 + 0.5) * STEP);
        across += Vec3::new(yaw.sin(), 0.0, yaw.cos()) * (6.0 * STEP);
    }
    let position = Vec3::new(across.x, 30.0 - 2.0 * t, across.z);
    Moment { player_yaw: yaw_at(t), ..Moment::alone(position) }
}

/// A swimmer at the surface heading along +X at the heroine's 2.5 m/s, bobbing 5 cm at 1.2 Hz as strokes would,
/// turning right round to −Z from 3 s.
fn swimming(t: f32) -> Moment {
    let yaw = std::f32::consts::FRAC_PI_2 * (1.0 + ((t - 3.0) / 1.0).clamp(0.0, 1.0));
    let along = 2.5 * t;
    let bob = 0.05 * (std::f32::consts::TAU * 1.2 * t).sin();
    Moment { player_yaw: yaw, ..Moment::alone(Vec3::new(along, bob, 0.0)) }
}

/// How long a follow rig's run lasts: past 3 s each script turns for a second at most.
const END: f32 = 10.0;

/// The safe frame the follow rigs keep their subject in, as a share of the screen's half width and height: the
/// framing tests' own.
const SAFE: Vec2 = Vec2::new(0.9, 0.9);

/// A follow rig (M6 A20), on from `rig`'s mode: it comes on over its blend and lets go, from a view 0.6 rad off it
/// comes round behind the subject, and through the subject's turn and after it stands behind along its facing,
/// `distance` back at its own pitch, keeps it in the safe frame throughout, and leaves the heading the view's.
/// Returns the eye's heights over the last second.
fn assert_follows(rig: Rig, script: fn(f32) -> Moment, tuning: sapphire_camera::FollowTuning) -> Vec<f32> {
    let world = open_ground();
    let mut camera = director();
    camera.look_from(script(0.0).player_yaw - 0.6, 0.0);
    run(&mut camera, &world, 60, (0.0, 0.5), script, |_, _, _| {});
    assert_eq!(camera.weight(rig), 0.0, "off until its mode turns it on");
    camera.set_rig(rig, true);
    let mut worst = Vec2::ZERO;
    let mut heights = Vec::new();
    run(&mut camera, &world, 60, (0.5, END), script, |t, pose, moment| {
        if t >= 1.5 {
            worst = worst.max(common::frame_use(pose, &moment.player));
        }
        if t >= END - 1.0 {
            heights.push(pose.eye.y);
        }
        let off = wrapped(yaw_of(pose) - moment.player_yaw);
        if (2.9..3.0).contains(&t) {
            assert!(off.abs() < 0.1, "{rig:?} at {t} s: {off} rad off behind, coming round");
        }
        if t >= END - 1.5 {
            assert!(off.abs() < 0.03, "{rig:?} at {t} s: {off} rad off behind");
            assert!((pitch_of(pose) - tuning.pitch).abs() < 0.03, "{rig:?} at {t} s: {}", pitch_of(pose));
        }
    });
    assert_eq!(camera.weight(rig), 1.0);
    println!("{rig:?}: the subject used {worst} of the frame");
    assert!(worst.x <= SAFE.x && worst.y <= SAFE.y, "{rig:?}: reached {worst}, outside {SAFE}");
    let pose = camera.pose();
    assert!(wrapped(camera.heading() - yaw_of(&pose)).abs() < 1e-4, "{rig:?}: the heading is the view's");
    let moment = script(END);
    let back = moment.player.position - pose.eye;
    let level = Vec2::new(back.x, back.z).length();
    // Within 0.6 m: the pivot trails a 6 m/s glider by about half a metre.
    let wanted = tuning.distance * tuning.pitch.cos();
    assert!((level - wanted).abs() < 0.6, "{rig:?}: {level} m back across the ground, against {wanted}");

    // Its mode over, it lets go and leaves the view where it was.
    camera.set_rig(rig, false);
    let held = yaw_of(&pose);
    let stopped = Moment { player_yaw: moment.player_yaw, ..Moment::alone(moment.player.position) };
    run(&mut camera, &world, 60, (0.0, 3.0), |_| stopped, |_, _, _| {});
    assert_eq!(camera.weight(rig), 0.0, "{rig:?} lets go");
    assert!(wrapped(yaw_of(&camera.pose()) - held).abs() < 0.03, "{rig:?}: {}", yaw_of(&camera.pose()));
    heights
}

/// The glide's rig follows the sinking glider from behind and above, looking down past it, and comes round behind
/// it through a turn.
#[test]
fn the_glide_rig_follows_a_sinking_glider_from_behind_and_above() {
    let tuning = CameraTuning::default_tuning().glide;
    assert_follows(Rig::Glide, gliding, tuning);
    let world = open_ground();
    let mut camera = director();
    camera.set_rig(Rig::Glide, true);
    run(&mut camera, &world, 60, (0.0, 2.5), gliding, |t, pose, moment| {
        if t > 1.0 {
            let chest = moment.player.position.y + moment.player.height * 0.8;
            assert!(pose.eye.y > chest + 1.0, "above the glider at {t} s: {} over {chest}", pose.eye.y);
        }
    });
}

/// The swim's rig follows the swimmer from behind, near level, and a stroke's bob barely moves it.
#[test]
fn the_swim_rig_follows_a_swimmer_from_behind_with_strokes_kept_out_of_the_view() {
    let tuning = CameraTuning::default_tuning().swim;
    let heights = assert_follows(Rig::Swim, swimming, tuning);
    let (low, high) = heights.iter().fold((f32::MAX, f32::MIN), |(low, high), &y| (low.min(y), high.max(y)));
    assert!(high - low < 0.05, "the eye bobs {} m against the swimmer's 0.1", high - low);
}

/// The heroine's swim on the traversal course (M6 A19): every fourth tick of `course-swim` from just before her
/// glide meets the pool's water to her climb out, as `tools/sapphire_replay/tests/course_swim.rs` writes it down
/// and holds it to the replay: the tick, her feet's place, her yaw and her mode.
const COURSE_SWIM: &str = include_str!("data/course_swim.frames");

/// The course's pool floor, which the swim's eye looks down at and must stay over.
const POOL_FLOOR: f32 = -3.0;

#[derive(Clone, Copy, Debug)]
struct SwimFrame {
    tick: f32,
    feet: Vec3,
    yaw: f32,
    in_water: bool,
    diving: bool,
}

fn course_swim() -> Vec<SwimFrame> {
    COURSE_SWIM
        .lines()
        .map(|line| {
            let fields: Vec<&str> = line.split(' ').collect();
            let number = |at: usize| fields[at].parse::<f32>().expect("a number");
            SwimFrame {
                tick: number(0),
                feet: Vec3::new(number(1), number(2), number(3)),
                yaw: number(4),
                in_water: matches!(fields[5], "swim" | "dive"),
                diving: fields[5] == "dive",
            }
        })
        .collect()
}

/// The swim's rig in play (M6 A19, A20's rig on a real swimmer): on the frames of `course-swim`, on while she's
/// in the water as the arena sets it, from a second after each time she comes in, the rig keeps her in the safe
/// frame at the surface and comes round behind her once she has swum one way a while, keeps its eye over the
/// pool's floor, and lets go when she climbs out.
/// The faster vertical response on a dive keeps the whole body in frame through the descent.
#[test]
fn the_swim_rig_frames_the_course_swimmer_at_the_surface_and_under() {
    // The looser line under the surface: the share of the screen's half width and height her body may use, and
    // how far off her back the rig may sit.
    const UNDER: Vec2 = Vec2::new(0.9, 1.0);
    const UNDER_OFF: f32 = 0.2;
    let frames = course_swim();
    assert!(frames.len() > 150, "{} frames", frames.len());
    let (first, last) = (frames[0].tick, frames[frames.len() - 1].tick);
    // Her place `t` seconds in, between the written frames.
    let at = |t: f32| {
        let tick = (first + t * 60.0).clamp(first, last);
        let after = frames.iter().position(|frame| frame.tick >= tick).unwrap_or(frames.len() - 1).max(1);
        let (a, b) = (frames[after - 1], frames[after]);
        let s = ((tick - a.tick) / (b.tick - a.tick)).clamp(0.0, 1.0);
        let yaw = a.yaw + wrapped(b.yaw - a.yaw) * s;
        SwimFrame { feet: a.feet.lerp(b.feet, s), yaw, ..a }
    };
    let world = common::ground_with_at(&[], POOL_FLOOR);
    let mut camera = director();
    camera.look_from(frames[0].yaw, 0.0);
    let dt = 1.0 / 60.0;
    // At the surface ([0]) and under it ([1]): the most of the frame she used and its tick, the frames seen, the
    // frames of a straight swim, and the most the rig sat off her back on them and its tick.
    let mut worst = [(Vec2::ZERO, 0.0); 2];
    let (mut seen, mut settled, mut off_behind) = ([0_u32; 2], [0_u32; 2], [(0.0_f32, 0.0); 2]);
    let (mut since_in, mut was_in, mut out_again): (Option<f32>, bool, bool) = (None, false, false);
    for step in 1..=((last - first) as u32) {
        let t = step as f32 * dt;
        let frame = at(t);
        let tick = first + t * 60.0;
        // The arena's rule: the water's modes turn the swim's rig on.
        camera.set_rig(Rig::Swim, frame.in_water);
        camera.set_diving(frame.diving);
        let moment = Moment { player_yaw: frame.yaw, ..Moment::alone(frame.feet) };
        let pose = camera.update(&moment.frame(dt), &world);
        common::assert_finite_pose(&pose);
        // Each time she comes into the water.
        if frame.in_water && !was_in {
            since_in = Some(t);
        }
        was_in = frame.in_water;
        out_again |= since_in.is_some() && !frame.in_water;
        // Past the rig's blend in.
        if !(frame.in_water && since_in.is_some_and(|since| t - since > 1.0)) {
            continue;
        }
        let depth = usize::from(frame.diving);
        let used = common::frame_use(&pose, &moment.player);
        if used.y > worst[depth].0.y || used.x > worst[depth].0.x {
            worst[depth].1 = tick;
        }
        worst[depth].0 = worst[depth].0.max(used);
        assert!(pose.eye.y > POOL_FLOOR + 0.3, "{t} s: the eye at {} over the floor", pose.eye.y);
        seen[depth] += 1;
        // Behind her once she has swum one way for three seconds, at least 2 m of it: a follow rig comes round
        // behind a swimmer who moves, not one who treads water facing a new way.
        let held = (1..=12).all(|back| {
            let earlier = at(t - back as f32 * 0.25);
            earlier.in_water && wrapped(earlier.yaw - frame.yaw).abs() < 1e-3
        });
        let before = at(t - 3.0).feet;
        let swept = Vec2::new(frame.feet.x, frame.feet.z).distance(Vec2::new(before.x, before.z));
        if held && swept > 2.0 {
            let off = wrapped(yaw_of(&pose) - frame.yaw).abs();
            if off > off_behind[depth].0 {
                off_behind[depth] = (off, tick);
            }
            settled[depth] += 1;
        }
    }
    for (depth, name) in ["at the surface", "under it"].iter().enumerate() {
        println!(
            "the swim rig on course-swim {name}: {} frames, the subject used {} (tick {}); behind her on {} frames \
             of a straight swim, at most {} rad off (tick {})",
            seen[depth],
            worst[depth].0,
            worst[depth].1,
            settled[depth],
            off_behind[depth].0,
            off_behind[depth].1
        );
    }
    assert!(
        seen[0] > 300 && seen[1] > 60 && settled[0] > 60 && settled[1] > 60,
        "{seen:?} seen, {settled:?} straight"
    );
    assert!(
        worst[0].0.x <= SAFE.x && worst[0].0.y <= SAFE.y,
        "reached {:?} at the surface, outside {SAFE}",
        worst[0]
    );
    assert!(off_behind[0].0 < 0.1, "{:?} rad off behind a straight swim at the surface", off_behind[0]);
    assert!(
        worst[1].0.x <= UNDER.x && worst[1].0.y <= UNDER.y,
        "reached {:?} under, outside {UNDER}",
        worst[1]
    );
    assert!(off_behind[1].0 < UNDER_OFF, "{:?} rad off behind her under", off_behind[1]);
    assert!(out_again, "the frames end with her out of the water");
    assert!(camera.weight(Rig::Swim) < 1.0, "it lets go as she climbs out");
}

/// The whole run with a shake fired against the same run without.
fn with_shake(setting: f32, fire: bool) -> Vec<CameraPose> {
    let world = open_ground();
    let mut camera = combat_director();
    camera.set_shake_setting(setting);
    let id = camera.tuning().shake_id("finish").expect("a shipped preset");
    let mut poses = Vec::new();
    for frame in 1..=240 {
        if frame == 60 && fire {
            camera.fire_shake(id, 1.0);
        }
        poses.push(camera.update(&fight(frame as f32 / 60.0).frame(1.0 / 60.0), &world));
    }
    poses
}

/// A shake is additive and leaves nothing behind: the run after it ends is bit for bit the run without it.
#[test]
fn a_shake_adds_to_the_pose_and_leaves_nothing_behind() {
    let (plain, shaken) = (with_shake(1.0, false), with_shake(1.0, true));
    assert_eq!(&plain[..59], &shaken[..59], "before it fires");
    let most = plain[60..100]
        .iter()
        .zip(&shaken[60..100])
        .map(|(a, b)| a.rotation.angle_between(b.rotation))
        .fold(0.0_f32, f32::max);
    assert!(most > 0.005, "it shook by {most} rad");
    assert!(most < 0.05, "and stayed within the limit: {most} rad");
    assert_eq!(&plain[100..], &shaken[100..], "after it ends");
}

/// A shake setting of 0 is exactly no shake, for players who need that.
#[test]
fn a_setting_of_zero_is_exactly_no_shake() {
    assert_eq!(with_shake(0.0, true), with_shake(1.0, false));
}

/// The same seed and the same fires shake the same, and another seed doesn't.
#[test]
fn shakes_are_deterministic_given_a_seed() {
    let run_with = |seed: u64| {
        let world = open_ground();
        let mut camera = CameraDirector::new(CameraTuning::default_tuning(), seed).expect("valid");
        let id = camera.tuning().shake_id("hit_heavy").expect("a shipped preset");
        let mut poses = Vec::new();
        for frame in 1..=120 {
            if frame % 20 == 0 {
                camera.fire_shake(id, 1.0);
            }
            poses.push(camera.update(&fight(frame as f32 / 60.0).frame(1.0 / 60.0), &world));
        }
        poses
    };
    assert_eq!(run_with(11), run_with(11));
    assert_ne!(run_with(11), run_with(12));
}

/// A shake's offset can't carry the eye into what it's touching.
#[test]
fn a_shake_cant_push_the_eye_into_a_wall() {
    use sapphire_physics::Shape;
    let world = common::ground_with(&[(
        Shape::Box { half_extents: Vec3::new(30.0, 5.0, 1.0) },
        Vec3::new(0.0, 5.0, -2.5),
    )]);
    let mut camera = director();
    let radius = camera.tuning().collision.radius;
    let id = camera.tuning().shake_id("finish").expect("a shipped preset");
    for frame in 1..=600 {
        if frame % 10 == 0 {
            camera.fire_shake(id, 3.0);
        }
        let pose = camera.update(&Moment::alone(Vec3::ZERO).frame(1.0 / 60.0), &world);
        assert!(common::eye_overlaps(&world, &pose, radius).is_none(), "{frame}: {}", pose.eye);
    }
}

/// Stats add up, and taking them resets them.
#[test]
fn stats_count_the_work() {
    let world = open_ground();
    let mut camera = combat_director();
    run(&mut camera, &world, 60, (0.0, 1.0), fight, |_, _, _| {});
    let stats = camera.take_stats();
    assert_eq!(stats.frames, 60);
    assert_eq!(stats.cuts, 1);
    assert!(stats.casts >= 60, "{stats:?}");
    assert_eq!(camera.take_stats().frames, 0);
}

/// Who else stands near the player keeps the combat rig back, as far as its limit lets it, so a foe beside
/// the two it frames is in the shot. Nobody, somebody far off or behind the view leaves it where it was,
/// and lock-on holds its line whoever's there.
#[test]
fn the_combat_rig_stands_back_for_a_bystander_near_the_player() {
    let world = open_ground();
    let moment = Moment::against(Vec3::ZERO, Vec3::new(0.0, 0.0, 3.0));
    let settled = |camera: &mut CameraDirector, bystander: Option<Vec3>| {
        let mut bystanders = [None; MAX_BYSTANDERS];
        bystanders[0] = bystander.map(common::enemy_at);
        let frame = CameraFrame { bystanders, ..moment.frame(1.0 / 60.0) };
        let mut pose = camera.update(&frame, &world);
        for _ in 0..900 {
            pose = camera.update(&frame, &world);
        }
        pose
    };
    let alone = settled(&mut combat_director(), None);
    let beside = Vec3::new(6.2, 0.0, 3.0);
    let by = |subject| common::frame_use(&alone, &common::enemy_at(subject)).max_element();
    assert!(by(beside) > 1.0, "the shot has to move for this to prove anything: {}", by(beside));

    let mut exact = combat_director();
    let mut tuning = exact.tuning().clone();
    tuning.combat.bystander_reach = [beside.length(); 2];
    exact.set_tuning(tuning).expect("a hard boundary");
    let on_edge = settled(&mut exact, Some(beside));
    assert!(on_edge.eye.distance(moment.player.position) > alone.eye.distance(moment.player.position));
    let pose = settled(&mut combat_director(), Some(beside));
    assert!(common::frame_use(&pose, &common::enemy_at(beside)).max_element() < 1.0, "it's in the shot");
    assert!(
        pose.eye.distance(moment.player.position) > alone.eye.distance(moment.player.position),
        "{pose:?}"
    );

    for (who, nobody) in [
        ("too far off", Vec3::new(30.0, 0.0, 30.0)),
        ("behind the view", Vec3::new(4.0, 0.0, -9.0)),
        ("not a number", Vec3::NAN),
    ] {
        assert_eq!(settled(&mut combat_director(), Some(nobody)), alone, "{who}");
    }

    let held = settled(&mut lock_on_director(), None);
    assert_eq!(settled(&mut lock_on_director(), Some(beside)).eye, held.eye, "lock-on holds its line");
}
