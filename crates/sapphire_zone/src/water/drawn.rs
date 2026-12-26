//! A water body as drawn (M6 W3a): its surface's mesh and its info texture, cooked (`.swater`), a sub-asset of
//! its zone (`town.water.<id>.swater`) that the zone's presentation names
//! ([`CookedWaterSurface::mesh`](super::CookedWaterSurface::mesh)).
//!
//! # The mesh
//!
//! Triangles over the body's rest surface, each facing up, in the zone's space, with what the water family's
//! normal maps and flow scroll by in [`WaterVertex::uv`]:
//!
//! - **A lake's** is its outline grown by its `shore_margin`, triangulated and cut along a square grid laid on
//!   the zone's axes (whole squares inside, a square's share of the outline's triangles at its edge), so its
//!   vertices are as dense as the grid wherever it lies, for waves to displace (H1a), and its edge is the grown
//!   outline exactly. Its UV is its `(x, z)` in metres: still water, its maps tiled in the zone's space.
//! - **A frozen river** uses the walkable sheet ([`super::ice::river_ice`]), including its rounded ends
//!   and the separate planes at a bend. Its UV is its `(x, z)` in metres, as for a lake.
//! - **A liquid river's** is a ribbon along its points, its banks grown by its margin, mitred at each point and cut
//!   into sections at most the grid's square apart, each the same number of columns across; beside a bend they
//!   stand clear of where its inner bank falls back, so no square turns over. Its surface falls
//!   with its points'. Its UV runs with the flow: `u` across in metres from the middle (the left bank, looking
//!   downstream, negative) and `v` along it in metres from its first point, rising downstream, its two ends
//!   grown by the margin too. The volume's rounded ends, half a width past its first and last points, aren't
//!   drawn: a river ends in a lake, the sea or the zone's edge.
//! - **A river's falls** (M6 H8b): over each fall ([`river::stretch_falls`](super::river::stretch_falls)'s run of
//!   steep stretches) and a few metres either side its sections stand a quarter to half a metre apart, and its
//!   sheet curves: level to its lip, as the simulation's water is, it leaves the lip along the reach above and is
//!   thrown out a little in front of the straight line to its foot, never more than 0.3 m off the river's own points,
//!   which the simulation reads, and never back under itself. Its `v` is the curve's length as a share of the ground's
//!   metres from lip to foot, so it meets the ribbon either side with no seam. The renderer takes the sheet's slope
//!   from the drawn triangles, so a vertex carries no normal.
//! - **The sea's** is none (M6 H2): it draws through the renderer's grid about the camera, and its `.swater`
//!   holds only its coast's info texture (below).
//!
//! # The info texture
//!
//! Top-down over the drawn surface and a texel round it, `width × height` texels of `Rgba16Float` (data, never
//! block-compressed; M6 H8a, which every device the floor names filters), rows along +X from `origin`, row after row
//! along +Z; a texel's centre is `origin + (i + 0.5, j + 0.5) × texel`. A renderer samples it with a linear clamped
//! sampler at `((x, z) − origin) / (size × texel)`. Each channel is a number in metres or metres a second, held to
//! ±[`REACH`] for the first two, so a step of either is under a centimetre within 16 m of the shore ([`texel`] writes
//! one, [`read`] reads it back):
//!
//! - **R, the bed's depth:** how far under the rest surface its floor is in the water, [`MAX_DEPTH`] for that or deeper
//!   or no floor under it at all; on land, how far the ground stands over the surface, negative (what the wet band past
//!   the waterline is drawn on), and 0 where no ground is known there. The floor is the highest face of the zone's
//!   static colliders that looks up from at or below the surface, or its terrain, so a bridge over a river keeps its
//!   bed. What W3b's alpha by depth and its bands read.
//! - **G, the signed distance to the shore:** metres, positive in the water and negative on land. Where a texel in the
//!   water stands beside one on land, the shore crosses between their centres where the water ends, found by halving,
//!   never halfway: the crossings round each four texels are joined by straight pieces, and the distance is to the
//!   nearest of them. So the filtered value crosses 0 on the true line whichever way it slants across the texels.
//!   Water is where the body's volume is (its outline, a river's
//!   banks), its floor lies under its surface and no closed solid (a rock's or an island's box, sphere or
//!   capsule) stands through it there; a bank with nothing under it is land, and under a bridge is water. What
//!   the foam, the shore's wet band and shore waves read (W3b, H2, H8a).
//! - **B and A, the flow:** its `x` and `z` in metres a second: the
//!   simulation's own current ([`WaterVolumes::at`](super::WaterVolumes::at)'s, downstream along a river's
//!   stretch) in the water, and the nearest water texel's on land, so the drawn margin flows with its river;
//!   still (0) on a lake. What H3b's two-phase flow reads beside the UV.
//!
//! # The sea's coast (M6 H2)
//!
//! The sea's info texture lies over its coast alone: a band from the land a little way past its shore out to where its
//! bed is deeper than [`SEA_BAND_DEPTH`] (shore waves come in over no deeper), its channels as a lake's, its flow
//! still. Its outermost ring of texels is land where the texel in from it is land (none deep, farthest inland:
//! [`INLAND`]) and open sea elsewhere (deepest and farthest out: [`OPEN_SEA`]), so a read across its edge stays dry inland of
//! the coast. Outside it the sea's surface, its slope and its crest foam read its nearest edge texel, so it rests under
//! the land past its landward side, and its pixels' depth and shore distance read open sea on every side, as the whole
//! sea does where it has no coast (a band of one texel).
//! The sea's surface reads it in its vertex stage as well as its pixels: shore waves and swash (the renderer's
//! `waves.wgsl`, `sapphire_look::water`'s coast model).
//!
//! Everything here is plain data: a cook makes it on `det`'s maths and integer arithmetic, so it's the same
//! bytes on every machine (the pipeline's `zone::water`).

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::cooked::AlignedVec;

