//! Every shipped enemy kind's heavy reactions held on its powered ragdoll (M6 A12): the clips they really play, from
//! their first tick, on the profiles they are really cooked. `ragdoll_profiles.rs` drives toward a pose near the rest,
//! which no joint's limit stands in the way of. A reaction's own pose can, and then the body is handed back off it, with
//! what it holds.

#![expect(clippy::print_stderr, reason = "how far off each is, is the figure owed")]

#[path = "support/characters.rs"]
mod characters;

use std::fs;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use characters::{TestDir, aligned, characters, content, cook_tree, files_under};
use sapphire_anim::{CharacterPose, HitTaken, Transform, rest_pose, sample};
use sapphire_assets::AssetId;
use sapphire_assets::clip::Clip;
use sapphire_assets::physique::body_on;
use sapphire_assets::ragdoll::CookedRagdoll;
use sapphire_assets::skeleton::{ArchivedSkeleton, Skeleton};
use sapphire_body::{Body, JointLimit, LimitReading, Physique, SegmentId};
use sapphire_math::det::{
    quat_angle_between, quat_conjugate, quat_from_axis_angle, quat_mul, quat_normalize, quat_rotate, spin,
};
use sapphire_math::{Mat4, Quat, Vec2, Vec3};
use sapphire_moves::{EnemyDocument, MoveSetDocument};
use sapphire_pipeline::cook::Cook;
use sapphire_pipeline::meta::{self, sidecar_path};
use sapphire_ragdoll::{
    DeathFall, Ragdoll, RagdollGround, RagdollProfile, RagdollQuality, RagdollReactions, RagdollShape,
    ReactionTiming,
};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_time::FixedStepDriver;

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

/// A mesh with a body and a ragdoll, and every clip on its skeleton.
struct Character {
    name: String,
    skeleton: AlignedVec,
    ragdoll: AlignedVec,
    body: AlignedVec,
    rig: AssetId,
    clips: Vec<(String, AlignedVec)>,
}

/// Every heavy reaction and every character, cooked once for the whole binary.
struct Shipped {
    /// Kinds that share a skeleton share their reactions.
    reactions: Vec<Reaction>,
    characters: Vec<Character>,
}

fn shipped() -> &'static Shipped {
    static SHIPPED: OnceLock<Shipped> = OnceLock::new();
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
        let named = |ending: &'static str| {
            let is =
                move |path: &std::path::Path| path.extension().is_some_and(|extension| extension == ending);
            report.assets.iter().filter(move |asset| is(&asset.output)).map(|asset| {
                let name = asset.output.file_stem().unwrap().to_str().unwrap().to_owned();
                (name, aligned(&fs::read(&asset.output).unwrap()))
            })
        };
        let clips: Vec<_> = named("sclip").collect();
        let on = |rig: AssetId| {
            let on = clips
                .iter()
                .filter(|clip| Clip::read(&clip.1).unwrap().skeleton.as_ref().is_some_and(|on| *on == rig));
            on.map(|(name, clip)| (name.clone(), aligned(clip))).collect()
        };
        let characters = named("sphysique").map(|(name, body)| {
            let rig = Physique::read(&body).unwrap().to_native().rig;
            let [skeleton, ragdoll] = [rig, CookedRagdoll::id(rig)].map(cooked);
            Character { name, skeleton, ragdoll, body, rig, clips: on(rig) }
        });
        Shipped { characters: characters.collect(), reactions }
    })
}

/// A mesh's body, on its skeleton.
fn body_of(body: &[u8], rig: AssetId, skeleton: &ArchivedSkeleton) -> Arc<Body> {
    let body = Physique::read(body).unwrap().to_native();
    Arc::new(body_on(body, rig, skeleton).unwrap().unwrap())
}

/// The same with no joint that comes to rest anywhere, for what a ragdoll's limits and sockets do by themselves.
fn body_without_rests(body: &[u8], rig: AssetId, skeleton: &ArchivedSkeleton) -> Arc<Body> {
    let mut body = Physique::read(body).unwrap().to_native();
    body.segments.iter_mut().for_each(|segment| segment.rest = None);
    Arc::new(body_on(body, rig, skeleton).unwrap().unwrap())
}

