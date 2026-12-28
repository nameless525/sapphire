//! A zone's ambient life (M6 V9): the motes that fill its air about the eye, pollen in a meadow's sun, fireflies
//! over water at dusk, dust in a cave's light, embers by a shrine, as presentation alone.
//!
//! **An ambience** is a document of its own, `<name>.ambience.ron` (`content/ambience/`), which cooks to
//! `.sambience` ([`AMBIENCE_EXTENSION`], an asset of its own kind): a kind of mote, by the name of a stateless
//! effect in the world's library (one whose emitters say `sim: Stateless` and wrap about the eye), and the terms
//! of its placement: how many motes it wants at most, the hours it plays in, the falling weathers it shuns and how
//! near a volume naming it the eye must come. The effect is the mote's look, which the effects pane edits; the
//! ambience is where and when it plays.
//!
//! ```ron
//! (
//!     type: "sapphire::zone::Ambience",
//!     version: 1,
//!     data: (
//!         effect: "fireflies",
//!         motes: 300,
//!         hours: Some((from: 19.5, to: 5.0)),
//!         shuns: [Rain, Snow, Hail],
//!         reach: 12.0,
//!     ),
//! )
//! ```
//!
//! **Named by a zone:** a zone document's `ambience` names its own by its sidecar's ID, and each atmosphere volume
//! may name one (`AtmosphereVolume::ambience`), which plays while the eye is within its `reach` of the volume (a
//! cave's dust inside the cave, a lake's fireflies as the eye comes near the lake). The cook reads each one the
//! zone names, checks it and holds its terms in the zone's presentation ([`CookedZoneAmbience`]), as it holds a
//! volume's look, so a zone on stage needs no further load; the zone's key holds each document's bytes, so a save to
//! a preset recooks every zone that names it. The world plays at most three kinds at once, the nearest and most
//! specific first, within the tier's motes (`sapphire_world::ambience`).
//!
//! **Presentation only:** the ambience cooks into [`ZonePresentation::ambience`](crate::ZonePresentation), which no
//! digest reads, so naming one moves no replay.

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::cooked::{self, AlignedVec};
use sapphire_serialize::{AssetId, DocumentError};
use serde::{Deserialize, Serialize};

use crate::cooked::ArchivedZonePresentation;
use crate::document::{ZoneError, check_name};
use crate::sounds::Hours;

/// Conventional file extension for cooked ambiences.
pub const AMBIENCE_EXTENSION: &str = "sambience";

/// The most motes an ambience may want: more than any tier draws (`QualityTier::ambient_motes`).
pub const MAX_MOTES: u32 = 4096;

/// The farthest a volume naming an ambience may lie from the eye and still play it, in metres.
pub const MAX_REACH: f32 = 256.0;

/// The most ambiences one zone may name, its own and its volumes' together.
pub const MAX_KINDS: usize = 16;

/// A falling weather an ambience may shun: the weather state's precipitation kinds (`sapphire_look`'s
/// `PrecipitationKind`), named here so a zone's documents read without the look's crate.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
pub enum Falling {
    Rain,
    Snow,
    Hail,
    Dust,
}

impl Falling {
    /// Every kind, in order.
    pub const ALL: [Self; 4] = [Self::Rain, Self::Snow, Self::Hail, Self::Dust];
}

/// An ambience: see the [module docs](self). The document and the cooked asset are the same terms.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    TypePath,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
#[rkyv(derive(Debug))]
pub struct Ambience {
    /// The mote, by the name of a stateless effect in the world's library: its look and its box about the eye.
    pub effect: String,
    /// The most motes it draws: whole copies of the effect, each its emitters' slots, as many as fit in this and in
    /// what the tier has left after the kinds ranked before it. 1 to [`MAX_MOTES`].
    pub motes: u32,
    /// The hours it plays in; all day when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<Hours>,
    /// The falling weathers it stops in, while any of them falls: fireflies shun the rain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shuns: Vec<Falling>,
    /// How near the eye a volume naming it must come for it to play, in metres from the volume's shape: 0, inside
    /// alone. Up to [`MAX_REACH`]. A zone's own ambience plays wherever the eye is.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reach: f32,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

impl Versioned for Ambience {
    /// 1: M6 V9.
    const VERSION: u32 = 1;
}

impl Ambience {
    /// Reads a document and checks it.
    pub fn parse(text: &str) -> Result<Self, ZoneError> {
        let document: Self = sapphire_serialize::from_ron(text)
            .map_err(|error: DocumentError| ZoneError::from(Box::new(error)))?;
        document.check()?;
        Ok(document)
    }

