//! Ramps: shadow-color gradients per material ID, authored as color stops or painted as image
//! strips, and baked to rows.
//!
//! The anime character shader's ramp mode (Genshin, Star Rail, WuWa) takes the shadow side's
//! color from a ramp row picked by material ID, with a day and a night row that time of day
//! blends between (spec §5.12). A `.ramp.ron` document lists each material's ramps, and the bake
//! writes them into the row layout of `sapphire_assets::character_maps`: day rows for IDs 0 to 7,
//! then night rows, each [`RampBakeSettings::row_height`] texels tall and
//! [`RampBakeSettings::width`] wide. A ramp is color stops, `Stops((stops: […]))`, or one row of
//! a painted image, `Image((path: "skin_ramp.png", row: 0))`.
//!
//! - **Stops** sit at positions `at` from 0 (the deepest shadow) to 1 (the lit edge of the
//!   terminator), in order; two stops at one position make a hard edge. Before the first stop
//!   and after the last, their colors hold.
//! - **Colors** are 8-bit sRGB as artists pick them, `"#e3a184"`, with an optional linear
//!   alpha, `"#e3a184c0"`.
//! - **Interpolation** between a stop and the next is the stop's own, else its ramp's, else
//!   the document's, which defaults to OkLab: equal steps along the ramp look like equal
//!   steps of lightness and color, where blending the encoded sRGB values darkens the middle
//!   of a warm-to-cool shadow and blending linear light washes it out. `Linear` and `Srgb`
//!   are those two blends (`Srgb` matches an image editor's gradient), and `Step` holds a
//!   stop's color up to the next stop, for banded ramps.
//! - **Images** (M6 C7): a row of a PNG, TGA or EXR, named relative to the document as a mask
//!   is (the [parent module](super)'s "Inputs"), so it is part of the ramp's asset and a
//!   dependency of its cache key: editing the strip recooks the ramps that read it, and nothing
//!   else. Its RGB is sRGB-encoded color and its alpha linear, as a painted texture's are. Its
//!   texels are stops at their centers, `(i + 0.5) / image width`, blended in the document's
//!   interpolation, so a strip as wide as the bake copies texel for texel and a narrower one is
//!   blended between its texels as stops are. A strip wider than the bake, which would skip
//!   painted texels, and a row past the image's last are errors naming the ramp; one image may
//!   hold the rows of many ramps.
//! - **Rows** come from materials in order: the first is ID 0. A material without a night
//!   ramp uses its day ramp for both, and IDs past the last material repeat the last one, so
//!   any ID the shader reads (stray ones included, where filtering blends IDs) finds a ramp.
//!
//! Each texel is the ramp evaluated at its center, `u = (x + 0.5) / width`, so linear
//! filtering between texel centers follows the ramp.
//!
//! # Versions
//!
//! Version 2 (M6 C7) writes each ramp as `Stops((…))` or `Image((…))`. A version 1 document
//! (M1 A7), whose ramps are all stops written as `(stops: […])`, reads as it did and bakes the
//! same rows. Every committed document is at version 2 since M6 T4, which moved their keys and
//! none of their rows. This importer's stage carries the image importer's version, as the stages
//! that decode masks do ([`super::with_image_importer`]), so a change to the decoder recooks every
//! image ramp; folding it in (after C7's review) moved every ramp's key once, and none of its rows.
//!
//! An image ramp has no interpolation of its own: its texels blend in the document's, so a
//! hard-banded strip narrower than the bake softens at each band edge in a smooth document. Paint
//! it at the bake's width, or set the document to `Step`.
//!
//! # Where the types live
//!
//! The document's types and the checks that need nothing else are `sapphire_assets::ramp`'s (M6
//! T4), so the editor opens a ramp without linking the cooker; they're re-exported here. So is
//! evaluating stops ([`Linear`], [`Evaluate`], [`blend`], M6 T15b), on the cook's deterministic
//! color math (`sapphire_math::color::exact`), so the editor's ramp widget previews the row this
//! bakes by the same function. Reading a ramp's images and the bake stay here.

use std::collections::BTreeMap;

