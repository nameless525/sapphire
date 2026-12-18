//! A character's motion, cooked (`.smotion`, M5 C4): how its hair and cloth take a fight, how much of its IK
//! shows, which of its spring chains it wears as cloth, and how hard the air pushes them (M6 Y3). The document is `sapphire_anim`'s
//! `CharacterMotion` (`<name>.motion.ron`), which a playable kind names when it moves by numbers of its own;
//! this is what the cook writes from it and the stage reads back, here with every other cooked format so that
//! [`AssetKind::references`](crate::AssetKind::references) can check its bytes.
//!
//! What it says by itself is checked here ([`Motion::check`]): every number finite, each cloth sheet a
//! sheet, with each chain named once, and each wind response 0 to 1, with each chain given one once. That its
//! chains are the rig's is checked against a rig ([`Motion::check_rig`]), which only the kind that names both
//! can do. Version 1, from before the wind, reads with every response 0 ([`Motion::upgrade`]).

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::cooked::{AlignedVec, CookedError};

use crate::rig::ArchivedCharacterRig;

mod v1;

/// What a cooked character motion's file name ends with.
pub const MOTION_EXTENSION: &str = "smotion";

/// The most sheets one character wears.
pub const MAX_SHEETS: usize = 8;

/// The most chains one sheet joins.
pub const MAX_SHEET_CHAINS: usize = 32;

/// The most wind responses one character gives, and the most chains one names.
pub const MAX_WIND_ENTRIES: usize = 8;
pub const MAX_WIND_CHAINS: usize = 64;

/// The most a chain's wind response may be (`sapphire_anim`'s `MAX_WIND_RESPONSE`).
pub const MAX_WIND_RESPONSE: f32 = 1.0;

/// A character's motion, cooked. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::assets"]
pub struct Motion {
    /// How its chains take a fight's motion.
    pub springs: MotionSprings,
    /// How much of the foot placement shows, 0 to 1.
    pub feet_weight: f32,
    /// How much of the look shows, 0 to 1.
    pub look_weight: f32,
    /// The sheets of its chains it wears as cloth: none for a character whose chains are all springs.
    pub cloth: Vec<MotionSheet>,
    /// How hard the air pushes its chains (M6 Y3): none for a character whose chains keep out of it.
    pub wind: Vec<MotionWind>,
}

impl Versioned for Motion {
    /// 1: M5 C4. 2: M6 Y3, `wind`; version 1 reads with none ([`Motion::upgrade`]).
    const VERSION: u32 = 2;
}

/// `sapphire_anim`'s `SpringTuning`, cooked.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct MotionSprings {
    pub root_inertia: f32,
    pub anchor_inertia: f32,
    pub swing_limit: f32,
    pub bend_limit: f32,
}

/// One sheet of neighbouring spring chains worn as cloth: `sapphire_anim`'s `ClothSheet`, cooked.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct MotionSheet {
    /// The rig's spring chains by name, in order round or across the sheet.
    pub chains: Vec<String>,
    /// Whether the last chain is linked back to the first, as a skirt's are round the body.
    pub closed: bool,
    pub lateral_compliance: f32,
    pub bend_compliance: f32,
}

/// Chains that lean into the air by one response: `sapphire_anim`'s `WindResponse`, cooked.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct MotionWind {
    /// The rig's spring chains by name; a name the rig gives several chains names every one.
    pub chains: Vec<String>,
    /// How hard the air pushes their tails, 0 to [`MAX_WIND_RESPONSE`].
    pub response: f32,
}

impl MotionSheet {
    /// The fewest chains a sheet joins: two across, three round.
    #[must_use]
    pub const fn fewest_chains(closed: bool) -> usize {
        if closed { 3 } else { 2 }
    }
}

