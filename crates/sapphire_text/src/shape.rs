//! Text to positioned glyphs, through `parley`, with a cache in front so a frame that changed nothing
//! costs a hash per string.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use crate::families::font_families;
use crate::field::FieldFace;

use parley::fontique::{Blob, Collection, CollectionOptions, FamilyId, SourceCache};
use parley::style::{FontWeight, LineHeight, StyleProperty};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontData, Layout, LayoutContext, PositionedLayoutItem,
};

/// Layouts unused for this many frames go when the cache reaches [`MAX_LAYOUTS`].
const LAYOUT_KEEP_FRAMES: u64 = 120;
/// The maximum number of layouts kept across every screen.
const MAX_LAYOUTS: usize = 4096;

/// The sizes text comes in, in UI points. Each is a whole number of pixels at the scales a device
/// has, or rounds to one, and each size a screen uses holds its own glyphs in the pages, so a screen
/// picks from these and a size never moves: a tween scales the quads.
pub const TYPE_SCALE: [f32; 9] = [12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 32.0, 48.0, 64.0];

/// What a font needs besides its bytes.
#[derive(Clone, Debug, Default)]
pub struct FaceOptions {
    /// How far down its lines' baselines move, in ems, from where the font's own metrics put them:
    /// what puts a title in this face on the same baseline as one in another, in the same box. A
    /// line takes it from the face of its first glyph.
    pub baseline_shift: f32,
    /// A display face's cooked field, which its large glyphs draw from (see [`FieldFace`]). It must
    /// have been made from these bytes, since it knows glyphs by their ids in them.
    /// For collections these options apply only to face zero.
    pub field: Option<Arc<FieldFace>>,
}

/// How a string looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle<'a> {
    /// A CSS font family list, in order: `"Oxanium, 'M PLUS 1'"`, which
    /// [`family_list`](crate::family_list) makes. This is how a script gets its fallbacks: the shaper's own table has no entry for hiragana or katakana
    /// with a locale, and a list answers for any script. Past its end a character draws as the first
    /// font's missing glyph, and nothing comes from the OS.
    pub families: &'a str,
    /// In UI points, from [`TYPE_SCALE`]. Times the scale, it rounds to a whole number of pixels.
    pub size: f32,
    /// 100 to 900, along a variable font's `wght` axis.
    pub weight: f32,
    /// A multiple of the font's own line height.
    pub line_height: f32,
    /// A BCP 47 tag, which picks Han forms and fallbacks. It says what language the text is in.
    pub locale: Option<&'a str>,
}

impl TextStyle<'_> {
    fn hash_into(&self, state: &mut impl Hasher) {
        self.families.hash(state);
        self.size.to_bits().hash(state);
        self.weight.to_bits().hash(state);
        self.line_height.to_bits().hash(state);
        self.locale.hash(state);
    }
}

/// A run of glyphs from one font at one size. Nothing in it needs `parley` to read.
#[derive(Clone, Debug)]
pub struct ShapedRun {
    pub font: FontData,
    /// The font's variation coordinates, normalized, in the font's axis order.
    pub coords: Vec<i16>,
    /// The size in pixels.
    pub ppem: f32,
    /// This run's slice of [`ShapedText::glyphs`].
    pub glyphs: Range<u32>,
    /// Its face's field, if it has one, whatever the size: the atlas decides which glyphs draw from it.
    pub field: Option<Arc<FieldFace>>,
}

/// One glyph, in pixels from the text's top-left, its baseline at `y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

/// A string shaped and broken into lines at some scale and width.
#[derive(Clone, Debug, Default)]
pub struct ShapedText {
    /// In pixels.
    pub width: f32,
    pub height: f32,
    pub runs: Vec<ShapedRun>,
    pub glyphs: Vec<ShapedGlyph>,
    /// Each line's byte range of the string, in order.
    pub lines: Vec<Range<u32>>,
    /// Each line's baseline, in pixels from the top.
    pub baselines: Vec<f32>,
}

/// What shaping has done since the last [`TextSystem::take_stats`] (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeStats {
    pub hits: u32,
    pub misses: u32,
    /// Layouts in the cache now.
    pub cached: u32,
}

struct CachedLayout {
    text: Box<str>,
    families: Box<str>,
    size: f32,
    weight: f32,
    line_height: f32,
    locale: Option<Box<str>>,
    scale: f32,
    max_width: Option<f32>,
    last_used: u64,
    shaped: ShapedText,
}

/// The fonts, the shaper's state and the cache of what it made.
pub struct TextSystem {
    fonts: FontContext,
    layouts: LayoutContext<()>,
    scratch: Layout<()>,
    /// Each font's [`FaceOptions`], by its blob, where they aren't the default.
    faces: HashMap<(u64, u32), FaceOptions>,
    cache: HashMap<u64, CachedLayout>,
    frame: u64,
    stats: ShapeStats,
}

