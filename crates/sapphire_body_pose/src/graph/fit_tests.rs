//! The feet fitted to the controller (M6 A7): presentation fits the ground blend's legs where its feet
//! don't keep pace, changes nothing else a frame says, and the fixed step never fits them.

use sapphire_pose_formats::graph::v2::{AnimGraph, GraphProgram, LayerMotion, Target};
use sapphire_pose_formats::graph::{Fit, FitLean};
use sapphire_time::{SUBTICKS_PER_TICK, SimTime};

use super::*;

use super::v2_tests::humanoid::{Humanoid, Script, Step, frozen, moving_at, read, session};

const FIT: Fit =
    Fit { stride: [0.25, 4.0], orient: 45.0, lean: Some(FitLean { accel: 1.0, turn: 3.0, most: 10.0 }) };

/// The frozen heroine's graph, with `fit` or none, compiled for `target`.
fn heroine(fit: Option<Fit>, target: Target) -> (Humanoid, GraphProgram, AnimGraph) {
    let (_, text) = frozen().into_iter().find(|(name, _)| name == "heroine").expect("the heroine is frozen");
    let mut graph = read(&text);
    graph.fit = fit;
    let humanoid = Humanoid::new(graph.clips.iter().map(|clip| clip.id));
    let program = graph.compile_for(target).unwrap_or_else(|error| panic!("{error}"));
    (humanoid, program, graph)
}

fn bits(player: &GraphPlayer) -> Vec<u32> {
    player
        .pose()
        .locals()
        .iter()
        .flat_map(|local| local.translation.to_array().into_iter().chain(local.rotation.to_array()))
        .map(f32::to_bits)
        .collect()
}

/// The fixed step's checksum bytes through `steps`.
fn fixed_bytes(humanoid: &Humanoid, program: &GraphProgram, steps: &[Step]) -> Vec<u8> {
    let source = humanoid.source();
    let mut history =
        FixedGraphHistory::try_new(humanoid.bind(program), humanoid.pose(), 11, source.as_slice())
            .unwrap_or_else(|error| panic!("{error}"));
    let (mut bytes, mut generation) = (Vec::new(), 0);
    for (frame, step) in steps.iter().enumerate() {
        generation += u32::from(step.input.cut);
        let stamp = GraphStepStamp {
            step: frame as u64,
            owner_now: SimTime::from_subticks((step.input.ticks * f64::from(SUBTICKS_PER_TICK)) as u64),
            generation,
        };
        let prepared = history.prepare(stamp, step.input, false).expect("a step forward");
        let changed =
            history.advance_prepared(prepared, step.turn, step.ground, step.gather.unwrap_or(false));
        bytes.push(u8::from(changed));
        history.write_canonical(&mut |chunk: &[u8]| bytes.extend_from_slice(chunk));
    }
    bytes
}

/// The fixed step runs the same bytes with a fit as without, bound as compiled or as the fixed step's
/// program, through the session that reaches every state.
#[test]
fn the_fixed_step_runs_the_same_with_a_fit_as_without() {
    let (humanoid, fitted, graph) = heroine(Some(FIT), Target::Simulation);
    let (_, plain, _) = heroine(None, Target::Simulation);
    let steps = session(&graph);
    let expected = fixed_bytes(&humanoid, &plain, &steps);
    assert_eq!(fixed_bytes(&humanoid, &fitted, &steps), expected);
    assert_eq!(fixed_bytes(&humanoid, &fitted.for_fixed_step(), &steps), expected);
    assert_eq!(
        fitted.for_fixed_step(),
        plain.for_fixed_step(),
        "the fixed step's program is the graph's without it"
    );
}

