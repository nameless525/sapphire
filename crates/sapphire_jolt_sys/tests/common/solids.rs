//! A world of solids, and grounds for it.

use sapphire_jolt_sys::*;

use super::{GRAVITY, Held, UPRIGHT, World};

/// The groups the tests use: the ground's, a prop's and a character's.
pub const GROUND: u32 = 1;
pub const CHARACTER: u32 = 2;
pub const PROP: u32 = 128;

pub fn place(position: [f32; 3]) -> Place {
    Place { position, rotation: UPRIGHT }
}

pub fn config(max_bodies: u32) -> WorldConfig {
    WorldConfig { max_bodies, max_body_pairs: 4096, max_contact_constraints: 2048, gravity: GRAVITY }
}

/// One that falls, of 10 kg, and meets everything.
pub fn falling(shape: u32, size: [f32; 3], pose: Pose) -> Solid {
    Solid {
        pose,
        size,
        shape,
        motion: MOTION_DYNAMIC,
        memberships: PROP,
        filter: !0,
        mass: 10.0,
        friction: 0.5,
        restitution: 0.0,
        linear_damping: 0.05,
        angular_damping: 0.05,
    }
}

/// A walker's capsule, 1.8 m tall, which meets the ground and props.
pub fn character(pose: Pose) -> Solid {
    Solid {
        size: [0.55, 0.35, 0.0],
        shape: SHAPE_CAPSULE,
        motion: MOTION_KINEMATIC,
        memberships: CHARACTER,
        filter: GROUND | PROP,
        mass: 0.0,
        friction: 0.0,
        linear_damping: 0.0,
        angular_damping: 0.0,
        ..falling(SHAPE_BOX, [0.5; 3], pose)
    }
}

pub fn floor() -> Held {
    Held::convex(SHAPE_BOX, [50.0, 0.5, 50.0]).unwrap()
}

/// A floor a triangle thick at height 0, of `side` by `side` squares of `spacing` about the origin.
pub fn sheet(side: u32, spacing: f32) -> Held {
    let half = side as f32 * spacing / 2.0;
    let vertices: Vec<[f32; 3]> = (0..(side + 1) * (side + 1))
        .map(|v| [(v % (side + 1)) as f32 * spacing - half, 0.0, (v / (side + 1)) as f32 * spacing - half])
        .collect();
    let triangles: Vec<[u32; 3]> = (0..side * side)
        .flat_map(|square| {
            let a = square / side * (side + 1) + square % side;
            let [b, c, d] = [a + side + 1, a + side + 2, a + 1];
            [[a, b, c], [a, c, d]]
        })
        .collect();
    Held::mesh(&vertices, &triangles).unwrap()
}

/// A box as a mesh.
pub fn mesh_box([x, y, z]: [f32; 3]) -> Held {
    let corners: Vec<[f32; 3]> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { -x } else { x },
                if i & 2 == 0 { -y } else { y },
                if i & 4 == 0 { -z } else { z },
            ]
        })
        .collect();
    let sides = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
    let triangles: Vec<[u32; 3]> = sides.iter().flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]]).collect();
    Held::mesh(&corners, &triangles).unwrap()
}

/// A flat height field at height 0 of its own space, from its corner at the origin.
pub fn flat(side: u32, spacing: f32) -> Held {
    let field =
        Field { spacing, columns: side + 1, rows: side + 1, height_min: -65_535.0 / 4096.0, height_max: 0.0 };
    let heights = vec![u16::MAX; ((side + 1) * (side + 1)) as usize];
    Held::field(&field, &heights, &vec![0; (side * side).div_ceil(32) as usize]).unwrap()
}

/// Room for `count` solids and none that's only driven, the statics numbered after them.
pub fn falling_only(count: u32) -> Room {
    Room { falling: count, first_static: count, driven: 0, wholes: 0 }
}

/// A world of solids, and what [`Solids::moved`] last said.
pub struct Solids {
    pub world: World,
    pub count: u32,
}

impl Solids {
    pub fn try_new(
        config: &WorldConfig,
        room: &Room,
        statics: &[(&Held, Place, u32)],
    ) -> Result<Self, Status> {
        let world = World::try_new(config)?;
        let entries: Vec<Entry> = statics
            .iter()
            .map(|&(shape, place, memberships)| Entry { shape: shape.0, place, memberships })
            .collect();
        // SAFETY: a room, and as many entries as the count says, whose shapes are borrowed for the call.
        match unsafe { sj_solids_create(world.0, room, entries.as_ptr(), entries.len() as u32) } {
            Status::OK => Ok(Self { world, count: room.falling + room.driven }),
            status => Err(status),
        }
    }

    pub fn new(count: u32, statics: &[(&Held, Place, u32)]) -> Self {
        Self::try_new(&config(count + statics.len() as u32), &falling_only(count), statics).unwrap()
    }

    pub fn set_static(&self, number: u32, (shape, place, memberships): (&Held, Place, u32)) -> Status {
        // SAFETY: the entry is one, valid for the call, and its shape is borrowed for it.
        unsafe { sj_solids_static(self.world.0, number, &Entry { shape: shape.0, place, memberships }) }
    }

    pub fn put(&self, number: u32, solid: &Solid) -> Status {
        // SAFETY: `solid` is a `Solid`, valid for the call.
        unsafe { sj_solids_put(self.world.0, number, solid) }
    }

    pub fn take(&self, number: u32) -> Status {
        // SAFETY: takes no pointer.
        unsafe { sj_solids_take(self.world.0, number) }
    }

    pub fn set_groups(&self, number: u32, memberships: u32, filter: u32) -> Status {
        // SAFETY: takes no pointer.
        unsafe { sj_solids_groups(self.world.0, number, memberships, filter) }
    }

    pub fn push(&self, number: u32, impulse: [f32; 3], point: [f64; 3]) -> Status {
        // SAFETY: both are three numbers, valid for the call.
        unsafe { sj_solids_push(self.world.0, number, impulse.as_ptr(), point.as_ptr()) }
    }

    pub fn drive(&self, number: u32, pose: &Pose, linear: [f32; 3]) -> Status {
        let velocity = Velocity { linear, angular: [0.0; 3] };
        // SAFETY: both pointers are to their types, valid for the call.
        unsafe { sj_solids_drive(self.world.0, number, pose, &velocity) }
    }

    /// Room for [`Self::moved_into`].
    pub fn room(&self) -> Vec<Moved> {
        vec![Moved::default(); self.count as usize]
    }

    pub fn moved_into<'a>(&self, room: &'a mut [Moved]) -> &'a [Moved] {
        let mut count = 0;
        // SAFETY: `room` is as long as the capacity says.
        let status =
            unsafe { sj_solids_moved(self.world.0, room.as_mut_ptr(), room.len() as u32, &mut count) };
        assert_eq!(status, Status::OK);
        &room[..count as usize]
    }

    pub fn moved(&self) -> Vec<Moved> {
        let mut room = self.room();
        self.moved_into(&mut room).to_vec()
    }
}
