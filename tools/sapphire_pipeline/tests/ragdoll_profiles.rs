//! Ragdoll profiles cooked from the rig (M6 A13): every shipped enemy kind's skeleton (the warrior's, which the
//! captain wears too, the Lancer's, which the Ember Lancer shares, and each boss's, found as a kind whose document
//! says `boss`, so no boss is named here: `sapphire_gameplay`'s `bosses_are_content`), the look-dev character's
//! and the playable hero's and wren's cooks one, each source alone in a scratch tree with its materials unbound so no texture cooks;
//! its bytes are pinned, so every architecture's cook holds them; each drops on A10's floor, step and wall and
//! sleeps within 3 s, through nothing, allocating nothing after `Ragdoll::new`; powered (M6 A12), each comes back
//! to a moving pose within the shipped count after a heavy blow from any side; an override document changes
//! what it names and is refused by its field. Installs `CountingAllocator` as this test binary's global
//! allocator.

#![expect(
    clippy::print_stderr,
    reason = "each kind's profile and what a driver of it costs is the figure owed"
)]

use std::alloc::System;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::{env, fs, process};

use sapphire_anim::{CharacterPose, HitTaken, Transform};
use sapphire_assets::mesh::Mesh;
use sapphire_assets::physique::body_on;
use sapphire_assets::ragdoll::CookedRagdoll;
use sapphire_assets::skeleton::Skeleton;
use sapphire_body::{Body, Physique, SegmentId};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_math::det::{mat4_inverse, quat_from_axis_angle, quat_mul, sin};
use sapphire_math::{Mat4, Quat, Vec2, Vec3};
use sapphire_pipeline::cook::{self, Cook, CookOptions};
use sapphire_pipeline::meta::{self, ImportSettings, sidecar_path};
use sapphire_pipeline::refusal::Refusal;
use sapphire_ragdoll::{
    BodyShape, Ragdoll, RagdollGround, RagdollProfile, RagdollQuality, RagdollReactions, RagdollShape,
};
use sapphire_serialize::cooked::AlignedVec;

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_ragdoll_{name}_{}_{unique}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repository(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("tools/<crate>").join(relative)
}

fn aligned(bytes: &[u8]) -> AlignedVec {
    let mut aligned = AlignedVec::with_capacity(bytes.len());
    aligned.extend_from_slice(bytes);
    aligned
}

/// Copies the shipped source at `relative` into `tree`, its sidecar's materials, merge groups and budget left
/// out so it cooks alone, and its override document with it if it has one.
fn copy_source(relative: &str, tree: &Path) {
    let source = repository("content").join(relative);
    let mut sidecar = meta::read(&sidecar_path(&source)).unwrap();
    let settings = match &mut sidecar.importer {
        ImportSettings::Vrm(settings) => &mut settings.mesh,
        ImportSettings::Gltf(settings) => settings,
        _ => panic!("{relative} is a skinned mesh"),
    };
    settings.materials.clear();
    settings.merge.clear();
    sidecar.budget = None;
    let model = tree.join(source.file_name().unwrap());
    fs::copy(&source, &model).unwrap();
    fs::write(sidecar_path(&model), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();
    let document = sapphire_pipeline::ragdoll::document_path(&source);
    if document.is_file() {
        fs::copy(&document, sapphire_pipeline::ragdoll::document_path(&model)).unwrap();
    }
}

/// Every file `tree` cooks to on `cook`, by its name.
fn cook_tree(tree: &Path, cook: Cook) -> Result<BTreeMap<String, Vec<u8>>, cook::CookError> {
    let out = TestDir::new("out");
    let options = CookOptions { cook, cache: None, locked: true, editor: false };
    cook::cook_dir(tree, &out.0, &options)?;
    Ok(fs::read_dir(&out.0)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .map(|path| (path.file_name().unwrap().to_str().unwrap().to_owned(), fs::read(&path).unwrap()))
        .collect())
}

/// A skeleton, the profile cooked beside it and the body of the mesh that owns it.
struct Cooked {
    name: String,
    /// A kind of enemy's, whose driver is held to [`DRIVER_BYTES`].
    enemy: bool,
    skeleton: AlignedVec,
    ragdoll: AlignedVec,
    body: AlignedVec,
}

impl Cooked {
    fn profile(&self) -> RagdollProfile {
        let skeleton = Skeleton::read(&self.skeleton).unwrap();
        let cooked = CookedRagdoll::read(&self.ragdoll).unwrap();
        RagdollProfile::from_cooked(cooked, skeleton.len())
            .unwrap_or_else(|error| panic!("{}: {error}", self.name))
    }

    fn body(&self) -> Arc<Body> {
        let body = Physique::read(&self.body).unwrap().to_native();
        let rig = body.rig;
        Arc::new(body_on(body, rig, Skeleton::read(&self.skeleton).unwrap()).unwrap().expect("a body"))
    }

    fn pose(&self) -> CharacterPose {
        CharacterPose::new(Skeleton::read(&self.skeleton).unwrap(), &[], &[], Vec::new())
    }
}

/// The source `relative` alone (with `also` beside it), cooked on desktop: its skeleton, ragdoll and body,
/// by its stem.
fn cook_alone(name: &str, relative: &str, also: &[&str]) -> Cooked {
    cook_alone_on(name, relative, also, Cook::Desktop)
}

/// [`cook_alone`] on `cook`.
fn cook_alone_on(name: &str, relative: &str, also: &[&str], cook: Cook) -> Cooked {
    let tree = TestDir::new("tree");
    for source in std::iter::once(relative).chain(also.iter().copied()) {
        copy_source(source, &tree.0);
        // What its body's document says is the ragdoll's too: its masses and its limits.
        let [document, copy] =
            [repository("content").join(source), tree.0.join(Path::new(source).file_name().unwrap())]
                .map(|source| sapphire_pipeline::physique::document_path(&source));
        if document.is_file() {
            fs::copy(document, copy).unwrap();
        }
    }
    let files = cook_tree(&tree.0, cook).unwrap_or_else(|error| panic!("{relative}: {error:?}"));
    let stem = Path::new(relative).file_stem().unwrap().to_str().unwrap();
    let file = |extension: &str| aligned(&files[&format!("{stem}.{extension}")]);
    Cooked {
        name: name.to_owned(),
        enemy: false,
        skeleton: file("sskel"),
        ragdoll: file("sragdoll"),
        body: file("sphysique"),
    }
}

/// The shipped skeletons: the common enemy kinds' (the captain wears the warrior's mesh; the Ember Lancer shares
/// the Lancer's skeleton, so a cook of the two writes the Lancer's ragdoll alone), each boss's ([`bosses`]), the
/// look-dev character's and the playable hero's and wren's, each cooked once for the whole binary.
fn shipped() -> &'static [Cooked] {
    static SHIPPED: OnceLock<Vec<Cooked>> = OnceLock::new();
    SHIPPED.get_or_init(|| {
        let enemy = |cooked: Cooked| Cooked { enemy: true, ..cooked };
        let mut shipped = vec![
            enemy(cook_alone("warrior", "combat/enemy/warrior.glb", &[])),
            enemy(cook_alone(
                "lancer",
                "combat/lancer/lancer.glb",
                &["combat/ember_lancer/ember_lancer.glb"],
            )),
        ];
        shipped.extend(bosses().into_iter().map(|(name, relative)| enemy(cook_alone(&name, &relative, &[]))));
        shipped.extend([
            cook_alone("look-dev character", "lookdev/character/character.vrm", &[]),
            cook_alone("hero", "combat/hero/hero.vrm", &[]),
            cook_alone("wren", "combat/wren/wren.vrm", &[]),
        ]);
        shipped
    })
}

