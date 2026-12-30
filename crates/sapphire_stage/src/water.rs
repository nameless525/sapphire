//! The water's waves on the CPU (M6 H1a): the twin of what the renderer's water shader draws, for what
//! reads the surface where it is drawn (the swim's bob, M6 H5's floaters).
//!
//! - **The same waves, the same sum:** each body's storm waves come from its water material's cooked block
//!   (`WaterParams::waves`, what the renderer uploads), and every sample scales them by the frame's sea share
//!   and the tier's wave count with [`SeaState::waves`], as the renderer does before each upload; then
//!   [`ResolvedWaves::height`] sums them, operation for operation the shader's `waves.wgsl`. A body that
//!   names no material is flat, as it draws.
//! - **The zone's own bodies:** each is its volume's shape, W2's, which the swim reads too, from the zone's bytes
//!   (`Content::water_bodies`), so a body is there whether its surface draws, failed to upload or was freed; where
//!   two overlap, the readers given no eye height ([`WaterTwin::height`], [`WaterTwin::surface`],
//!   [`WaterTwin::column`], [`WaterTwin::open_water`]) take the first in the zone's order, a sea (M6 H1b) after
//!   every other body wherever it is listed, as the swim keeps a swimmer in a lake over the sea's column; while
//!   [`WaterTwin::under`] takes the highest surface over the eye, as the simulation does (after M6 Z3's review), a sea
//!   after the others only on a tie, so a lake in a basin under the sea's level with no floor between reads as the sea
//!   to the camera and as the lake to the rest. So an aqueduct listed over a lake gives a wader and a floater under it
//!   the aqueduct's water, and a frozen pond listed before a lake it overlaps keeps marks off the lake there: no
//!   shipped zone has any of these. A river's fall is W2b's (after M6 Z3's review): over its foot's level only its
//!   sheet holds water, so a column over it ([`WaterTwin::column`]) is its foot's, the plunge pool standing on its
//!   floor under the sheet and behind it, which floaters and waders ride.
//! - **The sea's count (M6 H1b):** a sea sums the tier's count where its grid draws waves and none where the
//!   tier's sea lies flat (`OceanSettings::waves`, Mobile-Low's), so a swimmer never bobs on a flat sea.
//!   It doesn't fade the waves with distance as the grid does (whole to `cells / 16` wavelengths from the eye,
//!   none past twice that): near the eye they agree; a far floater (H5) reads waves the drawn sea has faded.
//! - **The sea's coast (M6 H2):** where the tier draws it (its sea moving, `OceanSettings::shore` on), a sea with
//!   its coast's info texture adds its breakers and swash as its grid does, reading the same texels
//!   ([`ResolvedWaves::height_at_coast`]), so a swimmer bobs on a breaker as it's drawn; open water sums as
//!   before, byte for byte. Like the waves, it doesn't fade with distance as the grid does.
//! - **Ice** (M6 V6, after M6 Z3's review): a frozen body draws as flat ice, so the twin reads it flat: no waves, no
//!   coast and no current, its rest surface the eye is under only beneath it ([`TwinBody::frozen`]); nothing rings or
//!   splashes on it ([`WaterTwin::open_water`]).
//! - **One clock:** the caller passes the time, which is the shaders' `frame.time.x`: the scene's `WorldClock`
//!   presented at the frame's alpha (`FramePacket::time_seconds`), wrapped by `shader_time`.
//! - **Shared state:** the share, the tier's count and the evaluations live behind one `Arc`, so a copy handed
//!   to the arena follows the scene's frame without being handed again. Its bodies change only with the zone's
//!   water ([`WaterTwin::same_bodies`] says when to hand a new one).
//! - **Under water** (M6 W4, [`WaterTwin::under`]): the body whose water holds the eye by the simulation's rule
//!   (`WaterVolumes::at`, after M6 Z3's review), and its surface there with the frame's waves, so a crest crossing the
//!   lens counts, while the eye stands under it or within the near plane's reach over it; the scene hands it to the
//!   renderer as `FramePacket::underwater`, whose fog draws the water around the camera. Over a river's fall the eye is
//!   in its sheet, in no water behind the curtain, or at or under its foot's level in the pool; where bodies overlap,
//!   the highest surface over the eye answers first, past one whose floor stands over the eye or whose surface lies
//!   under ground, by the rays of the scene's ground ([`GroundFloor`]). A body's look from inside is its material's
//!   ([`UnderLook`]), and whether it's ice, under which the renderer takes no dive pass and the picture doesn't wobble
//!   (after M6 Z3's review). With no ground on the stage (a capture's walk) it reads the bodies' shapes alone: a camera
//!   in a cellar under a lake's column would read as in the lake, and a sea covers every column, so ground lower than a
//!   zone's sea away from its coast would read as under it. No zone has either: the nature zone's sea lies under every
//!   low but the coast's.
//! - **Presentation only:** nothing the simulation steps reads it, so no checksum moves.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use sapphire_assets::material::{WaterMaterial, WaterParams};
use sapphire_ground::Ground;
use sapphire_look::water::{MAX_WAVES, ResolvedWaves, SeaState, ShoreMap, ShoreTrain};
use sapphire_math::{Vec2, Vec3};
use sapphire_zone::water::{FLOOR_REACH, Floor, MAX_BODIES, WaterColumn, WaterShape};

/// A water body as the twin reads it: its shape, W2's, which the swim reads too (the zone's own volume), its
/// waves at a storm's share, a sea's coast's info texture (M6 H2), none for a lake or a river, and its look from
/// inside (M6 W4).
#[derive(Clone, Debug, PartialEq)]
pub struct TwinBody {
    pub shape: WaterShape,
    pub storm: ResolvedWaves,
    pub coast: Option<Arc<ShoreMap>>,
    pub under: UnderLook,
    /// Its surface is frozen, as its volume in the zone's simulation is (M6 V6): it draws as flat ice with no waves,
    /// so the twin sums none of its material's, nor a coast's, carries no current over it, and holds the eye under
    /// it only beneath its surface, never within [`UNDER_REACH`] over the ice (after M6 Z3's review).
    pub frozen: bool,
}

/// How many of a body's clear depths a camera inside it sees through before the water hides what's there (M6 W4):
/// from above, its alpha is whole at its clear depth, down to the bed and back, painted; from inside, the reference
/// games' swims see far further through the same water.
pub const UNDER_CLEAR_DEPTHS: f32 = 8.0;

/// The share of the light left at [`UNDER_CLEAR_DEPTHS`] clear depths: −ln of it is the optical depth there.
const UNDER_HIDDEN: f32 = 2.995_732; // −ln 0.05

/// How far over a body's surface the eye may stand and still be under water's reach (M6 W4), metres: past the
/// farthest corner of any near plane the engine builds (the orbit camera's lies 0.07 m from the eye), so the
/// renderer, which knows the near plane, settles each frame's waterline; past this the frame is out of the water.
pub const UNDER_REACH: f32 = 0.5;

/// How far from its material's deep band towards its middle one a water's colour from inside is (M6 H8a): the deep
/// band is what hides a bed seen from above, and the light scattered round a diver is brighter and greener.
pub const UNDER_MIDDLE: f32 = 0.8;