/// Presentation with a fit plays the same states, changes and teleports as without it through the session
/// (its pose, and the ground contact its blend tells foot IK, are the fit's);
/// standing, before she first moves, it poses the same bits too; in the air, in a move or felled it eases out;
/// it's gone, its stride, turn and lean (M6 A7b), within its fade of each way out, the lean leaning into a
/// turning facing as it goes; and over a slow walk it gives the idle's share of the blend to the walk.
#[test]
fn the_fit_changes_only_the_pose_and_is_gone_within_its_fade() {
    let (humanoid, fitted, graph) = heroine(Some(FIT), Target::COOKED);
    let (_, plain, _) = heroine(None, Target::COOKED);
    let source = humanoid.source();
    let clips = source.as_slice();
    let (fitted, plain) = (humanoid.bind(&fitted), humanoid.bind(&plain));
    let mut with = GraphPlayer::new(Arc::clone(&fitted), humanoid.pose(), 11);
    let mut without = GraphPlayer::new(Arc::clone(&plain), humanoid.pose(), 11);
    let (mut fitted_frames, mut same_frames, mut engaged) = (0, 0, false);
    // Ticks since the layers last asked for the fit, and how many ways out ran their fade; and the same for
    // the lean, out where a move, reaction, defeat or takeoff plays, counting the ways out it leaned at.
    let (mut out_for, mut last_ticks, mut faded) = (0.0, 0.0, 0);
    let (mut lean_out_for, mut leaned_out, mut lean_faded, mut was_leaning) = (0.0, false, 0, false);
    for step in session(&graph) {
        // Her facing turns all along, 3 rad/s, so she leans into it wherever she moves.
        with.set_facing((step.input.ticks * 0.05) as f32);
        if step.replace {
            with.replace(Arc::clone(&fitted));
            without.replace(Arc::clone(&plain));
        }
        if let Some(released) = step.gather {
            with.request_grounded_gather(released);
            without.request_grounded_gather(released);
        }
        let a = with.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        let b = without.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        assert_eq!(a, b);
        assert_eq!(with.state(), without.state());
        assert_eq!(with.teleports(), without.teleports());
        // Standing, before she first moves, it moves nothing; after, a pose it fitted can carry into a
        // crossfade.
        engaged |= step.input.locomotion.speed > 0.0;
        if engaged {
            fitted_frames += usize::from(with.fit.shown > 0.0);
        } else {
            assert_eq!(bits(&with), bits(&without), "nothing shown, nothing moved");
            same_frames += 1;
        }
        let quiet = !step.input.locomotion.grounded || step.input.combat.is_some() || step.input.defeated;
        assert!(!quiet || with.fit.shown < 1.0, "in the air, in a move or felled, the fit eases out");
        // Once a move, reaction, gather, brake, takeoff or defeat starts, the fit is gone within its fade.
        let dt = if step.input.cut { f64::INFINITY } else { step.input.ticks - last_ticks };
        last_ticks = step.input.ticks;
        out_for = if with.fit_wanted(&step.input) { 0.0 } else { out_for + dt };
        if out_for >= f64::from(fit::FADE_TICKS) {
            assert_eq!(with.fit.shown, 0.0, "{} ticks out of the fit", out_for);
            faded += 1;
        }
        let lean_quiet = !step.input.locomotion.grounded
            || step.input.locomotion.preparing_jump
            || with.layers.combat.is_some()
            || with.layers.reaction.is_some()
            || with.layers.defeated;
        if lean_quiet {
            if lean_out_for == 0.0 {
                leaned_out = was_leaning;
            }
            lean_out_for += if dt.is_finite() { dt } else { f64::from(fit::FADE_TICKS) };
        } else {
            lean_out_for = 0.0;
        }
        if lean_out_for >= f64::from(fit::FADE_TICKS) {
            assert_eq!(with.fit.lean, Vec2::ZERO, "{lean_out_for} ticks out of the lean");
            lean_faded += usize::from(leaned_out);
        }
        was_leaning = with.fit.lean != Vec2::ZERO;
    }
    assert!(faded > 0, "the session leaves the fit");
    assert!(lean_faded > 0, "and leaves a lean");
    assert!(fitted_frames > 0 && same_frames > 0, "{fitted_frames} fitted, {same_frames} not");

    // A slow walk: the blend gives the idle's share of its pose to the walk, the fit shows whole, and the
    // pose is another, while a player without the fit keeps the idle's share.
    let mut script = Script::new();
    script.hold(10, moving_at(0.0, 0.0));
    script.hold(90, moving_at(1.0, 0.0));
    let mut with = GraphPlayer::new(Arc::clone(&fitted), humanoid.pose(), 11);
    let mut without = GraphPlayer::new(Arc::clone(&plain), humanoid.pose(), 11);
    for step in script.finish() {
        with.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        without.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
    }
    assert_eq!(with.fit.shown, 1.0);
    let Motion::Blend(space) = &fitted.states[usize::from(with.layers.state)].motion else {
        panic!("walking on the ground's blend")
    };
    let idle = |player: &GraphPlayer| -> f32 {
        space
            .samples
            .iter()
            .zip(&player.layers.blend)
            .filter(|(sample, _)| !sample.sync)
            .map(|(_, w)| *w)
            .sum()
    };
    assert!(idle(&without) > 0.1, "the walk at 1 m/s is part idle: {}", idle(&without));
    assert_eq!(idle(&with), 0.0, "and fitted, none");
    let total: f32 = with.layers.blend.iter().take(space.samples.len()).sum();
    assert!((total - 1.0).abs() < 1e-5, "{total}");
    assert_ne!(bits(&with), bits(&without));
}

