//! Body profiles cooked from the rig and the mesh (M7 I2): every humanoid mesh in `content/` that a character
//! wears cooks one, with the skeletons' own clips beside them. Their bytes are pinned, so every architecture's cook
//! holds them; each holds its skin, its feet stand on its soles and its anchors lie on it; a body document changes
//! its mesh's profile alone and is refused by its field; what a profile reads, it recooks for. Bosses are found as
//! `ragdoll_profiles.rs` finds them, so none is named.

#![expect(clippy::print_stderr, reason = "what each kind's body measures is the figure owed")]

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use sapphire_assets::AssetId;
use sapphire_assets::mesh::Mesh;
use sapphire_assets::physique::body_on;
use sapphire_assets::skeleton::Skeleton;
use sapphire_body::{
    ANCHORS, AnchorId, FitSource, Frame, JointLimit, Physique, ProxyId, SegmentBinding, SegmentId,
};
use sapphire_math::Transform;
use sapphire_pipeline::content_check;
use sapphire_pipeline::cook::{self, Cook, CookOptions, CookReport, CookStatus};
use sapphire_pipeline::meta::{self, ImportSettings, sidecar_path};
use sapphire_pipeline::physique::{document_path, report_path};
use sapphire_pipeline::refusal::Refusal;
use sapphire_serialize::cooked::AlignedVec;

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_body_{name}_{}_{unique}", process::id()));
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

fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("tools/<crate>").join("content")
}

fn aligned(bytes: &[u8]) -> AlignedVec {
    let mut aligned = AlignedVec::with_capacity(bytes.len());
    aligned.extend_from_slice(bytes);
    aligned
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

/// Copies the model or clip source at `relative` under `content/` to the same place in `tree`: its sidecar without
/// materials, merge groups and budget, so that it cooks alone, and its documents with it. It cooks even if the
/// shipped game leaves it out.
fn copy_source(relative: &str, tree: &Path) -> PathBuf {
    let source = content().join(relative);
    let mut sidecar = meta::read(&sidecar_path(&source)).unwrap();
    let mesh = match &mut sidecar.importer {
        ImportSettings::Vrm(settings) => Some(&mut settings.mesh),
        ImportSettings::Gltf(settings) => Some(settings),
        _ => None,
    };
    if let Some(settings) = mesh {
        settings.materials.clear();
        settings.merge.clear();
    }
    sidecar.budget = None;
    sidecar.cook = true;
    let model = tree.join(relative);
    fs::create_dir_all(model.parent().unwrap()).unwrap();
    fs::copy(&source, &model).unwrap();
    fs::write(sidecar_path(&model), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();
    for document in [document_path, sapphire_pipeline::ragdoll::document_path] {
        if document(&source).is_file() {
            fs::copy(document(&source), document(&model)).unwrap();
        }
    }
    model
}

/// Where the characters are.
const CHARACTERS: [&str; 5] = [
    "ambient",
    "combat",
    "lookdev/character",
    "third_party/kaykit_character_animations",
    "third_party/vrm1_constraint_twist_sample",
];

/// A tree of every character's mesh and every clip in `content/`, as [`copy_source`] copies them.
fn characters() -> TestDir {
    let tree = TestDir::new("characters");
    let content = content();
    let mut files = Vec::new();
    files_under(&content, &mut files);
    for path in files {
        let relative = path.strip_prefix(&content).unwrap().to_str().unwrap().replace('\\', "/");
        let ends = |ends: &[&str]| ends.iter().any(|end| relative.ends_with(end));
        let character = || CHARACTERS.iter().any(|dir| path.starts_with(content.join(dir)));
        if ends(&[".vrma", ".bvh", ".keypose.ron"]) || ends(&[".glb", ".vrm"]) && character() {
            copy_source(&relative, &tree.0);
        }
    }
    tree
}

fn cook_tree(
    tree: &Path,
    out: &Path,
    cache: Option<&Path>,
    cook: Cook,
) -> Result<CookReport, cook::CookError> {
    cook::cook_dir(tree, out, &CookOptions { cook, cache, locked: true, editor: false })
}

/// A mesh's body, with what it was cooked beside.
struct Body {
    /// Its source's name, or `boss <its mesh's ID>`.
    name: String,
    bytes: AlignedVec,
    physique: Physique,
    skeleton: AlignedVec,
    /// Its report, as JSON.
    report: String,
}

/// The mesh IDs of the kinds of enemy whose document says `boss`.
fn bosses() -> Vec<AssetId> {
    let mut files = Vec::new();
    files_under(&content(), &mut files);
    files
        .iter()
        .filter(|path| path.to_str().unwrap().ends_with(".enemy.ron"))
        .filter_map(|kind| {
            let document = sapphire_moves::EnemyDocument::parse(&fs::read_to_string(kind).unwrap()).unwrap();
            document.boss.then_some(document.look.mesh)
        })
        .collect()
}

fn bodies(cook: Cook) -> Vec<Body> {
    let (tree, out) = (characters(), TestDir::new("out"));
    let report = cook_tree(&tree.0, &out.0, None, cook).unwrap_or_else(|error| panic!("{error:?}"));
    let bosses = bosses();
    let read = |path: &Path| aligned(&fs::read(path).unwrap());
    let mut bodies: Vec<Body> = report
        .assets
        .iter()
        .filter(|asset| asset.output.extension().is_some_and(|extension| extension == "sphysique"))
        .map(|asset| {
            let mesh = meta::read(&sidecar_path(&asset.source)).unwrap().id;
            assert_eq!(asset.id, Physique::id(mesh), "a reader finds it by the mesh it draws");
            let stem = asset.output.file_stem().unwrap().to_str().unwrap();
            let name = if bosses.contains(&mesh) { format!("boss {mesh}") } else { stem.to_owned() };
            let bytes = read(&asset.output);
            let physique = Physique::from_cooked(&bytes).unwrap_or_else(|error| panic!("{name}: {error}"));
            let skeleton = report.assets.iter().find(|asset| asset.id == physique.rig).expect("its skeleton");
            Body {
                skeleton: read(&skeleton.output),
                report: fs::read_to_string(report_path(&asset.output)).expect("a report beside it"),
                name,
                bytes,
                physique,
            }
        })
        .collect();
    bodies.sort_by(|a, b| a.name.cmp(&b.name));
    bodies
}

/// The desktop's, cooked once for the whole binary.
fn shipped() -> &'static [Body] {
    static SHIPPED: OnceLock<Vec<Body>> = OnceLock::new();
    SHIPPED.get_or_init(|| bodies(Cook::Desktop))
}

fn shipped_named(name: &str) -> &'static Body {
    shipped().iter().find(|body| body.name == name).unwrap_or_else(|| panic!("{name}"))
}

