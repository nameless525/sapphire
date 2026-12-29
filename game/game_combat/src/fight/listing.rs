//! Who of the fight is in a frame (M5 C1): where each fighter stands, what poses it, and at what level, before
//! anyone on the stage is posed.
//!
//! - **Levels.** Nothing thins the one on field, nor a fighter a timeline's track or a conversation's role names,
//!   nor the simulation's own pair (`Simulation::overhead_presentation_pair`, the fixed fighters), who show the
//!   bodies the fixed step solved, which it reads its hits from: they publish every frame. Everyone else takes the
//!   tier's levels ([`sapphire_stage::anim_levels`]), which decide when presentation poses them and never what the
//!   simulation steps.
//! - **Falls (M6 A11).** They're asked for first: a defeated enemy asks for its fall and takes a slot
//!   ([`super::falls`]), and one with a fall is pinned while it lies there.
//! - **Springs.** Everyone whose springs may step takes their place in the frame's rotation before anyone's turn is
//!   asked, or who steps would hang on the roster's order.

use sapphire_anim::AnimStats;
use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_gameplay::Simulation;
use sapphire_math::Mat4;
use sapphire_render::CharacterDetail;
use sapphire_sequencer::CharacterCue;
use sapphire_stage::anim_graph::ClipTable;
use sapphire_stage::anim_levels::{AnimLevel, AnimPace, LevelClock};
use sapphire_stage::bodies::{List, Listed};
use sapphire_stage::content::Content;
use sapphire_stage::scene::{CharacterLevels, Scene};
use sapphire_time::Stopwatch;

use super::posing::clips_of;
use super::{FightShow, FixedFighter, ImpactPair, spring_key};
use crate::arena::{ArenaActors, FighterKind};
use crate::timeline;

/// What poses a fighter this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Plays {
    /// Nothing can: it has no graph, or a new version of its mesh is landing and it keeps the pose it has until
    /// all of it fits.
    #[default]
    Nothing,
    /// Nothing does: it holds the pose it has, its face still on its own clock.
    Holds,
    /// The body the simulation solved for it.
    Solved,
    /// Its graph, at this level.
    Graph(AnimLevel),
}

/// What a frame's poses need of one fighter, by its place in the roster. Where it stands and what its springs do
/// are on the stage's own list ([`List`]).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Fighter {
    pub(super) plays: Plays,
    /// What its role's track says, if a timeline's names it.
    pub(super) cue: Option<CharacterCue>,
}

/// Whether a timeline's or a conversation's `role` names the fighter at `index`.
pub(super) fn names(arena: &ArenaActors, role: Name, index: usize) -> bool {
    timeline::fighter_of_role(role, arena) == Some(index)
}

/// Where the fighter at `index` stands, `alpha` of the way between its last two steps: where the simulation's body
/// has it, for one that shows that.
fn root_of(arena: &ArenaActors, fixed: &[Option<FixedFighter>; 2], index: usize, alpha: f32) -> Mat4 {
    let solved = fixed.get(index).and_then(Option::as_ref).and_then(|fixed| fixed.renderer.root());
    solved.unwrap_or_else(|| arena.drawn(index, alpha))
}

/// Reads the body the simulation solved for the fighter at `index`, or what an impact holds of it, for a frame
/// `alpha` of the way between the last two steps. `false` before the first body step.
fn read_body(
    fixed: &mut FixedFighter,
    impact: Option<&mut ImpactPair>,
    simulation: &Simulation,
    index: usize,
    alpha: f32,
) -> bool {
    let Some(impact) = impact else {
        return fixed.renderer.read_simulation(simulation, fixed.actor, alpha);
    };
    if impact.is_held(simulation) {
        let ready = fixed.renderer.read_impact(&impact.samples[index]);
        impact.presented[index] |= ready;
        return ready;
    }
    let ready = fixed.renderer.read_simulation(simulation, fixed.actor, alpha);
    if ready
        && let Some(release) = &impact.release
        && release.valid(impact.actors.map(|actor| simulation.body_stamp(actor)))
    {
        fixed.renderer.release_impact(&impact.samples[index], &release.origins[index]);
    }
    ready
}

