//! The feet fitted to the controller (M6 A7): presentation fits the ground blend's legs where its feet
//! don't keep pace, changes nothing else a frame says, and the fixed step never fits them.

use sapphire_assets::graph::v2::{AnimGraph, GraphProgram, Target};
use sapphire_assets::graph::{Fit, FitLean};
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
/// and over a slow walk it gives the idle's share of the blend to the walk.
#[test]
fn the_fit_changes_only_the_pose_and_only_over_the_ground_blend() {
    let (humanoid, fitted, graph) = heroine(Some(FIT), Target::COOKED);
    let (_, plain, _) = heroine(None, Target::COOKED);
    let source = humanoid.source();
    let clips = source.as_slice();
    let (fitted, plain) = (humanoid.bind(&fitted), humanoid.bind(&plain));
    let mut with = GraphPlayer::new(Arc::clone(&fitted), humanoid.pose(), 11);
    let mut without = GraphPlayer::new(Arc::clone(&plain), humanoid.pose(), 11);
    let (mut fitted_frames, mut same_frames, mut engaged) = (0, 0, false);
    // Ticks since the layers last asked for the fit, and how many ways out ran their fade.
    let (mut out_for, mut last_ticks, mut faded) = (0.0, 0.0, 0);
    for step in session(&graph) {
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
    }
    assert!(faded > 0, "the session leaves the fit");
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