/// Every file under `dir`, past hidden folders, in path order.
fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if !path.file_name().unwrap().to_str().unwrap().starts_with('.') {
                files_under(&path, out);
            }
        } else {
            out.push(path);
        }
    }
}

/// Each boss's skinned source, by its path under `content/`, and what it's called here: `boss <its mesh's ID>`.
/// A boss is content (`sapphire_gameplay`'s `bosses_are_content`: no code names one), so each is found as a kind
/// of enemy whose document says `boss`, its mesh the source whose sidecar has that ID; a new boss is dropped and
/// pinned by none, its bytes printed.
fn bosses() -> Vec<(String, String)> {
    let content = repository("content");
    let mut files = Vec::new();
    files_under(&content, &mut files);
    let ends = |path: &Path, end: &str| path.to_str().unwrap().ends_with(end);
    let meshes: Vec<_> = files
        .iter()
        .filter(|path| ends(path, ".enemy.ron"))
        .filter_map(|kind| {
            let document = sapphire_moves::EnemyDocument::parse(&fs::read_to_string(kind).unwrap()).unwrap();
            document.boss.then_some(document.look.mesh)
        })
        .collect();
    assert!(!meshes.is_empty(), "the shipped zones have a boss");
    meshes
        .into_iter()
        .map(|mesh| {
            let source = files
                .iter()
                .filter(|path| ends(path, ".glb.meta") || ends(path, ".vrm.meta"))
                .find(|path| meta::read(path).unwrap().id == mesh)
                .unwrap_or_else(|| panic!("no source is the boss's mesh {mesh}"))
                .with_extension("");
            let relative = source.strip_prefix(&content).unwrap().to_str().unwrap().replace('\\', "/");
            (format!("boss {mesh}"), relative)
        })
        .collect()
}

/// What a stage's driver of an enemy kind holds of Rust's heap at most (A11's floor for the test rig's, 35 KiB, rounded
/// up). The solver's own world is besides, and isn't counted here.
const DRIVER_BYTES: u64 = 40 * 1024;

/// What a body is dropped on: the look-dev bed's paving, its step 18 cm high and a wall behind (M6 A10's).
#[derive(Clone, Copy, Debug)]
enum Bed {
    Floor,
    Step,
    Wall,
}

/// How far into a shape a frame may end: A10's skin.
const SKIN: f32 = 0.045;
/// How far into a shape one may lie asleep. Contacts give softly, so a limb its joints hold down can stay in one.
const REST: f32 = 0.025;
const FLOOR: RagdollShape = RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 };

impl Bed {
    const ALL: [Self; 3] = [Self::Floor, Self::Step, Self::Wall];

