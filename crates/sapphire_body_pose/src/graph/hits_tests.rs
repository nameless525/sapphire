//! Hits from a side and the impact (M6 A8): a move a hit started plays its row's variant from the hit's
//! side, the impact swings the body as a pure function of the owner's clock and the hits, and neither
//! reaches the fixed step.

use std::sync::Arc;

use sapphire_math::Vec2;
use sapphire_pose_formats::graph::v2::{self, GraphProgram, Side, Target};
use sapphire_pose_formats::rig::HumanBone;
use sapphire_time::{SUBTICKS_PER_TICK, SimTime};

use super::*;

use super::v2_tests::humanoid::Humanoid;

const IDLE: &str = "3a71c2e4-5b19-4d8e-9f20-6c4b8a1d7e11";
const STAGGER: &str = "c84e1f36-2a9d-47b5-8e03-91d5f7a2b612";
const BEHIND: &str = "6e29b7d1-f34c-4a86-b51e-08c3e9d4a713";
const STAGGER_MOVE: Name = Name::new("stagger");
const IMPACT: &str = "impact: Some((joints: [(bone: Spine, share: 0.3), (bone: Chest, share: 0.4), \
                      (bone: Head, share: 0.3)], frequency: 3.0, damping: 0.3, degrees: (4.0, 7.0, 11.0))),";

/// An idle, a combat layer with `stagger` playing `clip` and `variants`, and the clips it names; then
/// `extra` (an impact).
fn text(clip: &str, variants: &str, extra: &str) -> String {
    format!(
        r#"(
    type: "sapphire::assets::AnimGraph",
    version: 2,
    data: (
        clips: [
            (name: "idle", source: "{IDLE}"),
            (name: "stagger", source: "{STAGGER}"),
            (name: "stagger_behind", source: "{BEHIND}"),
        ],
        machines: [(name: "locomotion", start: "stand", states: [(name: "stand", plays: Clip(clip: "idle", looping: true))])],
        layers: [
            (name: "locomotion", plays: Machine((machine: "locomotion"))),
            (name: "combat", plays: Combat((decay: 3, exit: 6, moves: [(move: "stagger", clip: "{clip}"{variants})]))),
        ],
        {extra}
    ),
)"#
    )
}

const VARIANTS: &str = r#", variants: [(from: Behind, clip: "stagger_behind")]"#;

fn program(text: &str, target: Target) -> GraphProgram {
    let mut graph = v2::AnimGraph::from_document(text).expect("a good document");
    graph.resolve(sapphire_pose_formats::graph::clip_id);
    graph.compile_for(target).unwrap_or_else(|error| panic!("{error}"))
}

fn humanoid() -> Humanoid {
    Humanoid::new([IDLE, STAGGER, BEHIND].map(|id| id.parse().expect("an asset ID")))
}

fn idle(ticks: f64) -> GraphInput {
    GraphInput { ticks, ..GraphInput::default() }
}

/// The stagger, its `serial`th playing, `position` ticks in at `ticks`.
fn staggering(ticks: f64, serial: u32, position: f64) -> GraphInput {
    GraphInput {
        ticks,
        combat: Some(CombatInput { name: STAGGER_MOVE, serial, position }),
        ..GraphInput::default()
    }
}

fn hit(side_from: Vec2, serial: Option<u32>, tick: f64) -> HitTaken {
    HitTaken::new(side_from, serial, 1, tick).expect("a direction")
}

/// Behind the character: it faces +Y in its own space's ground plane.
const FROM_BEHIND: Vec2 = Vec2::new(0.1, -1.0);
const FROM_FRONT: Vec2 = Vec2::new(-0.2, 1.0);

fn bits(player: &GraphPlayer) -> Vec<u32> {
    player.pose().locals().iter().flat_map(|local| local.rotation.to_array()).map(f32::to_bits).collect()
}

