//! A frame's poses: everyone's, in the one order [`crate::bodies`] gives, for the stage's own characters, the
//! show's and the crowd.

use std::sync::Arc;

use sapphire_anim::GraphPlayer;
use sapphire_assets::AssetId;
use sapphire_ecs::prelude::*;
use sapphire_ground::{Ground, Placing};
use sapphire_time::TICK_HZ;

use super::{Scene, to_change};
use crate::animate::SpringAir;
use crate::bodies::{Finished, List, Listed, Midway, Posed, Posing};
use crate::content::Content;
use crate::extract::{RenderMesh, RenderTransform};
use crate::show::SceneShow;

impl Scene {
    /// Poses everyone for a frame `alpha` of the way from the previous fixed step to the latest: at the position
    /// each one's own clock's presented time gives, so a clock that stands still costs nothing and holds the pose.
    /// Results reach this frame's packet through what extraction reads: each [`RenderPose`](crate::RenderPose),
    /// [`RenderTransform`], [`Figure`](super::Figure) and light rig. Call it just before [`Self::frame_packet`]. A
    /// scene that plays nothing returns at once. It runs here rather than as a `Presentation` system, which would
    /// cost allocations and a worker's wake-up per frame (the [module docs](super)).
    pub fn animate(&mut self, content: &Content, alpha: f32, show: &mut impl SceneShow) {
        self.spring_turn = self.spring_turn.wrapping_add(1);
        self.take_spring_air(alpha);
        // Where the player was drawn last frame, which is where a crowd makes way for it: a fight places it only
        // once everyone's posed.
        let player = self.ecs.world().entity(self.character);
        let player_stood = player.get::<RenderTransform>().filter(|_| player.contains::<RenderMesh>());
        let player_stood = player_stood.map(|transform| transform.0.w_axis.truncate());

        let (plays_clip, plays_graph) = (self.animating, self.graph_show.is_some());
        let clip = if plays_clip { content.clip() } else { None };
        let graphs = plays_graph.then(|| content.character_clips());
        if plays_graph {
            self.tell_partner();
        }
        let world_ticks = self.ecs.world().resource::<WorldClock>().0.presented_ticks(alpha);
        self.pose_frame(
            show,
            |show, zone, props| show.place_props(alpha, zone, props),
            |scene, show, list| {
                list.set_world_ticks(world_ticks);
                if plays_clip || plays_graph {
                    scene.list_own(list, clip, plays_graph, alpha);
                }
                show.list(scene, list, content, alpha);
                scene.list_ambient(list, alpha, player_stood);
            },
            |scene, show, listed| {
                if plays_clip || plays_graph {
                    scene.pose_own(listed, clip.map(|(clip, _)| clip), graphs.as_ref());
                }
                show.pose(scene, listed, content, alpha);
                scene.pose_ambient(listed, content);
            },
            |scene, show, frame| {
                if plays_clip || plays_graph {
                    scene.count_own(frame);
                }
                scene.count_ambient(frame);
                show.posed(scene, frame);
            },
        );
    }

    /// One frame of everyone `list` lists, whom `pose` then poses and `read` reads, each given `with`: the order of
    /// a frame, for [`Self::animate`] and for whoever poses their characters with nobody else about. Before any of
    /// them `place` puts every prop of the zone on stage where it's drawn ([`SceneShow::place_props`], whose words these
    /// are), so all of them find it there, and its mesh is drawn there.
    pub fn pose_frame<W: ?Sized>(
        &mut self,
        with: &mut W,
        place: impl FnOnce(&mut W, Option<AssetId>, &mut Placing<'_>) -> bool,
        list: impl FnOnce(&mut Self, &mut W, &mut List),
        pose: impl FnOnce(&mut Self, &mut W, &mut Posing),
        read: impl FnOnce(&mut Self, &mut W, &Finished),
    ) {
        // The last frame ends here: nobody's pose can be read until it's what's drawn again, once it's finished.
        let lines = std::mem::take(self.kept_lines());
        self.finished = None;
        let zone = self.zone_on_stage();
        let (meshes, world) = (&mut self.prop_meshes, self.ecs.world_mut());
        to_change(&mut self.ground).place_props(|props| {
            if !place(with, zone, props) {
                meshes.lie(world, props);
            }
        });
        self.prop_meshes.follow(self.ecs.world_mut(), &self.ground);
        let mut everyone = List::new(lines, Arc::clone(&self.ground));
        let midway = Midway::start();
        list(self, with, &mut everyone);
        let mut listed = Posing::new(everyone, self.joined.lend(), self.ecs.world_mut());
        pose(self, with, &mut listed);
        let posed = Posed::everyone(listed);
        let jobs = self.anim_jobs;
        let (frame, joins) = posed.finish(self.ecs.world_mut(), jobs);
        self.joined.take_back(joins);
        drop(midway);
        read(self, with, &frame);
        self.finished = Some(frame);
    }

    /// The last frame posed, to read what's drawn of it: `None` before the first, and while one's being posed.
    #[must_use]
    pub fn finished(&self) -> Option<&Finished> {
        self.finished.as_ref()
    }

    /// What `entity`'s graph played in the last frame posed, with the pose drawn: `None` before the first.
    #[must_use]
    pub fn graph_drawn(&self, entity: Entity) -> Option<&GraphPlayer> {
        self.finished()?.graph(self.ecs.world(), entity)
    }

    /// The world, with the last frame posed and the ground it's on: what a [`SceneShow`] places its characters and aims
    /// its camera by in [`SceneShow::present`]. The frame is `None` as [`Self::finished`] is.
    pub fn to_present(&mut self) -> (&mut World, Option<&Finished>, &Ground) {
        (self.ecs.world_mut(), self.finished.as_ref(), &self.ground)
    }

    /// The list's lines between frames, with the room they've made.
    fn kept_lines(&mut self) -> &mut Vec<Listed> {
        self.finished.as_mut().map_or(&mut self.lines, Finished::lines_mut)
    }

    /// Makes room to list `fighters` of a show's own besides the most of a crowd a zone may stand, before they're
    /// here, so whoever comes on in play takes nothing from the heap.
    pub fn make_room_to_list(&mut self, fighters: usize) {
        let crowd = self.ambient.most();
        self.kept_lines().reserve(1 + fighters + crowd);
    }

    /// Takes the air the springs lean into this frame (M6 Y3): the last packet's wind field, which the packet
    /// this frame writes will carry, at this frame's presented time; calm with [`Self::set_spring_wind`] off.
    pub(super) fn take_spring_air(&mut self, alpha: f32) {
        self.spring_air = if self.spring_wind {
            let clock = &self.ecs.world().resource::<WorldClock>().0;
            SpringAir::new(self.packet().wind, clock.presented_ticks(alpha) / f64::from(TICK_HZ))
        } else {
            SpringAir::CALM
        };
    }
}
