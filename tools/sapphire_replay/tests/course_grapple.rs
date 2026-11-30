//! The traversal course's grapple beam grappled (M6 A18), as `tests/replays/course-grapple.sreplay` plays it headless
//! on the runner's scenarios: the player runs to the beam, jumps toward it, and a press in the jump grapples its
//! anchor; the pull hangs her under it, the swing carries her on north past it and lets go at its top, and she
//! lands on the ground north of the beam, where she stands.

use std::path::Path;

use sapphire_core::Name;
use sapphire_gameplay::replay::{Player, Replay};
use sapphire_gameplay::traversal::GRAPPLE_HANG;
use sapphire_gameplay::{GroundMode, TraversalMode};
use sapphire_synthetic_zone::course;

/// What a walk of the replay saw.
#[derive(Debug, Default)]
struct Walk {
    /// The ticks the grapple ran, and how many separate grapples.
    grappling: u32,
    grapples: u32,
    /// Where her feet were on the pull's last tick, the hang.
    hang: Option<[f32; 3]>,
    /// Where the swing let her go.
    released: Option<[f32; 3]>,
    /// The highest her feet reached in the swing.
    highest: f32,
}

/// The grapple's pull, in ticks: its warp window's end.
const PULL: u64 = 18;

fn walk(player: &mut Player) -> Walk {
    let mut seen = Walk::default();
    let mut was = false;
    let grapple = Name::new("grapple");
    while player.step() {
        let view = player.simulation().actors().next().expect("the player");
        let current = view.moves.current.filter(|current| current.name == grapple);
        if let Some(current) = current {
            seen.grappling += 1;
            seen.grapples += u32::from(!was);
            if current.tick() == PULL {
                seen.hang = Some(view.position.to_array());
            }
            seen.highest = seen.highest.max(view.position.y);
        } else if was {
            seen.released = Some(view.position.to_array());
        }
        was = current.is_some();
    }
    seen
}

#[test]
fn the_grapple_hangs_her_under_the_beam_swings_her_past_and_lands() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/course-grapple.sreplay");
    let replay = Replay::decode(&std::fs::read(path).expect("committed")).expect("it decodes");
    let mut player = Player::new(replay, &sapphire_replay::SCENARIOS).expect("it starts");
    let seen = walk(&mut player);
    let stats = player.simulation().stats();
    let end = player.simulation().actors().next().expect("the player");

    assert_eq!((stats.grapples_started, seen.grapples), (1, 1), "one grapple: {seen:?}, {stats:?}");
    // One ray to the anchor, and none refused: the jump's press on the ground weighed no anchor.
    assert_eq!((stats.grapple_casts, stats.grapples_refused), (1, 0), "{stats:?}");
    assert_eq!((stats.glides_started, stats.climbs_started, stats.mantles_started), (0, 0, 0), "{stats:?}");
    let ([x, y, z], _) = course::GRAPPLE_ANCHOR;
    let hang = seen.hang.expect("the pull ended");
    let off = [hang[0] - x, hang[1] - (y - GRAPPLE_HANG), hang[2] - z];
    assert!(off.iter().all(|off| off.abs() < 0.01), "hung under the anchor: {seen:?}");
    let released = seen.released.expect("the swing let go");
    assert!(released[2] < z - 1.0, "the swing carried her north past the beam: {seen:?}");
    assert!(seen.highest > hang[1] + 0.5, "the swing rose past the hang: {seen:?}");

    let at = end.position;
    assert!(at.y.abs() < 0.01 && at.z < z - 1.0, "on the ground north of the beam: {at}");
    assert_eq!(
        (end.controller.state.mode, end.controller.state.traversal),
        (GroundMode::Grounded, TraversalMode::None)
    );
}
