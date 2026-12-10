//! A fight on terrain a `dev` build's brushes change as it runs (M6 W14d): the fight's half of a terrain push on
//! the live link, after the stage's (M6 W14b and W14c, `Content::edit_terrain`).
//!
//! - **A push** reaches both worlds a fight stands on ([`Fight::edit_terrain`]): the simulation's, whose colliders
//!   the fighters' bodies meet from the next step (`Combat::edit_terrain`), and the arena's own
//!   ([`ArenaGround::edit_terrain`]), which the fighters' feet casts, the camera director, footsteps' rays and the
//!   ragdoll falls read. The arena's world is an `Arc` the camera reads through the arena and IK, the falls and the
//!   stocked warriors' drivers hold too, so it's never unique while a fight is posed: a copy of its statics takes
//!   the push (`PhysicsWorld::statics_copy`: its entries and tree, each field's samples shared), and every holder of
//!   the old one is handed the copy ([`FightShow::edit_arena_ground`]): the scene's IK, each stocked driver's and
//!   each fall's, a fall under way going on where it is. Unshared (an arena with no fighters posed), it takes the
//!   push in place.
//! - **Held tiles** ([`Fight::follow_live_terrain`], each frame after the content's update and the trip's): a fight
//!   that starts (a new simulation) or enters a zone while the stage holds cells brushes pushed there takes them,
//!   and so does an arena's world built from the cook (a fight's stand, a trip's arrival), so neither drops back to
//!   the cook's ground. A restart keeps its simulation's statics and the arena's world, so it stands on them
//!   already. A recording that takes them ends its file at once (W14b's rule: the statics' digest is in its
//!   tables' hash); a replay takes none, its world and the arena's the cook's, as it recorded. The simulation and
//!   the arena take them only standing in the zone on stage, or in a zone no shelf names (a scenario's own, which
//!   is the stage's when the fight stood there, logged, since a scenario's terrain at the same cells would take
//!   another zone's ground); the cells are found by their fields' corners, so a world without terrain there passes
//!   them over.
//! - **Counters (R9):** the arena world's colliders swapped and the times a fight or an arena took held tiles
//!   ([`LiveTerrainStats`]), which the dev sandbox reads each frame into the overlay's live-link terrain row,
//!   beside W14b's counts.
//!
//! [`ArenaGround::edit_terrain`]: crate::arena::ArenaGround::edit_terrain

use std::sync::Arc;

use sapphire_assets::AssetId;
use sapphire_ecs::bevy_ecs::world::WorldId;
use sapphire_gameplay::{Simulation, TerrainCellEdit};
use sapphire_stage::content::Content;
use sapphire_stage::scene::Scene;

use super::{Fight, FightShow};
use crate::LOG_TARGET;
use crate::combat::Combat;

/// What a fight has taken of the stage's live terrain.
#[derive(Debug, Default)]
pub(crate) struct LiveTerrain {
    /// The simulation last followed, and the zone it stood in: a new one, or another zone, takes the held tiles.
    followed: Option<(WorldId, Option<AssetId>)>,
    stats: LiveTerrainStats,
}

/// The fight's counters of live terrain edits (R9), for the dev overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveTerrainStats {
    /// Colliders the arena's own world swapped, by pushes and by held tiles taken.
    pub arena_colliders: u32,
    /// Times a fight's simulation or an arena's world took the stage's held tiles as it started, entered a zone or
    /// was built.
    pub held_taken: u32,
}

/// The simulation `simulation` is, and the zone it stands in by its asset: `None` for one no shelf names.
fn followed(simulation: &Simulation) -> (WorldId, Option<AssetId>) {
    let zone =
        simulation.current_zone().and_then(|id| simulation.zone_ground(id)).map(|ground| ground.asset());
    (simulation.world().id(), zone)
}

impl Fight {
    /// Gives this fight a brush's edit of the terrain under it, between steps (a terrain push on the live link,
    /// which the stage took first): the simulation's colliders ([`Combat::edit_terrain`]) and the arena's own world
    /// ([`FightShow::edit_arena_ground`]). Returns the colliders each swapped, the simulation's first. A replay
    /// refuses before either changes.
    pub fn edit_terrain(
        &mut self,
        scene: &mut Scene,
        cells: &[TerrainCellEdit],
    ) -> Result<(u32, u32), String> {
        let simulation = match self.combat.as_mut() {
            Some(combat) => combat.edit_terrain(cells)?,
            None => 0,
        };
        let arena = self.show.edit_arena_ground(scene, cells)?;
        self.live_terrain.stats.arena_colliders += arena;
        Ok((simulation, arena))
    }

