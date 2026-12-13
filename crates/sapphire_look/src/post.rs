//! Plain-data post-processing input (rule R4): the frame packet's `post`. Everything here is
//! `Copy` data extraction fills once per frame; from M1 W1 on, the time-of-day system resolves it
//! from its keys, and the world's effect stack resolves the screen effects. The renderer's `post`
//! module draws it.

use glam::{Vec2, Vec3};

/// The most gradient ("para") layers a frame composites ([`PostParams::gradients`]).
pub const MAX_GRADIENT_LAYERS: usize = 4;

/// What post-processing does to one frame: exposure, bloom, the tone curve and grade, the
/// vignette, and (M1 P2) the anime compositing layers over them: the diffusion glow, the
/// characters' own bloom, gradient ("para") layers and a lens flare from the sun, plus the
/// player's sharpening. [`PostParams::default`] is Sapphire's default anime look, as post drew
/// it before the compositing layers: it has none of them ([`Self::plain`]).
///
/// The renderer compares this with the previous frame's by value. A change to `tone_curve`,
/// either grade or `filter_strength` re-bakes a grading LUT, a few milliseconds of CPU
/// spread over the job pool, so those are meant to change at keys (a time-of-day key, a zone,
/// a settings slider) rather than every frame. `grade_blend` and everything else animate for
/// free.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostParams {
    /// Exposure in stops, applied to the scene before bloom and the tone curve (0 is ×1).
    pub exposure: f32,
    pub bloom: BloomParams,
    /// Scene-linear to display, shared by both grades.
    pub tone_curve: ToneCurve,
    /// The grade baked into LUT A.
    pub grade_a: ColorGrade,
    /// The grade baked into LUT B: the next time-of-day key, or a zone's override. Not baked
    /// or sampled while `grade_blend` is 0.
    pub grade_b: ColorGrade,
    /// 0 shows grade A alone and 1 grade B alone; in between, the two LUTs' outputs blend.
    pub grade_blend: f32,
    /// The player's color-filter strength, 0 to 1, as both target games offer: 0 is the neutral
    /// grade (the tone curve alone) and 1 the full grade. It scales the gradient layers'
    /// opacity too: they are the picture's other color filter.
    pub filter_strength: f32,
    pub vignette: Vignette,
    /// The wide, soft glow screened over the graded frame (M1 P2).
    pub diffusion: Diffusion,
    /// How characters bloom, relative to the world (M1 P2).
    pub character_bloom: CharacterBloom,
    /// Screen-space gradient ("para") layers over the graded frame, composited in order
    /// (M1 P2). Layers with no opacity are skipped.
    pub gradients: [GradientLayer; MAX_GRADIENT_LAYERS],
    /// Sprites along the axis from the sun through the middle of the frame (M1 P2).
    pub lens_flare: LensFlare,
    /// Light shafts from a low sun (M5 L13), as time of day keys them. [`LightShafts::NONE`], the default, draws
    /// none and costs nothing; a tier without shafts ignores them.
    pub shafts: LightShafts,
    /// The player's sharpening, 0 (off) to 1: contrast-adaptive sharpening (RCAS) in the fused
    /// pass (M1 P2). Off by default: after temporal AA it moves the image away from 4× MSAA
    /// and draws halos along outlines (spec §5.12, "As built (M1 R7)" and "(M1 P2)").
    pub sharpening: f32,
    /// Combat's screen effects for this frame (M1 P3; look pillar 8), resolved by the world's
    /// effect stack from what gameplay pushed: radial blur, chromatic aberration, inversion, a
    /// duotone and speed lines. [`PostEffects::NONE`], the default, draws none and costs
    /// nothing.
    pub effects: PostEffects,
    /// Depth of field (M5 L8): where the frame is sharp and how soft it goes in front of and behind
    /// that, as a timeline's shot keys it. [`Focus::NONE`], the default, blurs nothing and costs
    /// nothing; a tier without depth of field ignores it.
    pub focus: Focus,
}

impl Default for PostParams {
    /// A clean, bright anime grade: authored colors at their own brightness, a little more
    /// saturated, a late shoulder, and bloom only on what is genuinely brighter than lit white.
    fn default() -> Self {
        let grade = ColorGrade {
            saturation: 1.15,
            contrast: 1.05,
            // Slightly lifted, cool shadows, as cel animation paints them.
            lift: Vec3::new(0.0, 0.005, 0.015),
            ..ColorGrade::NEUTRAL
        };
        Self {
            exposure: 0.0,
            bloom: BloomParams::default(),
            tone_curve: ToneCurve::default(),
            grade_a: grade,
            grade_b: grade,
            grade_blend: 0.0,
            filter_strength: 1.0,
            vignette: Vignette::default(),
            diffusion: Diffusion::NONE,
            character_bloom: CharacterBloom::NEUTRAL,
            gradients: [GradientLayer::NONE; MAX_GRADIENT_LAYERS],
            lens_flare: LensFlare::NONE,
            shafts: LightShafts::NONE,
            sharpening: 0.0,
            effects: PostEffects::NONE,
            focus: Focus::NONE,
        }
    }
}

impl PostParams {
    /// The vignette the frame draws: the day's, with the screen effects' tint over it (M6 W27). The corners go as far
    /// as both together, and the color and where it starts mix by each one's share of that. With no tint it's the
    /// day's exactly.
    #[must_use]
    pub fn shown_vignette(&self) -> Vignette {
        let (day, tint) = (self.vignette, self.effects.vignette);
        if !tint.drawn() {
            return day;
        }
        let over = tint.amount.min(1.0);
        let under = day.intensity.clamp(0.0, 1.0) * (1.0 - over);
        let share = over / (under + over);
        Vignette {
            intensity: under + over,
            start: day.start + (tint.start - day.start) * share,
            color: day.color.lerp(tint.color, share),
        }
    }