    /// Its ground, the wall's face at `face` (behind the character as it stands).
    fn ground(self, face: f32) -> RagdollGround {
        let mut ground = RagdollGround::new();
        ground.push(FLOOR);
        match self {
            Self::Floor => {}
            Self::Step => {
                _ = ground.push(RagdollShape::Box {
                    center: Vec3::new(3.05, 0.09, 0.0),
                    rotation: Quat::IDENTITY,
                    half_extents: Vec3::new(3.0, 0.09, 3.0),
                })
            }
            Self::Wall => {
                _ = ground.push(RagdollShape::Box {
                    center: Vec3::new(0.0, 5.0, face - 0.2),
                    rotation: Quat::IDENTITY,
                    half_extents: Vec3::new(5.0, 5.0, 0.2),
                })
            }
        }
        ground
    }

    /// Where it stands and how it moves as it falls: tipping back, sideways onto the step, thrown back.
    fn start(self) -> (Vec3, Vec3, Vec3) {
        match self {
            Self::Floor => (Vec3::new(0.0, 0.05, 0.0), Vec3::new(0.0, 0.0, -1.0), Vec3::X * -1.5),
            Self::Step => (Vec3::new(-0.3, 0.2, 0.0), Vec3::new(1.5, 0.0, 0.0), Vec3::Z * -1.5),
            Self::Wall => (Vec3::new(0.0, 0.05, 0.0), Vec3::new(0.0, 1.0, -3.0), Vec3::X * -2.0),
        }
    }
}

/// Drops `ragdoll` on `bed` at `frames` a second and `quality`, holding every frame's end out of the ground
/// past [`SKIN`], its sleep out of it past [`REST`], and in front of the wall, allocating nothing: how long it
/// took to sleep, if it did in 3 s. The wall stands 45 cm behind the body furthest back as it starts (A10's humanoid's stands 55 cm behind
/// its hips), so a kind of any size starts clear of it.
fn drop_on(
    ragdoll: &mut Ragdoll,
    rest: &[Transform],
    bed: Bed,
    frames: f32,
    quality: RagdollQuality,
    name: &str,
) -> Option<f32> {
    let (place, velocity, spin) = bed.start();
    let mut before = rest.to_vec();
    before[0].translation -= velocity / frames;
    before[0].rotation = quat_from_axis_angle(spin.normalize(), -spin.length() / frames);
    let mut locals = rest.to_vec();
    // Where the wall stands: from a start, which is counted again below.
    ragdoll.start(rest, &before, 1.0 / frames, &Mat4::from_translation(place));
    let face = ragdoll.bodies().map(|(middle, _)| middle.z).fold(f32::INFINITY, f32::min) - 0.45;
    let ground = bed.ground(face);
    let (slept, counts) = alloc::count_in_scope(|| {
        ragdoll.start(rest, &before, 1.0 / frames, &Mat4::from_translation(place));
        let mut owner = 0.0;
        let mut deepest = 0.0_f32;
        let mut behind = f32::INFINITY;
        while owner < 3.0 {
            ragdoll.update(1.0 / frames, &ground, quality);
            ragdoll.write_pose(&mut locals);
            owner += 1.0 / frames;
            for shape in ground.shapes() {
                deepest = deepest.max(-ragdoll.clearance(shape));
            }
            for (middle, _) in ragdoll.bodies() {
                behind = behind.min(middle.z);
            }
            if ragdoll.is_asleep() {
                return (Some(owner), deepest, behind);
            }
        }
        (None, deepest, behind)
    });
    let (slept, deepest, behind) = slept;
    let case = format!("{name} on the {bed:?} at {frames} a second, {quality:?}");
    assert!(deepest < SKIN, "{case}: {deepest} m into the ground");
    let resting = ground.shapes().iter().map(|shape| -ragdoll.clearance(shape)).fold(0.0, f32::max);
    assert!(slept.is_none() || resting < REST, "{case}: asleep {resting} m in the ground");
    if matches!(bed, Bed::Wall) {
        assert!(behind > face, "{case}: a body went through the wall's face at {face}, to z = {behind}");
    }
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{case}: {counts:?}");
    }
    slept
}

/// Each kind's profile: its bodies, joints, mass, cooked bytes' hash, and what a driver of it allocates, an
/// enemy kind's under [`DRIVER_BYTES`]. Nothing allocates from a drop's start, through each frame's step and
/// pose written, to its sleep.
#[test]
fn every_shipped_kind_cooks_a_profile_that_drops_and_sleeps_within_three_seconds() {
    for cooked in shipped() {
        let profile = cooked.profile();
        let (body, pose) = (cooked.body(), cooked.pose());
        let (ragdoll, made) =
            alloc::count_in_scope(|| Ragdoll::new(&profile, body, &pose).expect("a valid profile"));
        let mut ragdoll = ragdoll;
        let rest = pose.rest().to_vec();
        let mass: f32 = SegmentId::ALL.iter().map(|&id| ragdoll.body().segment(id).mass).sum();
        let hash = blake3::hash(&cooked.ragdoll);
        let (_, ground) = alloc::count_in_scope(RagdollGround::new);
        // A stage's driver of it: the solver, its ground and a pose's rest (the pose a frame before a drop).
        let before = rest.len() * size_of_val(&rest[0]);
        eprintln!(
            "{}: {} joints, {} bodies, {} joints a ragdoll, {mass:.1} kg, {} bytes cooked ({hash}), Ragdoll::new {} \
             bytes in {} blocks, its ground {} bytes, a pose's rest {before} bytes: a driver {} bytes",
            cooked.name,
            pose.joint_count(),
            profile.bodies.len(),
            profile.joints.len(),
            cooked.ragdoll.len(),
            made.bytes,
            made.allocations,
            ground.bytes,
            made.bytes + ground.bytes + before as u64,
        );
        let driver = made.bytes + ground.bytes + before as u64;
        if cooked.enemy && PER_THREAD_COUNTS {
            assert!(driver < DRIVER_BYTES, "{}: a driver of {driver} bytes", cooked.name);
        }
        for bed in Bed::ALL {
            for frames in [30.0, 60.0] {
                for quality in
                    [RagdollQuality::DESKTOP_HIGH, RagdollQuality::DESKTOP_LOW, RagdollQuality::MOBILE_LOW]
                {
                    let slept = drop_on(&mut ragdoll, &rest, bed, frames, quality, &cooked.name);
                    assert!(
                        slept.is_some(),
                        "{} on the {bed:?} at {frames} a second, {quality:?}: still moving after 3 s",
                        cooked.name
                    );
                }
            }
        }
    }
}

