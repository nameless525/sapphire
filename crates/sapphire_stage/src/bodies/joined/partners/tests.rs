//! The heroine and Aster as they ship, cooked here, with their hair and skirts told of each other as they hold each other.
//!
//! **What it came to** when it was built (Desktop-High, each of the three holds with each two of them, ten seconds; the most
//! that a tail is in the other):
//!
//! - Told of nobody, 27 tails are in the other, by up to 68 mm. Told, five are, and all the rest are out to within a millimetre.
//!   Those five are where the hold leans on them: with no limits, neither theirs nor those of the bones before them, none is in by
//!   more than 1.5 mm. Two are of skirts 35 cm apart, as deep as 28 mm, and three side by side, as deep as 10.
//! - Shifting from side to side by 16 cm a second nothing else comes in but one strand of the heroine's, whose limits leave it 61
//!   mm in where it was 70.
//! - Nobody who came to rest untold stays awake for being told. Aster's skirt trembles by up to 0.9 mm a tick in most of them, as
//!   it does alone.
//! - The heroine's clearance, which turns her strands off her own clothes after that, is told too ([`clearance`]). Until it was,
//!   it turned some of them back into the other.
//! - Everybody else's is drawn within a millimetre and a half of where it's solved, though that's a step behind. So nobody needs to
//!   be told where the others are going to be.

use std::collections::BTreeSet;
use std::f32::consts::PI;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use sapphire_anim::{
    Bind, CharacterMotion, CharacterPose, Clip, Outside, Skeleton, SpringBones, SpringFrame, SpringQuality,
    SpringTuning,
};
use sapphire_assets::mesh::Mesh;
use sapphire_assets::physique::body_on;
use sapphire_assets::rig::CharacterRig;
use sapphire_body::{AnchorId, Physique};
use sapphire_contact::{ContactKind, GroupClock, Source};
use sapphire_interaction::{Caps, GroupSize, Groups, Hold, HoldContact, Who, Work};
use sapphire_math::det::{quat_from_axis_angle, sin};
use sapphire_math::{Affine3A, Quat};
use sapphire_pipeline::cook::{Cook, CookReport};
use sapphire_serialize::cooked::AlignedVec;

use super::*;
use crate::scene::joined::{EMBRACE, HoldBook};

#[path = "../../../../../../tools/sapphire_pipeline/tests/support/characters.rs"]
mod characters;
use characters::{TestDir, aligned, content, cook_tree, copy_source};

mod clearance;

const TICK: u64 = GroupClock::SUBTICKS as u64;

/// What ships of somebody.
struct Made {
    skeleton: AlignedVec,
    rig: AlignedVec,
    clip: AlignedVec,
    mesh: Mesh,
    body: Arc<Body>,
    motion: CharacterMotion,
}

/// The heroine and Aster.
fn made() -> &'static [Made; 2] {
    static MADE: OnceLock<[Made; 2]> = OnceLock::new();
    MADE.get_or_init(|| {
        let (tree, out) = (TestDir::new("partners"), TestDir::new("partners_cooked"));
        for source in [
            "lookdev/character/character.vrm",
            "lookdev/character/idle.keypose.ron",
            "lookdev/character/idle_combat.keypose.ron",
            "combat/hero/hero.vrm",
            // The second clip is hers as well, so it doesn't cook without her.
            "combat/wren/wren.vrm",
        ] {
            copy_source(source, &tree.0);
        }
        let report =
            cook_tree(&tree.0, &out.0, None, Cook::Desktop).unwrap_or_else(|error| panic!("{error:?}"));
        let aster = fs::read_to_string(content().join("combat/hero/hero.motion.ron")).expect("her motion");
        let aster = CharacterMotion::from_ron(&aster).expect("it reads");
        [
            someone(&report, "character", "idle", CharacterMotion::shipped().clone()),
            someone(&report, "hero", "idle_combat", aster),
        ]
    })
}