    /// Whether it's one a zone can play, naming the field of what isn't: an effect's name, 1 to [`MAX_MOTES`] motes,
    /// hours that are a window, each shunned weather once, and a reach from 0 to [`MAX_REACH`] metres.
    pub fn check(&self) -> Result<(), ZoneError> {
        check_name(&self.effect).map_err(|problem| ZoneError::invalid("effect", problem))?;
        if !(1..=MAX_MOTES).contains(&self.motes) {
            let problem = format!("{} motes isn't from 1 to {MAX_MOTES}", self.motes);
            return Err(ZoneError::invalid("motes", problem));
        }
        self.hours.map_or(Ok(()), Hours::check).map_err(|problem| {
            ZoneError::invalid("hours", problem.replace("for a sound heard all day", "for motes all day"))
        })?;
        for (index, falling) in self.shuns.iter().enumerate() {
            if self.shuns[..index].contains(falling) {
                return Err(ZoneError::invalid(
                    format!("shuns[{index}]"),
                    format!("{falling:?} is named twice"),
                ));
            }
        }
        if !(self.reach.is_finite() && (0.0..=MAX_REACH).contains(&self.reach)) {
            let problem = format!("{} m isn't from 0 to {MAX_REACH} m", self.reach);
            return Err(ZoneError::invalid("reach", problem));
        }
        Ok(())
    }

    /// Whether it plays at `hour` with `falling` falling.
    #[must_use]
    pub fn plays(&self, hour: f32, falling: impl Fn(Falling) -> bool) -> bool {
        self.hours.is_none_or(|hours| hours.holds(hour))
            && !self.shuns.iter().any(|&shunned| falling(shunned))
    }

    /// Writes it: the same bytes for the same ambience, every time.
    pub fn to_cooked(&self) -> Result<AlignedVec, ZoneError> {
        Ok(cooked::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, whose start must be 16-byte aligned, checking the envelope, the archive and its
    /// terms ([`Self::check`]).
    pub fn read(bytes: &[u8]) -> Result<&ArchivedAmbience, ZoneError> {
        let archived = cooked::access::<Self>(bytes)?;
        archived.to_native().check()?;
        Ok(archived)
    }
}

impl ArchivedAmbience {
    /// It, out of the archive.
    #[must_use]
    pub fn to_native(&self) -> Ambience {
        Ambience {
            effect: self.effect.as_str().to_owned(),
            motes: self.motes.to_native(),
            hours: self.hours.as_ref().map(crate::sounds::ArchivedHours::to_native),
            shuns: self.shuns.iter().map(ArchivedFalling::to_native).collect(),
            reach: self.reach.to_native(),
        }
    }
}

impl ArchivedFalling {
    #[must_use]
    pub fn to_native(&self) -> Falling {
        match self {
            Self::Rain => Falling::Rain,
            Self::Snow => Falling::Snow,
            Self::Hail => Falling::Hail,
            Self::Dust => Falling::Dust,
        }
    }
}

/// A zone's ambience, cooked: each ambience it names once, its own and the volumes' that name one.
#[derive(Clone, Debug, Default, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedZoneAmbience {
    /// Each ambience the zone names, by its sidecar's ID, its own first and then its volumes' in their document's
    /// order, each once.
    pub kinds: Vec<CookedAmbienceKind>,
    /// Its own, in [`Self::kinds`].
    pub zone: Option<u32>,
    /// Its atmosphere volumes that name one, by ascending place in
    /// [`CookedAtmosphere::volumes`](crate::CookedAtmosphere).
    pub volumes: Vec<CookedVolumeAmbience>,
}

/// One ambience a zone names, by its sidecar's ID, with its terms as the cook read them.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedAmbienceKind {
    pub id: AssetId,
    pub ambience: Ambience,
}

/// An atmosphere volume that names an ambience.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedVolumeAmbience {
    /// Its place in [`CookedAtmosphere::volumes`](crate::CookedAtmosphere).
    pub volume: u32,
    /// Its ambience, in [`CookedZoneAmbience::kinds`].
    pub kind: u32,
}

impl CookedZoneAmbience {
    /// Whether the zone names none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }
}

impl ArchivedCookedZoneAmbience {
    /// It, out of the archive.
    #[must_use]
    pub fn to_native(&self) -> CookedZoneAmbience {
        CookedZoneAmbience {
            kinds: self
                .kinds
                .iter()
                .map(|kind| CookedAmbienceKind { id: kind.id, ambience: kind.ambience.to_native() })
                .collect(),
            zone: self.zone.as_ref().map(|zone| zone.to_native()),
            volumes: self
                .volumes
                .iter()
                .map(|named| CookedVolumeAmbience {
                    volume: named.volume.to_native(),
                    kind: named.kind.to_native(),
                })
                .collect(),
        }
    }
}