/// A character motion that can't be read or used.
#[derive(Debug, thiserror::Error)]
pub enum MotionError {
    #[error(transparent)]
    Cooked(#[from] CookedError),
    /// What's wrong, and where in the document: `cloth[1].chains[3]`.
    #[error("`{field}`: {problem}")]
    Invalid { field: String, problem: String },
}

fn invalid(field: impl Into<String>, problem: impl Into<String>) -> MotionError {
    MotionError::Invalid { field: field.into(), problem: problem.into() }
}

impl Motion {
    /// Writes it: the same bytes for the same motion, every time.
    pub fn to_cooked(&self) -> Result<AlignedVec, MotionError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and what it says by itself.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedMotion, MotionError> {
        let motion = sapphire_serialize::access::<Self>(bytes)?;
        let springs = rkyv::deserialize::<MotionSprings, rkyv::rancor::Error>(&motion.springs)
            .expect("checked springs deserialize");
        Self::check_fields(
            springs,
            motion.feet_weight.to_native(),
            motion.look_weight.to_native(),
            motion.cloth.iter().map(|sheet| {
                (
                    sheet.closed,
                    sheet.lateral_compliance.to_native(),
                    sheet.bend_compliance.to_native(),
                    sheet.chains.iter().map(rkyv::string::ArchivedString::as_str),
                )
            }),
            motion.wind.iter().map(|entry| {
                (entry.response.to_native(), entry.chains.iter().map(rkyv::string::ArchivedString::as_str))
            }),
        )?;
        Ok(motion)
    }

    /// Cooked motion bytes of an older version as this version's, checked by [`Self::read`]; `None` for
    /// bytes already at this version, which are left for the reader to check. Version 1 reads as a motion
    /// whose chains keep out of the air. Any other version is [`CookedError::Stale`].
    pub fn upgrade(bytes: &[u8]) -> Result<Option<AlignedVec>, MotionError> {
        let found = sapphire_serialize::cooked::schema_version::<Self>(bytes)?;
        if found == Self::VERSION {
            return Ok(None);
        }
        if found != v1::VERSION {
            return Err(CookedError::Stale { found, current: Self::VERSION }.into());
        }
        let cooked = v1::read(bytes)?.to_cooked()?;
        Self::read(&cooked)?;
        Ok(Some(cooked))
    }

    /// Checks what it says by itself, naming the field: every number finite and every compliance 0 or more,
    /// and each sheet at least [`MotionSheet::fewest_chains`] chains, none named twice in any sheet or with
    /// an empty name.
    pub fn check(&self) -> Result<(), MotionError> {
        Self::check_fields(
            self.springs,
            self.feet_weight,
            self.look_weight,
            self.cloth.iter().map(|sheet| {
                (
                    sheet.closed,
                    sheet.lateral_compliance,
                    sheet.bend_compliance,
                    sheet.chains.iter().map(String::as_str),
                )
            }),
            self.wind.iter().map(|entry| (entry.response, entry.chains.iter().map(String::as_str))),
        )
    }

