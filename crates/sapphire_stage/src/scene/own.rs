//! The stage's own characters: the one a script's graph plays (`--graph`), and whoever plays a clip (`--clip`).
//!
//! No one thins them, so each is posed at full whenever it has anything to do. Few scenes have more than one, so
//! they're posed on the frame's thread, with no jobs to make.

use sapphire_anim::{AnimStats, ArchivedClip, GraphInput, HitTaken};
use sapphire_ecs::prelude::*;
use sapphire_math::{Mat4, Vec2, Vec3};
use sapphire_time::Stopwatch;

use super::partner::Partner;
use super::{Scene, look_dev_key};
use crate::anim_graph::ClipTable;
use crate::anim_levels::AnimPace;
use crate::animate::{SpringKey, SpringRole};
use crate::bodies::{
    ClipEvaluation, ClipPlayer, Drawn, Finished, GraphDriver, GraphEvaluation, List, Listed, Posing,
};
use crate::extract::{RenderMesh, RenderTransform};
use crate::ik::IkControls;
use crate::ragdolls::{DeathFall, PoweredReaction, RagdollReactions, ragdoll_quality};

/// What this pass keeps from a frame's list to its poses, and the room its lists take from one frame to the next.
#[derive(Debug, Default)]
pub(super) struct OwnPass {
    stats: AnimStats,
    /// What the graph's character plays this frame, if it's posed.
    graph: Option<GraphFrame>,
    clips: Vec<ClipFrame>,
    /// Whom the graph's character shakes hands with, if its script has it so.
    pub(super) partner: Option<Partner>,
    partner_input: Option<GraphInput>,
}

/// What the script's simulation says of its character this frame.
#[derive(Clone, Copy, Debug)]
struct GraphFrame {
    input: GraphInput,
    /// How far it has run on its treadmill, which it's drawn without and its springs feel.
    travel: Vec3,
}

/// One character whose clip plays this frame.
#[derive(Clone, Copy, Debug)]
struct ClipFrame {
    entity: Entity,
    /// Where to sample the clip: `None` on a frame only its springs or its ragdoll have work in.
    position: Option<f32>,
    /// The time this frame draws on its clock, in ticks.
    ticks: f64,
}

impl Scene {
    /// [`Self::animate`], with its clip and the clip's version, and nothing else on the stage.
    pub fn animate_clip(&mut self, clip: Option<(&ArchivedClip, u32)>, alpha: f32) {
        self.animate_own(clip, None, alpha);
    }

    /// The same, for a scene where somebody may play one.
    #[cfg(test)]
    pub(super) fn animate_if_playing(&mut self, clip: Option<(&ArchivedClip, u32)>, alpha: f32) {
        if self.animating {
            self.animate_clip(clip, alpha);
        }
    }

    /// [`Self::animate`], with its graph's clips, and nothing else on the stage.
    #[cfg(test)]
    pub(crate) fn animate_graph(&mut self, clips: &ClipTable<'_>, alpha: f32) {
        self.animate_own(None, Some(clips), alpha);
    }

    /// One frame of the stage's own characters alone.
    pub(super) fn animate_own(
        &mut self,
        clip: Option<(&ArchivedClip, u32)>,
        graphs: Option<&ClipTable<'_>>,
        alpha: f32,
    ) {
        self.pose_frame(
            &mut (),
            |(), _, _| false,
            |scene, (), list| scene.list_own(list, clip, graphs.is_some(), alpha),
            |scene, (), listed| scene.pose_own(listed, clip.map(|(clip, _)| clip), graphs),
            |scene, (), frame| scene.count_own(frame),
        );
    }

    /// Lists the stage's own characters: `clip` with its version, if any plays one, and the script's character if
    /// `graph`.
    pub(super) fn list_own(
        &mut self,
        list: &mut List,
        clip: Option<(&ArchivedClip, u32)>,
        graph: bool,
        alpha: f32,
    ) {
        self.own.stats = AnimStats::default();
        self.own.graph = None;
        self.own.clips.clear();
        let started = Stopwatch::start();
        if let Some(clip) = clip {
            self.list_clips(list, clip, alpha);
        }
        if graph {
            self.list_graph(list, alpha);
        }
        // Here as well as after the poses, or the pass listed next would count these as its own.
        self.own.stats.ragdolls_refused = self.ragdoll_slots.take_refused();
        if self.own.stats.characters > 0 {
            self.own.stats.time = started.elapsed();
        }
    }

