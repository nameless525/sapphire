//! The 67 named places on the skin that a contact can land on, each found by a ray out of its capsule.
//!
//! A ray starts inside the body and runs the way the place faces: up for the crown, out of the palm for the palm.
//! Of the skin it crosses, the crossing nearest its capsule's surface is the place, whichever segment moves that
//! skin: the top of a shoulder is often the arm's. A crossing further from the capsule than it is thick is another
//! part of the body. A ray that crosses none takes its segment's nearest vertex to where it left the capsule, and
//! the report names it as missed. Fingertips are the hand's furthest skin instead, since a ray passes between two.
//!
//! The directions are for a body that rests in a T-pose or an A-pose facing +Z, as every humanoid here does.

use std::collections::BTreeMap;

use glam::DVec3;
use sapphire_assets::physique::{AnchorOverride, PhysiqueOverride, on_either_side};
use sapphire_body::{ANCHORS, AnchorId, Capsule, ProxyId, SegmentId, line_share};

use super::fit::{PROXIES, fitted_to, mirror, nearest};
use super::rig::Body;
use super::skin::{Point, Skin};

/// Where an anchor came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// Its ray crossed the skin, or it's the furthest of it.
    Aimed,
    /// Its ray missed, so it's on the nearest vertex.
    Nearest,
    /// Its segments have no skin, so it's on its capsule.
    Capsule,
    /// The document says where it is.
    Set,
}

/// A place on the skin, in the model's space at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub proxy: ProxyId,
    pub point: DVec3,
    pub normal: DVec3,
    pub tangent: DVec3,
    /// How far outside its capsule the point is.
    pub offset: f64,
    /// How far around the point it stands for the skin.
    pub radius: f64,
    /// How far apart it and the other side's lay before they were made alike.
    pub apart: f64,
    pub found: Found,
}

/// Where to look for an anchor.
#[derive(Clone, Copy, Debug)]
struct Aim {
    anchor: AnchorId,
    /// The capsules it may belong to: the one whose surface is nearest the place gets it.
    proxies: [ProxyId; 2],
    from: DVec3,
    toward: DVec3,
    tangent: DVec3,
    /// The place is the furthest skin that way, not where a ray crosses it.
    furthest: bool,
}

/// Every standard anchor of `body` on `skin`, by number. `alike` makes each left and right pair mirror each other,
/// at the middle of where the two were.
pub fn place(body: &Body, skin: &Skin, capsules: &[Capsule; PROXIES], alike: bool) -> Vec<Place> {
    let middle = body.landmarks.sockets.x;
    let mut places = vec![None; ANCHORS.len()];
    for aim in aims(body, capsules) {
        places[aim.anchor.index()] = Some(aim.find(body, skin, capsules));
    }
    let mut places: Vec<Place> =
        places.into_iter().map(|place| place.expect("every standard anchor has an aim")).collect();
    for left in 0..places.len() {
        if !alike || !ANCHORS[left].ends_with("_l") {
            continue;
        }
        let (one, other) = (places[left], places[left + 1]);
        let flip = |v: DVec3| mirror(v, 0.0);
        let normal = (one.normal + flip(other.normal)).try_normalize().unwrap_or(one.normal);
        let point = (one.point + mirror(other.point, middle)) * 0.5;
        let mean = Place {
            point,
            normal,
            tangent: across(one.tangent + flip(other.tangent), normal),
            offset: capsules[one.proxy.index()].distance(point),
            radius: (one.radius + other.radius) * 0.5,
            apart: (one.point - mirror(other.point, middle)).length(),
            ..one
        };
        places[left] = mean;
        let (proxy, point) = (mean.proxy.mirror(), mirror(mean.point, middle));
        places[left + 1] = Place {
            proxy,
            point,
            offset: capsules[proxy.index()].distance(point),
            normal: flip(mean.normal),
            tangent: flip(mean.tangent),
            found: other.found,
            ..mean
        };
    }
    places
}

