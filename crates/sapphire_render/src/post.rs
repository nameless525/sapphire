//! Post-processing (spec §5.12): from the HDR scene color to the output target.
//!
//! The main pass renders linear HDR light into an `Rgba16Float` scene-color transient
//! (`SCENE_COLOR_FORMAT`). Post then adds these frame graph passes, each one fullscreen triangle
//! into a pooled transient:
//!
//! 1. **Bloom prefilter** (½ size): exposure, a soft-knee threshold (the characters' own, M1 P2)
//!    and a Karis average. Each tap stops at a ceiling once exposed, the most light both of the
//!    levels' formats hold: an infinity would make the threshold NaN, which the chain spreads over
//!    the frame, and a backend may store light past its format's range as infinity.
//! 2. **Bloom down** (¼ to 1/32): dual-filter downsamples (Bjørge, SIGGRAPH 2015), a 4×4
//!    footprint from five bilinear taps.
//! 3. **Bloom up** (1/16 back to ½): tent upsamples, each replacing `scatter` of the down
//!    level of its size, so wider levels add glow while the total light stays the same.
//! 4. **Post**, the fused full-screen pass: exposure, sharpening or the lens effects, bloom, the
//!    lens flare, the vignette and the grading LUTs (tone curve and grade), then the diffusion
//!    glow, the gradient layers and the color effects over the graded frame, in one pass writing
//!    the output target. It is the mobile path of spec §3.3, and desktop uses it too.
//!
//! [`RenderSettings::bloom_levels`](crate::RenderSettings::bloom_levels) sets the chain's
//! length (5 reaches 1/32), so quality tiers can shorten it; bloom intensity 0 skips it unless
//! the diffusion glow needs it. Bloom levels are `Rg11b10Ufloat` where the device renders and
//! filters it (half the bandwidth of `Rgba16Float`, which is the fallback).
//!
//! # Render scale (M1 R6)
//!
//! Everything before the fused pass works at the scene's size, so below render scale 1 the
//! bloom chain shrinks with it. The fused pass alone runs at the target's size: at scale 1 it
//! loads scene color texel for texel, exactly as before render scales existed; below it, a
//! uniform branch samples scene color bilinearly at the pixel's position instead, which is the
//! upsample. Bloom is sampled by position either way.
//!
//! Under temporal AA (M1 R7) post reads the resolved frame instead, which is already at the
//! target's size, so the whole chain runs there and the fused pass loads it texel for texel.
//!
//! On a tier that upscales along edges (M5 L14, the `upscale` module: Mobile-High and Mobile-Low), the
//! fused pass instead writes the scene's size, loading it texel for texel as at scale 1, and two passes
//! after it, an edge-adaptive upscale and a sharpen, take the frame to the target's size in place of the
//! bilinear read. At scale 1 they don't run.
//!
//! # Grading
//!
//! The tone curve and grade are baked on the CPU into 32³ LUTs (the `lut` module), only when the
//! frame's [`PostParams`] change them: about 2.6 ms of CPU, half a millisecond of wall time
//! across the job pool (Apple M5, release). Two LUTs blend per pixel (time-of-day keys, zone
//! overrides), and the player's filter strength is baked in as a blend toward the neutral
//! grade. A LUT already baked for either grade is reused, so a key transition costs one bake.
//!
//! # The compositing layers (M1 P2; look pillars 3 and 5)
//!
//! Anime frames are composited like anime cels, and post adds the compositing stage's layers
//! (the `layers` module), all of them in the fused pass on every tier, as phones need:
//!
//! - **The diffusion glow** ([`Diffusion`]): the bloom chain's widest smooth level (the up level
//!   just above its smallest: 1/16 of the chain's input with five levels, 1/8 with Mobile-Low's
//!   four, about the same share of the frame at each tier's size) through a soft threshold of
//!   its own, `1 − exp(−intensity × light)` toward its color, screened over the graded frame's
//!   display values. It holds its light far out where bloom falls off, lifts what is dark
//!   around bright light, and never pushes past white, so it never blows out a face. It costs one
//!   bilinear tap.
//! - **The character mask** ([`CharacterBloom`]): characters bloom with their own threshold and
//!   strength, relative to the world's. The bloom prefilter tells them apart by scene color's
//!   alpha, which holds the world's share of each pixel: the anime character shader writes 0 for
//!   the instances [`FramePacket::characters`](crate::FramePacket::characters) lists, and so do
//!   their outline hulls (M1 C4: the line is the character's), and every other pass writes 1
//!   (the clear value, the sky, every surface and outline that isn't a character's; transparent
//!   surfaces keep what is under them), so a world pass needs nothing new. MSAA's resolve
//!   averages it, so edges are partial. The same texture serves every tier: under temporal AA the
//!   resolve's history keeps its weight in alpha, so the prefilter reads the mask from the
//!   frame's own scene color, before the resolve, at the same coordinates (it is jittered, which
//!   the half-size bloom doesn't show). Temporal AA's responsive mask is not used, though it has
//!   held the frame's characters too since M1 C5: it exists only inside TAA's resolve (M6 F6),
//!   and can't carry the fractional values C7's breathing emission will write into alpha.
//! - **Gradient layers** ([`GradientLayer`], anime compositing's "para"): up to four linear or
//!   radial ramps, each in a blend mode (normal, multiply, screen, overlay, soft light, add),
//!   composited in order over the graded frame's sRGB-encoded values, as compositing tools blend.
//!   Their opacity follows the player's filter strength.
//! - **Lens flares** ([`LensFlare`]): the default lens's elements (`layers::DEFAULT_LENS`: a
//!   ring and a streak on the sun, colored ghosts and a ring along the axis through the middle
//!   of the frame), added to the scene's light before the vignette and the tone curve, so they
//!   are graded with the frame; a pixel outside a box around an element skips it.
//!   **Occlusion is measured on the frame itself,** on every tier: the flares' step (M6 V10b, the
//!   `flare` module) samples five points inside the sun's disc in the post input and divides their
//!   brightness by half the disc's own (`layers::FLARE_VISIBLE_SHARE`), so characters, the world
//!   and clouds in front of the sun dim the flare by how much of the disc they cover, and a sun off
//!   screen draws none; that visibility is eased over 0.15 s on the presentation clock, on the GPU,
//!   and the fused pass reads it from its constants. Mobile has no depth to read (its MSAA depth
//!   stays in tile memory and the scene prepass doesn't run), and depth would miss the clouds,
//!   which draw at the far plane. The sun's place on screen comes from the main view and the
//!   sky's disc (`DiscOnScreen`), on the CPU; a disc wholly under the horizon, which the sky
//!   cuts, throws none. **The moon's flare** (M6 V10b) is the same lens along the axis from the
//!   moon, at the key's [`LensFlare::moon`] intensity in the flare's color, by the same step: so a
//!   face map's dark seas and a crescent's unlit side read as covered.
//! - **The vignette's tint** ([`Vignette::color`], and [`VignetteTint`], a screen effect's over it, M6 W27): the corners multiply toward a color rather
//!   than black.
//! - **Sharpening** ([`PostParams::sharpening`], the player's): RCAS (FSR 1's robust
//!   contrast-adaptive sharpening) on exposed light compressed by its brightest channel, five taps a pixel
//!   at the fused pass's resolution (bilinear from a smaller scene, which makes it a bilinear
//!   upscale with sharpening; the scene's own where the edge upscaler follows). Off by default:
//!   spec §5.12's R7 and P2 notes measure where it helps and where it doesn't.
//!
//! **Variants.** `post.wgsl`'s pipeline-overridable constants pick the fused pass's variant
//! (`POST_LAYERS`, `POST_SHARPEN`) and the prefilter's (`POST_CHARACTERS`) each frame, from
//! what its parameters draw (`layers::Variant`), so a frame pays for no layer it doesn't draw.
//! Renderers build these variants with themselves by default ("Building the variants", below),
//! so a layer turning on never compiles a pipeline mid-game. Parameters without layers
//! ([`PostParams::plain`], as every timeline from before them resolves to) draw through the
//! plain variants, which are R3's shader code, so they draw exactly the frames they did. The
//! gradient layers and the flare's elements are unrolled calls: under wgpu's bound on every WGSL
//! loop, which kept Metal from unrolling them (`shaders::module`), the loops cost about three
//! times as much (temporal AA found the same).
//!
//! # Screen effects (M1 P3; look pillar 8)
//!
//! Combat's screen grammar, the radial blurs, impact frames and speed lines of Wuthering Waves'
//! and Zenless Zone Zero's hits, arrives as [`PostParams::effects`] ([`PostEffects`]): one
//! resolved value per kind of effect, which the world's effect stack
//! (`sapphire_world::screen_effects`, spec §5.21) blends from the effects playing, so post sees
//! values only (rule R4). Post draws them in the fused pass, after P2's layers, on every tier:
//!
//! - **The lens effects** read the scene in place of the pixel's own texel, before exposure, so
//!   the frame is graded as usual. They replace sharpening: a streaked or split frame has nothing
//!   to sharpen.
//!   - **The radial blur** ([`RadialBlur`]): the frame averaged along the line from the pixel
//!     `strength` of the way toward the blur's center, over the tier's taps
//!     ([`PostEffectSettings::radial_blur_taps`]: 16 on Desktop-High, 12 on Desktop-Low, 8 on
//!     the phones), unrolled in groups of four. Each pixel's taps start at an interleaved
//!     gradient noise offset (Jimenez, SIGGRAPH 2014), so few taps read as fine grain rather than
//!     as copies of the frame.
//!   - **Chromatic aberration** ([`ChromaticAberration`]): red sampled nearer its center and blue
//!     farther, by a split growing with the distance from the center, so the fringes grow toward
//!     the corners; three taps. Under a radial blur each channel instead weighs the blur's taps
//!     by a tent over its own window of the ray, so the colors spread along the streaks for no
//!     extra taps.
//! - **The color effects** act on the display values after the gradient layers, in order:
//!   **the inversion** ([`Inversion`]); **the duotone** ([`Duotone`]), luma through a smoothstep
//!   ramp from a dark color to a light one, the impact frame's two tones; and **speed lines**
//!   ([`SpeedLines`]) in their own color. The lines radiate from a center outside a clear
//!   radius: the circle is cut into `count` slots of one line each, each line's width, place in
//!   its slot and tip hashed from the seed (PCG), a wedge from a point at its tip, its edges
//!   box-filtered across a pixel. The world's stack changes the seed at the preset's rate, which
//!   redraws them.
//! - **Coverage** ([`EffectCoverage`]): each color effect weighs characters and the world apart,
//!   so an impact frame turns the world two-tone and keeps characters in their own colors, or
//!   speed lines draw behind them. The mask is P2's character mask, scene color's alpha, read only
//!   when an effect covers the two differently (the pass's sixth texture is then scene color, and
//!   post's input again otherwise). **Decision: no sharp mask at the output's size.** Under
//!   temporal AA the fused pass reads the mask from the jittered scene color before the resolve,
//!   bilinear; against the resolved frame no pixel falls on the wrong side of a character's edge,
//!   and only edge pixels are partial, as with MSAA (spec §5.12's P3 note). So temporal AA's
//!   resolve carries nothing new. Cut-ins, still to come, won't need it either: they're views of
//!   their own (`sapphire_world::screen_effects`), which insets can draw ([`inset`](crate::inset)).
//! - **A held swing (M4 A3)** ([`PostEffects::swing`]): with the player's flashes reduced, every
//!   pixel of a variant with effects stays within the swing of the relative luminance it would have
//!   without them, mixed back toward that in linear light past it. So no effect, nor all of them
//!   together, makes a flash by WCAG 2.3.1 at any rate. The frame without effects is composited a
//!   second time in the same pass, under a branch every pixel takes alike, so a held frame costs
//!   about a plain composite more, and only while an effect plays. Throughout reduced mode,
//!   including frames with no effect, smaller scenes use the fused pass's bilinear read into the
//!   output. Adaptive upscale and sharpen after the limit could amplify the difference again.
//!
//! **The effects pack (M5 L9)** is all in the color effects' variant, so it built no pipeline:
//!
//! - **The desaturation** ([`Desaturation`]): first of the color effects, a grey of the pixel's own
//!   relative luminance (in linear light, so it never changes the light), leaning toward a tint at that
//!   luminance. With [`EffectCoverage::WORLD`] it keeps characters in color by the character mask, as the
//!   duotone does: one bilinear tap of scene color's alpha, which is 0 on the instances the packet lists as
//!   characters and their outline hulls, 1 elsewhere (effects' sparks count as world), partial along
//!   edges.
//! - **The halftone** ([`Halftone`]): ink dots on a turned square grid, each covering as much of its
//!   cell as the display value is dark, squared, so shadows take the screen and lit color stays nearly
//!   clean; edges box-filtered over a pixel, and nothing resampled, so lines stay where they are, in ink.
//! - **The flash** ([`Flash`]): the display values toward a color, last of the color effects.
//! - **The glitch** ([`Glitch`]): bands of rows read a whole number of output pixels to one side, and
//!   red and blue read apart by a whole number more, from the seed the world's stack moves at the
//!   preset's rate (the layer's own time, never the OS clock or the simulation). It moves where the pass
//!   reads the scene, the composite and the color effects following, and replaces sharpening as the lens
//!   effects do; under the lens effects, the lens reads at the moved pixel and the split is theirs.
//! - **The CRT** ([`Crt`]): over everything, fixed to the screen: scanlines (a cosine box-filtered over
//!   each pixel, so lines finer than about two pixels fade to their mean), an aperture grille of one
//!   channel per output column, and rounded corners. No bend, so nothing is resampled, and no flicker.
//!
//! Reduced flashes' held swing covers them all, since the frame without effects is drawn from the
//! pixel's own place. The cue dispatcher counts a preset with a flash, a glitch or a desaturation as a full-screen flash.
//!
//! **Variants, chosen by their cost on Mobile-Low's settings.** Two more constants pick the fused
//! pass's variant: `POST_LENS_EFFECTS` and `POST_COLOR_EFFECTS`. That makes 12 composite
//! variants (the lens effects replace sharpening), 16 post pipelines in all; the effects' are
//! built when the app prewarms them ("Building the variants", below). Within a variant each
//! effect is a branch every pixel takes alike. With no effect the frame draws P2's variants, so
//! an empty stack draws exactly what it did before. Measured at 1080p on an M5: with one
//! variant for all five effects, a lone chromatic aberration paid 13–15% more for the fused
//! pass than it does with the lens effects in their own variant, and a lone color effect about
//! 4% more. Compiling each effect's code in only when it draws would save a lone color effect a
//! further 5–13%, but a variant per effect is 2⁵ of them per combination of the other switches.
//! Effects mostly play together in a hit anyway, and those frames need all the code. The radial
//! blur costs most by far, about 70 µs per four taps at 1080p on an M5; spec §5.12's P3 note
//! has every effect's cost against the budget.
//!
//! [`PostStats::effects`] ([`DrawnEffects`], rule R9) says which effects drew and whether they
//! read the character mask; the stack's own depth is the world's to report.
//!
//! # Bends (M5 L6)
//!
//! A frame whose effects bend the picture (the `vfx` module's `distortion`) has an offsets texture, and its
//! composite is the variant's distorted form (`post_distortion.wgsl`, appended to post.wgsl, whose own code is
//! unchanged): a pipeline of its own beside each variant's, built only on a tier with bends, for a frame with
//! one or a load that declares them, so a frame without a bend draws exactly what it drew before. Once a load
//! has declared them, every variant a later load prewarms (a screen effect's) is built with its distorted form.
//!
//! - **Where it reads:** the offsets at the screen's pixel, faded to nothing over the frame's edge's last
//!   twentieth of its height, the moved place held half a pixel inside the frame. A pixel that moves reads the
//!   frame filtered there, unsharpened, and its bloom and diffusion glow from there too, so a bright edge bends
//!   with its glow; the vignette, the lens flare, gradient layers, the colour effects and the CRT stay on the
//!   screen, so a flat frame bends to itself and no bend can brighten it.
//! - **Characters:** a pixel whose own place, or whose moved place, isn't wholly world over two pixels
//!   round it (the character mask) reads as it would unbent: no character pixel moves and nothing of one is
//!   smeared over the world. The world beside a character stays unbent within the bend's reach of it.
//! - **Order:** depth of field before (its result is the frame read), then the glitch's whole-pixel shift, then
//!   the bend from there, then the composite, the colour effects at the glitched place and the CRT. The held
//!   swing compares with the bent frame without the effects.
//!
//! # Glare (M6 V15)
//!
//! A soft star of streaks about the frame's point-like bright lights (the `glare` module, [`GlareSettings`]): the
//! tier's arms (six on Desktop-High, four on Desktop-Low, none on the phones), made in the bloom chain's up pass by
//! its twin, `fs_bloom_up_glare`, at the level of 90 to 180 rows for the input's height (the quarter up to 720 rows,
//! the eighth at 1080 and 1440), from that size's down level, the prefiltered bright pass, so they take the adapted
//! exposure (M6 V4) and bloom's threshold as bloom does; only its point-like light throws them (three times its
//! surround, the next level's up result, and past [`GLARE_THRESHOLD`]), so a lamp's pool or a lantern doesn't. The
//! chain carries them to the fused pass, which adds them with bloom before the grade. No target and no pass of its
//! own: one pipeline, built with the renderer on a tier that has it. [`PostStats::glare`] and
//! [`PostStats::glare_reads`] count it (rule R9).
//!
//! # Building the variants
//!
//! Every golden scene is a process of its own, and WARP and lavapipe compile each pipeline on
//! the CPU in every one: building all 16 with every renderer cost about 1.3 s a desktop process
//! on WARP, screen effects or not. So a renderer builds only the variants its frames can draw,
//! named as sets of switches ([`PostVariants`]: the variants of a set are every combination of
//! its switches):
//!
//! - **With the renderer:** [`RenderSettings::post_variants`](crate::RenderSettings::post_variants),
//!   by default [`PostVariants::COMPOSITING`] (the layers, sharpening and characters' bloom),
//!   which time of day's keys and the player's settings turn on at any hour: 8 pipelines, the
//!   bloom chain's four and four fused passes. [`PostVariants::NONE`] builds the plain variants
//!   alone, 4 pipelines, for an app whose frames never draw a layer (the sandbox's
//!   `--plain-post`, most golden scenes). The chain's pipelines come with a chain: none without
//!   bloom levels, the down and up passes from two levels.
//! - **Prewarmed:** the screen effects' variants wait for
//!   [`Renderer::prewarm_post`](crate::Renderer::prewarm_post), which builds every combination
//!   of the switches it is given with those set before. **Decision: an explicit prewarm at
//!   load,** with the variants of the effect presets the game may push (`sapphire_world`'s
//!   `EffectLibrary::post_variants`), so a perfect dodge's first desaturation shows on the frame
//!   it fires. Building on first use alone stalls that frame to compile the variant (170–210 ms
//!   for a layered or effect variant on an M5 with Metal's cache cold, 0.5 ms warm). Building on
//!   a job thread (wgpu's device builds pipelines from any thread) can't put the effect on that
//!   frame either: the frame waits for the build or draws without the effect. A worker can take
//!   the prewarm itself off the loading thread, which belongs with the warm-up service of spec
//!   §5.12 ("Warm-up"; the crate's later milestones).
//! - **On first use, the fallback:** a frame drawing a variant nothing built ahead builds it as
//!   it is prepared. It is the same pipeline, so the frame draws exactly what a prewarmed
//!   renderer draws, but it stalls: [`PostStats::first_use_builds`] counts these builds and the
//!   log warns of each, so a missing prewarm shows. [`PostStats::pipelines`] counts every
//!   pipeline built so far.
//! - **Hot reload (A8) and live link** rebuild only the pipelines built so far, and keep the
//!   edited module, so the variants built later (a prewarm, a first use) come from the edit too.
//!
//! # Allocation
//!
//! Bind groups for the pooled textures are cached per pass and rebuilt only when the pool
//! hands that pass a different texture (a resize, a settings change), so steady frames
//! allocate nothing here beyond the frame graph's one boxed closure per pass. Each cache keeps
//! two bind groups (M1 P2): under temporal AA post's input alternates between the history's two
//! textures, which rebuilt the bind groups of every pass reading it each frame (22 allocations a
//! frame on the desktop tiers). wgpu itself
//! allocates about 13 times per render pass (measured on Metal), which is most of post's CPU
//! cost per frame (spec §5.12, "As built (M1 R3)").
//!
//! # Later milestones
//!
//! - **Bloom masks (C7):** an emissive-driven bloom mask; C7's breathing emission writes the
//!   character mask (scene color's alpha) where a character glows.
//! - **Cut-ins** are views, not post: an inset of a character, with no need of the main
//!   view's mask carried through temporal AA's resolve. Effects anchored to a point in the world
//!   (a hit's position as the blur's center) are the world stack's to resolve.
//! - **The radial blur through temporal AA:** a noise offset changing every frame would let the
//!   history smooth the blur's grain, so the desktop tiers could take fewer taps; the history's
//!   clip box must then accept the grain rather than reject it. Device measurements (X1, M2)
//!   decide the phones' taps.
//! - **Lens assets:** per-camera or per-zone flare elements and textures, in place of the
//!   default lens (the moon's flare draws the sun's lens), and light leaks from the screen's
//!   edges keyed to the sun.
//! - **Gradient layers per zone and depth range:** zones override them as any time-of-day
//!   group; a layer applied only beyond a distance needs depth on every tier first.
//! - **Mobile-Low:** the chain starts at ½ of the scene, and the tier's render scale (M1 R6)
//!   already puts the scene at about half the output, so the prefilter covers a sixteenth of
//!   the output's pixels. Starting at ¼ of the scene as well waits for device measurements.
//! - **The platforms' own spatial upscalers** in the edge upscaler's place where a device has one, once
//!   devices can measure them against it. M6 W17b built MetalFX's spatial scaler as a dev arm
//!   ([`Upscaler::MetalFx`]) for the timed sitting and a phone's session to price.
//! - **Bloom at the scene's size under TAA upsampling:** the chain now starts at half the
//!   output's size; starting it at half the scene's would save the 4K case its biggest levels,
//!   and keep the bloom's and the diffusion's share of the frame the same at 4K as at 1080p.
//! - **Exposure:** keyed per time of day in `PostParams`; eye adaptation (M6 V4, the `adaptation` module) stays
//!   within ±0.75 EV of it (m6-plan §3), and glare (M6 V15, below) reads it through the bloom chain.
//! - **Glare's look per time of day or zone:** its threshold and gain are the renderer's, its arms and length the
//!   tier's; a day key that dims or lengthens the star, and a star turned with the camera's roll, are later rows'.
//! - **HDR output:** when HDR surfaces arrive (spec §5.11), a second output transform that
//!   stays close to the SDR look, as Genshin's does.
//! - **MSAA resolve:** the hardware resolve averages HDR samples, which can alias where very
//!   bright pixels meet dark outlines; a tonemap-weighted custom resolve on desktop if that
//!   shows once emissives do.
//! - **A hue-stable shoulder:** keeping hue and saturation through the shoulder (AgX-style)
//!   couples the channels near white more than a 32³ table can follow: tried here, it left
//!   ripples of about two display steps along the grey axis. If the look needs it, the fused
//!   pass can evaluate that part analytically and keep the LUT for the grade.
//! - **Dithering** the 8-bit output, if dark gradients band once real content arrives (golden
//!   images render without it).

