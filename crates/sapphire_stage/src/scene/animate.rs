//! A frame's poses: everyone's, in the one order [`crate::bodies`] gives, for the stage's own characters, the
//! show's and the crowd.

use sapphire_anim::GraphPlayer;
use sapphire_ecs::prelude::*;
use sapphire_time::TICK_HZ;

use super::Scene;
use crate::animate::SpringAir;
use crate::bodies::{Finished, List, Posed};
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
        self.pose_frame(
            show,
            |scene, show| {
                if plays_clip || plays_graph {
                    scene.list_own(clip, plays_graph, alpha);
                }
                show.list(scene, content, alpha);
                scene.list_ambient(alpha, player_stood);
            },
            |scene, show| {
                if plays_clip || plays_graph {
                    scene.pose_own(clip.map(|(clip, _)| clip), graphs.as_ref());
                }
                show.pose(scene, content, alpha);
                scene.pose_ambient(content);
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
    /// a frame, for [`Self::animate`] and for whoever poses their characters with nobody else about.
    pub fn pose_frame<W: ?Sized>(
        &mut self,
        with: &mut W,
        list: impl FnOnce(&mut Self, &mut W),
        pose: impl FnOnce(&mut Self, &mut W),
        read: impl FnOnce(&mut Self, &mut W, &Finished),
    ) {
        // The last frame ends here: nobody's pose can be read until it's what's drawn again.
        if let Some(mut last) = self.finished.take() {
            self.list = std::mem::take(last.list_mut());
        }
        self.list.clear();
        list(self, with);
        pose(self, with);
        let posed = Posed::everyone(std::mem::take(&mut self.list));
        let frame = posed.finish(self.ecs.world_mut());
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

    /// The world, with who's in this frame: what a [`SceneShow`] adds its characters to in
    /// [`SceneShow::list`], and places them by in [`SceneShow::present`].
    pub fn world_and_list(&mut self) -> (&mut World, &mut List) {
        let list = self.finished.as_mut().map_or(&mut self.list, Finished::list_mut);
        (self.ecs.world_mut(), list)
    }

    /// Makes room to list `fighters` of a show's own besides the most of a crowd a zone may stand, before they're
    /// here, so whoever comes on in play takes nothing from the heap.
    pub fn make_room_to_list(&mut self, fighters: usize) {
        let crowd = self.ambient.most();
        self.world_and_list().1.reserve(1 + fighters + crowd);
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