fn someone(report: &CookReport, name: &str, clip: &str, motion: CharacterMotion) -> Made {
    let read = |path: &Path| aligned(&fs::read(path).expect("cooked"));
    let all = |extension: &str| {
        let is_it = |path: &Path| path.extension().is_some_and(|it| it == extension);
        report.assets.iter().map(|asset| &asset.output).filter(|path| is_it(path)).collect::<Vec<_>>()
    };
    let named = |extension: &str| {
        let is_it = |path: &&&std::path::PathBuf| path.file_stem().is_some_and(|stem| stem == name);
        read(all(extension).iter().find(is_it).unwrap_or_else(|| panic!("{name}.{extension}")))
    };
    let physique = Physique::from_cooked(&named("sphysique")).expect("a profile");
    let id = physique.rig;
    let skeleton = read(&report.assets.iter().find(|asset| asset.id == id).expect("its skeleton").output);
    let on = Skeleton::read(&skeleton).expect("a skeleton");
    let body = Arc::new(body_on(physique, id, on).expect("it fits").expect("a body"));
    let clip = all("sclip").into_iter().map(|path| read(path)).find(|bytes| {
        let found = Clip::read(bytes).expect("a clip");
        found.name.as_str() == clip && found.check_skeleton(on).is_ok()
    });
    Made {
        rig: named("srig"),
        mesh: Mesh::from_cooked(&named("smesh")).expect("a mesh"),
        clip: clip.expect("its clip"),
        skeleton,
        body,
        motion,
    }
}

/// Somebody of [`made`] on the scene.
struct Someone {
    made: &'static Made,
    clip: &'static sapphire_anim::ArchivedClip,
    at: Frame,
    pose: CharacterPose,
    springs: SpringBones,
}

/// Some who hold each other, and everything of a frame that bears on their hair.
struct Scene {
    groups: Groups,
    work: Work,
    who: Vec<Someone>,
    ticks: f64,
    /// Ticks in a frame.
    step: u32,
    /// Whether they're told of each other, and whether their clips stand still.
    is_told: bool,
    is_still: bool,
    /// Whether one that jumps keeps its key.
    keeps_keys: bool,
}

fn hand(from: (usize, &str), to: (usize, &str), slide: f32) -> HoldContact {
    let [from, to] = [from, to].map(|(who, anchor)| (who, AnchorId::named(anchor).expect("a place")));
    let facing = slide > 0.0;
    HoldContact { from, to, kind: ContactKind::Touch, facing, slide, comes: 18, goes: 18, required: true }
}

fn embrace() -> Vec<HoldContact> {
    HoldBook::shipped().find(EMBRACE).expect("it ships").contacts().to_vec()
}

fn side_by_side() -> Vec<HoldContact> {
    vec![HoldContact { facing: false, ..hand((0, "palm_l"), (1, "palm_r"), 0.05) }]
}

impl Someone {
    fn new(made: &'static Made, at: Frame, quality: &SpringQuality) -> Self {
        let skeleton = Skeleton::read(&made.skeleton).expect("a skeleton");
        let rig = CharacterRig::read(&made.rig).expect("a rig");
        let whole = CharacterRig::from_cooked(&made.rig).expect("a rig");
        let binds = &made.mesh.skin.as_ref().expect("skinned").binds;
        let weights = vec![0.0; made.mesh.morph_targets.len()];
        let pose = CharacterPose::new(skeleton, binds, &whole.constraints, weights);
        let mut springs = SpringBones::new(rig, &pose).expect("hair");
        springs.set_tuning(made.motion.springs);
        springs.set_cloth(rig, &made.motion.cloth).expect("its chains");
        springs.set_substeps(quality.substeps);
        springs.set_cloth_iterations(quality.cloth.iterations_at(2.0, true));
        let springs = springs.with_heroine_clearance(&made.mesh, skeleton, rig);
        Self { made, clip: Clip::read(&made.clip).expect("a clip"), at, pose, springs }
    }