    /// These parameters without the compositing layers (M1 P2): no diffusion glow, characters
    /// blooming as the world does, no gradient layers or lens flare, a black vignette and no
    /// sharpening. Without effects, post draws them exactly as it did before the layers existed,
    /// through the same shader code (the fused pass's plain variant). The screen effects
    /// ([`Self::effects`], M1 P3) and the focus ([`Self::focus`], M5 L8) stay: they are gameplay's
    /// and the shot's, not the look's.
    pub fn plain(self) -> Self {
        Self {
            vignette: Vignette { color: Vec3::ZERO, ..self.vignette },
            diffusion: Diffusion::NONE,
            character_bloom: CharacterBloom::NEUTRAL,
            gradients: [GradientLayer::NONE; MAX_GRADIENT_LAYERS],
            lens_flare: LensFlare::NONE,
            shafts: LightShafts::NONE,
            sharpening: 0.0,
            ..self
        }
    }
}

/// The largest blur [`Focus::blur`] may ask for, as a fraction of the picture's height: past it the
/// renderer's gather spreads its taps too thin to stay smooth.
pub const MAX_FOCUS_BLUR: f32 = 0.02;

/// The shortest distance over which blur grows ([`Focus::near`], [`Focus::far`]), in metres: what a
/// shorter or zero growth is held to, so blur ramps rather than steps.
pub const MIN_FOCUS_GROWTH: f32 = 0.01;

/// Depth of field (M5 L8; look pillar 4): authored focus, as a cinematographer pulls it, never a lens.
/// There is no aperture, focal length or sensor: a shot says how far away the sharp plane is, how deep
/// the sharp range around it reaches, how quickly blur grows in front of and behind that range, and the
/// largest blur, as a share of the picture's height, so a key blurs alike at any output size.
///
/// The blur radius of a surface at view depth `z` is `blur × ramp`, where the ramp is 0 within `sharp`
/// metres of `distance` and grows linearly to 1 over `near` metres in front of that range or `far`
/// metres behind it ([`Self::share_at`]). The renderer sees only this resolved value (rule R4): the
/// timeline's keys, the target it follows and the camera's blend are resolved before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Focus {
    /// How far the sharp plane is, along the camera's axis, in metres.
    pub distance: f32,
    /// How far in front of and behind `distance` stays fully sharp, in metres.
    pub sharp: f32,
    /// Over how many metres in front of the sharp range blur grows to its largest.
    pub near: f32,
    /// Over how many metres behind the sharp range blur grows to its largest.
    pub far: f32,
    /// The largest blur's radius, as a fraction of the picture's height, at most [`MAX_FOCUS_BLUR`].
    /// 0 is no depth of field.
    pub blur: f32,
}

impl Focus {
    /// No depth of field: everything sharp, nothing drawn.
    pub const NONE: Self = Self { distance: 0.0, sharp: 0.0, near: 1.0, far: 1.0, blur: 0.0 };

    /// Whether it blurs anything: a positive, finite largest blur at a positive, finite distance.
    pub fn drawn(&self) -> bool {
        let finite =
            [self.distance, self.sharp, self.near, self.far, self.blur].iter().all(|value| value.is_finite());
        finite && self.blur > 0.0 && self.distance > 0.0
    }

    /// The same focus with every value held to its working range: no negative range, growth at least
    /// [`MIN_FOCUS_GROWTH`], and the largest blur at most [`MAX_FOCUS_BLUR`]. [`Focus::NONE`] where it isn't
    /// [`Self::drawn`].
    pub fn sanitized(&self) -> Self {
        if !self.drawn() {
            return Self::NONE;
        }
        Self {
            distance: self.distance,
            sharp: self.sharp.max(0.0),
            near: self.near.max(MIN_FOCUS_GROWTH),
            far: self.far.max(MIN_FOCUS_GROWTH),
            blur: self.blur.min(MAX_FOCUS_BLUR),
        }
    }

    /// How much of the largest blur a surface at view depth `depth` takes: negative in front of the
    /// sharp range, positive behind it, 0 within it, at most 1 either way (infinitely far is 1). The CPU
    /// reference for the renderer's `focus_share`.
    pub fn share_at(&self, depth: f32) -> f32 {
        let focus = self.sanitized();
        if focus.blur == 0.0 || depth.is_nan() {
            return 0.0;
        }
        let offset = depth - focus.distance;
        let far = ((offset - focus.sharp) / focus.far).clamp(0.0, 1.0);
        let near = ((-offset - focus.sharp) / focus.near).clamp(0.0, 1.0);
        far - near
    }
}

impl Default for Focus {
    fn default() -> Self {
        Self::NONE
    }
}

/// Bloom: what is brighter than a threshold spreads into a wide, soft glow.
///
/// It is computed down a dual-filter chain of half-resolution levels, as many as
/// `RenderSettings::bloom_levels` asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BloomParams {
    /// Brightness after exposure (the largest of R, G and B) where bloom starts. Lit white
    /// is about 1, so a threshold above it keeps bloom to what is genuinely bright: the sky,
    /// highlights and, later, emissive materials.
    pub threshold: f32,
    /// Softens the threshold, 0 to 1: 0 cuts hard at `threshold`, 1 fades bloom in from 0 to
    /// twice the threshold.
    pub knee: f32,
    /// How much bloom is added to the scene. 0 skips the bloom passes.
    pub intensity: f32,
    /// How far bloom spreads, 0 to 1: how much of each level comes from the wider levels below
    /// it rather than its own.
    pub scatter: f32,
}

