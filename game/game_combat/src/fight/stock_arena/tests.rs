//! The stock arena on the heroine as each platform cooks her (M7 C046). She and the warrior's blade cook from their
//! shipped sources and sidecars in a scratch tree, only their materials unbound so that no texture cooks. The rest is
//! plain: the warrior is his joints in a chain, and each body holds one clip that moves nothing. No GPU, and no cooked
//! content.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{env, fs, process};

use sapphire_anim::{AnimGraph, Clip, Joint, JointTransform, Target};
use sapphire_assets::graph::clip_id;
use sapphire_assets::skeleton::Skeleton;
use sapphire_gameplay::replay::{SCENARIOS, find_scenario};
use sapphire_pipeline::cook::{Cook, CookOptions, cook_dir};
use sapphire_pipeline::meta::{self, ImportSettings, sidecar_path};
use sapphire_serialize::cooked::AlignedVec;

use super::*;
use crate::arena;

/// A cook's sources and what it writes, gone once it's read or has failed.
struct Scratch(PathBuf);

impl Scratch {
    fn new(cook: Cook) -> Self {
        let dir = env::temp_dir().join(format!("sapphire_stock_arena_{cook}_{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("tree")).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What one cook makes of the two models, by asset.
struct Cooked(BTreeMap<AssetId, AlignedVec>);

static DESKTOP: LazyLock<Cooked> = LazyLock::new(|| Cooked::on(Cook::Desktop));

impl Cooked {
    fn on(cook: Cook) -> Self {
        let scratch = Scratch::new(cook);
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
        let tree = scratch.0.join("tree");

        let source = content.join("lookdev/character/character.vrm");
        let mut sidecar = meta::read(&sidecar_path(&source)).unwrap();
        let ImportSettings::Vrm(settings) = &mut sidecar.importer else { panic!("she is a VRM") };
        settings.mesh.materials.clear();
        settings.mesh.merge.clear();
        sidecar.budget = None;
        let model = tree.join("character.vrm");
        fs::copy(&source, &model).unwrap();
        fs::write(sidecar_path(&model), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();

        let source = content.join("third_party/kaykit_skeletons/assets/Skeleton_Blade.gltf");
        let mut sidecar = meta::read(&sidecar_path(&source)).unwrap();
        let ImportSettings::Gltf(settings) = &mut sidecar.importer else { panic!("the blade is a glTF") };
        settings.materials.clear();
        let model = tree.join("Skeleton_Blade.gltf");
        fs::copy(&source, &model).unwrap();
        fs::copy(source.with_extension("bin"), model.with_extension("bin")).unwrap();
        fs::write(sidecar_path(&model), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();

        let out = scratch.0.join("out");
        let options = CookOptions { cook, cache: None, locked: true, editor: false };
        let report = cook_dir(&tree, &out, &options).unwrap_or_else(|error| panic!("{cook}: {error:?}"));
        let read = |path: &PathBuf| {
            let bytes = fs::read(path).unwrap();
            let mut aligned = AlignedVec::with_capacity(bytes.len());
            aligned.extend_from_slice(&bytes);
            aligned
        };
        Self(report.assets.iter().map(|asset| (asset.id, read(&asset.output))).collect())
    }

    fn mesh(&self, id: AssetId) -> Mesh {
        Mesh::from_cooked(&self.0[&id]).unwrap()
    }

    /// The number of her skeleton's joint called `name`.
    fn joint(&self, name: &str) -> usize {
        let skeleton = self.mesh(BODY_MESH).skin.unwrap().skeleton.unwrap();
        let names = Skeleton::from_cooked(&self.0[&skeleton]).unwrap().names;
        names.iter().position(|joint| joint == name).unwrap_or_else(|| panic!("she has no {name}"))
    }

    /// The stock arena with the heroine drawn by `mesh`.
    fn arena(&self, mesh: &Mesh) -> StockArenaAssets {
        let look = enemy::Look::warrior();
        let held = look.held.as_ref().expect("the warrior holds his blade");
        let skeleton_id = mesh.skin.as_ref().unwrap().skeleton.unwrap();
        let skeleton = Skeleton::from_cooked(&self.0[&skeleton_id]).unwrap();
        let warrior: Vec<_> = enemy::joint_names(Some(&held.joint))
            .into_iter()
            .enumerate()
            .map(|(joint, name)| Joint {
                name: name.to_owned(),
                parent: joint.checked_sub(1).map(|parent| parent as u16),
                rest: JointTransform { translation: [0.0, 0.1, 0.0], ..JointTransform::IDENTITY },
            })
            .collect();
        StockArenaAssets {
            heroine: BodyAssets {
                graph: still(skeleton_id, &skeleton),
                rig: CpuResident::from_cooked(self.0[&BODY_RIG].clone()).unwrap(),
            },
            warrior: still(AssetId::from_bytes([0x77; 16]), &Skeleton::new(&warrior)),
            weapon: CpuResident::from_cooked(self.0[&held.mesh].clone()).unwrap(),
            heroine_mesh: CpuResident::from_cooked(mesh.to_cooked().unwrap()).unwrap(),
            look,
        }
    }
}

/// A body on `skeleton` whose graph holds one clip that moves nothing.
fn still(skeleton_id: AssetId, skeleton: &Skeleton) -> BodyGraphAssets {
    let clip = Clip {
        name: "still".into(),
        skeleton: Some(skeleton_id),
        joint_count: skeleton.names.len() as u32,
        rate: sapphire_assets::clip::DEFAULT_RATE,
        ticks: 30,
        ..Clip::default()
    };
    let id = AssetId::from_bytes([0x5f; 16]);
    let document = format!(
        r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
            clips: [(name: "still", source: "{id}")],
            locomotion: (
                start: "ground",
                states: [(name: "ground", plays: Clip(clip: "still", looping: true))],
            ),
            combat: (decay: 5, exit: 5, moves: []),
        ))"#
    );
    let mut graph = AnimGraph::from_document(&document).unwrap();
    graph.resolve(clip_id);
    let program = graph.compile_for(Target::COOKED).unwrap();
    BodyGraphAssets {
        graph: CpuResident::from_cooked(program.to_cooked().unwrap()).unwrap(),
        skeleton_id,
        skeleton: CpuResident::from_cooked(skeleton.to_cooked().unwrap()).unwrap(),
        clips: vec![(id, CpuResident::from_cooked(clip.to_cooked().unwrap()).unwrap())],
    }
}

/// `arena-fight` stood on `assets`, or why it isn't.
fn stand(assets: &StockArenaAssets) -> Result<Simulation, String> {
    let scenario = find_scenario(&SCENARIOS, arena::FIGHT_SCENARIO).unwrap();
    let (mut simulation, cast) = scenario.start(scenario.config).unwrap();
    assets.install(&mut simulation, &cast)?;
    Ok(simulation)
}

/// Each capsule's numbers on her desktop's skeleton, where it was fitted. A name that's another joint's binds too, and
/// then hits play on a body that isn't hers.
#[test]
fn each_capsule_is_on_the_joints_it_was_fitted_to() {
    let arena = DESKTOP.arena(&DESKTOP.mesh(BODY_MESH));
    let (shape, _) = overhead_profile::bind(0, [&arena.heroine_mesh, &arena.weapon]).unwrap();
    let joints: Vec<_> =
        shape.anatomy.iter().map(|c| c.ends.each_ref().map(|end| DESKTOP.joint(end.name))).collect();
    let fitted = [
        [22, 22],
        [21, 22],
        [18, 20],
        [1, 1],
        [146, 147],
        [147, 148],
        [92, 92],
        [93, 93],
        [148, 149],
        [94, 94],
        [151, 152],
        [152, 153],
        [121, 121],
        [122, 122],
        [153, 154],
        [123, 123],
    ];
    assert_eq!(joints, fitted);
}

/// Where her feet solve to is the arena's own number. A mesh's lowest vertex depends on the levels a cook keeps, and
/// the height is in the tables' hash, which every platform has to agree on.
#[test]
fn her_floor_is_the_arenas_and_not_the_drawn_meshs() {
    let mut mesh = DESKTOP.mesh(BODY_MESH);
    assert_eq!(
        BODY.floor.to_bits(),
        mesh.streams.bounds.min[1].max(0.0).to_bits(),
        "the number is her desktop mesh's lowest vertex, or 0 where that's under it"
    );
    let hash = |mesh: &Mesh| stand(&DESKTOP.arena(mesh)).expect("the desktop's fight stands").tables_hash();
    let stood = hash(&mesh);
    mesh.streams.bounds.min[1] = 0.01;
    assert_eq!(hash(&mesh), stood, "the drawn mesh's lowest vertex moved her floor");
}

/// The blade's 16 capsules find their joints by name, so her desktop's skeleton and the phones' cut of it both bind
/// them, though a cut gives most another number. Her mesh's identity is all that refuses the phones' fight, which is
/// refused until both cooks hold one skeleton: with two, a phone and a desktop would never agree on a checksum.
#[test]
fn both_cooks_of_the_heroine_bind_by_name_and_only_her_meshs_identity_refuses_the_phones() {
    let mesh = DESKTOP.mesh(BODY_MESH);
    let fight = stand(&DESKTOP.arena(&mesh)).expect("the desktop's fight stands");
    assert!(fight.overhead_presentation_pair().is_some());

    let phones = Cooked::on(Cook::Mobile);
    for name in ["J_Bip_L_UpperArm", "J_Bip_R_UpperArm", "J_Bip_L_UpperLeg", "J_Bip_R_UpperLeg"] {
        assert_ne!(DESKTOP.joint(name), phones.joint(name), "{name}: the cut moves no number");
    }
    let mut cut = phones.mesh(BODY_MESH);
    let refused = stand(&phones.arena(&cut)).err().expect("the phones' fight is refused");
    assert!(refused.contains("heroine mesh lacks the authored geometry"), "{refused}");

    cut.authored_geometry = mesh.authored_geometry;
    let fight = stand(&phones.arena(&cut)).expect("her mesh's identity was all that refused it");
    assert!(fight.overhead_presentation_pair().is_some());
}