impl FightShow {
    /// Lists where each fighter stands and nothing more, on a frame where the fight poses none of them. The stage's
    /// own clip may still pose the one on field, and has listed it.
    pub(super) fn list_roots(&self, list: &mut List, alpha: f32) {
        let Some(arena) = &self.arena else { return };
        for index in 0..arena.fighter_count() {
            let root = root_of(arena, &self.fixed_fighters, index, alpha);
            list.stand(arena.entity(index), root);
        }
    }

    /// Lists the fight's fighters for a frame, `alpha` of the way between their last two steps (see the
    /// [module docs](self)).
    pub(super) fn list_fighters(
        &mut self,
        scene: &mut Scene,
        player: &ClipTable<'_>,
        enemies: &[ClipTable<'_>],
        alpha: f32,
        presentation: Option<(&Content, Option<&Simulation>)>,
    ) {
        profiling::scope!("list fighters");
        self.sample_timeline(alpha);
        let warrior_versions = if self.fixed_fighters[1].is_some() {
            presentation
                .and_then(|(content, _)| self.enemy_versions(content))
                .map(|(mesh, skeleton)| (mesh, 0, skeleton))
        } else {
            None
        };
        let started = Stopwatch::start();
        let mut stats = AnimStats::default();
        let mouth = self.dialogue_faces.mouth(self.said);
        let (levels, mut view) = (scene.level_view(), scene.spring_view());
        let Self {
            arena: Some(arena),
            graph_players: Some(graph_players),
            timeline,
            dialogue_faces,
            held_ticks,
            assets,
            fixed_fighters,
            impact,
            roster,
            falls,
            ..
        } = self
        else {
            return;
        };
        let (arena, timeline, held_ticks) = (&mut **arena, timeline.as_ref(), *held_ticks);

        // What stood anew or left gives its ragdoll back, then each enemy whose defeat landed asks for one, thrown
        // by the blow that felled it.
        let burst = falls.take_burst(arena.followed_tick());
        let fixed = fixed_fighters.each_ref().map(Option::is_some);
        stats.burst_starts =
            falls.ask_all(arena, fixed, (burst, alpha, held_ticks), scene.ragdoll_slots_mut());
        // Here as well as after the poses, or the stage's own pass would count these as its own.
        stats.ragdolls_refused = scene.ragdoll_slots_mut().take_refused();

        let (world, list) = scene.world_and_list();
        roster.clear();
        for index in 0..arena.fighter_count() {
            let (entity, kind) = (arena.entity(index), arena.kind(index));
            let cue = timeline.and_then(|show| show.cue_of_fighter(index, arena));
            let mut listed = Listed::standing(entity, arena.drawn(index, alpha));
            let mut plays = Plays::Nothing;
            if let Ok((_, mut driver, render, figure, _, _, detail)) = graph_players.get_mut(world, entity) {
                let speaks = mouth.is_some_and(|(role, _)| names(arena, role, index))
                    || dialogue_faces.held().any(|(role, _)| names(arena, role, index));
                let fixed = fixed_fighters.get_mut(index).and_then(Option::as_mut);
                // One falling is posed every frame, its ragdoll stepped on its whole clock; one lying as it fell
                // holds its pose, at the detail its size on screen gives.
                let falling = falls.holds(entity);
                let lies = arena.lies(index) && !falling;
                let pinned = !lies && (index == 0 || fixed.is_some() || cue.is_some() || speaks || falling);
                // Whoever is never thinned also never draws coarser (M5 D5); the others by their size on
                // screen. Written only on a change, so a still fight marks nothing changed.
                if let Some(mut own) = detail {
                    let detail = if pinned { CharacterDetail::Whole } else { CharacterDetail::ByError };
                    own.set_if_neq(CharacterLevels(detail));
                }
                listed.pace = match arena.clock_ticks(index) {
                    _ if lies => AnimPace::Hold { off_screen: false },
                    Some(ticks) if !pinned => {
                        let clock = LevelClock {
                            tick: (ticks + held_ticks).max(0.0) as u64,
                            place: u32::try_from(index).unwrap_or(u32::MAX),
                            cut: arena.is_cut(index),
                        };
                        levels.pace(driver.level_mut(), listed.root, &figure, clock)
                    }
                    _ => {
                        driver.level_mut().pose_full();
                        AnimPace::FULL
                    }
                };
                let fits = driver.fits(&render);
                let steps = !fits || matches!(listed.pace, AnimPace::Update(level) if level.springs);
                if steps && driver.has_springs() {
                    view.enter(spring_key(index, kind));
                }
                // Its own clock and whether it's down, for its breath in the cold (M6 Y7).
                if let Some((ticks, defeated)) = arena.presented(index, alpha) {
                    driver.bypass_change_detection().set_owner(ticks, defeated);
                }
                plays = match listed.pace {
                    _ if !fits => Plays::Nothing,
                    // One lying as its fall came to rest: nothing runs, so its pose stays as the ragdoll left it.
                    AnimPace::Hold { .. } if lies => {
                        stats.characters += 1;
                        stats.held += 1;
                        Plays::Holds
                    }
                    AnimPace::Hold { off_screen } => {
                        stats.characters += 1;
                        stats.held += 1;
                        stats.thinned += 1;
                        stats.off_screen += u32::from(off_screen);
                        if off_screen {
                            driver.rest_off_screen();
                        }
                        Plays::Holds
                    }
                    AnimPace::Update(level) => {
                        // The title and a freshly reset arena can draw before the first body step. At tick zero the
                        // ordinary graph poses the idle fighters without advancing combat.
                        let mut plays = Plays::Graph(level);
                        if let Some(fixed) = fixed {
                            plays = Plays::Holds;
                            // A restart can render between detaching a simulation and attaching its replacement.
                            // Keep the last fixed pose rather than handing its graph body authority for a frame.
                            if let Some((content, Some(simulation))) = presentation {
                                let versions = match kind {
                                    FighterKind::Playable => content
                                        .character_kind()
                                        .and_then(|kind| content.playable_versions(kind)),
                                    FighterKind::Enemy(_) => warrior_versions,
                                };
                                let clips = clips_of(kind, &assets.kinds, player, enemies);
                                fixed.renderer.check_source(clips, versions);
                                if read_body(fixed, impact.as_mut(), simulation, index, alpha) {
                                    plays = Plays::Solved;
                                } else if simulation.tick() == 0 {
                                    driver.leave_solved_body();
                                    plays = Plays::Graph(level);
                                }
                            } else {
                                stats.held += 1;
                            }
                        }
                        if matches!(plays, Plays::Graph(_)) && arena.clock_ticks(index).is_none() {
                            // Nothing has been said of it yet.
                            plays = Plays::Holds;
                        } else {
                            stats.characters += 1;
                        }
                        if matches!(plays, Plays::Graph(_)) {
                            stats.thinned += u32::from(level.is_thinned());
                        }
                        plays
                    }
                };
                listed.root = root_of(arena, fixed_fighters, index, alpha);
                list.add(listed);
            } else {
                list.stand(entity, listed.root);
            }
            roster.push(Fighter { plays, cue });
        }
        for (index, fighter) in roster.iter().enumerate() {
            let entity = arena.entity(index);
            if matches!(fighter.plays, Plays::Graph(_) | Plays::Solved)
                && let Some(listed) = list.of_mut(entity)
                && let Ok((_, mut driver, _, figure, ..)) = graph_players.get_mut(world, entity)
            {
                let key = spring_key(index, arena.kind(index));
                listed.springs = driver.spring_turn(&view, &listed.root, &figure, key);
            }
        }
        stats.time = started.elapsed();
        self.posing_stats = stats;
    }
}