/// A water body's look from inside (M6 W4): its material's, so no document names it twice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnderLook {
    /// Its colour, linear, as light scattered in it: between the material's middle band and its deep one
    /// ([`UNDER_MIDDLE`], M6 H8a).
    pub tint: Vec3,
    /// How fast it thickens with distance, extinction per metre: whole at [`UNDER_CLEAR_DEPTHS`] of its
    /// material's clear depths, but for 5% of the light.
    pub density: f32,
}

impl UnderLook {
    /// The look of a body drawn with `params`, its material's block.
    #[must_use]
    pub fn of(params: &WaterParams) -> Self {
        let band = |[r, g, b, _]: [f32; 4]| Vec3::new(r, g, b);
        let reach = UNDER_CLEAR_DEPTHS * params.depths[0].max(0.01);
        Self {
            tint: band(params.deep).lerp(band(params.middle), UNDER_MIDDLE),
            density: UNDER_HIDDEN / reach,
        }
    }
}

impl Default for UnderLook {
    /// The renderer's own water's, which a body naming no material draws with.
    fn default() -> Self {
        Self::of(&WaterMaterial::default().gpu_params(&[]))
    }
}

/// The water the eye is in ([`WaterTwin::under`], M6 W4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnderSample {
    /// The surface over the eye's column at the time asked, its waves included, metres in the zone.
    pub surface_y: f32,
    pub look: UnderLook,
    /// It's a frozen body's (M6 V6): the eye is under ice, where no sun's caustics reach (after M6 Z3's review).
    pub frozen: bool,
}

/// The scene's ground as the twin's floor (after M6 Z3's review), asked with the simulation's rays
/// ([`Ground::floor_below`] and [`Ground::ground_over`]). An empty one has no floor under any surface and no ground
/// over one.
#[derive(Clone, Copy, Debug)]
pub struct GroundFloor<'a>(pub &'a Ground);

impl Floor for GroundFloor<'_> {
    fn below(&self, x: f32, from_y: f32, z: f32, reach: f32) -> Option<f32> {
        self.0.floor_below(Vec3::new(x, from_y, z), reach)
    }

    fn ground_over(&self, x: f32, y: f32, z: f32, reach: f32) -> bool {
        self.0.ground_over(Vec3::new(x, y, z), reach)
    }
}

/// The water at a point as the twin answers it (M6 H5's floaters): the surface's height over its rest and its slope
/// there, rise per metre along world X and Z.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TwinSurface {
    pub height: f32,
    pub slope: Vec2,
}

/// What a twin's copies share: the frame's sea share and the tier's count, as the renderer draws with them, and
/// the evaluations since the frame's stats last took them.
#[derive(Debug)]
struct TwinState {
    /// The share's bits.
    share: AtomicU32,
    limit: AtomicU32,
    /// The sea's count (M6 H1b): the tier's, or 0 where its sea lies flat.
    sea_limit: AtomicU32,
    /// Whether the tier draws the sea's coast (M6 H2): its sea moving, with its coast on.
    coast: AtomicBool,
    evaluations: AtomicU32,
}

type BodyBounds = ([f32; 2], [f32; 2]);

/// The surface's waves on the CPU, for the zone on stage's water bodies. Cloning shares its state.
#[derive(Clone, Debug)]
pub struct WaterTwin {
    bodies: Arc<[TwinBody]>,
    bounds: Arc<[BodyBounds]>,
    state: Arc<TwinState>,
}

impl Default for WaterTwin {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl WaterTwin {
    /// A twin over `bodies`, calm (share 0) with every wave a tier can draw until told otherwise. Seas go after
    /// every other body, each kind in the order given.
    #[must_use]
    pub fn new(bodies: impl Into<Arc<[TwinBody]>>) -> Self {
        let state = TwinState {
            share: AtomicU32::new(0.0_f32.to_bits()),
            limit: AtomicU32::new(MAX_WAVES as u32),
            sea_limit: AtomicU32::new(MAX_WAVES as u32),
            coast: AtomicBool::new(true),
            evaluations: AtomicU32::new(0),
        };
        Self::over(bodies.into(), Arc::new(state))
    }

    /// The same bodies over again with this twin's state, for a zone's water that changed.
    #[must_use]
    pub fn with_bodies(&self, bodies: impl Into<Arc<[TwinBody]>>) -> Self {
        Self::over(bodies.into(), Arc::clone(&self.state))
    }

    fn over(bodies: Arc<[TwinBody]>, state: Arc<TwinState>) -> Self {
        let bodies = seas_last(bodies);
        let bounds = bodies.iter().map(|body| body.shape.bounds()).collect();
        Self { bodies, bounds, state }
    }

    pub(crate) fn bounded_bodies(&self) -> impl Iterator<Item = (&TwinBody, BodyBounds)> {
        self.bodies.iter().zip(self.bounds.iter().copied())
    }

    /// Reject distant samples without visiting a lake's outline or a river's points.
    fn columns(&self, ground: Vec2, limit: usize) -> impl Iterator<Item = (&TwinBody, WaterColumn)> {
        self.bounded_bodies().take(limit).filter_map(move |(body, (min, max))| {
            let (x, z) = (ground.x, ground.y);
            if !(min[0] <= x && x <= max[0] && min[1] <= z && z <= max[1]) {
                return None;
            }
            Some((body, body.shape.water_column_in_bounds(x, z)?))
        })
    }

    fn first_column(&self, ground: Vec2) -> Option<(&TwinBody, WaterColumn)> {
        self.columns(ground, self.bodies.len()).next()
    }

    /// Whether `other` samples the same bodies (a copy of this twin, or one made [`Self::with_bodies`] the same).
    #[must_use]
    pub fn same_bodies(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.bodies, &other.bodies) && Arc::ptr_eq(&self.state, &other.state)
    }

    /// Whether `other`'s bodies have this twin's shapes, in the same order, each frozen or not alike: all a
    /// [`Self::column`] reads, so a twin made anew for a water material or a coast map, its shapes kept, rests and
    /// flows the same (M6 H5b; ice carries nothing, after M6 Z3's review).
    #[must_use]
    pub fn same_shapes(&self, other: &Self) -> bool {
        self.bodies.len() == other.bodies.len()
            && self
                .bodies
                .iter()
                .zip(other.bodies.iter())
                .all(|(a, b)| a.shape == b.shape && a.frozen == b.frozen)
    }

    #[must_use]
    pub fn bodies(&self) -> &[TwinBody] {
        &self.bodies
    }

    /// Sets the frame's sea share (0 calm to 1 a storm's), the tier's wave count and the sea's (M6 H1b: 0 where
    /// the tier's sea lies flat), for every copy.
    pub fn follow(&self, share: f32, limit: usize, sea_limit: usize) {
        self.state.share.store(share.to_bits(), Ordering::Relaxed);
        self.state.limit.store(limit.min(MAX_WAVES) as u32, Ordering::Relaxed);
        self.state.sea_limit.store(sea_limit.min(MAX_WAVES) as u32, Ordering::Relaxed);
    }