mod adaptation;
mod effects;
mod flare;
pub(crate) mod focus;
mod glare;
pub(crate) mod layers;
mod lut;
mod shafts;
mod upscale;
mod variants;

#[cfg(test)]
mod gpu_tests;

use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sapphire_look::Dichromacy;
use sapphire_rhi::metal_fx::{MetalFxError, ScalerTexture, SpatialScaler, SpatialScalerDesc};
use sapphire_rhi::{GpuContext, TransientDesc, wgpu};

use crate::color_vision::ColorVisionDraw;
use crate::counts::{Counter, PassCounts};
use crate::graph::{FrameGraph, TextureId};
use crate::inset::INSET_RESOLVE_PASS;
use crate::overlays::Overlays;
use crate::pipeline_builds::PipelineBuilds;
use crate::pipelines::SCENE_COLOR_FORMAT;
use crate::shader_builds::Step;
use crate::shaders::{BuildOn, ShaderSources};
use crate::{CameraData, RenderError, UpscalerFallback, bind_cache};
pub(crate) use adaptation::AdaptationUniforms;
use adaptation::{AdaptationBuilder, EyeAdaptation};
#[cfg(test)]
pub(crate) use adaptation::{AdaptationState, grid as adaptation_grid};
pub use adaptation::{
    AdaptationStats, BAND as ADAPTATION_BAND, CLOSING_RATE as ADAPTATION_CLOSING_RATE,
    DEAD_BAND as ADAPTATION_DEAD_BAND, KEY as ADAPTATION_KEY, MAX_STEP as ADAPTATION_MAX_STEP,
    OPENING_RATE as ADAPTATION_OPENING_RATE, PASS as ADAPTATION_PASS, step as adaptation_step,
    wanted as adaptation_wanted,
};
pub(crate) use effects::{COLOR_EFFECTS_CONSTANT, GpuEffects, LENS_EFFECTS_CONSTANT, RADIAL_TAPS_CONSTANT};
pub use effects::{DrawnEffects, MAX_RADIAL_BLUR_TAPS, PostEffectSettings};
use flare::FlareStep;
pub use flare::{
    EASE_LEFT as FLARE_EASE_LEFT, EASE_SECONDS as FLARE_EASE_SECONDS, PASS as FLARE_PASS,
    eased as flare_eased, share as flare_share,
};
#[cfg(test)]
pub(crate) use flare::{FlareState, FlareUniforms};
use focus::FocusPass;
pub use focus::{BACKDROP_PASS as FOCUS_BACKDROP_PASS, DepthOfFieldSettings, PASSES as FOCUS_PASSES};
pub use glare::{
    GAIN as GLARE_GAIN, GlareSettings, SURROUND as GLARE_SURROUND, TAPS as GLARE_TAPS,
    THRESHOLD as GLARE_THRESHOLD,
};
pub(crate) use layers::{BodyDisc, DiscOnScreen};
use layers::{FLARE_ELEMENTS, FLARE_VISIBLE_SHARE, GpuFlareElement, GpuGradient, Layers, Variant};
use lut::{LUT_SIZE, LUT_TEXELS, Lut, LutKey, LutSlots};
pub use sapphire_look::post::{
    BloomParams, CharacterBloom, ChromaticAberration, ColorGrade, Crt, Desaturation, Diffusion, Duotone,
    EffectCoverage, EffectScale, Flash, Focus, Glitch, GradientBlend, GradientLayer, GradientShape, Halftone,
    Inversion, LensFlare, LightShafts, MAX_GRADIENT_LAYERS, MAX_SHAFT_LENGTH, PostEffects, PostParams,
    RadialBlur, SpeedLines, ToneCurve, Vignette, VignetteTint,
};
pub use shafts::{
    MARCH_PASS as SHAFT_MARCH_PASS, MASK_PASS as SHAFT_MASK_PASS, MAX_TAPS as MAX_SHAFT_TAPS,
    MIN_TAPS as MIN_SHAFT_TAPS, PASSES as SHAFT_PASSES, ShaftSource, taps as shaft_taps,
};
pub(crate) use shafts::{NO_DECK, ShaftToward, ShaftUniforms};
use shafts::{ShaftFrame, ShaftPass};
use upscale::UpscalePass;
pub(crate) use upscale::UpscaleUniforms;
pub use upscale::{
    EDGE_PASS as UPSCALE_EDGE_PASS, METAL_FX_PASS as UPSCALE_METAL_FX_PASS, PASSES as UPSCALE_PASSES,
    SHARPEN_PASS as UPSCALE_SHARPEN_PASS, Upscaler,
};
pub use variants::PostVariants;
use variants::{Builder, Modules, Pipelines, Slot};

/// The longest bloom chain: ½ down to 1/64 of the target.
pub const MAX_BLOOM_LEVELS: u32 = 6;

/// Grading LUTs hold sRGB-encoded display color (see [`lut`]); 10 bits keep the trilinear
/// lookup far below an 8-bit display step.
pub(crate) const LUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgb10a2Unorm;

/// Post's frame graph passes, with the bloom chain's longest: what the overlay and the bench
/// sum for its GPU time against spec §3.3's "Bloom + tonemap + LUT" row (0.7 ms on Desktop-Low,
/// 2.5 ms for Mobile-Low's one fused pass and its bloom).
pub const PASSES: [&str; 2 * MAX_BLOOM_LEVELS as usize] = [
    "bloom prefilter",
    "bloom 1/4",
    "bloom 1/8",
    "bloom 1/16",
    "bloom 1/32",
    "bloom 1/64",
    "bloom up 1/2",
    "bloom up 1/4",
    "bloom up 1/8",
    "bloom up 1/16",
    "bloom up 1/32",
    COMPOSITE_PASS,
];

/// The fused pass's name in the frame graph.
pub const COMPOSITE_PASS: &str = "post";

/// The passes post adds to a frame, by name, in order: the bloom chain of `bloom_levels` levels
/// ([`RenderSettings::bloom_levels`](crate::RenderSettings::bloom_levels)) if it runs
/// ([`PostStats::bloom_chain`]), then the fused pass.
pub fn frame_passes(bloom_levels: u32, bloom_chain: bool) -> impl Iterator<Item = &'static str> {
    let levels = if bloom_chain { bloom_levels.min(MAX_BLOOM_LEVELS) as usize } else { 0 };
    let ups = MAX_BLOOM_LEVELS as usize;
    PASSES[..levels]
        .iter()
        .chain(PASSES[ups..ups + levels.saturating_sub(1)].iter().rev())
        .chain([&COMPOSITE_PASS])
        .copied()
}