use sapphire_assets::character_maps::MaterialId;
use sapphire_assets::character_maps::ramp::{Half, ROWS, row};
pub use sapphire_assets::ramp::{
    ColorStop, DEFAULT_WIDTH, Evaluate, ImageRamp, Interpolation, InvalidColor, Linear, MaterialRamps, Ramp,
    RampError, RampMap, RampName, SrgbColor, StopRamp, blend, v1,
};
use sapphire_assets::texture::MAX_TEXTURE_DIMENSION;
use serde::{Deserialize, Serialize};

use super::{GeneratedMap, Inputs, MapError, with_image_importer};
use crate::cache::Stage;
use crate::import::image::{ChannelLayout, SourceImage, Transfer};
use crate::texture::{RampSettings, TextureClass};

/// This importer, as cache keys know it: reading the document and baking its rows, with the image
/// importer's version folded in ([`with_image_importer`]), as the face SDF's is: an image ramp's rows
/// are decoded by it. Bump the version whenever the rows change for the same document.
/// 3: the image importer's version folded in (M6 C7, fixed after its review), which moved every
/// ramp's key and none of its rows. 2: colors decode and encode through `sapphire_math::det` (M4 C3).
pub const IMPORTER: Stage = Stage { name: "ramp", version: with_image_importer(3) };

/// Import settings for ramp documents: the size of the baked rows, and how they cook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RampBakeSettings {
    /// Texels along `u`.
    pub width: u32,
    /// Texels per row. At least 2 keeps bilinear filtering at a row's center inside the row
    /// even with some error in `v`.
    pub row_height: u32,
    /// Off by default: past the level where rows are one texel tall, mips blend materials.
    pub mips: bool,
}

impl Default for RampBakeSettings {
    fn default() -> Self {
        Self { width: DEFAULT_WIDTH, row_height: 4, mips: false }
    }
}

/// A ramp ready to bake: its stops, or its image's row read.
enum Baking<'a> {
    Stops(&'a StopRamp),
    /// The row's texels, linear with alpha, at most as many as the bake is wide.
    Texels(Vec<[f32; 4]>),
}

impl Baking<'_> {
    /// Texel `x` of a row `width` texels wide: the ramp at the texel's center, blended with
    /// `default`, the document's interpolation, where nothing else says how.
    fn texel(&self, x: u32, width: u32, default: Interpolation) -> [f32; 4] {
        match self {
            Self::Stops(stops) => stops.evaluate((x as f32 + 0.5) / width as f32, default),
            Self::Texels(texels) => {
                // The center's place among the image's texel centers, in image texels: exact when
                // the widths are equal, so the strip is copied texel for texel.
                let at = (f64::from(x) + 0.5) * texels.len() as f64 / f64::from(width) - 0.5;
                let i = at.max(0.0).floor() as usize;
                let t = (at - i as f64) as f32;
                match texels.get(i + 1) {
                    Some(&next) if t > 0.0 => blend(texels[i], next, t, default),
                    _ => texels[i.min(texels.len() - 1)],
                }
            }
        }
    }
}

/// The images a document's ramps read, each decoded once.
#[derive(Default)]
struct Images(BTreeMap<String, SourceImage>);

impl Images {
    /// `ramp` ready to bake `width` texels wide; `name` names it for errors.
    fn bake<'a>(
        &mut self,
        ramp: &'a Ramp,
        inputs: &Inputs<'_>,
        width: u32,
        name: impl Fn() -> RampName,
    ) -> Result<Baking<'a>, MapError> {
        Ok(match ramp {
            Ramp::Stops(stops) => Baking::Stops(stops),
            Ramp::Image(image) => Baking::Texels(self.row(inputs, image, width, name)?),
        })
    }

    /// The row `image` names, checked against the bake's `width`; `ramp` names the ramp for errors.
    fn row(
        &mut self,
        inputs: &Inputs<'_>,
        image: &ImageRamp,
        width: u32,
        ramp: impl Fn() -> RampName,
    ) -> Result<Vec<[f32; 4]>, MapError> {
        if !self.0.contains_key(&image.path) {
            // Painted colors, as a color texture's: sRGB-encoded RGB, linear alpha.
            let (_, decoded) = inputs.image_as(&image.path, Transfer::Srgb)?;
            self.0.insert(image.path.clone(), decoded);
        }
        let decoded = &self.0[&image.path];
        let path = image.path.clone();
        if image.row >= decoded.height {
            let (row, height) = (image.row, decoded.height);
            return Err(RampError::ImageRow { ramp: ramp(), path, row, height }.into());
        }
        if decoded.width > width {
            return Err(
                RampError::ImageWidth { ramp: ramp(), path, width: decoded.width, bake: width }.into()
            );
        }
        let start = image.row as usize * decoded.width as usize;
        Ok(decoded.pixels[start..start + decoded.width as usize].to_vec())
    }
}