/// The number after `"key": ` in what `report` says of the skin without the hands, which a body is judged by: one
/// round capsule can't be both as wide and as thin as a palm.
fn number(report: &str, key: &str) -> f64 {
    field(report.split_once("\"skin_without_hands\"").expect("a report says that").1, key)
}

/// The first number called `key` in `text`, a part of a report.
fn field(text: &str, key: &str) -> f64 {
    let after = text.split_once(&format!("\"{key}\": ")).unwrap_or_else(|| panic!("{key}")).1;
    after.split([',', '\n']).next().unwrap().trim().parse().unwrap()
}

/// Every kind's bytes, on every system: `ci.yml` runs this on x86-64 and AArch64.
#[test]
fn the_cooked_bodies_are_the_same_bytes_everywhere() {
    let pins = [
        ("VRM1_Constraint_Twist_Sample", "af8e025b937da56f90dc6b2b5e820a8563cd1674bdca053b449c9fed5432294e"),
        (
            "boss 322aa57e-957d-45f1-8d51-0c1d80f5d1d6",
            "e0485fb4309057886f4c9438fbfefee68136f72df1b8f224cf01d3b1d613492f",
        ),
        (
            "boss 49e92e56-e2b1-4cb0-93b9-6c7aef439350",
            "5c555e5ed03ef00caa5432b85725d6590c4cb5023b73fbf66f064e566b3683ea",
        ),
        ("character", "9115de1f7c398e58dd01d95c81854fa41bccb299cffbc65469001d50f44bf257"),
        ("dockhand", "b5662c4069ba7661da16dfbebe8dabeb7941e3cd32b26c182beadb202872f60f"),
        ("ember_lancer", "03fbbc3ae1af73f4fdb35cbcaa33394e62db3bebbc3d63f483df61f5371b3ee2"),
        ("hero", "d1ec118af63078e5bdb8d04ccaaa3dadf6c75ca882358ae4a6b125ad5b77701b"),
        ("lady", "7fe677f88720c04feb9540d71b29b7acd97ffb440259675a3fb5bccab83a603c"),
        ("lancer", "5bfccc907a43305303d764621f29eacabba603bc498b67581335f8d44e2f8b46"),
        ("porter", "e5873624a69241c58455156ef283d9d4fcc24e41dad09dbbc09bd8d4ceee6af1"),
        ("wren", "afb57346fc34e7aae39009492407e5fd7308a9c6dc20fd4d31ef48f8336f0b99"),
    ];
    let cooked: Vec<_> =
        shipped().iter().map(|body| (body.name.as_str(), blake3::hash(&body.bytes).to_hex())).collect();
    let cooked: Vec<_> = cooked.iter().map(|(name, hash)| (*name, hash.as_str())).collect();
    assert_eq!(cooked, pins);
}

