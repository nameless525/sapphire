//! The storm deck's shadow on the world (M6 V12; `frame.wgsl`'s `cloud_shadow`): under a moving storm
//! deck the ground darkens in great soft patches that slide with the wind, so the sky and the land read as
//! one weather.
//!
//! - **What it reads:** the deck's body as the sky's noise texture is made from it ([`storm`]'s R channel:
//!   the same lattice hash, seed and stretch), computed in the receivers' shaders rather than sampled, since
//!   the world's fragment stages have no texture slot to spare. Only its two coarsest octaves, the 600 m
//!   shapes and the 300 m ones, with the finer two at their mean: a shadow on the ground is soft by nature
//!   and shows none of the deck's detail. A third octave would add four more lattice hashes a pixel to the
//!   eight these take.
//! - **Where:** a point's ray toward the key light meets the deck's base; the deck's noise lies there as it
//!   lies over the world's origin, moved by the drift the sky sums ([`DeckDrift`](crate::sky)), so its
//!   patches move with the deck's at the deck's speed. The base's shift along the light is folded into the
//!   noise's place on the CPU ([`uniform`]); the shader moves each point along the light to the origin's
//!   height alone. The sky's deck is anchored to the world as the patches are (its drift plus the camera's
//!   place, [`sky::anchored`](crate::sky::anchored)), both hang it `base` over the world's origin (the sky
//!   that far over the camera less the camera's height, [`storm::over_camera`]), and the
//!   projection lifts the light as the sky lifts its directions ([`LIFT`]), so the core painted in front of the
//!   sun from a point is the one shading it. The projection takes the lifted light at least [`LEAST_HEIGHT`]
//!   high (the sun over about 15°, where the two part), so the shadows hold still as the light nears the
//!   horizon rather than racing across the ground. The base's shift folds the frame's exact sun, not the
//!   cascades' latched one, so the patches never step with the latch.
//! - **How dark:** the cover thresholds the body as the deck dissolves (a full lid covers everywhere), and
//!   the deck's thickness says how much of the key light it takes: a thin part `THIN` of it, a thick core
//!   all of the strength, which follows the deck's darkness ([`STRENGTH`]). The strength fades as the cover
//!   closes, from [`CLOSING`] to [`CLOSED`] of it under a full lid (M6 V12 r3, r4): a lid's overall darkening
//!   is the weather's key share's alone (Y6's, the same on every tier, Mobile-Low's too), and the term gives
//!   only the patches' contrast. So a settled storm keeps about 0.86 of its key on the ground on average and
//!   hail's 0.85 deck about 0.79, while a part-covered deck keeps strong patches. The fade starts before the
//!   ground's last gap closes (cover about 0.64), so hail keeps patches' contrast rather than a lid's darkening;
//!   an arrival's ground still bottoms out on the way (spec §5.12's "The look" has the curves for Y6). A
//!   storm's onset ramps the strength in over its first [`ONSET`] of cover. It multiplies the key light's
//!   visibility in every receiver (`cascade_visibility`, `cascade_visibility_once` and through them
//!   `shadow_visibility`; the face pass once a head, after its taps), so the environment, terrain, foliage,
//!   water, characters, their faces and their outline hulls darken alike, and a cloud's shadow crosses the
//!   anime terminator as any cast shadow does. Past the cascades' reach too: a far hillside takes the
//!   patches. Its edge is the sky's (`SOFTNESS`, `DECK_SOFTNESS`): about 49 m of ground at the median.
//! - **Tiers:** [`ShadowSettings::clouds`](super::ShadowSettings::clouds), the `CLOUD_SHADOWS` constant
//!   with the receivers' others: Desktop-High, Desktop-Low and Mobile-High take it; Mobile-Low's receivers
//!   compile as they were without it. On a tier that takes it the term is a branch on [`uniform`]'s
//!   strength, which is 0 with no deck, so no pixel moves without a storm: the one written exception to
//!   m6-plan's "a uniform branch where a pipeline constant will do" (a weather twin would double every
//!   receiver family). Its cost where no deck is stays unmeasured until the `cloud-shadows-clear` probe
//!   runs. The constant is the load's declared deck's too (M6 V12 r4): a load whose weather can't storm
//!   (`PipelineInventory::storm_sky`) builds its receivers without it, exact by construction until the session's first load that may
//!   storm, after which the constant stays on.
//! - **Insets** (showcases, cut-in stands) take none: they stand where no weather of the world reaches, so
//!   they bind a copy of the receivers' uniforms whose `clouds` is always zero, and their heads skip the
//!   face pass.
//! - **Can't yet:** a point over the deck's base is shaded as one under it, since the uniform has no room
//!   for the base (ground over the deck's base, 650 m for the storm, would show it); and a camera higher
//!   than 100 m under the base sees the sky's deck held 100 m over itself ([`storm::over_camera`]), where the
//!   sky and the shadows part.