/// Plays idle to tick 10 and the stagger's first 12 ticks from 10 with `hits` set, and gives the pose.
fn staggered(
    binding: &Arc<GraphBinding>,
    humanoid: &Humanoid,
    hits: [Option<HitTaken>; MAX_HITS],
) -> Vec<u32> {
    let source = humanoid.source();
    let mut player = GraphPlayer::new(Arc::clone(binding), humanoid.pose(), 3);
    for tick in 0..10 {
        player.evaluate(&idle(f64::from(tick)), source.as_slice(), 0);
    }
    player.set_hits(hits);
    for frame in 0..12 {
        player.evaluate(&staggering(f64::from(10 + frame), 1, f64::from(frame)), source.as_slice(), 0);
    }
    bits(&player)
}

#[test]
fn a_hit_is_on_a_side_by_quarters_of_the_facing() {
    let side = |x: f32, y: f32| HitTaken::new(Vec2::new(x, y), None, 0, 0.0).expect("a direction").side;
    assert_eq!(side(0.0, 1.0), Side::Front);
    assert_eq!(side(1.0, 1.0), Side::Front, "45° is still in front");
    assert_eq!(side(1.0, 0.99), Side::Left, "+X is the character's left");
    assert_eq!(side(-1.0, 0.2), Side::Right);
    assert_eq!(side(-1.0, -1.0), Side::Behind, "45° off the back is still behind");
    assert_eq!(side(0.0, -3.0), Side::Behind);
    assert_eq!(HitTaken::new(Vec2::ZERO, None, 0, 0.0), None, "no direction, no side");
    assert_eq!(HitTaken::new(Vec2::Y, None, 0, f64::NAN), None);
    let behind = HitTaken::new(Vec2::new(0.0, -2.0), Some(4), 9, 3.0).expect("a direction");
    assert_eq!(
        (behind.push, behind.weight),
        (Vec2::Y, 2),
        "it pushes away from where it came from, at most heavy"
    );
}

/// A move a hit from behind started plays its row's variant; from the front, or for another playing, the
/// row's clip; with nothing from behind to play, the row's clip too.
#[test]
fn a_hit_from_behind_plays_its_rows_variant_and_one_from_the_front_the_rows_clip() {
    let humanoid = humanoid();
    let with = humanoid.bind(&program(&text("stagger", VARIANTS, ""), Target::COOKED));
    let row = humanoid.bind(&program(&text("stagger", "", ""), Target::COOKED));
    let behind_clip = humanoid.bind(&program(&text("stagger_behind", "", ""), Target::COOKED));
    let behind = staggered(&with, &humanoid, [Some(hit(FROM_BEHIND, Some(1), 9.0)), None, None]);
    assert_eq!(behind, staggered(&behind_clip, &humanoid, [None; MAX_HITS]), "the variant from behind");
    let plain = staggered(&row, &humanoid, [None; MAX_HITS]);
    assert_ne!(behind, plain, "the two clips are two poses");
    let front = staggered(&with, &humanoid, [Some(hit(FROM_FRONT, Some(1), 9.0)), None, None]);
    assert_eq!(front, plain, "from the front, the row's clip");
    let other = staggered(&with, &humanoid, [Some(hit(FROM_BEHIND, Some(2), 9.0)), None, None]);
    assert_eq!(other, plain, "a hit that started another playing chooses nothing for this one");
    // A later hit, armour's, doesn't turn the playing back: the hit that started it still says its side.
    let later = [Some(hit(FROM_FRONT, None, 15.0)), Some(hit(FROM_BEHIND, Some(1), 9.0)), None];
    assert_eq!(staggered(&with, &humanoid, later), behind);
    let unvaried = staggered(&row, &humanoid, [Some(hit(FROM_BEHIND, Some(1), 9.0)), None, None]);
    assert_eq!(unvaried, plain, "a row with no variant from the side plays its own clip");
}