    /// Poses whoever [`Self::list_own`] found work for.
    pub(super) fn pose_own(
        &mut self,
        everyone: &mut Posing,
        clip: Option<&ArchivedClip>,
        graphs: Option<&ClipTable<'_>>,
    ) {
        let started = Stopwatch::start();
        if let Some(clip) = clip {
            self.pose_clips(everyone, clip);
        }
        if let Some(graphs) = graphs.filter(|_| self.graph_show.is_some()) {
            self.pose_graph(everyone, graphs);
        }
        // A secondary character may still play a clip while the main one plays a graph, so what they share is read
        // once, after both.
        let stats = &mut self.own.stats;
        stats.ragdolls = self.ragdoll_slots.held();
        stats.ragdolls_refused += self.ragdoll_slots.take_refused();
        stats.ragdolls_lost = self.ragdoll_slots.take_lost();
        // A frame with nobody of the stage's own in it costs nothing, and says so.
        if stats.characters > 0 {
            stats.time += started.elapsed();
        }
    }

    /// Says what the stage's own characters' `frame` came to ([`Self::anim_stats`]).
    pub(super) fn count_own(&mut self, frame: &Finished) {
        let stats = &mut self.own.stats;
        let world = self.ecs.world();
        let partner = self.own.partner.as_ref().filter(|_| self.own.partner_input.is_some());
        let graph = self.own.graph.is_some().then_some(self.character);
        for entity in graph.into_iter().chain(partner.map(|partner| partner.entity)) {
            let Some(player) = frame.graph(world, entity) else { continue };
            let did = frame.outcome(entity);
            did.count_in(stats);
            stats.teleports += player.teleports();
            if did.evaluated {
                stats.evaluated += 1;
                stats.joints += player.pose().joint_count() as u32;
                stats.ik += u32::from(world.get::<GraphDriver>(entity).is_some_and(GraphDriver::has_ik));
            }
        }
        for clip in &self.own.clips {
            let did = frame.outcome(clip.entity);
            did.count_in(stats);
            if did.evaluated
                && let Some(player) = world.get::<ClipPlayer>(clip.entity)
            {
                stats.evaluated += 1;
                stats.joints += player.joint_count() as u32;
                stats.ik += u32::from(player.has_ik());
            }
        }
        self.anim_stats = *stats;
    }

