//! Glare (M6 V15, spec §5.12 "Glare"): a soft star of streaks about the frame's point-like bright lights, over the
//! bloom's halo, as the reference games draw them. In the shipped scenes the enemy's glowing eyes throw a star, and
//! so do the nature walk's lamp heads (M6 V10b); the lanterns, glowing areas, throw none.
//!
//! - **Where the arms are made:** in bloom's up pass at the level whose height is the first from the quarter at
//!   most [`ROWS`] rows ([`level`]: the quarter up to 720 rows of post's input, the eighth at 1080 and 1440), so the
//!   star keeps about the same share of the frame at every size; drawn by `fs_bloom_up_glare` in place of
//!   `fs_bloom_up` at that level: the same tent and scatter, then the arms added. So glare takes no render target and
//!   no pass of its own, and its one pipeline is that twin, built with the renderer on a tier that has it
//!   ([`GlareSettings`]: Desktop-High and Desktop-Low) and on no other.
//! - **What throws arms:** each arm's taps read that level's down texture, which is the bloom chain's prefiltered
//!   bright pass, exposed by the exposure post's constants hold (eye adaptation's, M6 V4, where the tier has it)
//!   and past bloom's own threshold, then blurred down to the level. Only point-like light counts: a tap's
//!   brightness less [`SURROUND`] times its surround's, the next level's up result the same pass reads (a wider blur
//!   of the same light, so free), past [`THRESHOLD`]. A flat bright area (a lamp's pool, a lit wall, a lantern, the
//!   sky) and its edges throw nothing; a point-like light about 10 to 40 output pixels across at 640 × 360 (a
//!   glowing eye) throws a full star, and one much under 10 throws none (the prefilter's average and the threshold
//!   take it). The surround is that up result, `mix(down, wider, scatter)`, so the mask moves with bloom's
//!   `scatter`: under a key with a low scatter (0.35) the surround is more of the level's own light, and the same
//!   light is less point-like than under a high one (0.8). The tap's whole colour is scaled, so a source throws arms
//!   in its own tint and one under it throws none, and an exposure offset moves which sources do, as it moves bloom.
//! - **The star:** the tier's arms ([`GlareSettings::arms`]: 4, 6 or 8, evenly round, the first pointing up the
//!   frame), each [`TAPS`] taps out to the tier's length in frame heights, weighed `(1 − j / (TAPS + 1))²` from the
//!   pixel out, so an arm fades to nothing at its tip; times [`GAIN`].
//! - **How it reaches the frame:** the up level carries the arms on up the chain as it carries the light of its
//!   own size, `scatter` of it a level, and the fused pass adds them with bloom, `× intensity`, before the vignette
//!   and the tone curve: graded with the frame, so they never white it out. A frame without bloom's chain (no
//!   intensity) draws none, and the chain must reach the quarter's next level.
//! - **Off** (Mobile-High and Mobile-Low, a capture unless it asks, `--glare off`): nothing built and nothing
//!   drawn, so the frame is the one without glare, byte for byte.

use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};

/// The most rows the level that makes the arms has, where the chain has one that small (`glare::level`).
pub const ROWS: u32 = 180;
/// The taps an arm takes from the pixel out, each two bilinear reads (the light and its surround).
pub const TAPS: u32 = 6;
/// How many times its surround's brightness a tap's must be before its light counts as a point's.
pub const SURROUND: f32 = 3.0;
/// The point-like light of the chosen level's down texture (exposed, past bloom's threshold, blurred, less its surround)
/// past which a tap throws arms.
pub const THRESHOLD: f32 = 0.5;
/// What an arm's light is scaled by, before the chain carries it to the frame.
pub const GAIN: f32 = 0.6;
/// The longest arm, in frame heights.
pub const MAX_LENGTH: f32 = 0.5;

/// `post.wgsl`'s pipeline-overridable constants for the glare's up pass: the arms, their length, the threshold
/// and the gain.
pub(crate) const ARMS_CONSTANT: &str = "GLARE_ARMS";
pub(crate) const LENGTH_CONSTANT: &str = "GLARE_LENGTH";
pub(crate) const THRESHOLD_CONSTANT: &str = "GLARE_THRESHOLD";
pub(crate) const GAIN_CONSTANT: &str = "GLARE_GAIN";

/// A tier's glare ([`RenderSettings::glare`](crate::RenderSettings::glare)): how many arms its star has and how far
/// they reach. Off, the default, has none: no pipeline and nothing drawn.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(deny_unknown_fields)]
pub struct GlareSettings {
    /// The star's arms: 0 for none, or 4, 6 or 8.
    pub arms: u32,
    /// How far an arm reaches from its source, in frame heights, up to `MAX_LENGTH` (0.5).
    pub length: f32,
}

impl GlareSettings {
    /// None.
    pub const OFF: Self = Self { arms: 0, length: 0.0 };

    /// Whether it draws anything: arms of some length.
    pub fn on(self) -> bool {
        self.arms > 0 && self.length > 0.0 && self.validate().is_ok()
    }

    pub(super) fn draws(self, levels: u32) -> bool {
        self.on() && levels > 2
    }

