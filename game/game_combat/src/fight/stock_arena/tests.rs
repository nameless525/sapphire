//! The stock arena on the heroine as each platform cooks her (M7 C046). She and the warrior's blade cook from their
//! shipped sources in a scratch tree, their materials unbound so that no texture cooks, she with the cap
//! `sapphire_pipeline`'s `mobile_skeleton` test cuts her by. The rest is plain: the warrior is his joints in a chain,
//! and each body holds one clip that moves nothing. No GPU, and no cooked content.

use std::collections::BTreeMap;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::{env, fs, process};

use sapphire_anim::{AnimGraph, Clip, Joint, JointTransform, Target};
use sapphire_assets::graph::clip_id;
use sapphire_assets::skeleton::Skeleton;
use sapphire_gameplay::replay::{SCENARIOS, find_scenario};
use sapphire_pipeline::cook::{Cook, CookOptions, cook_dir};
use sapphire_pipeline::meta::{self, ImportSettings, sidecar_path};
use sapphire_pipeline::skeleton::JointCap;
use sapphire_serialize::cooked::AlignedVec;

use super::*;
use crate::arena;

/// What one cook makes of the two models, by asset.
struct Cooked(BTreeMap<AssetId, AlignedVec>);

impl Cooked {
    fn on(cook: Cook) -> Self {
        let dir = env::temp_dir().join(format!("sapphire_stock_arena_{cook}_{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
        let tree = dir.join("tree");
        fs::create_dir_all(&tree).unwrap();

        let source = content.join("lookdev/character/character.vrm");
        let mut sidecar = meta::read(&sidecar_path(&source)).unwrap();
        let ImportSettings::Vrm(settings) = &mut sidecar.importer else { panic!("she is a VRM") };
        settings.mesh.materials.clear();
        settings.mesh.merge.clear();
        settings.joints = JointCap { desktop: None, mobile: NonZeroU16::new(140) };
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

        let out = dir.join("out");
        let options = CookOptions { cook, cache: None, locked: true, editor: false };
        let report = cook_dir(&tree, &out, &options).unwrap_or_else(|error| panic!("{cook}: {error:?}"));
        let read = |path: &PathBuf| {
            let bytes = fs::read(path).unwrap();
            let mut aligned = AlignedVec::with_capacity(bytes.len());
            aligned.extend_from_slice(&bytes);
            aligned
        };
        let cooked = report.assets.iter().map(|asset| (asset.id, read(&asset.output))).collect();
        let _ = fs::remove_dir_all(&dir);
        Self(cooked)
    }

    fn mesh(&self, id: AssetId) -> Mesh {
        Mesh::from_cooked(&self.0[&id]).unwrap()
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

/// The blade's 16 capsules find their joints by name, so her desktop's skeleton and the phones' cut of it both bind
/// them, though a cut gives most another number. Her mesh's identity is all that refuses the phones' fight, which is
/// refused until both cooks hold one skeleton: with two, a phone and a desktop would never agree on a checksum.
#[test]
fn both_cooks_of_the_heroine_bind_by_name_and_only_her_meshs_identity_refuses_the_phones() {
    let [desktop, phones] = [Cook::Desktop, Cook::Mobile].map(Cooked::on);
    let mesh = desktop.mesh(BODY_MESH);
    assert_eq!(
        BODY.floor.to_bits(),
        mesh.streams.bounds.min[1].max(0.0).to_bits(),
        "the floor her body stands on is her desktop mesh's lowest vertex"
    );
    let fight = stand(&desktop.arena(&mesh)).expect("the desktop's fight stands");
    assert!(fight.overhead_presentation_pair().is_some());

    let mut cut = phones.mesh(BODY_MESH);
    let number = |cooked: &Cooked, name: &str| {
        let skeleton = cooked.mesh(BODY_MESH).skin.unwrap().skeleton.unwrap();
        let names = Skeleton::from_cooked(&cooked.0[&skeleton]).unwrap().names;
        names.iter().position(|joint| joint == name).unwrap()
    };
    for name in ["J_Bip_L_UpperArm", "J_Bip_R_UpperArm", "J_Bip_L_UpperLeg", "J_Bip_R_UpperLeg"] {
        assert_ne!(number(&desktop, name), number(&phones, name), "{name}: the cut moves no number");
    }
    let refused = stand(&phones.arena(&cut)).err().expect("the phones' fight is refused");
    assert!(refused.contains("heroine mesh lacks the authored geometry"), "{refused}");

    cut.authored_geometry = mesh.authored_geometry;
    let fight = stand(&phones.arena(&cut)).expect("her mesh's identity was all that refused it");
    assert!(fight.overhead_presentation_pair().is_some());
}