/// The post constants (WGSL `PostUniforms` in `shaders/post.wgsl`, group 0). The fields after
/// `vignette` are the compositing layers' (M1 P2), appended, then the screen effects' (M1 P3).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct PostUniforms {
    /// x: exposure multiplier; y: bloom intensity; z: LUT blend (0: A alone, 1: B alone);
    /// w: how scene color is read at the pixel: in the frame's post, 1 when it is smaller than the target (a
    /// render scale below 1), else 0; in an inset's resolve, its [`SceneRead`](crate::inset::SceneRead) (M6 E2).
    pub composite: [f32; 4],
    /// x: threshold; y: knee width (threshold × knee); z: 1 / (4 × knee width); w: scatter.
    pub bloom: [f32; 4],
    /// The LUT shaper: x: 1 / ε; y: 1 / log2(1 + max / ε); z: (size − 1) / size;
    /// w: 0.5 / size.
    pub lut: [f32; 4],
    /// x: vignette intensity; y: start radius; z: 1 / (1 − start).
    pub vignette: [f32; 4],
    /// rgb: the color the vignette's corners go toward, linear.
    pub vignette_color: [f32; 4],
    /// Characters' bloom: x: threshold; y: knee width; z: 1 / (4 × knee width); w: their strength
    /// relative to the world's.
    pub character_bloom: [f32; 4],
    /// rgb: the diffusion glow's color, linear; w: its intensity (0: none).
    pub diffusion: [f32; 4],
    /// The diffusion's soft threshold, as `bloom`'s: x: threshold; y: knee width (half the
    /// threshold); z: 1 / (4 × knee width).
    pub diffusion_threshold: [f32; 4],
    /// x: the frame's aspect (width / height); y: one output pixel's width and z its height, in
    /// texture coordinates (an inset's picture's, in its resolve); w: sharpening (the RCAS lobe's scale, 0:
    /// none).
    pub frame: [f32; 4],
    /// xy: the sun's disc's center in texture coordinates; z: its radius in frame heights (0:
    /// no flare this frame); w: the luminance, before exposure, at which a disc pixel counts as
    /// fully visible.
    pub flare_sun: [f32; 4],
    /// rgb: the lens flare's color × intensity, linear; w: the sun's eased visibility, which the flares' step
    /// writes on the GPU (M6 V10b; 0 from the CPU).
    pub flare: [f32; 4],
    /// x: gradient layers in use.
    pub counts: [u32; 4],
    pub gradients: [GpuGradient; MAX_GRADIENT_LAYERS],
    pub flare_elements: [GpuFlareElement; FLARE_ELEMENTS],
    pub effects: GpuEffects,
    /// Depth of field (M5 L8, `focus`), appended. x: the sharp plane's view depth; y: how far either side
    /// stays sharp; z and w: 1 / the growth in front and behind (metres).
    pub focus: [f32; 4],
    /// x: the largest blur, as a fraction of the picture's height (0: none); y: the camera's near plane;
    /// z: an inset's soft backdrop's blur, as a fraction of its scene's height (0: none).
    pub focus_blur: [f32; 4],
    /// A cut-in's backdrop (M5 L10), which only an inset's resolve reads: zeros for the frame's and a
    /// showcase's.
    pub cutin: GpuCutIn,
    /// The moon's flare (M6 V10b), appended: its disc, as `flare_sun`.
    pub flare_moon: [f32; 4],
    /// rgb: its color × the moon's intensity, linear; w: its eased visibility, as `flare`'s.
    pub flare_moon_light: [f32; 4],
}

/// A cut-in's backdrop as its resolve reads it (M5 L10, WGSL `InsetCutIn`): a gradient over what no character
/// covers, added in linear light before the inset's exposure.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCutIn {
    /// rgb: the far side's light less the near side's (the main pass's clear), linear.
    pub far: [f32; 4],
    /// xy: from the near side to the far, in texture coordinates over the picture's extent along it; z: 1 for a
    /// gradient, 0 for none.
    pub toward: [f32; 4],
}

impl PostUniforms {
    /// Clamps every parameter to its working range, so no frame input can produce NaN.
    fn new(params: &PostParams, layers: &Layers, effects: GpuEffects) -> Self {
        let clamp = |value: f32, min: f32, max: f32, fallback: f32| {
            if value.is_finite() { value.clamp(min, max) } else { fallback }
        };
        let bloom = &params.bloom;
        let threshold = clamp(bloom.threshold, 0.0, lut::SHAPER_MAX, 1.0);
        let knee = threshold * clamp(bloom.knee, 0.0, 1.0, 0.0);
        let vignette = params.shown_vignette();
        let start = clamp(vignette.start, 0.0, 0.99, 0.5);
        let size = LUT_SIZE as f32;
        Self {
            composite: [
                clamp(params.exposure, -16.0, 16.0, 0.0).exp2(),
                clamp(bloom.intensity, 0.0, 16.0, 0.0),
                clamp(params.grade_blend, 0.0, 1.0, 0.0),
                0.0,
            ],
            bloom: [threshold, knee, 1.0 / (4.0 * knee + 1e-5), clamp(bloom.scatter, 0.0, 1.0, 0.5)],
            lut: [1.0 / lut::SHAPER_EPSILON, 1.0 / lut::shaper_range(), (size - 1.0) / size, 0.5 / size],
            vignette: [clamp(vignette.intensity, 0.0, 1.0, 0.0), start, 1.0 / (1.0 - start), 0.0],
            vignette_color: layers.vignette_color,
            character_bloom: layers.character_bloom,
            diffusion: layers.diffusion,
            diffusion_threshold: layers.diffusion_threshold,
            frame: [1.0, 0.0, 0.0, layers.sharpening],
            flare_sun: [0.0; 4],
            flare: layers.flare,
            counts: [layers.gradient_count, 0, 0, 0],
            gradients: layers.gradients,
            flare_elements: layers.flare_elements,
            effects,
            focus: [0.0; 4],
            focus_blur: [0.0; 4],
            cutin: GpuCutIn::default(),
            flare_moon: [0.0; 4],
            flare_moon_light: layers.moon_flare,
        }
    }
}

/// The word of [`PostUniforms`] eye adaptation writes (M6 V4): the exposure multiplier, `composite`'s x.
const ADAPTED_WORD: u32 = (std::mem::offset_of!(PostUniforms, composite) / 4) as u32;

/// The word of [`PostUniforms`] that starts `field`'s.
macro_rules! word {
    ($field:ident) => {
        (std::mem::offset_of!(PostUniforms, $field) / 4) as u32
    };
}

/// The words of [`PostUniforms`] the flares' step reads (M6 V10b): the frame's aspect, `frame`'s x, and the sun's
/// and the moon's discs; and those it writes, `flare`'s w and `flare_moon_light`'s w.
const FLARE_WORDS: ([u32; 3], [u32; 2]) =
    ([word!(frame), word!(flare_sun), word!(flare_moon)], [word!(flare) + 3, word!(flare_moon_light) + 3]);

/// Labels for the bloom passes and textures, by level (½, ¼, …).
const DOWN_NAMES: [&str; MAX_BLOOM_LEVELS as usize] =
    ["bloom 1/2", "bloom 1/4", "bloom 1/8", "bloom 1/16", "bloom 1/32", "bloom 1/64"];
const UP_NAMES: [&str; MAX_BLOOM_LEVELS as usize - 1] =
    ["bloom up 1/2", "bloom up 1/4", "bloom up 1/8", "bloom up 1/16", "bloom up 1/32"];

/// The names of `post.wgsl`'s pipeline-overridable constants: the fused pass's compositing
/// layers and sharpening, and the prefilter's character mask (the effects' are in `effects`).
pub(crate) const LAYERS_CONSTANT: &str = "POST_LAYERS";
pub(crate) const SHARPEN_CONSTANT: &str = "POST_SHARPEN";
pub(crate) const CHARACTERS_CONSTANT: &str = "POST_CHARACTERS";

/// What post drew in the last prepared frame (rule R9): which compositing layers and screen
/// effects, and so which variants of its passes; and the pipelines built so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PostStats {
    /// The bloom chain ran: for bloom, or for the diffusion glow.
    pub bloom_chain: bool,
    /// The diffusion glow drew.
    pub diffusion: bool,
    /// Characters bloomed with their own threshold and strength.
    pub character_bloom: bool,
    /// Gradient layers composited.
    pub gradient_layers: u32,
    /// The lens flare was on with the sun in front of the camera and above the horizon (it may still be off
    /// screen or hidden: the flares' step measures that).
    pub lens_flare: bool,
    /// The moon's flare was on with the moon so (M6 V10b).
    pub moon_flare: bool,
    /// The flares' step ran (M6 V10b, [`FLARE_PASS`]): on a frame with either flare.
    pub flare_step: bool,
    /// Eye adaptation and the flares' step settled at once on this frame's measure rather than stepping (M6 V10b): a
    /// camera cut, or a still preview's [`Renderer::settle_eye`](crate::Renderer::settle_eye), which photo mode, the
    /// editor's look-dev panes and its viewport with no run playing ask every frame they stand on a held clock.
    pub settled: bool,
    /// The vignette tinted the corners.
    pub vignette_tint: bool,
    /// Sharpening ran on the visible scene read. A reduced-flash reference read alone
    /// does not count.
    pub sharpening: bool,
    /// The screen effects that drew (M1 P3).
    pub effects: DrawnEffects,
    /// Depth of field drew on the main view (M5 L8): its three passes ran.
    pub focus: bool,
    /// The fused pass read the frame through effects' bends (M5 L6): its distorted composite drew.
    pub distortion: bool,
    /// The frame was drawn below render scale 1 on a tier that upscales along edges (M5 L14, [`Upscaler`]): the
    /// fused pass wrote the scene's size and the upscale and sharpen took it to the target's.
    pub upscale: bool,
    /// The upscaler a frame below scale 1 draws (M6 W17b): the settings' own, or the edge upscaler in MetalFX's
    /// spatial scaler's place on a device without it ([`Self::upscaler_fallback`]).
    pub upscaler: Upscaler,
    /// Why the MetalFX spatial scaler asked for isn't the upscaler that draws (M6 W17b).
    pub upscaler_fallback: Option<UpscalerFallback>,
    /// MetalFX spatial scalers made since the renderer was (M6 W17b): one a scene size, the first frame drawn at
    /// it. Each is made on the frame (R9).
    pub metal_fx_scalers: u32,
    /// The device memory MetalFX's last spatial scaler took as it was made (`MTLDevice.currentAllocatedSize`'s
    /// step), in bytes, and the CPU time its making took, in microseconds.
    pub metal_fx_bytes: u64,
    pub metal_fx_creation_us: u64,
    /// Light shafts drew (M5 L13, [`LightShafts`]): the mask and the march ran, and bloom's top up level added them.
    pub shafts: bool,
    /// Eye adaptation's pass ran (M6 V4, [`ADAPTATION_PASS`]): on every frame post draws on a tier that has it.
    pub adaptation: bool,
    /// They drew from the moon (M6 V10, [`ShaftSource::Moon`]): the shafts' source is the sun where they drew and
    /// this is false.
    pub moon_shafts: bool,
    /// The glare's arms drew (M6 V15, [`GlareSettings`]): bloom's up pass at the arms' level was its glare twin.
    pub glare: bool,
    /// The bilinear reads the glare's arms took this frame, two a tap ([`GlareSettings::reads`]): none where they
    /// didn't draw.
    pub glare_reads: u64,
    /// They drew through the storm deck's gaps (M6 V16): the frame had a deck and the tier's world takes its
    /// shadow, so their mask read it.
    pub cloud_shafts: bool,
    /// The shafts' pipelines built reading the deck's gaps (M6 V16, their mask's `CLOUD_SHADOWS`): 1 with the
    /// renderer on a tier with shafts and cloud shadows, 0 on any other.
    pub cloud_shaft_pipelines: u32,
    /// Post's pipelines built so far, of 16 variants and the inset's, color vision's, depth of
    /// field's (M5 L8), the distorted composites (M5 L6) and the upscaler's (M5 L14) beside them:
    /// including exposure adaptation where enabled. Counts variants built ahead of the frames
    /// ([`RenderSettings::post_variants`](crate::RenderSettings::post_variants),
    /// [`Renderer::prewarm_post`](crate::Renderer::prewarm_post)) and those frames built.
    pub pipelines: u32,
    /// Pipelines frames built for themselves since the renderer was created, drawing a variant
    /// nothing built ahead: each stalled its frame to compile ([`PostVariants`] says how to
    /// avoid them).
    pub first_use_builds: u32,
}

/// What a post pass has built and is ready for ([`PostProcess::held`], M4 T3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PostShape {
    ready: PostVariants,
    slots: Vec<Slot>,
    bends: bool,
    insets: bool,
    focus: bool,
}

/// Post's pipelines, layouts and persistent resources, and the per-pass bind group caches.
#[derive(Debug)]
pub(crate) struct PostProcess {
    /// What the pipelines are built with, the passes' layouts among it.
    builder: Builder,
    /// `post.wgsl`'s module, from the shader sources the renderer builds with, and its half one where the edge
    /// upscale is built in half (M6 P7): pipelines built later (a prewarm, a frame's first use) come from them too.
    module: Modules,
    pipelines: Pipelines,
    /// The switches whose variants are built ahead of the frames: the renderer's settings' and
    /// every prewarm's since.
    ready: PostVariants,
    /// Pipelines frames built on first use, since creation.
    first_use_builds: u32,
    uniform_buffer: wgpu::Buffer,
    /// Group 0: the uniforms and the sampler.
    shared: wgpu::BindGroup,
    /// The linear clamp sampler group 0 binds, which insets' groups bind too.
    sampler: wgpu::Sampler,
    /// Bound as the bloom and diffusion inputs while bloom is off: one black texel.
    no_bloom: wgpu::TextureView,
    luts: [wgpu::Texture; 2],
    lut_views: [wgpu::TextureView; 2],
    slots: LutSlots<LutKey>,
    /// Bake output, kept so a bake doesn't allocate it.
    texels: Vec<u32>,
    /// The levels its pipelines are built for.
    bloom_levels: u32,
    /// What of depth of field the tier has (M5 L8).
    depth_of_field: DepthOfFieldSettings,
    /// Inventory declarations survive tiers without soft backdrops or main-view depth of field.
    declared_insets: bool,
    declared_focus: bool,
    /// The last prepared frame draws depth of field on the main view.
    focus: bool,
    /// The tier has bends (M5 L6, [`RenderSettings::distortion`](crate::RenderSettings::distortion)): without,
    /// no distorted composite is ever built.
    distortion: bool,
    /// An inventory declared bends ([`Self::build_distortion`]), or the post pass of a tier this one replaced
    /// held them: on a tier with bends every variant built ahead from then on is built with its distorted form
    /// too, so a variant a later inventory adds (a screen effect's) draws a bend without building it on the
    /// frame. A tier without bends keeps the declaration for the tier it changes to (M4 T3), building nothing.
    bends: bool,
    /// The last prepared frame reads the frame through bends: its fused pass draws a distorted composite.
    distorting: bool,
    /// How a frame smaller than the target reaches it (M5 L14): bilinear in the fused pass, or the upscale and
    /// sharpen after it.
    upscaler: Upscaler,
    /// Why `upscaler` isn't what the settings asked for (M6 W17b): MetalFX's spatial scaler on a device without.
    upscaler_fallback: Option<UpscalerFallback>,
    /// The upscaler's constants and their group 0: only on a tier that upscales along edges, or MetalFX's arm.
    upscale: Option<UpscaleGroup>,
    /// MetalFX's spatial scalers and their output (M6 W17b): only under its arm.
    metal_fx: Option<Box<MetalFxSpatial>>,
    /// Light shafts' constants and their group 0 (M5 L13): only on a tier that has them.
    shafts: Option<ShaftGroup>,
    /// The shafts the last prepared frame draws, where the tier has them, they aren't shed, the key asks and bloom
    /// runs: the sizes are `record`'s.
    shaft_frame: Option<(ShaftFrame, ShaftSource)>,
    /// The thermal ladder sheds the shafts ([`Self::shed_shafts`]).
    shed_shafts: bool,
    /// The last prepared frame draws the glare's arms (M6 V15): the tier has glare, and bloom's chain runs with an
    /// intensity, down to the quarter that makes them.
    glaring: bool,
    /// Levels the thermal ladder sheds in place, from the widest ([`Self::shed_bloom_levels`]).
    shed_levels: u32,
    /// Bloom and its dependent passes all use the ladder state seen at preparation.
    prepared_levels: u32,
    /// Eye adaptation's pass (M6 V4): only on a tier that has it. Boxed: a renderer moves whole.
    adaptation: Option<Box<EyeAdaptation>>,
    /// The flares' step's buffers (M6 V10b), on every pass; its pipeline is [`Slot::Flare`]'s. Boxed likewise.
    flare: Box<FlareStep>,
    bind_groups: Box<BindGroups>,
    /// What the last `prepare` decided: boxed, as it's over a kilobyte and a renderer is moved whole.
    uniforms: Box<PostUniforms>,
    variant: Variant,
    /// The LUT slots grades A and B read.
    bound: [usize; 2],
    bloom: bool,
    bakes: u32,
    stats: PostStats,
}