use glam::{Vec2, Vec3};

use crate::StormSky;
use crate::sky::storm::{self, TILES_PER_METRE};

/// The share of the key light the deck's thickest parts take, under a deck of no darkness and under one of
/// full darkness ([`StormDeck::darkness`](crate::StormDeck::darkness)): the darker its belly, the denser it
/// is. The shipped storm's 0.55 takes 0.69.
pub(crate) const STRENGTH: (f32, f32) = (0.5, 0.85);
/// The cover from which the strength fades as the lid closes (M6 V12 r4): a part-covered deck keeps all of it.
/// The ground has no open point left from a cover of about 0.64 (the body's two octaves never fall below
/// 0.134), so the fade starts before the lid closes: hail's 0.85 keeps patches' contrast, not a lid's darkening.
pub(crate) const CLOSING: f32 = 0.5;
/// The share of the strength a full lid keeps: the shipped storm's ground keeps about 0.86 of its key on
/// average, the lid's darkening being the weather's key share's.
pub(crate) const CLOSED: f32 = 0.25;
/// The cover over which a storm's onset ramps the strength in from nothing (M6 V12 r4): at its first
/// thousandth of cover the body's tops, about 7 % of the ground, would otherwise drop to 0.64 of their key in
/// one frame.
pub(crate) const ONSET: f32 = 0.05;
/// The key light's least height the projection takes, lifted (WGSL `CLOUD_LEAST_HEIGHT`): about 15°.
pub(crate) const LEAST_HEIGHT: f32 = 0.35;
/// What the projection adds to the light's height (WGSL `CLOUD_LIFT`): the sky's `DECK_LIFT`, which its deck's
/// directions take, so the deck casts where it is painted.
pub(crate) const LIFT: f32 = 0.1;
// The shader's numbers and its CPU twin below, which the tests hold `frame.wgsl` to.

/// The share of the strength a thin part of the deck takes (WGSL `CLOUD_THIN`).
#[cfg(test)]
pub(crate) const THIN: f32 = 0.3;
/// How far either side of the cover's threshold the shadow's edge fades, in the body's density (WGSL
/// `CLOUD_SOFTNESS`, sky.wgsl's `DECK_SOFTNESS`): the edge the sky paints, about 49 m of ground at the median
/// (32 m to 80 m, the 10th to the 90th percentile).
#[cfg(test)]
pub(crate) const SOFTNESS: f32 = 0.04;
/// The body's densities its thickness runs between (WGSL `CLOUD_THICK`, sky.wgsl's `DECK_THICK`).
#[cfg(test)]
pub(crate) const THICK: (f32, f32) = (0.3, 0.8);
/// The directions' heights over which the painted deck thins away toward the horizon (WGSL `CLOUD_GAP`, sky.wgsl's
/// `DECK_GAP`), which light shafts' mask reads (M6 V16).
#[cfg(test)]
pub(crate) const GAP: (f32, f32) = (0.015, 0.12);
/// The deck's body's seed and stretch (WGSL `CLOUD_SEED`, `CLOUD_STRETCH`; [`storm`]'s R channel).
#[cfg(test)]
pub(crate) const SEED: u32 = storm::BODY_SEED;
#[cfg(test)]
pub(crate) const STRETCH: f32 = storm::BODY_STRETCH;