    fn draw(&mut self, ticks: f64, pose_moved: bool) {
        let world_from_model = Affine3A::from_rotation_translation(self.at.rotation, self.at.translation);
        let frame = SpringFrame { world_from_model, ticks, pose_moved, active: true, wind: Vec3::ZERO };
        let update = || self.springs.update(&mut self.pose, &frame).clearance_measures;
        let (_, heap) = sapphire_core::alloc::count_in_scope(update);
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(heap.allocations, 0, "a frame of anybody's hair takes nothing from the heap");
        }
    }
}

impl Scene {
    /// Two who stand at `places` and hold each other by `contacts`.
    fn new(who: [usize; 2], places: [(Vec3, f32); 2], contacts: Vec<HoldContact>) -> Self {
        let quality = SpringQuality::DESKTOP_HIGH;
        let who: Vec<_> = (who.iter().zip(places))
            .map(|(&who, (translation, yaw))| {
                let at = Frame { translation, rotation: quat_from_axis_angle(Vec3::Y, yaw) };
                Someone::new(&made()[who], at, &quality)
            })
            .collect();
        let size = GroupSize::Six;
        let mut groups = Groups::new(1, Caps { groups: 1, size, all_members: 6, responses: 1 });
        let hold = Hold::new(2, contacts).expect("a hold");
        let named: Vec<_> =
            (0..).zip(&who).map(|(number, one)| (Who { number, body: 0 }, &one.made.body)).collect();
        groups.hold(&hold, &named, Source::Authored).expect("they may");
        Self {
            groups,
            work: Work::new(size),
            who,
            ticks: 0.0,
            step: 1,
            is_told: true,
            is_still: false,
            keeps_keys: false,
        }
    }

    fn embrace(who: [usize; 2], apart: f32) -> Self {
        Self::new(who, [(Vec3::ZERO, 0.0), (Vec3::Z * apart, PI)], embrace())
    }

    /// Lets their hair and clothes turn and bend as far as they're pushed.
    fn let_loose(&mut self) {
        for one in &mut self.who {
            let tuning = one.made.motion.springs;
            one.springs.set_tuning(SpringTuning { swing_limit: PI, bend_limit: PI, ..tuning });
        }
    }

    fn beside(who: [usize; 2], apart: f32) -> Self {
        Self::new(who, [(Vec3::ZERO, 0.0), (Vec3::X * apart, 0.0)], side_by_side())
    }

    fn frame(&mut self) {
        self.ticks += f64::from(self.step);
        let Self { groups, work, who, ticks, step, is_told, is_still, keeps_keys, .. } = self;
        let passed = TICK * u64::from(*step);
        groups.settle(passed, |_, _| ());
        let group = &mut groups.groups()[0];
        let mut keys = [None; 2];
        group.members().for_each(|(key, who)| keys[who.number as usize] = Some(key));
        for (one, key) in who.iter_mut().zip(keys) {
            if !*is_still {
                one.pose.sample(one.clip, one.clip.position((*ticks as f32 / 60.0) % one.clip.duration()));
            }
            let clip = one.made.body.segments_from_joints(one.pose.locals());
            group.pose(key.expect("in"), one.at, (!*is_still).then_some((&clip, [1.0; 4])), passed);
        }
        group.solve(work);
        let shown: Vec<_> = (who.iter().zip(keys))
            .map(|(one, key)| {
                let key = key.expect("in");
                let model = Body::in_model(group.drawn(key).expect("posed"));
                Shown { key, body: Arc::clone(&one.made.body), at: one.at, model }
            })
            .collect();
        let is_new = group.is_drawn_anew();
        for (at, one) in who.iter_mut().enumerate() {
            if is_new {
                let drawn = group.drawn(shown[at].key).expect("posed");
                one.made.body.joints_from_segments(drawn, one.pose.locals_mut());
                one.pose.finish();
                one.springs.read_again();
            }
            if *is_told {
                let (group, own) = (group.key(), Some(&shown[at]));
                if *keeps_keys {
                    let others = shown.iter().filter(|other| other.key != shown[at].key);
                    let mut nearest = Nearest::of(group, own, others, one.springs.others());
                    nearest.others.iter_mut().for_each(|one| one.key = one.key >> COUNTS << COUNTS);
                    one.springs.set_others(&nearest.others[..nearest.count]);
                } else {
                    tell_of(group, own, shown.iter(), &mut one.springs);
                }
            }
            one.draw(*ticks, is_new);
        }
        groups.close();
    }

