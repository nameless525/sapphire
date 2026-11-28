//! Phoneme timings (M6 U14, spec §5.15): when each sound of a voiced line is said, in a sidecar beside the
//! line's master, `content/vo/<locale>/<key>.phonemes.ron` ([`PHONEMES_SUFFIX`]), which a studio's aligner
//! writes offline from the take and its text. Nothing in the engine aligns: a sidecar is read only by the cook
//! of the line's sound, which maps it through its language's [`VisemeTable`] into the visemes of the sound's
//! [`MouthCurve`](crate::mouth::MouthCurve) ([`Sound::with_phonemes`]), so the face reads the same 60 Hz
//! curve, in the same format, as before.
//!
//! ```ron
//! (
//!     type: "sapphire::assets::PhonemeTimings",
//!     version: 1,
//!     data: (
//!         locale: "en",
//!         phonemes: [
//!             (phoneme: "sil", from_ms: 0, to_ms: 100),
//!             (phoneme: "T", from_ms: 100, to_ms: 135),
//!             (phoneme: "EH1", from_ms: 135, to_ms: 265),
//!         ],
//!     ),
//! )
//! ```
//!
//! - **Times are whole milliseconds** from the sound's first sample, each interval from `from_ms` up to
//!   `to_ms`, in order, none overlapping another, none past the sound's end. A gap between two is silence. An
//!   aligner's seconds convert by rounding to the millisecond, which is finer than a curve's frame.
//! - **Phonemes are spelled as the language's table spells them** ([`VisemeTable`], a document a language,
//!   `content/vo/<language>.visemes.ron` beside the language's folder, M6 A24): the shipped tables are ARPAbet
//!   for English, as CMUdict and the common English aligners write it, where a vowel's trailing stress digit is
//!   ignored, and romanized phonemes for Japanese, as Japanese segmentation kits write them. `sil`, `sp` and
//!   `pau` are silence in every language. A phoneme the table hasn't is refused by name and place.
//! - **The mapping keeps the envelope.** A frame's `open` is still the analysis' loudness
//!   ([`MouthCurve::analyze`](crate::mouth::MouthCurve::analyze)), which is right in every language and which
//!   the mix's ducking follows. Only the five visemes change: each
//!   frame takes the [`Shape`] of the phoneme said at it, scaled by that frame's `open`, so the mouth's shape is
//!   the aligner's and its size the voice's; a frame no phoneme covers says nothing.
//! - **Intervals land on frames** by [`frame_of`]: the nearest frame to each end, a half rounded up. A phoneme
//!   covers its start's frame up to, not including, its end's, so a mouth leads or trails its sound by at most
//!   half a frame (8.3 ms). A phoneme shorter than a frame can round to none.
//!
//! **The same bytes on every machine.** The sidecar and the table hold integers, each end's frame is integer
//! arithmetic, and a viseme is `(open × share + 127) / 255` on integers, from the `open` byte the analysis
//! already holds to the same bytes everywhere (`mouth`'s module docs) and a share from the table. Nothing here
//! is a float, so a curve from a sidecar is as portable as the curve it starts from.

use bevy_reflect::{Reflect, ReflectDeserialize, ReflectSerialize};
use sapphire_reflect::Versioned;
use serde::{Deserialize, Serialize};

use crate::mouth::{FULL, MOUTH_RATE, VISEMES};
use crate::score::{DocumentProblem, read_document};
use crate::sound::Sound;
use crate::voice::is_locale_tag;

/// What a line's phoneme sidecar's file name is: its master's key and this, beside the master.
pub const PHONEMES_SUFFIX: &str = ".phonemes.ron";

/// The most phonemes one line's timings may hold: twenty a second for ten minutes, a sound's longest.
pub const MAX_PHONEMES: usize = 12_000;

/// What a language's viseme table's file name is: its language's primary subtag and this (`en.visemes.ron`),
/// in the folder that holds the language's folder of takes.
pub const VISEMES_SUFFIX: &str = ".visemes.ron";