/// The parts of a body, whose bodies are counted.
const TRUNK: usize = 0;
const ARM: usize = 1;
const LEG: usize = 2;

fn part_of(id: SegmentId) -> usize {
    use SegmentId as S;
    match id {
        S::Pelvis | S::Abdomen | S::Chest | S::Neck | S::Head => TRUNK,
        S::LeftClavicle | S::LeftUpperArm | S::LeftForearm | S::LeftHand => ARM,
        S::RightClavicle | S::RightUpperArm | S::RightForearm | S::RightHand => ARM,
        S::LeftThigh | S::LeftShin | S::LeftFoot | S::RightThigh | S::RightShin | S::RightFoot => LEG,
    }
}

/// The target a powered ragdoll of `profile` drives toward at `ticks` (M6 A12), turned a quarter about up: still,
/// the rest pose; moving, as `sapphire_ragdoll`'s own tests move theirs (as a reaction's clip moves
/// under its drives), its first torso body's joint above the root (the spine) swaying forward and back, its
/// arms' first bodies (hung from the torso) lifting, and walked at 1 m/s along +Z and turning about up.
fn target_of(
    (profile, segments): (&RagdollProfile, &[SegmentId]),
    rest: &[Transform],
    (ticks, moving): (f32, bool),
    locals: &mut [Transform],
) -> Mat4 {
    locals.copy_from_slice(rest);
    let seconds = if moving { ticks / 60.0 } else { 0.0 };
    let sway = 0.35 * sin(std::f32::consts::TAU * 0.8 * seconds);
    let mut turn = |body: usize, axis: Vec3, angle: f32| {
        let joint = usize::from(profile.bodies[body].joint);
        locals[joint].rotation = quat_mul(rest[joint].rotation, quat_from_axis_angle(axis, angle));
    };
    if let Some(spine) = (1..segments.len()).find(|&body| part_of(segments[body]) == TRUNK) {
        turn(spine, Vec3::X, sway);
    }
    for joint in &profile.joints {
        let (parent, child) = (usize::from(joint.parent), usize::from(joint.child));
        if [parent, child].map(|body| part_of(segments[body])) == [TRUNK, ARM] {
            turn(child, Vec3::Z, 0.5 * sway);
        }
    }
    let quarter = std::f32::consts::FRAC_PI_2;
    Mat4::from_rotation_translation(
        quat_from_axis_angle(Vec3::Y, quarter + 0.4 * seconds),
        Vec3::new(0.0, 0.0, seconds),
    )
}

/// How a powered ragdoll struck by [`every_shipped_kinds_profile_powered_comes_back_to_its_pose`]
/// went: the tick from which every body stayed within `near` of the target, if one did by three counts on;
/// the farthest and most turned any body was from the count on; and the farthest the root went from its seat.
struct Struck {
    back: Option<f32>,
    after: (f32, f32),
    root: f32,
}

/// Each shipped kind's slowest return to a moving pose (ticks after the blow: the count for those back
/// by it, a few ticks' room past 42 for the warrior's and the bosses' skeletons, handed back late) and how many
/// bodies its torso, arms and legs have, by the start of its name.
const PINNED_POWERED: [(&str, f32, [usize; 3]); 6] = [
    ("warrior", 46.0, [4, 4, 6]),
    ("lancer", 20.0, [4, 4, 6]),
    ("boss", 46.0, [4, 4, 6]),
    ("look-dev character", 20.0, [4, 4, 6]),
    ("hero", 20.0, [4, 4, 6]),
    ("wren", 20.0, [4, 4, 6]),
];

