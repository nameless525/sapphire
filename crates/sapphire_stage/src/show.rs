//! [`SceneShow`]: what a caller plays on a scene that the scene knows nothing of.
//!
//! A scene turns entities and clocks into a frame's packet. It doesn't know what moves them: a game owns its
//! fight, its interface and whatever else, and plays them on the scene through this trait, at the moments of a
//! frame only the scene can offer. What it places, it places in the scene's world
//! ([`Scene::world_mut`]) as ordinary entities with the components the scene extracts, so nothing below this
//! line changes for a new kind of game.
//!
//! `()` plays nothing, and costs nothing.

use sapphire_assets::AssetId;
pub use sapphire_ground::Placing;
use sapphire_render::quality::TierId;
use sapphire_render::{PipelineInventory, PostParams, UiDrawList, UiPageState, VfxFrame};
use sapphire_world::streaming::StreamSettings;

use crate::bodies::{Finished, List, Posing};
use crate::content::Content;
use crate::frame::FrameLaps;
use crate::scene::Scene;
use crate::showcase::InsetShot;

/// What the show has to hear of what a frame's loading changed ([`Scene::follow_content`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContentChanges {
    /// A new version of the character's mesh, rig or skeleton.
    pub character: bool,
    /// A new version of a graph or of a clip one names.
    pub graphs: bool,
    /// The layers the zone on stage's footsteps read, from a later version of its terrain ([`Scene::ground_layers`]).
    pub ground: bool,
}

// The ground alone says where a prop is, so one that it refused would stand in the way unseen and be fallen through. It
// has a slot for every prop of a world, and the cook refuses whatever else it would (`sapphire_zone::props`): a test
// below puts the extremes of what the cook lets through.
const _: () = assert!(sapphire_zone::props::MAX_PROPS <= sapphire_ground::GROUND_SLOTS);

/// What a caller plays on a scene. Each frame calls those after the first in this order. Every method defaults to
/// nothing but [`Self::place_props`]: a show whose props nobody placed would look right until something fell through
/// one.
pub trait SceneShow {
    /// Adds what it may draw through that no pack's table can say, for [`Scene::prewarm`]: asked when a renderer's
    /// made, not each frame, so it answers for what it may do, with what it can do now.
    fn declare_pipelines(&self, _inventory: &mut PipelineInventory) {}

    /// After each of the scene's fixed steps, as a [`crate::Stage`] runs them: a step of whatever it steps, with
    /// `laps` to say where that went. An app with a loop of its own calls what it needs itself.
    fn step(&mut self, _scene: &mut Scene, _laps: &mut FrameLaps) {}

    /// A frame's steps are over, `dt` seconds after the last frame's, as a [`crate::Stage`] draws them: at the
    /// latest step, with no device to tell.
    fn end_steps(&mut self, _scene: &mut Scene, _dt: f32) {}

    /// Takes in what this frame's loading changed, from inside [`Scene::follow_content`].
    fn follow_content(&mut self, _scene: &mut Scene, _content: &mut Content, _changes: ContentChanges) {}

