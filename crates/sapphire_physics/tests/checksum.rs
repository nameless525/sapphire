//! Determinism: the same scripted run gives the same floats, by `to_bits`. The answer to M2 D3's
//! third question.
//!
//! Spec §9's gate 2 asks for one checksum per architecture: x86-64 on Linux and Windows, arm64 on
//! macOS. So each `cargo test` job computes the run's checksum, prints it and compares it against
//! [`EXPECTED`]'s entry for its architecture for the historical sweep. The clearance
//! sweep also repeats the full script and has its own pin on measured architectures.
//!
//! - A changed checksum means the crate's numbers changed. If that's intended (a Jolt upgrade,
//!   a change to the sweeps), update the constant, and expect replays to re-record.
//! - **Linux and Windows failing with different values is the finding this test exists for:** it
//!   means something on the x86-64 path reaches a platform's C math library. Don't pin either until
//!   that's found.

mod common;

use std::sync::Arc;

use common::{Script, world};
use glam::Vec3;
use sapphire_math::float_state::FloatState;
use sapphire_physics::{ColliderId, Group, HeightField, PhysicsWorld, Pose, StaticCollider, StaticShape};
use xxhash_rust::xxh3::Xxh3;

/// arm64: an Apple M5, in both the test and release profiles. CI's macOS runners must agree.
/// It moved with Jolt. From one pose, most distances and normals differ from `parry3d`'s in their last digits. A contact along
/// a line or a face is at its middle, tens of centimetres from where `parry3d` had one, a shallow cast can stop millimetres
/// elsewhere, and about one move in a hundred here ends 1 mm to 9 cm elsewhere. A step starts where the last one ended, so
/// the runs grow apart, to metres in a thousand steps. So a new value here says that the numbers changed, and not by how
/// much: ADR 0005 has the two compared step by step from the same poses.
const CHECKSUM_AARCH64: u64 = 0x37d3_865c_28dc_1e2b;

/// x86-64: what CI's Linux and Windows runners both print. They must reach one value.
const CHECKSUM_X86_64: Option<u64> = Some(0x6b03_45bc_99a0_bffc);

const EXPECTED: Option<u64> = if cfg!(target_arch = "aarch64") {
    Some(CHECKSUM_AARCH64)
} else if cfg!(target_arch = "x86_64") {
    CHECKSUM_X86_64
} else {
    None
};

/// Runs the script for `steps` over `world` and hashes every result of every query, then the
/// world's own canonical state.
fn run(world: PhysicsWorld, steps: u32) -> u64 {
    run_with(world, steps, Script::default())
}

fn run_with(mut world: PhysicsWorld, steps: u32, mut script: Script) -> u64 {
    let mut hash = Xxh3::new();
    for tick in 0..steps {
        script.step(&mut world, tick, &mut |bytes| hash.update(bytes));
    }
    world.write_canonical(&mut |bytes| hash.update(bytes));
    hash.digest()
}

#[test]
fn the_scripted_run_matches_this_architectures_checksum() {
    let computed = run_with(world(), 1000, Script::legacy());
    let current = run(world(), 1000);
    assert_eq!(current, run(world(), 1000));
    let arch = std::env::consts::ARCH;
    #[allow(clippy::print_stdout, reason = "CI's log is how the x86-64 value gets filled in")]
    {
        println!("sapphire_physics checksum on {arch}: {current:#018x}, legacy {computed:#018x}");
    }
    if let Some(dir) = std::env::var_os("SAPPHIRE_TEST_DIGEST_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("test digest directory");
        std::fs::write(dir.join("physics"), format!("{current:#018x}\n")).expect("clearance checksum");
    }
    // It moved as `CHECKSUM_AARCH64` did, and for the same reason.
    #[cfg(target_arch = "aarch64")]
    assert_eq!(current, 0x3421_97cf_fd41_0a2f, "clearance sweep");
    #[cfg(target_arch = "x86_64")]
    assert_eq!(current, 0xca3a_a439_45a4_35d4, "clearance sweep");
    match EXPECTED {
        Some(expected) => assert_eq!(
            computed, expected,
            "the checksum on {arch} moved: computed {computed:#018x}, pinned {expected:#018x}"
        ),
        None => panic!(
            "no checksum is pinned for {arch}: it computed {computed:#018x}. Set CHECKSUM_X86_64 to this \
             once Linux and Windows print the same value (tests/checksum.rs)"
        ),
    }
}

#[test]
fn a_run_repeats_in_one_process() {
    assert_eq!(run(world(), 300), run(world(), 300));
}

