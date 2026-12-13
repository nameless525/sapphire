//! The water's rest surface about the camera (M6 H6b): each of the zone's bodies' shapes, as the swim and the water
//! twin read them (`WaterTwin::column`, W2's shapes: a lake's outline, a river's stretches, the sea everywhere at its
//! height), laid into one map the renderer's precipitation reads (`FramePacket::precipitation`), in the world's
//! space and the shelter's encoding, so a drop ends where it meets the water as it ends under a roof.
//!
//! - **The window:** [`SIDE`] texels a side, [`TEXELS_PER_METRE`] to a metre, its corner snapped to [`STEP`] metres
//!   about the eye, so every drop of any kind's box (half widths to 16 m, curl and flutter a few metres more) lies at
//!   least [`MARGIN`] metres inside it; laid again only when the eye crosses a step, the stand moves or the bodies'
//!   shapes change. Each texel holds the rest surface at its centre, open where no body lies there.
//! - **Rest, not drawn:** a moving surface's waves aren't summed; drops end at its rest height, up to its waves'
//!   amplitude off the drawn surface (a storm sea's crest a drop's streak may pass into, its trough one may stop
//!   above), which a streak a few tens of centimetres long, faint over a storm's grey sea, doesn't show.
//! - **Pays nothing without water:** a zone with no body, or a window over none, lays no map, and the renderer reads
//!   everywhere open; the precipitation's pipelines read the map at all only where a load declared water.

use std::sync::Arc;

use sapphire_math::Vec3;
use sapphire_render::ShelterMap;
use sapphire_render::precipitation::{SHELTER_OPEN, encode_height};

use crate::water::WaterTwin;

/// Texels a side of the window.
const SIDE: u32 = 64;
/// Texels to a metre: the phones' shelter's, which is fine enough for a shore whose ground meets the water.
const TEXELS_PER_METRE: f32 = 1.0;
/// Metres the window's corner snaps to: the eye moving within a step lays nothing.
const STEP: f32 = 8.0;
/// The least the eye's column lies inside the window's edge, metres: half the window less a step.
const MARGIN: f32 = SIDE as f32 / TEXELS_PER_METRE / 2.0 - STEP;

/// The widest a drop may stray from the eye across the ground, metres: dust's box's half width (16 m), its curl at a
/// gale's turbulence (2.4 m) and a flake's flutter, with a metre to spare. The window must reach past it.
const FARTHEST_DROP: f32 = 20.0;
const _: () = assert!(MARGIN >= FARTHEST_DROP);

/// What was laid last: the window's corner in steps, the stand's bits, and the bodies it was laid from.
type Laid = ([i32; 2], [u32; 3], WaterTwin);

/// The water about the camera. See the [module docs](self).
#[derive(Default)]
pub(super) struct WaterWindow {
    laid: Option<Laid>,
    map: Option<Arc<ShelterMap>>,
}

impl WaterWindow {
    /// The map as last laid, if any of its texels holds water.
    pub(super) fn map(&self) -> Option<&Arc<ShelterMap>> {
        self.map.as_ref()
    }

    /// Lays nothing: a scene with no water, or one whose rain and snow are off.
    pub(super) fn clear(&mut self) {
        self.laid = None;
        self.map = None;
    }

    /// Follows the eye at `eye` (in the world) over `twin`'s bodies, the zone's origin standing at `-stand` in the
    /// world.
    pub(super) fn follow(&mut self, twin: &WaterTwin, eye: Vec3, stand: Vec3) {
        if twin.bodies().is_empty() {
            self.clear();
            return;
        }
        let half = SIDE as f32 / TEXELS_PER_METRE / 2.0;
        let corner = [((eye.x - half) / STEP).floor() as i32, ((eye.z - half) / STEP).floor() as i32];
        let stand_bits = stand.to_array().map(f32::to_bits);
        if let Some((held_corner, held_stand, held_twin)) = &self.laid
            && *held_corner == corner
            && *held_stand == stand_bits
            && held_twin.same_shapes(twin)
        {
            return;
        }
        self.laid = Some((corner, stand_bits, twin.clone()));
        let origin = [corner[0] as f32 * STEP, corner[1] as f32 * STEP];
        let mut map = ShelterMap::open(origin, TEXELS_PER_METRE, SIDE);
        let texel = 1.0 / TEXELS_PER_METRE;
        // The bodies whose bounds meet the window, in the twin's order (the first holding a column answers, seas
        // last, as `WaterTwin::column` reads them), each with its bounds, taken once a laying: a texel asks only
        // the bodies whose bounds hold it, so a zone's far bodies and long outlines cost the laying nothing.
        let side = SIDE as f32 * texel;
        let (low, high) = (
            [origin[0] + stand.x, origin[1] + stand.z],
            [origin[0] + side + stand.x, origin[1] + side + stand.z],
        );
        let near: Vec<_> = twin
            .bodies()
            .iter()
            .map(|body| (&body.shape, body.shape.bounds()))
            .filter(|(_, (min, max))| {
                min[0] <= high[0] && low[0] <= max[0] && min[1] <= high[1] && low[1] <= max[1]
            })
            .collect();
        if !near.is_empty() {
            for (index, out) in map.heights.iter_mut().enumerate() {
                let (column, row) = (index as u32 % SIDE, index as u32 / SIDE);
                // The zone's place is the world's and its stand; its heights less the stand's in the world.
                let x = origin[0] + (column as f32 + 0.5) * texel + stand.x;
                let z = origin[1] + (row as f32 + 0.5) * texel + stand.z;
                let holds = |(min, max): &([f32; 2], [f32; 2])| {
                    min[0] <= x && x <= max[0] && min[1] <= z && z <= max[1]
                };
                let rest =
                    near.iter().filter(|(_, bounds)| holds(bounds)).find_map(|(shape, _)| shape.column(x, z));
                if let Some((rest, _)) = rest {
                    *out = encode_height(rest - stand.y);
                }
            }
        }
        self.map = map.heights.iter().any(|&texel| texel != SHELTER_OPEN).then(|| Arc::new(map));
    }
}