/// The fixed step plays the row's clip whatever it's handed, and a program with variants and an impact runs
/// it to the same checksum bytes as the graph without them, as it binds or as the fixed step's program.
#[test]
fn the_fixed_step_runs_the_same_with_variants_and_an_impact_as_without() {
    let humanoid = humanoid();
    let source = humanoid.source();
    let full = program(&text("stagger", VARIANTS, IMPACT), Target::Simulation);
    let plain = program(&text("stagger", "", ""), Target::Simulation);
    let run = |program: &GraphProgram, hits: bool| {
        let mut history =
            FixedGraphHistory::try_new(humanoid.bind(program), humanoid.pose(), 5, source.as_slice())
                .unwrap_or_else(|error| panic!("{error}"));
        if hits {
            // What no caller can do, since the history hands out no player: it still plays the row.
            history.player.set_hits([
                Some(hit(FROM_BEHIND, Some(1), 9.0)),
                Some(hit(FROM_FRONT, None, 4.0)),
                None,
            ]);
        }
        let mut bytes = Vec::new();
        for step in 0..40_u32 {
            let input = if (10..34).contains(&step) {
                staggering(f64::from(step), 1, f64::from(step - 10))
            } else {
                idle(f64::from(step))
            };
            let stamp = GraphStepStamp {
                step: u64::from(step),
                owner_now: SimTime::from_subticks(u64::from(step) * u64::from(SUBTICKS_PER_TICK)),
                generation: 0,
            };
            history.advance(stamp, input, None).expect("a step forward");
            history.write_canonical(&mut |chunk: &[u8]| bytes.extend_from_slice(chunk));
            bytes.extend(bits(&history.player).iter().flat_map(|bits| bits.to_le_bytes()));
            bytes.extend(history.player.pose().weights().iter().flat_map(|weight| weight.to_le_bytes()));
        }
        bytes
    };
    let expected = run(&plain, false);
    assert_eq!(run(&full, false), expected);
    assert_eq!(run(&full, true), expected, "handed hits, the fixed step still plays the row, unswung");
    assert_eq!(run(&full.for_fixed_step(), true), expected);
}

/// The impact: the same bits at a tick however the frames fell, by 1, by 7 or straight there; held through
/// a frozen clock; at rest without a hit and from its end on; never in the fixed step.
#[test]
fn the_impact_is_a_pure_function_of_the_clock_and_the_hits() {
    let humanoid = humanoid();
    let source = humanoid.source();
    let swung = humanoid.bind(&program(&text("stagger", "", IMPACT), Target::COOKED));
    let still = humanoid.bind(&program(&text("stagger", "", ""), Target::COOKED));
    let hits = [Some(hit(FROM_BEHIND, None, 20.0)), Some(hit(FROM_FRONT, None, 31.5)), None];
    let lasts = f64::from(swung.impact.as_ref().expect("an impact").lasts);
    assert!((30.0..80.0).contains(&lasts), "it rings out in about a second: {lasts}");
    let player = |graph: &Arc<GraphBinding>| {
        let mut player = GraphPlayer::new(Arc::clone(graph), humanoid.pose(), 3);
        player.set_hits(hits);
        player
    };
    let (mut by_one, mut by_seven) = (player(&swung), player(&swung));
    let mut resting = player(&still);
    let mut moved = 0;
    for tick in 0..=140_u32 {
        let at = f64::from(tick);
        by_one.evaluate(&idle(at), source.as_slice(), 0);
        resting.evaluate(&idle(at), source.as_slice(), 0);
        let shown = bits(&by_one);
        let swinging = at >= 20.0 && at < 31.5 + lasts;
        assert_eq!(shown == bits(&resting), !swinging, "swinging at {tick}: {swinging}");
        moved += usize::from(swinging);
        if tick % 7 == 0 {
            by_seven.evaluate(&idle(at), source.as_slice(), 0);
            // Its idle starts where it first plays, so it starts at 0 and jumps there.
            let mut straight = player(&swung);
            straight.evaluate(&idle(0.0), source.as_slice(), 0);
            straight.evaluate(&idle(at), source.as_slice(), 0);
            assert_eq!(shown, bits(&by_seven), "by 7 at {tick}");
            assert_eq!(shown, bits(&straight), "straight to {tick}");
        }
    }
    assert!(moved > 40);
    // At the hit's instant it's at its widest, and a frozen clock (hitstop) holds it there.
    let mut held = player(&swung);
    held.evaluate(&idle(19.0), source.as_slice(), 0);
    held.evaluate(&idle(20.0), source.as_slice(), 0);
    let at_hit = bits(&held);
    let mut rest_at_hit = player(&still);
    rest_at_hit.evaluate(&idle(20.0), source.as_slice(), 0);
    assert_ne!(at_hit, bits(&rest_at_hit), "out of rest at the hit's instant");
    for _ in 0..8 {
        assert!(!held.evaluate(&idle(20.0), source.as_slice(), 0), "a frozen clock evaluates nothing");
        assert_eq!(bits(&held), at_hit);
    }
    // No hits, no swing, with an impact or without.
    let mut unhit = GraphPlayer::new(Arc::clone(&swung), humanoid.pose(), 3);
    let mut plain = GraphPlayer::new(Arc::clone(&still), humanoid.pose(), 3);
    for tick in 0..40 {
        unhit.evaluate(&idle(f64::from(tick)), source.as_slice(), 0);
        plain.evaluate(&idle(f64::from(tick)), source.as_slice(), 0);
        assert_eq!(bits(&unhit), bits(&plain));
    }
    // Pinned, as the fixed step's player is, it swings nothing.
    let mut pinned = player(&swung);
    pinned.layers.math = PoseMath::Pinned;
    pinned.inertia.set_math(PoseMath::Pinned);
    let mut pinned_rest = player(&still);
    pinned_rest.layers.math = PoseMath::Pinned;
    pinned_rest.inertia.set_math(PoseMath::Pinned);
    for tick in 18..30 {
        pinned.evaluate(&idle(f64::from(tick)), source.as_slice(), 0);
        pinned_rest.evaluate(&idle(f64::from(tick)), source.as_slice(), 0);
        assert_eq!(bits(&pinned), bits(&pinned_rest), "the fixed step never swings at {tick}");
    }
}