/// The anchors that a body stands on or holds with: no contact there works where the skin is far from its capsule.
pub fn touches(anchor: usize) -> bool {
    let name = ANCHORS[anchor];
    ["palm", "hand_back", "heel", "ball", "instep"].iter().any(|part| name.starts_with(part))
}

/// Where the anchors lie that a ray finds: each place, the capsules it may belong to, and whether it [`touches`].
pub fn aimed(
    body: &Body,
    skin: &Skin,
    capsules: &[Capsule; PROXIES],
    alike: bool,
) -> Vec<(DVec3, [ProxyId; 2], bool)> {
    let middle = body.landmarks.sockets.x;
    let mut all: Vec<_> = aims(body, capsules)
        .into_iter()
        .filter(|aim| !aim.furthest)
        .map(|aim| (aim.find(body, skin, capsules).point, aim.proxies, aim.anchor.index()))
        .map(|(at, proxies, anchor)| {
            let right = alike && proxies[0].mirror() < proxies[0];
            let at = if alike && at.x < middle { mirror(at, middle) } else { at };
            (at, if right { proxies.map(ProxyId::mirror) } else { proxies }, touches(anchor))
        })
        .collect();
    all.retain(|(at, ..)| at.is_finite());
    all
}

/// Sets what the document says of its anchors in `places`.
pub fn set(places: &mut [Place], document: &PhysiqueOverride, capsules: &[Capsule; PROXIES], middle: f64) {
    let named = |(name, anchor): (&String, &AnchorOverride)| Some((AnchorId::named(name)?.number(), *anchor));
    let wanted: BTreeMap<u8, AnchorOverride> = document.anchors.iter().filter_map(named).collect();
    for (number, place) in (0..).zip(places) {
        let name = ANCHORS[usize::from(number)];
        let other = if name.ends_with("_l") {
            number + 1
        } else if name.ends_with("_r") {
            number - 1
        } else {
            number
        };
        let Some((anchor, mirrored)) = on_either_side(&wanted, number, other, document.asymmetric) else {
            continue;
        };
        let vector = |v: [f32; 3], x: f64| {
            let v = glam::Vec3::from(v).as_dvec3();
            if mirrored { mirror(v, x) } else { v }
        };
        if let Some(point) = anchor.point {
            place.point = vector(point, middle);
            place.offset = capsules[place.proxy.index()].distance(place.point);
            (place.found, place.apart) = (Found::Set, 0.0);
        }
        if let Some(normal) = anchor.normal {
            place.normal = vector(normal, 0.0).normalize();
        }
        let tangent = anchor.tangent.map_or(place.tangent, |tangent| vector(tangent, 0.0));
        place.tangent = across(tangent, place.normal);
        place.radius = anchor.radius.map_or(place.radius, f64::from);
    }
}

/// `v` made a unit vector at right angles to the unit `normal`, or any such vector where `v` runs along it.
pub fn across(v: DVec3, normal: DVec3) -> DVec3 {
    let flat = |v: DVec3| v - normal * normal.dot(v);
    [v, DVec3::Y, DVec3::Z]
        .into_iter()
        .map(flat)
        .find(|flat| flat.length_squared() > 1e-6)
        .unwrap_or(DVec3::X)
        .normalize()
}