/// A ragdoll as a fight makes it: of its profile and `body`.
fn ragdoll_of(ragdoll: &[u8], skeleton: &ArchivedSkeleton, body: Arc<Body>) -> Ragdoll {
    let profile = CookedRagdoll::read(ragdoll).unwrap();
    let profile = RagdollProfile::from_cooked(profile, skeleton.len()).unwrap();
    let pose = CharacterPose::new(skeleton, &[], &[], Vec::new());
    Ragdoll::new(&profile, body, &pose).unwrap()
}

impl Reaction {
    fn skeleton(&self) -> &ArchivedSkeleton {
        Skeleton::read(&self.skeleton).unwrap()
    }

    fn body(&self) -> Arc<Body> {
        body_of(&self.body, self.rig, self.skeleton())
    }

    fn ragdoll(&self) -> Ragdoll {
        ragdoll_of(&self.ragdoll, self.skeleton(), self.body())
    }
}

/// The reactions that are handed back off their pose, as their count runs out: the clip, the worst part, and its degrees
/// from the blow that leaves it furthest. No limit keeps one there: a ragdoll's open as far as its target goes.
///
/// - A warrior staggered from in front. The blow throws its head and chest 25 cm and 39° off as its clip moves on, and
///   it's back 2 ticks too late. What's furthest by then is the sword's hand, which goes on coming home.
/// - A boss staggered from in front, 57 mm and 4.6° off and a tick short of back. It's near its pose at tick 8 too,
///   on its way out.
const LEFT: &[(&str, &str, f32)] = &[
    ("22a06a5f-cb91-59ab-a603-d5d9c1a411d0", "handslot.r", 7.9),
    ("6c067cf8-3326-5673-a760-e33e31d4134f", "head", 4.6),
];

/// The blows whose hand-back the frame rate moves by more than 2 ticks: the clip, which both lancers play, where they came
/// from, and by how many at most. As they come home, one part turns out again, and further at 144 frames a second than at
/// 60. So at 144 they're back when it is.
const ON_THE_EDGE: (&str, [Vec2; 2], f64) =
    ("3c2a6e27-178a-50b6-9a71-f75a950febf9", [Vec2::X, Vec2::NEG_X], 4.0);

/// How a reaction was handed back.
struct HandedBack {
    /// The tick of its clip, which the blow struck on its first.
    tick: f64,
    /// Whether it was back, or its count ran out.
    back: bool,
    /// How far its bodies were off, in metres and in radians.
    off: (f32, f32),
    /// The furthest any body then showed off its clip until the hand-back was over, as shares of near.
    shows: f32,
}

/// A reaction struck from `from` on its clip's first tick, driven until it's back as the stage judges it
/// ([`Ragdoll::is_back`]) or its count runs out, and on while its clip is blended over it. Each frame is as many ticks as
/// `next` says. `held` is its pose as it's handed back, beside `now`, its clip's.
fn struck(
    reaction: &Reaction,
    ragdoll: &mut Ragdoll,
    from: Vec2,
    next: &mut dyn FnMut() -> f64,
    [now, held]: [&mut Vec<Transform>; 2],
) -> HandedBack {
    let reactions = RagdollReactions::shipped();
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: -5.0 });
    let clip = Clip::read(&reaction.clip).unwrap();
    let rest = rest_pose(reaction.skeleton());
    // Moving as `keep_motion` has it: from the pose it holds, still.
    sample(clip, 0.0, &rest, now);
    ragdoll.start_powered((now, now, 0.0), &Mat4::IDENTITY, &Mat4::IDENTITY, reactions.drives());
    let blow = reactions.strike(&HitTaken::new(from, None, 2, 0.0).unwrap(), &Mat4::IDENTITY);
    ragdoll.strike(blow.velocity, blow.spin);
    let ReactionTiming { least, count } = reactions.timing(reaction.lands.is_some());
    let anchor = reaction.lands.unwrap_or(0);
    let [least, count] = [anchor + least, anchor + count].map(f64::from);
    let frame = |ragdoll: &mut Ragdoll, tick: f64, ticks: f64, now: &mut Vec<Transform>| {
        sample(clip, tick as f32, &rest, now);
        ragdoll.drive_toward(now, &Mat4::IDENTITY);
        ragdoll.update((ticks / 60.0) as f32, &ground, RagdollQuality::DESKTOP_HIGH);
    };
    let (mut tick, mut back) = (0.0, false);
    while !back && tick < count {
        let ticks = next();
        tick += ticks;
        frame(ragdoll, tick, ticks, now);
        back = tick >= least && ragdoll.is_back(reactions);
    }
    held.clone_from(now);
    ragdoll.write_pose(held);
    let off = ragdoll.off_target();

    let (mut shows, mut since, mut then) = (0.0_f32, 0.0, now.clone());
    while since < f64::from(reactions.hand_back) {
        let (far, turned) = ragdoll.off_target();
        let share = (far / reactions.near).max(turned / reactions.near_degrees.to_radians());
        // The blend takes away as much of it as has passed of the hand-back.
        shows = shows.max(share * (1.0 - since as f32 / reactions.hand_back as f32));
        let ticks = next();
        since += ticks;
        frame(ragdoll, tick + since, ticks, &mut then);
    }
    HandedBack { tick, back, off, shows }
}

