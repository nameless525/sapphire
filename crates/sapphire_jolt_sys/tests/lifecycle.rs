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

/// Every other call, on handles of nothing.
fn the_rest() -> Vec<(&'static str, Status)> {
    let here = Place { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] };
    let shape = Convex { size: [1.0, 1.0, 0.0], shape: SHAPE_CAPSULE };
    let cast = |direction, depth| Cast {
        shape,
        place: here,
        direction,
        reach: 1.0,
        take: 1,
        leave: 0,
        all: 0,
        depth,
    };
    let (still, moving) = (cast([0.0; 3], 1), cast([0.0, 1.0, 0.0], 0));
    let (corners, ground) = ([0.0_f32, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0], [0_u32, 1, 2]);
    let field = Field { spacing: 1.0, columns: 2, rows: 2, height_min: 0.0, height_max: 1.0 };
    let (heights, holes) = ([0_u16; 4], [0_u32]);
    let (mut made, mut hit, mut met) = (ptr::null(), Hit::default(), 0);
    let mut point = [0.0_f32; 3];
    let (mut report, mut bytes, mut body) = (StepReport::default(), 0, 0);
    let (mut pose, mut velocity) = (common::at(0.0, 0.0, 0.0), Velocity::default());
    let mut counts = WorldCounts::default();
    let desc = common::body(SHAPE_SPHERE, [1.0, 0.0, 0.0], MOTION_DYNAMIC, common::at(0.0, 0.0, 0.0));
    // SAFETY: every pointer is to its type, valid for the call, with as many corners, triangles, heights and words of holes
    // as the counts say, and no buffer for no bytes. A handle may be of nothing.
    unsafe {
        vec![
            ("mesh", sj_shape_mesh(corners.as_ptr(), 3, ground.as_ptr(), 1, &mut made)),
            ("field", sj_shape_field(&field, heights.as_ptr(), holes.as_ptr(), &mut made)),
            ("overlap", sj_convex_meet(&shape, &here, &still, &mut hit, &mut met)),
            ("cast", sj_convex_meet(&shape, &here, &moving, &mut hit, &mut met)),
            ("point", sj_convex_point(&shape, &here, &shape, &here, &hit, point.as_mut_ptr())),
            ("destroy", sj_world_destroy(1)),
            ("step", sj_world_step(1, 0.01, &mut report)),
            ("counts", sj_world_counts(1, &mut counts)),
            ("state", sj_world_state(1, ptr::null_mut(), 0, &mut bytes)),
            ("add", sj_body_add(1, &desc, &mut body)),
            ("pose", sj_body_pose(1, 1, &mut pose)),
            ("velocity", sj_body_velocity(1, 1, &mut velocity)),
            ("set pose", sj_body_set_pose(1, 1, &pose)),
            ("set velocity", sj_body_set_velocity(1, 1, &velocity)),
        ]
    }
}

#[test]
fn the_library_starts_and_stops_once() {
    assert_eq!(create().err(), Some(Status::NOT_STARTED));
    for (what, status) in the_rest() {
        assert_eq!(status, Status::NOT_STARTED, "{what}");
    }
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
    let more: Vec<World> = (0..255).map(|_| create().unwrap()).collect();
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
    for (what, status) in the_rest() {
        assert_eq!(status, Status::STOPPED, "{what}");
    }
    // SAFETY: takes no pointer.
    assert_eq!(unsafe { sj_world_destroy(dead) }, Status::STOPPED);
}