    #[must_use]
    pub fn share(&self) -> f32 {
        f32::from_bits(self.state.share.load(Ordering::Relaxed))
    }

    #[must_use]
    pub fn limit(&self) -> usize {
        self.state.limit.load(Ordering::Relaxed) as usize
    }

    /// The sea's wave count (M6 H1b).
    #[must_use]
    pub fn sea_limit(&self) -> usize {
        self.state.sea_limit.load(Ordering::Relaxed) as usize
    }

    /// Sets whether the tier draws the sea's coast (M6 H2, [`coast_drawn`]), for every copy.
    pub fn follow_coast(&self, drawn: bool) {
        self.state.coast.store(drawn, Ordering::Relaxed);
    }

    /// Whether the twin reads a sea's coast (M6 H2).
    #[must_use]
    pub fn coast(&self) -> bool {
        self.state.coast.load(Ordering::Relaxed)
    }

    /// `body`'s coast and breakers as this frame draws them, if it's a sea with a coast the tier draws.
    fn coast_of<'a>(&self, body: &'a TwinBody) -> Option<(&'a ShoreMap, ShoreTrain)> {
        let map = body.coast.as_deref().filter(|_| self.coast() && is_sea(&body.shape) && !body.frozen)?;
        Some((map, SeaState { storm: body.storm, share: self.share() }.shore()))
    }

    /// `body`'s waves as this frame draws them: a sea's at the sea's count, none on ice.
    fn waves(&self, body: &TwinBody) -> ResolvedWaves {
        if body.frozen {
            return ResolvedWaves::default();
        }
        let limit = if is_sea(&body.shape) { self.sea_limit() } else { self.limit() };
        SeaState { storm: body.storm, share: self.share() }.waves(limit)
    }

    /// The surface's height over its rest at `x`, `z` (metres, in the world) at `seconds` on the shaders' clock:
    /// the first body whose shape holds the point, flat where none does. One evaluation.
    #[must_use]
    pub fn height(&self, x: f32, z: f32, seconds: f32) -> f32 {
        let ground = Vec2::new(x, z);
        let Some((body, _)) = self.first_column(ground) else { return 0.0 };
        self.state.evaluations.fetch_add(1, Ordering::Relaxed);
        self.rise(body, ground, seconds)
    }

    /// `body`'s surface over its rest at `ground` at `seconds`, as this frame draws it: a sea's coast's breakers
    /// and swash where the tier draws them (M6 H2), its waves elsewhere. Counts no evaluation: [`Self::height`]
    /// counts its own, and [`Self::under`] is the camera's.
    fn rise(&self, body: &TwinBody, ground: Vec2, seconds: f32) -> f32 {
        match self.coast_of(body) {
            Some(coast) => self.waves(body).height_at_coast(coast, ground, seconds),
            None => self.waves(body).height(ground, seconds),
        }
    }

    /// The water the eye at `eye` (the zone's space) is in at `seconds` on the shaders' clock (M6 W4), by the
    /// simulation's rule (`WaterVolumes::at`, after M6 Z3's review), each body's surface with its waves there and with
    /// [`UNDER_REACH`] over it:
    /// - over a river's fall (M6 W2b), at or under its foot's level the eye is in the river at its foot's surface
    ///   (the plunge pool, behind the curtain as past it); over that, within the sheet it is in the river at the
    ///   sheet's surface, and behind the curtain in no water but within the reach over the pool;
    /// - under ice ([`TwinBody::frozen`]), only beneath its flat surface;
    /// - where bodies overlap, the highest rest surface over the eye first, the twin's order on a tie, and the first
    ///   whose floor (a ray down `floor` from its rest surface) doesn't stand over the eye and whose rest surface
    ///   isn't under ground (a ray up) answers.
    ///
    /// The camera's own: not among [`WaterTwinStats::evaluations`], which count what animation and presentation ask
    /// of the surface. Allocates nothing.
    #[must_use]
    pub fn under(&self, eye: Vec3, seconds: f32, floor: impl Floor) -> Option<UnderSample> {
        let ground = Vec2::new(eye.x, eye.z);
        // The bodies whose water holds the eye, highest rest surface first, each with that and its surface with the
        // frame's waves: a zone holds at most `MAX_BODIES`.
        let mut over: [Option<(f32, f32, &TwinBody)>; MAX_BODIES] = [None; MAX_BODIES];
        let mut count = 0;
        for (body, WaterColumn { surface_y, sheet, .. }) in self.columns(ground, MAX_BODIES) {
            // Nothing reaches through ice from over it.
            let reach = if body.frozen { 0.0 } else { UNDER_REACH };
            // Over the most its surface rises and the reach (the sheet's top is the column's highest water): no
            // wave to sum.
            if eye.y > surface_y + self.most_rise(body) + reach {
                continue;
            }
            let rise = self.rise(body, ground, seconds);
            // Over a fall: under the foot's surface, the pool; in the sheet, the sheet; under the reach over the pool
            // (behind the curtain), the pool; else the dry air behind the curtain.
            let rest = match sheet {
                Some(fall) if eye.y <= fall.foot_y + rise => fall.foot_y,
                Some(fall) if eye.y >= surface_y - fall.reach => surface_y,
                Some(fall) if eye.y <= fall.foot_y + rise + reach => fall.foot_y,
                Some(_) => continue,
                None => surface_y,
            };
            // Not under its surface's reach, or not a point at all.
            if eye.y.is_nan() || eye.y > rest + rise + reach {
                continue;
            }
            // After every one at or over it, so a tie keeps the twin's order.
            let mut at = count;
            while at > 0 && over[at - 1].is_some_and(|(higher, ..)| higher < rest) {
                over[at] = over[at - 1];
                at -= 1;
            }
            over[at] = Some((rest, rest + rise, body));
            count += 1;
        }
        over[..count].iter().flatten().find_map(|&(rest, surface_y, body)| {
            let floored = floor.below(eye.x, rest, eye.z, FLOOR_REACH).is_some_and(|floor| eye.y < floor);
            let buried = !floored && floor.ground_over(eye.x, rest, eye.z, FLOOR_REACH);
            (!floored && !buried).then_some(UnderSample { surface_y, look: body.under, frozen: body.frozen })
        })
    }

    /// The surface at `x`, `z` (metres, in the world) at `seconds` on the shaders' clock (M6 H5): its height, as
    /// [`Self::height`] answers it, and its slope there, a sea's coast's breakers and swash where the tier draws them
    /// as `height` reads them; `None` where no body's shape holds the point. One evaluation.
    #[must_use]
    pub fn surface(&self, x: f32, z: f32, seconds: f32) -> Option<TwinSurface> {
        let ground = Vec2::new(x, z);
        let (body, _) = self.first_column(ground)?;
        self.state.evaluations.fetch_add(1, Ordering::Relaxed);
        let waves = self.waves(body);
        let (height, slope) = match self.coast_of(body) {
            Some(coast) => waves.surface_at_coast(coast, ground, seconds),
            None => waves.surface(ground, seconds),
        };
        Some(TwinSurface { height, slope })
    }

    /// The column at `x`, `z` (M6 H5): its body's water standing on its floor there (metres, in the world; a river's
    /// slopes along its stretches) and the current over it (metres a second along X and Z, zero over a lake or the
    /// sea); `None` where no body's shape holds the point. Over a river's fall (M6 W2b) it is the fall's foot's, the
    /// pool under the sheet and behind it, at the foot's current, as the simulation holds it there (after M6 Z3's
    /// review): nothing rides or wades in a falling sheet. Ice carries nothing (after M6 Z3's review). No evaluation:
    /// it sums no wave.
    #[must_use]
    pub fn column(&self, x: f32, z: f32) -> Option<(f32, Vec2)> {
        let (body, WaterColumn { surface_y, flow, sheet }) = self.first_column(Vec2::new(x, z))?;
        let (rest, flow) = sheet.map_or((surface_y, flow), |fall| (fall.foot_y, fall.foot_flow));
        Some((rest, if body.frozen { Vec2::ZERO } else { Vec2::from(flow) }))
    }

    /// Whether a body holds the column at `x`, `z` and its surface is open water, not ice (after M6 Z3's review): where
    /// a swim's marks, a swimmer's wake and a wader's rings and splashes show. The body is [`Self::column`]'s.
    #[must_use]
    pub fn open_water(&self, x: f32, z: f32) -> bool {
        let ground = Vec2::new(x, z);
        self.first_column(ground).is_some_and(|(body, _)| !body.frozen)
    }

    /// The most any body's surface rises or falls from rest this frame, metres: a sea's coast's breakers and swash
    /// too (M6 H2).
    #[must_use]
    pub fn max_amplitude(&self) -> f32 {
        self.bodies.iter().map(|body| self.most_rise(body)).fold(0.0, f32::max)
    }

    /// The most `body`'s surface rises or falls from rest this frame, metres: its waves' and its coast's breakers.
    fn most_rise(&self, body: &TwinBody) -> f32 {
        let breakers = self.coast_of(body).map_or(0.0, |(_, train)| train.max_rise());
        self.waves(body).max_amplitude() + breakers
    }

    /// The evaluations since the last take, which starts the count again (the frame's stats take them).
    pub fn take_evaluations(&self) -> u32 {
        self.state.evaluations.swap(0, Ordering::Relaxed)
    }
}

