//! What each segment of a body weighs, by one table: a person's shares of the whole, unless the kind's document says
//! otherwise. Nobody else says it. A ragdoll's part weighs what the segments that ride it do.

use sapphire_assets::physique::{PhysiqueOverride, on_either_side};
use sapphire_body::SegmentId;

use super::rig::SEGMENTS;

/// What somebody weighs whose document doesn't say, in kilograms.
pub const PERSON: f64 = 63.2;
/// The forearm's share of an arm below the elbow. The hand has the rest.
const FOREARM: f64 = 0.8;

/// What segment `id` of somebody who weighs [`PERSON`] does, in kilograms, a forearm with its hand.
const fn of_a_person(id: SegmentId) -> f64 {
    use SegmentId as S;
    match id {
        S::Pelvis | S::Chest => 9.0,
        S::Abdomen | S::LeftThigh | S::RightThigh => 7.0,
        S::Neck | S::LeftClavicle | S::RightClavicle | S::LeftFoot | S::RightFoot => 1.0,
        S::Head => 5.0,
        S::LeftUpperArm | S::RightUpperArm => 2.0,
        S::LeftForearm | S::RightForearm | S::LeftHand | S::RightHand => 1.6,
        S::LeftShin | S::RightShin => 3.5,
    }
}

/// What each segment weighs, in kilograms, by its number: the table's, for a body as heavy as `document` says, and then
/// what it says of a segment, either side for both.
///
/// Every number is one that an `f32` holds, as the profile stores it. A hand's is what its forearm leaves of the two,
/// which takes no rounding, so they add up to what the arm weighs below the elbow to the last bit.
#[must_use]
pub fn masses(document: &PhysiqueOverride) -> [f64; SEGMENTS] {
    let whole = document.weight.map_or(PERSON, f64::from);
    let mut masses = [0.0; SEGMENTS];
    for &id in SegmentId::ALL {
        let seed = (of_a_person(id) * whole / PERSON) as f32;
        let forearm = (f64::from(seed) * FOREARM) as f32;
        let seed = match id {
            SegmentId::LeftForearm | SegmentId::RightForearm => forearm,
            SegmentId::LeftHand | SegmentId::RightHand => seed - forearm,
            _ => seed,
        };
        let own = on_either_side(&document.masses, id, id.mirror(), document.asymmetric);
        masses[id.index()] = f64::from(own.map_or(seed, |(&own, _)| own));
    }
    masses
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(data: &str) -> PhysiqueOverride {
        let text = format!("(type: \"sapphire::assets::PhysiqueOverride\", version: 1, data: ({data}))");
        PhysiqueOverride::parse(&text).expect("a document")
    }

    fn whole(masses: &[f64]) -> f64 {
        masses.iter().sum()
    }

    /// The table, typed again: a person's 63.2 kg.
    #[test]
    fn a_body_weighs_what_its_table_says() {
        use SegmentId as S;
        let masses = masses(&PhysiqueOverride::default());
        for (ids, kilograms) in [
            (&[S::Pelvis, S::Chest][..], 9.0),
            (&[S::Abdomen, S::LeftThigh, S::RightThigh], 7.0),
            (&[S::Head], 5.0),
            (&[S::LeftShin, S::RightShin], 3.5),
            (&[S::LeftUpperArm, S::RightUpperArm], 2.0),
            (&[S::LeftForearm, S::RightForearm], 1.28),
            (&[S::Neck, S::LeftClavicle, S::RightClavicle, S::LeftFoot, S::RightFoot], 1.0),
            (&[S::LeftHand, S::RightHand], 0.32),
        ] {
            for id in ids {
                assert!((masses[id.index()] - kilograms).abs() < 1e-6, "{id:?}: {}", masses[id.index()]);
            }
        }
        assert!((whole(&masses) - PERSON).abs() < 1e-5, "{}", whole(&masses));
    }

    /// Whatever it weighs, a forearm and its hand add up to their share, to the last bit.
    #[test]
    fn an_arm_loses_nothing_to_its_hand() {
        for weight in [1.0, 24.5, 47.3, 63.2, 71.9, 640.0] {
            let masses = masses(&PhysiqueOverride { weight: Some(weight), ..PhysiqueOverride::default() });
            let arm = masses[SegmentId::LeftForearm.index()] + masses[SegmentId::LeftHand.index()];
            assert_eq!(arm as f32, (1.6 * f64::from(weight) / PERSON) as f32, "{weight}");
            assert_eq!(arm, f64::from(arm as f32), "{weight}");
        }
    }

    /// A document's weight is everybody's share of it, and a segment's own stands whatever that is, on both sides unless
    /// they differ.
    #[test]
    fn a_document_sets_weights_on_both_sides() {
        let [left, right] = [SegmentId::LeftFoot, SegmentId::RightFoot].map(SegmentId::index);
        let light = masses(&parsed("weight: 31.6"));
        assert!((whole(&light) - 31.6).abs() < 1e-5);
        assert_eq!((light[left], light[SegmentId::Head.index()]), (0.5, 2.5));
        let booted = masses(&parsed("weight: 31.6, masses: {LeftFoot: 4.5}"));
        assert_eq!((booted[left], booted[right]), (4.5, 4.5));
        assert!((whole(&booted) - 39.6).abs() < 1e-5);
        let odd = masses(&parsed("asymmetric: true, masses: {LeftFoot: 4.5}"));
        assert_eq!((odd[left], odd[right]), (4.5, 1.0));
    }
}