/// Every ambience a document names, its own first and then its volumes' in their order, each once, with the field
/// that first names it: the documents a cook reads, in the order [`cook`] takes them.
pub(crate) fn named(own: Option<AssetId>, volumes: &[crate::AtmosphereVolume]) -> Vec<(String, AssetId)> {
    let mut named: Vec<(String, AssetId)> = Vec::new();
    let fields =
        (own.map(|id| ("ambience".to_owned(), id)).into_iter()).chain(volumes.iter().enumerate().filter_map(
            |(index, volume)| volume.ambience.map(|id| (format!("volumes[{index}].ambience"), id)),
        ));
    for (field, id) in fields {
        if !named.iter().any(|(_, named)| *named == id) {
            named.push((field, id));
        }
    }
    named
}

/// Whether a document names no more ambiences than a zone may.
pub(crate) fn check(own: Option<AssetId>, volumes: &[crate::AtmosphereVolume]) -> Result<(), ZoneError> {
    let named = named(own, volumes);
    if named.len() > MAX_KINDS {
        let (field, _) = &named[MAX_KINDS];
        let problem = format!("it names more than the {MAX_KINDS} ambiences a zone may");
        return Err(ZoneError::invalid(field.clone(), problem));
    }
    Ok(())
}

/// A checked document's ambience, cooked with the ambiences its [`named`] gives, in that order, and its volumes as
/// `atmosphere` cooked them.
pub(crate) fn cook(
    own: Option<AssetId>,
    volumes: &[crate::AtmosphereVolume],
    read: Vec<Ambience>,
    atmosphere: &crate::CookedAtmosphere,
) -> Result<CookedZoneAmbience, ZoneError> {
    let named = named(own, volumes);
    if read.len() != named.len() {
        let problem =
            format!("the cook read {} ambiences for the {} the zone names", read.len(), named.len());
        return Err(ZoneError::invalid("ambience", problem));
    }
    for ((field, _), ambience) in named.iter().zip(&read) {
        ambience.check().map_err(|error| ZoneError::invalid(field.clone(), error.to_string()))?;
    }
    let kind_of =
        |id: AssetId| named.iter().position(|&(_, named)| named == id).expect("one it names") as u32;
    let volumes = (atmosphere.volumes.iter().zip(0..))
        .filter_map(|(cooked, place)| {
            let volume = &volumes[cooked.order as usize];
            volume.ambience.map(|id| CookedVolumeAmbience { volume: place, kind: kind_of(id) })
        })
        .collect();
    Ok(CookedZoneAmbience {
        kinds: named
            .iter()
            .zip(read)
            .map(|(&(_, id), ambience)| CookedAmbienceKind { id, ambience })
            .collect(),
        zone: own.map(kind_of),
        volumes,
    })
}

/// Whether a cooked zone's ambience is one a cook would write, whatever wrote them: at most [`MAX_KINDS`], each good
/// and named once, its own one of them, and its volumes by ascending place, each a volume the zone has.
pub(crate) fn validate(presentation: &ArchivedZonePresentation) -> Result<(), ZoneError> {
    let ambience = &presentation.ambience;
    let kinds = ambience.kinds.len();
    if kinds > MAX_KINDS {
        let problem = format!("{kinds} ambiences is more than the {MAX_KINDS} a zone may name");
        return Err(ZoneError::invalid("ambience", problem));
    }
    for (index, kind) in ambience.kinds.iter().enumerate() {
        if ambience.kinds[..index].iter().any(|earlier| earlier.id == kind.id) {
            return Err(ZoneError::invalid(
                format!("ambience.kinds[{index}]"),
                "an earlier kind has this ID",
            ));
        }
        kind.ambience
            .to_native()
            .check()
            .map_err(|error| ZoneError::invalid(format!("ambience {index}"), error.to_string()))?;
    }
    let kind_is = |kind: u32, field: &str| {
        if (kind as usize) < kinds {
            Ok(())
        } else {
            Err(ZoneError::invalid(field, format!("its ambience {kind} isn't one of the zone's {kinds}")))
        }
    };
    if let Some(zone) = ambience.zone.as_ref() {
        kind_is(zone.to_native(), "ambience")?;
    }
    let held = presentation.atmosphere.volumes.len();
    let mut previous = None;
    for named in ambience.volumes.iter() {
        let (volume, kind) = (named.volume.to_native(), named.kind.to_native());
        let field = format!("volume {volume}'s ambience");
        if volume as usize >= held || previous.is_some_and(|previous| volume <= previous) {
            let problem = format!("isn't one of the zone's {held} volumes, by ascending place");
            return Err(ZoneError::invalid(field, problem));
        }
        kind_is(kind, &field)?;
        previous = Some(volume);
    }
    let named = |index: usize| {
        ambience.zone.as_ref().is_some_and(|zone| zone.to_native() as usize == index)
            || ambience.volumes.iter().any(|named| named.kind.to_native() as usize == index)
    };
    if let Some(index) = (0..kinds).find(|&index| !named(index)) {
        return Err(ZoneError::invalid(
            format!("ambience {index}"),
            "neither the zone nor a volume names it",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
