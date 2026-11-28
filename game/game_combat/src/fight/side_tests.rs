//! A hit's side in an arena fight (M6 A8), with no GPU: the warrior a blow from behind staggers plays its
//! row's `_behind` clip, and one hit from the front its row's own.

use sapphire_anim::{Clip, GraphProgram, PackedRotation};
use sapphire_assets::AssetId;
use sapphire_gameplay::{ActorActions, Buttons, HitOutcome, Place, Simulation, Stick, TickActions};
use sapphire_math::{Quat, Vec3};
use sapphire_stage::anim_graph::ClipTable;

use super::scene_tests::{GRAPH_CLIP, clip, driver_of, fighting_on};

/// What the test's warrior plays from behind.
const BEHIND_CLIP: AssetId = AssetId::from_bytes([7; 16]);

/// The test's clip, its first joint turned the other way: a pose of its own.
fn behind_clip() -> Clip {
    let mut clip = clip();
    clip.name = "turn_behind".into();
    clip.rotation_keys[1] = PackedRotation::encode(Quat::from_rotation_x(-0.4).to_array());
    clip
}

/// A graph standing on the test's clip, whose rows for each of the warrior's reactions play it too, and
/// from behind `turn_behind`.
fn sided_graph() -> GraphProgram {
    let rows = ["flinch", "stagger", "stagger_light", "stagger_heavy", "knockdown"]
        .map(|name| {
            format!(r#"(move: "{name}", clip: "turn", variants: [(from: Behind, clip: "turn_behind")])"#)
        })
        .join(", ");
    let text = format!(
        r#"(type: "sapphire::assets::AnimGraph", version: 2, data: (
            clips: [
                (name: "turn", source: "15af86bb-67b3-4208-bc54-1618aabf450b"),
                (name: "turn_behind", source: "5b0e7d2c-8a14-4f39-b6c1-2e9d3f7a4c58"),
            ],
            machines: [(name: "locomotion", start: "stand", states: [(name: "stand", plays: Clip(clip: "turn", looping: true))])],
            layers: [
                (name: "locomotion", plays: Machine((machine: "locomotion"))),
                (name: "combat", plays: Combat((decay: 3, exit: 6, moves: [{rows}]))),
            ],
        ))"#
    );
    let mut graph = sapphire_anim::AnimGraph::from_document(&text).expect("a good document");
    graph.resolve(|clip| if clip.name == "turn_behind" { BEHIND_CLIP } else { GRAPH_CLIP });
    graph.compile_for(sapphire_anim::Target::COOKED).expect("it compiles")
}

/// The warrior stood still at the origin facing +Z, the player `ahead` metres along +Z of it (behind it for
/// a negative one), facing it, swinging until a hit staggers the warrior. Returns the clip the warrior's
/// graph shows a few frames into its reaction, and the reaction's name.
fn struck_from(ahead: f32) -> (Option<AssetId>, sapphire_core::Name) {
    let (front, behind) = (clip().to_cooked().expect("cooked"), behind_clip().to_cooked().expect("cooked"));
    let table = ClipTable::new(
        0,
        [
            (GRAPH_CLIP, Some(Clip::read(&front).expect("a clip"))),
            (BEHIND_CLIP, Some(Clip::read(&behind).expect("a clip"))),
        ]
        .into_iter(),
    );
    let graph = sided_graph();
    let (mut scene, mut sim, cast): (_, Simulation, _) = fighting_on(
        driver_of(&table, &graph).with_right_hand(1),
        driver_of(&table, &graph),
        crate::arena::SCENARIO,
    );
    let toward = if ahead > 0.0 { std::f32::consts::PI } else { 0.0 };
    sim.teleport(cast[1], Place { position: Vec3::ZERO, yaw: 0.0 }).expect("it stands there");
    sim.teleport(cast[0], Place { position: Vec3::new(0.0, 0.0, ahead), yaw: toward })
        .expect("it stands there");
    let mut staggered = None;
    for step in 0..600 {
        let mut tick = TickActions::NEUTRAL;
        let buttons = if step % 20 == 0 { Buttons::LIGHT } else { Buttons::NONE };
        tick.set(cast[0], ActorActions { buttons, stick: Stick::CENTER }).expect("room");
        sim.step(&tick);
        let forced = sim.cues().filter_map(|cue| cue.hit).any(|hit| {
            hit.target == cast[1] && matches!(hit.outcome, HitOutcome::Flinched | HitOutcome::PoiseBroken)
        });
        scene.follow_simulation(&sim, &cast);
        scene.animate_fighters(&table, &table, 1.0);
        if forced {
            staggered = Some(step);
        }
        if staggered.is_some_and(|at| step >= at + 4) {
            break;
        }
    }
    assert!(staggered.is_some(), "the player's swings stagger the warrior");
    let warrior = sim.actor(cast[1]).expect("alive");
    let reaction = warrior.moves.current.expect("it reacts").name;
    let warrior = scene.show.warriors[0].body;
    let driver = scene.world().get::<sapphire_stage::anim_graph::GraphDriver>(warrior).expect("playing");
    (driver.player.move_clip(), reaction)
}

#[test]
fn a_warrior_staggered_from_behind_plays_its_rows_behind_clip() {
    let (shown, reaction) = struck_from(-1.0);
    assert_eq!(shown, Some(BEHIND_CLIP), "the `_behind` clip of {reaction}'s row");
    let (shown, reaction) = struck_from(1.0);
    assert_eq!(shown, Some(GRAPH_CLIP), "from the front, {reaction}'s row's own clip");
}