/// Post's pipelines rebuilt from edited shader sources, with the module later ones come from
/// ([`PostProcess::rebuild`]).
#[derive(Debug)]
pub(crate) struct RebuiltPipelines {
    module: Modules,
    pipelines: Pipelines,
    /// Eye adaptation's (M6 V4), where the tier has it.
    adaptation: Option<wgpu::ComputePipeline>,
}

impl RebuiltPipelines {
    /// How many pipelines were rebuilt, for
    /// [`Renderer::set_shader_sources`](crate::Renderer::set_shader_sources)'s count.
    pub(crate) fn count(&self) -> u32 {
        self.pipelines.count() + u32::from(self.adaptation.is_some())
    }
}

/// The upscaler's constants buffer and the group 0 that binds it (M5 L14).
#[derive(Debug)]
struct UpscaleGroup {
    buffer: wgpu::Buffer,
    shared: wgpu::BindGroup,
}

/// MetalFX's spatial scaler in the edge upscale's place (M6 W17b, [`Upscaler::MetalFx`]): a scaler for each scene
/// size frames have drawn at, and the persistent output they all write, at the target's size and format.
#[derive(Debug)]
struct MetalFxSpatial {
    /// Made for the output's size; the oldest goes past [`MetalFxSpatial::KEPT`].
    scalers: Vec<SpatialScaler>,
    /// Scene sizes MetalFX refused at this output size: the fused pass's bilinear read draws them.
    refused: Vec<(u32, u32)>,
    output: Option<MetalFxOutput>,
    /// The output was made for a frame that never ran, so the next clears it.
    unclear: bool,
    /// This frame's graph clears the output.
    clearing: bool,
    made: u32,
    cost: sapphire_rhi::metal_fx::ScalerCost,
}

/// MetalFX's output, which only raw code writes: wgpu clears it once before, as it can't see MetalFX's writes and
/// would otherwise clear it before the sharpen reads it (`sapphire_rhi::metal_fx`).
#[derive(Debug)]
struct MetalFxOutput {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl MetalFxSpatial {
    /// The scalers kept, past which the oldest goes: a phone's own scale, the ladder's rungs and its floor.
    const KEPT: usize = 6;
    /// What MetalFX's input is made with: the fused pass's output, a frame graph transient of the target's
    /// format.
    const INPUT: wgpu::TextureUsages =
        wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::TEXTURE_BINDING);
    /// What its output is made with: a render target, which MetalFX writes, and sampled by the sharpen.
    const OUTPUT: wgpu::TextureUsages = Self::INPUT;

    fn new() -> Self {
        Self {
            scalers: Vec::new(),
            refused: Vec::new(),
            output: None,
            unclear: false,
            clearing: false,
            made: 0,
            cost: Default::default(),
        }
    }

    /// Whether a frame from `input` to `output` has its scaler and output made ([`Self::ready`]).
    fn drawable(&self, input: (u32, u32), output: (u32, u32)) -> bool {
        let sized =
            self.output.as_ref().is_some_and(|made| (made.texture.width(), made.texture.height()) == output);
        sized && self.scalers.iter().any(|scaler| scaler.desc().input_size == input)
    }

    /// Readies a scaler from `input` to `output` in `format` and the output it writes, making what isn't made:
    /// false where MetalFX refuses the sizes.
    fn ready(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        input: (u32, u32),
        output: (u32, u32),
    ) -> bool {
        let size = |made: &MetalFxOutput| (made.texture.width(), made.texture.height());
        let sized = self.output.as_ref().is_some_and(|made| size(made) == output);
        if !sized {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("metal fx upscale"),
                size: wgpu::Extent3d { width: output.0, height: output.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: Self::OUTPUT,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            self.output = Some(MetalFxOutput { texture, view });
            self.scalers.clear();
            self.refused.clear();
            self.unclear = true;
        }
        if self.refused.contains(&input) {
            return false;
        }
        if self.scalers.iter().any(|scaler| scaler.desc().input_size == input) {
            return true;
        }
        let desc = SpatialScalerDesc {
            input_size: input,
            output_size: output,
            color: ScalerTexture { format, usage: Self::INPUT },
            output: ScalerTexture { format, usage: Self::OUTPUT },
        };
        match SpatialScaler::new(device, &desc) {
            Ok(scaler) => {
                (self.made, self.cost) = (self.made + 1, scaler.cost());
                tracing::debug!(
                    target: crate::LOG_TARGET,
                    ?input,
                    ?output,
                    creation = ?scaler.cost().creation,
                    bytes = scaler.cost().bytes,
                    "made a MetalFX spatial scaler"
                );
                if self.scalers.len() == Self::KEPT {
                    self.scalers.remove(0);
                }
                self.scalers.push(scaler);
                true
            }
            Err(error) => {
                tracing::warn!(
                    target: crate::LOG_TARGET,
                    %error,
                    ?input,
                    ?output,
                    "MetalFX refused a spatial scaler: frames at this size upscale bilinearly"
                );
                self.refused.push(input);
                false
            }
        }
    }
}

/// Logs a frame MetalFX's spatial scaler couldn't encode, once a process: its textures are the ones it was made
/// for, so this is a bug.
fn report_encode(error: &MetalFxError) {
    static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::error!(target: crate::LOG_TARGET, %error, "MetalFX couldn't upscale a frame: the sharpen reads its last");
    }
}

/// Light shafts' constants buffer and the group 0 that binds it with post's own (M5 L13).
#[derive(Debug)]
struct ShaftGroup {
    buffer: wgpu::Buffer,
    shared: wgpu::BindGroup,
}

/// Post's pipelines with what a warm-up built ([`PostProcess::warm`]).
#[derive(Debug)]
pub(crate) struct WarmedPost(Pipelines);

/// Group 1 layouts, by the textures a pass reads.
#[derive(Clone, Debug)]
struct Layouts {
    /// Down: `texture0`.
    one: wgpu::BindGroupLayout,
    /// Up: `texture0` and `texture1`; the prefilter: its input and the scene color whose alpha
    /// is the character mask.
    two: wgpu::BindGroupLayout,
    /// Composite: both, the two LUTs, the diffusion glow's bloom level and the scene color whose
    /// alpha is the character mask (the screen effects').
    composite: wgpu::BindGroupLayout,
    /// Depth of field's prepare (M5 L8): `texture0` and the scene prepass's depth at binding 6.
    focus_depth: wgpu::BindGroupLayout,
    /// Depth of field's composite: `texture0`, `texture1` and the depth at binding 6.
    focus_composite: wgpu::BindGroupLayout,
    /// The distorted composites (M5 L6): the composite's six, the bends' offsets at binding 6 and the character
    /// mask the bends keep characters out of at binding 7.
    distorted: wgpu::BindGroupLayout,
    /// The upscaler's group 0 (M5 L14): its constants and nearest sampler at bindings 2 and 3, past what post's own
    /// group 0 binds.
    upscale: wgpu::BindGroupLayout,
    /// Light shafts' group 0 (M5 L13): post's constants and sampler, and the shafts' constants at binding 4.
    shaft: wgpu::BindGroupLayout,
    /// The shafts' mask: the scene prepass's depth at binding 8.
    shaft_mask: wgpu::BindGroupLayout,
    /// Bloom's top up level with the shafts: `texture0`, `texture1` and the march at binding 9.
    shaft_up: wgpu::BindGroupLayout,
}

/// Where depth of field's passes bind their textures: `focus.wgsl` puts the depth at binding 6, past the
/// textures post's own passes bind.
const FOCUS_DEPTH_BINDINGS: [u32; 2] = [0, 6];
const FOCUS_COMPOSITE_BINDINGS: [u32; 3] = [0, 1, 6];
/// Where light shafts' passes bind theirs (M5 L13): `post_shafts.wgsl` puts the depth at 8 and the march at 9.
const SHAFT_MASK_BINDINGS: [u32; 1] = [8];
const SHAFT_UP_BINDINGS: [u32; 3] = [0, 1, 9];

/// A group 1 bind group, for the most textures a post pass reads: a distorted composite's eight.
type CachedBindGroup = bind_cache::CachedBindGroup<8>;

/// One cache per pass position, so each always sees the same layout.
#[derive(Debug, Default)]
struct BindGroups {
    composite: CachedBindGroup,
    distorted: CachedBindGroup,
    prefilter: CachedBindGroup,
    focus_prepare: CachedBindGroup,
    focus_gather: CachedBindGroup,
    focus_composite: CachedBindGroup,
    upscale_edge: CachedBindGroup,
    upscale_sharpen: CachedBindGroup,
    shaft_mask: CachedBindGroup,
    shaft_march: CachedBindGroup,
    shaft_up: CachedBindGroup,
    down: [CachedBindGroup; MAX_BLOOM_LEVELS as usize - 1],
    up: [CachedBindGroup; MAX_BLOOM_LEVELS as usize - 1],
}

/// An inset's share of post (M3 U6, `inset`): its constants, their group 0, and its resolve's group 1.
#[derive(Debug)]
pub(crate) struct InsetPost {
    shared: wgpu::BindGroup,
    cache: CachedBindGroup,
    /// Its soft backdrop's group 1 (M5 L8).
    backdrop: CachedBindGroup,
}

/// The frame's textures [`PostProcess::record`] reads and writes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PostInputs {
    /// The main pass's HDR output, or temporal AA's resolve of it.
    pub input: TextureId,
    /// The main pass's own output, whose alpha is the character mask: `input` itself without temporal AA.
    pub scene_color: TextureId,
    /// The scene prepass's depth, which depth of field reads (M5 L8): only under temporal AA, which keeps it.
    pub depth: Option<TextureId>,
    /// Where the fused composite writes.
    pub target: TextureId,
    /// Effects' bends' offsets (M5 L6, the `vfx` module's `distortion`), which a frame with bends reads the frame
    /// through: `None` without any.
    pub distortion: Option<TextureId>,
    /// The scene prepass's depth, which light shafts read the sky from (M5 L13), on a frame that draws them: their
    /// read makes the prepass run (M6 F3). `None` draws no shafts.
    pub shaft_depth: Option<TextureId>,
}

/// An inset's resolve, which [`PostProcess::record`] adds after post's own passes: its scene, exposed
/// and graded, into its picture.
pub(crate) struct InsetResolve<'f> {
    pub post: &'f mut InsetPost,
    pub scene: TextureId,
    pub picture: TextureId,
    /// Blur what of its scene isn't a character first (M5 L8, `focus`).
    pub soft_backdrop: bool,
}

/// A texture a fullscreen pass samples: one from the frame graph or a persistent one.
#[derive(Clone, Copy)]
enum Input<'f> {
    Graph(TextureId),
    View(&'f wgpu::TextureView),
}

/// What a fullscreen pass draws with.
struct Fullscreen<'f> {
    device: &'f wgpu::Device,
    labels: bool,
    pipeline: &'f wgpu::RenderPipeline,
    shared: &'f wgpu::BindGroup,
    layout: &'f wgpu::BindGroupLayout,
    cache: &'f mut CachedBindGroup,
    /// Post's counts, which its draw adds to.
    counter: &'f Counter,
    /// Where it binds its textures: empty for 0, 1, … in order.
    bindings: &'static [u32],
    /// What draws over its output in its render pass, after its triangle (M6 F1): the frame's last pass's.
    overlays: Option<Overlays<'f>>,
}

impl PostProcess {
    /// Whether the edge upscale is built in half precision (M6 P7).
    pub(crate) fn half_upscale(&self) -> bool {
        self.module.half_upscale()
    }

