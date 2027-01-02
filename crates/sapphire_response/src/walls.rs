//! What stands around in the figure. The pose is mostly out of it already, and where it isn't, flesh gives: bodies as thick as
//! the skin would be pushed out of a wall that the pose leans on, with nobody striking anybody. So as with two people
//! (`press`), what the pose has in a wall the bodies don't have: the capsule is thinner by it.
//!
//! **What's too deep for that** has the whole piece left out, until everybody is home or other ones are told. Nobody is thrown
//! out of a wall then, and nobody is held off it either.
//!
//! **A capsule that another person's body has made thinner is thinner for a wall too,** so it may go in by that much. And it has
//! one thickness all along, so what one end of it has in a wall the other end may have as well.

use sapphire_math::Vec3;
use sapphire_math::det::{quat_conjugate, quat_rotate};
use sapphire_physics::dynamics::{Figure, FigureError, GroundPiece};

use crate::MAX_GROUND;
use crate::press::{LEAST_RADIUS, Skin};

/// Into how many thirds a capsule is cut to find where it's deepest: to a tenth of a millimetre on a metre.
const CUTS: usize = 24;

/// The ground that the figure has.
#[derive(Debug)]
pub(crate) struct Walls {
    /// What there is of it, as it was told last, and which of it is left out, a bit each.
    told: Vec<GroundPiece>,
    out: u32,
    /// Whether the figure has other pieces than these.
    is_new: bool,
}

const _: () = assert!(MAX_GROUND <= u32::BITS as usize);

impl Walls {
    pub fn new() -> Self {
        Self { told: Vec::with_capacity(MAX_GROUND), out: 0, is_new: false }
    }

    /// Nobody has bodies any more, so nothing is in anything.
    pub fn forget(&mut self) {
        self.is_new |= self.out != 0;
        self.out = 0;
    }

    /// Takes what stands around in this tick.
    pub fn hear(&mut self, pieces: &[GroundPiece]) {
        let pieces = &pieces[..pieces.len().min(MAX_GROUND)];
        if self.told != pieces {
            self.told.clear();
            self.told.extend_from_slice(pieces);
            (self.out, self.is_new) = (0, true);
        }
    }

    /// How much thinner `skin` has to be to be out of all of them. Whatever it's too deep in is left out.
    pub fn over(&mut self, skin: &Skin) -> f32 {
        let mut most = 0.0_f32;
        for (place, piece) in self.told.iter().enumerate() {
            if self.out >> place & 1 != 0 {
                continue;
            }
            let over = depth(skin, piece);
            if skin.thinnest() - over < LEAST_RADIUS {
                self.out |= 1 << place;
                self.is_new = true;
            } else {
                most = most.max(over);
            }
        }
        most
    }

    pub fn are_none(&self) -> bool {
        self.told.is_empty()
    }

    /// How deep `skin` is in any of them, also in what's left out.
    pub fn deepest(&self, skin: &Skin) -> f32 {
        self.told.iter().map(|piece| depth(skin, piece)).fold(0.0, f32::max)
    }

    /// Tells the figure, if it has others.
    pub fn tell(&mut self, figure: &mut Figure) -> Result<(), FigureError> {
        if !self.is_new {
            return Ok(());
        }
        self.is_new = false;
        let Self { told, out, .. } = self;
        let there = told.iter().enumerate().filter(|(place, _)| *out >> place & 1 == 0);
        figure.set_ground(there.map(|(_, piece)| *piece))
    }
}

/// How deep `skin` is in a piece, in metres, and 0 or less where it isn't in it.
fn depth(skin: &Skin, piece: &GroundPiece) -> f32 {
    if skin.reach - outside(piece, skin.middle) <= 0.0 {
        return 0.0;
    }
    let [(a, thick), (b, other)] = skin.ends();
    let deep = |share: f32| thick + (other - thick) * share - outside(piece, a.lerp(b, share));
    // All of these are convex and the capsule thickens evenly, so there's one deepest place and no other.
    let [mut low, mut high] = [0.0, 1.0];
    for _ in 0..CUTS {
        let third = (high - low) / 3.0;
        if deep(low + third) < deep(high - third) { low += third } else { high -= third }
    }
    deep(0.0).max(deep(1.0)).max(deep(0.5 * (low + high)))
}

