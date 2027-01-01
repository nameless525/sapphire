//! The capsules on the skeleton a fight binds. A joint is found by its name, once, as the fight is stood up, so a
//! skeleton cut for a phone, where a joint has another number, binds the same ones, and no step looks one up.

use sapphire_core::Name;
use sapphire_math::Vec3;

use super::{CAPACITY, OverheadBindError, ShadowCapsule, ShadowEndpoint};

#[derive(Clone, Copy, Debug)]
pub(super) struct Endpoint {
    pub joint: u16,
    pub name: Name,
    pub local: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Capsule {
    pub ends: [Endpoint; 2],
    pub radius: f32,
}

/// `capsules` on a skeleton with joints named `names`, of which `protected` are the fixed step's alone.
pub(super) fn bind(
    capsules: &[ShadowCapsule],
    names: &[String],
    protected: &[bool],
) -> Result<Vec<Capsule>, OverheadBindError> {
    if capsules.is_empty() || capsules.len() > CAPACITY {
        return Err(OverheadBindError::Shape);
    }
    let bind_end = |end: ShadowEndpoint| {
        if !end.local.is_finite() || end.local.length() > 2.0 {
            return Err(OverheadBindError::Shape);
        }
        let mut matching = (0_u16..).zip(names).filter(|(_, name)| *name == end.name);
        let (joint, _) = matching
            .next()
            .filter(|_| matching.next().is_none())
            .ok_or(OverheadBindError::Joint(end.name))?;
        if protected.get(usize::from(joint)) != Some(&true) {
            return Err(OverheadBindError::Unprotected(end.name));
        }
        Ok(Endpoint { joint, name: Name::new(end.name), local: end.local })
    };
    capsules
        .iter()
        .map(|capsule| {
            if !(0.001..=0.5).contains(&capsule.radius) {
                return Err(OverheadBindError::Shape);
            }
            let [first, last] = capsule.ends;
            Ok(Capsule { ends: [bind_end(first)?, bind_end(last)?], radius: capsule.radius })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forearm() -> [ShadowCapsule; 1] {
        let end = |name| ShadowEndpoint { name, local: Vec3::ZERO };
        [ShadowCapsule { ends: [end("elbow"), end("wrist")], radius: 0.1 }]
    }

    fn joints(names: &[&str]) -> Result<[u16; 2], OverheadBindError> {
        let names: Vec<_> = names.iter().map(|&name| name.to_owned()).collect();
        let bound = bind(&forearm(), &names, &vec![true; names.len()])?;
        Ok(bound[0].ends.map(|end| end.joint))
    }

    #[test]
    fn a_capsule_finds_its_joints_by_name_wherever_a_cut_leaves_them() {
        assert_eq!(joints(&["root", "hair", "hair_end", "elbow", "wrist"]), Ok([3, 4]));
        assert_eq!(joints(&["root", "hair", "elbow", "wrist"]), Ok([2, 3]));
    }

    #[test]
    fn a_joint_that_cannot_be_bound_is_refused_by_its_name() {
        assert_eq!(joints(&["root", "elbow"]), Err(OverheadBindError::Joint("wrist")));
        assert_eq!(joints(&["elbow", "wrist", "wrist"]), Err(OverheadBindError::Joint("wrist")));
        let names = ["elbow", "wrist"].map(str::to_owned);
        let error = bind(&forearm(), &names, &[true, false]).unwrap_err();
        assert_eq!(error, OverheadBindError::Unprotected("wrist"));
        assert!(error.to_string().contains("\"wrist\""), "{error}");
    }
}