fn aims(body: &Body, capsules: &[Capsule; PROXIES]) -> Vec<Aim> {
    let middle = body.landmarks.sockets.x;
    let capsule = |id: ProxyId| capsules[id.index()];
    let at = |id: ProxyId, share: f64| capsule(id).a + (capsule(id).b - capsule(id).a) * share;
    let half = |left: SegmentId, right: SegmentId| (body.pivot(left) - body.pivot(right)).length() * 0.5;
    let shoulders = half(SegmentId::LeftUpperArm, SegmentId::RightUpperArm);
    let hips = half(SegmentId::LeftThigh, SegmentId::RightThigh);
    let mut aims = Vec::with_capacity(ANCHORS.len());
    let mut aim = |name: &str, proxies: [ProxyId; 2], from: DVec3, toward: DVec3, tangent: DVec3| {
        let anchor = AnchorId::named(name).unwrap_or_else(|| panic!("{name} is no standard anchor"));
        let furthest = name.starts_with("fingertips");
        aims.push(Aim { anchor, proxies, from, toward: toward.normalize(), tangent, furthest });
    };
    let (up, front) = (DVec3::Y, DVec3::Z);

    let head = [ProxyId::Head; 2];
    let brain = at(ProxyId::Head, 0.5);
    let (chin, mouth) = (DVec3::new(0.0, -0.8, 0.6), DVec3::new(0.0, -0.45, 0.9));
    aim("crown", head, brain, up, front);
    aim("occiput", head, brain, -front, up);
    aim("forehead", head, brain, DVec3::new(0.0, 0.45, 0.9), up);
    aim("mouth_centre", head, brain, mouth, up);
    aim("chin", head, brain, chin, up);
    aim("lip_upper", head, brain, mouth + up * 0.06, up);
    aim("lip_lower", head, brain, mouth - up * 0.06, up);
    aim("tongue_tip", head, brain, mouth, up);

    let neck = [ProxyId::Neck; 2];
    aim("nape", neck, at(ProxyId::Neck, 0.5), -front, up);
    let chest = [ProxyId::LowerChest, ProxyId::UpperChest];
    let (lower, upper) = (at(ProxyId::LowerChest, 0.5), at(ProxyId::UpperChest, 0.5));
    let breast = (lower + upper) * 0.5;
    aim("sternum", chest, breast, front, up);
    let under = lower - up * (capsule(ProxyId::LowerChest).radius_a * 0.5);
    aim("chest_under", chest, under, front, up);
    aim("upper_back", chest, upper, -front, up);
    aim("mid_back", chest, lower, -front, up);
    let (belly, pelvis) = ([ProxyId::Abdomen; 2], [ProxyId::Pelvis; 2]);
    aim("belly", belly, at(ProxyId::Abdomen, 0.5), front, up);
    aim("lower_back", belly, at(ProxyId::Abdomen, 0.5), -front, up);
    aim("pelvis_front", pelvis, at(ProxyId::Pelvis, 0.5), front, up);
    aim(
        "sacrum",
        pelvis,
        at(ProxyId::Pelvis, 0.5) + up * (capsule(ProxyId::Pelvis).radius_a * 0.3),
        -front,
        up,
    );

    for right in [false, true] {
        let side = if right { -DVec3::X } else { DVec3::X };
        let suffix = if right { "_r" } else { "_l" };
        let mut aim = |name: &str, proxies: [ProxyId; 2], from: DVec3, toward: DVec3, tangent: DVec3| {
            let proxies = proxies.map(|id| if right { id.mirror() } else { id });
            aim(&format!("{name}{suffix}"), proxies, from, toward, tangent);
        };
        let of = |left: SegmentId| if right { left.mirror() } else { left };
        let at = |left: ProxyId, share: f64| at(if right { left.mirror() } else { left }, share);
        let beside = |point: DVec3, out: f64| DVec3::new(middle, point.y, point.z) + side * out;

        aim("cheek", head, brain, side * 0.55 + DVec3::new(0.0, -0.35, 0.8), up);
        aim("ear", head, brain, side, up);
        aim("neck_side", neck, at(ProxyId::Neck, 0.5), side, up);
        let shoulder = body.pivot(of(SegmentId::LeftUpperArm));
        aim("shoulder_top", chest, beside(shoulder, shoulders * 0.75), up, front);
        aim("chest_front", chest, beside(breast, shoulders * 0.45), front, up);
        aim("scapula", chest, beside(upper, shoulders * 0.5), -front, up);
        aim("waist", belly, at(ProxyId::Abdomen, 0.5), side, up);
        aim("hip_side", pelvis, at(ProxyId::Pelvis, 0.5), side, up);
        let low = up * (capsule(ProxyId::Pelvis).radius_a * 0.4);
        aim("seat", pelvis, beside(at(ProxyId::Pelvis, 0.5), hips) - low, -front, up);

        let limb = |left: SegmentId| {
            let (from, to) = body.bone(of(left));
            (to - from).normalize()
        };
        let palm_of = |left: SegmentId| body.palm(of(left));
        let (arm, forearm, hand) =
            (limb(SegmentId::LeftUpperArm), limb(SegmentId::LeftForearm), limb(SegmentId::LeftHand));
        aim(
            "upper_arm",
            [ProxyId::LeftUpperArm; 2],
            at(ProxyId::LeftUpperArm, 0.5),
            -palm_of(SegmentId::LeftUpperArm),
            arm,
        );
        let elbow = [ProxyId::LeftUpperArm, ProxyId::LeftForearm];
        aim("elbow", elbow, body.pivot(of(SegmentId::LeftForearm)), -front, forearm);
        aim(
            "forearm",
            [ProxyId::LeftForearm; 2],
            at(ProxyId::LeftForearm, 0.5),
            -palm_of(SegmentId::LeftForearm),
            forearm,
        );
        let fingers = [ProxyId::LeftHand; 2];
        // From the bone, not the capsule: a flat hand's capsule is thicker than it, and can lie to one side.
        let (wrist, tips) = body.bone(of(SegmentId::LeftHand));
        let inside = wrist + (tips - wrist) * 0.4;
        let palm = palm_of(SegmentId::LeftHand);
        aim("palm", fingers, inside, palm, hand);
        aim("hand_back", fingers, inside, -palm, hand);
        aim("fingertips", fingers, inside, hand, palm);

        let (thigh, shin) = (limb(SegmentId::LeftThigh), limb(SegmentId::LeftShin));
        let hip = [ProxyId::LeftThigh; 2];
        let middle_of_thigh = at(ProxyId::LeftThigh, 0.5);
        aim("thigh_front", hip, middle_of_thigh, across(front, thigh), thigh);
        aim("thigh_inner", hip, middle_of_thigh, across(-side, thigh), thigh);
        aim("thigh_outer", hip, middle_of_thigh, across(side, thigh), thigh);
        aim("thigh_back", hip, middle_of_thigh, across(-front, thigh), thigh);
        let knee = [ProxyId::LeftThigh, ProxyId::LeftShin];
        aim("knee", knee, body.pivot(of(SegmentId::LeftShin)), across(front, shin), shin);
        aim("shin", [ProxyId::LeftShin; 2], at(ProxyId::LeftShin, 0.45), across(front, shin), shin);
        aim("calf", [ProxyId::LeftShin; 2], at(ProxyId::LeftShin, 0.3), across(-front, shin), shin);
        // Onto the sole: a foot stands on its heel and its ball.
        let foot = [ProxyId::LeftFoot; 2];
        aim("heel", foot, at(ProxyId::LeftFoot, 0.0), -up, front);
        aim("ball", foot, at(ProxyId::LeftFoot, 0.75), -up, front);
        aim("instep", foot, at(ProxyId::LeftFoot, 0.45), up, front);
    }
    aims
}

