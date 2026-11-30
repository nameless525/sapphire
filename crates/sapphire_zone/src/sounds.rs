//! A zone's ambience (M6 U7): the sounds its places make on their own, as presentation alone.
//!
//! Three kinds, each naming one of the content's cues by its sidecar's ID, and each, if it says so, heard only within
//! a window of the day's hours:
//!
//! - an **emitter** is a looped cue at a point, its own height and all (a fountain's basin, a lantern's hum): it
//!   plays where it stands, by its cue's attenuation, and only while the listener is within its cue's reach;
//! - a **bed** is a looped cue over a [`ZoneShape`] (a street's murmur, a field's insects), heard all round the
//!   listener at its full level inside the shape and faded out over `edge` metres past it;
//! - a **scatterer** draws one-shots (a bird, a creak, a drip) at seeded places inside a [`ZoneShape`], one about
//!   every `every` seconds of the world's clock, each interval moved by up to `jitter` of it.
//!
//! ```ron
//! sounds: Some((
//!     emitters: [(name: "fountain", position: (2.0, 0.6, -4.0), cue: "4a1c2f0e-0b6d-4d43-9a57-3c41e6a8b201")],
//!     beds: [(name: "square", position: (0.0, 4.0, 0.0), shape: Box(half_extents: (30.0, 4.0, 30.0)), edge: 8.0, cue: "…")],
//!     scatterers: [(name: "birds", position: (0.0, 6.0, 0.0), shape: Sphere(radius: 20.0), every: 6.0, cue: "…", hours: Some((from: 5.0, to: 19.5)))],
//! )),
//! ```
//!
//! What a sound does with the hour, the ground's wetness and the weather is its cue's: the stage sets the frame's
//! parameters from them each frame (`sapphire_audio`'s `HOUR`, `WETNESS`, `PRECIPITATION` and the rest), and a cue's
//! curves and blends read them, so a bed of insects goes quiet in the rain by its own volume curve. A window of
//! hours only says when a sound is there at all.
//!
//! **Checked by field:** names unique in each list, at most [`MAX_SOUND_EMITTERS`], [`MAX_BEDS`] and
//! [`MAX_SCATTERERS`], positions in range, shapes the world can measure, an edge, an interval and a jitter in range,
//! and an hour window that opens and shuts; the cook refuses a cue that isn't one, an emitter's or a bed's that
//! doesn't loop and a scatterer's that does (`sapphire_pipeline`'s zone cook, which knows the tree's kinds). The cooked lists are read back by the same rules ([`Zone::read`](crate::Zone)).
//!
//! **Presentation only:** they cook into [`ZonePresentation::sounds`](crate::ZonePresentation), by ascending ID in
//! each list, which no digest reads, so giving a zone sounds moves no replay. The cues aren't the zone's references:
//! sounds and cues pack with the audio (`audio.spack`), and an app that plays sound loads them.

use bevy_reflect::Reflect;
use sapphire_core::Name;
use sapphire_serialize::AssetId;
use serde::{Deserialize, Serialize};

use crate::cooked::{ArchivedZonePresentation, check_ids};
use crate::document::{ZoneError, check_distinct, check_names, check_position};
use crate::shape::ZoneShape;

/// The most emitters a zone may place.
pub const MAX_SOUND_EMITTERS: usize = 64;
/// The most beds a zone may lay.
pub const MAX_BEDS: usize = 16;
/// The most scatterers a zone may place.
pub const MAX_SCATTERERS: usize = 32;
/// The widest a bed's edge may be, in metres.
pub const MAX_EDGE: f32 = 100.0;
/// The shortest a scatterer's interval may be, in seconds: ten sounds a second is a bed's work.
pub const MIN_EVERY: f32 = 0.1;
/// The longest a scatterer's interval may be, in seconds: an hour.
pub const MAX_EVERY: f32 = 3_600.0;
/// The share of its interval a scatterer moves each sound by when its document gives none.
pub const DEFAULT_JITTER: f32 = 0.5;

/// A zone's ambience (see the [module docs](self)), as its document writes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ZoneSounds {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub emitters: Vec<SoundEmitter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beds: Vec<SoundBed>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scatterers: Vec<SoundScatterer>,
}