    /// Everybody as the last frame drew them, and by which number.
    fn shown(&mut self) -> Vec<(usize, Shown)> {
        let group = &self.groups.groups()[0];
        let shown = group.members().map(|(key, who)| {
            let (number, model) = (who.number as usize, Body::in_model(group.drawn(key).expect("posed")));
            let one = &self.who[number];
            (number, Shown { key, body: Arc::clone(&one.made.body), at: one.at, model })
        });
        shown.collect()
    }

    /// Everybody but `who` as the last frame drew them, in the space of `who`, and whoever they're told of.
    fn outside(&mut self, who: usize) -> Vec<Outside> {
        let shown = self.shown();
        let own = &shown.iter().find(|(number, _)| *number == who).expect("in").1;
        let others = shown.iter().filter(|(number, _)| *number != who).map(|(_, shown)| shown);
        let nearest = Nearest::of(KEY, Some(own), others, &[]);
        nearest.others[..nearest.count].to_vec()
    }

    /// How deep each of the tails of `who` is in the other and how deep the same one's drawn, in metres. Below zero they're
    /// clear. Nothing says where the last of a strand is drawn, and its tail stands for that.
    fn depths(&mut self, who: usize) -> Vec<Depth> {
        let shown = self.shown();
        let own = &shown.iter().find(|(number, _)| *number == who).expect("in").1;
        let others = self.outside(who);
        let near = |at: Vec3| others.iter().map(|one| one.distance(at)).fold(f32::MAX, f32::min);
        let one = &self.who[who];
        let skeleton = Skeleton::read(&one.made.skeleton).expect("a skeleton");
        let back = own.at.inverse();
        let tails = one.springs.tails().map(|tail| {
            let solved = tail.hit_radius - near(back.point(tail.position));
            let child = (0..skeleton.len()).find(|&joint| skeleton.parent(joint) == Some(tail.joint.into()));
            let end = child.map(|child| Vec3::from(one.pose.model()[child].translation));
            Depth { joint: tail.joint, solved, drawn: end.map_or(solved, |end| tail.hit_radius - near(end)) }
        });
        tails.collect()
    }

    fn tails(&self, who: usize) -> Vec<Vec3> {
        self.who[who].springs.tails().map(|tail| tail.position).collect()
    }
}

struct Depth {
    joint: u16,
    solved: f32,
    drawn: f32,
}

const KEY: GroupKey = GroupKey { run: 1, slot: 0, generation: 0 };