/// Neither the fitted stride nor the hips' turn jumps a tick where the feet or the controller fall still:
/// starting to 4 m/s and stopping from it with no gather requested, and starting a strafe square to the
/// left from standing, where the motion swings the turn to its most at once.
#[test]
fn the_fitted_stride_and_turn_ease_where_the_feet_fall_still_or_swing() {
    let (humanoid, fitted, _) = heroine(Some(FIT), Target::COOKED);
    let source = humanoid.source();
    let clips = source.as_slice();
    let fitted = humanoid.bind(&fitted);
    let mut stop = Script::new();
    stop.hold(10, moving_at(0.0, 0.0));
    stop.ramp(60, 0.0, 4.0, 0.0);
    stop.hold(60, moving_at(4.0, 0.0));
    stop.ramp(20, 4.0, 0.0, 0.0);
    stop.hold(60, moving_at(0.0, 0.0));
    let mut strafe = Script::new();
    strafe.hold(30, moving_at(0.0, 0.0));
    strafe.ramp(20, 0.0, 3.0, std::f32::consts::FRAC_PI_2);
    strafe.hold(60, moving_at(3.0, std::f32::consts::FRAC_PI_2));
    for (name, script) in [("stop", stop), ("strafe", strafe)] {
        let mut player = GraphPlayer::new(Arc::clone(&fitted), humanoid.pose(), 11);
        let shown = |fit: fit::FitFrame| (1.0 + (fit.ratio - 1.0) * fit.shown, fit.turn * fit.shown);
        let (mut was, mut most) = (shown(player.fit), (0.0_f32, 0.0_f32));
        for step in script.finish() {
            player.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
            let now = shown(player.fit);
            // Where a speed nears still, up to a little past the idle's: what crosses the fit's still.
            if step.input.locomotion.speed < 0.6 {
                most = (most.0.max((now.0 - was.0).abs()), most.1.max((now.1 - was.1).abs()));
            }
            was = now;
        }
        assert!(most.0 < 0.2, "{name}: the stride's scale moved {} a tick", most.0);
        assert!(most.1 < 12_f32.to_radians(), "{name}: the hips turned {}° a tick", most.1.to_degrees());
    }
}