const SIDES: [Vec2; 4] = [Vec2::Y, Vec2::NEG_Y, Vec2::X, Vec2::NEG_X];

#[test]
fn every_heavy_reaction_is_back_on_its_pose_when_it_is_handed_back() {
    let reactions = RagdollReactions::shipped();
    let mut left = Vec::new();
    for reaction in &shipped().reactions {
        let skeleton = reaction.skeleton();
        let mut ragdoll = reaction.ragdoll();
        let [mut now, mut held] = [(); 2].map(|()| rest_pose(skeleton));
        let mut worst: Option<(f32, usize)> = None;
        for from in SIDES {
            let HandedBack { tick, back, off, shows } =
                struck(reaction, &mut ragdoll, from, &mut || 1.0, [&mut now, &mut held]);
            if !back {
                let off = furthest_off(skeleton, &held, &now);
                worst = Some(worst.map_or(off, |worst| if off.0 > worst.0 { off } else { worst }));
            }
            eprintln!(
                "{} from {from}: {} at {tick}, {:.0} mm of {} and {:.1}° of {} off, then {shows:.2} of that at most",
                reaction.name,
                if back { "back" } else { "out of time" },
                1e3 * off.0,
                1e3 * reactions.near,
                off.1.to_degrees(),
                reactions.near_degrees,
            );
        }
        if let Some((degrees, joint)) = worst {
            left.push((reaction.clip_id.to_string(), skeleton.names[joint].to_string(), degrees));
        }
    }
    let as_listed = left.len() == LEFT.len()
        && left.iter().zip(LEFT).all(|(left, listed)| {
            (left.0.as_str(), left.1.as_str()) == (listed.0, listed.1) && (left.2 - listed.2).abs() < 1.0
        });
    assert!(as_listed, "these are left: {left:#?}");
}

/// Even frames, by how many there are a second, and how far off its clip a reaction may show from the hand-back on, as a
/// share of near. At 20, 45 and 90 its clip takes off just as one is handed back. At the others it stays within near, and
/// the bound has a little room for another platform's last bits.
const EVEN: [(f64, f32); 7] =
    [(20.0, 1.4), (24.0, 1.05), (30.0, 1.05), (45.0, 1.15), (60.0, 1.05), (90.0, 1.1), (144.0, 1.05)];

/// A reaction is handed back at the same time at 30, 60 or 144 even frames a second, within 2 ticks, which is one frame at
/// 30. And one that's said to be back is, from there on, as near its clip as [`EVEN`] says, however it goes on reeling.
#[test]
fn a_reaction_is_back_as_soon_at_30_60_and_144_frames_a_second_and_stays_so() {
    let mut most = EVEN.map(|_| (0.0_f32, String::new()));
    for reaction in &shipped().reactions {
        let mut ragdoll = reaction.ragdoll();
        let [mut now, mut held] = [(); 2].map(|()| rest_pose(reaction.skeleton()));
        for from in SIDES {
            let mut at = [0.0; EVEN.len()];
            for (((rate, _), most), at) in EVEN.iter().zip(&mut most).zip(&mut at) {
                let struck = struck(reaction, &mut ragdoll, from, &mut || 60.0 / rate, [&mut now, &mut held]);
                *at = struck.tick;
                if struck.back && struck.shows > most.0 {
                    *most = (struck.shows, format!("{} from {from} at {:.1}", reaction.name, struck.tick));
                }
            }
            eprintln!("{} from {from}: handed back at {at:.1?}", reaction.name);
            let at_60 = at[4];
            let apart = [at[2], at[6]].into_iter().fold(0.0, |most: f64, at| most.max((at - at_60).abs()));
            let edge = reaction.clip_id.to_string() == ON_THE_EDGE.0 && ON_THE_EDGE.1.contains(&from);
            assert!(apart <= if edge { ON_THE_EDGE.2 } else { 2.0 }, "{} from {from}: {at:?}", reaction.name);
        }
    }
    for ((rate, bound), most) in EVEN.iter().zip(&most) {
        eprintln!("{rate} a second: {:.2} of near at most, {}", most.0, most.1);
        assert!(most.0 <= *bound, "{rate}: {most:?}");
    }
}