/// How far `point` is outside of a piece, below 0 inside of it.
fn outside(piece: &GroundPiece, point: Vec3) -> f32 {
    match *piece {
        GroundPiece::Plane { normal, offset } => normal.dot(point) - offset,
        GroundPiece::Sphere { center, radius } => point.distance(center) - radius,
        GroundPiece::Capsule { a, b, radius } => {
            let axis = b - a;
            let length = axis.length_squared();
            let share = if length > 0.0 { ((point - a).dot(axis) / length).clamp(0.0, 1.0) } else { 0.0 };
            point.distance(a + axis * share) - radius
        }
        GroundPiece::Box { center, rotation, half_extents } => {
            let own = quat_rotate(quat_conjugate(rotation), point - center).abs() - half_extents;
            own.max(Vec3::ZERO).length() + own.max_element().min(0.0)
        }
        // It's only solid from its front, and nothing says how deep behind.
        GroundPiece::Triangle { .. } => f32::INFINITY,
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::Quat;
    use sapphire_math::det::quat_from_rotation_z;
    use sapphire_physics::dynamics::{Ball, PartState};

    use super::*;

    /// 40 cm upright, its middle `x` along, of these radii below and above.
    fn upright(x: f32, radii: [f32; 2]) -> Skin {
        let ball = |y: f32, radius| Ball { center: Vec3::Y * y, radius };
        let at = PartState { position: Vec3::X * x, ..PartState::default() };
        Skin::new([0, 0], &[ball(-0.2, radii[0]), ball(0.2, radii[1])], &at, 0.0, true)
    }

    fn wall(half: Vec3, rotation: Quat) -> GroundPiece {
        GroundPiece::Box { center: Vec3::ZERO, rotation, half_extents: half }
    }

    #[test]
    fn it_finds_the_deepest_place() {
        let near = |is: f32, is_to_be: f32| assert!((is - is_to_be).abs() < 2e-4, "{is}, not {is_to_be}");
        let slab = wall(Vec3::new(0.5, 1.0, 1.0), Quat::IDENTITY);
        near(depth(&upright(0.57, [0.1; 2]), &slab), 0.03);
        near(depth(&upright(0.57, [0.1, 0.05]), &slab), 0.03);
        near(depth(&upright(0.45, [0.1; 2]), &slab), 0.15);
        assert!(
            depth(&upright(0.61, [0.1; 2]), &slab) <= 0.0 && depth(&upright(9.0, [0.1; 2]), &slab) <= 0.0
        );
        // A ridge that meets it between its ends, where a box stands on its edge.
        let turned = wall(Vec3::new(0.5, 0.5, 1.0), quat_from_rotation_z(std::f32::consts::FRAC_PI_4));
        near(depth(&upright(0.75, [0.1; 2]), &turned), 0.1 - (0.75 - 0.5_f32.sqrt()));
        near(depth(&upright(0.27, [0.1; 2]), &GroundPiece::Sphere { center: Vec3::ZERO, radius: 0.2 }), 0.03);
        let beam = GroundPiece::Capsule { a: Vec3::NEG_Z, b: Vec3::Z, radius: 0.2 };
        near(depth(&upright(0.27, [0.1; 2]), &beam), 0.03);
        near(depth(&upright(0.27, [0.1; 2]), &GroundPiece::Plane { normal: Vec3::X, offset: 0.2 }), 0.03);
    }

    /// Somebody too deep in one is thinner for the other alone. That one is back once everybody was home, and with other ones.
    #[test]
    fn what_somebody_is_too_deep_in_is_left_out() {
        let slab = |x: f32| GroundPiece::Plane { normal: Vec3::X, offset: x };
        let (shallow, deep) = (slab(-0.08), slab(0.05));
        let mut walls = Walls::new();
        walls.hear(&[deep, shallow]);
        let skin = upright(0.0, [0.1; 2]);
        for _ in 0..2 {
            assert!((walls.over(&skin) - 0.02).abs() < 1e-5);
            assert_eq!(walls.out, 1);
        }
        walls.is_new = false;
        walls.over(&skin);
        assert!(!walls.is_new, "it was left out already");
        walls.hear(&[deep, shallow]);
        assert!(walls.out == 1 && !walls.is_new, "the same ones are no news");
        walls.forget();
        assert!(walls.out == 0 && walls.is_new);
        walls.over(&skin);
        walls.hear(&[shallow]);
        assert!(walls.out == 0 && walls.is_new);
    }
}
