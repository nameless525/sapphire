//! The asset server still exposes the wire and reflection identities used by packs and tools.

use bevy_reflect::TypePath;
use sapphire_assets::clip::Clip;
use sapphire_assets::graph::GraphClip;
use sapphire_assets::graph::v2::{AnimGraph, GraphProgram, Parameter};
use sapphire_assets::rig::{CharacterRig, HumanBone};
use sapphire_assets::skeleton::Skeleton;
use sapphire_reflect::Versioned;

#[test]
fn pose_formats_keep_their_type_paths() {
    assert_eq!((Clip::type_path(), Clip::VERSION), ("sapphire::assets::Clip", 2));
    assert_eq!((Skeleton::type_path(), Skeleton::VERSION), ("sapphire::assets::Skeleton", 1));
    assert_eq!((CharacterRig::type_path(), CharacterRig::VERSION), ("sapphire::assets::CharacterRig", 2));
    assert_eq!((AnimGraph::type_path(), AnimGraph::VERSION), ("sapphire::assets::AnimGraph", 2));
    assert_eq!((GraphProgram::type_path(), GraphProgram::VERSION), ("sapphire::assets::GraphProgram", 8));
    assert_eq!(HumanBone::type_path(), "sapphire_assets::rig::HumanBone");
    assert_eq!(GraphClip::type_path(), "sapphire_assets::graph::GraphClip");
    assert_eq!(Parameter::type_path(), "sapphire_assets::graph::v2::Parameter");
}