/// How long the frames are, in ticks.
#[derive(Clone, Copy)]
struct Frames {
    /// As many a second, each up to `wander` of its length longer or shorter.
    rate: f64,
    wander: f64,
    /// One in eight is a hitch of 4 ticks.
    hitches: bool,
    /// By the game's own clock, which steps at most 4 ticks a frame and drops the rest.
    clock: bool,
}

impl Frames {
    /// The same for the same `run`.
    fn lengths(self, run: u64) -> impl FnMut() -> f64 {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(run + 1) | 1;
        let mut clock = FixedStepDriver::default();
        let mut seen = 0.0;
        let mut now = move |seconds: f64| {
            let _steps = clock.advance(Duration::from_secs_f64(seconds));
            let now = clock.ticks() as f64 + f64::from(clock.alpha());
            now - std::mem::replace(&mut seen, now)
        };
        // Each run begins elsewhere between two ticks.
        now((run % 16) as f64 / 16.0 / 60.0);
        move || {
            let mut random = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 11) as f64 / (1_u64 << 53) as f64
            };
            let (longer, hitch) = (random() * 2.0 - 1.0, random());
            let seconds = (1.0 + self.wander * longer) / self.rate;
            match self {
                Self { hitches: true, .. } if hitch < 0.125 => 4.0,
                Self { clock: true, .. } => now(seconds),
                _ => seconds * 60.0,
            }
        }
    }

    /// Every reaction from every side, over `runs` of these frames: how many ran out of time, and the furthest off its
    /// clip that one which was back then showed.
    fn strike(self, runs: u64) -> (u32, (f32, String)) {
        let (mut late, mut most) = (0, (0.0_f32, String::new()));
        for reaction in &shipped().reactions {
            let mut ragdoll = reaction.ragdoll();
            let [mut now, mut held] = [(); 2].map(|()| rest_pose(reaction.skeleton()));
            for (from, run) in SIDES.into_iter().flat_map(|from| (0..runs).map(move |run| (from, run))) {
                let mut next = self.lengths(run);
                let HandedBack { tick, back, shows, .. } =
                    struck(reaction, &mut ragdoll, from, &mut next, [&mut now, &mut held]);
                late += u32::from(!back);
                if back && shows > most.0 {
                    most = (shows, format!("{} from {from}, run {run}, at {tick:.1}", reaction.name));
                }
            }
        }
        (late, most)
    }
}

/// By uneven frames a reaction that's back can show further off than near, and this is how far, with a little to spare.
/// Its body is near and slow as it's judged, and then its clip takes off: over a long frame the clip's own speed is only
/// known on average.
#[test]
fn a_reaction_that_is_back_by_uneven_frames_strays_so_far() {
    let uneven = Frames { rate: 60.0, wander: 0.15, hitches: false, clock: false };
    for (what, frames, bound) in [
        ("60 a second, 15% uneven", uneven, 1.2),
        ("30 a second, 15% uneven", Frames { rate: 30.0, ..uneven }, 1.4),
        ("24 a second, 15% uneven", Frames { rate: 24.0, ..uneven }, 2.2),
        ("60 a second with hitches", Frames { wander: 0.0, hitches: true, ..uneven }, 2.6),
        ("30 a second by the game's clock", Frames { rate: 30.0, wander: 0.0, clock: true, ..uneven }, 1.2),
    ] {
        let (late, most) = frames.strike(64);
        eprintln!("{what}: {late} late, {:.2} of near at most, {}", most.0, most.1);
        assert!(most.0 <= bound, "{what}: {most:?}");
    }
}

