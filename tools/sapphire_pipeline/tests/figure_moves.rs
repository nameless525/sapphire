//! The generated figures' clips (M3 C2) against the moves drawn under them. A move's frame data is tuned in its
//! document and its clip is posed in `tools/motion/`, so these hold the two together where it shows: feet land
//! when a move's hits and cues say they do.

#![allow(
    clippy::disallowed_methods,
    reason = "a test's own measurements are never cooked (the crate's clippy.toml)"
)]

use std::path::{Path, PathBuf};

use glam::{Affine3A, Quat, Vec3};
use sapphire_assets::skeleton::{NO_PARENT, Skeleton};
use sapphire_core::Name;
use sapphire_moves::{MoveSet, MoveSetDocument};
use sapphire_pipeline::clip::SampledClip;
use sapphire_pipeline::clip::retarget::HumanMap;
use sapphire_pipeline::import::gltf;
use sapphire_pipeline::keypose;
use sapphire_pipeline::meta::{self, sidecar_path};

fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content")
}

/// The terrace boss: its folder, and its model's name. Its stomp's clip finds it, as code names no zone's boss.
fn boss() -> (&'static str, &'static str) {
    let folders = std::fs::read_dir(content().join("combat")).expect("the fighters' folders");
    let mut stomps = folders
        .map(|folder| folder.expect("a folder").path())
        .filter(|folder| folder.join("stomp.keypose.ron").is_file());
    let folder = stomps.next().expect("a fighter that stomps");
    assert_eq!(stomps.next(), None, "one fighter stomps, so its clip says who it is");
    let name: &str = folder.file_name().and_then(|name| name.to_str()).expect("a name").to_owned().leak();
    (name, name)
}

struct Figure {
    folder: PathBuf,
    skeleton: Skeleton,
    map: HumanMap,
    set: MoveSet,
}

impl Figure {
    fn load((folder, name): (&str, &str)) -> Self {
        let folder = content().join("combat").join(folder);
        let model = folder.join(format!("{name}.glb"));
        let imported = gltf::import(&model).expect("the figure");
        let skeleton = Skeleton::new(&imported.skin.as_ref().expect("skinned").joints);
        let settings = meta::read(&sidecar_path(&model)).expect("its sidecar");
        let bones = &settings.importer.clips().expect("a model's settings").humanoid;
        let map = HumanMap::from_names(bones, &skeleton).expect("a humanoid");
        let text = std::fs::read_to_string(folder.join(format!("{name}.moves.ron"))).expect("its moves");
        let set = MoveSetDocument::parse(&text).expect("they parse").compile().expect("they compile");
        Self { folder, skeleton, map, set }
    }

    /// The clip a move of this name plays.
    fn clip(&self, mv: &str) -> SampledClip {
        let path = self.folder.join(format!("{mv}.keypose.ron"));
        let document = keypose::read(&std::fs::read(&path).expect("the move's clip")).expect("it reads");
        keypose::sample(&document, mv, &self.skeleton, &self.map, &[]).expect("it samples")
    }

    /// Where the clip draws a point that rides a joint, in the fighter's own space.
    fn drawn(&self, clip: &SampledClip, tick: usize, joint: &str, point: Vec3) -> Vec3 {
        let skeleton = &self.skeleton;
        let mut at = point;
        let mut up = Some(skeleton.names.iter().position(|name| name == joint).expect("the rig's joint"));
        while let Some(joint) = up {
            let rest = &skeleton.rest[joint];
            let turned = clip.rotations.iter().find(|(driven, _)| usize::from(*driven) == joint);
            let moved = clip.translations.iter().find(|(driven, _)| usize::from(*driven) == joint);
            let local = Affine3A::from_scale_rotation_translation(
                Vec3::from(rest.scale),
                turned.map_or(Quat::from_array(rest.rotation), |(_, samples)| samples[tick]),
                moved.map_or(Vec3::from(rest.translation), |(_, samples)| samples[tick]),
            );
            at = local.transform_point3(at);
            let parent = skeleton.parents[joint];
            up = (parent != NO_PARENT).then_some(usize::from(parent));
        }
        at
    }
}

/// The boss's stomp shakes the ground round its foot, so its hit starts, and its dust and thud come, as the
/// foot lands.
#[test]
fn a_stomp_hits_as_the_foot_lands() {
    let figure = Figure::load(boss());
    let (_, stomp) = figure.set.find(Name::new("stomp")).expect("the move");
    let clip = figure.clip("stomp");
    let height = |tick: u32| figure.drawn(&clip, tick as usize, "foot.r", Vec3::ZERO).y;
    let planted = height(0) + 0.02;
    assert!(height(stomp.hitboxes[0].span.from) <= planted, "the hit starts with the foot in the air");
    let thud = stomp.cues.iter().find(|cue| cue.name() == Name::new("heavy_land")).expect("the thud").at;
    assert!(height(thud) <= planted, "the thud comes with the foot in the air");
    assert!(height(thud - 1) > planted, "the foot was down before the thud");
}