impl Default for BloomParams {
    fn default() -> Self {
        Self { threshold: 1.0, knee: 0.5, intensity: 0.25, scatter: 0.7 }
    }
}

/// The tone curve, from scene-linear to display-linear light, per channel.
///
/// It is the GT curve (Hajime Uchimura, "HDR theory and practice", CEDEC 2017): a toe, a
/// linear midtone section and a soft exponential shoulder that approaches `max_brightness`.
/// With `contrast` 1 the midtones pass through unchanged, so authored colors keep their
/// values and saturation: the anime look is not a filmic one, and ACES's contrast and hue
/// skew are deliberately avoided (spec §5.12; Genshin rejected ACES for the same reason).
///
/// Per channel, the shoulder pulls bright saturated colors toward white, so the default
/// keeps the shoulder short and late and the grade restores saturation on display values.
/// A hue-stable shoulder (AgX-style) mixes channels in a way a 32³ table can't follow near
/// white; see the `post` module's later milestones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToneCurve {
    /// What very bright input approaches: 1 is display white.
    pub max_brightness: f32,
    /// Slope of the linear section: 1 leaves midtones as they are. Up to 4, and only as steep as
    /// the toe allows at `black_tightness`, which the renderer holds it to: steeper, the toe
    /// would turn down and dip below black. The limit is about 2.45 at tightness 1 and 2.43 at
    /// the default, 2.1 at 1.5 and 4/3 at 2; above 2 it is 1, as a toe that flat starts below
    /// any steeper section.
    pub contrast: f32,
    /// Where the linear section starts. Below it, the toe curves into black.
    pub linear_start: f32,
    /// How much of the range between `linear_start` and `max_brightness` stays linear, 0 to
    /// just under 1. The shoulder starts after it.
    pub linear_length: f32,
    /// The toe's exponent, 1 to 3: 1 has no toe, higher values deepen the blacks.
    pub black_tightness: f32,
}

impl Default for ToneCurve {
    /// Linear up to about 0.7 and a short shoulder above, so lit colors stay bright and clean
    /// and only highlights compress; a gentle toe.
    fn default() -> Self {
        Self {
            max_brightness: 1.0,
            contrast: 1.0,
            linear_start: 0.2,
            linear_length: 0.6,
            black_tightness: 1.15,
        }
    }
}

/// A color grade. [`ColorGrade::NEUTRAL`] changes nothing.
///
/// The scene-referred stages run before the tone curve, on exposed linear color: white
/// balance, the color filter and contrast. Saturation, lift, gain and gamma run after it, in
/// that order, on display values (sRGB-encoded, as color-wheel grading tools apply them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorGrade {
    /// White balance, about -1 to 1: positive warms the picture toward amber, negative cools it
    /// toward blue. The renderer takes -2 to 2 of it and of `tint`; in that square's corners, past
    /// about 1.7 of temperature and 1.5 of tint together, the white it adapts from would leave
    /// sRGB's gamut, and is held just inside it, so every channel keeps a positive gain.
    pub temperature: f32,
    /// Green–magenta balance, about -1 to 1: positive toward magenta. -2 to 2, as `temperature`.
    pub tint: f32,
    /// Multiplies the scene color: a colored filter in linear RGB.
    pub filter: Vec3,
    /// Contrast around middle grey (0.18): 1 is unchanged.
    pub contrast: f32,
    /// 1 is unchanged and 0 is greyscale.
    pub saturation: f32,
    /// Raises the blacks per channel, with less effect toward white: 0 is unchanged.
    pub lift: Vec3,
    /// Midtone power per channel: 1 is unchanged, higher brightens.
    pub gamma: Vec3,
    /// Scales the display values per channel: 1 is unchanged.
    pub gain: Vec3,
}

impl ColorGrade {
    /// No grading: the tone curve alone.
    pub const NEUTRAL: Self = Self {
        temperature: 0.0,
        tint: 0.0,
        filter: Vec3::ONE,
        contrast: 1.0,
        saturation: 1.0,
        lift: Vec3::ZERO,
        gamma: Vec3::ONE,
        gain: Vec3::ONE,
    };
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

/// Darkens the frame toward its corners, or tints it: anime vignettes are often colored, a deep
/// blue or violet at night.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vignette {
    /// How far the corners go toward `color`, 0 (not at all) to 1 (all the way).
    pub intensity: f32,
    /// Where it starts, as a fraction of the distance from the center to a corner.
    pub start: f32,
    /// Linear RGB the corners are multiplied toward (M1 P2): black darkens them, as the vignette
    /// always did; a color tints them.
    pub color: Vec3,
}

/// A color laid at the frame's corners over the day's vignette (M6 W27): what a blow the player takes shows, in place
/// of the lines and the pull of one they land. The same curve as [`Vignette`]'s, so no pass or pipeline of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VignetteTint {
    /// 0 is none, the day's vignette as it was, and 1 the corners in `color` alone.
    pub amount: f32,
    /// Where it starts, as a fraction of the distance from the center to a corner.
    pub start: f32,
    /// Linear RGB the corners are multiplied toward.
    pub color: Vec3,
}

impl VignetteTint {
    pub const NONE: Self = Self { amount: 0.0, start: 0.75, color: Vec3::ZERO };

