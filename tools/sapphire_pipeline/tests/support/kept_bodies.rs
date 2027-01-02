//! Bodies as text, with a pose each: no more of them than the contact solver reads and what a push makes of them hangs on. So a
//! record of either hangs on no clip, mesh or cook that changes later.
//!
//! A line is a word and its numbers, and `f32`s read back as the bits they were. Only how it rests is put together again from
//! joints, which costs the last bits:
//!
//! | Line | Numbers |
//! |---|---|
//! | `body <name>` | what follows is this one's |
//! | `segment <weight> <limit> …` | 19, by [`SegmentId`]. The limit by its kind, its fields in order. Seven more for one that has no joint: where it stays on its parent, the place and then the turn |
//! | `weighs …` | 19: the mass, the three inertias and the turn of their axes, the middle of mass, then its strength: hertz and damping. Five more for one that's drawn to a place: the turn and how stiffly |
//! | `rests …` | 19: each segment's frame in its parent's as the skeleton rests, the place and then the turn |
//! | `capsule …` | 18, by [`ProxyId`]: both ends, both radii, how deep it gives |
//! | `place <capsule> …` | 67, by [`AnchorId`]: the point, out of the skin, along it |
//! | `stands …` | 19: each segment's frame in its parent's, the place and then the turn |

use std::fmt::Write as _;
use std::str::SplitWhitespace;

use sapphire_assets::AssetId;
use sapphire_body::{
    AnchorId, Body, BodyAnchor, BodyMeasures, BodyProxy, EffectorId, Frame, JointLimit, JointRest, Joints,
    Physique, ProxyId, Segment, SegmentBinding, SegmentId, SegmentStrength, SoftRegion, Span,
};
use sapphire_math::{Quat, Transform, Vec3};

/// Each segment's frame in its parent's.
pub type Pose = [Frame; SegmentId::COUNT];

pub fn write(text: &mut String, name: &str, body: &Body, stands: &Pose) {
    writeln!(text, "body {name}").unwrap();
    let mut line = |start: String, numbers: &[&[f32]]| {
        let numbers = numbers.iter().flat_map(|some| some.iter());
        writeln!(text, "{start}{}", numbers.map(|number| format!(" {number}")).collect::<String>()).unwrap();
    };
    for &id in SegmentId::ALL {
        let Segment { pose_weight, limit, binding, .. } = body.segment(id);
        let start = |kind: &str| format!("segment {pose_weight} {kind}");
        let rides: Vec<f32> = match binding {
            SegmentBinding::Joint { .. } => Vec::new(),
            SegmentBinding::FixedParent { translation, rotation } => {
                translation.iter().chain(rotation).copied().collect()
            }
        };
        match limit {
            JointLimit::Free => line(start("free"), &[&rides]),
            JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, twist, margin } => {
                line(start("swing"), &[twist_axis, swing_axis, reference, swing, twist, &[*margin], &rides]);
            }
            JointLimit::Hinge { axis, along, reference, range, slack, turn, margin } => {
                line(start("hinge"), &[axis, along, reference, range, &[*slack], turn, &[*margin], &rides]);
            }
            JointLimit::Wrist { twist_axis, swing_axis, reference, swing, twist, margin } => {
                line(start("wrist"), &[twist_axis, swing_axis, reference, swing, twist, &[*margin], &rides]);
            }
        }
    }
    for &id in SegmentId::ALL {
        let Segment { mass, inertia, inertia_turn, com_offset, strength, rest, .. } = body.segment(id);
        let strength = [strength.frequency_hz, strength.damping_ratio];
        let rest = rest.map(|JointRest { turn: [x, y, z, w], stiffness }| [x, y, z, w, stiffness]);
        line(
            "weighs".into(),
            &[&[*mass], inertia, inertia_turn, com_offset, &strength, rest.as_slice().as_flattened()],
        );
    }
    let rest = body.rest();
    for &id in SegmentId::ALL {
        let own = rest[id.index()];
        let Frame { translation, rotation } =
            id.parent().map_or(own, |above| rest[above.index()].inverse().then(own));
        line("rests".into(), &[&translation.to_array(), &rotation.to_array()]);
    }
    for &id in ProxyId::ALL {
        let BodyProxy { a, b, radius_a, radius_b, .. } = body.proxy(id);
        let of_it = body.soft().iter().filter(|region| region.proxy == id);
        let gives = of_it.map(|region| region.compression_m).fold(0.0, f32::max);
        line("capsule".into(), &[a, b, &[*radius_a, *radius_b, gives]]);
    }
    for id in AnchorId::standard() {
        let BodyAnchor { proxy, point, normal, tangent, .. } = body.anchor(id).expect("a standard anchor");
        line(format!("place {}", proxy.index()), &[point, normal, tangent]);
    }
    for frame in stands {
        line("stands".into(), &[&frame.translation.to_array(), &frame.rotation.to_array()]);
    }
}

