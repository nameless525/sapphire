//! Graph v2's runtime allocates nothing once a player is made: the heroine's graph through a
//! scripted session (locomotion with starts, stops and turns, jumps and every landing, a combo with
//! hitstop and cancels, reactions, a cut, a defeat and a replacement), on presentation's maths and the
//! fixed step's, with a debug snapshot taken every frame and `speed` overridden and let go along the way
//! (M6 A9), the eyes (M6 A22) jumping and blinking, their share turned down and back, and every move a hit
//! from behind plays its row's variant with the impact swinging (M6 A8), and the feet fitted to the
//! controller (M6 A7), with the blend warped on the strafes and the body leaning into a turning facing
//! (M6 A7b). Installs `CountingAllocator` as this test binary's global allocator.

use std::alloc::System;
use std::sync::Arc;

use sapphire_body_pose as body;
use sapphire_body_pose::graph::{FixedGraphHistory, GraphStepStamp};
use sapphire_body_pose::{GraphPlayer, GraphSnapshot, HitTaken};
use sapphire_core::Name;
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_math::Vec2;
use sapphire_pose_formats::graph::v2::TraversalMode;
use sapphire_pose_formats::graph::v2::program::Target;
use sapphire_pose_formats::graph::v2::{LayerMotion, Side, Variant};
use sapphire_pose_formats::graph::{Eyes, Fit, Impact, ImpactJoint};
use sapphire_pose_formats::rig::HumanBone;
use sapphire_time::{SUBTICKS_PER_TICK, SimTime};

#[path = "support/humanoid.rs"]
mod humanoid;

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

#[test]
fn the_heroines_graph_plays_a_session_with_no_allocation() {
    let (_, text) =
        humanoid::frozen().into_iter().find(|(name, _)| name == "heroine").expect("the heroine is frozen");
    let mut graph = humanoid::read(&text);
    graph.eyes = Some(Eyes { reach: [30.0, 15.0], hold: [20, 40], speed: 6.0, blink_chance: 1.0 });
    graph.impact = Some(Impact {
        joints: [(HumanBone::Spine, 0.3), (HumanBone::Chest, 0.4), (HumanBone::Head, 0.3)]
            .map(|(bone, share)| ImpactJoint { bone, share })
            .to_vec(),
        frequency: 3.0,
        damping: 0.3,
        degrees: [4.0, 7.0, 11.0],
    });
    graph.fit = Some(Fit {
        stride: [0.25, 4.0],
        orient: 45.0,
        lean: Some(sapphire_pose_formats::graph::FitLean { accel: 1.0, turn: 3.0, most: 10.0 }),
    });
    // Every move's row plays the next row's clip from behind.
    for layer in &mut graph.layers {
        if let LayerMotion::Combat(combat) = &mut layer.plays {
            let clips: Vec<String> = combat.moves.iter().map(|row| row.clip.clone()).collect();
            for (index, row) in combat.moves.iter_mut().enumerate() {
                let clip = clips[(index + 1) % clips.len()].clone();
                row.variants = vec![Variant { from: Side::Behind, clip }];
            }
        }
    }
    let fixture = humanoid::Humanoid::new(graph.clips.iter().map(|clip| clip.id));
    let presentation = fixture.bind(&graph.compile().expect("it compiles"));
    let simulation =
        fixture.bind(&graph.compile_for(Target::Simulation).expect("it compiles for the fixed step"));
    let steps = humanoid::session(&graph);
    let source = fixture.source();
    let clips = source.as_slice();
    let mut player = GraphPlayer::new(Arc::clone(&presentation), fixture.pose(), 11);
    let mut history = FixedGraphHistory::try_new(Arc::clone(&simulation), fixture.pose(), 11, clips)
        .expect("it runs fixed");

    let mut snapshot = GraphSnapshot::new();
    let speed = Name::new("speed");
    let (evaluated, counts) = alloc::count_in_scope(|| {
        let mut evaluated = 0;
        let mut generation = 0;
        for (frame, step) in steps.iter().enumerate() {
            if step.replace {
                player.replace(Arc::clone(&presentation));
            }
            player.set_eyes_share((frame % 5) as f32 / 4.0);
            // Her facing turning, 3 rad/s, so the fit's lean reads a turn (M6 A7b).
            player.set_facing((step.input.ticks * 0.05) as f32);
            // A hit from behind started each move, and a light one from the front lands every 9 frames.
            if let Some(combat) = step.input.combat {
                let started = step.input.ticks - combat.position;
                player.set_hits([
                    HitTaken::new(Vec2::new(0.2, -1.0), Some(combat.serial), 2, started),
                    HitTaken::new(Vec2::Y, None, 0, step.input.ticks - (frame % 9) as f64),
                    None,
                ]);
            }
            if let Some(released) = step.gather {
                player.request_grounded_gather(released);
            }
            evaluated +=
                u32::from(player.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground));
            player.finish();
            player.debug_snapshot(&mut snapshot);
            if frame == steps.len() / 3 {
                player.set_override(speed, 3.0).expect("the controller's input, which every graph is fed");
            } else if frame == steps.len() / 2 {
                player.clear_overrides();
            }
            if step.input.cut {
                generation += 1;
            }
            let stamp = GraphStepStamp {
                step: frame as u64,
                owner_now: SimTime::from_subticks((step.input.ticks * f64::from(SUBTICKS_PER_TICK)) as u64),
                generation,
            };
            history.advance(stamp, step.input, step.turn).expect("a step forward");
        }
        evaluated
    });
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{counts:?}");
    }
    assert!(evaluated as usize > steps.len() / 2, "{evaluated} of {}", steps.len());
    assert!(
        !snapshot.layers().is_empty() && snapshot.parameter(Name::new("speed")).is_some(),
        "{snapshot:?}"
    );
    assert!(player.stats().transitions >= 20, "{:?}", player.stats());
}