    /// Creates post-processing, writing `output_format` (the target's), with `bloom_levels` and
    /// the tier's `effects`, and builds the pipelines of `variants` (the module docs' "Building
    /// the variants"). `distortion` says the tier has bends (M5 L6), and `upscaler` how a smaller frame reaches
    /// the target (M5 L14): the edge upscaler's pipelines build here, where the tier has it, and light shafts' with
    /// `shafts` (M5 L13), their mask reading the storm deck's gaps where `clouds` (M6 V16: the tier's world takes
    /// the deck's shadow), eye adaptation's with `adaptation` (M6 V4) and the glare's where `glare` is on (M6 V15).
    /// Fails if the device
    /// can't filter the
    /// grading LUTs' format. The scene-color format is the renderer's to check: it is the main pass's
    /// attachment.
    #[expect(clippy::too_many_arguments, reason = "a tier's post settings, each its own")]
    pub(crate) fn new(
        gpu: &GpuContext,
        output_format: wgpu::TextureFormat,
        bloom_levels: u32,
        effects: PostEffectSettings,
        depth_of_field: DepthOfFieldSettings,
        distortion: bool,
        upscaler: Upscaler,
        shafts: bool,
        clouds: bool,
        adaptation: bool,
        glare: GlareSettings,
        variants: PostVariants,
        half_upscale: bool,
        builds: &PipelineBuilds,
        sources: &ShaderSources,
    ) -> Result<Self, RenderError> {
        if !gpu.format_support(LUT_FORMAT).filterable {
            return Err(RenderError::NotFilterable(LUT_FORMAT));
        }
        // Bloom has no alpha and needs little precision: half the bandwidth where it renders.
        let compact = gpu.format_support(wgpu::TextureFormat::Rg11b10Ufloat);
        let bloom_format = if compact.renderable && compact.filterable {
            wgpu::TextureFormat::Rg11b10Ufloat
        } else {
            SCENE_COLOR_FORMAT
        };
        let device = gpu.device();
        use wgpu::ShaderStages as S;
        let texture = |binding, visibility, dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: dimension,
                multisampled: false,
            },
            count: None,
        };
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let flat = wgpu::TextureViewDimension::D2;
        let volume = wgpu::TextureViewDimension::D3;
        let depth = wgpu::BindGroupLayoutEntry {
            binding: 6,
            visibility: S::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: flat,
                multisampled: false,
            },
            count: None,
        };
        let shared_entries = [
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: S::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(size_of::<PostUniforms>() as u64),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: S::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ];
        let shared_layout = layout("post", &shared_entries);
        let fragment = S::FRAGMENT;
        let layouts = Layouts {
            one: layout("post one texture", &[texture(0, fragment, flat)]),
            two: layout("post two textures", &[texture(0, fragment, flat), texture(1, fragment, flat)]),
            composite: layout(
                "post composite",
                &[
                    texture(0, fragment, flat),
                    texture(1, fragment, flat),
                    texture(2, fragment, volume),
                    texture(3, fragment, volume),
                    texture(4, fragment, flat),
                    texture(5, fragment, flat),
                ],
            ),
            focus_depth: layout("focus prepare", &[texture(0, fragment, flat), depth]),
            focus_composite: layout(
                "focus composite",
                &[texture(0, fragment, flat), texture(1, fragment, flat), depth],
            ),
            distorted: layout(
                "post distorted",
                &[
                    texture(0, fragment, flat),
                    texture(1, fragment, flat),
                    texture(2, fragment, volume),
                    texture(3, fragment, volume),
                    texture(4, fragment, flat),
                    texture(5, fragment, flat),
                    texture(6, fragment, flat),
                    texture(7, fragment, flat),
                ],
            ),
            upscale: layout(
                "upscale",
                &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: fragment,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: NonZeroU64::new(size_of::<UpscaleUniforms>() as u64),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: fragment,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                        count: None,
                    },
                ],
            ),
            shaft: layout(
                "light shafts",
                &[
                    shared_entries[0],
                    shared_entries[1],
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: fragment,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: NonZeroU64::new(size_of::<ShaftUniforms>() as u64),
                        },
                        count: None,
                    },
                ],
            ),
            shaft_mask: layout("shaft mask", &[wgpu::BindGroupLayoutEntry { binding: 8, ..depth }]),
            shaft_up: layout(
                "bloom up with shafts",
                &[texture(0, fragment, flat), texture(1, fragment, flat), texture(9, fragment, flat)],
            ),
        };

        let builder = Builder {
            device: device.clone(),
            shared_layout,
            layouts,
            bloom_format,
            output_format,
            effects,
            glare,
            flare: flare::layouts(device, size_of::<PostUniforms>() as u64),
            clouds: shafts && clouds,
            builds: builds.clone(),
        };
        // MetalFX's spatial scaler (M6 W17b) only where the device runs it: elsewhere the edge upscaler with its
        // sharpen, and the stats say why. Warned once a process: the device's caps don't change.
        let (upscaler, upscaler_fallback) = upscaler.on(gpu.caps().metal_fx.spatial);
        static UPSCALER_WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if upscaler_fallback.is_some() && !UPSCALER_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            tracing::warn!(
                target: crate::LOG_TARGET,
                adapter = %gpu.caps().adapter.name,
                "the device has no MetalFX spatial scaler: the edge upscaler draws in its place"
            );
        }
        let module = Modules::new(device, sources, half_upscale && upscaler.edge());
        let bloom_levels = bloom_levels.min(MAX_BLOOM_LEVELS);
        let mut pipelines = Pipelines::default();
        // The upscaler's with the variants: a phone's frames are below scale 1 from the first (`upscale`).
        let upscaling = upscaler.passes().iter().map(|&pass| Slot::Upscale(pass));
        // Light shafts' with them (M5 L13): the frame a key's strength first rises from zero builds nothing.
        let shafting = ShaftPass::ALL.map(Slot::Shafts).into_iter().filter(|_| shafts);
        // The glare's (M6 V15) likewise, where the chain reaches the quarter that makes its arms.
        let glaring = glare.draws(bloom_levels).then_some(Slot::Glare);
        let slots = Slot::within(variants, bloom_levels).chain(upscaling).chain(shafting).chain(glaring);
        // Eye adaptation (M6 V4) writes the adapted exposure into these, and the flares' step (M6 V10b) their eased
        // visibility, as storage.
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post uniforms"),
            size: size_of::<PostUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        // Eye adaptation's pipeline beside the variants' (M6 Z1d): after them, it was the last of a cold making.
        // Edited sources keep it after them, on this thread, as before.
        let (built, adaptation) = BuildOn::sources(!sources.is_compiled_in()).join(
            || pipelines.build_all(&builder, &module, slots, BuildOn::Jobs),
            || {
                adaptation
                    .then(|| Box::new(EyeAdaptation::new(device, builds, module.full(), &uniform_buffer)))
            },
        );
        let upscale = upscaler.passes_after().then(|| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("upscale uniforms"),
                size: size_of::<UpscaleUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            // Texels read through a nearest sampler at their centers, clamped to the edge, rather than loaded:
            // the same values, without a load's bounds checks.
            let nearest = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("upscale nearest clamp"),
                ..Default::default()
            });
            let shared = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("upscale"),
                layout: &builder.layouts.upscale,
                entries: &[
                    wgpu::BindGroupEntry { binding: 2, resource: buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&nearest) },
                ],
            });
            UpscaleGroup { buffer, shared }
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shared = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post"),
            layout: &builder.shared_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let flare = Box::new(FlareStep::new(device, &builder.flare[0], &sampler, &uniform_buffer));
        let shafts = shafts.then(|| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("light shaft uniforms"),
                size: size_of::<ShaftUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let shared = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("light shafts"),
                layout: &builder.layouts.shaft,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                    wgpu::BindGroupEntry { binding: 4, resource: buffer.as_entire_binding() },
                ],
            });
            ShaftGroup { buffer, shared }
        });
        // wgpu zero-initializes textures, so this one is black without an upload.
        let no_bloom = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("no bloom"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let luts = std::array::from_fn(|_| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("grading LUT"),
                size: wgpu::Extent3d { width: LUT_SIZE, height: LUT_SIZE, depth_or_array_layers: LUT_SIZE },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: LUT_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        });
        let lut_views = [0, 1].map(|slot: usize| luts[slot].create_view(&Default::default()));
        tracing::debug!(
            target: crate::LOG_TARGET,
            ?bloom_format,
            bloom_levels,
            ?variants,
            pipelines = built,
            "post-processing created"
        );
        Ok(Self {
            builder,
            module,
            pipelines,
            ready: variants,
            first_use_builds: 0,
            uniform_buffer,
            shared,
            sampler,
            no_bloom,
            luts,
            lut_views,
            slots: LutSlots::default(),
            texels: vec![0; LUT_TEXELS],
            bloom_levels,
            depth_of_field,
            focus: false,
            distortion,
            bends: false,
            declared_insets: false,
            declared_focus: false,
            distorting: false,
            upscaler,
            upscaler_fallback,
            upscale,
            metal_fx: matches!(upscaler, Upscaler::MetalFx { .. }).then(|| Box::new(MetalFxSpatial::new())),
            shafts,
            shaft_frame: None,
            shed_shafts: false,
            glaring: false,
            shed_levels: 0,
            prepared_levels: bloom_levels,
            adaptation,
            flare,
            bind_groups: Box::default(),
            uniforms: Box::default(),
            variant: Variant::default(),
            bound: [0, 0],
            bloom: false,
            bakes: 0,
            stats: PostStats::default(),
        })
    }

    /// Builds the variants of `variants` that aren't built yet, with those of every earlier call
    /// and of the renderer's settings: every combination of the switches they turn on, so
    /// whatever a frame draws within them is ready. Says how many pipelines it built.
    pub(crate) fn prewarm(&mut self, variants: PostVariants, on: BuildOn) -> u32 {
        self.ready |= variants;
        let slots = self.ready_slots(self.ready, self.bends);
        let built = self.pipelines.build_all(&self.builder, &self.module, slots, on);
        if built > 0 {
            tracing::debug!(target: crate::LOG_TARGET, built, ready = ?self.ready, "post variants prewarmed");
        }
        built
    }

    /// Draws `levels` fewer bloom levels from the next frame, the widest first (the thermal ladder's
    /// [`OptionalPass::BloomLevel`](crate::quality::OptionalPass::BloomLevel)): a shorter chain of the
    /// same pipelines, so nothing builds.
    pub(crate) fn shed_bloom_levels(&mut self, levels: u32) {
        self.shed_levels = levels.min(self.bloom_levels);
    }

    /// Draws no light shafts from the next frame while `shed` (the thermal ladder's
    /// [`OptionalPass::Shafts`](crate::quality::OptionalPass::Shafts), M5 L13): their pipelines stay built, so
    /// nothing builds when they come back.
    pub(crate) fn shed_shafts(&mut self, shed: bool) {
        self.shed_shafts = shed;
    }

    /// The levels a frame draws.
    fn drawn_levels(&self) -> u32 {
        self.bloom_levels - self.shed_levels
    }

    /// Declares an inventory's insets and builds any missing pipelines the tier supports (M3 U6).
    pub(crate) fn build_inset(&mut self, on: BuildOn) -> u32 {
        self.declared_insets = true;
        let slots = self.inset_slots();
        self.pipelines.build_all(&self.builder, &self.module, slots, on)
    }

    /// The inset resolve's pipeline, and the soft backdrop's where the tier has it (M5 L8): what an inventory
    /// declaring insets builds, so an inset that asks for a soft backdrop builds nothing on its first frame.
    fn inset_slots(&self) -> Vec<Slot> {
        let backdrop = self.depth_of_field.insets.then_some(Slot::Focus(FocusPass::Backdrop));
        [Slot::Inset].into_iter().chain(backdrop).collect()
    }

    /// The main view's depth of field passes the tier has (M5 L8): none without it.
    fn focus_slots(&self) -> Vec<Slot> {
        let view = [FocusPass::Prepare, FocusPass::Gather, FocusPass::Composite];
        view.into_iter().filter(|&pass| self.depth_of_field.has(pass)).map(Slot::Focus).collect()
    }

    /// The pipelines of `ready`'s variants, with their distorted composites if `bends` and the tier has bends
    /// (M5 L6).
    fn ready_slots(&self, ready: PostVariants, bends: bool) -> Vec<Slot> {
        let slots = Slot::within(ready, self.bloom_levels);
        let distorted = Slot::within(ready, self.bloom_levels).filter_map(Slot::distorted);
        slots.chain(distorted.filter(|_| bends && self.distortion)).collect()
    }

    /// Builds the distorted composites of the variants built ahead unless they are built (M5 L6): an inventory's
    /// that declares bends, while nothing draws; and from then on every variant built ahead has its distorted
    /// form too. Says how many it built; none on a tier without bends.
    pub(crate) fn build_distortion(&mut self, on: BuildOn) -> u32 {
        self.bends = true;
        let slots = self.ready_slots(self.ready, self.bends);
        self.pipelines.build_all(&self.builder, &self.module, slots, on)
    }

    /// Declares main-view depth of field and builds any missing pipelines the tier supports (M5 L8).
    pub(crate) fn build_focus(&mut self, on: BuildOn) -> u32 {
        self.declared_focus = true;
        let slots = self.focus_slots();
        self.pipelines.build_all(&self.builder, &self.module, slots, on)
    }

    /// What these have built and are ready for: what a post pass of another tier builds before it takes this
    /// one's place (M4 T3, [`Self::build_held`]).
    pub(crate) fn held(&self) -> PostShape {
        let built = Slot::all().chain(Slot::others()).filter(|&slot| self.pipelines.built(slot));
        PostShape {
            ready: self.ready,
            slots: built.collect(),
            bends: self.bends,
            insets: self.declared_insets,
            focus: self.declared_focus,
        }
    }

    /// Builds what another post pass's [`Self::held`] says it has, where `on` says.
    pub(crate) fn build_held(&mut self, held: &PostShape, on: BuildOn) {
        self.ready |= held.ready;
        self.bends |= held.bends;
        // Of the other's first uses, those this pass can draw: a shorter bloom chain draws fewer levels.
        let drawable: Vec<Slot> = Slot::within(PostVariants::ALL, self.bloom_levels)
            .chain(Slot::others().filter(|slot| {
                let passes = (self.shafts.is_some(), self.pipelines.get(Slot::Glare).is_some());
                slot.drawable_with(self.depth_of_field, self.distortion, self.upscaler, passes)
            }))
            .collect();
        let carried = held.slots.iter().copied().filter(|slot| drawable.contains(slot));
        // Each batch skips slots already built, including those covered by a previous batch.
        let ready = self.ready_slots(self.ready, self.bends);
        self.pipelines.build_all(&self.builder, &self.module, ready, on);
        self.pipelines.build_all(&self.builder, &self.module, carried, on);
        if held.insets {
            self.build_inset(on);
        }
        if held.focus {
            self.build_focus(on);
        }
    }

    /// A warm-up's step (`warm_up`): what [`Self::prewarm`] of `variants`, with `inset` [`Self::build_inset`],
    /// [`Self::build_color_vision`] of each of `color_vision`, with `focus` [`Self::build_focus`] and with
    /// `distortion` [`Self::build_distortion`] would build, on a clone of these, where `on` says, for
    /// [`Self::adopt`]. `None` when it's built.
    pub(crate) fn warm(
        &self,
        variants: PostVariants,
        inset: bool,
        color_vision: &[Dichromacy],
        focus: bool,
        distortion: bool,
        on: BuildOn,
    ) -> Option<Step<WarmedPost>> {
        let inset = if inset { self.inset_slots() } else { Vec::new() };
        let focus = if focus { self.focus_slots() } else { Vec::new() };
        let slots: Vec<Slot> = self
            .ready_slots(self.ready | variants, distortion || self.bends)
            .into_iter()
            .chain(inset)
            .chain(focus)
            .chain(color_vision.iter().map(|&dichromacy| Slot::ColorVision(dichromacy)))
            .filter(|&slot| !self.pipelines.built(slot))
            .collect();
        if slots.is_empty() {
            return None;
        }
        let (builder, module, mut pipelines) =
            (self.builder.clone(), self.module.clone(), self.pipelines.clone());
        Some(Box::new(move |_, _| {
            pipelines.build_all(&builder, &module, slots, on);
            WarmedPost(pipelines)
        }))
    }

    /// Takes in what a warm-up built that isn't built yet.
    pub(crate) fn adopt(&mut self, warmed: WarmedPost) {
        self.pipelines.adopt(warmed.0);
    }

    /// Builds the colour-vision view's pipeline for `dichromacy` unless it is built (M4 A5,
    /// [`color_vision`](crate::color_vision)): an inventory's, while nothing draws, or a first use, in the frame
    /// that first shows it. Says how many it built.
    pub(crate) fn build_color_vision(&mut self, dichromacy: Dichromacy, on: BuildOn) -> u32 {
        self.pipelines.build_all(&self.builder, &self.module, [Slot::ColorVision(dichromacy)], on)
    }

    /// What the colour-vision view draws `dichromacy` with, once [`Self::build_color_vision`] built it.
    pub(crate) fn color_vision_draw(
        &self,
        dichromacy: Dichromacy,
        previous: Option<ColorVisionDraw>,
    ) -> Option<ColorVisionDraw> {
        let layout = &self.builder.layouts.one;
        let cache = previous.filter(|old| &old.layout == layout).map(|old| old.cache).unwrap_or_default();
        Some(ColorVisionDraw {
            device: self.builder.device.clone(),
            pipeline: self.pipelines.get(Slot::ColorVision(dichromacy))?.clone(),
            shared: self.shared.clone(),
            layout: layout.clone(),
            cache,
        })
    }

    /// A new inset's constants buffer and groups.
    pub(crate) fn inset_post(&self) -> (wgpu::Buffer, InsetPost) {
        let device = &self.builder.device;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("inset post uniforms"),
            size: size_of::<PostUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shared = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("inset post"),
            layout: &self.builder.shared_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        (
            buffer,
            InsetPost { shared, cache: CachedBindGroup::default(), backdrop: CachedBindGroup::default() },
        )
    }

    /// An inset's constants this frame, for a picture of `picture` pixels: the frame's grade at the inset's
    /// `exposure` (1 where it isn't a positive number), its picture's pixel as the frame's, its scene read as
    /// `read` says (M6 E2), and its `soft_backdrop`'s blur where the tier has soft backdrops (M5 L8), none of the
    /// main view's focus.
    pub(crate) fn inset_uniforms(
        &self,
        exposure: f32,
        soft_backdrop: f32,
        picture: (u32, u32),
        read: crate::inset::SceneRead,
    ) -> PostUniforms {
        let mut uniforms = *self.uniforms;
        uniforms.composite[0] = if exposure.is_finite() && exposure > 0.0 { exposure } else { 1.0 };
        uniforms.composite[3] = read.mode();
        let (width, height) = (picture.0.max(1) as f32, picture.1.max(1) as f32);
        uniforms.frame = [width / height, 1.0 / width, 1.0 / height, uniforms.frame[3]];
        let blur = if self.depth_of_field.insets { focus::backdrop_blur(soft_backdrop) } else { 0.0 };
        uniforms.focus = [0.0; 4];
        uniforms.focus_blur = [0.0, 0.0, blur, 0.0];
        // The frame's screen effects aren't an inset's: only a cut-in's own lines draw in one.
        uniforms.effects = GpuEffects::new(&PostEffects::NONE).0;
        uniforms.cutin = GpuCutIn::default();
        uniforms
    }

    /// A cut-in's constants this frame (M5 L10): [`Self::inset_uniforms`], with `cutin`'s backdrop gradient and
    /// its speed lines over the backdrop alone, for a picture of `size` pixels (its scene read as `read` says)
    /// whose backdrop's near side is `near`. The frame's own effects aren't a cut-in's: it draws only its own
    /// lines, and no soft backdrop, whose pass would draw in place of its gradient.
    pub(crate) fn cutin_uniforms(
        &self,
        exposure: f32,
        cutin: &crate::InsetCutIn,
        near: Vec3,
        size: (u32, u32),
        read: crate::inset::SceneRead,
    ) -> PostUniforms {
        let mut uniforms = self.inset_uniforms(exposure, 0.0, size, read);
        let finite = |value: Vec3| if value.is_finite() { value.max(Vec3::ZERO) } else { near };
        let effects = PostEffects {
            speed_lines: SpeedLines { coverage: EffectCoverage::WORLD, ..cutin.lines },
            ..PostEffects::NONE
        };
        uniforms.effects = GpuEffects::new(&effects).0;
        let toward = if cutin.toward.is_finite() { cutin.toward } else { glam::Vec2::ZERO };
        let on = toward != glam::Vec2::ZERO;
        uniforms.cutin = GpuCutIn {
            far: (finite(cutin.backdrop_far) - near).extend(0.0).to_array(),
            toward: [toward.x, toward.y, if on { 1.0 } else { 0.0 }, 0.0],
        };
        uniforms
    }

    /// Builds what a frame showing insets draws them with unless it is built: their resolve, and with
    /// `soft_backdrop` (an inset asks for one) the soft backdrop's pipeline where the tier has it (M5 L8). A
    /// first use, when no inventory declared insets. Says how many it built.
    pub(crate) fn build_inset_drawn(&mut self, soft_backdrop: bool, on: BuildOn) -> u32 {
        let backdrop =
            (soft_backdrop && self.depth_of_field.insets).then_some(Slot::Focus(FocusPass::Backdrop));
        let slots = [Slot::Inset].into_iter().chain(backdrop);
        self.pipelines.build_all(&self.builder, &self.module, slots, on)
    }

    /// What an inset's grade is made of this frame: the LUT blend and shaper, the slots the grades read,
    /// and the bakes so far, which change when a slot is baked again. Equal values grade alike.
    pub(crate) fn inset_grade(&self) -> [u32; 8] {
        let [x, y, z, w] = self.uniforms.lut.map(f32::to_bits);
        let [a, b] = self.bound.map(|slot| slot as u32);
        [self.uniforms.composite[2].to_bits(), x, y, z, w, a, b, self.bakes]
    }

    /// The pipelines built so far, to build again from new sources (shader hot reload, off the
    /// frame thread: `shader_builds`) for [`Self::set_pipelines`]: only those, and later ones
    /// from the new module.
    pub(crate) fn rebuild(&self) -> Step<RebuiltPipelines> {
        let (builder, built) = (self.builder.clone(), self.pipelines.clone());
        let half_upscale = self.module.half_upscale();
        let adaptation: Option<AdaptationBuilder> =
            self.adaptation.as_ref().map(|adaptation| adaptation.builder());
        Box::new(move |sources, cancel| {
            let module = Modules::new(&builder.device, sources, half_upscale);
            let pipelines = built.rebuilt(&builder, &module, cancel);
            let adaptation =
                adaptation.filter(|_| !cancel.is_set()).map(|adaptation| adaptation.build(module.full()));
            RebuiltPipelines { module, pipelines, adaptation }
        })
    }

    /// The pipelines built so far, which a build off the frame thread checks it rebuilt all of
    /// (`shader_builds`).
    pub(crate) fn pipelines_built(&self) -> u32 {
        self.pipelines.count() + u32::from(self.adaptation.is_some())
    }

    pub(crate) fn set_pipelines(&mut self, rebuilt: RebuiltPipelines) {
        self.module = rebuilt.module;
        self.pipelines = rebuilt.pipelines;
        if let (Some(adaptation), Some(pipeline)) = (self.adaptation.as_mut(), rebuilt.adaptation) {
            adaptation.set_pipeline(pipeline);
        }
    }

    /// Takes the frame's parameters: bakes the LUTs they need that aren't baked yet, computes
    /// the constants `record` uploads and builds the pipelines the frame draws with that aren't
    /// built yet (a variant nothing built ahead: the frame stalls to compile it, counted and
    /// logged). `camera` is the main view's (the frame's aspect, which round gradients and flare
    /// elements need), `bodies` where it sees the sun's and the moon's discs, for their lens flares (M6 V10b), and
    /// `bends` whether the frame's
    /// effects bend the picture (M5 L6): on a tier with bends, its fused pass reads the frame through them.
    /// `shaft_toward` is the direction light shafts stream from (M5 L13), the sky's sun's or its moon's (M6 V10),
    /// and `time` the presentation clock in seconds, which eye adaptation (M6 V4) and the flares' step (M6 V10b)
    /// step by, and `settle` whether they settle at once instead (a cut, a still preview).
    /// Whether the upscaler (M5 L14) draws is `record`'s to say, from the sizes it is given: the render scale
    /// may change between the two.
    #[expect(clippy::too_many_arguments, reason = "the frame's inputs to post, each read once")]
    pub(crate) fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        params: &PostParams,
        camera: Option<&CameraData>,
        (sun, moon): (Option<DiscOnScreen>, Option<DiscOnScreen>),
        shaft_toward: Option<ShaftToward>,
        bends: bool,
        (time, settle): (f64, bool),
    ) {
        profiling::scope!("PostProcess::prepare");
        let aspect = camera.map_or(1.0, |camera| layers::aspect(&camera.proj));
        let layers = Layers::new(params, aspect);
        let (effects, drawn) = GpuEffects::new(&params.effects);
        let mut uniforms = PostUniforms::new(params, &layers, effects);
        let key = |grade| LutKey::new(&params.tone_curve, grade, params.filter_strength);
        let blending = uniforms.composite[2] > 0.0;
        let assignment = self.slots.assign(key(&params.grade_a), blending.then(|| key(&params.grade_b)));
        for slot in [0, 1].into_iter().filter(|&slot| assignment.stale[slot]) {
            let key = self.slots.key(slot).expect("a stale slot was just assigned a key");
            Lut::new(&key).bake(&mut self.texels);
            queue.write_texture(
                self.luts[slot].as_image_copy(),
                bytemuck::cast_slice(&self.texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(LUT_SIZE * size_of::<u32>() as u32),
                    rows_per_image: Some(LUT_SIZE),
                },
                self.luts[slot].size(),
            );
            self.bakes += 1;
            tracing::debug!(target: crate::LOG_TARGET, slot, "baked a grading LUT");
        }
        self.bound = assignment.slots;
        let flare_sun = sun.filter(|_| layers.lens_flare());
        let flare_moon = moon.filter(|_| layers.moon_flare());
        uniforms.frame[0] = aspect;
        // Depth of field (M5 L8): only where the tier has it, with a camera whose depth the frame keeps.
        let near = camera.map_or(0.0, |camera| camera.proj.w_axis.z);
        let focus = focus::constants(&params.focus, near).filter(|_| self.depth_of_field.view);
        self.focus = focus.is_some();
        if let Some((plane, blur)) = focus {
            (uniforms.focus, uniforms.focus_blur) = (plane, blur);
        } else {
            self.bind_groups.focus_prepare = CachedBindGroup::default();
            self.bind_groups.focus_gather = CachedBindGroup::default();
            self.bind_groups.focus_composite = CachedBindGroup::default();
        }
        // The flares' discs (M6 V10b), each whole at half its own luminance: the step reads them where the fused pass
        // finds them.
        let disc =
            |body: DiscOnScreen| [body.uv.x, body.uv.y, body.radius, body.luminance * FLARE_VISIBLE_SHARE];
        uniforms.flare_sun = flare_sun.map_or([0.0; 4], disc);
        uniforms.flare_moon = flare_moon.map_or([0.0; 4], disc);
        self.prepared_levels = self.bloom_levels - self.shed_levels;
        self.bloom = self.prepared_levels > 0 && (uniforms.composite[1] > 0.0 || layers.diffusion());
        // The character mask changes only what blooms.
        self.variant = Variant {
            characters: layers.variant.characters && self.bloom,
            lens_effects: drawn.lens(),
            color_effects: drawn.color(),
            ..layers.variant
        };
        // Light shafts (M5 L13): where the tier has them and the ladder hasn't shed them, with bloom's chain to
        // carry them (two levels or more, an intensity above 0) and the sun where they can be seen.
        let carried = self.bloom && uniforms.composite[1] > 0.0 && self.prepared_levels >= 2;
        self.shaft_frame = camera
            .zip(shaft_toward)
            .filter(|_| self.shafts.is_some() && !self.shed_shafts && carried)
            .and_then(|(camera, toward)| {
                ShaftFrame::toward(
                    &params.shafts,
                    camera,
                    toward,
                    aspect,
                    (self.builder.clouds, uniforms.composite[0]),
                )
            });
        // The glare (M6 V15): where its pipeline is built, on a chain with an intensity that reaches the quarter's
        // next level.
        let built = self.pipelines.get(Slot::Glare).is_some();
        self.glaring = built && carried && self.prepared_levels > 2;
        if self.shaft_frame.is_none() {
            self.bind_groups.shaft_mask = CachedBindGroup::default();
            self.bind_groups.shaft_march = CachedBindGroup::default();
            self.bind_groups.shaft_up = CachedBindGroup::default();
        }
        if !self.bloom {
            self.bind_groups.prefilter = CachedBindGroup::default();
            self.bind_groups.down = Default::default();
            self.bind_groups.up = Default::default();
        } else {
            // Each additional bloom level uses one down and one up group.
            let pairs = (self.bloom_levels - self.shed_levels - 1) as usize;
            self.bind_groups.down[pairs..].fill_with(Default::default);
            self.bind_groups.up[pairs..].fill_with(Default::default);
            if self.shaft_frame.is_some() {
                self.bind_groups.up[0] = CachedBindGroup::default();
            }
        }
        self.stats = PostStats {
            bloom_chain: self.bloom,
            diffusion: layers.diffusion() && self.bloom,
            character_bloom: self.variant.characters,
            gradient_layers: layers.gradient_count,
            lens_flare: flare_sun.is_some(),
            moon_flare: flare_moon.is_some(),
            vignette_tint: layers.vignette_color[..3] != [0.0; 3],
            sharpening: self.variant.sharpen && !self.variant.lens_effects && !drawn.glitch,
            effects: drawn,
            focus: self.focus,
            adaptation: self.adaptation.is_some(),
            glare: self.glaring,
            settled: settle,
            ..PostStats::default()
        };
        // Eye adaptation (M6 V4) from the authored exposure just settled.
        if let Some(adaptation) = &mut self.adaptation {
            let multiplier = uniforms.composite[0];
            adaptation.prepare((multiplier.log2(), multiplier), (time, settle), ADAPTED_WORD);
        }
        // The flares' step (M6 V10b), on a frame with a flare's body in front of the camera, through the layers.
        let stepping = self.variant.layers && (flare_sun.is_some() || flare_moon.is_some());
        self.flare.prepare(queue, stepping, (time, settle), FLARE_WORDS);
        self.stats.flare_step = stepping;
        // Bends (M5 L6): the fused pass of the frame's variant draws its distorted form instead.
        self.distorting = bends && self.distortion && camera.is_some();
        self.stats.distortion = self.distorting;
        if !self.distorting {
            self.bind_groups.distorted = CachedBindGroup::default();
        }
        *self.uniforms = uniforms;
        let focus = if self.focus { self.focus_slots() } else { Vec::new() };
        let distorting = self.distorting;
        // The upscaler's pipelines (M5 L14) build with the renderer, never here.
        let drawn = Slot::drawn(self.variant, self.bloom, self.prepared_levels)
            .map(move |slot| if distorting { slot.distorted().unwrap_or(slot) } else { slot })
            .chain(focus);
        let built = self.pipelines.build(&self.builder, &self.module, drawn);
        if built > 0 {
            self.first_use_builds += built;
            tracing::warn!(
                target: crate::LOG_TARGET,
                built,
                variant = ?self.variant,
                "post built pipelines on first use, stalling the frame: prewarm their variants \
                 (Renderer::prewarm_post)"
            );
        }
    }

    /// The constants for this frame, and the buffer `record`'s caller uploads them to (with the
    /// frame's other uploads, before any post pass runs). `upsample` says the scene renders
    /// smaller than the target (a render scale below 1), so the final pass filters it up;
    /// `output` is the target's size.
    pub(crate) fn uniforms(
        &self,
        upsample: bool,
        (width, height): (u32, u32),
    ) -> (PostUniforms, &wgpu::Buffer) {
        let mut uniforms = *self.uniforms;
        uniforms.composite[3] = if upsample { 1.0 } else { 0.0 };
        uniforms.frame[1] = 1.0 / width.max(1) as f32;
        uniforms.frame[2] = 1.0 / height.max(1) as f32;
        (uniforms, &self.uniform_buffer)
    }

    /// Whether a frame of a scene `input` texels into a target `output`'s draws the upscaler (M5 L14): on a tier
    /// that upscales along edges, while the sizes differ, which they do below render scale 1 without temporal AA
    /// (whose resolve gives post the target's size). Then the fused pass writes `input`'s size, so its constants
    /// are for that size ([`Self::uniforms`] with `upsample` false and `input`). Decided as the frame records, so
    /// a frame whose render scale changed after its `prepare` upscales at the scale it draws at. Under MetalFX's
    /// arm (M6 W17b) only once [`Self::ready_upscale`] made its scaler for the sizes: at sizes MetalFX refuses,
    /// the fused pass reads the scene bilinearly into the target, as without an upscaler.
    pub(crate) fn upscales(&self, input: (u32, u32), output: (u32, u32)) -> bool {
        let built =
            self.upscaler.passes().iter().all(|&pass| self.pipelines.get(Slot::Upscale(pass)).is_some());
        let metal_fx = self.metal_fx.as_ref().is_none_or(|metal_fx| metal_fx.drawable(input, output));
        self.uniforms.effects.chromatic[2] >= 1.0
            && self.upscale.is_some()
            && input != output
            && built
            && metal_fx
    }

    /// [`Self::upscales`], having made what MetalFX's arm needs for the sizes first (M6 W17b): the renderer calls
    /// it before it chooses post's constants, so they and `record` agree.
    pub(crate) fn ready_upscale(&mut self, input: (u32, u32), output: (u32, u32)) -> bool {
        let built =
            self.upscaler.passes().iter().all(|&pass| self.pipelines.get(Slot::Upscale(pass)).is_some());
        if let Some(metal_fx) = self.metal_fx.as_deref_mut()
            && self.uniforms.effects.chromatic[2] >= 1.0
            && self.upscale.is_some()
            && input != output
            && built
        {
            metal_fx.ready(&self.builder.device, self.builder.output_format, input, output);
        }
        let active = self.upscales(input, output);
        if !active {
            // With no next cache miss, both views would outlive eviction from the transient pool.
            self.bind_groups.upscale_edge = CachedBindGroup::default();
            self.bind_groups.upscale_sharpen = CachedBindGroup::default();
        }
        active
    }

    /// A frame that never ran (M6 W17b): MetalFX's output it cleared is still to clear.
    pub(crate) fn frame_lost(&mut self) {
        if let Some(metal_fx) = &mut self.metal_fx {
            metal_fx.unclear |= metal_fx.clearing;
            metal_fx.clearing = false;
        }
    }

    /// Eye adaptation's constants and their destination on a frame that draws post.
    pub(crate) fn adaptation_uniforms(&self) -> Option<(AdaptationUniforms, wgpu::Buffer)> {
        self.adaptation.as_deref().map(EyeAdaptation::uniforms)
    }

    /// The upscaler's constants for a frame [`Self::upscales`] says draws it, and the buffer `record`'s caller
    /// uploads them to with post's own: `None` on a tier without it.
    pub(crate) fn upscale_uniforms(
        &self,
        input: (u32, u32),
        output: (u32, u32),
    ) -> Option<(UpscaleUniforms, &wgpu::Buffer)> {
        let group = self.upscale.as_ref()?;
        Some((UpscaleUniforms::new(self.upscaler, input, output), &group.buffer))
    }

    /// Light shafts' constants (M5 L13) for a frame whose post input is `input` texels, and the buffer `record`'s
    /// caller uploads them to with post's own: `None` unless the frame just prepared draws them.
    pub(crate) fn shaft_uniforms(&self, input: (u32, u32)) -> Option<(ShaftUniforms, &wgpu::Buffer)> {
        let ((frame, _), group) = (self.shaft_frame?, self.shafts.as_ref()?);
        Some((frame.uniforms(input, self.uniforms.composite[1]), &group.buffer))
    }

    /// The bilinear reads the glare's arms take in the frame just prepared (M6 V15) from a post input of `input`
    /// texels: none unless it draws them.
    pub(crate) fn glare_reads(&self, input: (u32, u32)) -> u64 {
        if self.glaring { self.builder.glare.reads(input, self.prepared_levels) } else { 0 }
    }

    /// Which body the frame just prepared streams its light shafts from (M6 V10), if it has any.
    pub(crate) fn shaft_source(&self) -> Option<ShaftSource> {
        self.shaft_frame.map(|(_, source)| source)
    }

    /// Whether the frame just prepared streams its light shafts through the storm deck's gaps (M6 V16).
    pub(crate) fn shaft_deck(&self) -> bool {
        self.shaft_frame.is_some_and(|(frame, _)| frame.has_deck())
    }

    /// Whether the frame just prepared draws light shafts (M5 L13): the tier has them, they're built, and `prepare`
    /// found the sun or the moon, and bloom, to carry them. Such a frame runs the scene prepass for their depth (M6
    /// F3), whose pipelines a renderer with shafts builds.
    pub(crate) fn draws_shafts(&self) -> bool {
        let built = ShaftPass::ALL.iter().all(|&pass| self.pipelines.get(Slot::Shafts(pass)).is_some());
        self.shafts.is_some() && self.shaft_frame.is_some() && built
    }

    /// The frame's authored exposure multiplier (2^EV), which temporal AA weights its resolve by and effects drawn
    /// after it divide by: eye adaptation's offset (M6 V4) reaches post's own passes alone (the `adaptation` module's
    /// "What keeps the authored exposure").
    pub(crate) fn exposure(&self) -> f32 {
        self.uniforms.composite[0]
    }

    /// Whether the frame just prepared reads scene color's alpha, the character mask, as effects raise it where
    /// they cover a character: its bloom's prefilter, or a screen effect that covers characters and the world
    /// differently. Bends (M5 L6) read the mask as the characters left it, so an effect over a character never
    /// lets it bend, and they draw nothing more into it.
    pub(crate) fn reads_character_mask(&self) -> bool {
        self.variant.characters || self.stats.effects.character_mask
    }

    /// Whether the prepared frame draws depth of field's passes, given the scene prepass's depth (temporal AA
    /// keeps it): then [`Self::record`]'s `effects` take the focus composite's output, which nothing else reads
    /// (M6 F6).
    pub(crate) fn focuses(&self) -> bool {
        self.focus
    }

    /// Grading LUTs baked since creation.
    pub(crate) fn bakes(&self) -> u32 {
        self.bakes
    }

    /// At the start of a prepared frame: whether the frame before ran, so what eye adaptation copied for its stats is
    /// read (M6 V4).
    pub(crate) fn settle(&mut self, ran: bool) {
        if let Some(adaptation) = &mut self.adaptation {
            adaptation.settle(ran);
        }
        self.flare.settle(ran);
    }

    /// The flares' step's state on the GPU (M6 V10b), read back with a wait: tests only.
    #[cfg(test)]
    pub(crate) fn flare_state(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> FlareState {
        self.flare.read(device, queue)
    }

    /// What eye adaptation did, read back a few frames late (M6 V4): all zero on a tier without it.
    pub(crate) fn adaptation_stats(&self) -> AdaptationStats {
        self.adaptation.as_deref().map_or_else(AdaptationStats::default, EyeAdaptation::latest)
    }

    /// What the last prepared frame drew, and the pipelines built so far.
    pub(crate) fn stats(&self) -> PostStats {
        let metal_fx = self.metal_fx.as_deref();
        let mask = self.pipelines.get(Slot::Shafts(ShaftPass::Mask)).is_some();
        PostStats {
            pipelines: self.pipelines.count() + u32::from(self.adaptation.is_some()),
            cloud_shaft_pipelines: u32::from(mask && self.builder.clouds),
            first_use_builds: self.first_use_builds,
            upscaler: self.upscaler,
            upscaler_fallback: self.upscaler_fallback,
            metal_fx_scalers: metal_fx.map_or(0, |metal_fx| metal_fx.made),
            metal_fx_bytes: metal_fx.map_or(0, |metal_fx| metal_fx.cost.bytes),
            metal_fx_creation_us: metal_fx
                .map_or(0, |metal_fx| u64::try_from(metal_fx.cost.creation.as_micros()).unwrap_or(u64::MAX)),
            ..self.stats
        }
    }

    /// Adds the bloom chain and the fused composite to `graph`, reading `inputs.input` and writing
    /// `inputs.target` ([`PostInputs`]). Depth of field's passes (M5 L8) come first where the frame has focus,
    /// then `effects`, which takes what post has so far and gives what the rest reads in its place: the
    /// renderer draws the effects that come after temporal AA's resolve there, so they go over the blurred
    /// frame and are never blurred themselves. Each of post's own passes counts its draw in `counter`, but the
    /// upscaler's (M5 L14), which count in `upscale_counter`: where [`Self::upscales`] says so, the fused pass
    /// writes the input's size and they take it to the target's. `overlays`, the interface and debug lines over
    /// the finished frame, draw in the sharpen's pass on a frame that upscales (M6 F1, [`Overlays`]). Returns the
    /// fused pass's output, the edge upscaler's input, on a frame that upscales (M6 B6's counters read it), and the
    /// overlays it didn't draw, for passes of their own.
    #[expect(
        clippy::too_many_arguments,
        reason = "the frame's textures, its effects, insets and overlays, and its counters"
    )]
    pub(crate) fn record<'f>(
        &'f mut self,
        graph: &mut FrameGraph<'f>,
        inputs: PostInputs,
        effects: impl FnOnce(&mut FrameGraph<'f>, TextureId) -> TextureId,
        insets: impl IntoIterator<Item = InsetResolve<'f>>,
        mut overlays: Option<Overlays<'f>>,
        labels: bool,
        counter: &'f Counter,
        upscale_counter: &'f Counter,
    ) -> (Option<TextureId>, Option<Overlays<'f>>) {
        let PostInputs { input, scene_color, depth, target: output, distortion, shaft_depth } = inputs;
        // The upscaler (M5 L14), at the sizes this frame draws at. MetalFX's arm (M6 W17b): the renderer readied
        // its scaler before choosing the constants (`ready_upscale`); at sizes MetalFX refuses the fused pass reads bilinearly.
        let (input_size, output_size) = (graph.size(input), graph.size(output));
        let upscaling = self.upscales(input_size, output_size);
        self.stats.upscale = upscaling;
        // Light shafts (M5 L13): the frame prepared them, and runs the scene prepass for its depth to find the sky in.
        let shaft = self.shafts.as_ref().zip(shaft_depth).filter(|_| self.draws_shafts());
        self.stats.shafts = shaft.is_some();
        self.stats.moon_shafts = shaft.is_some() && self.shaft_source() == Some(ShaftSource::Moon);
        self.stats.cloud_shafts = shaft.is_some() && self.shaft_deck();
        let Self {
            ref builder,
            ref pipelines,
            ref shared,
            ref no_bloom,
            ref lut_views,
            ref mut bind_groups,
            prepared_levels: bloom_levels,
            bound,
            bloom,
            variant,
            stats,
            focus,
            distorting,
            glaring,
            ref upscale,
            ref mut metal_fx,
            ref mut adaptation,
            ref mut flare,
            ..
        } = *self;
        let Builder { ref device, ref layouts, bloom_format, output_format, .. } = *builder;
        let BindGroups {
            ref mut composite,
            ref mut distorted,
            ref mut prefilter,
            ref mut down,
            ref mut up,
            ref mut focus_prepare,
            ref mut focus_gather,
            ref mut focus_composite,
            ref mut upscale_edge,
            ref mut upscale_sharpen,
            ref mut shaft_mask,
            ref mut shaft_march,
            ref mut shaft_up,
        } = **bind_groups;
        let pass = |pipeline, layout, cache| Fullscreen {
            device,
            labels,
            pipeline,
            shared,
            layout,
            cache,
            counter,
            bindings: &[],
            overlays: None,
        };
        let pipeline = |slot| pipelines.get(slot).expect("prepare builds every pipeline its frame draws");

        // Depth of field (M5 L8, `focus`): the composite's output is the rest's input.
        let input = match depth.filter(|_| focus) {
            Some(depth) => {
                let (width, height) = graph.size(input);
                let half = TransientDesc {
                    width: width.div_ceil(2),
                    height: height.div_ceil(2),
                    format: SCENE_COLOR_FORMAT,
                    sample_count: 1,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                };
                // The effects after the resolve draw over the composite's output, loading it (M6 F6); the measurement
                // arm's separate outputs copy it first, as before F6.
                let full = TransientDesc {
                    width,
                    height,
                    usage: half.usage | wgpu::TextureUsages::COPY_SRC,
                    ..half
                };
                let prepared = graph.create_texture(focus::PREPARE_PASS, half);
                let gathered = graph.create_texture(focus::GATHER_PASS, half);
                let focused = graph.create_texture(focus::COMPOSITE_PASS, full);
                add_fullscreen(
                    graph,
                    focus::PREPARE_PASS,
                    [Input::Graph(input), Input::Graph(depth)],
                    prepared,
                    Fullscreen {
                        bindings: &FOCUS_DEPTH_BINDINGS,
                        ..pass(pipeline(Slot::Focus(FocusPass::Prepare)), &layouts.focus_depth, focus_prepare)
                    },
                );
                add_fullscreen(
                    graph,
                    focus::GATHER_PASS,
                    [Input::Graph(prepared)],
                    gathered,
                    pass(pipeline(Slot::Focus(FocusPass::Gather)), &layouts.one, focus_gather),
                );
                add_fullscreen(
                    graph,
                    focus::COMPOSITE_PASS,
                    [Input::Graph(input), Input::Graph(gathered), Input::Graph(depth)],
                    focused,
                    Fullscreen {
                        bindings: &FOCUS_COMPOSITE_BINDINGS,
                        ..pass(
                            pipeline(Slot::Focus(FocusPass::Composite)),
                            &layouts.focus_composite,
                            focus_composite,
                        )
                    },
                );
                focused
            }
            None => input,
        };
        // What draws over the frame after its resolve: the effects, over the blurred frame.
        let input = effects(graph, input);
        // Eye adaptation (M6 V4): the frame measured and the adapted exposure written into post's constants, before
        // any pass reads them.
        if let Some(adaptation) = adaptation {
            adaptation.add_pass(graph, input, labels);
        }
        // The flares' step (M6 V10b): their eased visibility written into post's constants, after the exposure and
        // before the fused pass reads it.
        if flare.stepping() {
            let step = pipelines.flare().expect("prepare builds the flares' step with the layers' variants");
            flare.add_pass(graph, input, (step, &builder.flare[1]), device, labels);
        }

        let chain = bloom.then(|| {
            let (width, height) = graph.size(input);
            // Level i is 1 / 2^(i + 1) of the target, rounded up.
            let level = |index: usize| TransientDesc {
                width: width.div_ceil(2 << index),
                height: height.div_ceil(2 << index),
                format: bloom_format,
                sample_count: 1,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            };
            let levels = bloom_levels as usize;
            // The glare's arms (M6 V15) at the level of about the same share of the frame at any height.
            let glare_level = glaring.then(|| glare::level(height, bloom_levels));
            let mut downs = [input; MAX_BLOOM_LEVELS as usize];
            downs[0] = graph.create_texture(DOWN_NAMES[0], level(0));
            // Only the character mask reads scene color apart from the input: otherwise the
            // input stands in, so the frame's graph is what it was without the mask.
            let mask = if variant.characters { scene_color } else { input };
            add_fullscreen(
                graph,
                PASSES[0],
                [Input::Graph(input), Input::Graph(mask)],
                downs[0],
                pass(pipeline(Slot::Prefilter { characters: variant.characters }), &layouts.two, prefilter),
            );
            // Level i's caches are `down[i - 1]` and `up[i]`, whatever the chain's length.
            for (index, cache) in (1..levels).zip(down) {
                downs[index] = graph.create_texture(DOWN_NAMES[index], level(index));
                add_fullscreen(
                    graph,
                    DOWN_NAMES[index],
                    [Input::Graph(downs[index - 1])],
                    downs[index],
                    pass(pipeline(Slot::Down), &layouts.one, cache),
                );
            }
            // Light shafts (M5 L13, `shafts`): the sky's share at an eighth, the march at a quarter, which bloom's
            // top up level adds after its blur.
            let march = shaft.map(|(group, depth)| {
                let (width, height) = graph.size(input);
                let share = |(width, height), format| TransientDesc {
                    width,
                    height,
                    format,
                    sample_count: 1,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                };
                let mask = graph.create_texture(
                    shafts::MASK_PASS,
                    share(shafts::mask_size((width, height)), shafts::MASK_FORMAT),
                );
                add_fullscreen(
                    graph,
                    shafts::MASK_PASS,
                    [Input::Graph(depth)],
                    mask,
                    Fullscreen {
                        shared: &group.shared,
                        bindings: &SHAFT_MASK_BINDINGS,
                        ..pass(pipeline(Slot::Shafts(ShaftPass::Mask)), &layouts.shaft_mask, shaft_mask)
                    },
                );
                let march = graph.create_texture(
                    shafts::MARCH_PASS,
                    share(shafts::march_size((width, height)), shafts::MARCH_FORMAT),
                );
                add_fullscreen(
                    graph,
                    shafts::MARCH_PASS,
                    [Input::Graph(mask)],
                    march,
                    Fullscreen {
                        shared: &group.shared,
                        ..pass(pipeline(Slot::Shafts(ShaftPass::March)), &layouts.one, shaft_march)
                    },
                );
                (group, march)
            });
            let mut shaft_up = Some(shaft_up);
            // The diffusion glow reads the widest level that is still smooth: the first up level
            // (from the smallest), or the only level of a chain of one.
            let mut lower = downs[levels - 1];
            let mut widest = lower;
            for (index, cache) in (0..levels - 1).zip(up).rev() {
                let shafted = march.filter(|_| index == 0).zip(shaft_up.take_if(|_| index == 0));
                let upsampled = match shafted {
                    // Bloom's top level at half floats, with the shafts added once, after its blur and threshold.
                    Some(((group, march), cache)) => {
                        let desc = TransientDesc { format: shafts::UP_FORMAT, ..level(index) };
                        let upsampled = graph.create_texture(UP_NAMES[index], desc);
                        add_fullscreen(
                            graph,
                            UP_NAMES[index],
                            [Input::Graph(lower), Input::Graph(downs[index]), Input::Graph(march)],
                            upsampled,
                            Fullscreen {
                                shared: &group.shared,
                                bindings: &SHAFT_UP_BINDINGS,
                                ..pass(pipeline(Slot::Shafts(ShaftPass::Up)), &layouts.shaft_up, cache)
                            },
                        );
                        upsampled
                    }
                    // At the arms' level for the input's height, the glare's twin where the frame draws them (M6 V15).
                    None => {
                        let upsampled = graph.create_texture(UP_NAMES[index], level(index));
                        let slot = if glare_level == Some(index) { Slot::Glare } else { Slot::Up };
                        add_fullscreen(
                            graph,
                            UP_NAMES[index],
                            [Input::Graph(lower), Input::Graph(downs[index])],
                            upsampled,
                            pass(pipeline(slot), &layouts.two, cache),
                        );
                        upsampled
                    }
                };
                if index == levels - 2 {
                    widest = upsampled;
                }
                lower = upsampled;
            }
            (lower, widest)
        });

        let [lut_a, lut_b] = bound.map(|slot| Input::View(&lut_views[slot]));
        let (bloom_input, diffusion_input) = match chain {
            Some((bloom, widest)) if stats.diffusion => (Input::Graph(bloom), Input::Graph(widest)),
            Some((bloom, _)) => (Input::Graph(bloom), Input::View(no_bloom)),
            None => (Input::View(no_bloom), Input::View(no_bloom)),
        };
        // Only effects that tell characters apart read scene color besides the input (under
        // temporal AA, the frame before its resolve): otherwise the input stands in, so the
        // frame's graph is what it was without them.
        let mask = if stats.effects.character_mask { scene_color } else { input };
        // The upscaler (M5 L14): the fused pass writes the scene's size in the target's own format, which the
        // upscale and sharpen take to the target. The sizes are `Self::upscales`'s, which the constants followed.
        let upscale = upscale.as_ref().filter(|_| upscaling);
        let target = match upscale {
            Some(_) => {
                let desc = TransientDesc {
                    width: input_size.0,
                    height: input_size.1,
                    format: output_format,
                    sample_count: 1,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                };
                graph.create_texture(COMPOSITE_PASS, desc)
            }
            None => output,
        };
        let composite_slot = Slot::Composite(variant.composite_index());
        match distortion.filter(|_| distorting) {
            // Bends (M5 L6): the variant's distorted form, which reads the offsets, and the character mask apart
            // from what its composite reads as the plain one does, so it composites exactly as that.
            Some(offsets) => {
                *composite = CachedBindGroup::default();
                let slot = composite_slot.distorted().expect("a composite has a distorted form");
                add_fullscreen(
                    graph,
                    COMPOSITE_PASS,
                    [
                        Input::Graph(input),
                        bloom_input,
                        lut_a,
                        lut_b,
                        diffusion_input,
                        Input::Graph(mask),
                        Input::Graph(offsets),
                        Input::Graph(scene_color),
                    ],
                    target,
                    pass(pipeline(slot), &layouts.distorted, distorted),
                );
            }
            None => add_fullscreen(
                graph,
                COMPOSITE_PASS,
                [Input::Graph(input), bloom_input, lut_a, lut_b, diffusion_input, Input::Graph(mask)],
                target,
                pass(pipeline(composite_slot), &layouts.composite, composite),
            ),
        }
        // Insets' resolves (M3 U6): their scene alone, through the composite's layout for the LUTs; first
        // its soft backdrop, where it asks for one (M5 L8). Before the upscaler's passes: the interface reads
        // their pictures, and on a frame that upscales it draws in the sharpen's pass (M6 F1).
        for InsetResolve { post: inset, scene, picture, soft_backdrop } in insets {
            let InsetPost { ref shared, ref mut cache, ref mut backdrop } = *inset;
            let backdrop_pipeline = pipelines.get(Slot::Focus(FocusPass::Backdrop)).filter(|_| soft_backdrop);
            let scene = match backdrop_pipeline {
                Some(backdrop_pipeline) => {
                    let (width, height) = graph.size(scene);
                    let soft = graph.create_texture(
                        focus::BACKDROP_PASS,
                        TransientDesc {
                            width,
                            height,
                            format: SCENE_COLOR_FORMAT,
                            sample_count: 1,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::TEXTURE_BINDING,
                        },
                    );
                    add_fullscreen(
                        graph,
                        focus::BACKDROP_PASS,
                        [Input::Graph(scene)],
                        soft,
                        Fullscreen {
                            device,
                            labels,
                            pipeline: backdrop_pipeline,
                            shared,
                            layout: &layouts.one,
                            cache: backdrop,
                            counter,
                            bindings: &[],
                            overlays: None,
                        },
                    );
                    soft
                }
                None => {
                    *backdrop = CachedBindGroup::default();
                    scene
                }
            };
            let none = Input::View(no_bloom);
            add_fullscreen(
                graph,
                INSET_RESOLVE_PASS,
                [Input::Graph(scene), none, lut_a, lut_b, none, none],
                picture,
                Fullscreen {
                    device,
                    labels,
                    pipeline: pipeline(Slot::Inset),
                    shared,
                    layout: &layouts.composite,
                    cache,
                    counter,
                    bindings: &[],
                    overlays: None,
                },
            );
        }
        if let Some(UpscaleGroup { shared, .. }) = upscale {
            let sharpen = if metal_fx.is_some() { UpscalePass::SharpenDisplay } else { UpscalePass::Sharpen };
            let upscaled = match metal_fx.as_deref_mut() {
                // MetalFX's spatial scaler in the upscale's place (M6 W17b): into its persistent output, cleared
                // by wgpu where it was made for this frame, which the sharpen reads as display light.
                Some(metal_fx) => {
                    let MetalFxSpatial { scalers, output: made, unclear, clearing, .. } = metal_fx;
                    let made = made.as_ref().expect("a frame that upscales readied MetalFX's output");
                    let scaler = scalers
                        .iter_mut()
                        .find(|scaler| scaler.desc().input_size == input_size)
                        .expect("a frame that upscales readied its scaler");
                    let upscaled = graph.import_texture(upscale::METAL_FX_PASS, &made.view);
                    (*clearing, *unclear) = (*unclear, false);
                    if *clearing {
                        graph.add_pass(METAL_FX_CLEAR_PASS).write(upscaled).side_effect().record(
                            move |ctx| {
                                ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                                    label: labels.then_some(METAL_FX_CLEAR_PASS),
                                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                        view: ctx.view(upscaled),
                                        depth_slice: None,
                                        resolve_target: None,
                                        ops: wgpu::Operations {
                                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                            store: wgpu::StoreOp::Store,
                                        },
                                    })],
                                    ..Default::default()
                                });
                            },
                        );
                    }
                    let pass =
                        graph.add_pass(upscale::METAL_FX_PASS).raw_encoder().read(target).read(upscaled);
                    pass.write(upscaled).record(move |ctx| {
                        let (from, into) = (ctx.texture(target), ctx.texture(upscaled));
                        if let Err(error) = scaler.encode(ctx.encoder, from, into) {
                            report_encode(&error);
                        }
                    });
                    upscaled
                }
                None => {
                    let desc = TransientDesc {
                        width: output_size.0,
                        height: output_size.1,
                        format: upscale::FORMAT,
                        sample_count: 1,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    };
                    let upscaled = graph.create_texture(upscale::EDGE_PASS, desc);
                    add_fullscreen(
                        graph,
                        upscale::EDGE_PASS,
                        [Input::Graph(target)],
                        upscaled,
                        Fullscreen {
                            device,
                            labels,
                            pipeline: pipeline(Slot::Upscale(UpscalePass::Edge)),
                            shared,
                            layout: &layouts.one,
                            cache: upscale_edge,
                            counter: upscale_counter,
                            bindings: &[],
                            overlays: None,
                        },
                    );
                    upscaled
                }
            };
            // The interface and debug lines draw in the sharpen's pass, the frame's last (M6 F1).
            add_fullscreen(
                graph,
                upscale::SHARPEN_PASS,
                [Input::Graph(upscaled)],
                output,
                Fullscreen {
                    device,
                    labels,
                    pipeline: pipeline(Slot::Upscale(sharpen)),
                    shared,
                    layout: &layouts.one,
                    cache: upscale_sharpen,
                    counter: upscale_counter,
                    bindings: &[],
                    overlays: overlays.take(),
                },
            );
        }
        (upscale.map(|_| target), overlays)
    }
}