    // Borrow chain names from either representation. Counts are checked before walking each table.
    fn check_fields<'a, Chains: ExactSizeIterator<Item = &'a str>>(
        springs: MotionSprings,
        feet_weight: f32,
        look_weight: f32,
        cloth: impl ExactSizeIterator<Item = (bool, f32, f32, Chains)>,
        wind: impl ExactSizeIterator<Item = (f32, Chains)>,
    ) -> Result<(), MotionError> {
        let MotionSprings { root_inertia, anchor_inertia, swing_limit, bend_limit } = springs;
        let numbers = [
            ("springs.root_inertia", root_inertia),
            ("springs.anchor_inertia", anchor_inertia),
            ("springs.swing_limit", swing_limit),
            ("springs.bend_limit", bend_limit),
            ("feet_weight", feet_weight),
            ("look_weight", look_weight),
        ];
        if let Some((field, value)) = numbers.into_iter().find(|(_, value)| !value.is_finite()) {
            return Err(invalid(field, format!("{value} isn't a number")));
        }
        if cloth.len() > MAX_SHEETS {
            return Err(invalid("cloth", format!("{} sheets, past {MAX_SHEETS}", cloth.len())));
        }
        let mut named: Vec<(&str, usize)> = Vec::new();
        for (index, (closed, lateral, bend, chains)) in cloth.enumerate() {
            for (name, value) in [("lateral_compliance", lateral), ("bend_compliance", bend)] {
                // Written so a NaN fails.
                if !(value >= 0.0 && value.is_finite()) {
                    return Err(invalid(
                        format!("cloth[{index}].{name}"),
                        format!("{value} isn't 0 or more"),
                    ));
                }
            }
            let (count, needs) = (chains.len(), MotionSheet::fewest_chains(closed));
            if count < needs {
                let shape = if closed { "a closed sheet" } else { "an open sheet" };
                return Err(invalid(
                    format!("cloth[{index}].chains"),
                    format!("{shape} joins at least {needs} chains, and this one names {count}"),
                ));
            }
            if count > MAX_SHEET_CHAINS {
                return Err(invalid(
                    format!("cloth[{index}].chains"),
                    format!("{count} chains, past {MAX_SHEET_CHAINS}"),
                ));
            }
            for (at, chain) in chains.enumerate() {
                let field = || format!("cloth[{index}].chains[{at}]");
                if chain.is_empty() {
                    return Err(invalid(field(), "a chain's name is empty"));
                }
                if let Some(&(_, first)) = named.iter().find(|(name, _)| *name == chain) {
                    return Err(invalid(
                        field(),
                        format!("{chain:?} is named twice, first by cloth[{first}]"),
                    ));
                }
                named.push((chain, index));
            }
        }
        if wind.len() > MAX_WIND_ENTRIES {
            return Err(invalid("wind", format!("{} entries, past {MAX_WIND_ENTRIES}", wind.len())));
        }
        let mut given: Vec<(&str, usize)> = Vec::new();
        for (index, (response, chains)) in wind.enumerate() {
            // Written so a NaN fails.
            if !(0.0..=MAX_WIND_RESPONSE).contains(&response) {
                return Err(invalid(
                    format!("wind[{index}].response"),
                    format!("{response} isn't 0 to {MAX_WIND_RESPONSE}"),
                ));
            }
            if !(1..=MAX_WIND_CHAINS).contains(&chains.len()) {
                return Err(invalid(
                    format!("wind[{index}].chains"),
                    format!("{} chains, where 1 to {MAX_WIND_CHAINS} are", chains.len()),
                ));
            }
            for (at, chain) in chains.enumerate() {
                let field = || format!("wind[{index}].chains[{at}]");
                if chain.is_empty() {
                    return Err(invalid(field(), "a chain's name is empty"));
                }
                if let Some(&(_, first)) = given.iter().find(|(name, _)| *name == chain) {
                    return Err(invalid(
                        field(),
                        format!("{chain:?} is given a response twice, first by wind[{first}]"),
                    ));
                }
                given.push((chain, index));
            }
        }
        Ok(())
    }