/// The swing leans the body away from the blow: a hit from behind tips the head forward, toward +Y in the
/// character's space, along the push.
#[test]
fn the_impact_tips_the_body_along_the_blows_push() {
    let humanoid = humanoid();
    let source = humanoid.source();
    let swung = humanoid.bind(&program(&text("stagger", "", IMPACT), Target::COOKED));
    let still = humanoid.bind(&program(&text("stagger", "", ""), Target::COOKED));
    let head = HumanBone::ALL.iter().position(|&bone| bone == HumanBone::Head).expect("a head");
    let head_at = |graph: &Arc<GraphBinding>, from: Vec2| {
        let mut player = GraphPlayer::new(Arc::clone(graph), humanoid.pose(), 3);
        player.set_hits([Some(hit(from, None, 5.0)), None, None]);
        player.evaluate(&idle(5.0), source.as_slice(), 0);
        player.finish();
        player.pose().model()[head].translation
    };
    let rest = head_at(&still, FROM_BEHIND);
    let forward = head_at(&swung, Vec2::new(0.0, -1.0)) - rest;
    let back = head_at(&swung, Vec2::new(0.0, 1.0)) - rest;
    assert!(forward.z > 0.005 && back.z < -0.005, "forward {forward}, back {back}");
    assert!(forward.x.abs() < 1e-4 && back.x.abs() < 1e-4, "straight along the push");
}

/// An impact needs its bones in the rig.
#[test]
fn an_impact_needs_its_bones() {
    let humanoid = humanoid();
    let source = humanoid.source();
    let program = program(&text("stagger", "", IMPACT), Target::COOKED);
    let error = GraphBinding::from_program(&program, humanoid.skeleton(), None, 3, source.as_slice())
        .expect_err("no rig, no spine");
    assert!(matches!(error, GraphBindError::NoImpactBone(HumanBone::Spine)), "{error}");
}

/// A reaction the graph has no clip for plays nothing, and is counted.
#[test]
fn a_reaction_the_graph_lacks_is_counted() {
    let humanoid = humanoid();
    let source = humanoid.source();
    let graph = humanoid.bind(&program(&text("stagger", "", ""), Target::COOKED));
    let mut player = GraphPlayer::new(graph, humanoid.pose(), 3);
    player.evaluate(&idle(0.0), source.as_slice(), 0);
    let asked = GraphInput { reaction: ReactionInput { name: Name::new("flinch"), count: 1 }, ..idle(1.0) };
    player.evaluate(&asked, source.as_slice(), 0);
    assert_eq!(player.stats().unmapped_reactions, 1);
}
