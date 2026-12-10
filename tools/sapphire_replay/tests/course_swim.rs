//! The traversal course's pool swum (M6 A19), as `tests/replays/course-swim.sreplay` plays it headless on the
//! runner's scenarios: the player climbs the climbing wall, glides off its top, round over the pool and into its
//! water, and swims, treads water, swims west, dives to the floor, swims on under the surface, comes back up, swims
//! to the pool's north side and climbs out over it, and runs back in, where she swims to the end.
//!
//! It also holds `sapphire_camera`'s swim frames (`tests/data/course_swim.frames`) to the replay: the camera's
//! crate can't play one (it sits under the simulation), so its swim rig runs on the places this replay's swimmer
//! went, written down here.

use std::fmt::Write as _;
use std::path::Path;

use sapphire_gameplay::replay::{Player, Replay};
use sapphire_gameplay::{GroundMode, TraversalMode};
use sapphire_synthetic_zone::course;

/// The camera's frames of the swim: every [`FRAME_EVERY`]th tick from [`FRAMES_FROM`] to [`FRAMES_TO`].
const FRAMES: &str = "../../crates/sapphire_camera/tests/data/course_swim.frames";
const FRAME_EVERY: u32 = 4;
/// From a little before the glide meets the water to the climb out.
const FRAMES_FROM: u32 = 1200;
const FRAMES_TO: u32 = 2400;

/// What a walk of the replay saw.
#[derive(Debug, Default)]
struct Walk {
    /// The ticks spent swimming at the surface and under it.
    swimming: u32,
    diving: u32,
    /// How each swim began: from a glide, and from on foot (a walk or a fall).
    from_glide: u32,
    from_foot: u32,
    /// The highest and lowest a swimmer's feet held, and the lowest a diver's went.
    surface_line: Option<(f32, f32)>,
    deepest_dive: f32,
    /// It stood on the ground north of the pool after it swam.
    out_north: bool,
    /// The camera's frames.
    frames: String,
}

fn walk(player: &mut Player) -> Walk {
    let mut seen = Walk { deepest_dive: f32::MAX, ..Walk::default() };
    let mut was = TraversalMode::None;
    let mut tick = 0_u32;
    let north = course::POOL.1[0];
    while player.step() {
        tick += 1;
        let view = player.simulation().actors().next().expect("the player");
        let state = view.controller.state;
        let at = view.position;
        match state.traversal {
            TraversalMode::Swimming => {
                seen.swimming += 1;
                // Held: a tick on the line after one on it, with no vertical speed.
                if was == TraversalMode::Swimming && state.velocity.y == 0.0 {
                    let (high, low) = seen.surface_line.unwrap_or((at.y, at.y));
                    seen.surface_line = Some((high.max(at.y), low.min(at.y)));
                }
            }
            TraversalMode::Diving => {
                seen.diving += 1;
                seen.deepest_dive = seen.deepest_dive.min(at.y);
            }
            _ => {}
        }
        if was != TraversalMode::Swimming && state.traversal == TraversalMode::Swimming {
            match was {
                TraversalMode::Gliding => seen.from_glide += 1,
                TraversalMode::None => seen.from_foot += 1,
                _ => {}
            }
        }
        if seen.swimming > 0 && state.mode == GroundMode::Grounded && at.z < north && at.y.abs() < 0.01 {
            seen.out_north = true;
        }
        if (FRAMES_FROM..=FRAMES_TO).contains(&tick) && tick.is_multiple_of(FRAME_EVERY) {
            let mode = match state.traversal {
                TraversalMode::Swimming => "swim",
                TraversalMode::Diving => "dive",
                TraversalMode::Gliding => "glide",
                TraversalMode::Climbing => "climb",
                TraversalMode::None => "none",
            };
            writeln!(seen.frames, "{tick} {:.4} {:.4} {:.4} {:.4} {mode}", at.x, at.y, at.z, view.yaw)
                .expect("a string");
        }
        was = state.traversal;
    }
    seen
}