/// The most phonemes one table may shape: past any language's alphabet, with room for its variants.
pub const MAX_SHAPES: usize = 256;

/// What every table reads as silence: an aligner's marks for a pause and for nothing said.
pub const SILENCES: [&str; 3] = ["sil", "sp", "pau"];

/// One phoneme's mouth: how much of the frame's envelope each viseme takes, `aa`, `ih`, `ou`, `ee` and `oh`,
/// out of [`FULL`], together at most [`FULL`]. All zero is a shut mouth: a pause, or lips pressed together.
pub type Shape = [u8; VISEMES];

/// One line's phoneme timings, in one language. See the [module docs](self).
#[derive(Reflect, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[type_path = "sapphire::assets"]
pub struct PhonemeTimings {
    /// The BCP 47 tag of the language the line is said in: which table maps it.
    pub locale: String,
    /// In order, at least one.
    pub phonemes: Vec<Phoneme>,
}

impl Versioned for PhonemeTimings {
    const VERSION: u32 = 1;
}

/// One phoneme said, from `from_ms` up to `to_ms`.
#[derive(Reflect, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phoneme {
    /// As its language's table spells it.
    pub phoneme: String,
    pub from_ms: u32,
    pub to_ms: u32,
}

/// Timings that can't be read, or can't be said by the sound they're for.
#[derive(Debug, thiserror::Error)]
pub enum PhonemeError {
    #[error(transparent)]
    Document(#[from] DocumentProblem),
    #[error("`phonemes[{index}]` is `{phoneme}`, which the {language} viseme table hasn't")]
    Unknown { index: usize, phoneme: String, language: String },
    #[error("`phonemes[{index}]` ends at {to_ms} ms, past the sound's end at {length_ms} ms")]
    PastTheEnd { index: usize, to_ms: u32, length_ms: u32 },
    #[error("the timings are in {locale}, and the viseme table is {language}'s")]
    Language { locale: String, language: String },
    #[error(
        "the sound has no mouth curve for timings to shape: its sidecar needs `importer: Sound((mouth: true))`"
    )]
    NoMouth,
}

impl PhonemeTimings {
    /// Reads and checks a sidecar.
    pub fn from_document(text: &str) -> Result<Self, PhonemeError> {
        let timings: Self = read_document(text)?;
        timings.check()?;
        Ok(timings)
    }

    /// Checks every value, naming the first that's wrong by its field and place.
    pub fn check(&self) -> Result<(), DocumentProblem> {
        let field = |field, problem: String| Err(DocumentProblem::Field { field, problem });
        if !is_locale_tag(&self.locale) {
            return field("locale", format!("{:?} isn't a language tag", self.locale));
        }
        if self.phonemes.is_empty() || self.phonemes.len() > MAX_PHONEMES {
            return field(
                "phonemes",
                format!("{} phonemes isn't from 1 to {MAX_PHONEMES}", self.phonemes.len()),
            );
        }
        let mut last_end = 0;
        for (index, phoneme) in self.phonemes.iter().enumerate() {
            let Phoneme { phoneme: name, from_ms, to_ms } = phoneme;
            if !is_phoneme_name(name) {
                return field(
                    "phonemes",
                    format!("phonemes[{index}]'s phoneme {name:?} isn't a phoneme's name"),
                );
            }
            if from_ms >= to_ms {
                return field(
                    "phonemes",
                    format!(
                        "phonemes[{index}] (`{name}`) is from {from_ms} ms to {to_ms} ms: it must end after it starts"
                    ),
                );
            }
            if *from_ms < last_end {
                return field(
                    "phonemes",
                    format!(
                        "phonemes[{index}] (`{name}`) starts at {from_ms} ms, before the one before it ends at {last_end} ms"
                    ),
                );
            }
            last_end = *to_ms;
        }
        Ok(())
    }
}

/// The curve frame nearest `ms` milliseconds into a sound, a half rounded up: where an interval's end lands.
#[must_use]
pub const fn frame_of(ms: u32) -> usize {
    ((ms as u64 * MOUTH_RATE as u64 + 500) / 1_000) as usize
}