/// And every kind's report, whose numbers are what a body is judged by and are in no body's bytes.
#[test]
fn the_reports_of_the_cooked_bodies_are_the_same_everywhere() {
    let pins = [
        ("VRM1_Constraint_Twist_Sample", "fdfe5e992a119b95d303a51386bb1dad446eabcd916611892c606504e295da0d"),
        (
            "boss 322aa57e-957d-45f1-8d51-0c1d80f5d1d6",
            "6bf21ffb4ffcd74fdbbccf7ddbe1b7d8b1d57c71e8d3cd0345837d2081f0d033",
        ),
        (
            "boss 49e92e56-e2b1-4cb0-93b9-6c7aef439350",
            "9d2a1a2683401b15fd104af922ec16da77f0008b00143b21c817fdc0c441f6e4",
        ),
        ("character", "1b723c9b8dcb22d10183d951d18f529aecaebb1616d6b2f8f929c08cbc89c614"),
        ("dockhand", "aa92e1998c1c7d22b1fa0b4b6f63bb0ce28bf704bfae65cf8d620ed12b91de57"),
        ("ember_lancer", "a786f3013afabbf75f6053d34e0c24ba7415b345eaf41ee159167b18d1c124ef"),
        ("hero", "547abfdddd7e7a26c8786d4a6904cb6bfc593d4f2c179a178d4beed5f3ca8dc7"),
        ("lady", "7bc6f6974519f6ab16e72a3a832880d02eebe45b89f3415a1f67a5d0cb4a9fed"),
        ("lancer", "c72239462cee903b4357da9bf6bf8669bbcc6a7d110aee3f80973bfe8b8c24cc"),
        ("porter", "fdc401fc99ea7c935c20a8bdf26cc25318286bda8629e5bb480aac1569c743b8"),
        ("wren", "2a1752ed1abd383bcefaeb707f6c1cf3e2ae7a40d19e29357d9e59de6435e4ab"),
    ];
    let reports: Vec<_> = shipped()
        .iter()
        .map(|body| (body.name.as_str(), blake3::hash(body.report.as_bytes()).to_hex()))
        .collect();
    let reports: Vec<_> = reports.iter().map(|(name, hash)| (*name, hash.as_str())).collect();
    assert_eq!(reports, pins);
}

#[test]
fn a_second_cook_makes_the_same_bodies() {
    for (first, second) in shipped().iter().zip(bodies(Cook::Desktop)) {
        assert_eq!(first.name, second.name);
        assert_eq!(first.bytes.as_slice(), second.bytes.as_slice(), "{}", first.name);
        assert_eq!(first.report, second.report, "{}", first.name);
    }
}

/// Each body but for its hands holds nine in ten of its skin's vertices and says how near it lies to them, stands on
/// its soles, and is made of the same parts as every other. Where it stands and holds on, its capsules are within
/// 10 mm of its skin: a contact can only bring the two together by a few.
#[test]
fn every_body_holds_its_skin_and_stands_on_its_soles() {
    assert_eq!(shipped().len(), 11);
    for body in shipped() {
        let Body { name, physique, report, .. } = body;
        assert_eq!(physique.fit, FitSource::Mesh, "{name}");
        let (inside, median) = (number(report, "inside_percent"), number(report, "median_mm"));
        eprintln!(
            "{name}: {inside} % of its vertices inside, the middle one {median} mm away, {} m tall",
            physique.measures.stature
        );
        assert!(inside >= 90.0, "{name}: {inside} %");
        assert_eq!(physique.anchors.len(), ANCHORS.len(), "{name}");
        for (anchor, at) in ANCHORS.iter().zip(&physique.anchors) {
            if ["palm", "hand_back", "instep", "heel", "ball"].iter().any(|part| anchor.starts_with(part)) {
                assert!(at.offset.abs() <= 0.01, "{name}: its {anchor} is {} m off its capsule", at.offset);
            }
        }
        let mass: f32 = physique.segments.iter().map(|segment| segment.mass).sum();
        assert!((mass - physique.measures.mass).abs() < 1e-3, "{name}: {mass} kg");

        // In the foot's own frame, whose up is the model's as long as the foot rests level: the sole's anchor, and
        // the capsule under it.
        for (foot, heel) in [(ProxyId::LeftFoot, "heel_l"), (ProxyId::RightFoot, "heel_r")] {
            let frames = rest(body);
            let frame = frames[foot.segment().index()];
            let height = |point: [f32; 3]| (frame * glam::Vec3::from(point).extend(1.0)).y;
            let capsule = &physique.proxies[foot.index()];
            let lowest = (height(capsule.a) - capsule.radius_a).min(height(capsule.b) - capsule.radius_b);
            let sole = height(physique.anchors[AnchorId::named(heel).unwrap().index()].point);
            // The anchor is where a ray meets a sole that needn't be flat.
            let near = physique.measures.stature * 0.01;
            assert!(lowest > sole - near, "{name}: its foot goes {} m under its sole", sole - lowest);
        }
    }
}

/// How far past its joints the end of an arm's or a leg's capsule may lie, on a body with a leg of 0.8 m: what the fit
/// allows, and the half millimetre its search stops within.
const OVER: f32 = 0.0205;

/// The upper and the lower capsule of each arm and leg, and the segment after them.
const LIMBS: [(ProxyId, ProxyId, SegmentId); 4] = [
    (ProxyId::LeftUpperArm, ProxyId::LeftForearm, SegmentId::LeftHand),
    (ProxyId::RightUpperArm, ProxyId::RightForearm, SegmentId::RightHand),
    (ProxyId::LeftThigh, ProxyId::LeftShin, SegmentId::LeftFoot),
    (ProxyId::RightThigh, ProxyId::RightShin, SegmentId::RightFoot),
];

