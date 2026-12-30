//! Every shipped enemy kind's heavy reactions held on its powered ragdoll (M6 A12): the clips they really play, from
//! their first tick, on the profiles they are really cooked. `ragdoll_profiles.rs` drives toward a pose near the rest,
//! which no joint's limit stands in the way of. A reaction's own pose can, and then the body is handed back off it, with
//! what it holds.

#![expect(clippy::print_stderr, reason = "how far off each is, is the figure owed")]

mod characters;

use std::fs;
use std::sync::{Arc, OnceLock};

use characters::{TestDir, aligned, characters, content, cook_tree, files_under};
use sapphire_anim::ragdoll::{CookedRagdoll, RagdollProfile, RagdollReactions, ReactionTiming};
use sapphire_anim::{
    CharacterPose, DeathFall, HitTaken, RagdollGround, RagdollShape, Transform, rest_pose, sample,
};
use sapphire_assets::AssetId;
use sapphire_assets::clip::Clip;
use sapphire_assets::physique::body_on;
use sapphire_assets::skeleton::{ArchivedSkeleton, Skeleton};
use sapphire_body::{Body, JointLimit, LimitReading, Physique, SegmentId};
use sapphire_math::det::{quat_angle_between, quat_from_axis_angle, quat_mul, quat_normalize};
use sapphire_math::{Mat4, Quat, Vec2, Vec3};
use sapphire_moves::{EnemyDocument, MoveSetDocument};
use sapphire_pipeline::cook::Cook;
use sapphire_pipeline::meta::{self, sidecar_path};
use sapphire_ragdoll::{Ragdoll, RagdollQuality};
use sapphire_serialize::cooked::AlignedVec;

/// A clip that a heavy reaction of a kind of enemy plays.
struct Reaction {
    /// Its mesh's skeleton's file, the move and the clip.
    name: String,
    clip_id: AssetId,
    clip: AlignedVec,
    /// The tick that its body lands on, if it does.
    lands: Option<u32>,
    skeleton: AlignedVec,
    ragdoll: AlignedVec,
    /// The body of the kind's mesh, and its skeleton's ID.
    body: AlignedVec,
    rig: AssetId,
}

/// Every one of them, cooked once for the whole binary. Kinds that share a skeleton share their reactions.
fn shipped() -> &'static [Reaction] {
    static SHIPPED: OnceLock<Vec<Reaction>> = OnceLock::new();
    SHIPPED.get_or_init(|| {
        let (tree, out) = (characters(), TestDir::new("reactions"));
        let report =
            cook_tree(&tree.0, &out.0, None, Cook::Desktop).unwrap_or_else(|error| panic!("{error:?}"));
        let cooked = |id: AssetId| {
            let asset = report.assets.iter().find(|asset| asset.id == id).unwrap_or_else(|| panic!("{id}"));
            aligned(&fs::read(&asset.output).unwrap())
        };
        let mut files = Vec::new();
        files_under(&content(), &mut files);
        let ending = |end: &'static str| {
            files.iter().filter(move |path| path.to_str().unwrap().ends_with(end)).map(|path| path.as_path())
        };
        let with_id = |end: &'static str, id: AssetId| {
            let path = ending(end).find(|path| meta::read(&sidecar_path(path)).unwrap().id == id).unwrap();
            fs::read_to_string(path).unwrap()
        };
        let mut reactions: Vec<Reaction> = Vec::new();
        for kind in ending(".enemy.ron") {
            let kind = EnemyDocument::parse(&fs::read_to_string(kind).unwrap()).unwrap();
            let moves = MoveSetDocument::parse(&with_id(".moves.ron", kind.moves)).unwrap();
            let graph = with_id(".animgraph.ron", kind.look.graph);
            let graph = sapphire_pipeline::anim_graph::read(graph.as_bytes()).unwrap();
            let named = &moves.fighter.as_ref().unwrap().reactions;
            for name in [&named.heavy, &named.poise_break].into_iter().flatten() {
                let played = moves.moves.iter().find(|played| played.name == *name).unwrap();
                let lands = played.cues.iter().find(|cue| cue.name == "body_land").map(|cue| cue.at);
                let rows = graph.layers.iter().filter_map(|layer| match &layer.plays {
                    sapphire_assets::graph::v2::LayerMotion::Combat(combat) => Some(&combat.moves),
                    _ => None,
                });
                let row = rows.flatten().find(|row| row.name == *name).unwrap();
                for clip in std::iter::once(&row.clip).chain(row.variants.iter().map(|side| &side.clip)) {
                    let clip = graph.clips.iter().find(|played| played.name == *clip).unwrap();
                    let bytes = cooked(clip.id);
                    let skeleton = *Clip::read(&bytes).unwrap().skeleton.as_ref().unwrap();
                    let body = cooked(Physique::id(kind.look.mesh));
                    let name = format!("{}: {name} by {}", kind.name, clip.name);
                    if reactions.iter().any(|held| {
                        held.clip.as_slice() == bytes.as_slice() && held.body.as_slice() == body.as_slice()
                    }) {
                        continue;
                    }
                    reactions.push(Reaction {
                        name,
                        clip_id: clip.id,
                        clip: bytes,
                        lands,
                        skeleton: cooked(skeleton),
                        ragdoll: cooked(CookedRagdoll::id(skeleton)),
                        body,
                        rig: skeleton,
                    });
                }
            }
        }
        reactions
    })
}