/// Whether `name` can be a phoneme's: letters, digits, `:` and `_`, as aligners spell them.
fn is_phoneme_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == ':' || c == '_')
}

/// One language's phonemes as mouth shapes (M6 A24): what [`Sound::with_phonemes`] maps timings through. A
/// document a language, `<language>.visemes.ron` ([`VISEMES_SUFFIX`]), in the folder that holds that language's
/// folder of takes (`content/vo/en.visemes.ron` beside `content/vo/en/`), read only by the cook of a sound with a
/// phoneme sidecar, as the sidecar is: it is no asset and has no `.meta`.
///
/// ```ron
/// (
///     type: "sapphire::assets::VisemeTable",
///     version: 1,
///     data: (
///         language: "en",
///         shapes: [
///             (phoneme: "AA", shape: (255, 0, 0, 0, 0)),
///             (phoneme: "AE", shape: (150, 0, 0, 105, 0)),
///             (phoneme: "M", shape: (0, 0, 0, 0, 0)),
///         ],
///     ),
/// )
/// ```
#[derive(Reflect, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[type_path = "sapphire::assets"]
pub struct VisemeTable {
    /// The language it speaks, by its primary subtag in lowercase: `en`, `ja`. A timing's locale `en-GB` reads
    /// as `en`.
    pub language: String,
    /// Each phoneme of the language's alphabet and its shape, each spelled once. [`SILENCES`] are shut in every
    /// table and aren't listed.
    pub shapes: Vec<PhonemeShape>,
}

impl Versioned for VisemeTable {
    const VERSION: u32 = 1;
}

/// One phoneme of a table and the mouth it's said with.
#[derive(Reflect, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhonemeShape {
    /// As the language's aligner spells it, a vowel without ARPAbet's stress digit.
    pub phoneme: String,
    /// `aa`, `ih`, `ou`, `ee` and `oh`, each a share of the envelope out of [`FULL`], together at most [`FULL`].
    pub shape: Shape,
}

/// A language's primary subtag, in lowercase: `en` of `en-GB`. Its table is `<that>.visemes.ron`.
#[must_use]
pub fn language_of(locale: &str) -> String {
    locale.split('-').next().unwrap_or_default().to_ascii_lowercase()
}

impl VisemeTable {
    /// Reads and checks a table.
    pub fn from_document(text: &str) -> Result<Self, DocumentProblem> {
        let table: Self = read_document(text)?;
        table.check()?;
        Ok(table)
    }

    /// Checks every value, naming the first that's wrong by its field and place.
    pub fn check(&self) -> Result<(), DocumentProblem> {
        let field = |field, problem: String| Err(DocumentProblem::Field { field, problem });
        let language = &self.language;
        if language.len() < 2 || language.len() > 8 || !language.chars().all(|c| c.is_ascii_lowercase()) {
            return field(
                "language",
                format!("{language:?} isn't a language's primary subtag, in lowercase (`en`, `ja`)"),
            );
        }
        if self.shapes.is_empty() || self.shapes.len() > MAX_SHAPES {
            return field("shapes", format!("{} shapes isn't from 1 to {MAX_SHAPES}", self.shapes.len()));
        }
        for (index, PhonemeShape { phoneme, shape }) in self.shapes.iter().enumerate() {
            if !is_phoneme_name(phoneme) {
                return field(
                    "shapes",
                    format!("shapes[{index}]'s phoneme {phoneme:?} isn't a phoneme's name"),
                );
            }
            if SILENCES.contains(&phoneme.as_str()) {
                return field(
                    "shapes",
                    format!("shapes[{index}] is `{phoneme}`, a silence, which every table says is shut"),
                );
            }
            if let Some(first) = self.shapes[..index].iter().position(|earlier| earlier.phoneme == *phoneme) {
                return field(
                    "shapes",
                    format!("shapes[{index}] spells `{phoneme}` again, as shapes[{first}] did"),
                );
            }
            let total: u32 = shape.iter().map(|&share| u32::from(share)).sum();
            if total > u32::from(FULL) {
                return field(
                    "shapes",
                    format!(
                        "shapes[{index}] (`{phoneme}`) shares out {total} of the envelope: together at most {FULL}"
                    ),
                );
            }
        }
        Ok(())
    }