impl std::fmt::Debug for TextSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let stats = ShapeStats { cached: self.cache.len() as u32, ..self.stats };
        f.debug_struct("TextSystem").field("stats", &stats).finish_non_exhaustive()
    }
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem {
    /// No fonts yet, and none will come from the OS.
    pub fn new() -> Self {
        let collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        Self {
            fonts: FontContext { collection, source_cache: SourceCache::default() },
            layouts: LayoutContext::new(),
            scratch: Layout::new(),
            faces: HashMap::new(),
            cache: HashMap::new(),
            frame: 0,
            stats: ShapeStats::default(),
        }
    }

    /// Adds every face in `data`, shared rather than copied, and returns the families they joined.
    pub fn register_font(&mut self, data: Arc<Vec<u8>>) -> Vec<FamilyId> {
        self.register_face(data, FaceOptions::default())
    }

    /// As [`Self::register_font`], with what the font needs besides its bytes. A new font can change
    /// how any string shapes, so what's cached goes.
    pub fn register_face(&mut self, data: Arc<Vec<u8>>, mut options: FaceOptions) -> Vec<FamilyId> {
        let blob = Blob::new(data);
        if !options.baseline_shift.is_finite() {
            options.baseline_shift = 0.;
        }
        if options.baseline_shift != 0.0 || options.field.is_some() {
            self.faces.insert((blob.id(), 0), options);
        }
        self.cache.clear();
        let families = self.fonts.collection.register_fonts(blob, None);
        families.into_iter().map(|(family, _)| family).collect()
    }

    /// The names of the families in the collection, which are only ever what was registered.
    pub fn family_names(&mut self) -> Vec<String> {
        self.fonts.collection.family_names().map(str::to_owned).collect()
    }

    /// Moves to the next frame, dropping old layouts if the cache is full.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        if self.cache.len() >= MAX_LAYOUTS && self.frame.is_multiple_of(LAYOUT_KEEP_FRAMES) {
            let frame = self.frame;
            self.cache.retain(|_, layout| layout.last_used + LAYOUT_KEEP_FRAMES >= frame);
        }
    }

    /// Retire a batch on overflow so a busy log does not scan the cache on every miss.
    fn make_room(&mut self) {
        if self.cache.len() < MAX_LAYOUTS {
            return;
        }
        let mut age: Vec<_> = self.cache.iter().map(|(&key, layout)| (layout.last_used, key)).collect();
        let (oldest, _, _) = age.select_nth_unstable(MAX_LAYOUTS / 8);
        for &(_, key) in oldest.iter() {
            self.cache.remove(&key);
        }
    }

    /// `text` shaped in `style` at `scale` pixels per point, wrapped to `max_width` points. The same
    /// arguments again allocate nothing and return what they did last time.
    ///
    /// A width that isn't a number, or is infinite, wraps nowhere, as `None` does; a negative one
    /// wraps as zero does, at every break the text allows. Invalid scales use 1x. An
    /// unusable pixel size, weight or line height uses 16 px, 400 or 1 respectively.
    pub fn shape(
        &mut self,
        text: &str,
        style: &TextStyle<'_>,
        scale: f32,
        max_width: Option<f32>,
    ) -> &ShapedText {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        style.hash_into(&mut hasher);
        scale.to_bits().hash(&mut hasher);
        max_width.map(f32::to_bits).hash(&mut hasher);
        let key = hasher.finish();
        // Floats compare by their bits, as they hash: `==` would miss a NaN every frame, and take
        // -0 for 0 under another key.
        let same = |a: f32, b: f32| a.to_bits() == b.to_bits();
        let matches = |layout: &CachedLayout| {
            *layout.text == *text
                && *layout.families == *style.families
                && same(layout.size, style.size)
                && same(layout.weight, style.weight)
                && same(layout.line_height, style.line_height)
                && layout.locale.as_deref() == style.locale
                && same(layout.scale, scale)
                && layout.max_width.map(f32::to_bits) == max_width.map(f32::to_bits)
        };
        let hit = self.cache.get(&key).is_some_and(matches);
        if hit {
            self.stats.hits += 1;
        } else {
            self.stats.misses += 1;
            let shaped = self.layout(text, style, scale, max_width);
            let layout = CachedLayout {
                text: text.into(),
                families: style.families.into(),
                size: style.size,
                weight: style.weight,
                line_height: style.line_height,
                locale: style.locale.map(Into::into),
                scale,
                max_width,
                last_used: self.frame,
                shaped,
            };
            self.make_room();
            self.cache.insert(key, layout);
        }
        let layout = self.cache.get_mut(&key).expect("just found or inserted");
        layout.last_used = self.frame;
        &layout.shaped
    }

    /// What shaping did since the last call.
    pub fn take_stats(&mut self) -> ShapeStats {
        ShapeStats { cached: self.cache.len() as u32, ..std::mem::take(&mut self.stats) }
    }

    /// Empties the layout cache, for measuring a first layout.
    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }

    fn layout(
        &mut self,
        text: &str,
        style: &TextStyle<'_>,
        scale: f32,
        max_width: Option<f32>,
    ) -> ShapedText {
        // Laid out in pixels, at a whole pixel size, so every scale gets glyphs made for it.
        let scale = if scale.is_finite() && scale > 0. { scale } else { 1. };
        let pixels = style.size * scale;
        let pixels = if pixels > 0. && pixels <= f32::from(u16::MAX) { pixels.round().max(1.) } else { 16. };
        let weight = if (100.0..=900.0).contains(&style.weight) { style.weight } else { 400. };
        let height = if style.line_height > 0. && style.line_height <= 4. { style.line_height } else { 1. };
        let mut builder = self.layouts.ranged_builder(&mut self.fonts, text, 1.0, true);
        builder.push_default(StyleProperty::FontFamily(font_families(style.families)));
        builder.push_default(StyleProperty::FontSize(pixels));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(weight)));
        builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(height)));
        let locale = style.locale.and_then(|tag| parley::style::Language::parse(tag).ok());
        builder.push_default(StyleProperty::Locale(locale));
        let width = wrap_width(max_width, scale);
        // Zero measures min-content (one word a line). A real column may be narrower than
        // even one word. Keep normal word breaks, then let Parley break between clusters.
        if width.is_some_and(|width| width > 0.0) {
            builder.push_default(StyleProperty::OverflowWrap(parley::style::OverflowWrap::BreakWord));
        }
        builder.build_into(&mut self.scratch, text);
        self.scratch.break_all_lines(width);
        self.scratch.align(Alignment::Start, AlignmentOptions::default());
        flatten(&self.scratch, &self.faces)
    }
}

