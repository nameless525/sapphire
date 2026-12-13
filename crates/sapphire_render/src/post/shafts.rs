//! Light shafts from a low sun (M5 L13, spec §5.12 "Light shafts"): at golden hour, light streaks from the sun past
//! roofs, eaves and trees. A screen-space march over the sky the frame shows, in two passes and a variant of
//! bloom's last up pass (`post_shafts.wgsl`):
//!
//! - **The mask** ([`MASK_PASS`], an eighth of post's input): each texel's share of open sky, from the scene
//!   prepass's depth at sixteen points across its footprint. Only the sky stays at the far plane, so nothing that
//!   draws depth casts: not a lantern, not a lit wall, not a character's glow. Temporal AA runs the prepass anyway
//!   (the desktop tiers); on Mobile-High the shafts are its one reader since M6 F3, so it runs on the frames that
//!   draw them and on no other (a renderer with shafts builds its pipelines).
//! - **The march** ([`MARCH_PASS`], a quarter): each pixel's share of open sky along its line to the sun, weighted
//!   from 1 at the pixel to half at the sun and normalised, so a line all open sky takes exactly 1; times a fade to
//!   nothing at the shafts' length from the sun. One tap a mask texel along the longest line ([`taps`]), each
//!   pixel's taps offset by a fixed per-pixel pattern: grain at an occluder's edge, never bands, and the same
//!   every frame, so nothing crawls on a still camera.
//! - **The composite** is bloom's top up level drawn by `fs_bloom_up_shafts` in place of `fs_bloom_up`: the
//!   march's share times the shafts' light over bloom's intensity, added once, after bloom's own blur and
//!   threshold, so the fused pass's `bloom × intensity` adds exactly their light into the exposed frame before the
//!   grade. That level is half-float on a shaft frame (bloom's 11-bit floats would band a soft ramp) and bloom's
//!   own format on every other: the fused pass and its pipelines are untouched.
//! - **Where the light is** ([`ShaftFrame::new`]): the sky's sun disc's direction, projected through the main view;
//!   on a tier with moon shafts (M6 V10, `RenderSettings::moon_shafts`), the moon's disc's instead while the sun
//!   is at or below the horizon and the moon's disc is drawn above it ([`ShaftSource`]), by the same key, passes
//!   and pipelines. Shafts fade out as their body leaves the frame, over the shafts' length beyond its edges, and
//!   as it sets, over the degree above the horizon the sky's own light fades over. The moon's come in over the
//!   mirror of that degree, as the sun sinks through the one below the horizon ([`ShaftToward::fade`]), so the
//!   hand from a setting sun to a moon already up is continuous; behind the camera they're gone, continuously, as
//!   the projected place runs off to infinity first. **The moon's light is her own** (M6 V16b, [`moonlit`]): the
//!   key's luminance in her glow's hue, never above the glow as the frame's exposure shows it, so a key tuned
//!   for a low sun streams a soft cool beam from her and not a golden-hour wash, dimming with her phase and a
//!   lid as the glow does; a moon without a glow streams none.
//! - **Through the storm deck's gaps** (M6 V16): under a broken deck a mask texel's open sky counts only as much
//!   as the deck the sky paints toward the texel's middle leaves open (`clouds.wgsl`'s `deck_open`, one read a
//!   texel that shows any sky): the deck's body by the same noise, cover threshold and edge as the world's cloud
//!   shadows (`shadows::clouds`), read where the sky paints it, along the sky's own projection of a direction
//!   onto the deck (`deck_shadow`'s holds the light at least 15° high, and a low sun's shafts stream from
//!   below that), and thinned toward the horizon as the painted deck is, so a low sun under its edge shines
//!   through the open band. Wherever the deck stands it breaks the shafts, thin or thick, so a full lid lets
//!   none through, as it keys the sun's disc out. The sky gives the deck's place, height and cover
//!   ([`ShaftToward::deck`]); the mask's `CLOUD_SHADOWS` constant is the tier's
//!   [`ShadowSettings::clouds`](crate::ShadowSettings::clouds), so Mobile-Low (which has no shafts either) and a
//!   world without cloud shadows read open sky as before, and a frame without a deck takes a uniform branch
//!   past it and writes what it did. The deck's finer octaves are at their mean, as on the ground: the shafts
//!   follow its large gaps, not the painted edge's detail.
//! - **Built with the renderer** on a tier that has them (Desktop-High, Desktop-Low, Mobile-High): three
//!   pipelines and one small buffer, so the frame a key's strength first rises from zero builds nothing, nor the
//!   first frame under a deck. None on another tier.

use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec2, Vec3};
use sapphire_look::post::{LightShafts, MAX_SHAFT_LENGTH};
use sapphire_rhi::wgpu;

use crate::CameraData;