/// The tier's wave count for every body but a sea, and the sea's (M6 H1b): none where its sea lies flat, as its
/// grid sums none.
pub(crate) fn wave_limits(water: &sapphire_render::WaterSettings) -> (usize, usize) {
    let limit = water.wave_count();
    (limit, if water.ocean.waves { limit } else { 0 })
}

/// Whether the tier draws the sea's coast's breakers and swash (M6 H2): its coast on and its sea moving, as its
/// grid's `OCEAN_SHORE` 2.
pub(crate) fn coast_drawn(water: &sapphire_render::WaterSettings) -> bool {
    water.ocean.shore && water.ocean.waves
}

/// Whether `shape` is a sea, which holds every column.
fn is_sea(shape: &WaterShape) -> bool {
    matches!(shape, WaterShape::Ocean { .. })
}

/// `bodies` with the seas after every other body, each kind in its own order (M6 H1b): over a lake's column the
/// lake answers, however the zone lists them.
fn seas_last(bodies: Arc<[TwinBody]>) -> Arc<[TwinBody]> {
    if bodies.iter().skip_while(|body| !is_sea(&body.shape)).all(|body| is_sea(&body.shape)) {
        return bodies;
    }
    let mut ordered = bodies.to_vec();
    ordered.sort_by_key(|body| is_sea(&body.shape));
    ordered.into()
}

