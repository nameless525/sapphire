//! The standard anchors, and which of them are one hand or one foot.

/// The first number of a body's own anchors. Those from [`ANCHORS`]' end to it are reserved.
pub const FIRST_CUSTOM_ANCHOR: u8 = 72;
/// One past the last number an anchor may have.
pub const ANCHOR_LIMIT: u8 = 104;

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

/// The number of the standard anchor called `name`. `mouth` is another name for `mouth_centre`.
#[must_use]
pub fn anchor_named(name: &str) -> Option<u8> {
    let name = if name == "mouth" { "mouth_centre" } else { name };
    ANCHORS.iter().position(|known| *known == name).map(|index| index as u8)
}

/// The anchor standing for the part of the body that standard anchor `anchor` moves: a hand's palm for its back
/// and fingertips, a foot's heel for its ball and instep, and itself for the rest.
#[must_use]
pub const fn standard_effector(anchor: u8) -> u8 {
    match anchor {
        40..=43 => 38 + anchor % 2,
        60..=63 => 58 + anchor % 2,
        anchor => anchor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_numbers_agree() {
        assert_eq!(ANCHORS.len(), 67);
        assert_eq!(anchor_named("mouth"), Some(3));
        assert_eq!(anchor_named("palm_l"), Some(38));
        assert_eq!(anchor_named("heel_r"), Some(59));
        assert_eq!(anchor_named("elbow"), None);
        for (number, name) in ANCHORS.iter().enumerate() {
            let other = name.strip_suffix("_l").map(|stem| format!("{stem}_r"));
            if let Some(other) = other {
                assert_eq!(anchor_named(&other), Some(number as u8 + 1), "{name}");
            }
        }
    }
}