/// The receivers' `ShadowUniforms::clouds` for `storm` with the deck's noise `drift` tiles upwind (the
/// sky's, [`Sky::deck_drift`](crate::sky::Sky::deck_drift)) under the key light `light` (unit, toward it;
/// the frame's exact sun), on a tier that takes cloud shadows where `on`: xy where the noise lies over the
/// world's origin in tiles (0 to 1), z the cover, w the strength, ramped in over a storm's onset and faded as
/// the cover closes. All 0 with no
/// deck, off, or a deck whose values aren't finite.
pub(crate) fn uniform(storm: &StormSky, drift: [f32; 2], light: Vec3, on: bool) -> [f32; 4] {
    let deck = storm.deck;
    let cover = if deck.cover.is_finite() { deck.cover.clamp(0.0, 1.0) } else { 0.0 };
    let finite = light.is_finite() && drift.iter().all(|value| value.is_finite());
    if !on || cover <= 0.0 || !finite {
        return [0.0; 4];
    }
    let base = storm::deck_base(deck.base);
    let darkness = if deck.darkness.is_finite() { deck.darkness.clamp(0.0, 1.0) } else { 0.0 };
    // The base's shift along the light, in f64 so a low light's long shift keeps its fraction.
    let slant = Vec2::new(light.x, light.z).as_dvec2() / f64::from((light.y + LIFT).max(LEAST_HEIGHT));
    let shift = slant * f64::from(base) * f64::from(TILES_PER_METRE);
    let place = [
        (f64::from(drift[0]) + shift.x).rem_euclid(1.0) as f32,
        (f64::from(drift[1]) + shift.y).rem_euclid(1.0) as f32,
    ];
    let closing = 1.0 - (1.0 - CLOSED) * smoothstep(CLOSING, 1.0, cover);
    let onset = smoothstep(0.0, ONSET, cover);
    let strength = (STRENGTH.0 + (STRENGTH.1 - STRENGTH.0) * darkness) * closing * onset;
    // A place that rounds up to a whole tile is the tile's start.
    [place[0] % 1.0, place[1] % 1.0, cover, strength]
}

/// The deck's body at `at` (0 to 1 across the tile), as `clouds.wgsl`'s `cloud_body`: its two coarsest
/// octaves, the finer two at their mean, stretched.
#[cfg(test)]
pub(crate) fn body(at: (f32, f32)) -> f32 {
    let octaves = storm::value_noise(at, 4, SEED) + 0.5 * storm::value_noise(at, 8, SEED + 1);
    let sum = (octaves + 0.5 * (0.25 + 0.125)) / 1.875;
    ((sum - 0.5) * STRETCH + 0.5).clamp(0.0, 1.0)
}

/// How much of the deck stands where its body is `body` under `cover`: the CPU twin of `clouds.wgsl`'s
/// `cloud_covered`, the cover's threshold softened either side.
#[cfg(test)]
pub(crate) fn covered(body: f32, cover: f32) -> f32 {
    let threshold = 1.0 - 1.3 * cover;
    smoothstep(threshold - SOFTNESS, threshold + SOFTNESS, body)
}

/// The key light kept at world `position` under the deck `clouds` ([`uniform`]) lit from `light`: the CPU
/// twin of `clouds.wgsl`'s `deck_shadow`.
#[cfg(test)]
pub(crate) fn deck_shadow(position: Vec3, light: Vec3, clouds: [f32; 4]) -> f32 {
    let slant = Vec2::new(light.x, light.z) / (light.y + LIFT).max(LEAST_HEIGHT);
    let at = (Vec2::new(position.x, position.z) - slant * position.y) * TILES_PER_METRE
        + Vec2::new(clouds[0], clouds[1]);
    let at = at - at.floor();
    let body = body((at.x, at.y));
    let covered = covered(body, clouds[2]);
    let thick = smoothstep(THICK.0, THICK.1, body);
    1.0 - clouds[3] * covered * (THIN + (1.0 - THIN) * thick)
}

