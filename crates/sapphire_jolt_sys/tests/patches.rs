//! The five patches that change a result do what they say. The C ABI reaches none of the code they touch, so the
//! probe, `patches.cpp`, asks Jolt itself: it's compiled here with the library's own compiler and flags, and
//! linked with the library that was built.
//!
//! The control is the same probe with upstream's own files in place of the patched ones. It must break every
//! promise, or the probe couldn't tell.

mod probe;

use std::collections::BTreeMap;

/// The files the five patches change.
const PATCHED: [&str; 6] = [
    "Jolt/Physics/Body/BodyManager.cpp",
    "Jolt/Physics/Character/CharacterVirtual.cpp",
    "Jolt/Physics/Collision/NarrowPhaseQuery.cpp",
    "Jolt/Physics/Constraints/ContactConstraintManager.cpp",
    "Jolt/Physics/PhysicsSystem.cpp",
    "Jolt/Physics/Vehicle/VehicleCollisionTester.cpp",
];

/// What the probe asks: for `query-bounds`, that one state gives one answer after two histories of the tree, and
/// for the ties, that the lower of two bodies hit at once wins in either order. For `contact-forget`, that a body
/// told of starts afresh and no other does, that a listener hears its contacts go on, and that telling takes no
/// memory.
const PROMISES: [&str; 15] = [
    "ccd-tie",
    "character-tie",
    "contact-forget/impulses",
    "contact-forget/room",
    "query-bounds/cast",
    "query-bounds/closest-ray",
    "query-bounds/closest-ray-limit",
    "query-bounds/collect",
    "query-bounds/collector-ray",
    "query-bounds/collector-ray-limit",
    "query-bounds/overlap",
    "query-bounds/point",
    "wheel-tie/cylinder",
    "wheel-tie/ray",
    "wheel-tie/sphere",
];

#[test]
fn the_patched_library_keeps_every_promise() {
    let expected: BTreeMap<String, u32> = PROMISES.map(|name| (name.to_owned(), 0)).into();
    assert_eq!(probe::broken("patches", "patched", &[]), expected);
}

#[test]
fn upstreams_own_files_break_every_promise() {
    let broken = probe::broken("patches", "upstream", &PATCHED);
    assert!(broken.keys().eq(PROMISES.iter()), "{broken:?}");
    assert!(broken.values().all(|&count| count > 0), "one the probe can't tell: {broken:?}");
}