/// Who holds whom, and how.
type Row = (&'static str, fn([usize; 2]) -> Scene);
const ROWS: [Row; 3] = [
    ("an embrace, 35 cm", |who| Scene::embrace(who, 0.35)),
    ("an embrace, 50 cm", |who| Scene::embrace(who, 0.5)),
    ("side by side, 40 cm", |who| Scene::beside(who, 0.4)),
];
/// Who's who in each: the heroine is 0 and Aster 1.
const WHO: [[usize; 2]; 4] = [[0, 1], [1, 0], [0, 0], [1, 1]];

/// What became of somebody's tails.
#[derive(Clone, Copy, Debug, Default)]
struct Did {
    /// How many were ever more than a millimetre in the other, and how deep the deepest was and was drawn.
    inside: usize,
    solved: f32,
    drawn: f32,
    /// Whether they come to rest once nobody moves.
    rests: bool,
}

/// Runs `scene` for `ticks`, the second of them shifting by `sways` from side to side, and then lets it come to rest.
fn did(mut scene: Scene, ticks: u16, sways: f32) -> [Did; 2] {
    let mut did = [Did::default(); 2];
    let mut inside = [BTreeSet::new(), BTreeSet::new()];
    let at = scene.who[1].at.translation;
    for tick in 0..ticks {
        scene.who[1].at.translation = at + Vec3::X * sways * sin(f32::from(tick) * PI / 60.0);
        scene.frame();
        // The hold has come about by then, and they swing from how it began no more.
        for who in (0..2).filter(|_| tick >= 120) {
            for Depth { joint, solved, drawn } in scene.depths(who) {
                did[who].solved = did[who].solved.max(solved);
                did[who].drawn = did[who].drawn.max(drawn);
                if solved > 0.001 {
                    inside[who].insert(joint);
                }
            }
        }
    }
    scene.is_still = true;
    for _ in 0..300 {
        scene.frame();
        if scene.who.iter().all(|one| one.springs.is_resting()) {
            break;
        }
    }
    for who in 0..2 {
        did[who].inside = inside[who].len();
        did[who].rests = scene.who[who].springs.is_resting();
    }
    did
}

/// Whatever hair or skirt is in the other when nobody's told of anybody comes out of them, but for what its own limits keep
/// there, and comes to rest as it did.
#[test]
fn hair_and_skirts_keep_out_of_whoever_holds_them() {
    let mut inside = [0; 2];
    for (name, make) in ROWS {
        for who in WHO {
            let untold = did(Scene { is_told: false, ..make(who) }, 300, 0.0);
            let told = did(make(who), 300, 0.0);
            let mut loose = make(who);
            loose.let_loose();
            let loose = did(loose, 300, 0.05);
            for member in 0..2 {
                let [untold, told, loose] = [untold, told, loose].map(|all| all[member]);
                let in_mm = |did: Did| {
                    format!("{} in by {:.1} mm, drawn {:.1}", did.inside, did.solved * 1e3, did.drawn * 1e3)
                };
                eprintln!(
                    "{name}, {who:?}, {member}: {}; told {}; loose {}",
                    in_mm(untold),
                    in_mm(told),
                    in_mm(loose)
                );
                let what = format!("{name}, {who:?}, {member}: {untold:?}, {told:?}, {loose:?}");
                assert!(loose.solved < 0.002, "{what}");
                assert!(told.solved < 0.03 && told.solved <= untold.solved.max(0.001), "{what}");
                assert!(told.rests || !untold.rests, "{what}");
                inside[0] += untold.inside;
                inside[1] += told.inside;
            }
        }
    }
    eprintln!("{inside:?} tails");
    assert!(inside[0] > 20 && inside[1] <= 5, "{inside:?}");
}

/// A scene that begins in the middle of a hold, or a cut into one, has hair in the others. It comes out by 5 mm a tick, and none
/// is flung.
#[test]
fn hair_that_begins_in_somebody_comes_out_gently() {
    let mut scene = Scene::beside([1, 1], 0.4);
    let mut deep = Vec::new();
    for _ in 0..15 {
        scene.frame();
        deep.push(scene.depths(0).iter().map(|depth| depth.solved).fold(0.0, f32::max));
    }
    assert!(deep[0] > 0.025, "{deep:?}");
    assert!(deep.windows(2).all(|pair| pair[0] - pair[1] < 0.0055), "{deep:?}");
    assert!(deep[10..].iter().all(|&deep| deep < 0.001), "{deep:?}");
}

/// Somebody who turns about in a tick has everybody on their other side at once, and what's there doesn't take their hair along
/// on its way.
#[test]
fn whoever_turns_about_has_nobody_go_through_their_hair() {
    let second = |is_told: bool, keeps_keys: bool| {
        let mut scene = Scene { is_told, keeps_keys, ..Scene::beside([1, 0], 0.4) };
        (0..180).for_each(|_| scene.frame());
        let mut last = keys(scene.who[0].springs.others());
        scene.who[0].at.rotation = quat_from_axis_angle(Vec3::Y, PI);
        let mut new = |scene: &Scene| {
            let now = keys(scene.who[0].springs.others());
            let new = now.iter().filter(|key| !last.contains(key)).count();
            last = now;
            new
        };
        scene.frame();
        let (before, at_first) = (scene.tails(0), new(&scene));
        scene.frame();
        let went = before.iter().zip(scene.tails(0)).map(|(before, after)| before.distance(after));
        let went = went.fold(0.0, f32::max);
        let after = [(); 2].map(|()| {
            let new = new(&scene);
            scene.frame();
            new
        });
        if is_told && !keeps_keys {
            // What's on her other side has one new key, and no other in the frames after.
            assert!(at_first > MAX_OUTSIDE / 2 && after == [0; 2], "{at_first} and {after:?} new keys");
        }
        went
    };
    let [alone, told, kept] = [(false, false), (true, false), (true, true)].map(|(a, b)| second(a, b));
    assert!(told < alone + 0.005, "{told} m, and {alone} with nobody there");
    assert!(kept > 2.0 * told, "{kept} m with the same keys is no worse");
}

fn place(slot: u8, generation: u32) -> MemberKey {
    MemberKey::new(slot, generation).expect("a place")
}

/// Aster as she's made, as the member `slot`.
fn stands(slot: u8, x: f32, z: f32) -> Shown {
    stands_at_size(slot, x, z, 1.0)
}

/// Aster drawn `size` times as large.
fn stands_at_size(slot: u8, x: f32, z: f32, size: f32) -> Shown {
    let body = Arc::new(made()[1].body.at_size(size).expect("a size"));
    let at = Frame { translation: Vec3::new(x, 0.0, z), rotation: Quat::IDENTITY };
    Shown { key: place(slot, 0), model: *body.rest(), body, at }
}

fn told(own: &Shown, others: &[&Shown], last: &[Outside]) -> Vec<Outside> {
    let nearest = Nearest::of(KEY, Some(own), others.iter().copied(), last);
    let mut told = nearest.others[..nearest.count].to_vec();
    told.sort_unstable_by_key(|one| one.key);
    told
}

/// Of three around her she's told of the sixteen parts that are nearest to her head and hips, in whatever order they're named,
/// and of nobody when there's nobody.
#[test]
fn of_several_the_nearest_parts_are_told() {
    let own = stands(0, 0.0, 0.0);
    let all = [stands(1, 0.3, 0.1), stands(2, -0.45, 0.0), stands(3, 0.1, -0.4)];
    let [a, b, c] = &all;
    assert!(told(&own, &[], &[]).is_empty());
    assert_eq!(told(&own, &[a], &[]).len(), MAX_OUTSIDE);
    let some = told(&own, &[a, b, c], &[]);
    for order in [[a, c, b], [b, a, c], [b, c, a], [c, a, b], [c, b, a]] {
        assert_eq!(told(&own, &order, &[]), some);
    }
    let middle = [SegmentId::Head, SegmentId::Pelvis].map(|id| own.model[id.index()].translation);
    let far = |one: &Outside| middle.map(|point| one.distance(point)).into_iter().fold(f32::MAX, f32::min);
    let farthest = some.iter().map(far).fold(0.0, f32::max);
    let everything = all.iter().flat_map(|one| told(&own, &[one], &[]));
    let left_out: Vec<_> = everything.filter(|one| !some.contains(one)).collect();
    assert_eq!((some.len(), left_out.len()), (MAX_OUTSIDE, 2 * MAX_OUTSIDE));
    assert!(left_out.iter().all(|one| far(one) >= farthest));
    // Of three at the same place the sixteen nearest end between two that are as near as each other.
    let all = [1, 2, 3].map(|slot| stands(slot, 0.3, 0.1));
    let [a, b, c] = &all;
    let some = told(&own, &[a, b, c], &[]);
    for order in [[a, c, b], [b, a, c], [b, c, a], [c, a, b], [c, b, a]] {
        assert_eq!(told(&own, &order, &[]), some);
    }
}

fn keys(told: &[Outside]) -> Vec<u64> {
    told.iter().map(|one| one.key).collect()
}

/// Two who breathe beside her change nothing of whom she's told, though which parts are nearest changes. Another who comes
/// nearer by more does. How far that is hangs on nobody's size.
#[test]
fn whom_shes_told_of_stays_as_they_breathe() {
    for size in [0.25, 1.0] {
        stays_as_they_breathe(size);
    }
}

fn stays_as_they_breathe(size: f32) {
    let own = stands_at_size(0, 0.0, 0.0, size);
    let at =
        |by: f32| [(1, 0.35), (2, -0.35)].map(|(slot, x)| stands_at_size(slot, x * size + by, 0.0, size));
    let named = |who: &[Shown; 2], last: &[Outside]| told(&own, &[&who[0], &who[1]], last);
    let first = named(&at(0.0), &[]);
    let (mut last, mut changes) = (first.clone(), 0);
    for step in 0..120 {
        let who = at(0.02 * sin(step as f32 * PI / 30.0));
        last = named(&who, &last);
        assert_eq!(keys(&last), keys(&first), "{step} at {size}");
        changes += usize::from(keys(&named(&who, &[])) != keys(&first));
    }
    assert!(changes > 20, "at {size} {changes} would have changed");
    assert_ne!(keys(&named(&at(0.15), &last)), keys(&first));
}

/// One that goes over 25 cm between two frames has one new key from then on, and one that goes less far keeps its own, whatever
/// size she is.
#[test]
fn a_jump_makes_one_new_key() {
    for size in [0.5, 1.0, 2.0] {
        let own = stands_at_size(0, 0.0, 0.0, size);
        let first = told(&own, &[&stands(1, 0.4, 0.0)], &[]);
        for (goes, jumps) in [(0.2, 0), (0.3, 1)] {
            let there = stands(1, 0.4 + goes, 0.0);
            let mut last = first.clone();
            for frame in 0..3 {
                last = told(&own, &[&there], &last);
                let new: Vec<_> = keys(&first).iter().map(|key| key + jumps).collect();
                assert_eq!(keys(&last), new, "{goes} m at {size}, frame {frame}");
            }
        }
    }
}

/// A part's key is nobody else's, nor that of whoever was in their place or their group before, and a trunk's comes after every
/// limb's.
#[test]
fn a_key_is_one_part_of_one_member() {
    let groups = [(0, 0), (0, 1), (1, 0)].map(|(slot, generation)| GroupKey { slot, generation, ..KEY });
    let members: Vec<_> =
        (0..8).flat_map(|slot| [0, 1, 2].map(|generation| place(slot, generation))).collect();
    let of = |rank: usize| {
        groups
            .iter()
            .flat_map(|&group| members.iter().map(move |&one| key(rank, group, one)))
            .collect::<Vec<_>>()
    };
    let all: BTreeSet<u64> = (0..PARTS.len()).flat_map(of).collect();
    assert_eq!(all.len(), PARTS.len() * groups.len() * members.len());
    assert!(all.iter().all(|key| key & ((1 << COUNTS) - 1) == 0));
    for rank in 1..PARTS.len() {
        assert!(of(rank - 1).iter().max() < of(rank).iter().min());
    }
    let parts: BTreeSet<_> = PARTS.iter().map(|part| part.index()).collect();
    let hands = [ProxyId::LeftHand, ProxyId::RightHand];
    assert!(parts.len() == PARTS.len() && hands.iter().all(|hand| !parts.contains(&hand.index())));
}