use super::WaterKind;
use crate::document::{ZoneError, check_position};
use crate::grid::MAX_COORDINATE;

/// Conventional file extension for a cooked water body's surface.
pub const WATER_MESH_EXTENSION: &str = "swater";

/// The longest an info texture's side may be, in texels.
pub const MAX_INFO_SIDE: u32 = 512;

/// The most vertices a body's mesh may hold.
pub const MAX_VERTICES: usize = 1 << 20;

/// The most triangles a body's mesh may hold.
pub const MAX_TRIANGLES: usize = 1 << 21;

/// How far the info texture's depth (R) and shore distance (G) tell, in metres, either way.
pub const REACH: f32 = 32.0;

/// The deepest the info texture's depth tells, in metres: that, or anything deeper, or no floor at all.
pub const MAX_DEPTH: f32 = REACH;

/// A texel of the info texture: its four channels as half floats, little-endian, the bytes a texture takes.
pub type InfoTexel = [u8; 8];

/// The texel of a bed `depth` metres under the surface (negative: ground that far over it), `shore` metres from the
/// shore, its current `flow` metres a second along X and Z; the first two held to ±[`REACH`].
#[must_use]
pub fn texel(depth: f32, shore: f32, flow: [f32; 2]) -> InfoTexel {
    let [x, z] = flow;
    let mut bytes = [0; 8];
    let held = |value: f32| value.clamp(-REACH, REACH);
    for (channel, value) in bytes.as_chunks_mut::<2>().0.iter_mut().zip([held(depth), held(shore), x, z]) {
        *channel = half::f16::from_f32(value).to_le_bytes();
    }
    bytes
}

/// What a texel says: the bed's depth, the signed shore distance, metres, and the current along X and Z, metres a
/// second.
#[must_use]
pub fn read(texel: InfoTexel) -> [f32; 4] {
    std::array::from_fn(|at| half::f16::from_le_bytes([texel[2 * at], texel[2 * at + 1]]).to_f32())
}

/// How deep a bed the sea's coast's band reaches out over, in metres (M6 H2): shore waves come in over no deeper
/// (`sapphire_look::water::SHORE_DEPTH`).
pub const SEA_BAND_DEPTH: f32 = 8.0;