/// Every body in `text`, by its name, and how it stands.
pub fn read(text: &str) -> Vec<(&str, Body, Pose)> {
    let mut lines = text.lines().filter(|line| !line.starts_with('#')).peekable();
    let mut bodies = Vec::new();
    while let Some(line) = lines.next() {
        let name = line.strip_prefix("body ").unwrap_or_else(|| panic!("a body, not {line}"));
        let mut next = |word: &str| {
            let mut line = lines.next().unwrap_or_default().split_whitespace();
            assert_eq!(line.next(), Some(word), "in {name}");
            line
        };
        let (body, stands) = body(&mut next);
        bodies.push((name, body, stands));
    }
    bodies
}

fn body<'a>(next: &mut impl FnMut(&str) -> SplitWhitespace<'a>) -> (Body, Pose) {
    // A joint for each segment that has one of its own, in their order.
    let mut parents = Vec::new();
    let mut moved_by = [0; SegmentId::COUNT];
    let segments = SegmentId::ALL.iter().map(|&id| {
        let mut line = next("segment");
        let [pose_weight] = numbers(&mut line);
        let limit = limit(&mut line);
        let above = id.parent().map(|parent| moved_by[parent.index()]);
        let binding = if line.clone().next().is_some() {
            moved_by[id.index()] = above.expect("the pelvis has a joint");
            SegmentBinding::FixedParent { translation: numbers(&mut line), rotation: numbers(&mut line) }
        } else {
            let joint = parents.len() as u16;
            moved_by[id.index()] = joint;
            parents.push(above);
            SegmentBinding::Joint { joint, helpers: Span::default() }
        };
        Segment {
            id,
            parent: id.parent(),
            binding,
            has_solved_translation: id == SegmentId::Pelvis,
            strength: SegmentStrength { frequency_hz: 0.0, damping_ratio: 0.0 },
            mass: 0.0,
            inertia: [0.0; 3],
            inertia_turn: [0.0; 4],
            com_offset: [0.0; 3],
            limit,
            rest: None,
            pose_weight,
        }
    });
    let mut segments: Vec<_> = segments.collect();
    for segment in &mut segments {
        let mut line = next("weighs");
        [segment.mass] = numbers(&mut line);
        segment.inertia = numbers(&mut line);
        segment.inertia_turn = numbers(&mut line);
        segment.com_offset = numbers(&mut line);
        let [frequency_hz, damping_ratio] = numbers(&mut line);
        segment.strength = SegmentStrength { frequency_hz, damping_ratio };
        segment.rest = line.clone().next().is_some().then(|| {
            let (turn, [stiffness]) = (numbers(&mut line), numbers(&mut line));
            JointRest { turn, stiffness }
        });
    }
    // In the model first, as a joint may hang from another than its segment's parent.
    let mut rests = [Frame::IDENTITY; SegmentId::COUNT];
    for segment in &segments {
        let own = frame(&mut next("rests"));
        rests[segment.id.index()] = segment.parent.map_or(own, |above| rests[above.index()].then(own));
    }
    let moves = segments.iter().filter(|segment| matches!(segment.binding, SegmentBinding::Joint { .. }));
    let moves: Vec<_> = moves.map(|segment| rests[segment.id.index()]).collect();
    let rest = moves.iter().zip(&parents).map(|(own, above)| {
        let Frame { translation, rotation } =
            above.map_or(*own, |above| moves[usize::from(above)].inverse().then(*own));
        Transform { translation, rotation, scale: Vec3::ONE }
    });
    let rest: Vec<_> = rest.collect();
    let mass = segments.iter().map(|segment| segment.mass).sum();
    let mut soft = Vec::new();
    let proxies = ProxyId::ALL.iter().map(|&id| {
        let mut line = next("capsule");
        let (a, b) = (numbers(&mut line), numbers(&mut line));
        let [radius_a, radius_b, compression_m] = numbers(&mut line);
        if compression_m > 0.0 {
            soft.push(SoftRegion {
                proxy: id,
                center: [0.0; 3],
                extent: [0.1; 3],
                compression_m,
                rest_depth_m: 0.0,
                falloff_m: 0.02,
                bulge: 0.0,
                bulge_width_m: 0.02,
            });
        }
        BodyProxy { id, segment: id.segment(), a, b, radius_a, radius_b }
    });
    let proxies = proxies.collect();
    let anchors = AnchorId::standard().map(|id| {
        let mut line = next("place");
        let proxy = ProxyId::ALL[line.next().expect("a capsule").parse::<usize>().unwrap()];
        BodyAnchor {
            id: id.number(),
            effector: EffectorId::standard(id).expect("a standard anchor").anchor().number(),
            segment: proxy.segment(),
            proxy,
            point: numbers(&mut line),
            normal: numbers(&mut line),
            tangent: numbers(&mut line),
            offset: 0.0,
            radius: 0.02,
            region: None,
        }
    });
    let anchors = anchors.collect();
    let stands = SegmentId::ALL.iter().map(|_| frame(&mut next("stands")));
    let stands: Vec<_> = stands.collect();
    let rig = AssetId::from_bytes([7; 16]);
    let physique = Physique {
        joint_count: parents.len() as u16,
        segments,
        proxies,
        anchors,
        soft,
        measures: BodyMeasures {
            stature: 1.7,
            hip_height: 0.9,
            chest_depth: 0.2,
            shoulder_width: 0.3,
            hip_width: 0.2,
            upper_arm: 0.3,
            forearm: 0.25,
            hand: 0.2,
            thigh: 0.4,
            shin: 0.4,
            foot: 0.2,
            mass,
        },
        ..Physique::none(rig)
    };
    let body = Body::new(physique, rig, Joints { parents: &parents, rest: &rest }).unwrap().expect("a body");
    (body, stands.try_into().expect("a frame a segment"))
}