/// Bakes `map`'s rows, reading the images its ramps name through `inputs`.
pub(super) fn generate(
    map: &RampMap,
    settings: &RampBakeSettings,
    inputs: &Inputs<'_>,
) -> Result<GeneratedMap, MapError> {
    map.validate()?;
    let RampBakeSettings { width, row_height, mips } = *settings;
    let height = row_height.saturating_mul(ROWS);
    if !(1..=MAX_TEXTURE_DIMENSION).contains(&width) || row_height == 0 || height > MAX_TEXTURE_DIMENSION {
        return Err(RampError::Size { width, row_height }.into());
    }
    let mut images = Images::default();
    let mut materials = Vec::with_capacity(map.materials.len());
    for (material, ramps) in map.materials.iter().enumerate() {
        let name = |half| move || RampName { material, name: ramps.name.clone(), half };
        let day = images.bake(&ramps.day, inputs, width, name(Half::Day))?;
        let night = ramps.night.as_ref().map(|night| images.bake(night, inputs, width, name(Half::Night)));
        materials.push((day, night.transpose()?));
    }
    let mut rows = vec![Vec::new(); ROWS as usize];
    for half in [Half::Day, Half::Night] {
        for id in MaterialId::ALL {
            // IDs past the list repeat the last material; a missing night ramp is the day's.
            let (day, night) = &materials[usize::from(id.get()).min(materials.len() - 1)];
            let ramp = match half {
                Half::Day => day,
                Half::Night => night.as_ref().unwrap_or(day),
            };
            rows[row(id, half) as usize] =
                (0..width).map(|x| ramp.texel(x, width, map.interpolation)).collect();
        }
    }
    let pixels =
        rows.iter().flat_map(|texels| (0..row_height).flat_map(move |_| texels.iter().copied())).collect();
    let image = SourceImage::new(width, height, ChannelLayout::Rgba, pixels).expect("one texel per pixel");
    Ok(GeneratedMap { image, class: TextureClass::Ramp(RampSettings { mips }) })
}

#[cfg(test)]
mod tests {
    use sapphire_assets::character_maps::MATERIAL_IDS;
    use sapphire_math::color::{linear_srgb_to_oklab, oklab_to_linear_srgb};

    use super::*;
    use crate::color::{linear_to_srgb, unorm8};
    use crate::sources::Sources;

    fn color(text: &str) -> SrgbColor {
        text.parse().unwrap()
    }

    fn stop(at: f32, text: &str) -> ColorStop {
        ColorStop { at, color: color(text), interpolation: None }
    }

    fn ramp(stops: Vec<ColorStop>) -> StopRamp {
        StopRamp { interpolation: None, stops }
    }

    /// Bakes a document that names no images.
    fn bake(map: &RampMap, settings: &RampBakeSettings) -> Result<GeneratedMap, MapError> {
        generate(
            map,
            settings,
            &Inputs { document: std::path::Path::new("stops.ramp.ron"), files: &Sources::default() },
        )
    }

    /// 8-bit sRGB of a linear color, as the cook stores it.
    fn stored([r, g, b, a]: [f32; 4]) -> [u8; 4] {
        [unorm8(linear_to_srgb(r)), unorm8(linear_to_srgb(g)), unorm8(linear_to_srgb(b)), unorm8(a)]
    }

