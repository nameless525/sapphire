//! A blow's mark on a body, for every solver that shows one.
//!
//! How far it's pushed off its pose isn't here yet: the group's world has that as it hands a character on, and it moves in
//! beside [`Blow`] once both are in one place.

use sapphire_math::Vec3;

use crate::id::SegmentId;

/// What a blow adds to how a body moves, in the space of whoever takes it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Blow {
    /// Metres a second.
    pub velocity: Vec3,
    /// Radians a second, about one place for the whole body.
    pub spin: Vec3,
}

impl Blow {
    /// Whether a blow that a body stands through reaches `segment`: the trunk over the pelvis, the neck and the head, so the
    /// upper body reels and the arms follow on their joints. The pelvis stays with the pose, and the legs with the ground.
    #[must_use]
    pub fn strikes(segment: SegmentId) -> bool {
        matches!(segment, SegmentId::Abdomen | SegmentId::Chest | SegmentId::Neck | SegmentId::Head)
    }

    /// `velocity` and `spin`, a part's whose middle is `arm` from where the blow turns the body about, with the blow's added.
    #[must_use]
    pub fn on(&self, [velocity, spin]: [Vec3; 2], arm: Vec3) -> [Vec3; 2] {
        // In this order, for the bits: a fall is held to its own.
        [velocity + self.velocity + self.spin.cross(arm), spin + self.spin]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Struck at rest or moving, a body turns about the blow's place as one rigid thing: every two parts of it keep their
    /// distance.
    #[test]
    fn a_blow_moves_a_body_as_one() {
        let blow = Blow { velocity: Vec3::new(0.5, 0.0, -2.0), spin: Vec3::new(1.0, 3.0, -0.5) };
        let arms = [Vec3::ZERO, Vec3::new(0.2, 0.5, 0.0), Vec3::new(-0.3, 0.1, 0.4)];
        let was = [Vec3::X, Vec3::NEG_Y];
        let struck = arms.map(|arm| blow.on(was, arm));
        assert_eq!(struck[0], [Vec3::X + blow.velocity, Vec3::NEG_Y + blow.spin]);
        for (one, a) in struck.iter().zip(arms) {
            for (other, b) in struck.iter().zip(arms) {
                assert!((one[0] - other[0]).dot(a - b).abs() < 1e-6);
                assert_eq!(one[1], other[1]);
            }
        }
        assert_eq!(Blow::default().on(was, arms[1]), was);
    }

    /// All that's struck hangs together, right over the pelvis, and no limb is among it.
    #[test]
    fn a_blow_reaches_the_upper_body_and_no_limb() {
        let struck: Vec<_> = SegmentId::ALL.iter().copied().filter(|&id| Blow::strikes(id)).collect();
        assert_eq!(struck, [SegmentId::Abdomen, SegmentId::Chest, SegmentId::Neck, SegmentId::Head]);
        for id in struck {
            let above = id.parent().expect("it hangs from the trunk");
            assert!(above == SegmentId::Pelvis || Blow::strikes(above), "{id:?} hangs from {above:?}");
        }
    }
}