/// The mask's pass: the share of open sky, at an eighth of post's input.
pub const MASK_PASS: &str = "shaft mask";
/// The march's pass: each pixel's share of the shafts' light, at a quarter.
pub const MARCH_PASS: &str = "light shafts";
/// Both, in the order a frame draws them: what the bench and the overlay sum for the shafts' GPU time (bloom's
/// top up level, which composites them, counts as bloom's).
pub const PASSES: [&str; 2] = [MASK_PASS, MARCH_PASS];

/// The mask's size, as a divisor of post's input.
pub(crate) const MASK_DIVISOR: u32 = 8;
/// The march's.
pub(crate) const MARCH_DIVISOR: u32 = 4;
/// The mask's format: a share from 0 to 1.
pub(crate) const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// The march's: a smooth share, which 8 bits would band.
pub(crate) const MARCH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
/// Bloom's top up level on a shaft frame: half floats, so the shafts' soft ramp keeps its steps below a display
/// step (bloom's 11-bit floats hold 6 bits of mantissa).
pub(crate) const UP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The fewest taps a march takes, for the shortest shafts.
pub const MIN_TAPS: u32 = 8;
/// The most, at the longest shafts and the tallest mask: 1 080 rows / 8 is 135.
pub const MAX_TAPS: u32 = 160;

/// The sine of the sun's elevation over which shafts fade in above the horizon: one degree, as the sky's own sun
/// fades (`sapphire_tod`'s horizon fade).
pub const HORIZON_FADE: f32 = 0.017_452;

/// What a bloom level holds at most: half float's largest, which is also 11-bit float's (`post.wgsl`'s
/// `BLOOM_MAX`).
const BLOOM_MAX: f32 = 65_024.0;

/// The march's taps for shafts `length` frame heights long over a mask `mask_rows` tall: one a mask texel along
/// the longest line a lit pixel marches, within [`MIN_TAPS`] and [`MAX_TAPS`].
pub fn taps(length: f32, mask_rows: u32) -> u32 {
    let reach = length.clamp(0.0, MAX_SHAFT_LENGTH) * mask_rows as f32;
    (reach.ceil() as u32).clamp(MIN_TAPS, MAX_TAPS)
}

/// Which body light shafts stream from (M6 V10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaftSource {
    Sun,
    /// The moon, while the sun is down and the moon up, on a tier with moon shafts.
    Moon,
}

/// Where a frame's shafts stream from (M6 V10): the body's direction, which body, and its share of the shafts'
/// light across the hand from the sun to the moon; and the storm deck between (M6 V16).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShaftToward {
    /// The body's direction, from the sky's disc.
    pub toward: Vec3,
    pub source: ShaftSource,
    /// The moon's share as the sun sets: 0 with the sun on the horizon, rising to 1 as it sinks through the
    /// degree below it ([`HORIZON_FADE`]), the mirror of the sun's own fade above it, so the sun's shafts leave
    /// as the moon's come. Always 1 for the sun.
    pub fade: f32,
    /// The storm deck as the sky paints it this frame (M6 V16, WGSL `ShaftUniforms::deck`): xy its noise's place
    /// over the camera in tiles, z the tiles a unit of a direction's lifted run crosses, w its cover; [`NO_DECK`]
    /// under a sky without one.
    pub deck: [f32; 4],
    /// The moon's glow light this frame (M6 V16b: `SkyUniforms::moon_glow`'s linear RGB, before exposure, her
    /// phase's lit share and any weather's lid already in it), which her shafts take their hue from and never
    /// outshine ([`moonlit`]). The sky paints twice this at her middle (`sky.wgsl`'s `glow`, halo and core), so
    /// the cap is half her painted peak; `None` for the sun, whose shafts are the key's as authored.
    pub glare: Option<Vec3>,
}

/// No storm deck between the shafts and their body (M6 V16): the mask reads open sky as it did.
pub(crate) const NO_DECK: [f32; 4] = [0.0; 4];

/// Relative luminance's weights, as `post.wgsl`'s `LUMA`.
const LUMA: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

impl ShaftSource {
    /// The body shafts stream from, with its direction and share: the sun's (`sun`), or the moon's while
    /// `moon_shafts` (the tier has them and the sky draws the moon's disc) and the sun is at or below the horizon
    /// and the moon above it; under no deck, and with no glare (the sky gives the moon's, [`ShaftToward::glare`]).
    pub(crate) fn choose(sun: Vec3, moon: Vec3, moon_shafts: bool) -> ShaftToward {
        if moon_shafts && sun.y <= 0.0 && moon.y > 0.0 {
            ShaftToward {
                toward: moon,
                source: Self::Moon,
                fade: horizon_fade(-sun.y),
                deck: NO_DECK,
                glare: None,
            }
        } else {
            ShaftToward { toward: sun, source: Self::Sun, fade: 1.0, deck: NO_DECK, glare: None }
        }
    }
}