    /// Whether it draws anything.
    #[must_use]
    pub fn drawn(&self) -> bool {
        self.amount > 0.0
    }
}

impl Default for Vignette {
    fn default() -> Self {
        Self { intensity: 0.18, start: 0.45, color: Vec3::ZERO }
    }
}

/// The diffusion glow (M1 P2; look pillar 5): a wide, soft glow over bloom, the soft focus of
/// anime compositing (Blue Protocol's "diffusion", the dreamy bloom of Wuthering Waves' and
/// Genshin's cutscenes). It spreads what bloom spreads, from the bloom chain's widest smooth
/// level, through a soft threshold of its own, and is screened over the graded frame: it lifts
/// what is dark around bright light and never pushes anything past white.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Diffusion {
    /// How fast the glow builds with the light under it: 0 turns it off.
    pub intensity: f32,
    /// Light in the bloom chain's wide level (after exposure, as bloom's threshold) below which
    /// nothing diffuses: it fades in from half this to one and a half times this.
    pub threshold: f32,
    /// The glow's color, linear RGB: what it approaches over the brightest light.
    pub color: Vec3,
}

impl Diffusion {
    /// No glow.
    pub const NONE: Self = Self { intensity: 0.0, threshold: 0.0, color: Vec3::ONE };
}

/// How characters bloom (M1 P2; look pillar 5): with a threshold and a strength of their own,
/// relative to the world's bloom, so faces lit near white don't blow out while the sky and the
/// world glow (Honkai: Star Rail controls characters' bloom apart, too).
///
/// Character pixels are the ones scene color's alpha marks: the anime character shader writes
/// alpha 0 for characters (the instances the frame packet's `characters` lists) and every other
/// pass leaves 1 (the renderer's post module's docs, "The character mask").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterBloom {
    /// The world's bloom threshold times this: above 1, characters need brighter light to bloom.
    pub threshold: f32,
    /// The world's bloom intensity times this: 0, characters add nothing to bloom.
    pub strength: f32,
}

impl CharacterBloom {
    /// Characters bloom as the world does.
    pub const NEUTRAL: Self = Self { threshold: 1.0, strength: 1.0 };
}

/// A screen-space gradient layer (M1 P2; look pillar 3): anime compositing's "para", a tint
/// ramped across the frame (the top darkened toward the sky's blue, warm light washing in from
/// the bottom, a radial glow), blended over the graded frame's display values.
///
/// The layer's opacity ramps from full at `start` to nothing at `end`, smoothly; positions are
/// the shape's ([`GradientShape`]), and `start` may lie either side of `end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientLayer {
    pub shape: GradientShape,
    pub blend: GradientBlend,
    /// Linear RGB; blended as its sRGB-encoded value, as compositing tools blend.
    pub color: Vec3,
    /// 0 hides the layer, 1 blends it in fully at `start`.
    pub opacity: f32,
    /// Where the layer is at full opacity.
    pub start: f32,
    /// Where it has faded out.
    pub end: f32,
}

impl GradientLayer {
    /// An empty slot: no opacity.
    pub const NONE: Self = Self {
        shape: GradientShape::Linear { edge: 0.0 },
        blend: GradientBlend::Normal,
        color: Vec3::ZERO,
        opacity: 0.0,
        start: 0.0,
        end: 1.0,
    };
}

/// Where a [`GradientLayer`] ramps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientShape {
    /// Straight across the frame from one side: `edge` is the side it comes from, in radians
    /// clockwise from the top (0 the top, π/2 the right, π the bottom). Positions run from 0 at
    /// that side to 1 at the opposite one (corner to corner for a diagonal edge).
    Linear { edge: f32 },
    /// Round on screen around `center`, in texture coordinates (0, 0 the top left, 1, 1 the
    /// bottom right). Positions are distances from it in half the frame's diagonal: 1 reaches
    /// the corners from the middle.
    Radial { center: Vec2 },
}

/// How a [`GradientLayer`] blends over the frame: the compositing modes, on sRGB-encoded
/// display values `a` (the frame) and `b` (the layer's color).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GradientBlend {
    /// `b`, over `a`.
    #[default]
    Normal,
    /// `a × b`: darkens toward the color.
    Multiply,
    /// `1 − (1 − a)(1 − b)`: lightens toward it, never past white.
    Screen,
    /// Multiply in the darks and screen in the lights, by `a`: deepens contrast in the color.
    Overlay,
    /// A gentle overlay (the W3C compositing formula): tints without crushing blacks or whites.
    SoftLight,
    /// `a + b`, clamped to white: light added, as a dodge.
    Add,
}

/// A lens flare from the sun (M1 P2; look pillar 5): a halo, a streak and ghosts along the axis
/// from the sun through the middle of the frame, as anime photography adds them, big and
/// colorful. They fade with how much of the sun's disc is visible, measured on the frame itself
/// (the post module's docs, "Lens flares") and eased over frames (M6 V10b), so clouds and characters
/// in front of the sun put it out without a pop. The moon throws one of its own by the same path, at
/// its own intensity (M6 V10b). The flare's elements are the renderer's default lens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LensFlare {
    /// Its brightness, as light added to the scene before the tone curve: 0 turns it off.
    pub intensity: f32,
    /// Linear RGB tinting every element, the moon's flare's too.
    pub color: Vec3,
    /// The moon's flare's brightness, as `intensity` is the sun's: 0 (the default) draws none.
    pub moon: f32,
}

