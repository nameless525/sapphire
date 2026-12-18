//! The heroine's footsteps (M6 A6): her shipped graph's `footstep_left` and `footstep_right`, each a foot's contact
//! marker, fire once a contact as the pose she shows passes it: from rest up to a run, at full speed, at half,
//! through hitstop's holds, on a diagonal jog, at a slow walk (not at a creep) and while her blend's heaviest gait
//! changes mid-cycle. Her clips here are the synthetic humanoid's, her gaits each given a foot track that lands each
//! foot once a cycle (her idle and the rest none), so the contacts are known: the test counts what fired against
//! them, contact by contact. A footstep a landing, never two from one and none missed, shows as the feet taking
//! turns.

use std::sync::Arc;

use sapphire_body_pose as body;
use sapphire_body_pose::{FiredEvent, GraphPlayer, HitTaken};
use sapphire_core::Name;
use sapphire_math::Vec2;
use sapphire_pose_formats::clip::{ArchivedClip, Clip, ContactTrack, FootMarker, Marker};
use sapphire_pose_formats::graph::v2::program::Target;
use sapphire_pose_formats::graph::v2::{self, Foot};
use sapphire_pose_formats::rig::HumanBone;
use sapphire_serialize::AssetId;

#[path = "support/humanoid.rs"]
mod humanoid;

use humanoid::{Humanoid, Script, Step, moving_at};

/// Her gaits, the clips whose feet step: the rest (her idle among them) carry no foot tracks here.
const GAITS: [&str; 7] = ["walk_slow", "walk", "jog", "run", "walk_back", "strafe_left", "strafe_right"];

/// Her landing's shots, standing and moving.
const LANDINGS: [&str; 4] = ["land", "land_move", "land_run", "land_accel"];

/// The heroine's shipped graph, as the cook reads it.
fn heroine() -> v2::AnimGraph {
    let (_, text) = humanoid::shipped()
        .into_iter()
        .find(|(name, _)| name == "lookdev/character/character.animgraph.ron")
        .expect("the heroine's graph");
    humanoid::read(&text)
}

/// The humanoid with each of `graph`'s gaits given two foot tracks: the left lifted at its start, landing a quarter
/// in and lifting at the half; the right planted at its start, lifting a quarter in and landing three quarters in.
/// Every gait's feet land at the same phases, as a sync group lines them up.
fn walking_humanoid(graph: &v2::AnimGraph) -> Humanoid {
    stepping_humanoid(graph, false)
}

/// As [`walking_humanoid`], but her jog's feet land a quarter of a cycle later than her other gaits'.
fn staggered_humanoid(graph: &v2::AnimGraph) -> Humanoid {
    stepping_humanoid(graph, true)
}

fn stepping_humanoid(graph: &v2::AnimGraph, staggered: bool) -> Humanoid {
    let jog = graph.clips.iter().find(|clip| clip.name == "jog").expect("her jog").id;
    let mut humanoid = Humanoid::new(graph.clips.iter().map(|clip| clip.id));
    let joint =
        |bone: HumanBone| HumanBone::ALL.iter().position(|&found| found == bone).expect("a bone") as u16;
    let marker = |tick: u16, marker: Marker| FootMarker { tick, marker };
    let gaits: Vec<AssetId> =
        graph.clips.iter().filter(|clip| GAITS.contains(&clip.name.as_str())).map(|clip| clip.id).collect();
    assert_eq!(gaits.len(), GAITS.len(), "her gaits");
    for (id, bytes) in &mut humanoid.clips {
        if !gaits.contains(id) {
            continue;
        }
        let mut clip: Clip = humanoid::synthetic(*id);
        let (quarter, half, three) = (clip.ticks / 4, clip.ticks / 2, clip.ticks * 3 / 4);
        // A quarter later: the left lands at the half and lifts at three quarters, the right lifts at the half
        // and lands at the seam, which footsteps read as a `Down` at tick 0.
        let later = staggered && *id == jog;
        let (left, right, right_planted) = if later {
            (
                vec![marker(half, Marker::Down), marker(three, Marker::Up)],
                vec![marker(half, Marker::Up)],
                true,
            )
        } else {
            (
                vec![marker(quarter, Marker::Down), marker(half, Marker::Up)],
                vec![marker(quarter, Marker::Up), marker(three, Marker::Down)],
                true,
            )
        };
        clip.contacts = vec![
            ContactTrack {
                foot: HumanBone::LeftFoot,
                joint: joint(HumanBone::LeftFoot),
                planted: false,
                markers: left,
                slide: 0.0,
            },
            ContactTrack {
                foot: HumanBone::RightFoot,
                joint: joint(HumanBone::RightFoot),
                planted: right_planted,
                markers: right,
                slide: 0.0,
            },
        ];
        *bytes = clip.to_cooked().expect("it cooks");
    }
    humanoid
}