/// Every shipped kind's cooked profile, powered (M6 A12, the row's own on A13's route): struck by the shipped
/// heavy blow from each side, at each tier's quality and 30 and 60 frames a second, driven toward its rest
/// pose standing still, every body comes back within the shipped reactions' `near` (5 cm) and `near_degrees`
/// (8°) of the pose within their count from the blow, and stays; driven toward a moving pose, every body
/// follows it within twice those from the count on; the root body rides the target's hips within a
/// millimetre; and nothing allocates from the start through each frame's drive, step and pose written. Five
/// centimetres and eight degrees are what the hand-back's six-tick blend closes unseen at a fight's distance.
/// Each kind's figures are printed: a moving target can hold a body a little past `near` after the count, and
/// that reaction is handed back late, counted.
#[test]
fn every_shipped_kinds_profile_powered_comes_back_to_its_pose() {
    let reactions = RagdollReactions::shipped();
    let count = reactions.from_blow.count as f32;
    let (near, turned) = (reactions.near, reactions.near_degrees.to_radians());
    let sides = [Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0), Vec2::new(1.0, 0.0), Vec2::new(-1.0, 0.0)];
    let qualities = [
        RagdollQuality::DESKTOP_HIGH,
        RagdollQuality::DESKTOP_LOW,
        RagdollQuality::MOBILE_HIGH,
        RagdollQuality::MOBILE_LOW,
    ];
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: -5.0 });
    for cooked in shipped() {
        let profile = cooked.profile();
        let pose = cooked.pose();
        let mut ragdoll = Ragdoll::new(&profile, cooked.body(), &pose).expect("a valid profile");
        let segments = ragdoll.segments().to_vec();
        let figure = (&profile, &segments[..]);
        let rest = pose.rest().to_vec();
        let (mut now, mut before) = (rest.clone(), rest.clone());
        let (mut slowest, mut slowest_moving, mut following) = (0.0_f32, 0.0_f32, (0.0_f32, 0.0_f32));
        for moving in [false, true] {
            for frames in [30.0, 60.0] {
                let tick = 60.0 / frames;
                for quality in qualities {
                    for from in sides {
                        let case = format!(
                            "{} from {from} at {frames} a second, {quality:?}, {}",
                            cooked.name,
                            if moving { "moving" } else { "still" }
                        );
                        let (struck, counts) = alloc::count_in_scope(|| {
                            let placed_before = target_of(figure, &rest, (-tick, moving), &mut before);
                            let placed = target_of(figure, &rest, (0.0, moving), &mut now);
                            let start = (&now[..], &before[..], 1.0 / frames);
                            ragdoll.start_powered(start, &placed, &placed_before);
                            let hit = HitTaken::new(from, None, 2, 0.0).expect("a hit");
                            let blow = reactions.strike(&hit, &placed);
                            ragdoll.strike(blow.velocity, blow.spin);
                            let root_of = |ragdoll: &Ragdoll| ragdoll.bodies().next().expect("a root").0;
                            let seat = mat4_inverse(&placed).transform_point3(root_of(&ragdoll));
                            let mut struck = Struck { back: None, after: (0.0, 0.0), root: 0.0 };
                            let mut ticks = 0.0;
                            while ticks < 3.0 * count {
                                ticks += tick;
                                let place = target_of(figure, &rest, (ticks, moving), &mut now);
                                ragdoll.drive_toward(&now, &place);
                                ragdoll.update(1.0 / frames, &ground, quality);
                                let (far, angle) = ragdoll.off_target();
                                let root = (root_of(&ragdoll) - place.transform_point3(seat)).length();
                                struck.root = struck.root.max(root);
                                let is_back = far <= near && angle <= turned;
                                struck.back = if is_back { struck.back.or(Some(ticks)) } else { None };
                                if ticks >= count {
                                    struck.after = (struck.after.0.max(far), struck.after.1.max(angle));
                                }
                            }
                            struck
                        });
                        if PER_THREAD_COUNTS {
                            assert_eq!(counts.allocations, 0, "{case}: {counts:?}");
                        }
                        assert!(struck.root < 1e-3, "{case}: the root went {} m from its seat", struck.root);
                        if moving {
                            let (far, angle) = struck.after;
                            assert!(
                                far <= 2.0 * near && angle <= 2.0 * turned,
                                "{case}: {far} m, {angle} rad"
                            );
                            let back = struck
                                .back
                                .unwrap_or_else(|| panic!("{case}: never back on its moving pose"));
                            slowest_moving = slowest_moving.max(back);
                            following = (following.0.max(far), following.1.max(angle));
                        } else {
                            let back =
                                struck.back.unwrap_or_else(|| panic!("{case}: never back on its pose"));
                            assert!(back <= count, "{case}: back {back} ticks after the blow, past {count}");
                            slowest = slowest.max(back);
                        }
                    }
                }
            }
        }
        let grouped =
            [TRUNK, ARM, LEG].map(|part| segments.iter().filter(|&&id| part_of(id) == part).count());
        eprintln!(
            "{} powered: back on a still pose {slowest} ticks after a heavy blow at worst, of {count}; on a moving \
             one {slowest_moving}, following it from the count within {:.1} cm and {:.1} degrees; bodies by \
             group {grouped:?}",
            cooked.name,
            following.0 * 100.0,
            following.1.to_degrees(),
        );
        // Each kind's worst on a moving pose, pinned with a few ticks' room, and how many bodies each part has.
        let (moving_at_most, groups_pinned) = PINNED_POWERED
            .iter()
            .find(|(name, ..)| cooked.name.starts_with(name))
            .map(|&(_, ticks, groups)| (ticks, groups))
            .unwrap_or_else(|| panic!("{}: no pinned figures", cooked.name));
        assert!(
            slowest_moving <= moving_at_most,
            "{}: back {slowest_moving} ticks on a moving pose",
            cooked.name
        );
        assert_eq!(grouped, groups_pinned, "{}'s bodies by group (torso, arms, legs)", cooked.name);
    }
}

