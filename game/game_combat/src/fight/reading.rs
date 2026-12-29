//! What a fight takes from its fighters' poses once they're what's drawn: the footsteps and strokes they passed,
//! the hands their blades are in, and the frame's counts.
//!
//! All of it is read from a [`Finished`] frame, in the roster's order, on the frame's thread. A pose read any
//! earlier may still move: its springs, and later whoever holds it, come after its graph.

use sapphire_math::{Affine3A, Mat4};
use sapphire_stage::bodies::{Finished, GraphDriver};
use sapphire_stage::ik::IkDriver;
use sapphire_stage::scene::Scene;
use sapphire_time::Stopwatch;

use super::listing::Plays;
use super::{FightShow, footfalls};
use crate::swim::SWIM_STROKE;

impl FightShow {
    /// Reads the fighters [`Self::pose_fighters`] posed (see the [module docs](self)), and gives `scene` what the
    /// frame's animation came to.
    pub(super) fn read_fighters(&mut self, scene: &mut Scene, frame: &Finished) {
        profiling::scope!("read fighters");
        let started = Stopwatch::start();
        let mut stats = std::mem::take(&mut self.posing_stats);
        let Self { arena: Some(arena), roster, cues, .. } = self else { return };
        let world = scene.world();
        if let Some(cues) = cues.as_mut() {
            cues.forget_footed();
        }
        // Footsteps' rays (M6 A6), on the ground's statics-only copy.
        let mut rays = sapphire_physics::RayTally::default();
        for (index, fighter) in roster.iter().enumerate() {
            let entity = arena.entity(index);
            let by_graph = fighter.plays == Plays::Graph;
            if !(by_graph || fighter.plays == Plays::Solved) || !frame.paced(entity) {
                continue;
            }
            let (Some(player), Some(root)) = (frame.graph(world, entity), frame.root_of(entity)) else {
                continue;
            };
            let did = frame.outcome(entity);
            did.count_in(&mut stats);
            if did.evaluated {
                stats.evaluated += 1;
                stats.joints += player.pose().joint_count() as u32;
            }
            // A fallen warrior's blade stays in its hand as the ragdoll lies.
            if (did.evaluated || did.ragdoll_wrote)
                && let Some(hand) = arena.blade_hand(index)
            {
                arena.hold_blade(index, Mat4::from(player.pose().model()[hand]));
            }
            // The rest is what a graph says as it plays, and a body the simulation solved plays none here.
            if !by_graph {
                continue;
            }
            stats.teleports += player.teleports();
            // A fighter whose graph presentation plays, on a frame its pose judged a foot's markers, hears its plants
            // from those (M6 A6), not from its moves' `step`: a move clip with no markers keeps its `step`, and so
            // does a fixed body, whose graph isn't played. While a ragdoll holds the pose the graph isn't shown, so
            // its last frame's mark is ignored.
            if !did.ragdoll_holds
                && player.judged_feet()
                && let (Some(cues), Some(actor)) = (cues.as_mut(), arena.actor_of(index))
            {
                cues.foot(actor);
            }
            if !did.evaluated {
                continue;
            }
            // What its pose passed this frame (M6 A6): its footsteps, at its feet.
            if let Some(cues) = cues.as_mut() {
                let at = Affine3A::from_mat4(root);
                cues.fire_contacts(player, at, arena.actor_of(index), arena.underfoot(), &mut rays);
            }
            // A stroke her pose passed (M6 A19), at her rendered root, for W5's rings.
            if player.sent(SWIM_STROKE) {
                arena.stroke(index, root.w_axis.truncate());
            }
            if let Some(ik) = world.get::<GraphDriver>(entity).and_then(GraphDriver::ik) {
                stats.ik += 1;
                stats.limb_rays += IkDriver::limb_rays(ik);
            }
        }
        // Footsteps' own count, apart from IK's `limb_rays`, which the bench reads for climbing alone.
        stats.footstep_rays += rays.rays;
        // Its feet's prints (M6 V7), for the stage's footprints, which keep the nearest.
        if let Some(cues) = &self.cues {
            for footfall in footfalls(cues.contacts()) {
                scene.offer_footfall(footfall);
            }
        }
        stats.time += started.elapsed();
        scene.set_anim_stats(stats);
    }
}