impl LensFlare {
    /// No flare.
    pub const NONE: Self = Self { intensity: 0.0, color: Vec3::ONE, moon: 0.0 };
}

/// The longest light shafts reach ([`LightShafts::length`]), in frame heights: past it the renderer's taps would
/// step over more than a texel of its sky mask.
pub const MAX_SHAFT_LENGTH: f32 = 1.0;

/// Light shafts from a low sun (M5 L13; look pillar 3): light streaking from the sun past roofs, eaves and
/// trees, as the reference games' evening streets read, soft, wide and coloured by the hour. Only open sky
/// casts them (the renderer's mask is the sky the frame shows, never its colour), so a lantern or a bright wall
/// casts nothing, and they reach `length` frame heights from the sun's place on screen, fading out with the
/// distance. They are light added to the exposed scene before the grade, with bloom's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightShafts {
    /// Their brightness at the sun, in display-relative light (1 is about display white) added to the exposed
    /// scene: 0 turns them off.
    pub strength: f32,
    /// Linear RGB, multiplying the light.
    pub tint: Vec3,
    /// How far from the sun they reach, in frame heights, up to [`MAX_SHAFT_LENGTH`].
    pub length: f32,
}

impl LightShafts {
    /// No shafts.
    pub const NONE: Self = Self { strength: 0.0, tint: Vec3::ONE, length: 0.0 };

    /// Whether they draw anything: a strength and a length.
    pub fn drawn(&self) -> bool {
        self.strength > 0.0 && self.length > 0.0 && self.tint.max_element() > 0.0
    }
}

/// Combat's screen effects for one frame (M1 P3; look pillar 8, "combat screen grammar"): the
/// radial blurs, impact frames and speed lines of Wuthering Waves' and Zenless Zone Zero's hits, and
/// (M5 L9) a world drained of color, a halftone, a flash, a glitch and a CRT,
/// drawn in the fused pass on every tier, over the compositing layers. They are resolved values:
/// the world's effect stack (`sapphire_world::screen_effects`) plays each effect gameplay pushed
/// over its own timeline and writes what shows this frame here (rule R4).
///
/// Each effect's strength, amount or opacity at 0 turns it off; [`Self::NONE`], the default, has
/// none, and post then draws exactly what it did before effects existed, through the same
/// pipelines. Positions are texture coordinates: (0, 0) the top left, (1, 1) the bottom right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostEffects {
    pub radial_blur: RadialBlur,
    pub chromatic_aberration: ChromaticAberration,
    pub inversion: Inversion,
    pub duotone: Duotone,
    pub speed_lines: SpeedLines,
    /// The effects pack's (M5 L9), drawn with the color effects.
    pub desaturation: Desaturation,
    pub halftone: Halftone,
    pub flash: Flash,
    pub glitch: Glitch,
    pub crt: Crt,
    /// A tint at the frame's edge, laid over the day's own vignette (M6 W27, [`PostParams::shown_vignette`]). It's
    /// the vignette's to draw, before the tone curve, so post's hold on the rest ([`Self::swing`]) doesn't reach it:
    /// [`Self::scaled`] halves it instead.
    pub vignette: VignetteTint,
    /// The most these effects together may move a pixel's relative luminance from the frame without them
    /// (M4 A3): post holds each pixel within it, so with it under WCAG 2.3.1's general flash threshold none
    /// of them can flash ([`EffectScale::flash_swing`]). 1, [`Self::NONE`]'s, holds nothing, since relative
    /// luminance spans 0 to 1.
    pub swing: f32,
}

impl PostEffects {
    /// No effect.
    pub const NONE: Self = Self {
        radial_blur: RadialBlur::NONE,
        chromatic_aberration: ChromaticAberration::NONE,
        inversion: Inversion::NONE,
        duotone: Duotone::NONE,
        speed_lines: SpeedLines::NONE,
        desaturation: Desaturation::NONE,
        halftone: Halftone::NONE,
        flash: Flash::NONE,
        glitch: Glitch::NONE,
        crt: Crt::NONE,
        vignette: VignetteTint::NONE,
        swing: 1.0,
    };
}

impl Default for PostEffects {
    fn default() -> Self {
        Self::NONE
    }
}

impl PostEffects {
    /// These effects as `scale` lets them show (M4 A2, A3): the lens effects' strengths times motion's share,
    /// and all of them held within the flashes' swing, everything else as it was. The tint at the frame's edge,
    /// which the swing doesn't reach, is halved where flashes are reduced at all (M6 W27).
    /// [`EffectScale::FULL`] gives them back exactly.
    #[must_use]
    pub fn scaled(mut self, scale: EffectScale) -> Self {
        // Not a number reads as none.
        let share = |value: f32| if value >= 0.0 { value.min(1.0) } else { 0.0 };
        let motion = share(scale.motion);
        self.radial_blur.strength *= motion;
        self.chromatic_aberration.strength *= motion;
        let swing = share(scale.flash_swing);
        self.swing = self.swing.min(swing);
        if swing < 1.0 {
            self.vignette.amount *= 0.5;
        }
        self
    }
}