#[test]
fn the_swim_glides_in_dives_to_the_floor_comes_up_climbs_out_and_runs_back_in() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/course-swim.sreplay");
    let replay = Replay::decode(&std::fs::read(path).expect("committed")).expect("it decodes");
    let mut player = Player::new(replay, &sapphire_replay::SCENARIOS).expect("it starts");
    let seen = walk(&mut player);
    let stats = player.simulation().stats();
    let end = player.simulation().actors().next().expect("the player");
    let frames = Path::new(env!("CARGO_MANIFEST_DIR")).join(FRAMES);
    let mut written = std::fs::read_to_string(&frames).unwrap_or_default();
    if std::env::var_os("SAPPHIRE_UPDATE_FRAMES").is_some() {
        std::fs::write(&frames, &seen.frames).expect("written");
        written.clone_from(&seen.frames);
    }

    // Into the water twice: from the glide, and running back in off the side.
    assert_eq!((seen.from_glide, seen.from_foot), (1, 1), "{seen:?}");
    assert_eq!((stats.swims_started, stats.dives_started, stats.glides_started), (2, 1, 1), "{stats:?}");
    // Held at one line under the flat surface whenever it holds still in it.
    let (high, low) = seen.surface_line.expect("it held the surface");
    assert!(high - low < 1e-5, "one line: {high} to {low}");
    assert!(high < course::WATER_HEIGHT - 0.5, "under the surface: {high}");
    // The dive went to the floor's clearance.
    let floor = course::POOL_FLOOR + sapphire_gameplay::DIVE_FLOOR_CLEARANCE;
    assert!((seen.deepest_dive - floor).abs() < 1e-3, "down to the floor: {}", seen.deepest_dive);
    assert!(seen.diving > 100 && seen.swimming > 600, "{seen:?}");
    // Out over the pool's north side, on foot, by a mantle.
    assert!(seen.out_north, "{seen:?}");
    assert_eq!(
        (stats.mantles_started, stats.climb_top_outs),
        (1, 1),
        "the climb out and the wall's top-out: {stats:?}"
    );
    // The two presses of dodge dived and surfaced, and started no move: the top-out and the climb out are all.
    assert_eq!(stats.moves_started, 2, "{stats:?}");
    // Casts: a ray down for the floor and one up for ground over the surface (M6 W2b), only while the feet are in
    // the pool, at most two a tick.
    assert!(
        stats.swim_casts > 2 * u64::from(seen.swimming + seen.diving) && stats.swim_casts <= 2 * stats.steps,
        "{stats:?}"
    );

    let ([x0, x1], [z0, z1]) = course::POOL;
    let at = end.position;
    assert!(at.x > x0 && at.x < x1 && at.z > z0 && at.z < z1, "back in the pool: {at}");
    assert_eq!(end.controller.state.traversal, TraversalMode::Swimming);
    assert_frames_match(&written, &seen.frames);
}

/// The written frames against this run's, line by line: the same ticks and modes, each place within [`FRAME_METRES`]
/// and each yaw within [`FRAME_RADIANS`]. Within, not exact: the frames were written on aarch64, and the course isn't
/// held bit for bit across architectures (its x86-64 checksums are its own), so the last printed digit may differ.
fn assert_frames_match(written: &str, seen: &str) {
    const RERUN: &str = "the camera's swim frames moved: rerun with SAPPHIRE_UPDATE_FRAMES=1";
    let (written, seen): (Vec<&str>, Vec<&str>) = (written.lines().collect(), seen.lines().collect());
    assert_eq!(written.len(), seen.len(), "{RERUN}");
    for (was, now) in written.iter().zip(&seen) {
        let (was, now): (Vec<&str>, Vec<&str>) = (was.split(' ').collect(), now.split(' ').collect());
        assert_eq!(
            (was.len(), was[0], was[5]),
            (now.len(), now[0], now[5]),
            "{RERUN}: {was:?} against {now:?}"
        );
        let number = |fields: &[&str], at: usize| fields[at].parse::<f32>().expect("a number");
        for (at, within) in [(1, FRAME_METRES), (2, FRAME_METRES), (3, FRAME_METRES), (4, FRAME_RADIANS)] {
            let off = (number(&was, at) - number(&now, at)).abs();
            assert!(off <= within, "{RERUN}: {was:?} against {now:?}, field {at} off by {off}");
        }
    }
}

/// How far a frame's place may be from the written one's, in metres.
const FRAME_METRES: f32 = 1e-3;
/// How far a frame's yaw may be from the written one's, in radians.
const FRAME_RADIANS: f32 = 1e-3;