/// The moon's shafts' light from a key asking `key` (its tint × strength, exposed) under a moon whose glow is
/// `glare` as exposed (M6 V16b): the glow's hue, at the key's luminance but never above the glow's own, so they
/// stream as a soft cool beam of the moon's light, never above half the glow the sky paints at her middle, and
/// fade with her phase and under a lid as the glow does. A moon without a glow (a new moon, a day's) streams
/// none. The exposure the caller applies is the authored one (`composite[0]`), not eye adaptation's (M6 V4,
/// written on the GPU within ±0.75 EV): at night the eye opens, so the cap holds; a frame where it closed could
/// show them up to about 1.68× the glow's light as shown.
/// A key tuned for a low sun asks far more light than the moon gives: unheld, her shafts washed the night sky
/// as brightly as the golden hour's, in the key's warm tint.
pub(crate) fn moonlit(key: Vec3, glare: Vec3) -> Vec3 {
    let (key, glare) = (key.max(Vec3::ZERO), glare.max(Vec3::ZERO));
    let lit = glare.dot(LUMA);
    if !(lit > 0.0 && lit.is_finite() && key.is_finite()) {
        return Vec3::ZERO;
    }
    glare * (key.dot(LUMA).min(lit) / lit)
}

/// The shafts a frame draws, before the sizes it records at: where the sun is, how far they reach, and their
/// light, faded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShaftFrame {
    /// The sun's place in texture coordinates (0 at the top-left, 1 at the bottom-right); it may be outside.
    pub uv: Vec2,
    /// How far they reach, in frame heights.
    pub length: f32,
    /// The frame's width over its height.
    pub aspect: f32,
    /// Their light at the sun, exposed and display-relative as bloom's is: strength × tint × the fades.
    pub light: Vec3,
    /// The view's rays (M6 V16): clip space at the near plane to a world direction, the camera's projection and
    /// its view's rotation inverted.
    pub rays: Mat4,
    /// The storm deck the mask reads its gaps from ([`ShaftToward::deck`]): [`NO_DECK`] without one, or on a
    /// tier whose world takes no cloud shadows.
    pub deck: [f32; 4],
}

impl ShaftFrame {
    /// The shafts of `shafts` for `camera` (unjittered) with the sun `toward` (from the sky's disc), of a frame
    /// `aspect` wide: `None` where they draw nothing, the sun behind the camera, set, or too far outside the
    /// frame, or the key asks for none.
    pub(crate) fn new(shafts: &LightShafts, camera: &CameraData, toward: Vec3, aspect: f32) -> Option<Self> {
        Self::lit(shafts, camera, toward, aspect, shafts.tint.max(Vec3::ZERO) * shafts.strength.max(0.0))
    }