impl ZoneSounds {
    /// Each cue it names, by its field (`sounds.beds[0].cue`), and whether it must loop: an emitter's and a bed's
    /// do, a scatterer's doesn't. What a cook holds the cues to.
    pub fn named_cues(&self) -> impl Iterator<Item = (String, AssetId, bool)> + '_ {
        let emitters = (self.emitters.iter().enumerate())
            .map(|(index, emitter)| (format!("sounds.emitters[{index}].cue"), emitter.cue, true));
        let beds = (self.beds.iter().enumerate())
            .map(|(index, bed)| (format!("sounds.beds[{index}].cue"), bed.cue, true));
        let scatterers = (self.scatterers.iter().enumerate())
            .map(|(index, scatterer)| (format!("sounds.scatterers[{index}].cue"), scatterer.cue, false));
        emitters.chain(beds).chain(scatterers)
    }
}

/// A window of the day's hours, `from` up to `to`, each from 0 to 24: one that wraps past midnight (`from: 20.0, to:
/// 4.0`) holds the night. The same plain value in the document and in the cooked zone.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
#[rkyv(derive(Debug))]
pub struct Hours {
    pub from: f32,
    pub to: f32,
}

impl Hours {
    /// Whether `hour` falls in it: from `from`, up to but not at `to`.
    #[must_use]
    pub fn holds(self, hour: f32) -> bool {
        if self.from < self.to {
            self.from <= hour && hour < self.to
        } else {
            hour >= self.from || hour < self.to
        }
    }

    /// Whether it's one a sound may have, or what's wrong with it: both ends from 0 up to 24, and apart.
    pub fn check(self) -> Result<(), String> {
        let good = |hour: f32| hour.is_finite() && (0.0..24.0).contains(&hour);
        if !good(self.from) || !good(self.to) {
            return Err(format!("hours {} to {} aren't each from 0 up to 24", self.from, self.to));
        }
        if self.from == self.to {
            return Err(format!(
                "from {} to {} is no window: leave `hours` out for a sound heard all day",
                self.from, self.to
            ));
        }
        Ok(())
    }
}

impl ArchivedHours {
    #[must_use]
    pub fn to_native(&self) -> Hours {
        Hours { from: self.from.to_native(), to: self.to.to_native() }
    }
}

/// A looped cue at a point (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct SoundEmitter {
    /// Unique among the zone's emitters: its identity.
    pub name: String,
    /// Where it sounds from, in metres: its own height, not an actor's middle.
    pub position: [f32; 3],
    /// A looped cue, by its sidecar's ID.
    pub cue: AssetId,
    /// When it's there; all day if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<Hours>,
}

/// A looped cue over a place (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct SoundBed {
    /// Unique among the zone's beds: its identity.
    pub name: String,
    /// Its shape's centre, in metres.
    pub position: [f32; 3],
    pub shape: ZoneShape,
    /// Metres past its shape it fades out over, 0 (a hard edge) to [`MAX_EDGE`].
    pub edge: f32,
    /// A looped cue, by its sidecar's ID.
    pub cue: AssetId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<Hours>,
}

/// One-shots at seeded places and times (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct SoundScatterer {
    /// Unique among the zone's scatterers: its identity, and with `seed`, where and when its sounds fall.
    pub name: String,
    /// Its shape's centre, in metres.
    pub position: [f32; 3],
    /// Where its sounds fall.
    pub shape: ZoneShape,
    /// About how many seconds of the world's clock come between its sounds, [`MIN_EVERY`] to [`MAX_EVERY`].
    pub every: f32,
    /// The share of `every` each sound moves by, earlier or later, 0 (a clock's tick) to 1.
    #[serde(default = "default_jitter", skip_serializing_if = "is_default_jitter")]
    pub jitter: f32,
    /// Another draw of places and times for the same name.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seed: u32,
    /// A one-shot cue, by its sidecar's ID.
    pub cue: AssetId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<Hours>,
}