/// The lean (M6 A7b): ahead as she speeds up and back as she slows, toward her left as she turns left, at
/// most the fit's, held where the clock is, and none at all for a fit without one. It turns the spine alone,
/// so every bone below it, the legs and their soles too, poses the same bits as with no lean.
#[test]
fn the_fit_leans_into_the_speeding_up_and_the_turn_from_the_spine_up() {
    let leaning = FIT;
    let upright = Fit { lean: None, ..FIT };
    let (humanoid, with, _) = heroine(Some(leaning), Target::COOKED);
    let (_, without, _) = heroine(Some(upright), Target::COOKED);
    let source = humanoid.source();
    let clips = source.as_slice();
    let (with, without) = (humanoid.bind(&with), humanoid.bind(&without));
    let most = FIT.lean.expect("a lean").most.to_radians();
    let spine = HumanBone::ALL.iter().position(|&bone| bone == HumanBone::Spine).expect("a spine");

    let mut script = Script::new();
    script.hold(10, moving_at(0.0, 0.0));
    script.ramp(30, 0.0, 4.0, 0.0);
    script.hold(60, moving_at(4.0, 0.0));
    script.ramp(20, 4.0, 0.0, 0.0);
    script.hold(30, moving_at(0.0, 0.0));
    let steps = script.finish();
    let mut a = GraphPlayer::new(Arc::clone(&with), humanoid.pose(), 11);
    let mut b = GraphPlayer::new(Arc::clone(&without), humanoid.pose(), 11);
    let (mut ahead, mut back, mut leaned) = (0.0_f32, 0.0_f32, 0);
    for (frame, step) in steps.iter().enumerate() {
        a.set_facing(0.0);
        a.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        b.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        assert_eq!(b.fit.lean, Vec2::ZERO, "no lean, none shown");
        assert!(a.fit.lean.length() <= most + 1e-6, "{}° at most", a.fit.lean.length().to_degrees());
        if (10..40).contains(&frame) {
            ahead = ahead.max(a.fit.lean.y);
        } else if (100..120).contains(&frame) {
            back = back.min(a.fit.lean.y);
        }
        let (bits_a, bits_b) = (bits(&a), bits(&b));
        let differs: Vec<usize> =
            (0..bits_a.len() / 7).filter(|&j| bits_a[j * 7..][..7] != bits_b[j * 7..][..7]).collect();
        assert!(differs.is_empty() || differs == [spine], "frame {frame}: the lean moved {differs:?}");
        leaned += usize::from(differs == [spine]);
    }
    assert!(ahead > 1_f32.to_radians(), "ahead as she speeds up: {}°", ahead.to_degrees());
    assert!(back < -1_f32.to_radians(), "back as she slows: {}°", back.to_degrees());
    assert!(leaned > 0, "the lean showed");
    assert!(
        a.fit.lean.length() < 0.1_f32.to_radians(),
        "upright, stood still: {}°",
        a.fit.lean.length().to_degrees()
    );

    // Turning on the spot at two radians a second, she leans nothing: a lean into a turn is its centripetal
    // acceleration's, her speed times its rate.
    let mut script = Script::new();
    script.hold(60, moving_at(0.0, 0.0));
    let mut a = GraphPlayer::new(Arc::clone(&with), humanoid.pose(), 11);
    for step in script.finish() {
        a.set_facing((step.input.ticks * 2.0 / CLOCK_RATE) as f32);
        a.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        assert_eq!(a.fit.lean, Vec2::ZERO, "a turn in place leans nothing");
    }

    // Turning left at a radian a second at 3 m/s, she leans to her left by 3 m/s² of the fit's 3° each;
    // a frozen clock holds it.
    let mut script = Script::new();
    script.hold(10, moving_at(0.0, 0.0));
    script.ramp(20, 0.0, 3.0, 0.0);
    script.hold(60, moving_at(3.0, 0.0));
    let steps = script.finish();
    let mut a = GraphPlayer::new(Arc::clone(&with), humanoid.pose(), 11);
    for step in &steps {
        a.set_facing((step.input.ticks / CLOCK_RATE) as f32);
        a.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
    }
    let held = a.fit.lean;
    let turn = FIT.lean.expect("a lean").turn;
    assert!(
        (held.x - (3.0 * turn).to_radians()).abs() < 0.5_f32.to_radians(),
        "into the turn: {}°",
        held.x.to_degrees()
    );
    let mut frozen = steps.last().expect("a step").input;
    frozen.locomotion = moving_at(0.0, 0.0);
    a.set_facing(-1.0);
    a.evaluate_with_support(&frozen, clips, 0, None, Some(0));
    assert_eq!(a.fit.lean, held, "a frozen clock holds the lean");
}