impl Aim {
    fn find(&self, body: &Body, skin: &Skin, capsules: &[Capsule; PROXIES]) -> Place {
        let mut found = Found::Aimed;
        let distance = |id: ProxyId, point: DVec3| capsules[id.index()].distance(point);
        let closer = |point: DVec3| {
            let [one, other] = self.proxies;
            if distance(other, point).abs() < distance(one, point).abs() { other } else { one }
        };
        let segments = self.proxies.map(ProxyId::segment);
        let own = |segment: SegmentId| segments.contains(&fitted_to(segment));
        let mut best: Option<(f64, DVec3, DVec3)> = None;
        if self.furthest {
            let far = |point: &Point| point.at.dot(self.toward);
            let tip = skin
                .points
                .iter()
                .filter(|point| point.near && own(point.segment))
                .reduce(|best, point| if far(point) > far(best) { point } else { best });
            best = tip.map(|tip| (0.0, tip.at, self.toward));
        }
        let triangles: &[[u32; 3]] = if self.furthest { &[] } else { &skin.triangles };
        for triangle in triangles {
            let corners = triangle.map(|index| skin.points[index as usize]);
            let Some((at, [u, v])) = crossing(self.from, self.toward, corners.map(|corner| corner.at)) else {
                continue;
            };
            let corner = if 1.0 - u - v >= u.max(v) { 0 } else { 1 + usize::from(v > u) };
            if !skin.near(body, corners[corner].segment, at) {
                continue;
            }
            let id = closer(at);
            let off = distance(id, at).abs();
            let capsule = &capsules[id.index()];
            if off > capsule.radius_a.max(capsule.radius_b) {
                continue;
            }
            if best.is_none_or(|(least, ..)| off < least) {
                let [a, b, c] = corners.map(|corner| corner.normal);
                best = Some((off, at, a * (1.0 - u - v) + b * u + c * v));
            }
        }
        let (point, normal) = match best {
            Some((_, point, normal)) => (point, normal),
            None => {
                let leaves = self.leaves(capsules);
                let mut vertex = None;
                let mut least = f64::INFINITY;
                for point in skin.points.iter().filter(|point| point.near && own(point.segment)) {
                    let far = (point.at - leaves).length_squared();
                    if far < least {
                        (least, vertex) = (far, Some(point));
                    }
                }
                found = if vertex.is_some() { Found::Nearest } else { Found::Capsule };
                vertex.map_or((leaves, self.toward), |point| (point.at, point.normal))
            }
        };
        let normal = normal.try_normalize().unwrap_or(self.toward);
        // A sheet's far side, or a vertex round the corner: the place still faces the way it was aimed.
        let normal = if normal.dot(self.toward) < 0.0 { -normal } else { normal };
        let proxy = closer(point);
        let capsule = &capsules[proxy.index()];
        let share = line_share(point, capsule.a, capsule.b);
        Place {
            proxy,
            point,
            normal,
            tangent: across(self.tangent, normal),
            offset: capsule.distance(point),
            radius: (capsule.radius(share) * 0.35).clamp(0.008, 0.06),
            apart: 0.0,
            found,
        }
    }