/// A texel of open sea: deep and far from any shore, its flow still. The sea's band's outer ring, and the whole
/// of a sea with no coast. [`texel`] of [`MAX_DEPTH`] and [`REACH`]: 32 is `0x5000` as a half float.
pub const OPEN_SEA: InfoTexel = [0x00, 0x50, 0x00, 0x50, 0, 0, 0, 0];

/// A texel of land: no depth and as far inland as the texture says, its flow still. The sea's band's outer ring
/// where the texel in from it is land, so a read between the two stays dry: open sea there would read a few
/// metres deep a texel inland, and stand a breaker under a flat beach's sand.
pub const INLAND: InfoTexel = [0, 0, 0x00, 0xd0, 0, 0, 0, 0];

/// One of a body's mesh's vertices: 20 bytes, as a vertex stream reads it.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    bytemuck::Pod,
    bytemuck::Zeroable,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[repr(C)]
pub struct WaterVertex {
    /// On the rest surface, in the zone's space.
    pub position: [f32; 3],
    /// A lake's or ice sheet's `(x, z)`; a liquid river's `(across, along)`, in metres (see the [module docs](self#the-mesh)).
    pub uv: [f32; 2],
}

/// A body's info texture (see the [module docs](self#the-info-texture)).
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct InfoTexture {
    /// The corner of its first texel, `(x, z)`, in metres: a multiple of `texel`.
    pub origin: [f32; 2],
    /// A texel's side, in metres: a power of two.
    pub texel: f32,
    pub width: u32,
    pub height: u32,
    /// The body's fastest current, in metres a second, 0 for still water.
    pub flow_scale: f32,
    /// `width × height` texels, row after row.
    pub texels: Vec<InfoTexel>,
}

/// A water body as drawn, cooked (`.swater`): see the [module docs](self). An rkyv archive read in place.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::zone"]
pub struct WaterMesh {
    /// Its body's ID, its name's hash, as its volume's.
    pub body: u64,
    /// A lake, a river, or the sea (M6 H2), whose mesh is none: it holds its coast's info texture alone.
    pub kind: WaterKind,
    pub vertices: Vec<WaterVertex>,
    /// Three a triangle, each facing up.
    pub indices: Vec<u32>,
    /// Around its vertices, in the zone's space; the sea's, around its band at its surface.
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub info: InfoTexture,
}

impl Versioned for WaterMesh {
    /// 1: M6 W3a. 2: M6 H2, the sea's `.swater`: its coast's info texture and no mesh. 3: M6 H8a, the info texture in
    /// metres as half floats, its shore the true line between its texels. 5: M6 H8b, a fall's sheet curving past its
    /// lip, cut finely (4 was its unlanded first draft's, a vertex with a normal: no cook of it reads as 5).
    const VERSION: u32 = 5;
}

impl WaterMesh {
    pub fn to_cooked(&self) -> Result<AlignedVec, ZoneError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and every value a reader leans on.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedWaterMesh, ZoneError> {
        let mesh = sapphire_serialize::access::<Self>(bytes)?;
        mesh.validate()?;
        Ok(mesh)
    }
}