/// The warp (M6 A7b): a strafe square to the side, between the heroine's forward diagonal and her step back,
/// reads the blend at the diagonal on its own side, so the step back has hardly a share (the hips' turn, which
/// makes up what the feet's travel leaves, isn't read here: the stand-in clips' feet travel anywhere);
/// ahead, it reads the blend as the motion says.
#[test]
fn a_strafe_square_to_the_side_reads_the_blend_at_the_nearer_diagonal() {
    let (humanoid, fitted, _) = heroine(Some(FIT), Target::COOKED);
    let (_, plain, _) = heroine(None, Target::COOKED);
    let source = humanoid.source();
    let clips = source.as_slice();
    let (fitted, plain) = (humanoid.bind(&fitted), humanoid.bind(&plain));
    for (direction, warp) in
        [(std::f32::consts::FRAC_PI_2, 30_f32), (-std::f32::consts::FRAC_PI_2, -30.0), (0.0, 0.0)]
    {
        let mut script = Script::new();
        script.hold(10, moving_at(0.0, 0.0));
        script.ramp(20, 0.0, 3.0, direction);
        script.hold(60, moving_at(3.0, direction));
        let mut ahead = Script::new();
        ahead.ticks = script.ticks;
        ahead.hold(60, moving_at(3.0, 0.0));
        let mut with = GraphPlayer::new(Arc::clone(&fitted), humanoid.pose(), 11);
        let mut without = GraphPlayer::new(Arc::clone(&plain), humanoid.pose(), 11);
        for step in script.finish() {
            with.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
            without.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        }
        assert!(
            (with.fit.warp - warp.to_radians()).abs() < 1e-3,
            "{direction}: warped {}°",
            with.fit.warp.to_degrees()
        );
        assert_eq!(without.fit.warp, 0.0);
        let Motion::Blend(space) = &fitted.states[usize::from(with.layers.state)].motion else {
            panic!("strafing on the ground's blend")
        };
        let back = |player: &GraphPlayer| -> f32 {
            space
                .samples
                .iter()
                .zip(&player.layers.blend)
                .filter(|(s, _)| s.at.position().y < 0.0)
                .map(|(_, w)| *w)
                .sum()
        };
        if warp == 0.0 {
            assert_eq!(back(&with), back(&without));
        } else {
            // Read toward the diagonal on the motion's own side: it carries the most of the blend.
            let side = space
                .samples
                .iter()
                .zip(&with.layers.blend)
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(sample, _)| sample.at.position())
                .expect("a sample");
            assert!(side.x * direction.signum() > 0.0 && side.y > 0.0, "{direction}: read toward {side:?}");
            assert!(back(&without) > 0.1, "{direction}: the step back blends in: {}", back(&without));
            assert!(back(&with) < 0.1 * back(&without), "{direction}: and warped, hardly: {}", back(&with));
        }
        // Ahead again, the warp settles to none, not a hair.
        for step in ahead.finish() {
            with.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        }
        assert_eq!(with.fit.warp, 0.0, "{direction}: ahead again, no warp");
    }
}

/// The warp's side holds past the middle of a gap and changes no faster than the fit eases (M6 A7b): her
/// heading swept from square to her left to past the back diagonal at 3 m/s, a degree a tick, turns her
/// hips by at most 12° a tick and moves the step back's share by at most a quarter a tick.
#[test]
fn a_heading_swept_past_the_back_diagonal_turns_the_hips_and_the_blend_smoothly() {
    let (humanoid, fitted, _) = heroine(Some(FIT), Target::COOKED);
    let source = humanoid.source();
    let clips = source.as_slice();
    let fitted = humanoid.bind(&fitted);
    let mut script = Script::new();
    script.hold(10, moving_at(0.0, 0.0));
    script.ramp(20, 0.0, 3.0, std::f32::consts::FRAC_PI_2);
    script.hold(30, moving_at(3.0, std::f32::consts::FRAC_PI_2));
    for degree in 90..=150 {
        script.hold(1, moving_at(3.0, (degree as f32).to_radians()));
    }
    script.hold(30, moving_at(3.0, 150_f32.to_radians()));
    let mut player = GraphPlayer::new(Arc::clone(&fitted), humanoid.pose(), 11);
    let Motion::Blend(space) = &fitted.states[usize::from(fitted.start)].motion else {
        panic!("the start is the ground's blend")
    };
    let back = |player: &GraphPlayer| -> f32 {
        space
            .samples
            .iter()
            .zip(&player.layers.blend)
            .filter(|(s, _)| s.at.position().y < 0.0)
            .map(|(_, w)| *w)
            .sum()
    };
    let (mut was, mut most): (Option<(f32, f32)>, _) = (None, (0.0_f32, 0.0_f32));
    for (frame, step) in script.finish().into_iter().enumerate() {
        player.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        let now = (player.fit.turn * player.fit.shown, back(&player));
        if let Some((turn, share)) = was.filter(|_| frame > 40) {
            most = (most.0.max((now.0 - turn).abs()), most.1.max((now.1 - share).abs()));
        }
        was = Some(now);
    }
    assert!(most.0 < 12_f32.to_radians(), "the hips turned {}° a tick", most.0.to_degrees());
    assert!(most.1 < 0.25, "the step back's share moved {} a tick", most.1);
}