    /// The shape `phoneme` is said with: a silence's is shut, and a trailing stress digit (ARPAbet's 0, 1 and 2)
    /// is read past.
    #[must_use]
    pub fn shape(&self, phoneme: &str) -> Option<Shape> {
        if SILENCES.contains(&phoneme) {
            return Some([0; VISEMES]);
        }
        let find =
            |name: &str| self.shapes.iter().find(|known| known.phoneme == name).map(|known| known.shape);
        find(phoneme).or_else(|| find(phoneme.strip_suffix(['0', '1', '2'])?))
    }
}

impl Sound {
    /// The sound with its mouth curve's visemes said by `timings` through `table` (see the [module docs](self)):
    /// the cook's stage for a line with a phoneme sidecar. The envelope stays the analysis'.
    pub fn with_phonemes(
        mut self,
        timings: &PhonemeTimings,
        table: &VisemeTable,
    ) -> Result<Self, PhonemeError> {
        if language_of(&timings.locale) != table.language {
            return Err(PhonemeError::Language {
                locale: timings.locale.clone(),
                language: table.language.clone(),
            });
        }
        // The sound's length, a millisecond rounded up: an aligner's last interval ends at the take's end.
        let length_ms = (u64::from(self.frames) * 1_000).div_ceil(u64::from(self.sample_rate.max(1))) as u32;
        let mut said = Vec::with_capacity(timings.phonemes.len());
        for (index, phoneme) in timings.phonemes.iter().enumerate() {
            if phoneme.to_ms > length_ms {
                return Err(PhonemeError::PastTheEnd { index, to_ms: phoneme.to_ms, length_ms });
            }
            let shape = table.shape(&phoneme.phoneme).ok_or_else(|| PhonemeError::Unknown {
                index,
                phoneme: phoneme.phoneme.clone(),
                language: table.language.clone(),
            })?;
            said.push((frame_of(phoneme.from_ms), frame_of(phoneme.to_ms), shape));
        }
        let curve = self.mouth.as_mut().ok_or(PhonemeError::NoMouth)?;
        let mut phonemes = said.iter().peekable();
        for (at, frame) in curve.frames.iter_mut().enumerate() {
            while phonemes.next_if(|&&(_, to, _)| to <= at).is_some() {}
            let shape = match phonemes.peek() {
                Some(&&(from, _, shape)) if from <= at => shape,
                _ => [0; VISEMES],
            };
            frame.visemes = shape.map(|share| shared(frame.open, share));
        }
        Ok(self)
    }
}

