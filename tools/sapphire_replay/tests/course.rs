//! The traversal course (M6 A14) walked on foot, as `tests/replays/course-walk.sreplay` plays it headless on the
//! runner's scenarios, which hand the course's builder over. The walk grabs no face and takes no traversal move,
//! so it is what the course is to the controller on foot: a jump onto the 1 m ledge, the climbing wall's face
//! met and not climbed, and a fall off the ground's edge into the pool, with the mode `None` until the fall meets
//! the water deep enough to swim, where it swims (M6 A19; before A19 it walked along the basin's floor).

use std::path::Path;

use sapphire_gameplay::TraversalMode;
use sapphire_gameplay::replay::{Player, Replay};
use sapphire_synthetic_zone::course;

#[test]
fn the_walk_jumps_a_ledge_meets_the_wall_and_falls_into_the_pool_where_it_swims() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/course-walk.sreplay");
    let replay = Replay::decode(&std::fs::read(path).expect("committed")).expect("it decodes");
    let mut player = Player::new(replay, &sapphire_replay::SCENARIOS).expect("it starts");
    let (mut on_the_ledge, mut at_the_wall, mut swam) = (false, false, false);
    let ([wall_x0, wall_x1], _) = course::CLIMB;
    while player.step() {
        let sim = player.simulation();
        let walker = sim.actors().next().expect("the player");
        let at = walker.position;
        let traversal = walker.controller.state.traversal;
        if swam {
            assert_eq!(traversal, TraversalMode::Swimming, "once in the water, it swims on: {at}");
        } else {
            assert!(matches!(traversal, TraversalMode::None | TraversalMode::Swimming), "{traversal:?}");
        }
        swam |= traversal == TraversalMode::Swimming;
        on_the_ledge |= (at.y - 1.0).abs() < 0.05 && at.z > 23.0 && at.z < 25.0;
        at_the_wall |= at.z > 0.0 && at.z < 0.5 && at.x > wall_x0 && at.x < wall_x1;
    }
    let at = player.simulation().actors().next().expect("the player").position;
    assert!(on_the_ledge, "it stood on the 1 m ledge");
    let stats = player.simulation().stats();
    assert_eq!(
        (stats.mantles_started, stats.vaults_started),
        (0, 0),
        "its press is a jump, out of a mantle's reach"
    );
    assert!(at_the_wall, "it reached the climbing wall's face");
    assert!(swam, "it swam");
    assert_eq!((stats.swims_started, stats.dives_started), (1, 0), "{stats:?}");
    let ([x0, x1], [z0, z1]) = course::POOL;
    assert!(at.x > x0 && at.x < x1 && at.z > z0 && at.z < z1, "it ends in the pool: {at}");
    assert!(at.y > course::POOL_FLOOR + 0.5 && at.y < course::WATER_HEIGHT, "at the surface's line: {at}");
}