    /// [`Self::new`] with `key` for the key's light (its tint × strength) before the fades: the moon's held to
    /// her glow ([`moonlit`]).
    fn lit(shafts: &LightShafts, camera: &CameraData, toward: Vec3, aspect: f32, key: Vec3) -> Option<Self> {
        if !shafts.drawn() || !toward.is_finite() || toward == Vec3::ZERO {
            return None;
        }
        let toward = toward.normalize();
        let length = shafts.length.min(MAX_SHAFT_LENGTH);
        // A direction is a point at infinity: w = 0.
        let clip = (camera.proj * camera.view) * toward.extend(0.0);
        if !(clip.w > 1e-6 && clip.is_finite()) {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        let uv = Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        let fade = margin_fade(uv, aspect, length) * horizon_fade(toward.y);
        let light = key * fade;
        // A direction has no place: the view's rotation alone, so the rays come out as directions.
        let rays = (camera.proj * Mat4::from_mat3(Mat3::from_mat4(camera.view))).inverse();
        (fade > 0.0 && uv.is_finite() && light.is_finite() && light.max_element() > 0.0).then_some(Self {
            uv,
            length,
            aspect,
            light,
            rays: if rays.is_finite() { rays } else { Mat4::IDENTITY },
            deck: NO_DECK,
        })
    }

    /// The shafts streaming from `toward` (M6 V10), faded by its share, with their source: `None` where they
    /// draw nothing, as [`ShaftFrame::new`], or the share is none. The deck between them is `toward`'s where
    /// `clouds` (M6 V16: the tier's world takes the deck's shadow), else none. The moon's light is held to her
    /// glare as the frame's `exposure` shows it (M6 V16b, [`moonlit`]): none from a moon without one.
    pub(crate) fn toward(
        shafts: &LightShafts,
        camera: &CameraData,
        toward: ShaftToward,
        aspect: f32,
        (clouds, exposure): (bool, f32),
    ) -> Option<(Self, ShaftSource)> {
        let frame = match toward.glare {
            None => Self::new(shafts, camera, toward.toward, aspect)?,
            Some(glare) => {
                let key = shafts.tint.max(Vec3::ZERO) * shafts.strength.max(0.0);
                Self::lit(shafts, camera, toward.toward, aspect, moonlit(key, glare * exposure.max(0.0)))?
            }
        };
        let fade = toward.fade.clamp(0.0, 1.0);
        let deck = deck(toward.deck).filter(|_| clouds).unwrap_or(NO_DECK);
        (fade > 0.0).then_some((Self { light: frame.light * fade, deck, ..frame }, toward.source))
    }

    /// Whether the mask reads the storm deck's gaps (M6 V16).
    pub(crate) fn has_deck(&self) -> bool {
        self.deck[3] > 0.0
    }

    /// The constants of a frame whose post input is `input` texels, with bloom's `intensity` (above 0: a frame
    /// draws shafts only with bloom). The light over the intensity is held within a bloom level's range, so the
    /// fused pass's `bloom × intensity` gives it back.
    pub(crate) fn uniforms(&self, input: (u32, u32), intensity: f32) -> ShaftUniforms {
        let mask = mask_size(input);
        let taps = taps(self.length, mask.1);
        let light = (self.light / intensity.max(1e-6)).clamp(Vec3::ZERO, Vec3::splat(BLOOM_MAX));
        ShaftUniforms {
            sun: [self.uv.x, self.uv.y, self.length, self.aspect],
            light: [light.x, light.y, light.z, taps as f32],
            mask: [1.0 / mask.0 as f32, 1.0 / mask.1 as f32, 0.0, 0.0],
            rays: self.rays.to_cols_array_2d(),
            deck: self.deck,
        }
    }
}

/// `deck` if the mask can read it (M6 V16): every value finite and a cover above 0, held to 1.
fn deck(deck: [f32; 4]) -> Option<[f32; 4]> {
    (deck.iter().all(|value| value.is_finite()) && deck[3] > 0.0)
        .then(|| [deck[0], deck[1], deck[2], deck[3].min(1.0)])
}

/// The mask's size for post's input of `input` texels.
pub(crate) fn mask_size(input: (u32, u32)) -> (u32, u32) {
    (input.0.div_ceil(MASK_DIVISOR).max(1), input.1.div_ceil(MASK_DIVISOR).max(1))
}

/// The march's.
pub(crate) fn march_size(input: (u32, u32)) -> (u32, u32) {
    (input.0.div_ceil(MARCH_DIVISOR).max(1), input.1.div_ceil(MARCH_DIVISOR).max(1))
}

/// 1 with the sun in frame, falling smoothly to 0 as it leaves, over `length` frame heights past the edge.
fn margin_fade(uv: Vec2, aspect: f32, length: f32) -> f32 {
    let outside = Vec2::new((uv.x.clamp(0.0, 1.0) - uv.x) * aspect, uv.y.clamp(0.0, 1.0) - uv.y).length();
    smoothstep(1.0 - outside / length.max(1e-6))
}

/// 1 with the sun a degree or more above the horizon, falling smoothly to 0 at it.
fn horizon_fade(sine: f32) -> f32 {
    smoothstep(sine / HORIZON_FADE)
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The shafts' constants (WGSL `ShaftUniforms` in `post_shafts.wgsl`, group 0 binding 4).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct ShaftUniforms {
    /// xy: the sun's place in texture coordinates; z: the shafts' length in frame heights; w: the aspect.
    pub sun: [f32; 4],
    /// rgb: their light over bloom's intensity, faded; w: the march's taps.
    pub light: [f32; 4],
    /// xy: one mask texel in texture coordinates.
    pub mask: [f32; 4],
    /// The view's rays (M6 V16): clip space at the near plane to a world direction, by columns.
    pub rays: [[f32; 4]; 4],
    /// The storm deck as the sky paints it (M6 V16, [`ShaftToward::deck`]), [`NO_DECK`] without one.
    pub deck: [f32; 4],
}

/// One of the shafts' three pipelines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShaftPass {
    Mask,
    March,
    /// Bloom's top up level with the shafts added.
    Up,
}

impl ShaftPass {
    pub(super) const ALL: [Self; 3] = [Self::Mask, Self::March, Self::Up];

    /// Its pipeline's name and its fragment shader's entry point.
    pub(super) const fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Mask => (MASK_PASS, "fs_shaft_mask"),
            Self::March => (MARCH_PASS, "fs_shaft_march"),
            Self::Up => ("bloom up with shafts", "fs_bloom_up_shafts"),
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Mat4;

    use super::*;

    const EVENING: LightShafts = LightShafts { strength: 0.6, tint: Vec3::new(1.0, 0.7, 0.4), length: 0.6 };