fn default_jitter() -> f32 {
    DEFAULT_JITTER
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_default_jitter(value: &f32) -> bool {
    *value == DEFAULT_JITTER
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// A zone's ambience, cooked: each list by ascending ID. Empty for a zone with none.
#[derive(Clone, Debug, Default, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedZoneSounds {
    pub emitters: Vec<CookedSoundEmitter>,
    pub beds: Vec<CookedSoundBed>,
    pub scatterers: Vec<CookedSoundScatterer>,
}

impl CookedZoneSounds {
    /// Whether it holds no sound.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.emitters.is_empty() && self.beds.is_empty() && self.scatterers.is_empty()
    }

    /// Every cue it names, sorted, without repeats: what an app that plays it loads.
    #[must_use]
    pub fn cues(&self) -> Vec<AssetId> {
        let emitters = self.emitters.iter().map(|emitter| emitter.cue);
        let beds = self.beds.iter().map(|bed| bed.cue);
        let mut cues: Vec<AssetId> =
            emitters.chain(beds).chain(self.scatterers.iter().map(|scatterer| scatterer.cue)).collect();
        cues.sort_unstable();
        cues.dedup();
        cues
    }
}

impl ArchivedCookedZoneSounds {
    /// The lists, out of the archive.
    #[must_use]
    pub fn to_native(&self) -> CookedZoneSounds {
        rkyv::deserialize::<CookedZoneSounds, rkyv::rancor::Error>(self)
            .expect("plain lists of plain values always deserialize")
    }
}

/// An emitter, cooked: see [`SoundEmitter`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedSoundEmitter {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    pub position: [f32; 3],
    pub cue: AssetId,
    pub hours: Option<Hours>,
}

/// A bed, cooked: see [`SoundBed`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedSoundBed {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    pub position: [f32; 3],
    pub shape: ZoneShape,
    pub edge: f32,
    pub cue: AssetId,
    pub hours: Option<Hours>,
}

/// A scatterer, cooked: see [`SoundScatterer`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedSoundScatterer {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    pub position: [f32; 3],
    pub shape: ZoneShape,
    pub every: f32,
    pub jitter: f32,
    /// What its draws start from: its name's hash and its document's `seed` together.
    pub seed: u64,
    pub cue: AssetId,
    pub hours: Option<Hours>,
}