    /// Where the ray leaves its capsules. One that starts outside them runs from its first capsule's axis instead.
    fn leaves(&self, capsules: &[Capsule; PROXIES]) -> DVec3 {
        let own = self.proxies.map(|id| capsules[id.index()]);
        let mut from = self.from;
        if nearest(&own, from) > 0.0 {
            let Capsule { a, b, .. } = own[0];
            from = a + (b - a) * line_share(from, a, b);
        }
        let (mut inside, mut outside) = (0.0, 2.0);
        for _ in 0..48 {
            let middle = (inside + outside) * 0.5;
            if nearest(&own, from + self.toward * middle) < 0.0 { inside = middle } else { outside = middle }
        }
        from + self.toward * inside
    }
}

/// Where the ray crosses the triangle, and the shares of its second and third corners there. One that runs along an
/// edge crosses both its triangles, or rounding could let it through between them: half the rays start on the
/// middle line, and a mesh made of two halves has its seam there.
fn crossing(from: DVec3, toward: DVec3, [a, b, c]: [DVec3; 3]) -> Option<(DVec3, [f64; 2])> {
    let (ab, ac) = (b - a, c - a);
    let p = toward.cross(ac);
    let area = ab.dot(p);
    if area.abs() < 1e-14 {
        return None;
    }
    let to = from - a;
    let u = to.dot(p) / area;
    let q = to.cross(ab);
    let v = toward.dot(q) / area;
    let t = ac.dot(q) / area;
    const EDGE: f64 = 1e-6;
    (u >= -EDGE && v >= -EDGE && u + v <= 1.0 + EDGE && t > 0.0).then(|| (from + toward * t, [u, v]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physique::figure::figure;

    /// On a body made of capsules every anchor is on the skin, faces out of it, and mirrors its other side.
    #[test]
    fn every_anchor_lands_on_the_skin_and_mirrors_its_pair() {
        let made = figure().make(&[], &[]);
        assert_eq!(made.places.len(), ANCHORS.len());
        for (name, place) in ANCHORS.iter().zip(&made.places) {
            assert_eq!(place.found, Found::Aimed, "{name}");
            // Its own skin's sagitta: the figure's balls have twenty sides.
            assert!(place.offset.abs() < 0.01, "{name} is {} off its capsule", place.offset);
            assert!(
                (place.normal.length() - 1.0).abs() < 1e-9 && (place.tangent.length() - 1.0).abs() < 1e-9
            );
            assert!(place.normal.dot(place.tangent).abs() < 1e-9, "{name}");
            assert!((0.008..=0.06).contains(&place.radius), "{name}");
        }
        for (left, name) in ANCHORS.iter().enumerate().filter(|(_, name)| name.ends_with("_l")) {
            let [one, other] = [made.places[left], made.places[left + 1]];
            assert_eq!(ANCHORS[left + 1], name.replace("_l", "_r"));
            assert_eq!(other.proxy, one.proxy.mirror(), "{name}");
            assert!((mirror(one.point, 0.0) - other.point).length() < 1e-9 && one.point.x > 0.0, "{name}");
            assert!(one.apart < 0.01, "{name} lay {} apart", one.apart);
        }
        let place = |name: &str| made.places[AnchorId::named(name).expect("known").index()];
        let faces = |name: &str, way: DVec3| assert!(place(name).normal.dot(way) > 0.8, "{name}");
        for (name, way) in [
            ("crown", DVec3::Y),
            ("palm_l", -DVec3::Y),
            ("hand_back_r", DVec3::Y),
            ("fingertips_r", -DVec3::X),
            ("sternum", DVec3::Z),
            ("mid_back", -DVec3::Z),
            ("heel_l", -DVec3::Y),
            ("knee_r", DVec3::Z),
            ("calf_l", -DVec3::Z),
            ("thigh_outer_l", DVec3::X),
        ] {
            faces(name, way);
        }
        assert_eq!(place("palm_l").tangent.x.signum(), 1.0, "toward the fingers");
        assert_eq!(place("palm_r").tangent.x.signum(), -1.0);
    }

    /// A body's own unevenness stays where the document says so.
    #[test]
    fn an_uneven_body_keeps_both_sides() {
        let mut figure = figure();
        let thigh = figure.capsules[ProxyId::LeftThigh.index()];
        let thicker = Capsule { radius_a: thigh.radius_a + 0.02, radius_b: thigh.radius_b + 0.02, ..thigh };
        figure.cover("Body_00_SKIN", SegmentId::LeftThigh, &thicker);
        let skin =
            Skin::new(&figure.mesh, &figure.body, &figure.rest, &crate::physique::skin::Choice::default());
        let mut capsules = figure.capsules;
        capsules[ProxyId::LeftThigh.index()] = thicker;
        let front = AnchorId::named("thigh_front_l").expect("known").index();
        for (alike, apart) in [(true, 0.0), (false, 0.02)] {
            let places = place(&figure.body, &skin, &capsules, alike);
            let far = (places[front].point - mirror(places[front + 1].point, 0.0)).length();
            assert!((far - apart).abs() < 0.004, "{alike}: {far}");
            // One in the middle of the two is as far off each side's capsule as it says.
            for (name, place) in ANCHORS.iter().zip(&places) {
                let off = capsules[place.proxy.index()].distance(place.point);
                assert!((place.offset - off).abs() < 1e-12, "{alike}: {name} is {off} m off");
            }
        }
    }

    #[test]
    fn a_ray_that_meets_no_skin_takes_the_nearest_or_the_capsule() {
        let figure = figure();
        let choice = crate::physique::skin::Choice::default();
        let mut skin = Skin::new(&figure.mesh, &figure.body, &figure.rest, &choice);
        skin.triangles.clear();
        let crown = &place(&figure.body, &skin, &figure.capsules, true)[0];
        assert_eq!(crown.found, Found::Nearest);
        assert!(crown.offset.abs() < 1e-3 && crown.normal.y > 0.8, "{crown:?}");
        let bare = place(&figure.body, &Skin::default(), &figure.capsules, true);
        assert!(bare.iter().all(|place| place.found == Found::Capsule && place.offset.abs() < 1e-6));
    }
}