/// A limb's capsules end at its joints, by a document too. So where a knee or an elbow bends by 90 degrees, neither
/// the thigh's ball there nor the shin's reaches further past the joint than its own radius and that little more: no
/// contact is felt where there is no leg.
#[test]
fn a_bent_knee_or_elbow_leaves_no_capsule_standing_past_it() {
    for body in shipped() {
        let Body { name, physique, .. } = body;
        let frames = rest(body);
        let at = |id: SegmentId| frames[id.index()].w_axis.truncate();
        let [hip, knee, ankle] = [SegmentId::LeftThigh, SegmentId::LeftShin, SegmentId::LeftFoot].map(at);
        let over = OVER * ((knee - hip).length() + (ankle - knee).length()) / 0.8;
        let ends = |id: ProxyId, frame: glam::Mat4| {
            let capsule = &physique.proxies[id.index()];
            [capsule.a, capsule.b].map(|end| frame.transform_point3(end.into()))
        };
        for (upper, lower, end) in LIMBS {
            let [root, joint, tip] = [upper.segment(), lower.segment(), end].map(at);
            for (id, from, to) in [(upper, root, joint), (lower, joint, tip)] {
                let along = (to - from).normalize();
                let [a, b] = ends(id, frames[id.segment().index()]);
                let past = (from - a).dot(along).max((b - to).dot(along));
                assert!(
                    past <= over,
                    "{name}: its {id:?} ends {past} m past its joint, where {over} is allowed"
                );
            }

            let JointLimit::Hinge { axis, reference, range, .. } =
                physique.segments[lower.segment().index()].limit
            else {
                panic!("{name}: an elbow and a knee are hinges")
            };
            let right_angle = std::f32::consts::FRAC_PI_2;
            assert!(range[0] < 0.0 && range[1] > right_angle, "{name}: {range:?}");
            let straight = frames[lower.segment().index()];
            let above = glam::Quat::from_mat4(&frames[upper.segment().index()]);
            let turn = sapphire_math::det::quat_from_axis_angle(axis.into(), right_angle);
            let bent = glam::Mat4::from_rotation_translation(
                above * glam::Quat::from_array(reference) * turn,
                joint,
            );
            let turned = bent * sapphire_math::det::mat4_inverse(&straight);
            let foot = turned.transform_point3(tip);
            let (thigh, shin) = ((joint - root).normalize(), (foot - joint).normalize());
            // Some rest with theirs a little bent.
            assert!(thigh.dot(shin).abs() < 0.3, "{name}: {lower:?} bends by a right angle");
            // By a positive turn, an elbow brings its hand forward and a knee its foot back.
            let ahead = if lower >= ProxyId::LeftThigh { -1.0 } else { 1.0 };
            assert!(shin.z * ahead > 0.5, "{name}: its {lower:?} bends to {shin}");
            let [_, ball] = ends(upper, frames[upper.segment().index()]);
            let radius = physique.proxies[upper.index()].radius_b;
            let reach = (ball - joint).dot(thigh) + radius;
            assert!(reach <= radius + over, "{name}: its bent {upper:?} reaches {reach} m past its joint");
            let [ball, _] = ends(lower, bent);
            let radius = physique.proxies[lower.index()].radius_a;
            let reach = (joint - ball).dot(shin) + radius;
            assert!(reach <= radius + over, "{name}: its bent {lower:?} reaches {reach} m past its joint");
        }
    }
}

/// The body that its profile makes on its own skeleton, as a reader has it.
fn worn(body: &Body) -> sapphire_body::Body {
    let skeleton = Skeleton::read(&body.skeleton).unwrap();
    let worn = body_on(body.physique.clone(), body.physique.rig, skeleton);
    worn.unwrap_or_else(|error| panic!("{}: {error}", body.name)).expect("every kind has a body")
}

/// Where each segment rests in the model.
fn rest(body: &Body) -> Vec<glam::Mat4> {
    worn(body).rest().iter().map(matrix).collect()
}

fn matrix(frame: &Frame) -> glam::Mat4 {
    glam::Mat4::from_rotation_translation(frame.rotation, frame.translation)
}

/// Where a pose of `parents`' joints puts each joint in the model, and each segment of `physique`: by matrices from
/// the root down, with nothing of what a reader has.
fn by_matrices(physique: &Physique, parents: &[Option<usize>], pose: &[Transform]) -> [Vec<glam::Mat4>; 2] {
    let mut joints: Vec<glam::Mat4> = Vec::new();
    for (joint, parent) in pose.iter().zip(parents) {
        let local = matrix(&Frame::of(joint));
        joints.push(parent.map_or(local, |parent| joints[parent] * local));
    }
    let mut segments: Vec<glam::Mat4> = Vec::new();
    for segment in &physique.segments {
        segments.push(match segment.binding {
            SegmentBinding::Joint { joint, .. } => joints[usize::from(joint)],
            SegmentBinding::FixedParent { translation, rotation } => {
                let parent = segments[segment.parent.expect("it rides its parent").index()];
                let turn = glam::Quat::from_array(rotation);
                parent * glam::Mat4::from_rotation_translation(turn, translation.into())
            }
        });
    }
    [joints, segments]
}