/// How much of combat's screen effects a player lets show, by what each does to the eye (M4 A2, A3): the one
/// input the player's flashes and camera motion settings reach post through, which the effect stack's
/// resolved values pass through last ([`PostEffects::scaled`]).
///
/// - **Flashes** are what swings the frame's light: an impact frame's inversion and duotone, speed lines
///   redrawn several times a second over the whole frame, a blur streaking light across the dark, and the
///   effects pack's (M5 L9) flash, glitch, halftone and CRT, which post holds as it holds the rest. WCAG
///   2.3.1 counts a flash by its change in relative luminance, so flashes are a swing here, from 0 to 1: the
///   most the effects together may move a pixel's relative luminance, which post holds every pixel to
///   ([`PostEffects::swing`]). 1 lets them swing as authored; [`Self::SAFE_FLASH_SWING`] is reduced flashes.
/// - **Motion** is what reads as the camera itself moving: the radial blur's zoom toward a hit and the
///   chromatic aberration's punch of split colour, as a share from 0 (none) to 1 (as authored).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectScale {
    pub flash_swing: f32,
    pub motion: f32,
}

impl EffectScale {
    /// Every effect as authored.
    pub const FULL: Self = Self { flash_swing: 1.0, motion: 1.0 };

    /// Reduced flashes' swing (M4 A3): a fifth under WCAG 2.3.1's general flash threshold of 0.1, so no screen
    /// effect makes a flash at any rate, with room under the threshold for 8-bit output's rounding.
    pub const SAFE_FLASH_SWING: f32 = 0.08;
}

impl Default for EffectScale {
    fn default() -> Self {
        Self::FULL
    }
}

/// How much of an effect shows on the world and how much on characters: the character mask
/// (scene color's alpha; the post module's docs) tells them apart per pixel. Each is 0 to 1;
/// blending effects blends these too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectCoverage {
    pub world: f32,
    pub characters: f32,
}

impl EffectCoverage {
    /// On every pixel alike: no mask read.
    pub const EVERYWHERE: Self = Self { world: 1.0, characters: 1.0 };
    /// On the world, characters left as they are ("keep characters colored", speed lines behind
    /// characters).
    pub const WORLD: Self = Self { world: 1.0, characters: 0.0 };
    /// On characters alone.
    pub const CHARACTERS: Self = Self { world: 0.0, characters: 1.0 };
}

/// A zoom blur toward a point on screen (an impact's center, the camera's heading): each pixel
/// averages the frame along the line from it toward `center`, so the frame streaks outward from
/// it, more so farther out. The fused pass's taps per pixel are the tier's
/// (the renderer's `PostEffectSettings::radial_blur_taps`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadialBlur {
    pub center: Vec2,
    /// How far toward the center each pixel's taps reach, as a share of its distance from it: 0
    /// is no blur, 0.1 a strong one; at most 1.
    pub strength: f32,
}

impl RadialBlur {
    pub const NONE: Self = Self { center: Vec2::splat(0.5), strength: 0.0 };
}

/// Chromatic aberration, a lens's colored fringes or a hit's RGB split: red is sampled nearer to
/// `center` and blue farther from it than green, by a split growing with the square of the
/// distance from it, so the middle stays clean and red fringes face outward. With the radial
/// blur on too, the split spreads the colors along the blur's streaks instead (a spectral zoom).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChromaticAberration {
    pub center: Vec2,
    /// The split half a frame's diagonal from the center (at the corners, for a centered one),
    /// as a share of that distance: 0.02 is a subtle fringe, 0.1 a hard split; at most 0.25.
    pub strength: f32,
}

impl ChromaticAberration {
    pub const NONE: Self = Self { center: Vec2::splat(0.5), strength: 0.0 };
}

/// The frame's display values inverted, `1 − c`: the negative impact frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inversion {
    /// 0 is none and 1 fully inverted.
    pub amount: f32,
    pub coverage: EffectCoverage,
}

impl Inversion {
    pub const NONE: Self = Self { amount: 0.0, coverage: EffectCoverage::EVERYWHERE };
}

/// A duotone: the frame's display luminance mapped from `dark` to `light`, the two-tone impact
/// frame (black and white, or black and red), usually with characters kept in color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Duotone {
    /// 0 is none and 1 the duotone alone.
    pub amount: f32,
    /// Linear RGB for the dark side and the light side.
    pub dark: Vec3,
    pub light: Vec3,
    /// The display luminance (of sRGB-encoded values, 0 to 1) where the frame turns from dark
    /// to light.
    pub threshold: f32,
    /// The width of that turn: near 0 a hard two-tone cut, 1 a smooth gradient map.
    pub softness: f32,
    pub coverage: EffectCoverage,
}

impl Duotone {
    pub const NONE: Self = Self {
        amount: 0.0,
        dark: Vec3::ZERO,
        light: Vec3::ONE,
        threshold: 0.5,
        softness: 0.1,
        coverage: EffectCoverage::EVERYWHERE,
    };
}

/// Speed lines (anime's focus lines): thin wedges radiating from `center`, sharp at their inner
/// tips, around a clear area, drawn over the frame's display values in their own color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeedLines {
    /// 0 is none and 1 the lines in their full color.
    pub opacity: f32,
    pub center: Vec2,
    /// Lines around the center: the circle is split into this many slots, one line in each
    /// (1 to 1024).
    pub count: u32,
    /// A line's width at its outer end, as a share of its slot (0 to 1); each line takes 35% to
    /// 100% of it.
    pub width: f32,
    /// The clear radius around the center, in frame heights, inside which no line reaches.
    pub inner_radius: f32,
    /// How far past the clear radius lines' tips scatter, in frame heights.
    pub spread: f32,
    /// Linear RGB.
    pub color: Vec3,
    /// Picks the lines' widths, places and tips: the effect stack moves it a few times a second,
    /// as hand-drawn lines are redrawn.
    pub seed: u32,
    pub coverage: EffectCoverage,
}