/// The humanoid with only her landing's shots stepping: each lands the left foot once, the moving shots two
/// ticks in (their first after the touchdown's own) and the standing one three, so shots whose weights shift
/// while it lands put the landing at different ticks; nothing else has a foot track.
fn landing_humanoid(graph: &v2::AnimGraph) -> Humanoid {
    let mut humanoid = Humanoid::new(graph.clips.iter().map(|clip| clip.id));
    let joint =
        |bone: HumanBone| HumanBone::ALL.iter().position(|&found| found == bone).expect("a bone") as u16;
    let landings: Vec<AssetId> = graph
        .clips
        .iter()
        .filter(|clip| LANDINGS.contains(&clip.name.as_str()))
        .map(|clip| clip.id)
        .collect();
    assert_eq!(landings.len(), LANDINGS.len(), "her landings");
    for (id, bytes) in &mut humanoid.clips {
        let Some(shot) = landings.iter().position(|found| found == id) else { continue };
        let mut clip: Clip = humanoid::synthetic(*id);
        clip.contacts = vec![ContactTrack {
            foot: HumanBone::LeftFoot,
            joint: joint(HumanBone::LeftFoot),
            planted: false,
            markers: vec![FootMarker { tick: if shot == 0 { 3 } else { 2 }, marker: Marker::Down }],
            slide: 0.0,
        }];
        *bytes = clip.to_cooked().expect("it cooks");
    }
    humanoid
}

/// The humanoid with her landing's shots planting as her cooked ones do (M6 A6's fourth and fifth reviews): `land`,
/// 20 ticks, on the left and its right down at 2; `land_move`, 18, on the left, its right down at 8 and its left
/// again at 15 (up at 7); `land_run`, 7, on the left alone; `land_accel`, 10, on the left, up at 4, and its right
/// down at 8. Nothing else has a foot track.
fn plants_humanoid(graph: &v2::AnimGraph) -> Humanoid {
    let mut humanoid = Humanoid::new(graph.clips.iter().map(|clip| clip.id));
    let joint =
        |bone: HumanBone| HumanBone::ALL.iter().position(|&found| found == bone).expect("a bone") as u16;
    let down = |tick: u16| FootMarker { tick, marker: Marker::Down };
    let track = |foot: HumanBone, planted: bool, markers: Vec<FootMarker>| ContactTrack {
        foot,
        joint: joint(foot),
        planted,
        markers,
        slide: 0.0,
    };
    for (id, bytes) in &mut humanoid.clips {
        let Some(name) = graph.clips.iter().find(|clip| clip.id == *id).map(|clip| clip.name.as_str()) else {
            continue;
        };
        let (ticks, left, right) = match name {
            "land" => (20, vec![], vec![down(2)]),
            "land_move" => (18, vec![FootMarker { tick: 7, marker: Marker::Up }, down(15)], vec![down(8)]),
            "land_run" => (7, vec![], vec![]),
            "land_accel" => (10, vec![FootMarker { tick: 4, marker: Marker::Up }], vec![down(8)]),
            _ => continue,
        };
        let mut clip: Clip = humanoid::synthetic(*id);
        clip.ticks = ticks;
        clip.rotation_ticks = clip.rotation_ticks.chunks(3).flat_map(|_| [0, ticks / 2, ticks]).collect();
        clip.weight_ticks = clip.weight_ticks.chunks(2).flat_map(|_| [0, ticks]).collect();
        clip.contacts =
            vec![track(HumanBone::LeftFoot, true, left), track(HumanBone::RightFoot, false, right)];
        *bytes = clip.to_cooked().expect("it cooks");
    }
    humanoid
}

