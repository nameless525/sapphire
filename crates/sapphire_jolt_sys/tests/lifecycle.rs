//! The library starts and stops once a process. One test, in a binary of its own, since it stops it.

mod common;

use std::ptr;

use common::{GRAVITY, World, memory};
use sapphire_jolt_sys::*;

fn start(version_id: u64, abi_version: u32) -> Status {
    // SAFETY: takes no pointer.
    unsafe { sj_start(version_id, abi_version) }
}

fn stop() -> Status {
    // SAFETY: takes no pointer.
    unsafe { sj_stop() }
}

fn create() -> Result<World, Status> {
    let config =
        WorldConfig { max_bodies: 1, max_body_pairs: 4, max_contact_constraints: 4, gravity: GRAVITY };
    let mut world = 0;
    // SAFETY: both pointers are to their types, valid for the call.
    match unsafe { sj_world_create(&config, &mut world) } {
        Status::OK => Ok(World(world)),
        status => Err(status),
    }
}

fn ball() -> Result<*const Shape, Status> {
    let mut shape = ptr::null();
    // SAFETY: both pointers are to their types, valid for the call.
    match unsafe { sj_shape_convex(&Convex { size: [1.0, 0.0, 0.0], shape: SHAPE_SPHERE }, &mut shape) } {
        Status::OK => Ok(shape),
        status => Err(status),
    }
}

fn empty() -> Result<*const Set, Status> {
    let mut set = ptr::null();
    // SAFETY: null is allowed for no entries, and `set` is valid for the call.
    match unsafe { sj_set_create(ptr::null(), 0, &mut set) } {
        Status::OK => Ok(set),
        status => Err(status),
    }
}

#[test]
fn the_library_starts_and_stops_once() {
    assert_eq!(create().err(), Some(Status::NOT_STARTED));
    assert_eq!((ball(), empty()), (Err(Status::NOT_STARTED), Err(Status::NOT_STARTED)));
    assert_eq!(stop(), Status::NOT_STARTED);

    // A caller made for another version, for other definitions and for another ABI.
    for (version_id, abi_version) in [
        (JOLT_VERSION_ID + 0x100, ABI_VERSION),
        (JOLT_VERSION_ID ^ 1 << 24, ABI_VERSION),
        (JOLT_VERSION_ID, ABI_VERSION + 1),
    ] {
        assert_eq!(start(version_id, abi_version), Status::VERSION_MISMATCH);
    }
    assert_eq!(memory(), Memory::default(), "a refused start leaves nothing behind");

    assert_eq!(start(JOLT_VERSION_ID, ABI_VERSION), Status::OK);
    assert_eq!(start(JOLT_VERSION_ID, ABI_VERSION), Status::ALREADY_STARTED);

    let world = create().unwrap();
    assert_eq!(stop(), Status::WORLDS_ALIVE);
    world.step();

    // Every slot, and one more.
    let more: Vec<World> = (0..63).map(|_| create().unwrap()).collect();
    assert_eq!(create().err(), Some(Status::TOO_MANY_WORLDS));
    drop(more);
    let dead = world.0;
    drop(world);

    // A shape or a set still held keeps it running too.
    let (shape, set) = (ball().unwrap(), empty().unwrap());
    assert_eq!(stop(), Status::HELD);
    // SAFETY: the one release of each.
    assert_eq!(unsafe { sj_shape_release(shape) }, Status::OK);
    assert_eq!(stop(), Status::HELD);
    // SAFETY: as above.
    assert_eq!(unsafe { sj_set_release(set) }, Status::OK);

    assert_eq!(stop(), Status::OK);
    let memory = memory();
    assert_eq!(memory.allocations, memory.frees, "all of it came back");
    assert_eq!(stop(), Status::STOPPED);
    assert_eq!(start(JOLT_VERSION_ID, ABI_VERSION), Status::STOPPED);
    assert_eq!(create().err(), Some(Status::STOPPED));
    assert_eq!((ball(), empty()), (Err(Status::STOPPED), Err(Status::STOPPED)));
    // SAFETY: takes no pointer.
    assert_eq!(unsafe { sj_world_destroy(dead) }, Status::STOPPED);
}