/// What the twin did in the last frame (M6 H1a's counter, spec §3.2's "Water: the wave twin" row).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaterTwinStats {
    /// The zone's bodies the twin samples.
    pub bodies: u32,
    /// Heights it answered over a body.
    pub evaluations: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use sapphire_look::water::{Wave, WaveSet};
    use sapphire_zone::water::{CookedWaterVolume, RiverPoint, WaterSurface, WaterVolumes, drawn};

    fn storm() -> ResolvedWaves {
        let wave = |direction, wavelength, amplitude| Wave {
            direction,
            wavelength,
            amplitude,
            steepness: 0.6,
            speed: None,
        };
        let waves = [wave([1.0, 0.3], 9.0, 0.3), wave([0.4, 1.0], 6.0, 0.2), wave([-0.7, 1.0], 4.5, 0.1)];
        WaveSet::new(&waves, &[]).expect("valid").resolve()
    }

    /// A copy follows the scene's share and count, samples the body under the point as the model does at that
    /// share, answers 0 off every body, and counts what it answered over one.
    #[test]
    fn a_copy_follows_the_frames_share_and_counts_its_evaluations() {
        let outline = vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let body = TwinBody {
            shape: WaterShape::Lake { outline, height: 0.0 },
            storm: storm(),
            coast: None,
            under: UnderLook::default(),
            frozen: false,
        };
        let twin = WaterTwin::new(vec![body.clone()]);
        for x in -100..=100 {
            let x = x as f32;
            assert_eq!(twin.column(x, 2.0).is_some(), body.shape.column(x, 2.0).is_some());
        }
        let copy = twin.clone();
        assert_eq!(copy.height(1.0, 2.0, 3.0), 0.0, "calm until told");
        assert_eq!(copy.max_amplitude(), 0.0);
        twin.follow(0.5, 2, 2);
        let half = SeaState { storm: storm(), share: 0.5 }.waves(2);
        let wanted = half.height(Vec2::new(1.0, 2.0), 3.0);
        assert!(wanted.abs() > 1e-3);
        assert_eq!(copy.height(1.0, 2.0, 3.0), wanted);
        assert_eq!(copy.max_amplitude(), half.max_amplitude());
        assert!(
            (copy.max_amplitude() - 0.5 * (0.3 + 0.2)).abs() < 1e-6,
            "the first two waves' amplitudes, halved"
        );
        assert_eq!(copy.height(20.0, 0.0, 3.0), 0.0, "off every body");
        assert_eq!(
            twin.take_evaluations(),
            2,
            "the calm one and the half storm's, not the one off the water"
        );
        assert_eq!(copy.take_evaluations(), 0);
        assert!(twin.same_bodies(&copy));
        let moved = twin.with_bodies(vec![body]);
        assert!(!moved.same_bodies(&twin));
        assert_eq!(moved.share(), 0.5, "the state goes with the new bodies");
    }

    /// The sea (M6 H1b) is a body like a lake's: over it anywhere, the twin answers its waves, which the grid draws
    /// near the eye; a lake answers over itself, though the zone lists the sea first.
    #[test]
    fn the_twin_holds_the_sea_everywhere_a_lake_doesnt() {
        let outline = vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let lake = TwinBody {
            shape: WaterShape::Lake { outline, height: 0.0 },
            storm: ResolvedWaves::default(),
            coast: None,
            under: UnderLook::default(),
            frozen: false,
        };
        let swell = storm();
        let sea = TwinBody {
            shape: WaterShape::Ocean { height: -14.0 },
            storm: swell,
            coast: None,
            under: UnderLook::default(),
            frozen: false,
        };
        let twin = WaterTwin::new(vec![sea.clone(), lake.clone()]);
        assert_eq!(twin.bodies(), [lake.clone(), sea.clone()], "the sea last");
        assert_eq!(twin.with_bodies(vec![sea, lake]).bodies()[1].shape, WaterShape::Ocean { height: -14.0 });
        twin.follow(1.0, MAX_WAVES, MAX_WAVES);
        assert_eq!(twin.height(1.0, 2.0, 3.0), 0.0, "the flat lake over itself");
        for (x, z) in [(900.0, -560.0), (1010.0, 0.0), (-3000.0, 16_000.0)] {
            let wanted = SeaState { storm: swell, share: 1.0 }.waves(MAX_WAVES).height(Vec2::new(x, z), 3.0);
            assert_eq!(twin.height(x, z, 3.0), wanted, "the sea at ({x}, {z})");
        }
        assert_eq!(twin.take_evaluations(), 4);
    }

    /// Where the tier's sea lies flat (Mobile-Low's `ocean.waves`, M6 H1b), the twin sums none of the sea's waves,
    /// as the grid draws none, and the tier's count for every other body.
    #[test]
    fn a_tier_whose_sea_lies_flat_bobs_nothing_on_it() {
        let water = sapphire_render::quality::TierTable::shipped()
            .get(sapphire_render::quality::TierId::MobileLow)
            .render_settings()
            .water;
        assert!(!water.ocean.waves, "Mobile-Low's sea lies flat");
        let (limit, sea_limit) = wave_limits(&water);
        assert_eq!((limit, sea_limit), (water.wave_count(), 0));
        let outline = vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let lake = TwinBody {
            shape: WaterShape::Lake { outline, height: 0.0 },
            storm: storm(),
            coast: None,
            under: UnderLook::default(),
            frozen: false,
        };
        let sea = TwinBody {
            shape: WaterShape::Ocean { height: -14.0 },
            storm: storm(),
            coast: None,
            under: UnderLook::default(),
            frozen: false,
        };
        let twin = WaterTwin::new(vec![lake, sea]);
        twin.follow(1.0, limit, sea_limit);
        assert_eq!(twin.height(40.0, 3.0, 3.0), 0.0, "the flat sea");
        assert!(twin.height(1.0, 2.0, 3.0).abs() > 1e-3, "the lake's waves");
        let lake_only = SeaState { storm: storm(), share: 1.0 }.waves(limit).max_amplitude();
        assert_eq!(twin.max_amplitude(), lake_only);
    }
    /// A plane beach falling 1 in 8 to the east from x = 0, as the sea's coast cooks it: 2 m texels from x = -40 to
    /// +72 and z = -16 to +16, its ring land beside the sand and open sea elsewhere.
    fn beach() -> Arc<ShoreMap> {
        let (texel, width, height) = (2.0_f32, 56_u32, 16_u32);
        let mut texels = Vec::new();
        for j in 0..height {
            for i in 0..width {
                let x = -40.0 + (i as f32 + 0.5) * texel;
                let ring = i == 0 || j == 0 || i == width - 1 || j == height - 1;
                // Metres (M6 H8a): on land the ground's height over the sea, less than nothing.
                let edge = if x < 0.0 { drawn::INLAND } else { drawn::OPEN_SEA };
                texels.push(if ring { edge } else { drawn::texel(x / 8.0, x, [0.0; 2]) });
            }
        }
        Arc::new(ShoreMap::new([-40.0, -16.0], texel, (width, height), texels).expect("whole"))
    }

    /// A sea with its coast (M6 H2) answers its breakers and swash near the shore as the model does, its open
    /// water byte for byte as a sea without one, and rests under the land past its band; where the tier draws no
    /// coast (a flat sea, or shore waves off), none.
    #[test]
    fn the_sea_breaks_on_its_coast_where_the_tier_draws_it() {
        let swell = storm();
        let coast = beach();
        let shape = WaterShape::Ocean { height: -14.0 };
        let sea = TwinBody {
            shape,
            storm: swell,
            coast: Some(Arc::clone(&coast)),
            under: UnderLook::default(),
            frozen: false,
        };
        let twin = WaterTwin::new(vec![sea]);
        twin.follow(1.0, MAX_WAVES, MAX_WAVES);
        let state = SeaState { storm: swell, share: 1.0 };
        let (waves, train) = (state.waves(MAX_WAVES), state.shore());
        let surf = Vec2::new(6.0, 1.0);
        let wanted = waves.height_at_coast((&coast, train), surf, 3.0);
        assert_eq!(twin.height(surf.x, surf.y, 3.0), wanted);
        assert_ne!(wanted, waves.height(surf, 3.0), "the breakers move it");
        // A floater's sample (M6 H5) rides the same breaker, to the bit.
        let (height, slope) = waves.surface_at_coast((&coast, train), surf, 3.0);
        assert_eq!(height.to_bits(), wanted.to_bits());
        assert_eq!(twin.surface(surf.x, surf.y, 3.0), Some(TwinSurface { height, slope }));
        assert!(twin.max_amplitude() > waves.max_amplitude());
        for (x, z) in [(300.0, 40.0), (2000.0, 9000.0)] {
            let open = waves.height(Vec2::new(x, z), 3.0);
            assert_eq!(twin.height(x, z, 3.0).to_bits(), open.to_bits(), "open water at ({x}, {z})");
        }
        for (x, z) in [(-300.0, 5.0), (-2000.0, 9000.0)] {
            assert!(twin.height(x, z, 3.0).abs() < 1e-6, "at rest under the land at ({x}, {z})");
        }
        let water = sapphire_render::WaterSettings::default();
        assert!(coast_drawn(&water));
        let flat = sapphire_render::OceanSettings { waves: false, ..water.ocean };
        let off = sapphire_render::OceanSettings { shore: false, ..water.ocean };
        for ocean in [flat, off] {
            let settings = sapphire_render::WaterSettings { ocean, ..water };
            assert!(!coast_drawn(&settings));
            twin.follow_coast(coast_drawn(&settings));
            assert_eq!(twin.height(surf.x, surf.y, 3.0), waves.height(surf, 3.0), "{ocean:?}");
            let (height, slope) = waves.surface(surf, 3.0);
            assert_eq!(twin.surface(surf.x, surf.y, 3.0), Some(TwinSurface { height, slope }), "{ocean:?}");
        }
    }

    /// The eye across a lake's surface in a storm (M6 W4): above it by more than the reach, out of the water; under
    /// a crest though over the rest surface, in it, the surface the twin's height there; under the rest surface in a
    /// trough's column, in it; off the lake, in none. The look is the body's, and the sea answers past the lake.
    #[test]
    fn the_eye_is_under_water_by_the_surface_over_its_column_waves_and_all() {
        let outline = vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let mut params = WaterMaterial::default().gpu_params(&[]);
        params.deep = [0.1, 0.3, 0.4, 0.0];
        params.middle = [0.1, 0.5, 0.4, 0.0];
        params.depths[0] = 2.0;
        let look = UnderLook::of(&params);
        assert!(look.tint.abs_diff_eq(Vec3::new(0.1, 0.46, 0.4), 1e-6), "{look:?}");
        assert!(
            (look.density * UNDER_CLEAR_DEPTHS * 2.0 - 2.995_732).abs() < 1e-5,
            "5% left at 16 m: {look:?}"
        );
        let shape = WaterShape::Lake { outline, height: 1.0 };
        let lake = TwinBody { shape, storm: storm(), coast: None, under: look, frozen: false };
        let sea = TwinBody {
            shape: WaterShape::Ocean { height: -14.0 },
            storm: ResolvedWaves::default(),
            coast: None,
            under: UnderLook::default(),
            frozen: false,
        };
        let twin = WaterTwin::new(vec![lake, sea]);
        twin.follow(1.0, MAX_WAVES, MAX_WAVES);
        let seconds = 3.0;
        // A crest's column and a trough's, near the middle.
        let columns: Vec<(f32, f32, f32)> = (0..64)
            .map(|i| {
                let (x, z) = (-6.0 + 0.2 * i as f32, 0.5);
                (x, z, twin.height(x, z, seconds))
            })
            .collect();
        let crest = columns.iter().copied().fold((0.0, 0.0, f32::MIN), |a, b| if b.2 > a.2 { b } else { a });
        let trough = columns.iter().copied().fold((0.0, 0.0, f32::MAX), |a, b| if b.2 < a.2 { b } else { a });
        assert!(crest.2 > 0.2 && trough.2 < -0.2, "a storm's crest and trough: {crest:?} {trough:?}");
        twin.take_evaluations();

        let at = |(x, z, _): (f32, f32, f32), y: f32| {
            twin.under(Vec3::new(x, y, z), seconds, GroundFloor(&Ground::default()))
        };
        // Above the crest by more than the reach: out of the water.
        assert_eq!(at(crest, 1.0 + crest.2 + UNDER_REACH + 0.01), None, "over the crest's reach");
        // Over the rest surface but under the crest: in it, its surface the crest's.
        let under_crest = at(crest, 1.0 + 0.5 * crest.2).expect("under the crest");
        assert_eq!(under_crest, UnderSample { surface_y: 1.0 + crest.2, look, frozen: false });
        // Within the reach over it: in reach, the renderer's near plane settling where the waterline falls.
        assert!(at(crest, 1.0 + crest.2 + 0.5 * UNDER_REACH).is_some(), "in reach over the crest");
        // Under the rest surface but over a trough: in reach, the surface the trough's.
        let over_trough = at(trough, 1.0 + 0.5 * trough.2).expect("in reach over the trough");
        assert_eq!(over_trough.surface_y, 1.0 + trough.2);
        assert!(at(trough, 1.0 + trough.2 + UNDER_REACH + 0.01).is_none(), "over the trough's reach");
        // Deep under: in it.
        assert_eq!(at(crest, -3.0).map(|under| under.look), Some(look));
        // Past the lake, the sea's, flat at its height.
        let out = twin
            .under(Vec3::new(30.0, -20.0, 0.0), seconds, GroundFloor(&Ground::default()))
            .expect("in the sea");
        assert_eq!(out, UnderSample { surface_y: -14.0, look: UnderLook::default(), frozen: false });
        assert_eq!(
            twin.under(Vec3::new(30.0, -13.0, 0.0), seconds, GroundFloor(&Ground::default())),
            None,
            "over the sea"
        );
        assert_eq!(twin.take_evaluations(), 0, "the camera's own aren't counted");
    }

    /// Under water reads the coast's surface (M6 W4 over H2), as the twin's height does: an eye under a breaker,
    /// though over the open swell's reach there, is in the water, its surface the twin's height; an eye over the
    /// shallows at rest under the land, though under the swell's crest there, is out of it. With the coast off,
    /// both read the open swell again. None of it counts an evaluation.
    #[test]
    fn under_water_reads_the_coasts_breakers_and_its_shallows_at_rest() {
        let swell = storm();
        let coast = beach();
        let shape = WaterShape::Ocean { height: -14.0 };
        let sea = TwinBody {
            shape,
            storm: swell,
            coast: Some(Arc::clone(&coast)),
            under: UnderLook::default(),
            frozen: false,
        };
        let twin = WaterTwin::new(vec![sea]);
        twin.follow(1.0, MAX_WAVES, MAX_WAVES);
        let open = SeaState { storm: swell, share: 1.0 }.waves(MAX_WAVES);
        let seconds = 3.0;
        let rise = |x: f32, z: f32| twin.height(x, z, seconds) - open.height(Vec2::new(x, z), seconds);
        // The surf's highest breaker over the swell, and a crest of the swell over the land, where the sea rests.
        let surf = (0..120)
            .map(|i| (0.25 * i as f32, 1.0))
            .fold((0.0, 0.0), |a, b| if rise(b.0, b.1) > rise(a.0, a.1) { b } else { a });
        let breaker = rise(surf.0, surf.1);
        assert!(breaker > 0.05, "a breaker over the swell: {breaker} at {surf:?}");
        let land = (0..120)
            .map(|i| (-300.0 - 0.25 * i as f32, 5.0))
            .fold((0.0, 0.0), |a, b| if -rise(b.0, b.1) > -rise(a.0, a.1) { b } else { a });
        let crest = -rise(land.0, land.1);
        assert!(crest > 0.05, "a crest of the swell over the land: {crest} at {land:?}");
        twin.take_evaluations();

        let swell_at = |(x, z): (f32, f32)| -14.0 + open.height(Vec2::new(x, z), seconds);
        let eye = |(x, z): (f32, f32), y: f32| Vec3::new(x, y, z);
        let in_breaker = eye(surf, swell_at(surf) + UNDER_REACH + 0.5 * breaker);
        let over_shallows = eye(land, -14.0 + UNDER_REACH + 0.5 * crest);
        let under =
            twin.under(in_breaker, seconds, GroundFloor(&Ground::default())).expect("under the breaker");
        let wanted = -14.0 + twin.height(surf.0, surf.1, seconds);
        assert_eq!(under.surface_y, wanted);
        assert_eq!(
            twin.under(over_shallows, seconds, GroundFloor(&Ground::default())),
            None,
            "over the shallows at rest"
        );
        twin.take_evaluations();
        twin.follow_coast(false);
        assert_eq!(
            twin.under(in_breaker, seconds, GroundFloor(&Ground::default())),
            None,
            "over the open swell's reach"
        );
        assert!(
            twin.under(over_shallows, seconds, GroundFloor(&Ground::default())).is_some(),
            "under the open swell's crest"
        );
        assert_eq!(twin.take_evaluations(), 0, "the camera's own aren't counted");
    }

    /// A frozen body (M6 V6) draws as flat ice, so the twin reads it flat in a storm (after M6 Z3's review): no height,
    /// slope, current or amplitude over it, the eye over the ice out of the water however near, and under it in the
    /// water at the ice's surface; and it isn't open water, where marks show. The same bodies thawed move.
    #[test]
    fn a_frozen_body_is_flat_still_ice_in_a_storm() {
        let outline = vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let shape = WaterShape::Lake { outline, height: 1.0 };
        let point = |z: f32| RiverPoint { at: [30.0, 2.0, z], width: 6.0, speed: 2.0 };
        let river = WaterShape::River { points: vec![point(-20.0), point(20.0)] };
        let body = |shape, frozen| TwinBody {
            shape,
            storm: storm(),
            coast: None,
            under: UnderLook::default(),
            frozen,
        };
        let twin = WaterTwin::new(vec![body(shape.clone(), true), body(river.clone(), true)]);
        twin.follow(1.0, MAX_WAVES, MAX_WAVES);
        let seconds = 3.0;
        assert_eq!(twin.max_amplitude(), 0.0, "no waves on ice");
        for (x, z) in [(0.0, 0.0), (3.5, -2.0), (-7.0, 6.25)] {
            assert_eq!(twin.height(x, z, seconds), 0.0, "flat at ({x}, {z})");
            assert_eq!(twin.surface(x, z, seconds), Some(TwinSurface::default()), "level at ({x}, {z})");
            assert_eq!(twin.column(x, z), Some((1.0, Vec2::ZERO)));
            assert!(!twin.open_water(x, z), "ice at ({x}, {z})");
        }
        assert_eq!(twin.column(30.0, 0.0), Some((2.0, Vec2::ZERO)), "a frozen river carries nothing");
        let eye = |y| Vec3::new(1.0, y, 2.0);
        assert_eq!(
            twin.under(eye(1.3), seconds, GroundFloor(&Ground::default())),
            None,
            "0.3 m over the ice"
        );
        assert_eq!(
            twin.under(eye(1.0 + 1e-3), seconds, GroundFloor(&Ground::default())),
            None,
            "just over the ice"
        );
        let diver = twin.under(eye(0.5), seconds, GroundFloor(&Ground::default()));
        assert_eq!(
            diver,
            Some(UnderSample { surface_y: 1.0, look: UnderLook::default(), frozen: true }),
            "a diver under it"
        );

        let thawed = twin.with_bodies(vec![body(shape, false), body(river, false)]);
        assert!(thawed.max_amplitude() > 0.1);
        assert!(thawed.height(3.5, -2.0, seconds).abs() > 1e-3);
        assert!(thawed.open_water(3.5, -2.0));
        assert_ne!(thawed.column(30.0, 0.0).map(|(_, flow)| flow), Some(Vec2::ZERO));
        thawed.follow(0.0, MAX_WAVES, MAX_WAVES);
        assert!(
            thawed.under(eye(1.3), seconds, GroundFloor(&Ground::default())).is_some(),
            "in reach over calm open water"
        );
    }

    /// A calm body of `shape` with the renderer's own look, liquid.
    fn calm(shape: WaterShape) -> TwinBody {
        TwinBody {
            shape,
            storm: ResolvedWaves::default(),
            coast: None,
            under: UnderLook::default(),
            frozen: false,
        }
    }

    /// `shapes` as the simulation keeps them, liquid and swum in, bounded by their shapes.
    fn kept(shapes: &[WaterShape]) -> Vec<CookedWaterVolume> {
        let kept = |(id, shape): (usize, &WaterShape)| {
            let (bounds_min, bounds_max) = shape.bounds();
            CookedWaterVolume {
                id: id as u64,
                name: format!("body {id}"),
                shape: shape.clone(),
                surface: WaterSurface::Liquid,
                swim: true,
                bounds_min,
                bounds_max,
            }
        };
        shapes.iter().enumerate().map(kept).collect()
    }

    /// W2b's fall in the middle of one river (`sapphire_zone`'s `a_fall_mid_river_keeps_its_plunge_pool`): level at
    /// 5 m to its lip at x = 0, falling 5 m over 1 m to its foot at x = 1, level at 0 m on to x = 12, 4 m wide.
    fn falls() -> WaterShape {
        let point = |x, y, speed| RiverPoint { at: [x, y, 0.0], width: 4.0, speed };
        WaterShape::River {
            points: vec![
                point(-20.0, 5.0, 1.0),
                point(0.0, 5.0, 2.0),
                point(1.0, 0.0, 2.0),
                point(12.0, 0.0, 1.0),
            ],
        }
    }

    /// The twin answers a fall as the simulation does (M6 W2b; after M6 Z3's review): behind its curtain, over its
    /// foot's level, the eye is in no water; in its sheet, in the river at the sheet's surface; under its foot's level,
    /// behind the curtain as past it, in the plunge pool at the foot's height. Wherever the simulation finds water the
    /// twin answers the same surface, and wherever the twin answers past it the eye is within the reach over that
    /// surface. A column over the fall is the pool's, standing on its floor at the foot, as a floater or a wader rides
    /// it.
    #[test]
    fn a_falls_curtain_is_dry_behind_and_its_sheet_and_pool_are_water() {
        let shape = falls();
        let twin = WaterTwin::new(vec![calm(shape.clone())]);
        let kept = kept(&[shape]);
        let volumes = WaterVolumes::over(&kept, |_: f32, _: f32, _: f32, _: f32| None::<f32>);
        let under = |x: f32, y: f32| {
            twin.under(Vec3::new(x, y, 0.0), 0.0, GroundFloor(&Ground::default()))
                .map(|under| under.surface_y)
        };
        // Near the lip the surface is at 4.5 m and the sheet reaches 0.4 × √26 = 2.04 m under it, to 2.46 m.
        assert_eq!(under(0.1, 1.5), None, "behind the curtain, over the foot");
        assert_eq!(under(0.1, 3.0), Some(4.5), "in the sheet near the lip");
        assert_eq!(under(0.5, 1.5), Some(2.5), "in the sheet halfway down");
        assert_eq!(under(0.5, -1.0), Some(0.0), "in the plunge pool under the fall");
        assert_eq!(under(0.1, 0.3), Some(0.0), "in reach over the pool behind the curtain");
        let pool = volumes.at(0.5, -1.0, 0.0).expect("the pool");
        assert_eq!(twin.column(0.5, 0.0), Some((pool.surface_y, Vec2::from(pool.flow))), "the pool's column");
        let sheet = volumes.at(0.5, 1.5, 0.0).expect("the sheet");
        assert_eq!(sheet.surface_y, 2.5);
        for i in -12..=60 {
            for j in -20..=56 {
                let (x, y) = (i as f32 * 0.05, j as f32 * 0.125);
                let sample = volumes.at(x, y, 0.0).map(|sample| sample.surface_y);
                match (sample, under(x, y)) {
                    (Some(wanted), got) => assert_eq!(got, Some(wanted), "in the water at ({x}, {y})"),
                    (None, Some(surface)) => {
                        assert!(y <= surface + UNDER_REACH, "in reach at ({x}, {y}): {surface}");
                        let at = volumes.at(x, surface, 0.0).map(|sample| sample.surface_y);
                        assert_eq!(at, Some(surface), "a surface the simulation holds at ({x}, {y})");
                    }
                    (None, None) => {}
                }
            }
        }
    }

    /// The nature zone's terrain as the simulation's rays read it: the first ground straight down from a height
    /// within the reach, and ground over a height within it, the underside of the one-sided field.
    #[derive(Clone, Copy)]
    struct Land<'a>(&'a sapphire_zone::terrain::CookedTerrainField);

    impl Floor for Land<'_> {
        fn below(&self, x: f32, from_y: f32, z: f32, reach: f32) -> Option<f32> {
            self.0.height_at(x, z).filter(|&ground| ground <= from_y && from_y - ground <= reach)
        }

        fn ground_over(&self, x: f32, y: f32, z: f32, reach: f32) -> bool {
            self.0.height_at(x, z).is_some_and(|ground| ground > y && ground - y <= reach)
        }
    }

    /// The nature zone's fall on its own land (M6 Z3): the cliff steps down at the lip, so the upper reach
    /// stands on its bed to the brink and none of it hangs over air. Where the land once left a hollow under the
    /// reach's last 2 m, an eye (an orbit camera behind a player under the sheet) is under ground, in no water;
    /// behind the curtain, over the plunge pool's surface and under the sheet, in none either; and across the fall
    /// the twin answers what the simulation does over the zone's terrain.
    #[test]
    fn the_nature_falls_stand_on_their_cliff_with_no_water_behind_the_curtain() {
        use sapphire_synthetic_zone::nature::{self, land};
        let field = land::terrain_field();
        let floor = Land(&field);
        let shapes: Vec<WaterShape> = nature::water().into_iter().map(|body| body.shape).collect();
        let twin = WaterTwin::new(shapes.iter().cloned().map(calm).collect::<Vec<_>>());
        let kept = kept(&shapes);
        let volumes = WaterVolumes::over(&kept, floor);
        // `s` metres down the river from the lip, `t` across it, east positive.
        let land::Cliff { lip, along, .. } = land::CLIFF;
        let at = |s: f32, t: f32| {
            Vec2::new(lip[0] + along[0] * s + along[1] * t, lip[1] + along[1] * s - along[0] * t)
        };
        let under =
            |p: Vec2, y: f32| twin.under(Vec3::new(p.x, y, p.y), 0.0, floor).map(|under| under.surface_y);
        let wet = |p: Vec2, y: f32| volumes.at(p.x, y, p.y).map(|sample| sample.surface_y);
        // The sheet's surface `s` metres down its 2.68 m run, falling 4 m, and how far it reaches under that.
        let run = 1.2f32.hypot(2.4);
        let reach = sapphire_zone::water::FALL_SHEET * run.hypot(4.0) / run;
        let top = |s: f32| 3.5 - 4.0 * s / run;
        let (mut hollow, mut behind) = (0, 0);
        for i in -30..=30 {
            let s = i as f32 * 0.1;
            for k in -6..=6 {
                let t = k as f32 * 0.5;
                let p = at(s, t);
                let ground = field.height_at(p.x, p.y).expect("the zone's terrain");
                for j in -30..=45 {
                    let y = j as f32 * 0.1;
                    let (sample, got) = (wet(p, y), under(p, y));
                    match (sample, got) {
                        (Some(wanted), got) => assert_eq!(got, Some(wanted), "in the water at {s}, {t}, {y}"),
                        (None, Some(surface)) => {
                            assert!(y <= surface + UNDER_REACH, "in reach at {s}, {t}, {y}: {surface}");
                            assert_eq!(wet(p, surface), Some(surface), "a surface the simulation holds");
                        }
                        (None, None) => {}
                    }
                    // The old hollow: a camera's height over the pool, under the reach's last 2 m.
                    if (-2.0..=-0.5).contains(&s) && (-0.4..=2.0).contains(&y) {
                        assert!(y < ground, "the reach's bed at {s}, {t} stands at {ground} m, under {y}");
                        assert_eq!((sample, got), (None, None), "under the reach's bed at {s}, {t}, {y}");
                        hollow += 1;
                    }
                    // Behind the curtain: over the ground and past the near plane's reach over the pool's surface,
                    // under the sheet.
                    let pool = -0.5 + UNDER_REACH;
                    if (0.5..=2.5).contains(&s) && y > ground.max(pool) + 0.05 && y < top(s) - reach - 0.05 {
                        assert_eq!((sample, got), (None, None), "behind the curtain at {s}, {t}, {y}");
                        behind += 1;
                    }
                }
            }
        }
        assert!(
            hollow > 3000 && behind > 1000,
            "{hollow} points in the old hollow, {behind} behind the curtain"
        );
    }

    /// Where bodies overlap, the eye is in the one the simulation answers (after M6 Z3's review): the highest surface
    /// over it first, whatever the zone's order, unless the eye is under that body's floor (an aqueduct's bed over a
    /// lake).
    #[test]
    fn overlapping_bodies_answer_the_highest_surface_first() {
        let square = |height| WaterShape::Lake {
            outline: vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]],
            height,
        };
        let (lake, aqueduct) = (square(0.0), square(5.0));
        let twin = WaterTwin::new(vec![calm(lake.clone()), calm(aqueduct.clone())]);
        let kept = kept(&[lake, aqueduct]);
        let volumes = WaterVolumes::over(&kept, |_: f32, _: f32, _: f32, _: f32| None::<f32>);
        for y in [3.0, -1.0] {
            let wanted = volumes.at(0.0, y, 0.0).map(|sample| sample.surface_y);
            assert_eq!(wanted, Some(5.0), "the simulation's at {y}");
            let got = twin
                .under(Vec3::new(0.0, y, 0.0), 0.0, GroundFloor(&Ground::default()))
                .map(|under| under.surface_y);
            assert_eq!(got, wanted, "the twin's at {y}");
        }
        // The aqueduct's bed 1 m under its surface, the lake's 3 m under its own: under the bed, the lake or none.
        let bed = |_: f32, from_y: f32, _: f32, _: f32| {
            Some(if from_y > 1.0 { from_y - 1.0 } else { from_y - 3.0 })
        };
        let volumes = WaterVolumes::over(&kept, bed);
        for (y, wanted) in [(4.5, Some(5.0)), (3.0, None), (0.3, Some(0.0)), (-1.0, Some(0.0))] {
            // The simulation's own where the eye isn't merely within the reach over a surface.
            if y != 0.3 {
                assert_eq!(
                    volumes.at(0.0, y, 0.0).map(|sample| sample.surface_y),
                    wanted,
                    "the simulation's at {y}"
                );
            }
            let got = twin.under(Vec3::new(0.0, y, 0.0), 0.0, bed).map(|under| under.surface_y);
            assert_eq!(got, wanted, "the twin's at {y}, the floor read");
        }
        // Ground over the aqueduct's surface (a lid): its water is buried, so the lake's answers under it.
        struct Lid;
        impl Floor for Lid {
            fn below(&self, _: f32, _: f32, _: f32, _: f32) -> Option<f32> {
                None
            }

            fn ground_over(&self, _: f32, y: f32, _: f32, _: f32) -> bool {
                y > 1.0
            }
        }
        let got = twin.under(Vec3::new(0.0, -1.0, 0.0), 0.0, Lid).map(|under| under.surface_y);
        assert_eq!(got, WaterVolumes::over(&kept, Lid).at(0.0, -1.0, 0.0).map(|sample| sample.surface_y));
        assert_eq!(got, Some(0.0), "the lake's, under the buried aqueduct");
    }
}