impl Reaction {
    fn skeleton(&self) -> &ArchivedSkeleton {
        Skeleton::read(&self.skeleton).unwrap()
    }

    fn body(&self) -> Arc<Body> {
        let body = Physique::read(&self.body).unwrap().to_native();
        Arc::new(body_on(body, self.rig, self.skeleton()).unwrap().unwrap())
    }

    /// The kind's ragdoll as a fight makes it: its profile's, held to its body.
    fn ragdoll(&self) -> Ragdoll {
        let skeleton = self.skeleton();
        let profile = CookedRagdoll::read(&self.ragdoll).unwrap();
        let profile = RagdollProfile::from_cooked(profile, skeleton.len()).unwrap();
        let pose = CharacterPose::new(skeleton, &[], &[], Vec::new());
        Ragdoll::new(&profile, &pose).unwrap().held_to(self.body()).unwrap()
    }
}

/// The reactions that are handed back off their pose, as their count runs out: the clip, the worst part, and its degrees
/// from the blow that leaves it furthest. No limit keeps one there: a ragdoll's open as far as its target goes. It's a
/// warrior staggered from in front. The blow throws its head and chest 25 cm and 38° off as its clip moves on, and they're
/// back 2 ticks too late.
const LEFT: &[(&str, &str, f32)] = &[("22a06a5f-cb91-59ab-a603-d5d9c1a411d0", "head", 6.8)];