    /// Lays the stage's held tiles on a simulation that's new or entered another zone, and on an arena's world
    /// built from the cook since it last took them: see the [module docs](self). A frame with neither, or nothing
    /// held, does nothing and allocates nothing.
    pub(super) fn follow_live_terrain(&mut self, scene: &mut Scene, content: &Content) {
        self.take_live_terrain(scene, content.live_terrain_zone(), || content.live_terrain_cells());
    }

    /// [`Self::follow_live_terrain`], the stage holding `cells` of the zone `held` (`None` for none held).
    pub(super) fn take_live_terrain(
        &mut self,
        scene: &mut Scene,
        held: Option<AssetId>,
        cells: impl FnOnce() -> Vec<TerrainCellEdit>,
    ) {
        let now = self.combat.as_ref().map(|combat| followed(combat.simulation()));
        let simulation_due = now.is_some() && now != self.live_terrain.followed;
        self.live_terrain.followed = now;
        let arena_due = self.show.arena.as_ref().is_some_and(|arena| !arena.ground_took_live());
        if !(simulation_due || arena_due) || self.combat.as_ref().is_some_and(Combat::is_replay) {
            return;
        }
        let Some(zone) = held else { return };
        // A fight standing in another zone takes none of them, and nor does its arena, built there.
        let there = now.is_none_or(|(_, standing)| standing.is_none_or(|standing| standing == zone));
        let cells = if there { cells() } else { Vec::new() };
        let stats = &mut self.live_terrain.stats;
        if simulation_due
            && there
            && let Some(combat) = &mut self.combat
        {
            match combat.edit_terrain(&cells) {
                Ok(colliders) => {
                    stats.held_taken += 1;
                    if colliders > 0 && now.is_some_and(|(_, standing)| standing.is_none()) {
                        // A scenario's own zone (none on the shelf): its cells are taken by their place alone.
                        tracing::warn!(
                            target: LOG_TARGET,
                            %zone,
                            colliders,
                            "a fight in a scenario's own zone took the stage's live terrain by its cells' places"
                        );
                    }
                    tracing::info!(
                        target: LOG_TARGET,
                        %zone,
                        cells = cells.len(),
                        colliders,
                        "a fight took the stage's live terrain"
                    );
                }
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %zone, error, "a fight can't take the stage's live terrain")
                }
            }
        }
        if arena_due {
            // Offered none, the arena marks them offered, and isn't offered them again until it's built anew.
            match self.show.edit_arena_ground(scene, &cells) {
                Ok(_) if !there => {}
                Ok(colliders) => {
                    stats.held_taken += 1;
                    stats.arena_colliders += colliders;
                    tracing::info!(
                        target: LOG_TARGET,
                        %zone,
                        cells = cells.len(),
                        colliders,
                        "an arena took the stage's live terrain"
                    );
                }
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, %zone, error, "an arena can't take the stage's live terrain")
                }
            }
        }
    }

    /// Its counters of live terrain edits (R9).
    #[must_use]
    pub fn live_terrain_stats(&self) -> LiveTerrainStats {
        self.live_terrain.stats
    }
}

impl FightShow {
    /// Gives the arena's own world a brush's edit ([`ArenaGround::edit_terrain`]), and, if it took a copy, hands the
    /// copy to everything that held the old one: the scene's IK (the character's and every fighter's,
    /// `Scene::ground_replaced`), each stocked warrior's driver and each ragdoll fall. Returns the colliders it
    /// swapped; with no arena, none.
    ///
    /// [`ArenaGround::edit_terrain`]: crate::arena::ArenaGround::edit_terrain
    pub(crate) fn edit_arena_ground(
        &mut self,
        scene: &mut Scene,
        cells: &[TerrainCellEdit],
    ) -> Result<u32, String> {
        let Some(arena) = &mut self.arena else { return Ok(0) };
        let (swapped, old) = arena.ground_mut().edit_terrain(cells)?;
        let Some(old) = old else { return Ok(swapped) };
        let ground = arena.ground();
        scene.ground_replaced(&old, &ground);
        for stock in &mut self.stocks {
            if let Some(ik) = stock.driver.as_mut().and_then(|driver| driver.ik_mut())
                && Arc::ptr_eq(ik.ground(), &old)
            {
                ik.set_ground(Arc::clone(&ground));
            }
        }
        self.falls.ground_replaced(&old, &ground);
        Ok(swapped)
    }
}
