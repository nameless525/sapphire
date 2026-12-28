//! One set of calls gives the same bytes: twice in a process, beside another world, and in a process of its
//! own. The digest of those bytes is pinned per architecture, as `sapphire_physics`' checksum is.
//!
//! - A changed digest means Jolt's numbers changed. If that's intended (a new version, a patch, a flag),
//!   update the constant: replays that hold Jolt's state re-record.
//! - **Linux and Windows failing with different values** means something on the x86-64 path reaches a
//!   platform's C math library or another instruction set. Don't pin either until that's found.

mod common;

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

use common::{FALLING, pile};
use xxhash_rust::xxh3::xxh3_64;

/// arm64: an Apple M5, in every profile, since Jolt is built alike in all. CI's macOS runners must agree.
const DIGEST_AARCH64: Option<u64> = Some(0x13c8_ebc1_c89c_b47c);

/// x86-64: CI's Linux and Windows runners. It's arm64's own, as Jolt's cross-platform mode intends. Each is pinned, and a
/// run is held to its own architecture's alone.
const DIGEST_X86_64: Option<u64> = Some(0x13c8_ebc1_c89c_b47c);

const EXPECTED: Option<u64> = if cfg!(target_arch = "aarch64") {
    DIGEST_AARCH64
} else if cfg!(target_arch = "x86_64") {
    DIGEST_X86_64
} else {
    None
};

/// Where a child process writes its bytes.
const CHILD: &str = "SAPPHIRE_JOLT_CHILD_STATE";

/// The pile's state after every 60th step of ten seconds, one after the other.
fn run(mut beside: impl FnMut()) -> Vec<u8> {
    let (world, bodies) = pile();
    let mut states = Vec::new();
    for step in 1..=600 {
        let report = world.step();
        beside();
        if step == 1 {
            assert_eq!(report.active_bodies as usize, FALLING);
        }
        if step % 60 == 0 {
            states.extend(world.state());
        }
    }
    // It must have been a pile: everything ended in the pit, and lies on something else than the floor.
    let heights = bodies.iter().map(|&body| world.pose(body).unwrap().position[1]);
    let (floor, above) = heights.skip(common::STANDING).fold((0, 0), |(floor, above), y| {
        assert!((0.1..8.0).contains(&y), "a body left the pit: {y}");
        if y < 0.5 { (floor + 1, above) } else { (floor, above + 1) }
    });
    assert!(above > floor, "{floor} on the floor and {above} above");
    states
}

/// Runs this test in a process of its own, which makes its own bodies, and returns the states it wrote.
fn run_in_another_process() -> Vec<u8> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("jolt_state_{}", std::process::id()));
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "a_pile_gives_the_same_bytes_every_time"])
        .env(CHILD, &path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    let states = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    states
}

#[test]
fn a_pile_gives_the_same_bytes_every_time() {
    if let Some(path) = env::var_os(CHILD) {
        // Another heap than the parent's: a world that came and went.
        drop(pile());
        fs::write(path, run(|| {})).unwrap();
        return;
    }

    let first = run(|| {});
    // Beside a world that steps in between, so nothing is shared.
    let (other, _) = pile();
    let second = run(|| {
        other.step();
    });
    assert!(first == second, "two runs in one process differ");
    assert!(first == run_in_another_process(), "another process's run differs");

    let computed = xxh3_64(&first);
    let arch = env::consts::ARCH;
    #[allow(clippy::print_stdout, reason = "CI's log is how the x86-64 value gets filled in")]
    {
        println!("sapphire_jolt_sys digest on {arch}: {computed:#018x} over {} bytes", first.len());
    }
    match EXPECTED {
        Some(expected) => assert_eq!(
            computed, expected,
            "the digest on {arch} moved: computed {computed:#018x}, pinned {expected:#018x}"
        ),
        None => panic!(
            "no digest is pinned for {arch}: it computed {computed:#018x}. Set DIGEST_X86_64 to this once Linux \
             and Windows print the same value (tests/determinism.rs)"
        ),
    }
}

/// The bytes hold every part of the state: what bodies are made of, where they are, how they move and the
/// solver's own contacts.
#[test]
fn a_small_change_shows_in_the_bytes() {
    use sapphire_jolt_sys::*;

    let build = |size: f32, x: f64, spin: f32, steps: u32| {
        let world = common::World::try_new(&WorldConfig {
            max_bodies: 2,
            max_body_pairs: 4,
            max_contact_constraints: 4,
            gravity: common::GRAVITY,
        })
        .unwrap();
        world
            .add(&common::body(SHAPE_BOX, [5.0, 0.5, 5.0], MOTION_STATIC, common::at(0.0, -0.5, 0.0)))
            .unwrap();
        let ball = common::body(SHAPE_SPHERE, [size, 0.0, 0.0], MOTION_DYNAMIC, common::at(x, 0.5, 0.0));
        let ball = world.add(&ball).unwrap();
        let velocity = Velocity { linear: [0.0; 3], angular: [0.0, spin, 0.0] };
        assert_eq!(world.set_velocity(ball, &velocity), Status::OK);
        for _ in 0..steps {
            world.step();
        }
        world.state()
    };
    let base = build(0.5, 0.0, 1.0, 1);
    assert_eq!(base, build(0.5, 0.0, 1.0, 1));
    assert_ne!(base, build(0.5f32.next_up(), 0.0, 1.0, 1), "a radius");
    assert_ne!(base, build(0.5, 1e-12, 1.0, 1), "a position f32 rounds away beside 1");
    assert_ne!(base, build(0.5, 0.0, 1.0f32.next_up(), 1), "a spin");
    assert_ne!(base, build(0.5, 0.0, 1.0, 2), "a step");
    assert!(base.len() > build(0.5, 0.0, 1.0, 0).len(), "the contact with the ground");
}
