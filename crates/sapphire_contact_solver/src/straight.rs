//! Straight arms and legs that are asked to bend.
//!
//! No slope says that bending a straight limb brings its end nearer, since at first it doesn't: a solve that begins
//! there ends there. So such a limb is bent a little before the first step.

use std::f32::consts::PI;

use sapphire_body::SegmentId;

use crate::capsule::{CAPSULES, Line, RIDDEN};
use crate::figure::{Figure, Joint, PARENT};
use crate::limits::Limits;
use crate::real::Real;
use crate::rows::{Aim, MEMBERS};
use crate::tuning::{STRAIGHT, STRAIGHT_ASKED, STRAIGHT_BACK, STRAIGHT_BEND};

/// Bends each straight elbow and knee under a goal that wants its hand or foot nearer the body, to the side with more
/// room. As far as brings the end there by itself, up to [`STRAIGHT_BEND`], and at most half of what a member's `pace` leaves
/// for the whole solve: any bend will do for the steps to find on.
pub(crate) fn unlock<R: Real>(
    figures: &mut [Figure<R>],
    limits: &[Limits<R>],
    aims: &[Aim<R>],
    pace: &[Option<R>; MEMBERS],
) {
    for aim in aims.iter().filter(|aim| aim.weight() > R::ZERO) {
        let movers = aim.movers();
        for (end, mover) in movers.into_iter().enumerate() {
            let Some(on) = mover else { continue };
            let Some(hinge) = hinge_over(on.segment()) else { continue };
            // Read anew for each end: the one before may have bent a limb.
            let places = aim.places(figures);
            let (at, wanted) = (places[end], places[1 - end]);
            let figure = &mut figures[on.member()];
            let Joint::Hinge { axis, along, .. } = figure.joints[hinge] else { continue };
            let shoulder = figure.at[PARENT[hinge]];
            let (upper, lower) = (figure.at[hinge] - shoulder, at - figure.at[hinge]);
            let reach = (at - shoulder).length();
            let wanted = reach + ((wanted - shoulder).length() - reach) * aim.weight();
            if wanted > reach - R::of(STRAIGHT_ASKED) {
                continue;
            }
            let way = match limits[on.member()].bend_rooms(figure, hinge) {
                Some([straighten, bend]) if bend < straighten => -R::ONE,
                _ => R::ONE,
            };
            // How far it's bent that way, as the sine: by how fast bending on brings the end nearer.
            let (x, y) = (upper.length(), lower.length());
            let [axis, _] = figure.hinge_axes(hinge, axis, along);
            let bent = -(way * (at - shoulder).dot(axis.cross(lower))) / (x * y);
            let straight = bent < R::of(STRAIGHT).sin_cos().0 && bent > -R::of(STRAIGHT_BACK);
            if !straight || upper.dot(lower) < R::ZERO {
                continue;
            }
            // The bend whose triangle has the wanted reach.
            let two = R::of(2.0);
            let cosine = ((x * x + y * y - wanted * wanted) / (two * x * y)).max(-R::ONE).min(R::ONE);
            let inside = (R::ONE - cosine * cosine).sqrt().atan2(cosine);
            let mut more = (R::of(PI) - inside).min(R::of(STRAIGHT_BEND)) - bent;
            if let Some(pace) = pace[on.member()] {
                more = more.min(pace * R::of(0.5) / reach_below(figure, hinge));
            }
            if more > R::ZERO {
                figure.bend(hinge, way * more);
            }
        }
    }
}

/// How far the skin of what hangs from `hinge` is from it at most.
fn reach_below<R: Real>(figure: &Figure<R>, hinge: usize) -> R {
    let ends = (0..CAPSULES).filter(|&c| hinge_over(RIDDEN[c]) == Some(hinge)).flat_map(|c| {
        let line = Line::of(figure, c);
        [R::ZERO, R::ONE]
            .map(|share| (line.at(share) - figure.at[hinge]).length() + figure.capsules[c].thick(share))
    });
    ends.fold(R::ZERO, R::max)
}

/// The elbow or knee that `segment` hangs from, if it's of a limb.
fn hinge_over(segment: usize) -> Option<usize> {
    let mut s = segment;
    while s > 0 {
        if SegmentId::ALL[s].is_hinged() {
            return Some(s);
        }
        s = PARENT[s];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limb_bends_at_its_own_hinge() {
        for &id in SegmentId::ALL {
            let hinge = match id {
                SegmentId::LeftForearm | SegmentId::LeftHand => Some(SegmentId::LeftForearm),
                SegmentId::RightForearm | SegmentId::RightHand => Some(SegmentId::RightForearm),
                SegmentId::LeftShin | SegmentId::LeftFoot => Some(SegmentId::LeftShin),
                SegmentId::RightShin | SegmentId::RightFoot => Some(SegmentId::RightShin),
                _ => None,
            };
            assert_eq!(hinge_over(id.index()), hinge.map(SegmentId::index), "{id:?}");
        }
    }
}
