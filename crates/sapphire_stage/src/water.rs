//! The water's waves on the CPU (M6 H1a): the twin of what the renderer's water shader draws, for what
//! reads the surface where it is drawn (the swim's bob today; H5's floaters and H2's shore events later).
//!
//! - **The same waves, the same sum:** each body's storm waves come from its water material's cooked block
//!   (`WaterParams::waves`, what the renderer uploads), and every sample scales them by the frame's sea share
//!   and the tier's wave count with [`SeaState::waves`], as the renderer does before each upload; then
//!   [`ResolvedWaves::height`] sums them, operation for operation the shader's `waves.wgsl`. A body that
//!   names no material is flat, as it draws.
//! - **The zone's own bodies:** each is its volume's shape, W2's, which the swim reads too, from the zone's bytes
//!   (`Content::water_bodies`), so a body is there whether its surface draws, failed to upload or was freed; where
//!   two overlap, the first in the zone's order answers, but a sea (M6 H1b) answers after every other body
//!   wherever it is listed, as the swim keeps a swimmer in a lake over the sea's column.
//! - **The sea's count (M6 H1b):** a sea sums the tier's count where its grid draws waves and none where the
//!   tier's sea lies flat (`OceanSettings::waves`, Mobile-Low's), so a swimmer never bobs on a flat sea.
//!   It doesn't fade the waves with distance as the grid does (whole to `cells / 16` wavelengths from the eye,
//!   none past twice that): near the eye they agree; a far floater (H5) reads waves the drawn sea has faded.
//! - **One clock:** the caller passes the time, which is the shaders' `frame.time.x`: the scene's `WorldClock`
//!   presented at the frame's alpha (`FramePacket::time_seconds`), wrapped by `shader_time`.
//! - **Shared state:** the share, the tier's count and the evaluations live behind one `Arc`, so a copy handed
//!   to the arena follows the scene's frame without being handed again. Its bodies change only with the zone's
//!   water ([`WaterTwin::same_bodies`] says when to hand a new one).
//! - **Presentation only:** nothing the simulation steps reads it, so no checksum moves.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use sapphire_look::water::{MAX_WAVES, ResolvedWaves, SeaState};
use sapphire_math::Vec2;
use sapphire_zone::water::WaterShape;

/// A water body as the twin reads it: its shape, W2's, which the swim reads too (the zone's own volume), and its
/// waves at a storm's share.
#[derive(Clone, Debug, PartialEq)]
pub struct TwinBody {
    pub shape: WaterShape,
    pub storm: ResolvedWaves,
}

impl TwinBody {
    /// Whether `ground` (X and Z) lies over the body's rest surface, as the swim asks it.
    fn holds(&self, ground: Vec2) -> bool {
        self.shape.column(ground.x, ground.y).is_some()
    }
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
    evaluations: AtomicU32,
}

/// The surface's waves on the CPU, for the zone on stage's water bodies. Cloning shares its state.
#[derive(Clone, Debug)]
pub struct WaterTwin {
    bodies: Arc<[TwinBody]>,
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
            evaluations: AtomicU32::new(0),
        };
        Self { bodies: seas_last(bodies.into()), state: Arc::new(state) }
    }

    /// The same bodies over again with this twin's state, for a zone's water that changed.
    #[must_use]
    pub fn with_bodies(&self, bodies: impl Into<Arc<[TwinBody]>>) -> Self {
        Self { bodies: seas_last(bodies.into()), state: Arc::clone(&self.state) }
    }

    /// Whether `other` samples the same bodies (a copy of this twin, or one made [`Self::with_bodies`] the same).
    #[must_use]
    pub fn same_bodies(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.bodies, &other.bodies) && Arc::ptr_eq(&self.state, &other.state)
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

    /// `body`'s waves as this frame draws them: a sea's at the sea's count.
    fn waves(&self, body: &TwinBody) -> ResolvedWaves {
        let limit = if is_sea(&body.shape) { self.sea_limit() } else { self.limit() };
        SeaState { storm: body.storm, share: self.share() }.waves(limit)
    }

    /// The surface's height over its rest at `x`, `z` (metres, in the world) at `seconds` on the shaders' clock:
    /// the first body whose shape holds the point, flat where none does. One evaluation.
    #[must_use]
    pub fn height(&self, x: f32, z: f32, seconds: f32) -> f32 {
        let ground = Vec2::new(x, z);
        let Some(body) = self.bodies.iter().find(|body| body.holds(ground)) else { return 0.0 };
        self.state.evaluations.fetch_add(1, Ordering::Relaxed);
        self.waves(body).height(ground, seconds)
    }

    /// The most any body's surface rises or falls from rest this frame, metres.
    #[must_use]
    pub fn max_amplitude(&self) -> f32 {
        self.bodies.iter().map(|body| self.waves(body).max_amplitude()).fold(0.0, f32::max)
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
        let body = TwinBody { shape: WaterShape::Lake { outline, height: 0.0 }, storm: storm() };
        let twin = WaterTwin::new(vec![body.clone()]);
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
        let lake =
            TwinBody { shape: WaterShape::Lake { outline, height: 0.0 }, storm: ResolvedWaves::default() };
        let swell = storm();
        let sea = TwinBody { shape: WaterShape::Ocean { height: -14.0 }, storm: swell };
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
        let lake = TwinBody { shape: WaterShape::Lake { outline, height: 0.0 }, storm: storm() };
        let sea = TwinBody { shape: WaterShape::Ocean { height: -14.0 }, storm: storm() };
        let twin = WaterTwin::new(vec![lake, sea]);
        twin.follow(1.0, limit, sea_limit);
        assert_eq!(twin.height(40.0, 3.0, 3.0), 0.0, "the flat sea");
        assert!(twin.height(1.0, 2.0, 3.0).abs() > 1e-3, "the lake's waves");
        let lake_only = SeaState { storm: storm(), share: 1.0 }.waves(limit).max_amplitude();
        assert_eq!(twin.max_amplitude(), lake_only);
    }
}