/// What fired on one frame: the event, the foot it named and the clock it fired at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fired {
    name: Name,
    foot: Option<Foot>,
    ticks: f64,
}

/// From rest up to a run, then `frames` frames of it, on a clock advancing `rate` ticks a frame; with `holds`, a
/// hitstop's eight frames standing still every 25.
fn run(rate: f64, frames: usize, holds: bool) -> Vec<Step> {
    let mut script = Script::new();
    script.hold(10, humanoid::STILL);
    script.ramp(20, 0.0, 6.0, 0.0);
    for frame in 0..frames {
        if holds && frame % 25 == 12 {
            for _ in 0..8 {
                script.frame(0.0, moving_at(6.0, 0.0));
            }
        }
        script.frame(rate, moving_at(6.0, 0.0));
    }
    script.finish()
}

/// From rest to `speed` m/s heading `direction`, held for `frames`.
fn moving(speed: f32, direction: f32, frames: usize) -> Vec<Step> {
    let mut script = Script::new();
    script.hold(10, humanoid::STILL);
    script.ramp(10, 0.0, speed, direction);
    script.hold(frames, moving_at(speed, direction));
    script.finish()
}

/// What `steps` fired, played on presentation's maths from the first frame. Each frame of a hold (the clock
/// standing) is told of a new hit, as a fight's held fighter is, so the frame evaluates on a frozen clock rather
/// than finding nothing changed: `frozen` counts those.
struct Played {
    fired: Vec<Fired>,
    frozen: usize,
    /// Frames after which `GraphPlayer::judged_feet` held.
    judged: usize,
}

fn play(player: &mut GraphPlayer, steps: &[Step], clips: &[(AssetId, &ArchivedClip)]) -> Played {
    let (mut fired, mut frozen, mut judged) = (Vec::new(), 0, 0);
    let mut last = None;
    for (frame, step) in steps.iter().enumerate() {
        let held = last == Some(step.input.ticks);
        if held {
            player.set_hits([
                HitTaken::new(Vec2::Y, None, 0, step.input.ticks - frame as f64 * 0.01),
                None,
                None,
            ]);
        }
        let evaluated = player.evaluate_with_support(&step.input, clips, 0, step.turn, step.ground);
        player.finish();
        if held {
            frozen += usize::from(evaluated);
            assert!(player.events().is_empty(), "a held frame sent {:?}", player.events());
        }
        last = Some(step.input.ticks);
        judged += usize::from(player.judged_feet());
        let feet =
            player.events().iter().filter_map(|event: &FiredEvent| event.foot.map(|foot| (event, foot)));
        let mut seen = [false; 2];
        for (event, foot) in feet {
            let side = usize::from(foot.foot == Foot::Right);
            assert!(!seen[side], "a foot fired twice in one frame at {}", step.input.ticks);
            seen[side] = true;
            assert_eq!(foot.contact, v2::Contact::Down);
            assert!(foot.joint.is_some(), "the foot's joint, for where it lands");
            fired.push(Fired { name: event.name, foot: Some(foot.foot), ticks: step.input.ticks });
        }
    }
    Played { fired, frozen, judged }
}

/// One footstep a landing: the feet take turns, each event names its foot, and each foot lands `least` times or
/// more. A plant sent twice, or one missed, shows as a foot landing twice running.
fn steps_in_turn(fired: &[Fired], least: usize, what: &str) {
    let count = |foot| fired.iter().filter(|fired| fired.foot == Some(foot)).count();
    let (left, right) = (count(Foot::Left), count(Foot::Right));
    assert!(left >= least && left.abs_diff(right) <= 1, "{what}: {left} left, {right} right");
    for pair in fired.windows(2) {
        assert_ne!(pair[0].foot, pair[1].foot, "{what}: a foot landed twice running: {pair:?}");
    }
    for fired in fired {
        let expected = if fired.foot == Some(Foot::Left) { "footstep_left" } else { "footstep_right" };
        assert_eq!(fired.name, Name::new(expected), "{what}");
    }
}

struct Heroine {
    graph: v2::AnimGraph,
    fixture: Humanoid,
    binding: Arc<body::GraphBinding>,
}

impl Heroine {
    fn new() -> Self {
        Self::of(walking_humanoid)
    }