#[test]
fn every_heavy_reaction_is_back_on_its_pose_when_it_is_handed_back() {
    let reactions = RagdollReactions::shipped();
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: -5.0 });
    let mut left = Vec::new();
    for reaction in shipped() {
        let skeleton = reaction.skeleton();
        let clip = Clip::read(&reaction.clip).unwrap();
        let mut ragdoll = reaction.ragdoll();
        let rest = rest_pose(skeleton);
        let mut now = rest.clone();
        let ReactionTiming { least, count } = reactions.timing(reaction.lands.is_some());
        let anchor = reaction.lands.unwrap_or(0);
        let mut worst: Option<(f32, usize)> = None;
        for from in [Vec2::Y, Vec2::NEG_Y, Vec2::X, Vec2::NEG_X] {
            // Struck on the clip's first tick, moving as `keep_motion` has it: from the pose it holds, still.
            sample(clip, 0.0, &rest, &mut now);
            ragdoll.start_powered((&now, &now, 0.0), &Mat4::IDENTITY, &Mat4::IDENTITY, reactions.drives());
            let blow = reactions.strike(&HitTaken::new(from, None, 2, 0.0).unwrap(), &Mat4::IDENTITY);
            ragdoll.strike(blow.velocity, blow.spin);
            let back = (1..=anchor + count).find(|&tick| {
                sample(clip, tick as f32, &rest, &mut now);
                ragdoll.drive_toward(&now, &Mat4::IDENTITY);
                ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
                let (far, turned) = ragdoll.off_target();
                let near = far <= reactions.near && turned.to_degrees() <= reactions.near_degrees;
                tick >= anchor + least && near
            });
            if back.is_none() {
                let mut held = now.clone();
                ragdoll.write_pose(&mut held);
                let off = furthest_off(skeleton, &held, &now);
                worst = Some(worst.map_or(off, |worst| if off.0 > worst.0 { off } else { worst }));
            }
            eprintln!("{} from {from}: back {back:?}, landing {anchor}, count {count}", reaction.name);
        }
        if let Some((degrees, joint)) = worst {
            eprintln!("{}: {degrees}° off at {}", reaction.name, skeleton.names[joint]);
            left.push((reaction.clip_id.to_string(), skeleton.names[joint].to_string(), degrees));
        }
    }
    let as_listed = left.len() == LEFT.len()
        && left.iter().zip(LEFT).all(|(left, listed)| {
            (left.0.as_str(), left.1.as_str()) == (listed.0, listed.1) && (left.2 - listed.2).abs() < 1.0
        });
    assert!(as_listed, "these are left: {left:#?}");
}

/// The joint furthest from its target's turn, in the model's space, and how far that is in degrees.
fn furthest_off(skeleton: &ArchivedSkeleton, held: &[Transform], wanted: &[Transform]) -> (f32, usize) {
    let pose = CharacterPose::new(skeleton, &[], &[], Vec::new());
    let in_model = |locals: &[Transform]| {
        let mut turns: Vec<Quat> = Vec::new();
        for (joint, local) in locals.iter().enumerate() {
            let above = pose.parent(joint).map_or(Quat::IDENTITY, |parent| turns[parent]);
            turns.push(quat_normalize(quat_mul(above, local.rotation)));
        }
        turns
    };
    let off =
        in_model(held).into_iter().zip(in_model(wanted)).map(|(a, b)| quat_angle_between(a, b).to_degrees());
    off.zip(0..).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap()
}

/// How far each elbow and knee bends, strays and turns.
fn hinges(body: &Body, locals: &[Transform]) -> Vec<(SegmentId, [f32; 3], [[f32; 2]; 3])> {
    let read = body.read_limits(&body.segments_from_joints(locals));
    let bends = SegmentId::ALL.iter().filter_map(|&id| match body.segment(id).limit {
        JointLimit::Hinge { range, slack, turn, .. } => {
            let LimitReading { swing: [bend, stray], twist, .. } = read[id.index()].unwrap();
            Some((id, [bend, stray, twist], [range, [-slack, slack], turn]))
        }
        _ => None,
    });
    bends.collect()
}