/// The width in pixels a layout wraps at: `max_width` points times `scale`, with what a width that
/// isn't one means settled here, since `parley` panics on a NaN in a debug build and has no word on
/// the rest. A NaN (from the width or a scale that isn't finite) has no width to wrap at, so it wraps
/// nowhere, and so does an infinite one, which every line fits. A negative one is narrower than any
/// line, as zero is: a box squeezed past its padding wraps at every break, as one just short of it
/// does, rather than not at all. The cache keys the caller's bits, so each of these is a hit again.
fn wrap_width(max_width: Option<f32>, scale: f32) -> Option<f32> {
    let width = max_width? * scale;
    if width.is_nan() || width == f32::INFINITY {
        return None;
    }
    // Subtracting placed edges can lose a fraction of a pixel. Recover whole-pixel
    // measurements before line breaking so exact-fit labels do not rewrap on draw.
    let width = width.max(0.);
    Some(if (width.round() - width).abs() < 0.001 { width.round() } else { width })
}

fn flatten(layout: &Layout<()>, faces: &HashMap<(u64, u32), FaceOptions>) -> ShapedText {
    // Most cached labels occupy one line and one run. Growing from empty would keep room for
    // four of each. Line items estimate the runs because the whole label has one style.
    let mut shaped = ShapedText {
        width: layout.width(),
        height: layout.height(),
        runs: Vec::with_capacity(layout.lines().map(|line| line.len()).sum()),
        glyphs: Vec::new(),
        lines: Vec::with_capacity(layout.len()),
        baselines: Vec::with_capacity(layout.len()),
    };
    for line in layout.lines() {
        let range = line.text_range();
        shaped.lines.push(range.start as u32..range.end as u32);
        let mut shift = None;
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(run) = item else { continue };
            let source = run.run();
            let face = faces.get(&(source.font().data.id(), source.font().index));
            // In whole pixels, as a baseline lands on one.
            let shift = *shift.get_or_insert_with(|| {
                let em = face.map_or(0.0, |face| face.baseline_shift);
                (em * source.font_size()).round()
            });
            let start = shaped.glyphs.len() as u32;
            shaped.glyphs.extend(run.positioned_glyphs().map(|glyph| ShapedGlyph {
                id: glyph.id,
                x: glyph.x,
                y: glyph.y + shift,
            }));
            shaped.runs.push(ShapedRun {
                font: source.font().clone(),
                coords: source.normalized_coords().iter().map(|coord| coord.to_bits()).collect(),
                ppem: source.font_size(),
                glyphs: start..shaped.glyphs.len() as u32,
                field: face.and_then(|face| face.field.clone()),
            });
        }
        shaped.baselines.push(line.metrics().baseline + shift.unwrap_or(0.0));
    }
    shaped
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: TextStyle<'static> =
        TextStyle { families: "Ubuntu", size: 16.0, weight: 400.0, line_height: 1.3, locale: Some("en") };

    #[test]
    fn cache_residency_is_current_without_another_shape() {
        let mut text = TextSystem::new();
        let font = Arc::new(epaint_default_fonts::UBUNTU_LIGHT.to_vec());
        text.register_font(Arc::clone(&font));
        text.shape("one", &STYLE, 1.0, None);
        text.shape("one", &STYLE, 1.0, None);
        assert_eq!(text.take_stats(), ShapeStats { hits: 1, misses: 1, cached: 1 });
        assert_eq!(text.take_stats(), ShapeStats { cached: 1, ..ShapeStats::default() });
        text.clear_cache();
        assert_eq!(text.take_stats(), ShapeStats::default());
        text.shape("two", &STYLE, 1.0, None);
        text.register_font(font);
        assert_eq!(text.take_stats(), ShapeStats { misses: 1, ..ShapeStats::default() });
        text.shape("three", &STYLE, 1.0, None);
        text.take_stats();
        // The eviction policy needs a full cache; reuse one actual layout to keep this a bounded
        // gauge test rather than shaping thousands of unrelated strings.
        let key = *text.cache.keys().next().unwrap();
        let layout = text.cache.remove(&key).unwrap();
        for key in 0..=MAX_LAYOUTS as u64 {
            text.cache.insert(
                key,
                CachedLayout {
                    text: layout.text.clone(),
                    families: layout.families.clone(),
                    size: layout.size,
                    weight: layout.weight,
                    line_height: layout.line_height,
                    locale: layout.locale.clone(),
                    scale: layout.scale,
                    max_width: layout.max_width,
                    last_used: 0,
                    shaped: ShapedText::default(),
                },
            );
        }
        text.frame = LAYOUT_KEEP_FRAMES * 2 - 1;
        text.begin_frame();
        assert_eq!(text.take_stats(), ShapeStats::default());
    }

    #[test]
    fn a_width_that_is_no_number_wraps_nowhere_and_a_negative_one_wraps_everywhere() {
        assert_eq!(wrap_width(None, 2.0), None);
        assert_eq!(wrap_width(Some(50.0), 2.0), Some(100.0));
        assert_eq!(wrap_width(Some(59.99999), 3.6), Some(216.0));
        assert_eq!(wrap_width(Some(f32::NAN), 2.0), None);
        assert_eq!(wrap_width(Some(f32::INFINITY), 2.0), None);
        assert_eq!(wrap_width(Some(50.0), f32::NAN), None, "a scale that isn't a number");
        assert_eq!(wrap_width(Some(f32::INFINITY), 0.0), None, "infinity times zero");
        assert_eq!(wrap_width(Some(-5.0), 2.0), Some(0.0));
        assert_eq!(wrap_width(Some(f32::NEG_INFINITY), 2.0), Some(0.0));
    }

    #[test]
    fn a_word_too_long_for_a_column_wraps_within_it() {
        let mut text = TextSystem::new();
        text.register_font(Arc::new(epaint_default_fonts::UBUNTU_LIGHT.to_vec()));
        let word = "Photosensitivity";
        let column = text.shape(word, &STYLE, 1.0, None).width * 0.65;
        let shaped = text.shape(word, &STYLE, 1.0, Some(column));
        assert!(shaped.lines.len() > 1);
        assert!(shaped.width <= column);
    }

    /// `parley` panics on a NaN width in a debug build (its `line_break.rs`), which this build is.
    #[test]
    fn shaping_takes_any_width_and_caches_it_by_its_bits() {
        let mut text = TextSystem::new();
        text.register_font(Arc::new(epaint_default_fonts::UBUNTU_LIGHT.to_vec()));
        const WORDS: &str = "three short words";
        let lines = |text: &mut TextSystem, width| text.shape(WORDS, &STYLE, 1.0, width).lines.clone();
        let one_line = lines(&mut text, None);
        let narrowest = lines(&mut text, Some(0.0));
        assert_eq!(one_line.len(), 1);
        assert_eq!(narrowest.len(), 3, "a word a line");
        assert_eq!(lines(&mut text, Some(f32::NAN)), one_line);
        assert_eq!(lines(&mut text, Some(f32::INFINITY)), one_line);
        assert_eq!(lines(&mut text, Some(-40.0)), narrowest);
        assert_eq!(lines(&mut text, Some(f32::NEG_INFINITY)), narrowest);
        text.take_stats();
        lines(&mut text, Some(f32::NAN));
        lines(&mut text, Some(-40.0));
        assert_eq!(text.take_stats().hits, 2, "the same width again is the same layout");
    }
}