impl ArchivedWaterMesh {
    /// Checks everything a reader leans on, whatever wrote these bytes: a mesh of whole triangles within its
    /// counts, each index naming a vertex, each vertex finite, within the zone's reach and within its bounds,
    /// and none for the sea; an info texture of a power-of-two texel, its origin on its own grid, its sides
    /// from 1 to [`MAX_INFO_SIDE`] and holding them exactly, each a finite number within its reach, and a flow scale
    /// that's a speed.
    pub fn validate(&self) -> Result<(), ZoneError> {
        let invalid = |problem: String| ZoneError::invalid("water mesh", problem);
        let (vertices, indices) = (self.vertices.len(), self.indices.len());
        if self.kind == super::ArchivedWaterKind::Ocean && (vertices, indices) != (0, 0) {
            return Err(invalid("the sea has no mesh, only its coast's info texture".to_owned()));
        }
        if vertices > MAX_VERTICES || indices % 3 != 0 || indices / 3 > MAX_TRIANGLES {
            return Err(invalid(format!(
                "{vertices} vertices and {indices} indices aren't whole triangles within its counts"
            )));
        }
        if let Some(index) =
            self.indices.iter().map(|index| index.to_native()).find(|&i| i as usize >= vertices)
        {
            return Err(invalid(format!("index {index} names no vertex of {vertices}")));
        }
        let native3 = |values: &rkyv::Archived<[f32; 3]>| values.each_ref().map(|value| value.to_native());
        let (min, max) = (native3(&self.bounds_min), native3(&self.bounds_max));
        check_position(min).and_then(|()| check_position(max)).map_err(invalid)?;
        if (0..3).any(|axis| min[axis] > max[axis]) {
            return Err(invalid("its bounds are inverted".to_owned()));
        }
        for (index, vertex) in self.vertices.iter().enumerate() {
            let position = native3(&vertex.position);
            let uv = vertex.uv.each_ref().map(|value| value.to_native());
            check_position(position).map_err(|problem| invalid(format!("vertex {index}: {problem}")))?;
            let inside = (0..3).all(|axis| min[axis] <= position[axis] && position[axis] <= max[axis]);
            if !inside || !uv.iter().all(|value| value.is_finite()) {
                return Err(invalid(format!("vertex {index} lies outside its bounds or has no UV")));
            }
        }
        self.info.validate().map_err(invalid)
    }

    /// How many triangles its mesh holds.
    #[must_use]
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

impl ArchivedInfoTexture {
    fn validate(&self) -> Result<(), String> {
        let texel = self.texel.to_native();
        let (width, height) = (self.width.to_native(), self.height.to_native());
        let power_of_two =
            texel.is_finite() && texel > 0.0 && texel <= MAX_COORDINATE && texel.to_bits() & 0x007f_ffff == 0;
        if !power_of_two {
            return Err(format!("its info texture's texel {texel} isn't a power of two metres"));
        }
        if !(1..=MAX_INFO_SIDE).contains(&width) || !(1..=MAX_INFO_SIDE).contains(&height) {
            return Err(format!(
                "its info texture's {width} × {height} isn't from 1 to {MAX_INFO_SIDE} a side"
            ));
        }
        if self.texels.len() != width as usize * height as usize {
            return Err(format!(
                "its info texture holds {} texels for {width} × {height}",
                self.texels.len()
            ));
        }
        let speed = super::MAX_RIVER_SPEED;
        let held = |values: [f32; 4]| {
            values.iter().zip([REACH, REACH, speed, speed]).all(|(value, reach)| value.abs() <= reach)
        };
        if let Some(at) = self.texels.iter().position(|&texel| !held(read(texel))) {
            return Err(format!("its info texture's texel {at} holds {:?}", read(self.texels[at])));
        }
        let origin = self.origin.each_ref().map(|value| value.to_native());
        check_position([origin[0], 0.0, origin[1]])?;
        // A texel's side is a power of two, so the division and the floor are exact.
        if origin.iter().any(|&value| (value / texel).floor() * texel != value) {
            return Err(format!("its info texture's origin {origin:?} isn't on its {texel} m grid"));
        }
        let flow_scale = self.flow_scale.to_native();
        if !(flow_scale.is_finite() && (0.0..=super::MAX_RIVER_SPEED).contains(&flow_scale)) {
            return Err(format!("its flow scale {flow_scale} isn't a current's speed"));
        }
        Ok(())
    }

    /// What the texel at `(i, j)`, along +X, then +Z, says ([`read`]).
    #[must_use]
    pub fn texel(&self, i: u32, j: u32) -> [f32; 4] {
        read(self.texels[(j * self.width.to_native() + i) as usize])
    }
}

/// The part a body's surface is among its zone's sub-assets: `water/<its ID in hex>`. Never changed: its ID is
/// derived from it.
#[must_use]
pub fn water_part(body: u64) -> String {
    format!("water/{body:016x}")
}