fn frame(line: &mut SplitWhitespace<'_>) -> Frame {
    let translation = numbers::<3>(line).into();
    Frame { translation, rotation: Quat::from_array(numbers(line)) }
}

fn numbers<const COUNT: usize>(line: &mut SplitWhitespace<'_>) -> [f32; COUNT] {
    std::array::from_fn(|_| line.next().expect("a number more").parse().unwrap())
}

fn limit(line: &mut SplitWhitespace<'_>) -> JointLimit {
    match line.next().expect("a limit") {
        "free" => JointLimit::Free,
        "hinge" => {
            let (axis, along, reference) = (numbers(line), numbers(line), numbers(line));
            let (range, [slack], turn, [margin]) =
                (numbers(line), numbers(line), numbers(line), numbers(line));
            JointLimit::Hinge { axis, along, reference, range, slack, turn, margin }
        }
        kind => {
            let (twist_axis, swing_axis, reference) = (numbers(line), numbers(line), numbers(line));
            let (swing, twist, [margin]) = (numbers(line), numbers(line), numbers(line));
            match kind {
                "swing" => JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, twist, margin },
                "wrist" => JointLimit::Wrist { twist_axis, swing_axis, reference, swing, twist, margin },
                _ => panic!("no limit is called {kind}"),
            }
        }
    }
}