    fn of(fixture: fn(&v2::AnimGraph) -> Humanoid) -> Self {
        let graph = heroine();
        let fixture = fixture(&graph);
        let binding = fixture.bind(&graph.compile().expect("it compiles"));
        Self { graph, fixture, binding }
    }

    fn play(&self, steps: &[Step]) -> Played {
        let source = self.fixture.source();
        let mut player = GraphPlayer::new(Arc::clone(&self.binding), self.fixture.pose(), 11);
        let played = play(&mut player, steps, source.as_slice());
        assert_eq!(player.dropped_events(), 0);
        played
    }
}

#[test]
fn her_run_fires_each_contact_once_at_full_speed_at_half_and_through_hitstop() {
    let heroine = Heroine::new();
    let names = heroine.graph.events.iter().map(|event| event.name.as_str()).collect::<Vec<_>>();
    // And her swim's stroke (M6 A19), which a run never sends.
    assert_eq!(names, ["footstep_left", "footstep_right", "swim_stroke"], "her shipped events");

    // Counted from rest, the ramp's blend of gaits included.
    let full = heroine.play(&run(1.0, 240, false)).fired;
    let half = heroine.play(&run(0.5, 480, false)).fired;
    let held = heroine.play(&run(1.0, 240, true));
    steps_in_turn(&full, 6, "full speed");
    assert!(full.first().is_some_and(|first| first.ticks < 30.0), "the ramp steps: {full:?}");
    // At half speed each contact falls in one of twice as many frames, so fires once, within the frame that
    // full speed's fired in: the same contacts, in the same order, under a tick apart.
    assert_eq!(half.len(), full.len(), "half speed: {half:?}\nfull: {full:?}");
    for (half, full) in half.iter().zip(&full) {
        assert_eq!((half.name, half.foot), (full.name, full.foot));
        assert!((half.ticks - full.ticks).abs() < 1.0, "{half:?} against {full:?}");
    }
    // A hitstop's hold evaluates on a frozen clock (each held frame told of a hit) and sends nothing, and the thaw
    // takes up where it stopped: the same contacts as with no hold, on the same clock, none twice and none lost.
    assert!(held.frozen >= 8 * 9, "the holds evaluated on the frozen clock: {}", held.frozen);
    assert_eq!(held.fired, full, "through hitstop");

    // The fixed step's program carries no events, so it sends none (its player's `Pinned` maths sends none either).
    let fixed = heroine
        .graph
        .compile_for(Target::Simulation)
        .expect("it compiles for the fixed step")
        .for_fixed_step();
    assert!(fixed.events.is_empty());
}

/// Where her blend leaves no gait at an event's `min_weight` she still steps, a footstep a landing: a diagonal jog
/// locked on (velocity (3, 4), heading 0.6435 rad: a jog, a run and a strafe each about a third) and a walk. And
/// where her heaviest gait changes back and forth mid-cycle, about the walk's and jog's even mix, whose markers sit
/// at different phases, none is sent twice and none is missed.
#[test]
fn her_blends_step_once_a_landing_on_a_diagonal_and_across_a_change_of_gait() {
    let heroine = Heroine::new();
    let diagonal = heroine.play(&moving(5.0, 0.643_501_1, 300)).fired;
    steps_in_turn(&diagonal, 4, "a diagonal jog");
    let walk = heroine.play(&moving(1.4, 0.0, 400)).fired;
    steps_in_turn(&walk, 2, "a walk");

    let mut script = Script::new();
    script.hold(10, humanoid::STILL);
    script.ramp(10, 0.0, 2.9, 0.0);
    for frame in 0..400 {
        // The walk's and the jog's even mix is at 2.9 m/s: either side by turns, a few frames each.
        let speed = if (frame / 5) % 2 == 0 { 2.75 } else { 3.05 };
        script.frame(1.0, moving_at(speed, 0.0));
    }
    let swapping = heroine.play(&script.finish()).fired;
    steps_in_turn(&swapping, 4, "across a change of gait");
}

