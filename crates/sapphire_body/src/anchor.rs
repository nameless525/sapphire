//! Named points on a body's skin, by numbers that never change.

/// The standard anchors by number: head, neck, torso, pelvis, arms and legs, left before right, then the lips and
/// the tongue. A number never changes, since contacts are authored by it.
#[rustfmt::skip]
pub const ANCHORS: [&str; 67] = [
    "crown", "occiput", "forehead", "mouth_centre", "chin", "cheek_l", "cheek_r", "ear_l", "ear_r",
    "nape", "neck_side_l", "neck_side_r",
    "shoulder_top_l", "shoulder_top_r", "sternum", "chest_front_l", "chest_front_r", "chest_under", "upper_back",
    "scapula_l", "scapula_r", "mid_back", "belly", "waist_l", "waist_r", "lower_back",
    "pelvis_front", "sacrum", "hip_side_l", "hip_side_r", "seat_l", "seat_r",
    "upper_arm_l", "upper_arm_r", "elbow_l", "elbow_r", "forearm_l", "forearm_r", "palm_l", "palm_r",
    "hand_back_l", "hand_back_r", "fingertips_l", "fingertips_r",
    "thigh_front_l", "thigh_front_r", "thigh_inner_l", "thigh_inner_r", "thigh_outer_l", "thigh_outer_r",
    "thigh_back_l", "thigh_back_r", "knee_l", "knee_r", "shin_l", "shin_r", "calf_l", "calf_r",
    "heel_l", "heel_r", "ball_l", "ball_r", "instep_l", "instep_r",
    "lip_upper", "lip_lower", "tongue_tip",
];

/// A named point on a body, such as a palm or a heel, by its number: its place in [`ANCHORS`], or 72 to 103 for a
/// body's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AnchorId(u8);

impl AnchorId {
    /// One past the highest number.
    pub const LIMIT: usize = 104;
    /// The first of a body's own anchors. The numbers from [`ANCHORS`]' end to it are kept for standard anchors
    /// still to come.
    pub const FIRST_CUSTOM: u8 = 72;

    /// None for a reserved number (67 to 71) or one past the last.
    #[must_use]
    pub const fn new(number: u8) -> Option<Self> {
        let standard = (number as usize) < ANCHORS.len();
        let custom = number >= Self::FIRST_CUSTOM && (number as usize) < Self::LIMIT;
        if standard || custom { Some(Self(number)) } else { None }
    }

    /// The standard anchor called `name`. `mouth` is another name for `mouth_centre`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let name = if name == "mouth" { "mouth_centre" } else { name };
        Self::standard().find(|anchor| ANCHORS[anchor.index()] == name)
    }

    /// Every standard anchor, by number.
    pub fn standard() -> impl Iterator<Item = Self> {
        (0..ANCHORS.len() as u8).map(Self)
    }

    /// Whether it is one every body has.
    #[must_use]
    pub const fn is_standard(self) -> bool {
        (self.0 as usize) < ANCHORS.len()
    }

    #[must_use]
    pub const fn number(self) -> u8 {
        self.0
    }

    /// Its number, always under [`Self::LIMIT`].
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_number_is_standard_or_a_bodys_own_or_refused() {
        for number in 0..=u8::MAX {
            let taken = number <= 66 || (72..=103).contains(&number);
            let anchor = AnchorId::new(number);
            assert_eq!(anchor.map(AnchorId::number), taken.then_some(number));
            assert_eq!(anchor.is_some_and(AnchorId::is_standard), number <= 66);
        }
        assert!(AnchorId::standard().map(AnchorId::index).eq(0..67));
    }

    #[test]
    fn names_and_numbers_agree() {
        let named = |name: &str| AnchorId::named(name).map(AnchorId::number);
        assert_eq!(named("mouth"), Some(3));
        assert_eq!(named("palm_l"), Some(38));
        assert_eq!(named("heel_r"), Some(59));
        assert_eq!(named("elbow"), None);
        for (number, name) in (0..).zip(ANCHORS) {
            assert_eq!(named(name), Some(number));
            if let Some(stem) = name.strip_suffix("_l") {
                assert_eq!(named(&format!("{stem}_r")), Some(number + 1), "{name}");
            }
        }
    }
}