impl SpeedLines {
    pub const NONE: Self = Self {
        opacity: 0.0,
        center: Vec2::splat(0.5),
        count: 96,
        width: 0.3,
        inner_radius: 0.3,
        spread: 0.3,
        color: Vec3::ONE,
        seed: 0,
        coverage: EffectCoverage::EVERYWHERE,
    };
}

/// The frame toward a grey of each pixel's own relative luminance (M5 L9): a perfect dodge's world drained of
/// color behind characters kept in theirs ([`EffectCoverage::WORLD`]), as time slows. The light stays, short
/// of a tint's clipping, so it never flashes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Desaturation {
    /// 0 is none and 1 grey.
    pub amount: f32,
    /// Linear RGB the grey leans toward, at the grey's own luminance, so a drained world can lean cool or
    /// warm: white is plain grey.
    pub tint: Vec3,
    pub coverage: EffectCoverage,
}

impl Desaturation {
    pub const NONE: Self = Self { amount: 0.0, tint: Vec3::ONE, coverage: EffectCoverage::EVERYWHERE };
}

/// A halftone (M5 L9): a comic print's screen of ink dots over the frame, on a grid turned by `angle`, each dot
/// as large as the display value under it is dark, so shadows take the screen and light stays clean. Nothing
/// is resampled: an outline under a dot stays where it was, in ink.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Halftone {
    /// 0 is none and 1 the dots in their full ink.
    pub amount: f32,
    /// The distance between dots, in frame heights.
    pub cell: f32,
    /// The grid's turn, in radians: a print's 45° by default.
    pub angle: f32,
    /// Linear RGB.
    pub ink: Vec3,
    pub coverage: EffectCoverage,
}

impl Halftone {
    pub const NONE: Self = Self {
        amount: 0.0,
        cell: 0.012,
        angle: std::f32::consts::FRAC_PI_4,
        ink: Vec3::ZERO,
        coverage: EffectCoverage::EVERYWHERE,
    };
}

/// A flash (M5 L9): the frame's display values toward a color, a white burst as a blow lands. It changes the
/// frame's light at once, so the cue dispatcher counts it as a full-screen flash and reduced flashes hold it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flash {
    /// 0 is none and 1 the color alone.
    pub amount: f32,
    /// Linear RGB.
    pub color: Vec3,
    pub coverage: EffectCoverage,
}

impl Flash {
    pub const NONE: Self = Self { amount: 0.0, color: Vec3::ONE, coverage: EffectCoverage::EVERYWHERE };
}

/// A glitch (M5 L9): horizontal bands of the frame displaced sideways and its red and blue read apart, a
/// television losing its signal (Zenless Zone Zero's transitions). Every shift is a whole output pixel, so the
/// frame is moved, never resampled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glitch {
    /// 0 is none and 1 the shifts and split in full.
    pub amount: f32,
    /// Bands per frame height (1 to 512).
    pub bands: u32,
    /// The share of bands displaced, 0 to 1.
    pub share: f32,
    /// The farthest a displaced band moves, in frame widths.
    pub shift: f32,
    /// How far red is read to one side and blue to the other, in frame widths.
    pub split: f32,
    /// Picks which bands move, and how far: the effect stack moves it at the preset's rate, so the bands
    /// jump, by the presentation's clock alone.
    pub seed: u32,
}

impl Glitch {
    pub const NONE: Self = Self { amount: 0.0, bands: 24, share: 0.3, shift: 0.04, split: 0.004, seed: 0 };
}

/// A CRT (M5 L9): the frame as a television shows it, scanlines across it, an aperture grille's red, green and
/// blue stripes, and rounded corners. There's no bend, so lines and edges stay where they are, and it doesn't
/// flicker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crt {
    /// 0 is none and 1 the television in full.
    pub amount: f32,
    /// Scanlines per frame height. Finer than about two output pixels, they fade to their mean rather than
    /// alias.
    pub lines: f32,
    /// How dark a scanline's gap goes, 0 to 1.
    pub depth: f32,
    /// How far each output pixel's other two channels dim under the grille, 0 to 1.
    pub grille: f32,
    /// The corners' radius, in frame heights: 0 keeps them square.
    pub corner: f32,
}

impl Crt {
    pub const NONE: Self = Self { amount: 0.0, lines: 240.0, depth: 0.35, grille: 0.15, corner: 0.05 };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything a hit's impact frame can push at once.
    fn every_effect() -> PostEffects {
        PostEffects {
            radial_blur: RadialBlur { center: Vec2::new(0.4, 0.6), strength: 0.08 },
            chromatic_aberration: ChromaticAberration { center: Vec2::new(0.4, 0.6), strength: 0.05 },
            inversion: Inversion { amount: 0.9, coverage: EffectCoverage::WORLD },
            duotone: Duotone { amount: 0.7, threshold: 0.72, ..Duotone::NONE },
            speed_lines: SpeedLines { opacity: 0.6, seed: 7, ..SpeedLines::NONE },
            flash: Flash { amount: 0.8, ..Flash::NONE },
            glitch: Glitch { amount: 1.0, seed: 3, ..Glitch::NONE },
            vignette: VignetteTint { amount: 0.6, start: 0.75, color: Vec3::new(0.4, 0.1, 0.1) },
            ..PostEffects::NONE
        }
    }