    #[test]
    fn colors_parse_and_print_as_hex() {
        assert_eq!(color("#e3a184"), SrgbColor([0xe3, 0xa1, 0x84, 0xff]));
        assert_eq!(color("#E3A184C0"), SrgbColor([0xe3, 0xa1, 0x84, 0xc0]));
        assert_eq!(color("#e3a184").to_string(), "#e3a184");
        assert_eq!(color("#e3a18400").to_string(), "#e3a18400");
        for bad in ["e3a184", "#e3a18", "#e3a1841", "#g3a184", "#é3a184", ""] {
            assert_eq!(bad.parse::<SrgbColor>(), Err(InvalidColor(bad.to_owned())), "{bad:?}");
        }
        let linear = color("#808080").to_linear();
        assert!((linear[0] - 0.215_860_5).abs() < 1e-6 && linear[3] == 1.0);
    }

    #[test]
    fn stops_hold_at_the_ends_and_blend_between() {
        let r = ramp(vec![stop(0.25, "#000000"), stop(0.75, "#ffffff")]);
        for interpolation in
            [Interpolation::OkLab, Interpolation::Linear, Interpolation::Srgb, Interpolation::Step]
        {
            assert_eq!(stored(r.evaluate(0.0, interpolation)), [0, 0, 0, 255]);
            assert_eq!(stored(r.evaluate(0.25, interpolation)), [0, 0, 0, 255]);
            assert_eq!(stored(r.evaluate(1.0, interpolation)), [255, 255, 255, 255]);
        }
        // 40% of the way from black to white: sRGB blending gives 40% of the encoded range,
        // linear blending 40% of the light, OkLab 40% of the lightness (linear 0.4³ for grey).
        assert_eq!(stored(r.evaluate(0.45, Interpolation::Srgb)), [102, 102, 102, 255]);
        assert_eq!(stored(r.evaluate(0.45, Interpolation::Linear)), [170, 170, 170, 255]);
        assert_eq!(stored(r.evaluate(0.45, Interpolation::OkLab)), stored([0.064, 0.064, 0.064, 1.0]));
        assert_eq!(stored(r.evaluate(0.7, Interpolation::Step)), [0, 0, 0, 255]);
        // Two stops at one place make a hard edge, the second color from there on.
        let hard = ramp(vec![
            stop(0.0, "#102030"),
            stop(0.5, "#102030"),
            stop(0.5, "#f0e0d0"),
            stop(1.0, "#f0e0d0"),
        ]);
        assert_eq!(stored(hard.evaluate(0.499, Interpolation::OkLab)), [0x10, 0x20, 0x30, 255]);
        assert_eq!(stored(hard.evaluate(0.5, Interpolation::OkLab)), [0xf0, 0xe0, 0xd0, 255]);
        // A single stop is a flat ramp.
        assert_eq!(
            stored(ramp(vec![stop(0.3, "#abcdef80")]).evaluate(0.9, Interpolation::OkLab)),
            [0xab, 0xcd, 0xef, 0x80]
        );
    }

    #[test]
    fn oklab_blends_lightness_evenly() {
        // A warm skin shadow to a cool one: halfway, OkLab is halfway in lightness, while
        // blending encoded sRGB comes out darker and blending linear light brighter.
        let r = ramp(vec![stop(0.0, "#e0784a"), stop(1.0, "#4a78e0")]);
        let lightness = |interpolation, u| {
            let [red, green, blue, _] = r.evaluate(u, interpolation);
            linear_srgb_to_oklab([red, green, blue])[0]
        };
        let middle = (lightness(Interpolation::OkLab, 0.0) + lightness(Interpolation::OkLab, 1.0)) / 2.0;
        assert!((lightness(Interpolation::OkLab, 0.5) - middle).abs() < 1e-3);
        assert!(lightness(Interpolation::Srgb, 0.5) < middle - 0.02);
        assert!(lightness(Interpolation::Linear, 0.5) > middle);
    }