    /// Checks that every chain its sheets name is one, and only one, of `rig`'s spring chains, naming the
    /// sheet and the chain at fault. Chains of different lengths are fine: a sheet links joints at the same
    /// depth down each, as deep as the shorter of two neighbours goes.
    pub fn check_rig(&self, rig: &ArchivedCharacterRig) -> Result<(), MotionError> {
        for (index, sheet) in self.cloth.iter().enumerate() {
            for (at, chain) in sheet.chains.iter().enumerate() {
                let found = rig.springs.iter().filter(|spring| spring.name.as_str() == chain).count();
                let field = format!("cloth[{index}].chains[{at}]");
                match found {
                    0 => return Err(invalid(field, format!("the rig has no spring chain named {chain:?}"))),
                    1 => {}
                    _ => {
                        return Err(invalid(
                            field,
                            format!("the rig has {found} spring chains named {chain:?}"),
                        ));
                    }
                }
            }
        }
        // A wind response may name several chains by one name, so only one the rig lacks is refused.
        for (index, entry) in self.wind.iter().enumerate() {
            for (at, chain) in entry.chains.iter().enumerate() {
                if !rig.springs.iter().any(|spring| spring.name.as_str() == chain) {
                    return Err(invalid(
                        format!("wind[{index}].chains[{at}]"),
                        format!("the rig has no spring chain named {chain:?}"),
                    ));
                }
            }
        }
        Ok(())
    }
}

impl ArchivedMotion {
    /// It, out of the archive, which was checked when it was read ([`Motion::read`]).
    #[must_use]
    pub fn to_motion(&self) -> Motion {
        rkyv::deserialize::<Motion, rkyv::rancor::Error>(self).expect("a checked motion deserializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::{CharacterRig, Spring, SpringJoint, SpringTip};

    fn skirt(chains: &[&str], closed: bool) -> MotionSheet {
        MotionSheet {
            chains: chains.iter().map(|&chain| chain.to_owned()).collect(),
            closed,
            lateral_compliance: 1e-6,
            bend_compliance: 1e-4,
        }
    }

    fn motion(cloth: Vec<MotionSheet>) -> Motion {
        Motion {
            springs: MotionSprings {
                root_inertia: 0.25,
                anchor_inertia: 0.4,
                swing_limit: 0.87,
                bend_limit: 0.35,
            },
            feet_weight: 1.0,
            look_weight: 1.0,
            cloth,
            wind: Vec::new(),
        }
    }

    fn wind(chains: &[&str], response: f32) -> MotionWind {
        MotionWind { chains: chains.iter().map(|&chain| chain.to_owned()).collect(), response }
    }

    /// A motion version 1 wrote (the fixture) reads as one whose chains keep out of the air, its springs,
    /// weights and cloth as they were, through the asset kind's upgrade as through the motion's.
    #[test]
    fn a_version_one_motion_reads_with_no_wind() {
        let old = v1::fixture();
        assert_eq!(sapphire_serialize::cooked::schema_version::<Motion>(&old).unwrap(), 1);
        assert!(Motion::read(&old).is_err(), "version 1 isn't read in place");
        let upgraded = Motion::upgrade(&old).expect("upgrades").expect("an older version");
        let read = Motion::read(&upgraded).expect("reads").to_motion();
        let expected = motion(vec![
            skirt(&["skirt_00", "skirt_01", "skirt_02"], true),
            skirt(&["coat_00", "coat_01"], false),
        ]);
        assert_eq!(read, expected);
        let kind = crate::AssetKind::Motion.upgrade(old).expect("the kind upgrades it");
        assert_eq!(kind.as_slice(), upgraded.as_slice());
        let current = expected.to_cooked().unwrap();
        assert!(Motion::upgrade(&current).unwrap().is_none(), "today's version is left as it is");
    }

    /// Each wind refusal names the entry, and the chain where one is at fault; one that cooks reads back.
    #[test]
    fn a_wind_response_out_of_range_or_a_chain_given_two_is_refused_by_name() {
        let mut fits = motion(Vec::new());
        fits.wind = vec![wind(&["hair"], 0.3), wind(&["skirt_00", "skirt_01"], 0.15)];
        let cooked = fits.to_cooked().expect("cooks");
        assert_eq!(Motion::read(&cooked).expect("reads").to_motion(), fits);
        let cases: [(Vec<MotionWind>, &str); 5] = [
            (vec![wind(&["hair"], 1.5)], "`wind[0].response`"),
            (vec![wind(&["hair"], f32::NAN)], "`wind[0].response`"),
            (vec![wind(&[], 0.3)], "`wind[0].chains`"),
            (vec![wind(&["hair", ""], 0.3)], "`wind[0].chains[1]`"),
            (vec![wind(&["hair"], 0.3), wind(&["skirt", "hair"], 0.1)], "`wind[1].chains[1]`"),
        ];
        for (entries, named) in cases {
            let mut bad = motion(Vec::new());
            bad.wind = entries;
            let error = bad.check().expect_err(named).to_string();
            assert!(error.contains(named), "{named}: {error}");
            let bytes = bad.to_cooked().unwrap();
            let Err(archived) = Motion::read(&bytes) else { panic!("{named}") };
            assert_eq!(archived.to_string(), error);
        }
    }

    #[test]
    fn it_cooks_and_reads_back_the_same() {
        let motion = motion(vec![skirt(&["a", "b", "c"], true), skirt(&["d", "e"], false)]);
        let cooked = motion.to_cooked().expect("cooks");
        assert_eq!(Motion::read(&cooked).expect("reads").to_motion(), motion);
        assert_eq!(cooked.as_slice(), motion.to_cooked().unwrap().as_slice(), "the same bytes every time");
    }

    /// Each refusal names the sheet, and the chain where one is at fault.
    #[test]
    fn a_sheet_that_isnt_one_is_refused_by_name() {
        let cases: [(Vec<MotionSheet>, &str); 6] = [
            (vec![skirt(&["a", "b"], true)], "`cloth[0].chains`"),
            (vec![skirt(&["a"], false)], "`cloth[0].chains`"),
            (vec![skirt(&["a", "b", "a"], true)], "`cloth[0].chains[2]`"),
            (vec![skirt(&["a", "b"], false), skirt(&["c", "b"], false)], "`cloth[1].chains[1]`"),
            (vec![skirt(&["a", ""], false)], "`cloth[0].chains[1]`"),
            (
                vec![MotionSheet { bend_compliance: f32::NAN, ..skirt(&["a", "b"], false) }],
                "`cloth[0].bend_compliance`",
            ),
        ];
        for (cloth, named) in cases {
            let bad = motion(cloth);
            let error = bad.check().expect_err(named).to_string();
            assert!(error.contains(named), "{named}: {error}");
            let bytes = bad.to_cooked().unwrap();
            let Err(archived) = Motion::read(&bytes) else { panic!("{named}") };
            assert_eq!(archived.to_string(), error);
        }
        let error = motion(vec![skirt(&["a", "b"], false), skirt(&["c", "b"], false)]).check().unwrap_err();
        assert!(error.to_string().contains("first by cloth[0]"), "{error}");
        let mut bad = motion(Vec::new());
        bad.feet_weight = f32::INFINITY;
        assert!(bad.check().unwrap_err().to_string().contains("`feet_weight`"));
    }

    /// A chain the rig lacks, or has twice, is refused, naming the sheet and the chain.
    #[test]
    fn a_chain_the_rig_lacks_is_refused_by_name() {
        let chain = |name: &str, joint: u16| Spring {
            name: name.to_owned(),
            joints: vec![SpringJoint {
                joint,
                hit_radius: 0.02,
                stiffness: 0.5,
                gravity_power: 0.0,
                gravity_dir: [0.0, -1.0, 0.0],
                drag_force: 0.4,
            }],
            tip: SpringTip::Joint,
            collider_groups: Vec::new(),
            center: None,
        };
        let springs = vec![chain("a", 0), chain("b", 1), chain("c", 2), chain("c", 3)];
        let rig = CharacterRig { joint_count: 4, springs, ..CharacterRig::default() };
        let bytes = rig.to_cooked().expect("cooks");
        let rig = CharacterRig::read(&bytes).expect("reads");
        assert!(motion(vec![skirt(&["a", "b"], false)]).check_rig(rig).is_ok());
        let error =
            motion(vec![skirt(&["a", "b"], false), skirt(&["x", "a2"], false)]).check_rig(rig).unwrap_err();
        assert!(
            error.to_string().contains("`cloth[1].chains[0]`") && error.to_string().contains("\"x\""),
            "{error}"
        );
        let error = motion(vec![skirt(&["a", "c"], false)]).check_rig(rig).unwrap_err();
        assert!(
            error.to_string().contains("`cloth[0].chains[1]`") && error.to_string().contains("2 spring"),
            "{error}"
        );
        // A wind response may name the two `c`s by one name, but not a chain the rig lacks.
        let mut leaning = motion(Vec::new());
        leaning.wind = vec![wind(&["a", "c"], 0.3)];
        assert!(leaning.check_rig(rig).is_ok());
        leaning.wind = vec![wind(&["a"], 0.3), wind(&["skirt_99"], 0.1)];
        let error = leaning.check_rig(rig).unwrap_err().to_string();
        assert!(error.contains("`wind[1].chains[0]`") && error.contains("skirt_99"), "{error}");
    }
}