/// The cooked bytes are pinned: a cook on any architecture writes these (CI's x86-64 holds the AArch64 pins).
/// On AArch64 every rest rotation the generator read is the one the run time's pose normalizes. On x86-64 the
/// look-dev character's isn't, in its last bits: SSE2 sums the rotation's squares in another order.
#[test]
fn the_cooked_profiles_are_the_same_bytes_everywhere() {
    let pins = [
        ("warrior", "f5bc7a67619847715b1196c4343db0b470510dc03bbc459adb03a5d5ecc08457"),
        ("lancer", "1890b1ec0957d0355678c0a0c069c9cfb89e38b946e2d82a68f27bb5b61a905b"),
        (
            "boss 49e92e56-e2b1-4cb0-93b9-6c7aef439350",
            "f99f7ee8dcf7e53059771113b6f0bdcb0f515a902db052e5e31734e235f0fc66",
        ),
        ("look-dev character", "e99205a75a10f998ba6558c2c9bdb0bdad590447749ee8e26796c80594e202e1"),
        ("hero", "609228da604f9dbc702b6a0d9940ba57c38bc2aa292510c196ce6402ed2774d0"),
        ("wren", "dfae6fc7da2a18fc2784a250aa1a72f66f4d4ad667b7fa08182cb4ac75193473"),
    ];
    for (name, pin) in pins {
        let cooked = shipped().iter().find(|cooked| cooked.name == name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(blake3::hash(&cooked.ragdoll).to_hex().as_str(), pin, "{name}'s cooked profile");
        // The run time's pose normalizes its rest as the cook does on AArch64 alone.
        #[cfg(target_arch = "aarch64")]
        {
            let pose = cooked.pose();
            let skeleton = Skeleton::read(&cooked.skeleton).unwrap();
            for (joint, posed) in skeleton.rest.iter().zip(pose.rest()) {
                let raw = joint.to_native().rotation;
                let cooked = sapphire_math::det::quat_normalize_as_neon(Quat::from_array(raw));
                assert_eq!(
                    cooked.to_array().map(f32::to_bits),
                    posed.rotation.to_array().map(f32::to_bits),
                    "{name}"
                );
            }
        }
    }
}

/// The Ember Lancer shares the Lancer's skeleton and cooks no ragdoll of its own: its mesh finds the Lancer's by
/// the skeleton its skin names.
#[test]
fn a_mesh_sharing_a_skeleton_finds_its_owners_ragdoll() {
    let tree = TestDir::new("shared");
    copy_source("combat/lancer/lancer.glb", &tree.0);
    copy_source("combat/ember_lancer/ember_lancer.glb", &tree.0);
    let files = cook_tree(&tree.0, Cook::Desktop).unwrap();
    let ragdolls: Vec<_> = files.keys().filter(|name| name.ends_with(".sragdoll")).collect();
    assert_eq!(ragdolls, ["lancer.sragdoll"], "the owner's alone");
    let mesh = Mesh::from_cooked(&aligned(&files["ember_lancer.smesh"])).unwrap();
    let skeleton = mesh.skin.as_ref().and_then(|skin| skin.skeleton).expect("it shares a skeleton");
    let lancer = meta::read(&sidecar_path(&tree.0.join("lancer.glb"))).unwrap().id;
    assert_eq!(CookedRagdoll::id(skeleton), CookedRagdoll::id(meta::sub_asset_id(lancer, "skeleton")));
}

/// An override document beside the warrior changes what it names and nothing else, and one the profile can't
/// take is refused by its field, naming the document.
#[test]
fn an_override_changes_what_it_names_and_is_refused_by_its_field() {
    let plain = shipped()[0].profile();
    let tree = TestDir::new("override");
    copy_source("combat/enemy/warrior.glb", &tree.0);
    let document = tree.0.join("warrior.ragdoll.ron");
    let write = |data: &str| {
        let text = format!("(type: \"sapphire::assets::RagdollOverride\", version: 1, data: ({data}))");
        fs::write(&document, text).unwrap();
    };
    write("bodies: { Chest: (half_extents: (0.2, 0.15, 0.12)), LeftLowerArm: (radius: 0.05) }");
    let files = cook_tree(&tree.0, Cook::Desktop).unwrap();
    let skeleton = aligned(&files["warrior.sskel"]);
    let joints = Skeleton::read(&skeleton).unwrap().len();
    let changed = RagdollProfile::from_cooked(
        CookedRagdoll::read(&aligned(&files["warrior.sragdoll"])).unwrap(),
        joints,
    )
    .unwrap();
    let differ: Vec<_> =
        (0..plain.bodies.len()).filter(|&body| plain.bodies[body] != changed.bodies[body]).collect();
    assert_eq!(differ.len(), 2, "the chest and the left forearm: {differ:?}");
    let chest = &changed.bodies[differ[0]];
    assert_eq!(chest.shape, BodyShape::Box { half_extents: Vec3::new(0.2, 0.15, 0.12) });
    assert_eq!(changed.joints, plain.joints);

    for (data, field) in [
        ("bodies: { Hips: (radius: 0.1) }", "bodies.Hips.radius"),
        ("bodies: { LeftHand: (radius: 0.03) }", "bodies.LeftHand"),
        ("bodies: { Head: (radius: -1.0) }", "bodies.Head.radius"),
    ] {
        write(data);
        let error = cook_tree(&tree.0, Cook::Desktop).expect_err(data);
        let refusal = Refusal::of_cook(&error);
        assert_eq!(refusal.field.as_deref(), Some(field), "{data}: {error:?}");
        assert_eq!(refusal.source.as_deref(), Some(document.as_path()), "{data}: the document is to blame");
    }
}

/// The phones' cook cuts the look-dev character's skeleton (its sidecar's joint cap), and its ragdoll is made from the
/// cut skeleton and the rig as cut, so its bodies ride the same bones at the cut skeleton's joints, and every
/// number but those joints is the desktop's.
#[test]
fn the_phones_cook_makes_the_profile_of_the_cut_skeleton() {
    let relative = "lookdev/character/character.vrm";
    let desktop = shipped().iter().find(|cooked| cooked.name == "look-dev character").unwrap();
    let mobile = cook_alone_on("look-dev character", relative, &[], Cook::Mobile);
    let names = |cooked: &Cooked| -> Vec<String> {
        let skeleton = Skeleton::read(&cooked.skeleton).unwrap();
        cooked
            .profile()
            .bodies
            .iter()
            .map(|body| skeleton.names[usize::from(body.joint)].to_string())
            .collect()
    };
    assert_eq!(names(desktop), names(&mobile), "each body rides the same bone");
    let (whole, cut) = (desktop.pose().joint_count(), mobile.pose().joint_count());
    assert!(cut < whole, "the phones' skeleton is cut: {cut} of {whole} joints");
    let (desktop, mobile) = (desktop.profile(), mobile.profile());
    assert_eq!(desktop.bodies.len(), mobile.bodies.len());
    for (on_desktop, on_phones) in desktop.bodies.iter().zip(&mobile.bodies) {
        assert_eq!(on_desktop.shape, on_phones.shape);
        assert_eq!((on_desktop.offset, on_desktop.turn), (on_phones.offset, on_phones.turn));
    }
    assert_eq!(desktop.joints, mobile.joints, "joints are between bodies, by their places");
}

/// A document beside a source that plans no profile is refused when the cook plans, naming the document and
/// why: the Ember Lancer shares the Lancer's skeleton (its document is the Lancer's), a card has no skin, and
/// the warrior with its sidecar's humanoid map taken away has no map to make one from.
#[test]
fn a_document_beside_a_source_with_no_profile_of_its_own_is_refused() {
    let document = "(type: \"sapphire::assets::RagdollOverride\", version: 1, data: ())";
    let shared = TestDir::new("unplanned_shared");
    copy_source("combat/lancer/lancer.glb", &shared.0);
    copy_source("combat/ember_lancer/ember_lancer.glb", &shared.0);
    let unskinned = TestDir::new("unplanned_card");
    let card = unskinned.0.join("haze_card.glb");
    fs::copy(repository("content/samples/environment/haze_card.glb"), &card).unwrap();
    let card_meta = meta::AssetMeta::new(
        sapphire_assets::AssetId::from_bytes([0x5d; 16]),
        ImportSettings::Gltf(Default::default()),
    );
    fs::write(sidecar_path(&card), sapphire_serialize::to_ron(&card_meta).unwrap()).unwrap();
    let unmapped = TestDir::new("unplanned_map");
    copy_source("combat/enemy/warrior.glb", &unmapped.0);
    let warrior = sidecar_path(&unmapped.0.join("warrior.glb"));
    let mut sidecar = meta::read(&warrior).unwrap();
    let ImportSettings::Gltf(settings) = &mut sidecar.importer else { panic!("a glTF") };
    settings.clips.as_mut().expect("its clips").humanoid.clear();
    fs::write(&warrior, sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();
    for (tree, stem, why) in [
        (&shared, "ember_lancer", "shares lancer.glb's skeleton: its document is the owner's"),
        (&unskinned, "haze_card", "has no skin"),
        (&unmapped, "warrior", "has no humanoid map to make a ragdoll from"),
    ] {
        let path = tree.0.join(format!("{stem}.ragdoll.ron"));
        fs::write(&path, document).unwrap();
        let error = cook_tree(&tree.0, Cook::Desktop).expect_err(stem);
        let refusal = Refusal::of_cook(&error);
        assert_eq!(refusal.source.as_deref(), Some(path.as_path()), "{stem}: the document is to blame");
        assert!(refusal.message.contains(why), "{stem}: {}", refusal.message);
    }
}

/// A cached cook rewrites the warrior's profile when its document changes (cooked, or from the cache when it is
/// one cooked before), the body profile that finds its middles of mass by it (M7 I2), and nothing else; and when its
/// sidecar's humanoid map changes, along with what that sidecar's settings key (printed).
#[test]
fn a_cached_cook_recooks_the_profile_when_its_document_or_map_changes() {
    let tree = TestDir::new("cached");
    let (out, cache) = (TestDir::new("cached_out"), TestDir::new("cached_cache"));
    copy_source("combat/enemy/warrior.glb", &tree.0);
    let options = CookOptions { cook: Cook::Desktop, cache: Some(&cache.0), locked: true, editor: false };
    let cooked = |what: &str| -> Vec<String> {
        let report =
            cook::cook_dir(&tree.0, &out.0, &options).unwrap_or_else(|error| panic!("{what}: {error:?}"));
        let mut names: Vec<_> = report
            .assets
            .iter()
            .filter(|asset| asset.status != cook::CookStatus::UpToDate)
            .map(|asset| asset.output.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    };
    let profile = || fs::read(out.0.join("warrior.sragdoll")).unwrap();
    cooked("the first cook");
    let plain = profile();
    assert!(cooked("again").is_empty(), "nothing recooks unchanged");

    let document = tree.0.join("warrior.ragdoll.ron");
    fs::write(
        &document,
        "(type: \"sapphire::assets::RagdollOverride\", version: 1, data: (bodies: { Head: (radius: 0.08) }))",
    )
    .unwrap();
    let both = ["warrior.sphysique", "warrior.sragdoll"];
    assert_eq!(cooked("a document"), both, "its document is the profile's alone, and the body's through it");
    assert_ne!(profile(), plain);
    fs::remove_file(&document).unwrap();
    assert_eq!(
        cooked("no document"),
        ["warrior.sragdoll"],
        "a head's width moves no middle, so the body is as it was"
    );
    assert_eq!(profile(), plain, "back to the generator's");

    let sidecar = sidecar_path(&tree.0.join("warrior.glb"));
    let mut meta = meta::read(&sidecar).unwrap();
    let ImportSettings::Gltf(settings) = &mut meta.importer else { panic!("a glTF") };
    let humanoid = &mut settings.clips.as_mut().expect("its clips").humanoid;
    humanoid.remove(&sapphire_assets::rig::HumanBone::LeftToes).expect("the map names its left toes");
    fs::write(&sidecar, sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
    let recooked = cooked("a map");
    eprintln!("a map's edit recooks {recooked:?}");
    assert!(recooked.iter().any(|name| name == "warrior.sragdoll"), "{recooked:?}");
    assert_ne!(profile(), plain, "the left foot's box points as the generator's default does");
}

/// A source that cooks the cook's none says why on every cook, not only the one that ran the generator: its
/// report carries the warning when it cooked, when its outputs were up to date and when it came from the cache
/// (the warrior, its sidecar's map naming its left foot's joint for its toes as well, which makes no ragdoll).
#[test]
fn a_none_warns_on_every_cook_cached_or_not() {
    let tree = TestDir::new("none");
    let cache = TestDir::new("none_cache");
    copy_source("combat/enemy/warrior.glb", &tree.0);
    let sidecar = sidecar_path(&tree.0.join("warrior.glb"));
    let mut meta = meta::read(&sidecar).unwrap();
    let ImportSettings::Gltf(settings) = &mut meta.importer else { panic!("a glTF") };
    let humanoid = &mut settings.clips.as_mut().expect("its clips").humanoid;
    let foot = humanoid[&sapphire_assets::rig::HumanBone::LeftFoot].clone();
    humanoid.insert(sapphire_assets::rig::HumanBone::LeftToes, foot);
    fs::write(&sidecar, sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
    let options = CookOptions { cook: Cook::Desktop, cache: Some(&cache.0), locked: true, editor: false };
    let (first, second) = (TestDir::new("none_out"), TestDir::new("none_out_again"));
    for (out, status) in [
        (&first, cook::CookStatus::Cooked),
        (&first, cook::CookStatus::UpToDate),
        (&second, cook::CookStatus::Cached),
    ] {
        let report = cook::cook_dir(&tree.0, &out.0, &options).unwrap_or_else(|error| panic!("{error:?}"));
        let profile = report
            .assets
            .iter()
            .find(|asset| asset.output.extension().is_some_and(|extension| extension == "sragdoll"))
            .expect("the warrior plans a profile");
        assert_eq!(profile.status, status);
        let warning = profile.warning.as_deref().unwrap_or_else(|| panic!("{status:?}: no warning"));
        assert!(
            warning.starts_with("cooks no ragdoll profile, so its kinds play their authored defeats: "),
            "{status:?}: {warning}"
        );
        assert!(warning.contains("maps leftFoot and leftToes to joint "), "{status:?}: {warning}");
        let bytes = aligned(&fs::read(&profile.output).unwrap());
        assert!(CookedRagdoll::read(&bytes).unwrap().bodies.is_empty(), "{status:?}: the cook's none");
        let warned: Vec<_> = report
            .assets
            .iter()
            .filter(|asset| asset.warning.is_some())
            .map(|asset| asset.output.extension().unwrap().to_str().unwrap())
            .collect();
        // The map makes no body profile either (M7 I2).
        assert_eq!(warned, ["sragdoll", "sphysique"], "{status:?}: no other");
    }
}

/// An empty override document is a document, keyed apart from none: one written beside a source whose profile is
/// already cached is refused, as a clean cook of the same tree refuses it, never served the generator's profile.
#[test]
fn an_empty_document_is_refused_on_a_cached_cook_too() {
    let tree = TestDir::new("empty");
    let (out, cache) = (TestDir::new("empty_out"), TestDir::new("empty_cache"));
    copy_source("combat/enemy/warrior.glb", &tree.0);
    let options = CookOptions { cook: Cook::Desktop, cache: Some(&cache.0), locked: true, editor: false };
    cook::cook_dir(&tree.0, &out.0, &options).unwrap_or_else(|error| panic!("{error:?}"));
    let document = tree.0.join("warrior.ragdoll.ron");
    fs::write(&document, "").unwrap();
    let error = cook::cook_dir(&tree.0, &out.0, &options).expect_err("an empty document doesn't read");
    assert_eq!(Refusal::of_cook(&error).source.as_deref(), Some(document.as_path()), "{error:?}");
}