    #[test]
    fn interpolation_comes_from_the_stop_then_the_ramp_then_the_document() {
        let mut r = ramp(vec![stop(0.0, "#000000"), stop(0.5, "#ffffff"), stop(1.0, "#000000")]);
        r.interpolation = Some(Interpolation::Srgb);
        r.stops[1].interpolation = Some(Interpolation::Step);
        assert_eq!(stored(r.evaluate(0.2, Interpolation::OkLab)), [102, 102, 102, 255], "the ramp's");
        assert_eq!(stored(r.evaluate(0.75, Interpolation::OkLab)), [255, 255, 255, 255], "the stop's");
        r.interpolation = None;
        assert_eq!(stored(r.evaluate(0.2, Interpolation::Linear)), [170, 170, 170, 255], "the document's");
    }

    fn material(name: &str, day: &str, night: Option<&str>) -> MaterialRamps {
        MaterialRamps {
            name: name.to_owned(),
            day: Ramp::Stops(ramp(vec![stop(0.0, day)])),
            night: night.map(|night| Ramp::Stops(ramp(vec![stop(0.0, night)]))),
        }
    }

    #[test]
    fn rows_follow_the_shared_layout() {
        let map = RampMap {
            interpolation: Interpolation::OkLab,
            materials: vec![
                material("skin", "#f0b090", Some("#806080")),
                material("cloth", "#3050a0", None),
                material("metal", "#a0a0a0", Some("#404060")),
            ],
        };
        let settings = RampBakeSettings { width: 8, row_height: 3, mips: false };
        let GeneratedMap { image, class } = bake(&map, &settings).unwrap();
        assert_eq!((image.width, image.height, image.layout), (8, 48, ChannelLayout::Rgba));
        assert_eq!(class, TextureClass::Ramp(RampSettings { mips: false }));
        let row_color = |row: u32| {
            // Every texel of a row's band is the same flat color here.
            let band = &image.pixels[(row * 3 * 8) as usize..((row + 1) * 3 * 8) as usize];
            assert!(band.iter().all(|texel| texel == &band[0]), "row {row} is one color");
            SrgbColor(stored(band[0]))
        };
        let id = |k| MaterialId::new(k).unwrap();
        assert_eq!(row_color(row(id(0), Half::Day)), color("#f0b090"));
        assert_eq!(row_color(row(id(0), Half::Night)), color("#806080"));
        assert_eq!(row_color(row(id(1), Half::Day)), color("#3050a0"));
        assert_eq!(row_color(row(id(1), Half::Night)), color("#3050a0"), "no night ramp: the day one");
        assert_eq!(row_color(row(id(2), Half::Night)), color("#404060"));
        for k in 3..MATERIAL_IDS {
            assert_eq!(
                row_color(row(id(k), Half::Day)),
                color("#a0a0a0"),
                "ID {k} repeats the last material"
            );
            assert_eq!(row_color(row(id(k), Half::Night)), color("#404060"));
        }
    }

    #[test]
    fn texels_sample_the_ramp_at_their_centers() {
        let map = RampMap {
            interpolation: Interpolation::Linear,
            materials: vec![MaterialRamps {
                name: String::new(),
                day: Ramp::Stops(ramp(vec![stop(0.0, "#000000"), stop(1.0, "#ffffff")])),
                night: None,
            }],
        };
        let settings = RampBakeSettings { width: 4, row_height: 1, mips: true };
        let GeneratedMap { image, class } = bake(&map, &settings).unwrap();
        let reds: Vec<f32> = image.pixels[..4].iter().map(|p| p[0]).collect();
        assert_eq!(reds, [0.125, 0.375, 0.625, 0.875]);
        assert_eq!(class, TextureClass::Ramp(RampSettings { mips: true }));
    }