/// The crossing share (M6 A7c): read at the forward diagonal, the walk ahead and the step back, each 60° and
/// more off, give the shown share of their weight to the diagonal, keeping the sum; the idle is untouched,
/// half the fit gives half, little near the reading gives less, read past the diagonal less again, read
/// behind square nothing moves, and read ahead with nothing near it nothing moves either.
#[test]
fn a_strafe_gives_the_samples_off_its_way_to_the_diagonal() {
    let sample = |x: f32, z: f32, sync: bool| {
        let at = BlendPoint::new(x, z);
        Sample { clip: 0, at, speed: at.speed(), phase: 0.0, sync }
    };
    let diagonal = 60_f32.to_radians();
    let (sin, cos) = sapphire_math::det::sin_cos(diagonal);
    let samples = [
        sample(0.0, 0.0, false),
        sample(0.0, 2.0, true),
        sample(3.0 * sin, 3.0 * cos, true),
        sample(0.0, -1.0, true),
    ];
    let blend = [0.1, 0.3, 0.55, 0.05];
    let sum = |weights: &[f32]| weights.iter().sum::<f32>();

    let mut whole = blend;
    fit::take_the_crossing_share(&samples, &mut whole, diagonal, 1.0);
    assert_eq!(whole[0], 0.1, "the idle's weight is the idle share's to give");
    assert!(whole[1].abs() < 1e-6 && whole[3].abs() < 1e-6, "{whole:?}");
    assert!((whole[2] - 0.9).abs() < 1e-6, "{whole:?}");
    assert!((sum(&whole) - sum(&blend)).abs() < 1e-6);

    let mut half = blend;
    fit::take_the_crossing_share(&samples, &mut half, diagonal, 0.5);
    // Each gives half its weight; the diagonal takes it all, so the two keep their proportion to each other.
    assert!(
        (half[1] / half[3] - 6.0).abs() < 1e-4 && (half[2] / half[1] - 0.55 / 0.15).abs() < 1e-4,
        "{half:?}"
    );
    assert!((sum(&half) - sum(&blend)).abs() < 1e-6);

    // Read 10° off the diagonal, toward the walk: the walk, 50° off, keeps most of its weight.
    let mut between = blend;
    fit::take_the_crossing_share(&samples, &mut between, 50_f32.to_radians(), 1.0);
    assert!(between[1] > 0.5 * blend[1] && between[1] < blend[1], "{between:?}");
    assert!(between[2] > blend[2] && between[3].abs() < 1e-6, "{between:?}");

    // Read where little of the blend lies near (a tenth, of a quarter that gives in full): it gives less.
    let mut faint = [0.0, 0.6, 0.06, 0.0];
    fit::take_the_crossing_share(&samples, &mut faint, diagonal, 1.0);
    assert!(faint[1] > 0.1 && faint[1] < 0.6 && faint[2] < 0.6, "{faint:?}");
    assert!((sum(&faint) - 0.66).abs() < 1e-6);

    // Read past the diagonal, behind square to the side, it gives nothing; between, less.
    let mut square = blend;
    fit::take_the_crossing_share(&samples, &mut square, std::f32::consts::FRAC_PI_2, 1.0);
    assert_eq!(square, blend);
    let mut past = blend;
    fit::take_the_crossing_share(&samples, &mut past, 75_f32.to_radians(), 1.0);
    assert!(past[1] > 0.0 && past[1] < blend[1], "{past:?}");

    // Read straight behind with no weight on the step back: past square, nothing moves.
    let mut away = [0.0, 0.5, 0.5, 0.0];
    fit::take_the_crossing_share(&samples, &mut away, std::f32::consts::PI, 1.0);
    assert_eq!(away, [0.0, 0.5, 0.5, 0.0]);

    // Read straight ahead with all the weight 60° and more off it: nothing near keeps any to take the
    // share, so nothing moves.
    let mut off = [0.0, 0.0, 0.8, 0.2];
    fit::take_the_crossing_share(&samples, &mut off, 0.0, 1.0);
    assert_eq!(off, [0.0, 0.0, 0.8, 0.2]);
}