/// WGSL's `smoothstep` for `low < high`.
pub(crate) fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StormDeck;
    use crate::sky::storm::DeckDrift;

    fn storm(cover: f32, darkness: f32) -> StormSky {
        StormSky { deck: StormDeck { cover, base: 650.0, darkness, drift: 1.2 }, ..StormSky::default() }
    }

    /// No deck, no tier, or values that aren't finite: nothing for the shader to read.
    #[test]
    fn no_deck_casts_nothing() {
        let up = Vec3::Y;
        assert_eq!(uniform(&StormSky::default(), [0.3, 0.4], up, true), [0.0; 4]);
        assert_eq!(uniform(&storm(1.0, 0.5), [0.3, 0.4], up, false), [0.0; 4], "a tier without it");
        assert_eq!(uniform(&storm(f32::NAN, 0.5), [0.0; 2], up, true), [0.0; 4]);
        assert_eq!(uniform(&storm(1.0, 0.5), [f32::NAN, 0.0], up, true), [0.0; 4]);
        assert_eq!(uniform(&storm(1.0, 0.5), [0.0; 2], Vec3::NAN, true), [0.0; 4]);
        // A strength of 0 keeps every point's light whole.
        let point = Vec3::new(120.0, 3.0, -40.0);
        assert_eq!(deck_shadow(point, up, [0.2, 0.7, 1.0, 0.0]), 1.0);
    }

    /// Straight overhead the noise lies where the sky drifted it; a slanting light shifts it by the base along
    /// the light; the strength follows the darkness; the cover is held to 0 to 1.
    #[test]
    fn the_deck_lies_where_the_light_meets_its_base() {
        let overhead = uniform(&storm(2.0, 0.55), [0.25, 0.75], Vec3::Y, true);
        assert_eq!(overhead[..2], [0.25, 0.75]);
        assert_eq!(overhead[2], 1.0, "cover held");
        assert!((overhead[3] - 0.6925 * CLOSED).abs() < 1e-6, "a full lid's: {}", overhead[3]);
        let light = Vec3::new(0.6, 0.8, 0.0);
        let slanted = uniform(&storm(0.5, 0.0), [0.25, 0.75], light, true);
        let shift = 0.6 / 0.9 * 650.0 / 2_400.0;
        assert!((slanted[0] - (0.25 + shift)).abs() < 1e-6, "{slanted:?}");
        assert_eq!((slanted[1], slanted[2], slanted[3]), (0.75, 0.5, STRENGTH.0));
        // A point over the origin under that light reads the noise where the light from it meets the base.
        let ground = Vec3::new(-0.6 / 0.9 * 650.0, 0.0, 0.0);
        assert!(
            (deck_shadow(ground, light, slanted) - deck_shadow(Vec3::ZERO, Vec3::Y, overhead_of(0.5))).abs()
                < 1e-4
        );
        // The light nearing the horizon shifts no further than at its least height.
        let toward = Vec3::new(0.995, 0.1, 0.0).normalize();
        let low = uniform(&storm(1.0, 0.0), [0.0; 2], toward, true);
        let least = uniform(&storm(1.0, 0.0), [0.0; 2], Vec3 { y: LEAST_HEIGHT - LIFT, ..toward }, true);
        assert_eq!(low[0], least[0]);
    }

    /// The sky paints the deck where it casts (M6 V12 r2): from a camera a kilometre from the world's origin,
    /// the noise the sky shows toward the key light (`sky.wgsl`'s `storm_deck`, over the sky's world-anchored
    /// drift) is the noise the point under the camera reads along it, for lights over about 15°.
    #[test]
    fn the_sky_paints_the_deck_where_it_casts() {
        let deck = storm(1.0, 0.5);
        let drift = [0.3, 0.6];
        let camera = Vec3::new(1_000.0, 12.0, -400.0);
        let over = storm::over_camera(deck.deck.base, camera.y);
        let sky = Vec2::from(crate::sky::anchored(drift, camera));
        let lights = [Vec3::new(0.6, 0.8, 0.0), Vec3::new(-0.3, 0.5, 0.7), Vec3::new(0.2, 0.95, -0.2)];
        for light in lights.map(Vec3::normalize) {
            // `storm_deck`'s plane: dir.xz / lift x its height x tiles + drift, lift = max(dir.y + DECK_LIFT, DECK_LIFT / 2).
            let lift = (light.y + LIFT).max(0.5 * LIFT);
            let painted = Vec2::new(light.x, light.z) / lift * over * TILES_PER_METRE + sky;
            let clouds = uniform(&deck, drift, light, true);
            let slant = Vec2::new(light.x, light.z) / (light.y + LIFT).max(LEAST_HEIGHT);
            let cast = (Vec2::new(camera.x, camera.z) - slant * camera.y) * TILES_PER_METRE
                + Vec2::new(clouds[0], clouds[1]);
            let apart = painted - cast;
            let apart = apart - apart.round();
            assert!(apart.abs().max_element() < 1e-4, "{light}: painted {painted}, cast {cast}");
        }
    }

    /// The shadow's thickness is the sky's (`clouds.wgsl`'s `CLOUD_THICK`, `sky.wgsl`'s `DECK_THICK`): a core
    /// shades where the sky paints one; and the deck thins toward the horizon where the sky's does, for light
    /// shafts' mask (M6 V16).
    #[test]
    fn the_deck_is_as_thick_as_the_sky_paints_it() {
        let constant = |source: &str, name: &str| {
            let line = source.lines().find(|line| line.starts_with(&format!("const {name}:"))).expect(name);
            line.split_once('=').expect("a value").1.trim().to_owned()
        };
        let clouds = crate::shaders::ShaderFile::Clouds.compiled_in();
        let sky = crate::shaders::ShaderFile::Sky.compiled_in();
        assert_eq!(constant(clouds, "CLOUD_THICK"), constant(sky, "DECK_THICK"));
        assert_eq!(constant(clouds, "CLOUD_SOFTNESS"), constant(sky, "DECK_SOFTNESS"), "and its edge");
        assert_eq!(constant(clouds, "CLOUD_THICK"), format!("vec2<f32>({:?}, {:?});", THICK.0, THICK.1));
        assert_eq!(constant(clouds, "CLOUD_GAP"), constant(sky, "DECK_GAP"), "and its horizon");
        assert_eq!(constant(clouds, "CLOUD_GAP"), format!("vec2<f32>({:?}, {:?});", GAP.0, GAP.1));
        // And it lifts the light as the sky lifts its deck's directions.
        assert_eq!(constant(sky, "DECK_LIFT"), format!("{LIFT:?};"));
    }

    fn overhead_of(cover: f32) -> [f32; 4] {
        [0.25, 0.75, cover, STRENGTH.0]
    }

    /// The patches: some ground under a deck a third covered is open, some under its thickest cores keeps the
    /// least light, and nothing goes past the strength; a full lid covers everywhere, its thin parts too.
    #[test]
    fn patches_follow_the_cover_and_the_thickness() {
        let clouds = |cover| [0.0, 0.0, cover, 0.7];
        let sample = |cover| -> Vec<f32> {
            (0..64 * 64)
                .map(|index| {
                    let at = Vec3::new((index % 64) as f32 * 37.5, 0.0, (index / 64) as f32 * 37.5);
                    deck_shadow(at, Vec3::Y, clouds(cover))
                })
                .collect()
        };
        let part = sample(0.3);
        let open = part.iter().filter(|&&light| light == 1.0).count();
        let darkest = part.iter().copied().fold(1.0, f32::min);
        assert!(open > 64 * 64 / 10 && open < 64 * 64 * 9 / 10, "{open} open");
        let thinner = sample(0.15).iter().filter(|&&light| light == 1.0).count();
        assert!(thinner > open, "less cover, more open ground: {thinner} against {open}");
        assert!((darkest - 0.3).abs() < 0.05, "{darkest}");
        let lid = sample(1.0);
        assert!(lid.iter().all(|&light| (0.3 - 1e-5..=1.0 - 0.7 * THIN + 1e-5).contains(&light)), "a lid");
        assert!(lid.iter().zip(&part).all(|(lid, part)| lid <= part), "more cover, never more light");
    }

    /// The lid's darkening is the weather's key share's (M6 V12 r3, r4): the strength fades as the cover
    /// closes, from before the ground's last gap does, so the shipped storm's ground keeps at least 0.85 of its
    /// key on average under an overhead light and hail's deck (0.85 cover, 0.4 dark) at least 0.75, while a
    /// quarter-covered deck keeps its strong patches and lit gaps.
    #[test]
    fn a_closing_lid_fades_to_the_patches_contrast() {
        let strength = |cover: f32| uniform(&storm(cover, 0.55), [0.0; 2], Vec3::Y, true)[3];
        let full = STRENGTH.0 + (STRENGTH.1 - STRENGTH.0) * 0.55;
        assert_eq!(strength(0.25), full);
        assert_eq!(strength(CLOSING), full);
        assert!((strength(1.0) - full * CLOSED).abs() < 1e-6);
        let covers = [0.55, 0.6, 0.65, 0.7, 0.75, 0.8, 0.85, 0.9, 0.95, 1.0];
        assert!(covers.windows(2).all(|pair| strength(pair[1]) < strength(pair[0])), "falling as it closes");
        let mean = |light: Vec<f32>| light.iter().sum::<f32>() / light.len() as f32;
        let ground = |cover: f32, darkness: f32| -> Vec<f32> {
            let clouds = uniform(&storm(cover, darkness), [0.0; 2], Vec3::Y, true);
            (0..96 * 96)
                .map(|index| {
                    let at = Vec3::new((index % 96) as f32 * 25.0, 0.0, (index / 96) as f32 * 25.0);
                    deck_shadow(at, Vec3::Y, clouds)
                })
                .collect()
        };
        let settled = mean(ground(1.0, 0.55));
        assert!(settled >= 0.85, "a settled storm's ground keeps its key: {settled}");
        // Hail's lid: the ground's gaps have closed (from a cover of about 0.64), so what it keeps is the
        // patches' contrast faded, not a lid's darkening.
        let hail = mean(ground(0.85, 0.4));
        assert!(hail >= 0.75, "hail's ground keeps its key: {hail}");
        let part = ground(0.25, 0.55);
        let open = part.iter().filter(|&&light| light == 1.0).count();
        let cores = part.iter().filter(|&&light| light < 0.4).count();
        assert!(open > part.len() / 4 && cores > part.len() / 4, "{open} open, {cores} under cores");
    }

    /// A storm's onset ramps its strength in (M6 V12 r4): at its first thousandth of cover the body's tops
    /// (about 7 % of the ground) would drop to 0.64 of their key in one frame; ramped over the first
    /// [`ONSET`] of cover, the ground's least light falls from 1 by no more than a few thousandths there, and
    /// the whole strength is reached at [`ONSET`].
    #[test]
    fn a_storms_onset_ramps_in() {
        let strength = |cover: f32| uniform(&storm(cover, 0.55), [0.0; 2], Vec3::Y, true)[3];
        let full = STRENGTH.0 + (STRENGTH.1 - STRENGTH.0) * 0.55;
        assert_eq!(strength(ONSET), full);
        assert!((strength(ONSET / 2.0) - full / 2.0).abs() < 1e-6, "{}", strength(ONSET / 2.0));
        let first = uniform(&storm(0.001, 0.55), [0.0; 2], Vec3::Y, true);
        let least = (0..96 * 96)
            .map(|index| {
                let at = Vec3::new((index % 96) as f32 * 25.0, 0.0, (index / 96) as f32 * 25.0);
                deck_shadow(at, Vec3::Y, first)
            })
            .fold(1.0, f32::min);
        assert!(least < 1.0 && least > 0.995, "the first thousandth's least light: {least}");
    }

    /// The body is the noise texture's R where the finer octaves sit at their mean: within the two finer
    /// octaves' reach of the texel the sky reads.
    #[test]
    fn the_body_follows_the_skys_noise() {
        let levels = storm::noise();
        let size = storm::NOISE_SIZE as usize;
        let mut apart = 0.0f32;
        for y in (0..size).step_by(5) {
            for x in (0..size).step_by(5) {
                let at = ((x as f32 + 0.5) / size as f32, (y as f32 + 0.5) / size as f32);
                let texel = f32::from(levels[0][(y * size + x) * 4]) / 255.0;
                apart = apart.max((body(at) - texel).abs());
            }
        }
        // The finer octaves weigh 0.375 of 1.875 and can stray half of it either way, stretched 2.2 times.
        assert!(apart <= 0.5 * 0.375 / 1.875 * STRETCH + 1.0 / 255.0, "{apart}");
    }

    /// `clouds.wgsl`'s `deck_shadow` is this module's twin on the GPU, at points over several tiles, under
    /// lights high and low, decks thin and full, and places across a tile.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_shaders_deck_shadow_matches_its_twin() {
        let wgsl = format!(
            "struct CloudTest {{ light: vec4<f32>, clouds: vec4<f32> }}\n\
             @group(0) @binding(0) var<uniform> test: CloudTest;\n{}",
            crate::shaders::ShaderFile::Clouds.compiled_in()
        );
        let mut state = 0x9E37_79B9_u32;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32
        };
        let inputs: Vec<[f32; 4]> = (0..2048)
            .map(|_| [next() * 9_000.0 - 4_500.0, next() * 300.0 - 20.0, next() * 9_000.0 - 4_500.0, 0.0])
            .collect();
        let evaluator = crate::shaders::GpuEvaluator::new(
            &wgsl,
            Some(size_of::<[f32; 8]>()),
            "vec4<f32>(deck_shadow(input.xyz, test.light.xyz, test.clouds), cloud_body(fract(input.xz / 3000.0)), 0.0, 0.0)",
            inputs.len(),
        );
        let lights = [Vec3::Y, Vec3::new(0.6, 0.8, 0.0), Vec3::new(-0.3, 0.2, 0.93).normalize()];
        let decks = [[0.0, 0.0, 1.0, 0.69], [0.37, 0.91, 0.5, 0.85], [0.999, 0.001, 0.2, 0.5]];
        let mut shaded = 0;
        for light in lights {
            for clouds in decks {
                let uniforms = [light.x, light.y, light.z, 0.0, clouds[0], clouds[1], clouds[2], clouds[3]];
                let results = evaluator.evaluate(Some(bytemuck::cast_slice(&uniforms)), &inputs);
                for (input, result) in inputs.iter().zip(&results) {
                    let position = Vec3::new(input[0], input[1], input[2]);
                    let expected = deck_shadow(position, light, clouds);
                    assert!(
                        (result[0] - expected).abs() <= 1e-4,
                        "{position} {light} {clouds:?}: {result:?} {expected}"
                    );
                    let at = Vec2::new(input[0], input[2]) / 3_000.0;
                    let at = at - at.floor();
                    assert!((result[1] - body((at.x, at.y))).abs() <= 1e-4, "{at}");
                    shaded += usize::from(expected < 1.0);
                }
            }
        }
        assert!(shaded > inputs.len() * 3, "most points under a deck take some shadow: {shaded}");
    }

    /// The drift's place stays within a tile however long the deck drifts, so `f32` keeps its precision.
    #[test]
    fn the_place_stays_in_a_tile_over_a_long_storm() {
        let mut drift = DeckDrift::default();
        let wind = Vec2::new(-11.0, 7.5);
        let light = Vec3::new(-0.3, 0.5, 0.81).normalize();
        for frame in 0..200_000u32 {
            let seconds = f64::from(frame) / 60.0 + 1.0e6;
            let place = uniform(&storm(1.0, 0.5), drift.advance(seconds, wind, true), light, true);
            assert!(place[..2].iter().all(|value| (0.0..1.0).contains(value)), "{frame}: {place:?}");
        }
    }
}