/// On a slow phone a frame is as long as a ragdoll steps at most, or cut to that, and reactions still come back: of 576, no
/// more than these run out of time. Even frames are 4 ticks each, so a reaction is judged only a few times.
#[test]
fn a_reaction_by_the_games_clock_at_15_frames_a_second_is_seldom_late() {
    for (wander, most) in [(0.0, 100), (0.02, 50), (0.05, 40)] {
        let (late, _) = Frames { rate: 15.0, wander, hitches: false, clock: true }.strike(16);
        eprintln!("{}% uneven: {late} late", wander * 100.0);
        assert!(late <= most, "{late} are late with frames {}% uneven", wander * 100.0);
    }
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
    for reaction in &shipped().reactions {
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
/// forearm turned back to where its hinge would have it. A foot that sinks to its rest would turn its shin the other way.
#[test]
fn a_fall_begins_with_the_elbows_and_knees_it_has() {
    for reaction in &shipped().reactions {
        let skeleton = reaction.skeleton();
        let body = body_without_rests(&reaction.body, reaction.rig, skeleton);
        let mut ragdoll = ragdoll_of(&reaction.ragdoll, skeleton, body.clone());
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
/// it. Let go still in the air, no joint is pulled anywhere, but by limbs that begin in each other, and a foot to its rest.
#[test]
fn every_joint_keeps_to_its_limits_through_a_fall_and_none_is_thrown_to_them() {
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    let quality = RagdollQuality::DESKTOP_HIGH;
    for reaction in &shipped().reactions {
        let (skeleton, body) = (reaction.skeleton(), reaction.body());
        let clip = Clip::read(&reaction.clip).unwrap();
        let mut ragdoll = reaction.ragdoll();
        let restless = body_without_rests(&reaction.body, reaction.rig, skeleton);
        let mut restless = ragdoll_of(&reaction.ragdoll, skeleton, restless);
        let rest = rest_pose(skeleton);
        let (mut now, mut held) = (rest.clone(), rest.clone());
        let (mut frames, mut lying, mut thrown) = (Vec::new(), 0.0_f32, (0.0_f32, 0));
        for tick in [0.0, 6.0, 12.0, 18.0, 24.0] {
            sample(clip, tick, &rest, &mut now);
            restless.start(&now, &now, 0.0, &Mat4::from_translation(Vec3::Y * 3.0));
            let work = [(); 3].map(|()| restless.update(1.0 / 60.0, &ground, quality));
            let touching: u32 = work.iter().map(|work| work.contacts + work.waiting).sum();
            held.copy_from_slice(&now);
            restless.write_pose(&mut held);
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

/// Three falls in which the look-dev character came to lie on an arm that its weight held 8° to 16° past its elbow's limit,
/// pushed sideways or folded shut: the worst of 10,392, from every clip of every skeleton. The solver's passes for a joint
/// that's past its limit bring each back, on every tier. They stop at 3°, and it may rest a little over that.
#[test]
fn an_elbow_under_a_body_comes_back_to_its_limit() {
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    let character = shipped().characters.iter().find(|character| character.name == "character").unwrap();
    let skeleton = Skeleton::read(&character.skeleton).unwrap();
    let body = body_of(&character.body, character.rig, skeleton);
    let mut ragdoll = ragdoll_of(&character.ragdoll, skeleton, body.clone());
    let rest = rest_pose(skeleton);
    let (mut now, mut held) = (rest.clone(), rest.clone());
    for (named, tick, from) in [
        ("Rig_Medium_MovementAdvanced.Running_Strafe_Right", 36.0, Vec2::NEG_Y),
        ("reaction_land", 6.0, Vec2::NEG_X),
        ("strafe_left", 7.0, Vec2::NEG_Y),
    ] {
        // A clip whose name another skeleton's has too is named with its ID, after a dot.
        let is = |name: &str| name.strip_prefix(named).is_some_and(|id| id.is_empty() || id.starts_with('.'));
        let (_, clip) = character.clips.iter().find(|(name, _)| is(name)).unwrap();
        sample(Clip::read(clip).unwrap(), tick, &rest, &mut now);
        let began = past(&body, &now);
        for quality in [RagdollQuality::DESKTOP_HIGH, RagdollQuality::DESKTOP_LOW, RagdollQuality::MOBILE_LOW]
        {
            ragdoll.start(&now, &now, 0.0, &Mat4::IDENTITY);
            let hit = HitTaken::new(from, None, 2, 0.0).unwrap();
            let throw = DeathFall::shipped().throw(Some(&hit), &Mat4::IDENTITY);
            ragdoll.throw(throw.velocity, throw.spin);
            for _ in 0..240 {
                ragdoll.update(1.0 / 60.0, &ground, quality);
            }
            assert!(ragdoll.is_asleep(), "{named}, {quality:?}");
            held.copy_from_slice(&now);
            ragdoll.write_pose(&mut held);
            let past = past(&body, &held);
            for elbow in [SegmentId::LeftForearm, SegmentId::RightForearm] {
                let by = past[elbow.index()] - began[elbow.index()];
                eprintln!("{named} at {tick}, {quality:?}: {elbow:?} {by:.1}° past");
                assert!(by < 5.0, "{named}, {quality:?}: {elbow:?} lies {by}° past its limit");
            }
        }
    }
}

/// Of anybody who falls with nothing under them, both feet come to where their body says they rest, from how the skeleton
/// has them.
#[test]
fn a_foot_in_the_air_rests_where_its_body_says() {
    for character in &shipped().characters {
        let skeleton = Skeleton::read(&character.skeleton).unwrap();
        let body = body_of(&character.body, character.rig, skeleton);
        let mut ragdoll = ragdoll_of(&character.ragdoll, skeleton, body.clone());
        let mut held = rest_pose(skeleton);
        ragdoll.start(&held, &held, 0.0, &Mat4::IDENTITY);
        for _ in 0..90 {
            ragdoll.update(1.0 / 60.0, &RagdollGround::new(), RagdollQuality::MOBILE_LOW);
        }
        ragdoll.write_pose(&mut held);
        let segments = body.segments_from_joints(&held);
        for id in [SegmentId::LeftFoot, SegmentId::RightFoot] {
            let rest = body.segment(id).rest.unwrap();
            let off =
                quat_angle_between(segments[id.index()].rotation, Quat::from_array(rest.turn)).to_degrees();
            eprintln!("{}: {id:?} {off:.2}° from its rest, {:.1} N m/rad", character.name, rest.stiffness);
            assert!(off < 2.0, "{}: {id:?} is {off}° from its rest", character.name);
        }
    }
}

/// The weakest spring that a document may give a foot, a tenth of the cook's, doesn't swing it past its rest by over 5%.
#[test]
fn a_foot_on_the_weakest_spring_hardly_swings_past() {
    for character in &shipped().characters {
        let skeleton = Skeleton::read(&character.skeleton).unwrap();
        let mut body = Physique::read(&character.body).unwrap().to_native();
        body.segments.iter_mut().filter_map(|segment| segment.rest.as_mut()).for_each(|rest| {
            rest.stiffness *= 0.1;
        });
        let body = Arc::new(body_on(body, character.rig, skeleton).unwrap().unwrap());
        let mut ragdoll = ragdoll_of(&character.ragdoll, skeleton, body.clone());
        let mut held = rest_pose(skeleton);
        let off = |held: &[Transform]| {
            let segments = body.segments_from_joints(held);
            [SegmentId::LeftFoot, SegmentId::RightFoot].map(|id| {
                let rest = Quat::from_array(body.segment(id).rest.unwrap().turn);
                spin(rest, segments[id.index()].rotation, 1.0)
            })
        };
        let began = off(&held);
        ragdoll.start(&held, &held, 0.0, &Mat4::IDENTITY);
        let mut past = 0.0_f32;
        for _ in 0..300 {
            ragdoll.update(1.0 / 60.0, &RagdollGround::new(), RagdollQuality::MOBILE_LOW);
            ragdoll.write_pose(&mut held);
            for (now, began) in off(&held).iter().zip(&began) {
                past = past.max(-now.dot(*began) / began.length_squared());
            }
        }
        eprintln!("{}: past its rest by {:.1}% at most", character.name, past * 100.0);
        assert!(past < 0.05, "{}: {past}", character.name);
    }
}

/// Limbs that a fall begins in each other aren't thrown apart: from every such moment of every clip, no body turns by more
/// than 13° a frame, the most that one does whose fall begins clear, and no two stay in each other.
#[test]
fn limbs_that_begin_in_each_other_come_apart_gently() {
    let mut begun = 0;
    for character in &shipped().characters {
        let skeleton = Skeleton::read(&character.skeleton).unwrap();
        let body = body_of(&character.body, character.rig, skeleton);
        let mut ragdoll = ragdoll_of(&character.ragdoll, skeleton, body);
        let rest = rest_pose(skeleton);
        let mut now = rest.clone();
        let (mut own, mut worst, mut longest) = (0, (0.0_f32, String::new()), 0);
        for (name, clip) in &character.clips {
            let clip = Clip::read(clip).unwrap();
            for tick in (0..=clip.ticks.to_native()).step_by(5) {
                sample(clip, f32::from(tick), &rest, &mut now);
                ragdoll.start(&now, &now, 0.0, &Mat4::IDENTITY);
                let mut before: Vec<_> = ragdoll.bodies().collect();
                // And the three frames after, when they meet again.
                let (mut frames, mut clear) = (0, 0);
                while clear < 3 {
                    let work = ragdoll.update(1.0 / 60.0, &RagdollGround::new(), RagdollQuality::MOBILE_LOW);
                    if work.waiting > 0 {
                        frames += 1;
                        assert!(frames < 20, "{}: {name} at {tick}: still in each other", character.name);
                    } else if frames == 0 {
                        break;
                    } else {
                        clear += 1;
                    }
                    for ((_, is), (_, was)) in ragdoll.bodies().zip(&before) {
                        let turned = quat_angle_between(*was, is).to_degrees();
                        if turned > worst.0 {
                            worst = (turned, format!("{name} at {tick}"));
                        }
                    }
                    before = ragdoll.bodies().collect();
                }
                own += u32::from(frames > 0);
                longest = longest.max(frames);
            }
        }
        eprintln!(
            "{}: {own} begin in themselves, clear within {longest} frames, {:.1}° a frame at most, {}",
            character.name, worst.0, worst.1
        );
        assert!(worst.0 < 13.0, "{}: {worst:?}", character.name);
        begun += own;
    }
    assert!(begun > 100, "{begun}");
}

/// From any moment of any clip, a foot let go in the air sinks to its rest and doesn't snap there: against its shin it turns
/// by under 8° a frame. Where limbs begin in each other they part, so those poses are left out.
#[test]
fn a_foot_sinks_to_its_rest() {
    for character in &shipped().characters {
        let skeleton = Skeleton::read(&character.skeleton).unwrap();
        let body = body_of(&character.body, character.rig, skeleton);
        let mut ragdoll = ragdoll_of(&character.ragdoll, skeleton, body.clone());
        let rest = rest_pose(skeleton);
        let mut now = rest.clone();
        let mut worst = (0.0_f32, String::new());
        for (name, clip) in &character.clips {
            let clip = Clip::read(clip).unwrap();
            for tick in (0..=clip.ticks.to_native()).step_by(5) {
                sample(clip, f32::from(tick), &rest, &mut now);
                ragdoll.start(&now, &now, 0.0, &Mat4::IDENTITY);
                let mut held = now.clone();
                let mut before = body.segments_from_joints(&now);
                for _ in 0..6 {
                    let work =
                        ragdoll.update(1.0 / 60.0, &RagdollGround::new(), RagdollQuality::DESKTOP_HIGH);
                    if work.contacts + work.waiting > 0 {
                        break;
                    }
                    ragdoll.write_pose(&mut held);
                    let after = body.segments_from_joints(&held);
                    for id in [SegmentId::LeftFoot, SegmentId::RightFoot] {
                        let [was, is] = [&before, &after].map(|segments| segments[id.index()].rotation);
                        let turned = quat_angle_between(was, is).to_degrees();
                        if turned > worst.0 {
                            worst = (turned, format!("{id:?} in {name} at {tick}"));
                        }
                    }
                    before = after;
                }
            }
        }
        eprintln!("{}: a foot turns by {:.1}° a frame at most, {}", character.name, worst.0, worst.1);
        assert!(worst.0 < 8.0, "{}: {worst:?}", character.name);
    }
}

/// The feet of the heroine lying on her back, from every clip of hers, hang loosely down and not every way: 8 in 10 of them
/// between 0° and 26°. Without their springs that was from 40° up to 24° down.
#[test]
fn the_feet_of_somebody_lying_down() {
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    let hero = shipped().characters.iter().find(|character| character.name == "hero").unwrap();
    let skeleton = Skeleton::read(&hero.skeleton).unwrap();
    let body = body_of(&hero.body, hero.rig, skeleton);
    let mut ragdoll = ragdoll_of(&hero.ragdoll, skeleton, body.clone());
    let rest = rest_pose(skeleton);
    let (mut now, mut held) = (rest.clone(), rest.clone());
    let mut down = Vec::new();
    for (name, clip) in &hero.clips {
        let clip = Clip::read(clip).unwrap();
        for part in 0..8_u32 {
            sample(clip, (u32::from(clip.ticks.to_native()) * part / 8) as f32, &rest, &mut now);
            for from in [Vec2::Y, Vec2::NEG_Y, Vec2::X, Vec2::NEG_X] {
                ragdoll.start(&now, &now, 0.0, &Mat4::IDENTITY);
                let hit = HitTaken::new(from, None, 2, 0.0).unwrap();
                let throw = DeathFall::shipped().throw(Some(&hit), &Mat4::IDENTITY);
                ragdoll.throw(throw.velocity, throw.spin);
                let frames = (0..300).take_while(|_| {
                    ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
                    !ragdoll.is_asleep()
                });
                assert!(frames.count() < 300, "{name}, {part}: it never sleeps");
                held.copy_from_slice(&now);
                ragdoll.write_pose(&mut held);
                let segments = body.segments_from_joints(&held);
                let [lies, stands] = [Body::in_model(&segments), *body.rest()]
                    .map(|segments| segments[SegmentId::Chest.index()].rotation);
                let ahead = quat_rotate(quat_mul(lies, quat_conjugate(stands)), Vec3::Z);
                if ahead.y < 0.5 {
                    continue;
                }
                let read = body.read_limits(&segments);
                down.extend(
                    [SegmentId::LeftFoot, SegmentId::RightFoot]
                        .map(|id| read[id.index()].unwrap().swing[0].to_degrees()),
                );
            }
        }
    }
    down.sort_by(f32::total_cmp);
    let [least, half, most] = [1, 5, 9].map(|tenth| down[down.len() * tenth / 10]);
    eprintln!("{} feet: {least:.0}° down, {half:.0}°, {most:.0}°", down.len());
    assert!(down.len() > 100, "{}", down.len());
    assert!(least > 0.0 && most < 26.0, "{least}° to {most}°");
}

/// Whoever is let go still in the air, from anywhere in any clip on their skeleton, isn't turned by their own joints: each
/// socket is where the clip has it, past a neck, a clavicle or a helper in the spine, and each limit open as far. One foot
/// is, by 4°, in a defeat's clip that swings it some 160° by 47°: the solver's ellipse is a little inside the body's there.
/// Limbs that begin in each other part, so those poses are left out: at most half of a character's. Nor do these come to
/// rest anywhere: `a_foot_sinks_to_its_rest` has how that turns a foot.
#[test]
fn nobody_let_go_from_their_own_clips_is_thrown_by_their_joints() {
    let (mut ground, quality) = (RagdollGround::new(), RagdollQuality::DESKTOP_HIGH);
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: -50.0 });
    for character in &shipped().characters {
        let skeleton = Skeleton::read(&character.skeleton).unwrap();
        let body = body_without_rests(&character.body, character.rig, skeleton);
        let mut ragdoll = ragdoll_of(&character.ragdoll, skeleton, body);
        let rest = rest_pose(skeleton);
        let (mut now, mut held) = (rest.clone(), rest.clone());
        let (mut turns, mut worst, mut touched) = (Vec::new(), (0.0_f32, String::new()), 0);
        for (name, clip) in &character.clips {
            let clip = Clip::read(clip).unwrap();
            for tick in (0..=clip.ticks.to_native()).step_by(5) {
                sample(clip, f32::from(tick), &rest, &mut now);
                ragdoll.start(&now, &now, 0.0, &Mat4::IDENTITY);
                let work = [(); 2].map(|()| ragdoll.update(1.0 / 60.0, &ground, quality));
                let touching: u32 = work.iter().map(|work| work.contacts + work.waiting).sum();
                if touching > 0 {
                    touched += 1;
                    continue;
                }
                held.copy_from_slice(&now);
                ragdoll.write_pose(&mut held);
                let turned = held.iter().zip(&now).enumerate().skip(1).map(|(joint, (held, now))| {
                    (quat_angle_between(held.rotation, now.rotation).to_degrees(), joint)
                });
                let (turned, joint) = turned.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
                turns.push(turned);
                if turned > worst.0 {
                    worst = (turned, format!("{} in {name} at {tick}", skeleton.names[joint]));
                }
            }
        }
        turns.sort_by(f32::total_cmp);
        let often = turns.get(turns.len() * 9 / 10).copied().unwrap_or(0.0);
        eprintln!(
            "{}: {} clips, let go {} times and {touched} touching: 9 in 10 under {often:.2}, worst {:.2}, {}",
            character.name,
            character.clips.len(),
            turns.len(),
            worst.0,
            worst.1
        );
        assert!(
            turns.len() >= touched && turns.is_empty() == character.clips.is_empty(),
            "{}: {touched} left out of {}",
            character.name,
            touched + turns.len()
        );
        assert!(often < 0.1 && worst.0 < 5.0, "{}: {often}, and {worst:?}", character.name);
    }
}