    /// Where the script's simulation has its character, what it plays there, and the falls and reactions it asks for.
    fn list_graph(&mut self, list: &mut List, alpha: f32) {
        let Some(show) = &mut self.graph_show else { return };
        let input = show.frame(alpha);
        let (hits, powered) = (show.hits(), show.powered());
        let (place, travel) = (show.transform(alpha), show.travel(alpha));
        let (shakes_hands, held_hit) = (show.shakes_hands(), show.take_held_hit());
        self.tell_partner(shakes_hands);
        let world = self.ecs.world_mut();
        let Ok((mut driver, render, _, _, mut transform)) = self.graph_players.get_mut(world, self.character)
        else {
            return;
        };
        self.own.stats.characters += 1;
        let mut listed = Listed::standing(self.character, driver.base() * place);
        listed.draw_at_root(&mut transform);
        driver.set_hits(hits);
        if driver.fits(&render) {
            if let (Some(ik), Some((look, height))) = (driver.ik_mut(), self.ik_look) {
                let target = Some(look.at(input.ticks, height));
                ik.set_controls(IkControls { look_target: target, ..ik.controls() });
            }
            listed.pace = AnimPace::FULL;
            self.own.graph = Some(GraphFrame { input, travel });
            (listed.ticks, listed.cut) = (Some(input.ticks), input.cut);
            // Its defeat falls, with `--ragdoll-drop` (M6 A11): thrown as a heavy blow from in front throws a
            // fighter, the script having no blow of its own.
            if let Some(fall) = &mut self.graph_fall
                && input.defeated
                && !std::mem::replace(&mut self.graph_fell, true)
            {
                let blow = HitTaken::new(Vec2::Y, None, 2, input.ticks);
                fall.ask(DeathFall::shipped().throw(blow.as_ref(), &listed.root));
                fall.take_slot(&mut self.ragdoll_slots);
            }
            // Its script's heavy hit, held powered (M6 A12), once a playing, as a fight's enemy's is.
            if let (Some(fall), Some((hit, serial, lands))) = (&mut self.graph_fall, powered)
                && !self.powered_off
                && self.graph_powered != Some(serial)
            {
                self.graph_powered = Some(serial);
                let reactions = RagdollReactions::shipped();
                let strike = reactions.strike(&hit, &listed.root);
                fall.ask_powered(PoweredReaction { serial, lands, strike, reactions: *reactions });
                if !fall.take_slot(&mut self.ragdoll_slots) {
                    self.own.stats.ragdolls_powered_refused = 1;
                }
            }
            listed.falls = self.graph_fall.as_ref().is_some_and(|fall| fall.is_active() || fall.waits());
        }
        list.add(listed);
        if let Some(hit) = held_hit {
            self.hit(self.character, RagdollReactions::shipped().strike(&hit, &listed.root));
        }
        self.list_partner(list, listed.root, input);
    }

    /// Lists whom the graph's character shakes hands with, if it has somebody, beside it at `root` playing `input`.
    fn list_partner(&mut self, list: &mut List, root: Mat4, input: GraphInput) {
        self.own.partner_input = None;
        let Some(partner) = &self.own.partner else { return };
        let (root, input) = Partner::frame(root, input);
        let world = self.ecs.world_mut();
        // A new renderer has the character's mesh under another handle.
        let mesh = world.get::<RenderMesh>(self.character).copied();
        let mut entity = world.entity_mut(partner.entity);
        if let (Some(mesh), Some(mut own)) = (mesh, entity.get_mut::<RenderMesh>()) {
            own.set_if_neq(mesh);
        }
        let mut listed = Listed::standing(partner.entity, root);
        (listed.pace, listed.ticks, listed.cut) = (AnimPace::FULL, Some(input.ticks), input.cut);
        if let Some(mut transform) = entity.get_mut::<RenderTransform>() {
            listed.draw_at_root(&mut transform);
        }
        self.own.stats.characters += 1;
        self.own.partner_input = Some(input);
        list.add(listed);
    }

    /// Plays the script's frame on its character. Allocates nothing.
    fn pose_graph(&mut self, everyone: &mut Posing, clips: &ClipTable<'_>) {
        profiling::scope!("animate graph");
        let mut view = self.spring_view();
        let key = look_dev_key(&mut view, self.spring_turns);
        let stats = &mut self.own.stats;
        let world = self.ecs.world_mut();
        if let Some(GraphFrame { input, travel }) = self.own.graph
            && let Some(listed) = everyone.of(self.character).filter(|listed| listed.pace.updates())
            && let Ok((mut driver, render, figure, rig, _)) =
                self.graph_players.get_mut(world, self.character)
        {
            let springs = driver.spring_turn(&view, listed, &figure, key);
            let drawn = Drawn::new(render, figure, rig);
            let mut job = GraphEvaluation::new(driver, drawn, input, listed)
                .with_springs(springs)
                .on_treadmill(travel)
                .with_ragdoll(self.graph_fall.as_deref_mut(), ragdoll_quality(self.tier));
            job.run(clips, everyone.ground());
            let outcome = job.outcome();
            everyone.note(self.character, outcome);
        }
        if let (Some(partner), Some(input)) = (&self.own.partner, self.own.partner_input)
            && let Some(listed) = everyone.of(partner.entity).filter(|listed| listed.pace.updates())
            && let Ok((mut driver, render, figure, rig, _)) =
                self.graph_players.get_mut(world, partner.entity)
        {
            let key = SpringKey::new(SpringRole::Party, 1);
            view.enter(key);
            let springs = driver.spring_turn(&view, listed, &figure, key);
            let mut job = GraphEvaluation::new(driver, Drawn::new(render, figure, rig), input, listed)
                .with_springs(springs);
            job.run(clips, everyone.ground());
            let outcome = job.outcome();
            everyone.note(partner.entity, outcome);
        }
        if let Some(fall) = &mut self.graph_fall {
            if fall.take_lost() {
                self.ragdoll_slots.note_lost();
            }
            let events = fall.take_powered();
            stats.ragdolls_powered = u32::from(fall.is_powered() && fall.is_active());
            stats.ragdolls_powered_started = u32::from(events.started);
            stats.ragdolls_powered_late = u32::from(events.late);
            stats.ragdolls_powered_forced = u32::from(events.forced);
        }
    }