/// The crossing share is the ground's alone (M6 A7c): with a traversal on (a climb's blend reads velocity
/// too, and the fit fades over it after a grab), a 3 m/s strafe at 60° reads its blend as the warp turns it,
/// the walk ahead keeping its weight against the diagonal's (the idle's share keeps that ratio too); the
/// share would give the walk, 60° off, all of its weight. This graph has no climb, so the traversal plays
/// on over the ground's blend, the fit whole.
#[test]
fn a_traversal_reads_its_blend_without_the_crossing_share() {
    let (humanoid, fitted, _) = heroine(Some(FIT), Target::COOKED);
    let source = humanoid.source();
    let clips = source.as_slice();
    let fitted = humanoid.bind(&fitted);
    let strafe = moving_at(3.0, 60_f32.to_radians());
    let mut script = Script::new();
    script.hold(30, strafe);
    script.hold(6, LocomotionInput { traversal: TraversalMode::Climbing, ..strafe });
    let mut player = GraphPlayer::new(Arc::clone(&fitted), humanoid.pose(), 11);
    let mut read_off = 0;
    for step in script.finish() {
        player.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        if step.input.locomotion.traversal != TraversalMode::Climbing || player.fit.shown == 0.0 {
            continue;
        }
        let Motion::Blend(space) = &player.graph.states[usize::from(player.layers.state)].motion else {
            panic!("the ground's blend plays on");
        };
        let (sin, cos) = sapphire_math::det::sin_cos(player.fit.warp);
        let velocity = player.layers.velocity;
        let at = BlendPoint::new(velocity.x * cos - velocity.y * sin, velocity.y * cos + velocity.x * sin);
        let mut read = player.layers.blend;
        blend_weights_with_math(&space.points, at, &mut read, player.layers.math);
        let weighed = |ahead: bool| {
            (0..space.samples.len())
                .find(|&index| {
                    let place = space.samples[index].at;
                    let off = place.x().abs() > 1.0;
                    space.samples[index].sync && off != ahead && read[index] > 0.01
                })
                .expect("a weighed sample")
        };
        let (walk, diagonal) = (weighed(true), weighed(false));
        let kept = player.layers.blend[walk] / player.layers.blend[diagonal];
        let wanted = read[walk] / read[diagonal];
        assert!((kept - wanted).abs() < 1e-4, "the walk kept {kept} of the diagonal's, the reading {wanted}");
        read_off += 1;
    }
    assert_eq!(read_off, 6, "every traversal frame read the ground's blend");
}

/// A cut onto a strafe pops nothing (M6 A7c): out of a move, where the fit shows none, a cut onto a 3 m/s
/// strafe at 60° takes the crossing share whole on the cut frame itself, so the next frame's blend is the
/// same, not the walk's and the step back's weight handed to the diagonal a frame late.
#[test]
fn a_cut_onto_a_strafe_takes_the_crossing_share_on_the_cut_frame() {
    let (humanoid, fitted, graph) = heroine(Some(FIT), Target::COOKED);
    let source = humanoid.source();
    let clips = source.as_slice();
    let fitted = humanoid.bind(&fitted);
    let first_move = graph
        .layers
        .iter()
        .find_map(|layer| match &layer.plays {
            LayerMotion::Combat(combat) => combat.moves.first(),
            _ => None,
        })
        .map(|row| Name::intern(&row.name))
        .expect("a move");
    let strafe = moving_at(3.0, 60_f32.to_radians());
    let mut script = Script::new();
    script.hold(10, moving_at(0.0, 0.0));
    script.play(first_move, 20, 0.0);
    script.frame(1.0, strafe).input.cut = true;
    script.hold(2, strafe);
    let mut player = GraphPlayer::new(Arc::clone(&fitted), humanoid.pose(), 11);
    let mut blends = Vec::new();
    for step in script.finish() {
        player.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        if step.input.cut {
            assert_eq!(player.fit.shown, 1.0, "a cut shows the fit whole");
        }
        blends.push(player.layers.blend);
    }
    let (cut, next) = (&blends[blends.len() - 3], &blends[blends.len() - 2]);
    let most = cut.iter().zip(next).map(|(a, b)| (a - b).abs()).fold(0.0_f32, f32::max);
    assert!(most < 0.02, "the blend moved {most} the frame after the cut");
}