/// A scatterer's draws' seed, from its name's hash and its document's `seed`.
fn seed_of(id: u64, seed: u32) -> u64 {
    id ^ u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// Whether a document's ambience is some a cook can take, naming the field of what isn't.
pub(crate) fn check(sounds: &ZoneSounds) -> Result<(), ZoneError> {
    check_counts(sounds.emitters.len(), sounds.beds.len(), sounds.scatterers.len())?;
    check_names("sounds.emitters", sounds.emitters.iter().map(|emitter| emitter.name.as_str()))?;
    check_names("sounds.beds", sounds.beds.iter().map(|bed| bed.name.as_str()))?;
    check_names("sounds.scatterers", sounds.scatterers.iter().map(|scatterer| scatterer.name.as_str()))?;
    let invalid = |list: &str, index: usize, name: &str| {
        let field = format!("sounds.{list}[{index}].{name}");
        move |problem: String| ZoneError::invalid(field, problem)
    };
    for (index, emitter) in sounds.emitters.iter().enumerate() {
        check_position(emitter.position).map_err(invalid("emitters", index, "position"))?;
        check_hours(emitter.hours).map_err(invalid("emitters", index, "hours"))?;
    }
    for (index, bed) in sounds.beds.iter().enumerate() {
        check_position(bed.position).map_err(invalid("beds", index, "position"))?;
        bed.shape.check().map_err(invalid("beds", index, "shape"))?;
        check_edge(bed.edge).map_err(invalid("beds", index, "edge"))?;
        check_hours(bed.hours).map_err(invalid("beds", index, "hours"))?;
    }
    for (index, scatterer) in sounds.scatterers.iter().enumerate() {
        check_position(scatterer.position).map_err(invalid("scatterers", index, "position"))?;
        scatterer.shape.check().map_err(invalid("scatterers", index, "shape"))?;
        check_every(scatterer.every).map_err(invalid("scatterers", index, "every"))?;
        check_jitter(scatterer.jitter).map_err(invalid("scatterers", index, "jitter"))?;
        check_hours(scatterer.hours).map_err(invalid("scatterers", index, "hours"))?;
    }
    Ok(())
}

fn check_counts(emitters: usize, beds: usize, scatterers: usize) -> Result<(), ZoneError> {
    for (list, count, most) in [
        ("emitters", emitters, MAX_SOUND_EMITTERS),
        ("beds", beds, MAX_BEDS),
        ("scatterers", scatterers, MAX_SCATTERERS),
    ] {
        if count > most {
            let problem = format!("{count} {list} is more than the {most} a zone may hold");
            return Err(ZoneError::invalid(format!("sounds.{list}"), problem));
        }
    }
    Ok(())
}

fn check_hours(hours: Option<Hours>) -> Result<(), String> {
    hours.map_or(Ok(()), Hours::check)
}

fn check_edge(edge: f32) -> Result<(), String> {
    if edge.is_finite() && (0.0..=MAX_EDGE).contains(&edge) {
        Ok(())
    } else {
        Err(format!("{edge} m isn't from 0 to {MAX_EDGE} m"))
    }
}

fn check_every(every: f32) -> Result<(), String> {
    if every.is_finite() && (MIN_EVERY..=MAX_EVERY).contains(&every) {
        Ok(())
    } else {
        Err(format!("{every} s isn't from {MIN_EVERY} to {MAX_EVERY} s"))
    }
}

fn check_jitter(jitter: f32) -> Result<(), String> {
    if jitter.is_finite() && (0.0..=1.0).contains(&jitter) {
        Ok(())
    } else {
        Err(format!("{jitter} isn't from 0 to 1"))
    }
}

/// A checked document's ambience, cooked, each list by ascending ID.
pub(crate) fn cook(sounds: Option<&ZoneSounds>) -> Result<CookedZoneSounds, ZoneError> {
    let Some(sounds) = sounds else { return Ok(CookedZoneSounds::default()) };
    check(sounds)?;
    let id = |name: &str| Name::new(name).as_u64();
    let mut emitters: Vec<CookedSoundEmitter> = (sounds.emitters.iter())
        .map(|emitter| CookedSoundEmitter {
            id: id(&emitter.name),
            name: emitter.name.clone(),
            position: emitter.position,
            cue: emitter.cue,
            hours: emitter.hours,
        })
        .collect();
    let mut beds: Vec<CookedSoundBed> = (sounds.beds.iter())
        .map(|bed| CookedSoundBed {
            id: id(&bed.name),
            name: bed.name.clone(),
            position: bed.position,
            shape: bed.shape,
            edge: bed.edge,
            cue: bed.cue,
            hours: bed.hours,
        })
        .collect();
    let mut scatterers: Vec<CookedSoundScatterer> = (sounds.scatterers.iter())
        .map(|scatterer| CookedSoundScatterer {
            id: id(&scatterer.name),
            name: scatterer.name.clone(),
            position: scatterer.position,
            shape: scatterer.shape,
            every: scatterer.every,
            jitter: scatterer.jitter,
            seed: seed_of(id(&scatterer.name), scatterer.seed),
            cue: scatterer.cue,
            hours: scatterer.hours,
        })
        .collect();
    emitters.sort_unstable_by_key(|emitter| emitter.id);
    beds.sort_unstable_by_key(|bed| bed.id);
    scatterers.sort_unstable_by_key(|scatterer| scatterer.id);
    check_distinct("sounds.emitters", &emitters, |emitter| (emitter.id, &emitter.name))?;
    check_distinct("sounds.beds", &beds, |bed| (bed.id, &bed.name))?;
    check_distinct("sounds.scatterers", &scatterers, |scatterer| (scatterer.id, &scatterer.name))?;
    Ok(CookedZoneSounds { emitters, beds, scatterers })
}

/// Whether a cooked zone's ambience is one a cook would write, whatever wrote it.
pub(crate) fn validate(presentation: &ArchivedZonePresentation) -> Result<(), ZoneError> {
    let sounds = &presentation.sounds;
    check_counts(sounds.emitters.len(), sounds.beds.len(), sounds.scatterers.len())?;
    let named = |list: &str, name: &str| {
        let field = format!("sounds.{list} `{name}`");
        move |problem: String| ZoneError::invalid(field.clone(), problem)
    };
    let hours = |hours: &rkyv::option::ArchivedOption<ArchivedHours>| {
        hours.as_ref().map_or(Ok(()), |hours| hours.to_native().check())
    };
    check_ids(
        "sounds.emitters",
        sounds.emitters.iter().map(|entry| (entry.id.to_native(), entry.name.as_str())),
    )?;
    for emitter in sounds.emitters.iter() {
        let invalid = named("emitters", emitter.name.as_str());
        check_position(emitter.position.each_ref().map(|v| v.to_native())).map_err(&invalid)?;
        hours(&emitter.hours).map_err(&invalid)?;
    }
    check_ids("sounds.beds", sounds.beds.iter().map(|entry| (entry.id.to_native(), entry.name.as_str())))?;
    for bed in sounds.beds.iter() {
        let invalid = named("beds", bed.name.as_str());
        check_position(bed.position.each_ref().map(|v| v.to_native())).map_err(&invalid)?;
        bed.shape.to_native().check().map_err(&invalid)?;
        check_edge(bed.edge.to_native()).map_err(&invalid)?;
        hours(&bed.hours).map_err(&invalid)?;
    }
    let scatterers = sounds.scatterers.iter().map(|entry| (entry.id.to_native(), entry.name.as_str()));
    check_ids("sounds.scatterers", scatterers)?;
    for scatterer in sounds.scatterers.iter() {
        let invalid = named("scatterers", scatterer.name.as_str());
        check_position(scatterer.position.each_ref().map(|v| v.to_native())).map_err(&invalid)?;
        scatterer.shape.to_native().check().map_err(&invalid)?;
        check_every(scatterer.every.to_native()).map_err(&invalid)?;
        check_jitter(scatterer.jitter.to_native()).map_err(&invalid)?;
        hours(&scatterer.hours).map_err(&invalid)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ZoneDocument;

    const CUE: &str = "4a1c2f0e-0b6d-4d43-9a57-3c41e6a8b201";

    fn document(sounds: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), sounds: Some(({sounds}))))"#
        ))
    }

    fn emitter(more: &str) -> String {
        format!(r#"emitters: [(name: "fountain", position: (2.0, 0.6, -4.0), cue: "{CUE}"{more})]"#)
    }

    fn bed(more: &str) -> String {
        format!(
            r#"beds: [(name: "square", position: (0.0, 4.0, 0.0), shape: Box(half_extents: (30.0, 4.0, 30.0)), edge: 8.0, cue: "{CUE}"{more})]"#
        )
    }

    fn scatterer(more: &str) -> String {
        format!(
            r#"scatterers: [(name: "birds", position: (0.0, 6.0, 0.0), shape: Sphere(radius: 20.0), every: 6.0, cue: "{CUE}"{more})]"#
        )
    }

    #[test]
    fn hours_hold_their_window_and_wrap_past_midnight() {
        let day = Hours { from: 6.0, to: 19.5 };
        assert!(day.holds(6.0) && day.holds(12.0) && !day.holds(19.5) && !day.holds(3.0));
        let night = Hours { from: 20.0, to: 4.0 };
        assert!(
            night.holds(23.0)
                && night.holds(0.0)
                && night.holds(3.9)
                && !night.holds(4.0)
                && !night.holds(12.0)
        );
        assert!(Hours { from: 5.0, to: 5.0 }.check().is_err(), "no window");
        assert!(Hours { from: 0.0, to: 24.0 }.check().is_err(), "24 is the next day's 0");
    }

    #[test]
    fn sounds_take_their_defaults_and_write_only_what_they_set() {
        let read =
            document(&format!("{}, {}, {}", emitter(""), bed(""), scatterer(""))).expect("a good document");
        let sounds = read.sounds.as_ref().expect("sounds");
        assert_eq!((sounds.scatterers[0].jitter, sounds.scatterers[0].seed), (DEFAULT_JITTER, 0));
        assert_eq!(sounds.emitters[0].hours, None);
        let text = sapphire_serialize::to_ron(&read).expect("writes");
        assert!(!text.contains("jitter") && !text.contains("seed") && !text.contains("hours"), "{text}");
        assert_eq!(ZoneDocument::from_ron(&text).expect("reads back"), read);
        let none = document("").expect("no sounds in it");
        assert_eq!(none.sounds, Some(ZoneSounds::default()));
        let plain = ZoneDocument::from_ron(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0)))"#,
        )
        .expect("a zone");
        assert!(!sapphire_serialize::to_ron(&plain).expect("writes").contains("sounds"));
    }

    /// Every refusal names its field, in the document's check (which the cook and `check` run too).
    #[test]
    fn a_bad_sound_is_refused_by_its_field() {
        let cases = [
            (emitter("").replace("(2.0, 0.6, -4.0)", "(2.0, NaN, -4.0)"), "sounds.emitters[0].position", ""),
            (emitter(", hours: Some((from: 6.0, to: 6.0))"), "sounds.emitters[0].hours", "no window"),
            (emitter(", hours: Some((from: 6.0, to: 25.0))"), "sounds.emitters[0].hours", "up to 24"),
            (bed("").replace("edge: 8.0", "edge: 101.0"), "sounds.beds[0].edge", "from 0 to 100"),
            (bed("").replace("edge: 8.0", "edge: -1.0"), "sounds.beds[0].edge", ""),
            (bed("").replace("30.0, 4.0, 30.0", "30.0, 0.0, 30.0"), "sounds.beds[0].shape", "extents"),
            (scatterer("").replace("every: 6.0", "every: 0.01"), "sounds.scatterers[0].every", "from 0.1"),
            (scatterer(", jitter: 1.5"), "sounds.scatterers[0].jitter", "from 0 to 1"),
            (scatterer("").replace("radius: 20.0", "radius: inf"), "sounds.scatterers[0].shape", ""),
            (
                emitter("").replace(r#"(name: "fountain""#, r#"(name: "a", position: (0.0, 0.0, 0.0), cue: "4a1c2f0e-0b6d-4d43-9a57-3c41e6a8b201"), (name: "a""#),
                "sounds.emitters[1].name",
                "earlier",
            ),
        ];
        for (sounds, field, says) in cases {
            let message = document(&sounds).expect_err(field).to_string();
            assert!(
                message.contains(field) && message.contains(says),
                "`{message}` must name `{field}` ({says})"
            );
        }
        let message = document(&emitter(", volume: 1.0")).expect_err("unknown").to_string();
        assert!(message.contains("volume"), "{message}");
        let crowded: Vec<String> = (0..=MAX_BEDS)
            .map(|index| {
                format!(r#"(name: "bed_{index}", position: (0.0, 0.0, 0.0), shape: Sphere(radius: 1.0), edge: 1.0, cue: "{CUE}")"#)
            })
            .collect();
        assert!(document(&format!("beds: [{}]", crowded[..MAX_BEDS].join(", "))).is_ok(), "sixteen fit");
        let message =
            document(&format!("beds: [{}]", crowded.join(", "))).expect_err("seventeen").to_string();
        assert!(message.contains("`sounds.beds`") && message.contains("more than the 16"), "{message}");
    }

    /// The cook writes each list by ascending ID as placed, the scatterer's seed from its name and its `seed`.
    #[test]
    fn sounds_cook_by_ascending_id_as_placed() {
        let read = document(&format!(
            "{}, {}, {}",
            emitter(""),
            bed(", hours: Some((from: 20.0, to: 4.0))"),
            scatterer("")
        ))
        .expect("a good document");
        let mut sounds = read.sounds.clone().expect("sounds");
        sounds.emitters.push(SoundEmitter { name: "lantern".into(), ..sounds.emitters[0].clone() });
        let cooked = cook(Some(&sounds)).expect("cooks");
        assert!(cooked.emitters.windows(2).all(|pair| pair[0].id < pair[1].id), "by ascending ID");
        assert_eq!(cooked.beds[0].hours, Some(Hours { from: 20.0, to: 4.0 }));
        assert_eq!(cooked.beds[0].shape, ZoneShape::Box { half_extents: [30.0, 4.0, 30.0], yaw: 0.0 });
        let reseeded = SoundScatterer { seed: 7, ..sounds.scatterers[0].clone() };
        let other =
            cook(Some(&ZoneSounds { scatterers: vec![reseeded], ..ZoneSounds::default() })).expect("cooks");
        assert_ne!(other.scatterers[0].seed, cooked.scatterers[0].seed, "another seed, another draw");
        assert_eq!(cooked.cues(), vec![AssetId::from_text(CUE)], "one cue, named once");
        assert_eq!(cook(None).expect("none"), CookedZoneSounds::default());
    }
}