    /// Where `clip`, at `version`, has each character that plays it.
    fn list_clips(&mut self, list: &mut List, (clip, version): (&ArchivedClip, u32), alpha: f32) {
        let stats = &mut self.own.stats;
        let world = self.ecs.world_mut();
        for (entity, mut player, clock, render, _, _, mut transform) in self.players.iter_mut(world) {
            stats.characters += 1;
            stats.teleports += player.teleports();
            let mut listed = Listed::standing(entity, transform.0);
            if player.fits(clip, &render) {
                let ticks = clock.0.presented_ticks(alpha);
                if let (Some(ik), Some((look, height))) = (player.ik_mut(), self.ik_look) {
                    let target = Some(look.at(ticks, height));
                    ik.set_controls(IkControls { look_target: target, ..ik.controls() });
                }
                // Asked of where it last stood: only a sample moves it on.
                let position = player.next_position(clip, version, ticks, listed.root, list.ground());
                // A ragdoll that holds the pose also keeps its place.
                if let Some(position) = position.filter(|_| !player.ragdoll_holds())
                    && let Some(root) = player.root_at(clip, position)
                {
                    listed.root = root;
                    listed.draw_at_root(&mut transform);
                }
                if let Some(ragdoll) = player.ragdoll_mut() {
                    ragdoll.take_slot_under_a_clip(&mut self.ragdoll_slots);
                }
                listed.pace = AnimPace::FULL;
                self.own.clips.push(ClipFrame { entity, position, ticks });
            }
            list.add(listed);
        }
    }

    /// Samples `clip` on each character that's to be posed and has anything to do: a new position, or springs or a
    /// ragdoll with work. Allocates nothing.
    fn pose_clips(&mut self, everyone: &mut Posing, clip: &ArchivedClip) {
        profiling::scope!("animate");
        let mut view = self.spring_view();
        let key = look_dev_key(&mut view, self.spring_turns);
        let world = self.ecs.world_mut();
        for &ClipFrame { entity, position, ticks } in &self.own.clips {
            let Some(&listed) = everyone.of(entity) else { continue };
            let Ok((_, mut player, _, render, figure, rig, transform)) = self.players.get_mut(world, entity)
            else {
                continue;
            };
            if !listed.pace.updates() {
                player.hold(ticks, listed.root);
                continue;
            }
            let springs = player.spring_turn(&view, &listed.root, &figure, key);
            let due = position.is_some()
                || player.ragdoll_due(&listed.root, everyone.ground())
                || player.springs_due(ticks, &listed.root, &springs);
            if !due {
                continue;
            }
            let quality = ragdoll_quality(self.tier);
            let drawn = Drawn::new(render, figure, rig);
            let frame = (position, ticks, springs);
            let mut job = ClipEvaluation::new(player, drawn, transform, listed, frame, quality);
            let (outcome, moved) = job.run(clip, everyone.ground());
            if job.take_lost() {
                self.ragdoll_slots.note_lost();
            }
            if let Some(root) = moved {
                everyone.hand_back(entity, root);
            }
            everyone.note(entity, outcome);
        }
    }
}