#[cfg(test)]
mod tests {
    use sapphire_zone::water::WaterShape;

    use super::*;
    use crate::water::{TwinBody, UnderLook};

    fn twin(shapes: Vec<WaterShape>) -> WaterTwin {
        let bodies: Vec<_> = shapes
            .into_iter()
            .map(|shape| TwinBody {
                shape,
                storm: Default::default(),
                coast: None,
                under: UnderLook::default(),
                frozen: false,
            })
            .collect();
        WaterTwin::default().with_bodies(bodies)
    }

    /// A 10 m square pond at 2 m, from (0, 0) to (10, 10).
    fn pond() -> WaterShape {
        WaterShape::Lake { outline: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], height: 2.0 }
    }

    #[test]
    fn it_lays_each_bodys_rest_surface_about_the_eye_and_open_ground_beside_it() {
        let mut window = WaterWindow::default();
        window.follow(&twin(vec![pond()]), Vec3::new(5.0, 1.7, 5.0), Vec3::ZERO);
        let map = Arc::clone(window.map().expect("the pond is in the window"));
        assert_eq!((map.size, map.texels_per_meter), (SIDE, TEXELS_PER_METRE));
        // The corner snaps to the step at or below half the window from the eye.
        assert_eq!(map.origin, [-32.0, -32.0]);
        let read = map.height_at(5.5, 5.5).expect("water");
        assert!((2.0..2.0 + 1.0 / 32.0).contains(&read), "{read}");
        assert_eq!(map.height_at(-0.5, 5.5), None, "the shore");
        assert_eq!(map.height_at(10.5, 5.5), None);
        // The eye moved within the step: the same map, shared.
        window.follow(&twin(vec![pond()]), Vec3::new(6.9, 1.7, 1.0), Vec3::ZERO);
        assert!(Arc::ptr_eq(window.map().expect("in"), &map), "not laid again");
        // Past it: laid again, the eye still past the margin inside its edges.
        window.follow(&twin(vec![pond()]), Vec3::new(13.0, 1.7, 5.0), Vec3::ZERO);
        let moved = window.map().expect("in");
        assert!(!Arc::ptr_eq(moved, &map));
        assert_eq!(moved.origin, [-24.0, -32.0]);
        assert!(13.0 - moved.origin[0] >= MARGIN && moved.origin[0] + SIDE as f32 - 13.0 >= MARGIN);
    }

    #[test]
    fn the_sea_lies_under_every_texel_and_a_lake_over_it_answers_first() {
        let sea = WaterShape::Ocean { height: 0.0 };
        let mut window = WaterWindow::default();
        window.follow(&twin(vec![sea, pond()]), Vec3::new(5.0, 1.7, 5.0), Vec3::ZERO);
        let map = window.map().expect("in");
        assert!(map.heights.iter().all(|&texel| texel != SHELTER_OPEN), "the sea everywhere");
        assert_eq!(map.height_at(-20.0, 20.0), Some(0.0));
        assert!(map.height_at(5.5, 5.5).is_some_and(|height| height >= 2.0), "the pond over the sea");
    }

    #[test]
    fn no_body_in_the_window_lays_no_map_and_a_stand_moves_it() {
        let mut window = WaterWindow::default();
        window.follow(&twin(vec![pond()]), Vec3::new(500.0, 1.7, 500.0), Vec3::ZERO);
        assert!(window.map().is_none(), "no water about the eye: open everywhere");
        window.follow(&twin(Vec::new()), Vec3::new(5.0, 1.7, 5.0), Vec3::ZERO);
        assert!(window.map().is_none(), "a zone without water");
        // A zone standing 20 m along x and 1 m up: its pond lies at x -20 to -10 in the world, 1 m up.
        window.follow(&twin(vec![pond()]), Vec3::new(-15.0, 1.7, 5.0), Vec3::new(20.0, 1.0, 0.0));
        let map = window.map().expect("in");
        assert!(map.height_at(-14.5, 5.5).is_some_and(|height| (1.0..1.04).contains(&height)));
        assert_eq!(map.height_at(5.5, 5.5), None);
    }

    #[test]
    fn new_shapes_lay_it_again() {
        let mut window = WaterWindow::default();
        window.follow(&twin(vec![pond()]), Vec3::new(5.0, 1.7, 5.0), Vec3::ZERO);
        let before = Arc::clone(window.map().expect("in"));
        let raised = WaterShape::Lake {
            outline: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            height: 3.0,
        };
        window.follow(&twin(vec![raised]), Vec3::new(5.0, 1.7, 5.0), Vec3::ZERO);
        let after = window.map().expect("in");
        assert!(!Arc::ptr_eq(after, &before));
        assert!(after.height_at(5.5, 5.5).is_some_and(|height| height >= 3.0));
    }
}
