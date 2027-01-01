//! Where a loose joint comes to rest, and how hard its spring is: a foot's, whose toes hang down. Every other joint stays
//! as it falls.
//!
//! Both numbers are chosen, not measured: no source here gives a resting angle, or what a slack ankle holds.

use glam::DQuat;
use sapphire_assets::physique::{PhysiqueOverride, on_either_side};
use sapphire_body::{JointRest, SegmentId};

use super::limits::{Bound, Limit};
use super::rig::{Body, Moves};
use super::{MakeError, invalid};

/// How far down a foot rests from how the skeleton has it, in degrees, or as far as its limit goes, if that's less. If the
/// skeleton has its feet pitched, this comes on top.
const DOWN: f64 = 22.5;
/// How many times what the foot weighs, its middle straight out from the ankle, the spring gives a radian. So nobody's foot
/// sags by more than 1/10 rad, 5.7°, whatever it weighs.
const TIMES: f64 = 10.0;
/// m/s².
const GRAVITY: f64 = 9.81;

/// Where segment `id` of `body` comes to rest within `bound`, as `document` has it.
pub fn rest(
    body: &Body,
    id: SegmentId,
    bound: &Bound,
    document: &PhysiqueOverride,
) -> Result<Option<JointRest>, MakeError> {
    let set = on_either_side(&document.resting, id, id.mirror(), document.asymmetric);
    let field = |part: &str| {
        let side = if document.resting.contains_key(&id) { id } else { id.mirror() };
        format!("resting.{side:?}{part}")
    };
    // Its swing's first part is about the way from side to side, and takes its toes down.
    let (Limit::Swing { swing_axis, swing: [least, most, ..], .. }, true) = (bound.limit, id.is_foot())
    else {
        return Ok(None);
    };
    if matches!(body.segment(id).moves, Moves::Parent) {
        let nothing = Err(invalid(field(""), "the skeleton has no such joint, so it can't turn"));
        return if set.is_some() { nothing } else { Ok(None) };
    }
    let (down, stiffness) = set.map_or((None, None), |(set, _)| (set.down, set.stiffness));
    let angle = match down {
        Some(down) => {
            let angle = f64::from(down).to_radians();
            if !(least..=most).contains(&angle) {
                let [least, most] = [least, most].map(f64::to_degrees);
                let problem = format!("{down}° is outside its limit, {least:.1}° to {most:.1}°");
                return Err(invalid(field(".down"), problem));
            }
            angle
        }
        None => DOWN.to_radians().min(most),
    };
    let part = body.segment(id);
    let weighs = part.mass * GRAVITY * (part.center - body.pivot(id)).length();
    let stiffness = stiffness.map_or(TIMES * weighs, f64::from);
    if stiffness == 0.0 {
        return Ok(None);
    }
    // One weaker than the foot's own weight holds nothing up, and would swing it past where it rests.
    if stiffness < weighs {
        let problem =
            format!("{stiffness} is too weak for a foot that pulls {weighs:.2} N m, and only 0 is none");
        return Err(invalid(field(".stiffness"), problem));
    }
    let (sine, cosine) = libm::sincos(angle * 0.5);
    let axis = swing_axis * sine;
    let turn = (bound.reference * DQuat::from_xyzw(axis.x, axis.y, axis.z, cosine)).normalize();
    Ok(Some(JointRest { turn: turn.to_array().map(|part| part as f32), stiffness: stiffness as f32 }))
}