    /// With no tint playing the frame draws the day's vignette to the bit; a whole one takes the corners alone; and
    /// between, they go further than either.
    #[test]
    fn a_tint_lies_over_the_days_vignette() {
        let day = Vignette { intensity: 0.22, start: 0.43, color: Vec3::new(0.02, 0.01, 0.06) };
        let red = VignetteTint { amount: 1.0, start: 0.75, color: Vec3::new(0.4, 0.1, 0.1) };
        let shown = |amount| {
            let effects = PostEffects { vignette: VignetteTint { amount, ..red }, ..PostEffects::NONE };
            PostParams { vignette: day, effects, ..PostParams::default() }.shown_vignette()
        };
        assert_eq!(shown(0.0), day);
        assert_eq!(shown(1.0), Vignette { intensity: 1.0, start: red.start, color: red.color });
        let half = shown(0.5);
        assert!(half.intensity > 0.5 && half.intensity < 1.0, "{half:?}");
        assert!(half.start > day.start && half.start < red.start, "{half:?}");
        assert_eq!(shown(f32::NAN), day, "not a number is none");
        let dark = PostParams { vignette: Vignette { intensity: 0.0, ..day }, ..PostParams::default() };
        assert_eq!(dark.shown_vignette(), dark.vignette, "and none over none");
    }

    #[test]
    fn full_scale_changes_nothing() {
        assert_eq!(every_effect().scaled(EffectScale::FULL), every_effect());
        let none = EffectScale { flash_swing: 0.0, motion: 0.0 };
        assert_eq!(PostEffects::NONE.scaled(none), PostEffects { swing: 0.0, ..PostEffects::NONE });
    }

    /// Flashes hold the light's swing and motion scales the lens's, and neither touches the other's or anything
    /// but an effect's strength: reduced flashes leave every effect as authored, for post to hold.
    #[test]
    fn each_share_scales_its_own_effects() {
        let all = every_effect();
        let reduced = EffectScale { flash_swing: EffectScale::SAFE_FLASH_SWING, motion: 1.0 };
        let flashes = all.scaled(reduced);
        let halved = VignetteTint { amount: 0.3, ..all.vignette };
        assert_eq!(
            flashes,
            PostEffects { swing: 0.08, vignette: halved, ..all },
            "a tint at the edge halves"
        );
        let again = flashes.scaled(EffectScale { flash_swing: 0.5, motion: 1.0 });
        assert_eq!(again.swing, 0.08, "the tighter hold stands");

        let still = all.scaled(EffectScale { flash_swing: 1.0, motion: 0.0 });
        assert_eq!(still.radial_blur.strength, 0.0);
        assert_eq!(still.chromatic_aberration.strength, 0.0);
        assert_eq!(still.radial_blur.center, all.radial_blur.center);
        assert_eq!((still.inversion, still.duotone, still.swing), (all.inversion, all.duotone, 1.0));
        assert_eq!(still.speed_lines, all.speed_lines);
        assert_eq!(
            (still.flash, still.glitch),
            (all.flash, all.glitch),
            "the pack's are flashes, held by swing"
        );

        let past = all.scaled(EffectScale { flash_swing: 3.0, motion: -1.0 });
        assert_eq!(past.swing, 1.0, "a share past 1 reads as 1");
        assert_eq!(past.radial_blur.strength, 0.0, "and one under 0 as 0");
        let unknown = EffectScale { flash_swing: f32::NAN, motion: 1.0 };
        assert_eq!(all.scaled(unknown).swing, 0.0, "all the way");
    }

    #[test]
    fn focus_is_sharp_within_its_range_and_grows_to_its_largest_blur() {
        let focus = Focus { distance: 4.0, sharp: 0.5, near: 1.0, far: 8.0, blur: 0.01 };
        assert!(focus.drawn());
        for depth in [3.5, 4.0, 4.5] {
            assert_eq!(focus.share_at(depth), 0.0, "{depth} m is within the sharp range");
        }
        assert_eq!(focus.share_at(8.5), 0.5);
        assert_eq!(focus.share_at(12.5), 1.0);
        assert_eq!(focus.share_at(f32::INFINITY), 1.0, "the sky takes the largest blur");
        assert_eq!(focus.share_at(3.0), -0.5);
        assert_eq!(focus.share_at(0.1), -1.0);
        assert!(focus.share_at(9.0) < focus.share_at(10.0), "more blur further behind");
    }

    #[test]
    fn focus_holds_nonsense_to_its_range_and_draws_nothing_without_blur() {
        assert!(!Focus::NONE.drawn());
        assert_eq!(Focus::default(), Focus::NONE);
        assert_eq!(PostParams::default().focus, Focus::NONE);
        for bad in [
            Focus { blur: f32::NAN, ..Focus::NONE },
            Focus { distance: 4.0, blur: -0.01, ..Focus::NONE },
            Focus { distance: -4.0, blur: 0.01, ..Focus::NONE },
            Focus { distance: 4.0, far: f32::INFINITY, blur: 0.01, ..Focus::NONE },
        ] {
            assert!(!bad.drawn(), "{bad:?}");
            assert_eq!(bad.sanitized(), Focus::NONE);
            assert_eq!(bad.share_at(10.0), 0.0);
        }
        let wild = Focus { distance: 2.0, sharp: -1.0, near: 0.0, far: 0.0, blur: 1.0 }.sanitized();
        let held = Focus {
            distance: 2.0,
            sharp: 0.0,
            near: MIN_FOCUS_GROWTH,
            far: MIN_FOCUS_GROWTH,
            blur: MAX_FOCUS_BLUR,
        };
        assert_eq!(wild, held);
        assert_eq!(wild.share_at(2.0), 0.0);
        assert_eq!(wild.share_at(2.5), 1.0);
    }
}