/// The furthest that a point a metre from one of `a`'s frames is from the same point of `b`'s.
fn apart(a: &[glam::Mat4], b: &[glam::Mat4]) -> f32 {
    assert_eq!(a.len(), b.len());
    let points = [glam::Vec3::X, glam::Vec3::Y, glam::Vec3::Z];
    let pairs = a.iter().zip(b).flat_map(|pair| points.map(|point| (pair, point)));
    pairs.map(|((a, b), at)| (a.transform_point3(at) - b.transform_point3(at)).length()).fold(0.0, f32::max)
}

/// A pose of every body goes from its joints to its segments and back, with every joint turned, helpers too. The
/// segments are where matrices put them, and so are all the joints once they're back, fingers and hair with them.
#[test]
fn every_bodys_pose_goes_to_segments_and_back() {
    for body in shipped() {
        let (skeleton, name) = (Skeleton::read(&body.skeleton).unwrap(), &body.name);
        let worn = worn(body);
        let parents: Vec<_> = (0..skeleton.len()).map(|joint| skeleton.parent(joint)).collect();
        let resting: Vec<Transform> = skeleton
            .rest
            .iter()
            .map(|rest| {
                let rest = rest.to_native();
                let turn = sapphire_math::det::quat_normalize(glam::Quat::from_array(rest.rotation));
                Transform::from_translation_rotation(rest.translation.into(), turn)
            })
            .collect();
        assert!(apart(&rest(body), &by_matrices(&body.physique, &parents, &resting)[1]) < 1e-5, "{name}");

        let mut worst = [0.0_f32; 2];
        for seed in 0..8 {
            // At rest, and then every joint turned its own way by up to 2 radians.
            let mut pose = resting.clone();
            for (joint, local) in pose.iter_mut().enumerate() {
                let part = |by: usize| ((joint * 31 + seed * 17) * by % 101) as f32 / 101.0 - 0.5;
                let axis = glam::Vec3::new(part(3), part(7), part(11) + 0.6).normalize();
                let angle = if seed == 0 { 0.0 } else { part(29) * 4.0 };
                let turn = sapphire_math::det::quat_from_axis_angle(axis, angle);
                local.rotation = sapphire_math::det::quat_mul(local.rotation, turn);
            }
            let [joints, segments] = by_matrices(&body.physique, &parents, &pose);
            let found = worn.segments_from_joints(&pose);
            let model: Vec<_> = sapphire_body::Body::in_model(&found).iter().map(matrix).collect();
            worst[0] = worst[0].max(apart(&model, &segments));

            // Every segment's own joint is put back from its rest, and the rest of the pose is left as it was.
            let mut back = pose.clone();
            for &id in SegmentId::ALL {
                let joint = usize::from(worn.ride(id).joint);
                back[joint] = resting[joint];
            }
            worn.joints_from_segments(&found, &mut back);
            worst[1] = worst[1].max(apart(&by_matrices(&body.physique, &parents, &back)[0], &joints));
        }
        eprintln!("{name}: its segments are within {} m, and its joints within {} m", worst[0], worst[1]);
        assert!(worst.iter().all(|&off| off < 2e-5), "{name}: {worst:?}");
    }
}

/// The five that wear the Lancer's skeleton weigh and bend as it does, by its ragdoll and its clips, and each is as
/// thick as its own mesh. The mesh names the skeleton its profile does.
#[test]
fn meshes_on_one_skeleton_share_its_masses_and_limits_and_not_its_shape() {
    let lancer = shipped_named("lancer");
    let bound = |body: &Physique| {
        body.segments.iter().map(|part| (part.mass, part.binding, part.limit)).collect::<Vec<_>>()
    };
    for name in ["ember_lancer", "dockhand", "lady", "porter"] {
        let other = shipped_named(name);
        assert_eq!(other.physique.rig, lancer.physique.rig, "{name}");
        assert_eq!(bound(&other.physique), bound(&lancer.physique), "{name}");
        assert_ne!(other.physique.proxies, lancer.physique.proxies, "{name}");
    }
    assert_ne!(shipped_named("hero").physique.rig, lancer.physique.rig);

    let (tree, out) = (TestDir::new("shared"), TestDir::new("shared_out"));
    copy_source("combat/lancer/lancer.glb", &tree.0);
    copy_source("ambient/lady/lady.glb", &tree.0);
    cook_tree(&tree.0, &out.0, None, Cook::Desktop).unwrap_or_else(|error| panic!("{error:?}"));
    let mesh =
        Mesh::from_cooked(&aligned(&fs::read(out.0.join("ambient/lady/lady.smesh")).unwrap())).unwrap();
    let skeleton = mesh.skin.as_ref().and_then(|skin| skin.skeleton).expect("it shares a skeleton");
    assert_eq!(skeleton, shipped_named("lady").physique.rig, "a profile is on the skeleton its mesh names");
}