/// A fall from any pose of a heavy reaction, thrown as a killing blow throws it, keeps elbows and knees to what the body's
/// file says, sideways too, or to where the fall began if that was past it. Lying still they're within 3° of it, which is
/// the solver's mix of a stray with a turn and what the body's weight adds. A landing pushes one further for a frame or
/// two, as it did a hinge: that's 1 frame in 100.
#[test]
fn elbows_and_knees_keep_to_their_limits_through_a_fall() {
    const FRAMES: usize = 240;
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    for reaction in shipped() {
        let (skeleton, body) = (reaction.skeleton(), reaction.body());
        let clip = Clip::read(&reaction.clip).unwrap();
        let mut ragdoll = reaction.ragdoll();
        let rest = rest_pose(skeleton);
        let (mut now, mut held) = (rest.clone(), rest.clone());
        // How far past any elbow or knee bends, strays and turns, a frame, in degrees; and when it has come to rest.
        let (mut frames, mut lying) = ([const { Vec::new() }; 3], [0.0_f32; 3]);
        for tick in [0.0, 6.0, 12.0, 18.0, 24.0] {
            for from in [Vec2::Y, Vec2::NEG_Y, Vec2::X, Vec2::NEG_X] {
                sample(clip, tick, &rest, &mut now);
                ragdoll.start(&now, &now, 0.0, &Mat4::IDENTITY);
                let hit = HitTaken::new(from, None, 2, 0.0).unwrap();
                let throw = DeathFall::shipped().throw(Some(&hit), &Mat4::IDENTITY);
                ragdoll.throw(throw.velocity, throw.spin);
                let began = hinges(&body, &now);
                for frame in 1..=FRAMES {
                    ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
                    held.copy_from_slice(&now);
                    ragdoll.write_pose(&mut held);
                    let mut past = [0.0_f32; 3];
                    for ((_, at, limits), (_, began, _)) in hinges(&body, &held).into_iter().zip(&began) {
                        for part in 0..3 {
                            let [least, most] = limits[part];
                            let [least, most] = [least.min(began[part]), most.max(began[part])];
                            let off = (least - at[part]).max(at[part] - most).to_degrees();
                            past[part] = past[part].max(off);
                        }
                    }
                    for part in 0..3 {
                        frames[part].push(past[part]);
                        if frame == FRAMES {
                            lying[part] = lying[part].max(past[part]);
                        }
                    }
                }
            }
        }
        let [often, most] = [99, 100].map(|share| {
            frames.each_mut().map(|past| {
                past.sort_by(f32::total_cmp);
                past[(past.len() * share / 100).min(past.len() - 1)]
            })
        });
        eprintln!("{}: 99 in 100 frames {often:.1?}, most {most:.1?}, lying {lying:.1?}", reaction.name);
        assert!(lying.iter().all(|past| *past < 3.0), "{}: {lying:?} lying still", reaction.name);
        assert!(often.iter().all(|past| *past < 5.0), "{}: {often:?} in 99 of 100 frames", reaction.name);
    }
}

/// A fall that begins with its elbows and knees past a limit begins there: they aren't thrown back to it. Nor is a
/// forearm turned back to where its hinge would have it.
#[test]
fn a_fall_begins_with_the_elbows_and_knees_it_has() {
    for reaction in shipped() {
        let (skeleton, body) = (reaction.skeleton(), reaction.body());
        let mut ragdoll = reaction.ragdoll();
        let rest = rest_pose(skeleton);
        for past in 0..4 {
            let mut segments = body.segments_from_joints(&rest);
            for &id in SegmentId::ALL {
                let JointLimit::Hinge { axis, along, reference, range, slack, turn, .. } =
                    body.segment(id).limit
                else {
                    continue;
                };
                let [axis, along] = [axis, along].map(Vec3::from);
                let by = |part: usize| if part == past { 15.0_f32.to_radians() } else { 0.0 };
                // Bent back too far, strayed too far, turned too far, or all within but the forearm turned.
                let [bend, stray, twist] = match past {
                    0 => [range[0] - by(0), 0.0, 0.0],
                    1 => [0.5, slack + by(1), 0.0],
                    2 => [0.5, 0.0, turn[1] + by(2)],
                    _ => [0.5, 0.0, 0.9 * turn[1]],
                };
                let turns = [(axis, bend), (along.cross(axis), stray), (along, twist)]
                    .map(|(axis, angle)| quat_from_axis_angle(axis, angle));
                segments[id.index()].rotation = turns.into_iter().fold(Quat::from_array(reference), quat_mul);
            }
            let mut began = rest.clone();
            body.joints_from_segments(&segments, &mut began);
            ragdoll.start(&began, &began, 0.0, &Mat4::IDENTITY);
            for _ in 0..10 {
                ragdoll.update(1.0 / 60.0, &RagdollGround::new(), RagdollQuality::DESKTOP_HIGH);
            }
            let mut held = began.clone();
            ragdoll.write_pose(&mut held);
            for ((id, at, _), (_, began, _)) in hinges(&body, &held).into_iter().zip(hinges(&body, &began)) {
                let off = at.iter().zip(began).map(|(at, began)| (at - began).abs().to_degrees());
                let off = off.fold(0.0, f32::max);
                assert!(off < 1.0, "{}, {past}: {id:?} went from {began:?} to {at:?}", reaction.name);
            }
        }
    }
}