/// The content heroine's graph, which reads traversal's mode (M6 A16b): the session climbs, still and up, left,
/// right and down, lets go, glides and lands, then swims, dives and comes out (A19), on presentation's maths and
/// the fixed step's, with no allocation. Presentation and the fixed history's own player each play `climb` on every
/// frame that climbs, `glide` on every one that glides, `swim` on every one that swims and the dive's start or its
/// cycle on every one that dives, by their snapshots, so the fixed step's program reads the mode; against the same
/// session with the mode left at `None`, the history's bytes are the same on every frame before the first that
/// climbs and differ on every frame in a mode. `graph/canonical.rs` pins the mode's own byte.
#[test]
fn the_content_heroine_climbs_glides_and_swims_with_no_allocation_and_the_mode_in_her_history() {
    let (_, text) = humanoid::shipped()
        .into_iter()
        .find(|(name, _)| name == "lookdev/character/character.animgraph.ron")
        .expect("the heroine's graph");
    let graph = humanoid::read(&text);
    let fixture = humanoid::Humanoid::new(graph.clips.iter().map(|clip| clip.id));
    let presentation = fixture.bind(&graph.compile().expect("it compiles"));
    let simulation =
        fixture.bind(&graph.compile_for(Target::Simulation).expect("it compiles for the fixed step"));
    let steps = humanoid::session(&graph);
    let climbing =
        steps.iter().filter(|step| step.input.locomotion.traversal == TraversalMode::Climbing).count();
    let gliding =
        steps.iter().filter(|step| step.input.locomotion.traversal == TraversalMode::Gliding).count();
    let swimming = steps
        .iter()
        .filter(|step| {
            matches!(step.input.locomotion.traversal, TraversalMode::Swimming | TraversalMode::Diving)
        })
        .count();
    assert!(
        climbing >= 100 && gliding >= 60 && swimming >= 200,
        "the session climbs {climbing} frames, glides {gliding} and swims {swimming}"
    );
    let source = fixture.source();
    let clips = source.as_slice();
    let history = || {
        FixedGraphHistory::try_new(Arc::clone(&simulation), fixture.pose(), 11, clips).expect("it runs fixed")
    };
    let mut player = GraphPlayer::new(Arc::clone(&presentation), fixture.pose(), 11);
    let (mut first, mut second) = (history(), history());
    let mut bytes: [Vec<u8>; 2] = [Vec::with_capacity(1 << 16), Vec::with_capacity(1 << 16)];
    let (mut snapshot, mut fixed) = (GraphSnapshot::new(), GraphSnapshot::new());
    let mut traversed = false;
    let (_, counts) = alloc::count_in_scope(|| {
        let mut generation = 0;
        for (frame, step) in steps.iter().enumerate() {
            if step.replace {
                player.replace(Arc::clone(&presentation));
            }
            player.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
            player.finish();
            player.debug_snapshot(&mut snapshot);
            let mode = step.input.locomotion.traversal;
            if step.input.cut {
                generation += 1;
            }
            let stamp = GraphStepStamp {
                step: frame as u64,
                owner_now: SimTime::from_subticks((step.input.ticks * f64::from(SUBTICKS_PER_TICK)) as u64),
                generation,
            };
            let mut modeless = step.input;
            modeless.locomotion.traversal = TraversalMode::None;
            first.advance(stamp, step.input, step.turn).expect("a step forward");
            second.advance(stamp, modeless, step.turn).expect("a step forward");
            first.current().expect("it has stepped").1.debug_snapshot(&mut fixed);
            let states: &[&str] = match mode {
                TraversalMode::Climbing => &["climb"],
                TraversalMode::Gliding => &["glide"],
                TraversalMode::Swimming => &["swim"],
                // The dive's start plays to its end, then the dive's cycle.
                TraversalMode::Diving => &["dive_start", "dive"],
                TraversalMode::None => &[],
            };
            if !states.is_empty() {
                for (who, snapshot) in [("presentation", &snapshot), ("the fixed step", &fixed)] {
                    let playing = snapshot
                        .layers()
                        .iter()
                        .any(|layer| states.iter().any(|state| layer.state == Name::new(state)));
                    assert!(playing, "frame {frame}: {who} plays {states:?}: {snapshot:?}");
                }
            }
            for (history, out) in [&first, &second].into_iter().zip(bytes.iter_mut()) {
                out.clear();
                history.write_canonical(&mut |chunk| out.extend_from_slice(chunk));
            }
            traversed |= mode != TraversalMode::None;
            if mode != TraversalMode::None {
                assert!(bytes[0] != bytes[1], "frame {frame}'s mode is in its history");
            } else if !traversed {
                assert!(bytes[0] == bytes[1], "the histories part before any climb, at frame {frame}");
            }
        }
    });
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{counts:?}");
    }
}