/// `share` of `open`, both out of [`FULL`], rounded to the nearest.
fn shared(open: u8, share: u8) -> u8 {
    ((u32::from(open) * u32::from(share) + u32::from(FULL) / 2) / u32::from(FULL)) as u8
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::mouth::{MouthCurve, MouthFrame};

    /// A shape that is one viseme, `share` of the envelope.
    const fn one(viseme: usize, share: u8) -> Shape {
        let mut shape = [0; VISEMES];
        shape[viseme] = share;
        shape
    }

    /// A shape between two visemes: a diphthong's, from the first toward the second.
    const fn two(first: usize, first_share: u8, second: usize, second_share: u8) -> Shape {
        let mut shape = [0; VISEMES];
        shape[first] = first_share;
        shape[second] = second_share;
        shape
    }

    const AA: usize = 0;
    const IH: usize = 1;
    const OU: usize = 2;
    const EE: usize = 3;
    const OH: usize = 4;
    /// Lips together.
    const SHUT: Shape = [0; VISEMES];

    fn document(locale: &str, phonemes: &str) -> String {
        format!(
            "(\n    type: \"sapphire::assets::PhonemeTimings\",\n    version: 1,\n    data: (\n        locale: \
             \"{locale}\",\n        phonemes: [\n{phonemes}\n        ],\n    ),\n)\n"
        )
    }

    fn phoneme(name: &str, from_ms: u32, to_ms: u32) -> String {
        format!("            (phoneme: \"{name}\", from_ms: {from_ms}, to_ms: {to_ms}),")
    }

    /// A sound `frames` long at 24 kHz with a curve held fully open throughout.
    fn open_sound(frames: u32) -> Sound {
        let curve = MouthCurve {
            frames: vec![
                MouthFrame { open: FULL, visemes: [51; VISEMES] };
                MouthCurve::frames_for(frames, 24_000)
            ],
        };
        Sound { sample_rate: 24_000, channels: 1, frames, vorbis: Vec::new(), mouth: Some(curve) }
    }

    /// The shipped table of `language`, read from its document.
    fn committed(language: &str) -> VisemeTable {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../content/vo")
            .join(format!("{language}{VISEMES_SUFFIX}"));
        VisemeTable::from_document(&fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    /// A table's document with `shapes` (each a line), and the rest given.
    fn table_document(language: &str, shapes: &str) -> String {
        format!(
            "(type: \"sapphire::assets::VisemeTable\", version: 1, data: (language: \"{language}\", shapes: [\
             {shapes}]))"
        )
    }

    /// The shipped tables read, each in the language its file is named for, and every committed sidecar's
    /// phonemes are its language's.
    #[test]
    fn the_committed_tables_read_and_say_every_sidecar() {
        let voices = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/vo");
        let mut tables = Vec::new();
        for entry in fs::read_dir(&voices).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            let Some(language) = name.strip_suffix(VISEMES_SUFFIX) else { continue };
            assert_eq!(committed(language).language, language, "{}", path.display());
            tables.push(language.to_owned());
        }
        tables.sort();
        assert_eq!(tables, ["en", "ja"]);
        for language in tables {
            let table = committed(&language);
            for entry in fs::read_dir(voices.join(&language)).unwrap() {
                let path = entry.unwrap().path();
                if !path.to_str().unwrap().ends_with(PHONEMES_SUFFIX) {
                    continue;
                }
                let timings = PhonemeTimings::from_document(&fs::read_to_string(&path).unwrap()).unwrap();
                for phoneme in &timings.phonemes {
                    assert!(table.shape(&phoneme.phoneme).is_some(), "{}: {phoneme:?}", path.display());
                }
            }
        }
    }

    #[test]
    fn a_table_reads_its_language_and_past_a_stress_digit() {
        let english = committed("en");
        assert_eq!(language_of("en-GB"), english.language, "a region reads its language's table");
        assert_eq!(english.shape("AA1"), Some(one(AA, 255)));
        assert_eq!(english.shape("AA"), english.shape("AA0"));
        assert_eq!(english.shape("AE"), Some(two(AA, 150, EE, 105)));
        assert_eq!(english.shape("M"), Some(SHUT));
        assert_eq!(english.shape("sp"), Some(SHUT));
        assert_eq!(english.shape("a"), None, "Japanese's spelling isn't English's");
        assert_eq!(english.shape("AA3"), None);
        let japanese = committed("ja");
        assert_eq!(japanese.shape("o:"), Some(one(OH, 255)));
        assert_eq!(japanese.shape("u"), Some(one(OU, 255)));
        assert_eq!(japanese.shape("N"), Some(one(OU, 40)));
    }

    #[test]
    fn tables_that_cant_be_read_are_refused_by_field() {
        let refused = |language: &str, shapes: &str| {
            VisemeTable::from_document(&table_document(language, shapes)).unwrap_err().to_string()
        };
        let aa = "(phoneme: \"AA\", shape: (255, 0, 0, 0, 0)),";
        for (language, shapes, why) in [
            (
                "en",
                format!("{aa} (phoneme: \"AA\", shape: (0, 255, 0, 0, 0))"),
                "shapes[1] spells `AA` again, as shapes[0] did",
            ),
            (
                "en",
                "(phoneme: \"AE\", shape: (150, 0, 0, 106, 0))".to_owned(),
                "shapes[0] (`AE`) shares out 256",
            ),
            ("en", "(phoneme: \"sp\", shape: (0, 0, 0, 0, 0))".to_owned(), "`sp`, a silence"),
            ("en", "(phoneme: \"A A\", shape: (0, 0, 0, 0, 0))".to_owned(), "\"A A\" isn't a phoneme's name"),
            ("en", String::new(), "0 shapes"),
            ("en-GB", aa.to_owned(), "`language`"),
            ("EN", aa.to_owned(), "`language`"),
            ("en", "(phoneme: \"AA\", shape: (256, 0, 0, 0, 0))".to_owned(), "line 1"),
            ("en", "(phoneme: \"AA\", shape: (255, 0, 0, 0))".to_owned(), "line 1"),
            ("en", "(phoneme: \"AA\", shape: (255, 0, 0, 0, 0), stress: 1)".to_owned(), "stress"),
        ] {
            let error = refused(language, &shapes);
            assert!(error.contains(why), "{shapes}: {error}");
        }
        let table = VisemeTable::from_document(&table_document("fr", aa)).unwrap();
        assert_eq!((table.language.as_str(), table.shape("AA1")), ("fr", Some(one(AA, 255))));
    }

    #[test]
    fn intervals_land_on_the_nearest_frame() {
        assert_eq!(frame_of(0), 0);
        // A frame is 16.67 ms: 8 ms is nearer frame 0, 9 ms frame 1.
        assert_eq!((frame_of(8), frame_of(9)), (0, 1));
        assert_eq!(frame_of(25), 2, "25 ms is 1.5 frames, a half rounded up");
        assert_eq!(frame_of(1_000), 60);
        assert_eq!(frame_of(u32::MAX), 257_698_038, "no overflow");
    }

    /// The row's proof: each phoneme's shape starts at its start's frame and stops at its end's, scaled by the
    /// envelope; a gap and the time around the timings say nothing, and the envelope is kept.
    #[test]
    fn each_phoneme_lands_at_its_frame() {
        let text =
            [phoneme("sil", 0, 50), phoneme("HH", 50, 90), phoneme("AY1", 90, 300), phoneme("M", 400, 450)];
        let timings = PhonemeTimings::from_document(&document("en", &text.join("\n"))).unwrap();
        let table = committed("en");
        // Half a second: 31 frames.
        let sound = open_sound(12_000).with_phonemes(&timings, &table).unwrap();
        let curve = sound.mouth.unwrap();
        assert_eq!(curve.frames.len(), 31);
        let shape_at = |frame: usize| curve.frames[frame].visemes;
        // 50 ms is frame 3, 90 ms frame 5 (5.4), 300 ms frame 18, 400 ms frame 24, 450 ms frame 27.
        for frame in 0..31 {
            let expected = match frame {
                3..=4 => one(AA, 100),
                5..=17 => two(AA, 150, IH, 105),
                _ => SHUT,
            };
            assert_eq!(shape_at(frame), expected, "frame {frame}");
            assert_eq!(curve.frames[frame].open, FULL, "frame {frame}: the envelope is the analysis'");
        }
        for phoneme in &timings.phonemes {
            let at = frame_of(phoneme.from_ms);
            let shape = table.shape(&phoneme.phoneme).unwrap();
            assert_eq!(shape_at(at), shape, "{phoneme:?} at frame {at}");
            if at > 0 && shape != SHUT {
                assert_ne!(shape_at(at - 1), shape, "{phoneme:?} starts at frame {at}, not before");
            }
        }
    }

    #[test]
    fn a_shape_takes_its_share_of_the_envelope() {
        assert_eq!(shared(FULL, FULL), FULL);
        assert_eq!(shared(0, FULL), 0);
        assert_eq!(shared(128, 128), 64);
        assert_eq!(shared(200, 105), 82, "82.35 rounds down");
        assert_eq!(shared(1, 128), 1, "0.502 rounds up");
        let timings = PhonemeTimings::from_document(&document("ja", &phoneme("a", 0, 500))).unwrap();
        let mut sound = open_sound(12_000);
        sound.mouth.as_mut().unwrap().frames[10].open = 100;
        let curve = sound.with_phonemes(&timings, &committed("ja")).unwrap().mouth.unwrap();
        assert_eq!(curve.frames[10].visemes, [100, 0, 0, 0, 0]);
        assert_eq!(curve.frames[30].visemes, SHUT, "the frame past the end is past the phoneme's");
    }

    #[test]
    fn timings_that_cant_be_said_are_refused_by_field() {
        let refused = |locale: &str, phonemes: &[String]| {
            PhonemeTimings::from_document(&document(locale, &phonemes.join("\n"))).unwrap_err().to_string()
        };
        for (locale, phonemes, why) in [
            ("en", vec![phoneme("AA", 10, 10)], "phonemes[0] (`AA`) is from 10 ms to 10 ms"),
            (
                "en",
                vec![phoneme("AA", 0, 100), phoneme("B", 90, 120)],
                "phonemes[1] (`B`) starts at 90 ms, before",
            ),
            ("en", vec![phoneme("A A", 0, 100)], "phonemes[0]'s phoneme \"A A\""),
            ("en", vec![phoneme("", 0, 100)], "phonemes[0]'s phoneme \"\""),
            ("en_US", vec![phoneme("AA", 0, 100)], "`locale`"),
            ("en", vec![], "0 phonemes"),
        ] {
            let error = refused(locale, &phonemes);
            assert!(error.contains(why), "{phonemes:?}: {error}");
        }
        let unknown = PhonemeTimings::from_document(&document(
            "en",
            "(phoneme: \"AA\", from_ms: 0, to_ms: 9, stress: 1)",
        ));
        assert!(unknown.unwrap_err().to_string().contains("stress"), "unknown fields are refused");

        let table = committed("en");
        let said = |text: &str, table: &VisemeTable| {
            let timings = PhonemeTimings::from_document(text).unwrap();
            open_sound(12_000).with_phonemes(&timings, table).unwrap_err().to_string()
        };
        let past = said(&document("en", &phoneme("AA", 400, 501)), &table);
        assert!(past.contains("`phonemes[0]` ends at 501 ms, past the sound's end at 500 ms"), "{past}");
        let typo =
            said(&document("en", &[phoneme("AA", 0, 100), phoneme("QQ", 100, 200)].join("\n")), &table);
        assert!(typo.contains("`phonemes[1]` is `QQ`, which the en viseme table hasn't"), "{typo}");
        let other = said(&document("ja", &phoneme("a", 0, 100)), &table);
        assert!(other.contains("in ja, and the viseme table is en's"), "{other}");
        let mut silent = open_sound(12_000);
        silent.mouth = None;
        let timings = PhonemeTimings::from_document(&document("en", &phoneme("AA", 0, 100))).unwrap();
        assert!(matches!(silent.with_phonemes(&timings, &table), Err(PhonemeError::NoMouth)));
    }

    /// The committed sidecars read, in their folder's language, and each has a master beside it.
    #[test]
    fn the_committed_sidecars_read() {
        let voices = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/vo");
        let mut read = 0;
        for language in ["en", "ja"] {
            for entry in fs::read_dir(voices.join(language)).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                let Some(key) = name.strip_suffix(PHONEMES_SUFFIX) else { continue };
                let timings = PhonemeTimings::from_document(&fs::read_to_string(&path).unwrap())
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                assert_eq!(timings.locale, language, "{}", path.display());
                assert!(path.with_file_name(format!("{key}.wav")).exists(), "{}", path.display());
                read += 1;
            }
        }
        assert!(read >= 2, "the generated lines' sidecars");
    }
}