/// The phones cut the look-dev character's skeleton and mesh. Its body is made of the cut ones, rides the same bones
/// at the cut skeleton's joints, and is as heavy.
#[test]
fn the_phones_body_rides_the_cut_skeleton() {
    let phones = bodies(Cook::Mobile);
    let phone = phones.iter().find(|body| body.name == "character").unwrap();
    let desktop = shipped_named("character");
    let bones = |body: &Body| -> Vec<Option<String>> {
        let skeleton = Skeleton::read(&body.skeleton).unwrap();
        let name = |joint: u16| skeleton.names[usize::from(joint)].to_string();
        let segments = body.physique.segments.iter();
        segments
            .map(|segment| match segment.binding {
                SegmentBinding::Joint { joint, .. } => Some(name(joint)),
                SegmentBinding::FixedParent { .. } => None,
            })
            .collect()
    };
    assert_eq!(bones(phone), bones(desktop));
    assert!(phone.physique.joint_count < desktop.physique.joint_count, "the phones' skeleton is cut");
    assert_eq!(phone.physique.measures.mass, desktop.physique.measures.mass);
    for body in &phones {
        assert!(number(&body.report, "inside_percent") >= 90.0, "{} on phones", body.name);
    }
}

/// `data` as a body document of the source at `model`.
fn write_document(model: &Path, data: &str) {
    let text = format!("(type: \"sapphire::assets::PhysiqueOverride\", version: 1, data: ({data}))");
    fs::write(document_path(model), text).unwrap();
}

