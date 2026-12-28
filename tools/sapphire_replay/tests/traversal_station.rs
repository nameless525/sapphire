//! The authored station walk in docs/how-to-add.md. Record the scenario and give its
//! replay to this test. The ordinary suite exercises the same check on the course.

use std::path::{Path, PathBuf};

use sapphire_gameplay::TraversalMode;
use sapphire_gameplay::replay::{Player, Replay};

/// The greatest rise in one uninterrupted hold. A jump or a mantle earns no height.
fn climb(path: &Path, scenario: &str) -> f32 {
    let replay = Replay::decode(&std::fs::read(path).expect("read the recording")).expect("decode");
    assert_eq!(replay.scenario(), scenario, "a recording of the named station");
    let mut player = Player::new(replay, &sapphire_replay::SCENARIOS).expect("start the recorded scenario");
    let id = player.cast()[0];
    let mut grabbed = None;
    let mut rise = 0.0_f32;
    while player.step() {
        let actor = player.simulation().actor(id).expect("the player");
        let state = actor.controller.state;
        if state.traversal == TraversalMode::Climbing && state.climb.is_some() {
            let start = *grabbed.get_or_insert(actor.position.y);
            rise = rise.max(actor.position.y - start);
        } else {
            grabbed = None;
        }
    }
    rise
}

#[test]
fn a_walk_that_jumps_a_ledge_does_not_count_as_a_climb() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays");
    assert_eq!(climb(&dir.join("course-walk.sreplay"), "course"), 0.0);
    assert!(climb(&dir.join("course-climb.sreplay"), "course") > 1.0);
}

#[test]
#[ignore = "record the authored station and set SAPPHIRE_CLIMB_REPLAY to <scenario>.sreplay"]
fn the_player_climbs_at_least_a_metre_on_the_authored_station() {
    let path = PathBuf::from(std::env::var_os("SAPPHIRE_CLIMB_REPLAY").expect("the station's replay"));
    let scenario = path.file_stem().and_then(|s| s.to_str()).expect("the scenario name");
    let rise = climb(&path, scenario);
    assert!(rise >= 1.0, "{scenario} climbed {rise} m in one hold, expected at least 1 m");
}