    #[test]
    fn invalid_documents_and_sizes_are_errors() {
        let one = |stops| RampMap {
            interpolation: Interpolation::OkLab,
            materials: vec![MaterialRamps {
                name: "hair".into(),
                day: Ramp::Stops(ramp(stops)),
                night: None,
            }],
        };
        let settings = RampBakeSettings::default();
        let error = |map: &RampMap| bake(map, &settings).unwrap_err().to_string();
        assert_eq!(
            error(&RampMap { interpolation: Interpolation::OkLab, materials: Vec::new() }),
            "the document lists no materials"
        );
        let nine = RampMap {
            interpolation: Interpolation::OkLab,
            materials: (0..9).map(|_| material("", "#000000", None)).collect(),
        };
        assert!(error(&nine).contains("at most 8"));
        assert_eq!(error(&one(Vec::new())), "material 0 (hair), day ramp has no stops");
        assert!(error(&one(vec![stop(-0.1, "#000000")])).contains("stop 0 is at -0.1"));
        assert!(
            error(&one(vec![stop(0.0, "#000000"), stop(f32::NAN, "#000000")])).contains("stop 1 is at NaN")
        );
        assert!(
            error(&one(vec![stop(0.6, "#000000"), stop(0.5, "#000000")])).contains("list stops in order")
        );
        let valid = one(vec![stop(0.0, "#000000")]);
        for (width, row_height) in
            [(0, 4), (256, 0), (MAX_TEXTURE_DIMENSION + 1, 4), (256, MAX_TEXTURE_DIMENSION / 8)]
        {
            let result = bake(&valid, &RampBakeSettings { width, row_height, mips: false });
            assert!(matches!(result, Err(MapError::Ramp(RampError::Size { .. }))), "{width} x {row_height}");
        }
    }

    /// The editor's ramp widget draws [`StopRamp::stored_row`] (M6 T15b): the row the cook stores, byte for byte,
    /// through the texture cook's own encoding of a baked ramp, on both cooks. Through OkLab both ways (a warm skin
    /// shadow into a cool one and back, with a hard edge between), and the other blends on the same stops.
    #[test]
    fn the_editors_preview_is_the_cooked_row() {
        use crate::cook::Cook;
        use crate::texture::{TextureSettings, cook};

        let warm_to_cool = ramp(vec![
            stop(0.0, "#e3a184"),
            stop(0.4, "#6c7bb8"),
            stop(0.4, "#c8c0c0"),
            stop(1.0, "#30285ac0"),
        ]);
        let back = warm_to_cool.stops.iter().rev().map(|stop| ColorStop { at: 1.0 - stop.at, ..*stop });
        let cool_to_warm = ramp(back.collect());
        let settings = RampBakeSettings { width: 64, row_height: 2, mips: false };
        let material = |stops: &StopRamp| MaterialRamps {
            name: String::new(),
            day: Ramp::Stops(stops.clone()),
            night: None,
        };
        let interpolations =
            [Interpolation::OkLab, Interpolation::Linear, Interpolation::Srgb, Interpolation::Step];
        for interpolation in interpolations {
            let map =
                RampMap { interpolation, materials: vec![material(&warm_to_cool), material(&cool_to_warm)] };
            let baked = bake(&map, &settings).expect("bakes");
            for target in [Cook::Desktop, Cook::Mobile] {
                let cooked = cook(&baked.image, &TextureSettings::from(baked.class), target).expect("cooks");
                let level = &cooked.levels[0];
                let row_bytes = settings.width as usize * 4;
                for (id, stops) in [(0_u8, &warm_to_cool), (1, &cool_to_warm)] {
                    let id = MaterialId::new(id).expect("an ID");
                    let preview = stops.stored_row(settings.width, interpolation).concat();
                    for half in [Half::Day, Half::Night] {
                        let start = row(id, half) as usize * settings.row_height as usize * row_bytes;
                        let cooked = &level[start..start + row_bytes];
                        let first = cooked.iter().zip(&preview).position(|(a, b)| a != b);
                        assert!(
                            first.is_none(),
                            "{interpolation:?}, material {}, {half:?}, {target:?}: byte {first:?} of {} is {:?}, \
                             the preview's {:?}",
                            id.get(),
                            level.len(),
                            first.map(|at| &cooked[at - at % 4..at - at % 4 + 4]),
                            first.map(|at| &preview[at - at % 4..at - at % 4 + 4]),
                        );
                    }
                }
            }
        }
        // OkLab both ways: each stop's color goes into OkLab and back to its own bytes.
        for stop in &warm_to_cool.stops {
            let [r, g, b, a] = stop.color.to_linear();
            let [r, g, b] = oklab_to_linear_srgb(linear_srgb_to_oklab([r, g, b]));
            assert_eq!(sapphire_assets::ramp::stored([r, g, b, a]), stop.color.0, "{}", stop.color);
        }
    }
}