/// A document that its body can't have is refused by the document and its field, and so is one beside a source that
/// makes no body, by why it makes none. `content check` cooks the tree and prints these.
#[test]
fn a_bad_document_is_refused_by_its_name_and_field() {
    let (tree, out) = (TestDir::new("refused"), TestDir::new("refused_out"));
    let warrior = copy_source("combat/enemy/warrior.glb", &tree.0);
    for (data, field) in [
        ("anchors: {\"elbow\": (radius: 0.1)}", "anchors.elbow"),
        ("skin: (slots: [\"Cape\"])", "skin.slots[0]"),
        ("soft: {Abdomen: 2.0}", "soft.Abdomen"),
        ("anchors: {\"crown\": (point: (0.0, 230.0, 0.0))}", "anchors.crown.point"),
        ("limits: {LeftShin: Hinge(range: (10.0, 0.0))}", "limits.LeftShin.range"),
    ] {
        write_document(&warrior, data);
        let error = cook_tree(&tree.0, &out.0, None, Cook::Desktop).expect_err(data);
        let refusal = Refusal::of_cook(&error);
        assert_eq!(refusal.field.as_deref(), Some(field), "{data}: {error:?}");
        assert_eq!(refusal.source.as_deref(), Some(document_path(&warrior).as_path()), "{data}");
        let options = content_check::Options {
            source: &tree.0,
            out: &out.0,
            cook: Cook::Desktop,
            cache: None,
            locked: true,
        };
        let checked = content_check::content_check(&options, &[]).unwrap_or_else(|error| panic!("{error:?}"));
        let printed = content_check::report(&checked);
        assert!(printed.contains(field) && printed.contains("warrior.body.ron"), "{data}: {printed}");
    }
    write_document(&warrior, "skin: (colour: 1)");
    let error = cook_tree(&tree.0, &out.0, None, Cook::Desktop).expect_err("a field nobody knows");
    assert_eq!(Refusal::of_cook(&error).source.as_deref(), Some(document_path(&warrior).as_path()));

    write_document(&warrior, "asymmetric: true");
    let mut sidecar = meta::read(&sidecar_path(&warrior)).unwrap();
    let ImportSettings::Gltf(settings) = &mut sidecar.importer else { panic!("a glTF") };
    settings.clips.as_mut().expect("its clips").humanoid.clear();
    fs::write(sidecar_path(&warrior), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();
    let error = cook_tree(&tree.0, &out.0, None, Cook::Desktop).expect_err("no map");
    let refusal = Refusal::of_cook(&error);
    assert_eq!(refusal.source.as_deref(), Some(document_path(&warrior).as_path()));
    assert!(refusal.message.contains("has no humanoid map to make a body from"), "{}", refusal.message);
}

/// A cached cook makes a body again when its document, its skeleton's ragdoll document or its clips change, and no
/// body that reads none of them. Its report follows it, also out of the cache, and goes when it does.
#[test]
fn a_cached_cook_recooks_a_body_for_what_it_reads() {
    let tree = TestDir::new("cached");
    let (out, cache) = (TestDir::new("cached_out"), TestDir::new("cached_cache"));
    let lancer = copy_source("combat/lancer/lancer.glb", &tree.0);
    let lady = copy_source("ambient/lady/lady.glb", &tree.0);
    let clip = copy_source("combat/lancer/backstep.keypose.ron", &tree.0);
    copy_source("combat/hero/hero.vrm", &tree.0);
    let cooked = |what: &str| -> Vec<String> {
        let report = cook_tree(&tree.0, &out.0, Some(&cache.0), Cook::Desktop)
            .unwrap_or_else(|error| panic!("{what}: {error:?}"));
        let mut names: Vec<_> = report
            .assets
            .iter()
            .filter(|asset| asset.status != CookStatus::UpToDate)
            .map(|asset| asset.output.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    };
    let body = |relative: &str| {
        let profile = out.0.join(relative);
        (fs::read(&profile).unwrap(), fs::read_to_string(report_path(&profile)).unwrap())
    };
    let ladys = || body("ambient/lady/lady.sphysique");
    let lancers = || body("combat/lancer/lancer.sphysique");
    cooked("the first cook");
    let (plain, first) = (ladys(), lancers());
    assert!(cooked("again").is_empty(), "nothing recooks unchanged");

    let document = fs::read_to_string(document_path(&lady)).unwrap();
    write_document(&lady, "");
    assert_eq!(cooked("a document"), ["lady.sphysique"], "its document is its own body's alone");
    let changed = ladys();
    assert!(changed.0 != plain.0 && changed.1 != plain.1);
    fs::write(document_path(&lady), document).unwrap();
    // One found in the cache, and one whose file is gone while the profile is up to date.
    assert_eq!(cooked("the document back"), ["lady.sphysique"]);
    assert_eq!(ladys(), plain);
    fs::remove_file(report_path(&out.0.join("ambient/lady/lady.sphysique"))).unwrap();
    assert!(cooked("no report").is_empty());
    assert_eq!(ladys(), plain);

    let ragdoll = sapphire_pipeline::ragdoll::document_path(&lancer);
    let heavy =
        "(type: \"sapphire::assets::RagdollOverride\", version: 1, data: (bodies: {Head: (mass: 6.0)}))";
    fs::write(&ragdoll, heavy).unwrap();
    let both = ["lady.sphysique", "lancer.sphysique", "lancer.sragdoll"];
    assert_eq!(cooked("the skeleton's ragdoll"), both, "both weigh what the skeleton's ragdoll does");
    let head =
        |bytes: &[u8]| Physique::from_cooked(&aligned(bytes)).unwrap().segments[SegmentId::Head.index()].mass;
    assert_eq!((head(&ladys().0), head(&lancers().0)), (6.0, 6.0));
    fs::remove_file(&ragdoll).unwrap();
    cooked("no ragdoll document");
    assert_eq!((ladys(), lancers()), (plain.clone(), first.clone()), "back to what they were");

    // The head turned further than its limit, for a moment.
    let backstep = fs::read_to_string(&clip).unwrap();
    fs::write(&clip, backstep.replacen("Head: (x: -6, y: 32, z: 0)", "Head: (x: -6, y: 70, z: 0)", 1))
        .unwrap();
    let both = ["backstep.sclip", "lady.sphysique", "lancer.sphysique"];
    assert_eq!(cooked("the skeleton's clip"), both, "both bend as far as the skeleton's clips do");
    let twist = |bytes: &[u8]| match Physique::from_cooked(&aligned(bytes)).unwrap().segments
        [SegmentId::Head.index()]
    .limit
    {
        JointLimit::SwingTwist { twist, .. } => twist,
        ref other => panic!("{other:?}"),
    };
    assert_ne!(twist(&ladys().0), twist(&plain.0));
    assert_eq!(twist(&ladys().0), twist(&lancers().0));
    fs::write(&clip, backstep).unwrap();
    cooked("the clip back");
    assert_eq!((ladys(), lancers()), (plain.clone(), first), "back to what they were");

    let mut sidecar = meta::read(&sidecar_path(&lady)).unwrap();
    sidecar.cook = false;
    fs::write(sidecar_path(&lady), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();
    cooked("the lady left out");
    let left: Vec<_> = fs::read_dir(out.0.join("ambient/lady")).map(|dir| dir.count()).into_iter().collect();
    assert!(left.iter().all(|&count| count == 0), "her profile and its report are gone: {left:?}");
}

/// Clips widen limits: a clip on the Lancer's skeleton is one more thing that its bodies cook from.
#[test]
fn a_skeletons_clips_widen_its_bodies_limits() {
    let without = {
        let (tree, out) = (TestDir::new("still"), TestDir::new("still_out"));
        copy_source("combat/hero/hero.vrm", &tree.0);
        cook_tree(&tree.0, &out.0, None, Cook::Desktop).unwrap_or_else(|error| panic!("{error:?}"));
        let bytes = fs::read(out.0.join("combat/hero/hero.sphysique")).unwrap();
        Physique::from_cooked(&aligned(&bytes)).unwrap()
    };
    let with = &shipped_named("hero").physique;
    let foot = |body: &Physique| match body.segments[SegmentId::LeftFoot.index()].limit {
        JointLimit::SwingTwist { swing, .. } => swing,
        ref other => panic!("{other:?}"),
    };
    let (still, moving) = (foot(&without), foot(with));
    assert!(moving[0] < still[0] && moving[1] > still[1], "{still:?} {moving:?}");
    assert_eq!(without.proxies, with.proxies, "a clip changes no shape");
}

/// No clip takes a limit further than a body goes, and the report says which would, by its joint and its tick: here one
/// that turns the Lancer's head right round.
#[test]
fn a_clip_that_turns_a_joint_too_far_is_named_and_not_followed() {
    let most = 115.01_f32.to_radians();
    for Body { name, physique, .. } in shipped() {
        for segment in &physique.segments {
            match segment.limit {
                JointLimit::SwingTwist { swing, twist, .. } | JointLimit::Wrist { swing, twist, .. } => {
                    let far = swing.iter().chain(&twist).fold(0.0_f32, |most, bound| most.max(bound.abs()));
                    assert!(far <= most, "{name}: its {:?} turns {} degrees", segment.id, far.to_degrees());
                }
                JointLimit::Hinge { range, turn, .. } => {
                    assert!(
                        range[0] > -0.35 && range[1] < 2.9 && turn.iter().all(|bound| bound.abs() < 1.4),
                        "{name}: its {:?} bends {range:?} and turns {turn:?}",
                        segment.id
                    );
                }
                JointLimit::Free => {}
            }
        }
    }

    let (tree, out) = (TestDir::new("too_far"), TestDir::new("too_far_out"));
    copy_source("combat/lancer/lancer.glb", &tree.0);
    let clip = copy_source("combat/lancer/backstep.keypose.ron", &tree.0);
    let backstep = fs::read_to_string(&clip).unwrap();
    let (before, key) = backstep.split_once("(tick: 8,").expect("a key at tick 8");
    let (start, head) = key.split_once("Head: (").expect("a head turned at tick 8");
    assert!(!start.contains("(tick: "), "tick 8's own head");
    let (_, rest) = head.split_once(')').expect("the end of its turn");
    fs::write(&clip, format!("{before}(tick: 8,{start}Head: (x: -6, y: 150, z: 0){rest}")).unwrap();
    cook_tree(&tree.0, &out.0, None, Cook::Desktop).unwrap_or_else(|error| panic!("{error:?}"));
    let profile = out.0.join("combat/lancer/lancer.sphysique");
    let report = fs::read_to_string(report_path(&profile)).unwrap();
    let findings = report.split_once("\"clips_past_limits\"").expect("findings").1;
    let head = findings
        .split('{')
        .find(|finding| finding.contains("\"Head\"") && finding.contains("\"backstep\""))
        .unwrap_or_else(|| panic!("its head: {findings}"));
    assert!(head.contains("\"tick\": 8,") && head.contains("\"twist\""), "{head}");
    let (angle, most) = (field(head, "angle"), field(head, "limit"));
    assert!(angle.abs() > 100.0 && most.abs() < 90.0, "{head}");
    // Its limit went as far as a head does, and no further.
    let physique = Physique::from_cooked(&aligned(&fs::read(&profile).unwrap())).unwrap();
    let JointLimit::SwingTwist { twist, .. } = physique.segments[SegmentId::Head.index()].limit else {
        panic!("a head swings and twists")
    };
    let far = twist[usize::from(angle > 0.0)].to_degrees();
    assert!((far - most as f32).abs() < 0.01, "{far} degrees, where a clip takes it to {most}");
}

/// A source that makes no body cooks the cook's none, and says why on every cook, cached or not (the warrior, its
/// map naming its left foot's joint for its toes as well).
#[test]
fn a_body_that_cannot_be_made_warns_on_every_cook() {
    let (tree, cache) = (TestDir::new("none"), TestDir::new("none_cache"));
    let warrior = copy_source("combat/enemy/warrior.glb", &tree.0);
    fs::remove_file(document_path(&warrior)).unwrap();
    let mut sidecar = meta::read(&sidecar_path(&warrior)).unwrap();
    let ImportSettings::Gltf(settings) = &mut sidecar.importer else { panic!("a glTF") };
    let humanoid = &mut settings.clips.as_mut().expect("its clips").humanoid;
    let foot = humanoid[&sapphire_assets::rig::HumanBone::LeftFoot].clone();
    humanoid.insert(sapphire_assets::rig::HumanBone::LeftToes, foot);
    fs::write(sidecar_path(&warrior), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();
    let (first, second) = (TestDir::new("none_out"), TestDir::new("none_again"));
    for (out, status) in
        [(&first, CookStatus::Cooked), (&first, CookStatus::UpToDate), (&second, CookStatus::Cached)]
    {
        let report = cook_tree(&tree.0, &out.0, Some(&cache.0), Cook::Desktop)
            .unwrap_or_else(|error| panic!("{status:?}: {error:?}"));
        let body = report
            .assets
            .iter()
            .find(|asset| asset.output.extension().is_some_and(|extension| extension == "sphysique"))
            .expect("the warrior plans a body");
        assert_eq!(body.status, status);
        let warning = body.warning.as_deref().unwrap_or_else(|| panic!("{status:?}: no warning"));
        assert!(warning.starts_with("cooks no body profile: its skeleton makes no body"), "{warning}");
        let none = Physique::from_cooked(&aligned(&fs::read(&body.output).unwrap())).unwrap();
        assert!(none.is_none(), "{status:?}");
        assert!(!report_path(&body.output).exists(), "{status:?}: nothing to report on");
    }
}