    /// A camera at the origin looking down −Z, 16:9.
    fn camera() -> CameraData {
        CameraData {
            view: Mat4::IDENTITY,
            proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(
                60f32.to_radians(),
                16.0 / 9.0,
                0.1,
            ),
            position: Vec3::ZERO,
        }
    }

    /// The sun `yaw` degrees right of the view's axis and `pitch` above the horizon.
    fn sun(yaw: f32, pitch: f32) -> Vec3 {
        let (yaw, pitch) = (yaw.to_radians(), pitch.to_radians());
        Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), -yaw.cos() * pitch.cos())
    }

    fn frame(yaw: f32, pitch: f32) -> Option<ShaftFrame> {
        ShaftFrame::new(&EVENING, &camera(), sun(yaw, pitch), 16.0 / 9.0)
    }

    /// The moon is the source only on a tier with moon shafts, with the sun at or below the horizon and the moon
    /// above it (M6 V10); otherwise the sun is, as before.
    #[test]
    fn the_moon_streams_shafts_only_with_the_sun_down_and_itself_up() {
        let (up, down) = (Vec3::new(0.0, 0.5, -1.0).normalize(), Vec3::new(0.0, -0.2, -1.0).normalize());
        let picks = |sun, moon, on| {
            let toward = ShaftSource::choose(sun, moon, on);
            (toward.toward, toward.source)
        };
        assert_eq!(picks(down, up, true), (up, ShaftSource::Moon));
        assert_eq!(picks(down, up, false), (down, ShaftSource::Sun), "a tier without them");
        assert_eq!(picks(up, up, true), (up, ShaftSource::Sun), "the sun up");
        assert_eq!(picks(down, down, true), (down, ShaftSource::Sun), "the moon down too");
        let horizon = Vec3::new(0.0, 0.0, -1.0);
        assert_eq!(picks(horizon, up, true).1, ShaftSource::Moon, "the sun on the horizon");
        assert_eq!(ShaftSource::choose(horizon, up, true).fade, 0.0, "its share none yet");
        assert_eq!(ShaftSource::choose(down, up, true).fade, 1.0, "the sun well down");
        assert_eq!(ShaftSource::choose(up, up, true).fade, 1.0, "the sun's own");
    }

    /// With the moon up and in frame as the sun sets beside it, the shafts' light never jumps: the sun's fade
    /// out above the horizon and the moon's fade in below it meet at nothing (the BLOCKER of V10's review). The
    /// moon is handed over as the sky hands her, with her glow (M6 V16b), so her side is her own light.
    #[test]
    fn the_hand_from_a_setting_sun_to_a_risen_moon_is_continuous() {
        let moon = sun(-15.0, 20.0);
        let glow = Vec3::new(0.06, 0.08, 0.15);
        let light = |pitch: f32| {
            let toward = ShaftSource::choose(sun(15.0, pitch), moon, true);
            let glare = (toward.source == ShaftSource::Moon).then_some(glow);
            ShaftFrame::toward(&EVENING, &camera(), ShaftToward { glare, ..toward }, 16.0 / 9.0, (false, 1.0))
                .map_or(0.0, |(frame, _)| frame.light.dot(LUMA))
        };
        let key = EVENING.tint * EVENING.strength;
        let (sun_full, moon_full) = (key.dot(LUMA), moonlit(key, glow).dot(LUMA));
        assert!(moon_full > 0.0 && moon_full < sun_full, "her light, not the key's");
        assert!(
            (light(10.0) - sun_full).abs() < 1e-5 && (light(-10.0) - moon_full).abs() < 1e-5,
            "both whole away from it"
        );
        let mut last = light(3.0);
        for step in 1..=600 {
            let pitch = 3.0 - step as f32 * 0.01;
            let now = light(pitch);
            assert!((now - last).abs() < 0.03, "jumps at {pitch}: {last} to {now}");
            last = now;
        }
        assert!(light(0.0) < 1e-6, "none with the sun on the horizon");
    }

    /// The moon's shafts (M6 V16b) take her glow's hue at the key's luminance, never above the glow's own as the
    /// frame's exposure shows it; they dim with it (her phase, a lid) and a moon without one streams none. The
    /// sun's stay the key's.
    #[test]
    fn the_moons_shafts_take_her_glow_and_never_outshine_it() {
        let glow = Vec3::new(0.06, 0.08, 0.15);
        let key = EVENING.tint * EVENING.strength;
        let held = moonlit(key, glow);
        assert!((held.dot(LUMA) - glow.dot(LUMA)).abs() < 1e-6, "the warm key asks more: held to the glow");
        assert!((held / held.z - glow / glow.z).abs().max_element() < 1e-5, "in the glow's hue");
        assert!(held.z > held.x, "cool");
        let faint = Vec3::new(0.02, 0.02, 0.01);
        let bright = Vec3::splat(4.0);
        assert!(
            (moonlit(faint, bright).dot(LUMA) - faint.dot(LUMA)).abs() < 1e-6,
            "a faint key keeps its own"
        );
        assert_eq!(moonlit(key, Vec3::ZERO), Vec3::ZERO, "no glow, none");
        assert_eq!(moonlit(key, Vec3::NAN), Vec3::ZERO);
        let moon = sun(-10.0, 20.0);
        let under = |glare: Option<Vec3>, exposure: f32| {
            let toward = ShaftToward { glare, ..ShaftSource::choose(sun(0.0, -20.0), moon, true) };
            ShaftFrame::toward(&EVENING, &camera(), toward, 16.0 / 9.0, (false, exposure))
                .map(|(frame, source)| (frame.light, source))
        };
        let (light, source) = under(Some(glow), 1.0).expect("in frame");
        assert_eq!(source, ShaftSource::Moon);
        assert!((light - held).abs().max_element() < 1e-6, "{light} against {held}");
        let (doubled, _) = under(Some(glow), 2.0).expect("in frame");
        assert!((doubled - held * 2.0).abs().max_element() < 1e-6, "the glow as exposed");
        let (half, _) = under(Some(glow * 0.5), 1.0).expect("in frame");
        assert!((half - held * 0.5).abs().max_element() < 1e-6, "a half-lit moon's half");
        assert!(under(Some(Vec3::ZERO), 1.0).is_none(), "a new moon draws no frame");
        // The sun carries no glare: the key's light, as before.
        let toward = ShaftSource::choose(sun(0.0, 10.0), moon, true);
        let (frame, _) =
            ShaftFrame::toward(&EVENING, &camera(), toward, 16.0 / 9.0, (false, 4.0)).expect("up");
        assert!((frame.light - key).abs().max_element() < 1e-5);
    }

    #[test]
    fn the_sun_lands_where_the_view_sees_it_and_shines_in_frame() {
        let ahead = frame(0.0, 10.0).expect("the sun ahead");
        assert!((ahead.uv.x - 0.5).abs() < 1e-5 && ahead.uv.y < 0.5, "{:?}", ahead.uv);
        // In frame and well above the horizon: the whole light.
        assert!((ahead.light - EVENING.tint * EVENING.strength).abs().max_element() < 1e-5);
        // Right of the axis lands right of the middle.
        assert!(frame(20.0, 10.0).expect("in frame").uv.x > 0.5);
    }

    #[test]
    fn shafts_fade_as_the_sun_leaves_the_frame_and_are_gone_behind_the_camera() {
        // The frame's half-width is about 46 degrees: past it the light falls, continuously, to none.
        let mut last = f32::MAX;
        for step in 0..=240 {
            let yaw = 40.0 + step as f32 * 0.25;
            let light = frame(yaw, 10.0).map_or(0.0, |frame| frame.light.x);
            assert!(light <= last + 1e-6, "rises at {yaw}");
            assert!(last == f32::MAX || last - light < 0.03, "jumps at {yaw}: {last} to {light}");
            last = light;
        }
        assert_eq!(last, 0.0, "gone well outside the frame");
        // Beside and behind the camera: nothing, and no frame (no pass records).
        assert!(frame(90.0, 10.0).is_none());
        assert!(frame(180.0, 10.0).is_none());
        assert!(frame(120.0, 10.0).is_none());
    }

    #[test]
    fn shafts_fade_as_the_sun_sets_and_are_gone_under_the_horizon() {
        let full = frame(0.0, 5.0).expect("up").light.x;
        let low = frame(0.0, 0.5).expect("just up").light.x;
        assert!(low > 0.0 && low < full, "{low} {full}");
        assert!(frame(0.0, 0.0).is_none());
        assert!(frame(0.0, -3.0).is_none());
        // A degree up, the whole light.
        assert!((frame(0.0, 1.01).expect("up").light.x - full).abs() < 1e-5);
    }

    #[test]
    fn a_key_asking_for_none_draws_none() {
        let none = [
            LightShafts::NONE,
            LightShafts { strength: 0.0, ..EVENING },
            LightShafts { length: 0.0, ..EVENING },
            LightShafts { tint: Vec3::ZERO, ..EVENING },
        ];
        for shafts in none {
            assert!(ShaftFrame::new(&shafts, &camera(), sun(0.0, 10.0), 1.0).is_none(), "{shafts:?}");
        }
        assert!(ShaftFrame::new(&EVENING, &camera(), Vec3::ZERO, 1.0).is_none());
        assert!(ShaftFrame::new(&EVENING, &camera(), Vec3::NAN, 1.0).is_none());
    }

    #[test]
    fn taps_follow_the_length_and_the_mask() {
        // 1 080 rows: a mask of 135; shafts 0.6 tall cross 81 of its texels.
        assert_eq!(taps(0.6, mask_size((1920, 1080)).1), 81);
        assert_eq!(taps(1.0, 135), 135);
        assert_eq!(taps(0.01, 135), MIN_TAPS);
        assert_eq!(taps(1.0, 400), MAX_TAPS);
        assert_eq!(taps(2.0, 135), 135, "held to the longest length");
        assert_eq!(mask_size((1921, 1081)), (241, 136));
        assert_eq!(march_size((1920, 1080)), (480, 270));
    }

    #[test]
    fn the_shader_holds_the_same_tap_range_and_constants_size() {
        let source = include_str!("../../shaders/post_shafts.wgsl");
        assert!(source.contains(&format!("const SHAFT_MIN_TAPS: u32 = {MIN_TAPS}u;")));
        assert!(source.contains(&format!("const SHAFT_MAX_TAPS: u32 = {MAX_TAPS}u;")));
        assert_eq!(size_of::<ShaftUniforms>(), 128);
    }

    #[test]
    fn the_light_over_bloom_is_finite_and_gives_the_light_back() {
        let ahead = frame(0.0, 10.0).expect("ahead");
        for intensity in [0.05, 0.3, 1.0, 16.0] {
            let uniforms = ahead.uniforms((1920, 1080), intensity);
            let back = Vec3::from_slice(&uniforms.light[..3]) * intensity;
            assert!((back - ahead.light).abs().max_element() < 1e-5, "{intensity}");
        }
        // Held within a bloom level's range at an intensity that rounds to nothing.
        let held = ahead.uniforms((1920, 1080), 0.0);
        assert!(held.light[..3].iter().all(|&light| light.is_finite() && light <= BLOOM_MAX));
        let uniforms = ahead.uniforms((1920, 1080), 1.0);
        assert_eq!(uniforms.light[3], 81.0);
        assert_eq!(uniforms.mask[..2], [1.0 / 240.0, 1.0 / 135.0]);
        assert_eq!(uniforms.sun[2..], [0.6, 16.0 / 9.0]);
    }

    /// The shipped storm's deck (650 m up) over a camera 2 m up, a quarter covered, its noise somewhere in a tile.
    const DECK: [f32; 4] = [0.37, 0.81, 648.0 / 2_400.0, 0.25];

    /// The view's rays take a point of the frame back to the direction it shows (M6 V16): the sun's place to the
    /// sun, as the mask's `rays × (uv × 2 − 1, 1 − v × 2, 1, 1)` reads them.
    #[test]
    fn the_rays_take_the_suns_place_back_to_the_sun() {
        let camera = CameraData {
            view: glam::camera::rh::view::look_to_mat4(Vec3::new(30.0, 2.0, -5.0), sun(25.0, 12.0), Vec3::Y),
            ..camera()
        };
        for (yaw, pitch) in [(20.0, 5.0), (40.0, 18.0), (5.0, 30.0)] {
            let toward = sun(yaw, pitch);
            let frame = ShaftFrame::new(&EVENING, &camera, toward, 16.0 / 9.0).expect("in frame");
            let rays = Mat4::from_cols_array_2d(&frame.uniforms((1920, 1080), 1.0).rays);
            let ray = rays * glam::Vec4::new(frame.uv.x * 2.0 - 1.0, 1.0 - frame.uv.y * 2.0, 1.0, 1.0);
            let back = (ray.truncate() / ray.w).normalize();
            assert!((back - toward).length() < 1e-4, "{yaw}, {pitch}: {back} against {toward}");
        }
    }

    /// The deck reaches the mask only on a tier whose world takes the deck's shadow, and only a deck it can
    /// read: finite, with some cover, held to a whole lid (M6 V16).
    #[test]
    fn the_mask_reads_a_deck_only_where_the_world_takes_its_shadow() {
        let under = |deck: [f32; 4], clouds: bool| {
            let toward = ShaftToward { deck, ..ShaftSource::choose(sun(0.0, 10.0), Vec3::NEG_Y, false) };
            let (frame, _) =
                ShaftFrame::toward(&EVENING, &camera(), toward, 16.0 / 9.0, (clouds, 1.0)).expect("drawn");
            (frame.has_deck(), frame.uniforms((1920, 1080), 1.0).deck)
        };
        assert_eq!(under(DECK, true), (true, DECK));
        assert_eq!(under(DECK, false), (false, NO_DECK), "a tier without cloud shadows");
        assert_eq!(under(NO_DECK, true), (false, NO_DECK), "no deck");
        assert_eq!(under([0.3, 0.2, 0.27, 1.5], true).1[3], 1.0, "held to a lid");
        assert_eq!(under([f32::NAN, 0.2, 0.27, 0.5], true), (false, NO_DECK));
        assert_eq!(under([0.3, 0.2, f32::INFINITY, 0.5], true), (false, NO_DECK));
        // The source's own choice carries none.
        assert_eq!(ShaftSource::choose(sun(0.0, 10.0), Vec3::Y, true).deck, NO_DECK);
    }

    /// The share of the sky toward `dir` the deck `deck` leaves open: the CPU twin of `clouds.wgsl`'s `deck_open`.
    fn deck_open(dir: Vec3, deck: [f32; 4]) -> f32 {
        use crate::shadows::clouds::{self, GAP, LIFT};
        let lift = (dir.y + LIFT).max(0.5 * LIFT);
        let at = Vec2::new(dir.x, dir.z) / lift * deck[2] + Vec2::new(deck[0], deck[1]);
        let at = at - at.floor();
        let covered = clouds::covered(clouds::body((at.x, at.y)), deck[3]);
        1.0 - covered * clouds::smoothstep(GAP.0, GAP.1, dir.y)
    }

    /// Directions over the sky: `count` of them by a fixed sequence, from the horizon to the zenith.
    fn skyward(count: usize) -> Vec<Vec3> {
        let mut state = 0x2545_F491_u32;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32
        };
        (0..count)
            .map(|_| {
                let (yaw, height) = (next() * std::f32::consts::TAU, next() * next());
                Vec3::new(
                    yaw.cos() * (1.0 - height * height).sqrt(),
                    height,
                    yaw.sin() * (1.0 - height * height).sqrt(),
                )
            })
            .collect()
    }

    /// Under a broken deck the sky's gaps are open and its body closed, however thin; toward the horizon the deck
    /// thins away as the sky paints it; more cover never opens more; and a whole lid closes all the sky above the
    /// horizon's band (M6 V16).
    #[test]
    fn the_deck_opens_the_sky_only_in_its_gaps() {
        let directions = skyward(4_096);
        let open = |deck: [f32; 4]| directions.iter().map(|&dir| deck_open(dir, deck)).collect::<Vec<_>>();
        let broken = open(DECK);
        let gaps = broken.iter().filter(|&&open| open == 1.0).count();
        let closed = broken.iter().filter(|&&open| open < 0.01).count();
        assert!(
            gaps > directions.len() / 5 && closed > directions.len() / 20,
            "{gaps} open, {closed} closed"
        );
        let thicker = open([DECK[0], DECK[1], DECK[2], 0.5]);
        assert!(thicker.iter().zip(&broken).all(|(thicker, broken)| thicker <= broken), "more cover");
        let lid = open([DECK[0], DECK[1], DECK[2], 1.0]);
        for (dir, open) in directions.iter().zip(&lid) {
            if dir.y >= GAP_TOP {
                assert_eq!(*open, 0.0, "a lid over {dir}");
            }
        }
        // Under the deck's edge, its band open whatever the cover.
        assert_eq!(deck_open(Vec3::new(0.0, 0.01, -1.0).normalize(), [0.0, 0.0, DECK[2], 1.0]), 1.0);
    }

    /// The top of the band the painted deck thins over toward the horizon.
    const GAP_TOP: f32 = crate::shadows::clouds::GAP.1;

    /// `clouds.wgsl`'s `deck_open`, which the mask reads (M6 V16), is its CPU twin on the GPU within 1e-4, over
    /// the sky under decks broken, closing and whole, and nothing without a deck reaches it: the mask's branch
    /// passes it by, which `tests/gpu/shafts.rs` holds to the byte.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_shaders_deck_matches_its_twin() {
        let wgsl = format!(
            "struct DeckTest {{ deck: vec4<f32> }}\n@group(0) @binding(0) var<uniform> test: DeckTest;\n{}",
            crate::shaders::ShaderFile::Clouds.compiled_in()
        );
        let directions = skyward(2_048);
        let inputs: Vec<[f32; 4]> = directions.iter().map(|dir| [dir.x, dir.y, dir.z, 0.0]).collect();
        let evaluator = crate::shaders::GpuEvaluator::new(
            &wgsl,
            Some(size_of::<[f32; 4]>()),
            "vec4<f32>(deck_open(input.xyz, test.deck), 0.0, 0.0, 0.0)",
            inputs.len(),
        );
        let (mut open, mut closed) = (0, 0);
        for deck in [DECK, [0.999, 0.001, 0.4, 0.6], [0.0, 0.5, 0.1, 1.0]] {
            let results = evaluator.evaluate(Some(bytemuck::cast_slice(&deck)), &inputs);
            for (dir, result) in directions.iter().zip(&results) {
                let expected = deck_open(*dir, deck);
                assert!(
                    (result[0] - expected).abs() <= 1e-4,
                    "{dir} {deck:?}: {} against {expected}",
                    result[0]
                );
                open += usize::from(expected == 1.0);
                closed += usize::from(expected < 0.01);
            }
        }
        assert!(open > 500 && closed > 500, "{open} open, {closed} closed");
    }
}