/// Two synced gaits that step at different phases, in her real player (M6 A6's third and fourth reviews): her
/// walk's feet land where they do, her jog's a quarter of a cycle later, and her speed ramps from the walk to the
/// jog and back over several cycles, twice, so the weights, and with them where her feet land together, move a
/// quarter of a cycle each way. Each foot still lands once a loop: the feet take turns, none sent twice and none
/// missed.
#[test]
fn her_drifting_mix_of_staggered_gaits_steps_once_a_loop() {
    let heroine = Heroine::of(staggered_humanoid);
    let mut script = Script::new();
    script.hold(10, humanoid::STILL);
    script.ramp(10, 0.0, 2.0, 0.0);
    for _ in 0..2 {
        script.ramp(240, 2.0, 3.8, 0.0);
        script.ramp(240, 3.8, 2.0, 0.0);
    }
    let drifting = heroine.play(&script.finish()).fired;
    steps_in_turn(&drifting, 16, "a drifting mix of staggered gaits");
}

/// Her slow walk steps and her creep doesn't, and her pose judges her feet only while it steps (M6 A6's third and
/// fourth reviews): a foot's event wants half the pose from the gaits that step together, by default, as a clip's
/// own event does. Her fit gives the idle's share to the gaits as she speeds up, all of it from 0.5 m/s, so the band
/// is at the slow end: at 0.25 m/s they hold more than half and she steps in turn; at 0.15 m/s, the idle shown,
/// they hold less and she sends none, and her pose judges no foot's marker, nor standing.
#[test]
fn her_slow_walk_steps_and_her_creep_sends_none() {
    let heroine = Heroine::new();
    let slow = heroine.play(&moving(0.25, 0.0, 900));
    steps_in_turn(&slow.fired, 2, "a slow walk");
    assert!(slow.judged > 600, "her pose judged her feet as she walked: {} frames", slow.judged);
    let creep = heroine.play(&moving(0.15, 0.0, 600));
    assert!(creep.fired.is_empty(), "a creep shows the idle, and sends no footstep: {:?}", creep.fired);
    assert_eq!(creep.judged, 0, "nor judges her feet");
    let standing = heroine.play(&moving(0.0, 0.0, 200));
    assert_eq!((standing.fired.len(), standing.judged), (0, 0), "standing");
}

/// Her landing's feet step from its heaviest shot that steps, at the share the stepping shots hold (M6 A6's second
/// review): landing at every speed from a stand to past a run, every 0.1 m/s, each of her shots landing the left
/// foot at its own tick, sends that footstep once, though between her fades no shot alone may reach the event's
/// `min_weight` and her shots' weights shift while it lands.
#[test]
fn her_landing_steps_once_at_every_speed() {
    let heroine = Heroine::of(landing_humanoid);
    for tenths in 0..=60 {
        let speed = tenths as f32 / 10.0;
        let mut script = Script::new();
        script.hold(10, humanoid::STILL);
        script.ramp(10, 0.0, speed, 0.0);
        script.jump(speed, speed, 12, speed);
        script.hold(60, moving_at(speed, 0.0));
        let fired = heroine.play(&script.finish()).fired;
        let feet = fired.iter().map(|fired| fired.foot).collect::<Vec<_>>();
        assert_eq!(feet, [Some(Foot::Left)], "landing at {speed} m/s: {fired:?}");
    }
}

/// Her landing's shots that plant differently pair their plants by order (M6 A6's fourth review): where
/// `land_move` and `land_run` weigh in together, `land_move`'s second left plant isn't paired with `land_run`'s
/// touchdown, already behind, which pulled it back so the hand-over sounded the touchdown's left again. At every
/// speed to 6 m/s, one tick a frame, her first footstep is her left and her feet go in turn.
#[test]
fn her_landing_pairs_her_shots_plants_by_order() {
    let heroine = Heroine::of(plants_humanoid);
    let mut wrong = Vec::new();
    for tenths in 0..=60 {
        let speed = tenths as f32 / 10.0;
        let mut script = Script::new();
        script.hold(10, humanoid::STILL);
        script.ramp(10, 0.0, speed, 0.0);
        script.jump(speed, speed, 12, speed);
        script.hold(60, moving_at(speed, 0.0));
        let fired = heroine.play(&script.finish()).fired;
        let feet = fired.iter().map(|fired| fired.foot).collect::<Vec<_>>();
        if feet.first() != Some(&Some(Foot::Left)) || feet.windows(2).any(|pair| pair[0] == pair[1]) {
            wrong.push(format!("{speed} m/s: {fired:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