/// Results depend on what's in the world, never the order it went in.
#[test]
fn insertion_order_changes_nothing() {
    let mut statics = common::statics();
    statics.reverse();
    let mut reordered = PhysicsWorld::new(statics, 16).expect("the scene builds");
    let mut bodies = common::bodies();
    bodies.reverse();
    for body in bodies {
        reordered.add_body(body).expect("the bodies fit");
    }
    assert_eq!(run(reordered, 300), run(world(), 300));
}

#[test]
fn removing_and_readding_a_body_changes_nothing() {
    let mut churned = world();
    let body = common::bodies()[0];
    assert!(churned.remove_body(body.id));
    churned.add_body(body).expect("it fits again");
    assert_eq!(run(churned, 300), run(world(), 300));
}

#[test]
fn canonical_state_sees_each_body_and_collider() {
    let bytes = |world: &PhysicsWorld| {
        let mut out = Vec::new();
        world.write_canonical(&mut |chunk| out.extend_from_slice(chunk));
        out
    };
    let base = bytes(&world());
    assert_eq!(base, bytes(&world()));

    let mut moved = world();
    let pose = moved.body_pose(common::CHARACTERS[0]).expect("there");
    let mut nudged = pose;
    // The smallest change there is: one bit of one coordinate.
    nudged.position.x = f32::from_bits(nudged.position.x.to_bits() + 1);
    moved.set_body_pose(common::CHARACTERS[0], nudged).expect("a valid pose");
    assert_ne!(base, bytes(&moved));

    let mut fewer = common::statics();
    fewer.pop();
    let mut smaller = PhysicsWorld::new(fewer, 16).expect("the scene builds");
    for body in common::bodies() {
        smaller.add_body(body).expect("the bodies fit");
    }
    assert_ne!(base, bytes(&smaller));
    assert_ne!(world().statics_digest(), smaller.statics_digest());
}

/// A zone's statics are built on whichever thread loads it, and building them computes (M7 D1).
#[test]
fn statics_built_on_a_spoiled_thread_are_the_same_statics() {
    let field = StaticCollider {
        id: ColliderId(10_000),
        shape: StaticShape::HeightField(common::field_cell([-16.0, -16.0], &[(4, 4)])),
        pose: Pose::at(Vec3::new(-16.3, 0.7, -15.9)),
        memberships: Group::World.mask(),
    };
    for statics in [common::statics(), vec![field]] {
        let build = || PhysicsWorld::new(statics.clone(), 16).expect("the scene builds");
        let answers = |mut world: PhysicsWorld| {
            for body in common::bodies() {
                world.add_body(body).expect("the bodies fit");
            }
            run(world, 300)
        };
        let right = answers(build());
        for &(name, state) in FloatState::SPOILED {
            // SAFETY: a world takes the default state before it computes anything.
            let world = unsafe { state.spoil_while(build) };
            assert_eq!(answers(world), right, "{name}");
        }
    }
}

/// A height field's statics digest (M6 W12b) is its grid, its heights' range, every height and every hole:
/// the same field built twice hashes alike, and one height moved by one step, one hole, or its range moves it.
#[test]
fn a_height_fields_digest_sees_each_height_and_hole() {
    let digest = |edit: fn(&mut HeightField)| {
        let mut field = common::field_cell([-16.0, -16.0], &[(4, 4)]);
        edit(&mut field);
        let collider = StaticCollider {
            id: ColliderId(1),
            shape: StaticShape::HeightField(field),
            pose: Pose::at(Vec3::new(-16.0, 0.0, -16.0)),
            memberships: Group::World.mask(),
        };
        PhysicsWorld::new(vec![collider], 0).expect("the field builds").statics_digest()
    };
    let base = digest(|_| {});
    assert_eq!(base, digest(|_| {}), "the same field, built twice");
    let moved = [
        digest(|field| Arc::make_mut(&mut field.heights)[500] += 1),
        digest(|field| Arc::make_mut(&mut field.heights)[0] -= 1),
        digest(|field| Arc::make_mut(&mut field.holes)[0] ^= 1 << 7),
        digest(|field| field.height_max += 1.0),
        digest(|field| field.height_min -= 1.0),
        digest(|field| field.spacing = 1.5),
    ];
    for (k, digest) in moved.into_iter().enumerate() {
        assert_ne!(digest, base, "edit {k} must move the digest");
    }
    // A field isn't the mesh of its triangles, whatever they answer.
    let vertices = vec![Vec3::ZERO, Vec3::Z, Vec3::X];
    let mesh = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::Mesh { vertices, indices: vec![[0, 1, 2]] },
        pose: Pose::IDENTITY,
        memberships: Group::World.mask(),
    };
    assert_ne!(base, PhysicsWorld::new(vec![mesh], 0).expect("builds").statics_digest());
}