/// A pass that clears MetalFX's output where it was made for the frame (M6 W17b).
const METAL_FX_CLEAR_PASS: &str = "upscale metal fx clear";

/// Adds a pass that draws one fullscreen triangle into `output`, sampling `inputs` through
/// group 1.
fn add_fullscreen<'f, const N: usize>(
    graph: &mut FrameGraph<'f>,
    name: &'static str,
    inputs: [Input<'f>; N],
    output: TextureId,
    draw: Fullscreen<'f>,
) {
    let mut builder = graph.add_pass(name);
    for input in inputs {
        if let Input::Graph(texture) = input {
            builder = builder.read(texture);
        }
    }
    for texture in draw.overlays.iter().flat_map(Overlays::reads) {
        builder = builder.read(texture);
    }
    builder.write(output).record(move |ctx| {
        let Fullscreen { device, labels, pipeline, shared, layout, cache, counter, bindings, overlays } =
            draw;
        let overlays = overlays.map(|overlays| overlays.bind(ctx));
        let views = inputs.map(|input| match input {
            Input::Graph(texture) => ctx.view(texture),
            Input::View(view) => view,
        });
        let label = labels.then_some(name);
        let group = if bindings.is_empty() {
            cache.get(device, label, layout, &views)
        } else {
            cache.get_at(device, label, layout, &views, bindings)
        };
        let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: ctx.view(output),
                depth_slice: None,
                resolve_target: None,
                // Every pixel is drawn; clearing is still the cheapest load on tilers.
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: ctx.timestamp_writes(),
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, shared, &[]);
        pass.set_bind_group(1, group, &[]);
        pass.draw(0..3, 0..1);
        counter.add(&PassCounts::fullscreen());
        if let Some(overlays) = &overlays {
            overlays.draw(&mut pass);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniforms_clamp_every_parameter() {
        let params = PostParams {
            exposure: f32::NAN,
            bloom: BloomParams { knee: 5.0, scatter: -1.0, ..BloomParams::default() },
            grade_blend: 2.0,
            vignette: Vignette { start: 1.0, color: Vec3::splat(f32::NAN), ..Vignette::default() },
            diffusion: Diffusion { intensity: f32::INFINITY, threshold: -1.0, color: Vec3::ONE },
            sharpening: 7.0,
            ..PostParams::default()
        };
        let uniforms = PostUniforms::new(&params, &Layers::new(&params, 1.0), GpuEffects::default());
        assert_eq!(uniforms.composite[0], 1.0, "NaN exposure falls back to ×1");
        assert_eq!(uniforms.bloom[1], params.bloom.threshold, "the knee is at most the threshold");
        assert_eq!((uniforms.bloom[3], uniforms.composite[2]), (0.0, 1.0));
        assert!(uniforms.vignette[2].is_finite());
        assert_eq!(uniforms.vignette_color, [0.0; 4], "a non-finite tint is black");
        assert_eq!((uniforms.diffusion[3], uniforms.diffusion_threshold[0]), (0.0, 0.0));
        assert_eq!(uniforms.frame[3], 1.0, "sharpening is at most 1");
        let all = bytemuck::cast_slice::<PostUniforms, f32>(std::slice::from_ref(&uniforms));
        assert!(all.iter().all(|value| value.is_finite()));
    }

    #[test]
    fn the_exposure_multiplier_is_positive_and_finite() {
        // `post.wgsl`'s `exposed_tap` relies on it: an infinity times it stays an infinity, never
        // NaN, until the clamp.
        for exposure in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN, 1e9, -1e9, 0.0] {
            let params = PostParams { exposure, ..PostParams::default() };
            let uniforms = PostUniforms::new(&params, &Layers::new(&params, 1.0), GpuEffects::default());
            let multiplier = uniforms.composite[0];
            let range = 2f32.powi(-16)..=2f32.powi(16);
            assert!(range.contains(&multiplier), "{exposure} EV multiplies by {multiplier}");
        }
    }

    #[test]
    fn the_shader_shaper_matches_the_baked_one() {
        let params = PostParams::default();
        let uniforms = PostUniforms::new(&params, &Layers::new(&params, 1.0), GpuEffects::default());
        // Above the shaper's maximum the sampler clamps, so the shader needn't.
        for x in [0.0, 0.001, 0.18, 1.0, 10.0, lut::SHAPER_MAX] {
            let shader = (1.0 + x * uniforms.lut[0]).log2() * uniforms.lut[1];
            assert!((shader - lut::shape(x)).abs() < 1e-5, "{x}");
        }
        assert_eq!(lut::shape(2.0 * lut::SHAPER_MAX), 1.0);
    }

    #[test]
    fn the_passes_list_every_post_pass_name() {
        for name in DOWN_NAMES.iter().skip(1).chain(&UP_NAMES) {
            assert!(PASSES.contains(name), "{name}");
        }
        assert!(PASSES.contains(&COMPOSITE_PASS) && PASSES[0] == "bloom prefilter");
        let passes = |levels, chain| frame_passes(levels, chain).collect::<Vec<_>>();
        assert_eq!(passes(5, false), [COMPOSITE_PASS]);
        assert_eq!(passes(0, true), [COMPOSITE_PASS]);
        assert_eq!(passes(1, true), ["bloom prefilter", COMPOSITE_PASS]);
        let four = [
            "bloom prefilter",
            "bloom 1/4",
            "bloom 1/8",
            "bloom 1/16",
            "bloom up 1/8",
            "bloom up 1/4",
            "bloom up 1/2",
        ];
        assert_eq!(passes(4, true)[..7], four);
        assert_eq!(passes(MAX_BLOOM_LEVELS, true).len(), PASSES.len());
    }
}