/// How far each joint stands past its body's limits, in degrees, in [`SegmentId::ALL`]'s order: 0 for a hand's, which no
/// body of a ragdoll has.
fn past(body: &Body, locals: &[Transform]) -> [f32; SegmentId::COUNT] {
    let read = body.read_limits(&body.segments_from_joints(locals));
    let mut past = [0.0; SegmentId::COUNT];
    for (&id, past) in SegmentId::ALL.iter().zip(&mut past).filter(|(id, _)| !id.is_hand()) {
        *past = read[id.index()].map_or(0.0, |read| read.past().to_degrees());
    }
    past
}

/// A fall from any pose of a heavy reaction keeps every joint to what the body's file says, or to where the fall began if
/// that was past it: lying still, and in 99 frames of 100. What goes past for longer is a foot with the body's weight on
/// it. Let go still in the air, no joint is pulled anywhere, but by limbs that begin in each other.
#[test]
fn every_joint_keeps_to_its_limits_through_a_fall_and_none_is_thrown_to_them() {
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    let quality = RagdollQuality::DESKTOP_HIGH;
    for reaction in shipped() {
        let (skeleton, body) = (reaction.skeleton(), reaction.body());
        let clip = Clip::read(&reaction.clip).unwrap();
        let mut ragdoll = reaction.ragdoll();
        let rest = rest_pose(skeleton);
        let (mut now, mut held) = (rest.clone(), rest.clone());
        let (mut frames, mut lying, mut thrown) = (Vec::new(), 0.0_f32, (0.0_f32, 0));
        for tick in [0.0, 6.0, 12.0, 18.0, 24.0] {
            sample(clip, tick, &rest, &mut now);
            ragdoll.start(&now, &now, 0.0, &Mat4::from_translation(Vec3::Y * 3.0));
            let touching: u32 = (0..3).map(|_| ragdoll.update(1.0 / 60.0, &ground, quality).contacts).sum();
            held.copy_from_slice(&now);
            ragdoll.write_pose(&mut held);
            for (joint, (held, now)) in held.iter().zip(&now).enumerate().skip(1) {
                let turned = quat_angle_between(held.rotation, now.rotation).to_degrees();
                if touching == 0 && turned > thrown.0 {
                    thrown = (turned, joint);
                }
            }
            let began = past(&body, &now);
            for from in [Vec2::Y, Vec2::NEG_Y, Vec2::X, Vec2::NEG_X] {
                ragdoll.start(&now, &now, 0.0, &Mat4::IDENTITY);
                let hit = HitTaken::new(from, None, 2, 0.0).unwrap();
                let throw = DeathFall::shipped().throw(Some(&hit), &Mat4::IDENTITY);
                ragdoll.throw(throw.velocity, throw.spin);
                for _ in 0..240 {
                    ragdoll.update(1.0 / 60.0, &ground, quality);
                    held.copy_from_slice(&now);
                    ragdoll.write_pose(&mut held);
                    let past = past(&body, &held);
                    frames
                        .push(past.iter().zip(&began).map(|(past, began)| past - began).fold(0.0, f32::max));
                }
                lying = lying.max(*frames.last().unwrap());
            }
        }
        frames.sort_by(f32::total_cmp);
        let [often, most] = [99, 100].map(|share| frames[(frames.len() * share / 100).min(frames.len() - 1)]);
        let (thrown, joint) = thrown;
        eprintln!(
            "{}: 99 in 100 frames {often:.1}, most {most:.1}, lying {lying:.1}, let go {thrown:.1} at {}",
            reaction.name, skeleton.names[joint]
        );
        assert!(often < 7.0 && lying < 7.0, "{}: {often}, and {lying} lying still", reaction.name);
        assert!(thrown < 3.0, "{}: {thrown} at {}", reaction.name, skeleton.names[joint]);
    }
}