    /// The tier table's check: arms 0, 4, 6 or 8, and a length within its range.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !matches!(self.arms, 0 | 4 | 6 | 8) {
            return Err(("glare.arms", "must be 0, 4, 6 or 8"));
        }
        if !(0.0..=MAX_LENGTH).contains(&self.length) {
            return Err(("glare.length", "must be within 0..=0.5"));
        }
        Ok(())
    }

    /// The glare pipeline's override constants.
    pub(crate) fn constants(self) -> [(&'static str, f64); 4] {
        [
            (ARMS_CONSTANT, f64::from(self.arms)),
            (LENGTH_CONSTANT, f64::from(self.length)),
            (THRESHOLD_CONSTANT, f64::from(THRESHOLD)),
            (GAIN_CONSTANT, f64::from(GAIN)),
        ]
    }

    /// The bilinear reads the arms take a frame at `width × height` post's input on a chain of `levels` (R9): the
    /// chosen level's texels (`glare::level`), rounded up as the chain's levels are, times the arms' taps, two reads a
    /// tap (the light and its surround).
    pub fn reads(self, (width, height): (u32, u32), levels: u32) -> u64 {
        if !self.draws(levels) {
            return 0;
        }
        let divisor = 2 << level(height, levels);
        let texels = u64::from(width.div_ceil(divisor)) * u64::from(height.div_ceil(divisor));
        texels.saturating_mul(u64::from(self.arms * TAPS * 2))
    }
}

/// The bloom chain's level whose up pass makes the arms, for post's input `height` rows high on a chain of `levels`
/// (level `i` is `1 / 2^(i + 1)` of the input): the first from the quarter whose rows are at most [`ROWS`], and at
/// most the one before the chain's last, since the surround is the next level's. So the quarter up to 720 rows, the
/// eighth at 1080 and 1440, the sixteenth at 2160: the arms' level keeps 90 to 180 rows, and the star about the
/// same share of the frame. A chain under three levels draws no arms.
pub(crate) fn level(height: u32, levels: u32) -> usize {
    let mut level = 1;
    while level + 2 < levels as usize && height.div_ceil(2 << level) > ROWS {
        level += 1;
    }
    level
}

// Settings can be constructed before validation. Keep equality reflexive even
// for a nonfinite input, while preserving equality of signed zeros.
impl PartialEq for GlareSettings {
    fn eq(&self, other: &Self) -> bool {
        self.arms == other.arms
            && (self.length == other.length || (self.length.is_nan() && other.length.is_nan()))
    }
}

impl Eq for GlareSettings {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_stars_of_a_bounded_length_pass_the_check() {
        for arms in [0, 4, 6, 8] {
            assert!(GlareSettings { arms, length: 0.1 }.validate().is_ok(), "{arms}");
        }
        for arms in [1, 2, 3, 5, 7, 9, 16] {
            assert_eq!(GlareSettings { arms, length: 0.1 }.validate().unwrap_err().0, "glare.arms", "{arms}");
        }
        for length in [-0.01, 0.51, f32::NAN, f32::INFINITY] {
            let invalid = GlareSettings { arms: 4, length };
            assert_eq!(invalid, invalid);
            assert!(!invalid.on());
            assert_eq!(invalid.validate().unwrap_err().0, "glare.length", "{length}");
        }
        assert!(!GlareSettings::OFF.on() && GlareSettings::default() == GlareSettings::OFF);
        assert!(!GlareSettings { arms: 4, length: 0.0 }.on() && !GlareSettings { arms: 0, length: 0.1 }.on());
        assert!(GlareSettings { arms: 4, length: 0.1 }.on());
    }

    #[test]
    fn the_level_keeps_at_most_180_rows_from_the_quarter_and_short_of_the_chains_last() {
        // The quarter at the goldens' 640 × 360 and at 720 rows; the eighth at 1080 and 1440; the sixteenth at 2160.
        for (height, expected) in [(360, 1), (720, 1), (1080, 2), (1440, 2), (2160, 3)] {
            assert_eq!(level(height, 5), expected, "{height} rows");
        }
        // Held short of the chain's last level, whose up result is the surround.
        assert_eq!(level(2160, 4), 2);
        assert_eq!(level(1440, 3), 1);
    }

    #[test]
    fn the_reads_are_the_levels_texels_times_the_arms_taps_twice() {
        // Desktop-High's 2560 × 1440 at an eighth is 320 × 180; six arms of six taps, two reads each.
        assert_eq!(GlareSettings { arms: 6, length: 0.12 }.reads((2560, 1440), 5), 320 * 180 * 72);
        // Desktop-Low's 1920 × 1080 at an eighth is 240 × 135; four arms.
        assert_eq!(GlareSettings { arms: 4, length: 0.1 }.reads((1920, 1080), 5), 240 * 135 * 48);
        // The goldens' 640 × 360 at a quarter, and rounded up, as the chain's levels are.
        assert_eq!(GlareSettings { arms: 6, length: 0.12 }.reads((640, 360), 5), 160 * 90 * 72);
        assert_eq!(GlareSettings { arms: 4, length: 0.1 }.reads((1921, 1081), 5), 241 * 136 * 48);
        assert_eq!(GlareSettings::OFF.reads((1920, 1080), 5), 0);
        assert_eq!(GlareSettings { arms: 4, length: 0.0 }.reads((1920, 1080), 5), 0);
        for levels in 0..3 {
            assert_eq!(GlareSettings { arms: 4, length: 0.1 }.reads((1920, 1080), levels), 0);
        }
    }

    #[test]
    fn the_constants_name_the_shaders_overrides() {
        let source = include_str!("../../shaders/post.wgsl");
        let star = GlareSettings { arms: 6, length: 0.12 };
        for (name, _) in star.constants() {
            assert!(source.contains(&format!("override {name}:")), "{name}");
        }
        assert!(source.contains(&format!("const GLARE_TAPS: f32 = {TAPS}.0;")), "the arms' taps");
        assert!(source.contains(&format!("const GLARE_SURROUND: f32 = {SURROUND:?};")), "the surround");
    }
}