    /// Puts each prop of `zone`, the one on stage, where that's drawn in a frame `alpha` of the way from the previous
    /// fixed step to the latest, before anyone's listed: its mesh, feet, falls, the camera and sounds find it there. One
    /// that isn't put has gone. Says whether it knows of them at all: if not, it puts none, and they lie where the zone's
    /// document stands them. A show that plays another passes both on.
    fn place_props(&mut self, alpha: f32, zone: Option<AssetId>, props: &mut Placing<'_>) -> bool;

    /// Lists the characters it plays, for a frame `alpha` of the way from the previous fixed step to the latest:
    /// where each stands, posed this frame or not, and how much of it is. The stage's own are on the list already.
    /// Everyone on the stage is listed before anyone is posed ([`crate::bodies`]), so nothing may move a pose here.
    fn list(&mut self, _scene: &mut Scene, _list: &mut List, _content: &Content, _alpha: f32) {}

    /// Poses the characters it listed, in the same frame, as they're listed now, and notes what that did.
    fn pose(&mut self, _scene: &mut Scene, _listed: &mut Posing, _content: &Content, _alpha: f32) {}

    /// Reads what its characters' poses came to, once everyone on the stage is posed and finished: steps, strokes, a
    /// blade in a hand, counts. What's drawn of them is read from the [`Finished`] frame, which there's none of
    /// before. Their components are in the world all along, and what those say earlier is part of the last frame.
    fn posed(&mut self, _scene: &mut Scene, _frame: &Finished) {}

    /// What the renderer's glyph pages hold, before a frame that draws: what a glyph atlas starts its frame with,
    /// since a new renderer holds none of what it placed. The scene can't say: it never sees the renderer.
    fn begin_interface(&mut self, _pages: UiPageState) {}

    /// Places what it plays, where the frame it posed has it ([`Scene::to_present`]), and aims the camera, at
    /// the head of [`Scene::frame_packet`]. With no `aspect` this frame draws nothing.
    fn present(&mut self, _scene: &mut Scene, _alpha: f32, _aspect: Option<f32>) {}

    /// Writes its effects into the frame's packet, before extraction.
    fn write_effects(&mut self, _frame: &mut VfxFrame, _alpha: f32) {}

    /// Filters the frame's whole effects, its own and the world's (M6 N9), once [`Scene::frame_packet`] has
    /// appended the world's after [`Self::write_effects`]: what a player's settings take out (decals, bends, their
    /// strength) goes from every effect drawn, whoever played it.
    fn filter_effects(&mut self, _frame: &mut VfxFrame) {}

    /// The share of the camera's motion the player's settings leave, 0 to 1: what scales the drawn camera's sway
    /// under water on the phones (M6 H4), as [`Self::filter_effects`] scales the bends.
    fn camera_motion(&self) -> f32 {
        1.0
    }

    /// Moves the frame's post from what the look and the screen effects resolved. Nothing it writes here
    /// asks for a pipeline a renderer's compositing doesn't already have.
    fn adjust_post(&mut self, _post: &mut PostParams) {}

    /// Draws its interface over a frame of `size`, once the frame's characters are listed.
    fn draw_interface(&mut self, _size: (u32, u32), _list: &mut UiDrawList) {}

    /// Whether the frame it just drew an interface for holds the scene under it (M6 F7,
    /// [`FramePacket::hold_scene`](sapphire_render::FramePacket::hold_scene)): asked after
    /// [`Self::draw_interface`], so a screen opened or closed there counts. A game holds while a modal screen is
    /// up over a paused fight, where nothing but ambient motion would move.
    fn holds_scene(&self) -> bool {
        false
    }

    /// Hands `visit` each 3D inset its interface just drew (M3 U6), for [`Scene::frame_packet`] to shoot its
    /// showcases into ([`crate::showcase`]). A show that draws insets also declares
    /// [`PipelineInventory::insets`].
    fn inset_shots(&self, _visit: &mut dyn FnMut(InsetShot<'_>)) {}

    /// What its interface just drew of a cut-in (M5 L10), for [`Scene::frame_packet`] to shoot its stand into
    /// ([`crate::cutin`]): `None` while none plays. A show that can play one declares
    /// [`PipelineInventory::insets`], and stands and poses the stand ([`Scene::stand_cutin`],
    /// [`Scene::pose_cutin`]).
    fn cutin_shot(&self) -> Option<crate::cutin::CutInShot<'_>> {
        None
    }

    /// Its debug draws, last in the frame, which go out with the packet.
    fn draw_debug(&mut self, _scene: &Scene) {}

    /// The renderer changed to `tier`'s, at a pause or a wipe (M4 T3, [`crate::Stage::take_tier_change`]): what
    /// it sizes by the tier follows, presentation only (springs' quality, effects' budget), never the
    /// simulation's; and a zone it brings from now on streams by `streaming`, the new renderer's
    /// ([`crate::scene::stream_settings`]), as a load's does (M6 Z3; before, a trip's zones kept the old tier's way).
    fn tier_changed(&mut self, _scene: &mut Scene, _tier: TierId, _streaming: StreamSettings) {}
}

impl SceneShow for () {
    fn place_props(&mut self, _: f32, _: Option<AssetId>, _: &mut Placing<'_>) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use sapphire_ground::{Ground, GroundProp, Pose, PropNumber, Shape, Weight};
    use sapphire_math::{Quat, Vec3};
    use sapphire_zone::props::{EXTENTS, MAX_PROPS};

    /// As many props as a zone may have, the smallest and the largest a kind's document may say, turned any way and as far
    /// out as a position goes: the ground takes every one. One that it refused would be there unseen.
    #[test]
    fn the_ground_takes_every_prop_that_a_cook_does() {
        let (least, most) = (*EXTENTS.start(), *EXTENTS.end());
        let mut shapes = vec![];
        for (a, b) in [(least, least), (least, most), (most, least), (most, most)] {
            shapes.extend([
                Shape::Box { half_extents: Vec3::new(a, b, a) },
                Shape::Sphere { radius: a },
                Shape::Capsule { half_height: a, radius: b },
            ]);
        }
        let far = sapphire_zone::MAX_COORDINATE;
        let places = [Vec3::ZERO, Vec3::new(far, -far, far), Vec3::new(-far, far, 0.0)];
        let mut ground = Ground::default();
        for weight in [Weight::Heavy, Weight::Light] {
            ground.place_props(|props| {
                for number in 0..MAX_PROPS {
                    let turn =
                        Quat::from_rotation_y(number as f32) * Quat::from_rotation_x(0.1 * number as f32);
                    let prop = GroundProp {
                        number: PropNumber(number as u64),
                        named: None,
                        shape: shapes[number % shapes.len()],
                        pose: Pose::new(places[number % places.len()], turn),
                        velocity: Vec3::ZERO,
                        spin: Vec3::ZERO,
                        weight,
                    };
                    if let Err(refused) = props.put(&prop) {
                        panic!("{prop:?}: {refused}");
                    }
                }
            });
            assert_eq!(ground.props_refused(), 0);
        }
    }
}
