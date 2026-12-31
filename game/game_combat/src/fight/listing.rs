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
//! - **Who's posed is the list's to say.** What's kept here of a fighter is only what would pose it
//!   ([`Plays`]). Whether it does, and at what level, is its line's pace, read once the list is settled
//!   ([`super::posing`]).

use sapphire_anim::AnimStats;
use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_gameplay::Simulation;
use sapphire_math::Mat4;
use sapphire_render::CharacterDetail;
use sapphire_sequencer::CharacterCue;
use sapphire_stage::anim_graph::ClipTable;
use sapphire_stage::anim_levels::{AnimPace, LevelClock, LevelView};
use sapphire_stage::bodies::{GraphDriver, List, Listed};
use sapphire_stage::content::Content;
use sapphire_stage::scene::{CharacterLevels, Figure, Scene};
use sapphire_time::Stopwatch;

use super::posing::clips_of;
use super::{FightShow, FixedFighter, ImpactPair};
use crate::arena::{ArenaActors, FighterKind};
use crate::timeline;

/// What poses a fighter, on a frame its pace on the list lets it be posed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Plays {
    /// Nothing can: it has no graph, or a new version of its mesh is landing and it keeps the pose it has until
    /// all of it fits.
    #[default]
    Nothing,
    /// Its graph, which no simulation has said anything to yet. Its face runs on its own clock.
    Waits,
    /// Nothing does: it lies as its fall came to rest, or its body isn't solved yet. Its face runs on.
    Holds,
    /// The body the simulation solved for it.
    Solved,
    /// Its graph.
    Graph,
}

/// What a frame's poses need of one fighter, by its place in the roster. Where it stands and how much of it is
/// posed are on the stage's own list ([`List`]).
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

/// What poses one whose body the simulation solves: that body, once it can be read. `presentation` is what the
/// simulation is read with, absent where a frame has only clips.
fn plays_solved(
    fixed: &mut FixedFighter,
    driver: &mut GraphDriver,
    impact: Option<&mut ImpactPair>,
    presentation: Option<SolvedFrom<'_>>,
    index: usize,
    alpha: f32,
) -> Plays {
    // A restart can render between detaching a simulation and attaching its replacement. Keep the last fixed pose
    // rather than handing its graph body authority for a frame.
    let Some(SolvedFrom { simulation, clips, versions }) = presentation else { return Plays::Holds };
    fixed.renderer.check_source(clips, versions);
    if read_body(fixed, impact, simulation, index, alpha) {
        Plays::Solved
    } else if simulation.tick() == 0 {
        // The title and a freshly reset arena can draw before the first body step. At tick zero the ordinary graph
        // poses the idle fighters without advancing combat.
        driver.leave_solved_body();
        Plays::Graph
    } else {
        Plays::Holds
    }
}

/// What a solved body is read with: its simulation, and what it's checked against.
struct SolvedFrom<'a> {
    simulation: &'a Simulation,
    clips: &'a ClipTable<'a>,
    versions: Option<(u32, u32, u32)>,
}

/// How much a frame thins a fighter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Thinning {
    /// It lies as its fall came to rest, and holds that pose.
    Lies,
    /// Never: it's posed every frame, at full.
    Pinned,
    /// By its level.
    ByLevel,
}

impl Thinning {
    /// The pace of the fighter at `index` standing at `root`, `held_ticks` ahead of the simulation's clock.
    fn pace(
        self,
        levels: &LevelView,
        driver: &mut GraphDriver,
        (root, figure): (Mat4, &Figure),
        (arena, index): (&ArenaActors, usize),
        held_ticks: f64,
    ) -> AnimPace {
        match (self, arena.clock_ticks(index)) {
            (Self::Lies, _) => AnimPace::Hold { off_screen: false },
            (Self::ByLevel, Some(ticks)) => {
                let clock = LevelClock {
                    tick: (ticks + held_ticks).max(0.0) as u64,
                    place: u32::try_from(index).unwrap_or(u32::MAX),
                    cut: arena.is_cut(index),
                };
                levels.pace(driver.level_mut(), root, figure, clock)
            }
            _ => {
                driver.level_mut().pose_full();
                AnimPace::FULL
            }
        }
    }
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
        list: &mut List,
        (player, enemies): (&ClipTable<'_>, &[ClipTable<'_>]),
        alpha: f32,
        presentation: Option<(&Content, Option<&Simulation>)>,
    ) {
        profiling::scope!("list fighters");
        let started = Stopwatch::start();
        let versions = self.solved_versions(presentation.map(|(content, _)| content));
        let mouth = self.dialogue_faces.mouth(self.said);
        let levels = scene.level_view();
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
        let burst = falls.take_burst(arena.followed_run());
        let fixed = fixed_fighters.each_ref().map(Option::is_some);
        let slots = scene.ragdoll_slots_mut();
        let burst_starts = falls.ask_all(arena, fixed, (burst, alpha), slots);
        // Here as well as after the poses, or the stage's own pass would count these as its own.
        let mut stats =
            AnimStats { burst_starts, ragdolls_refused: slots.take_refused(), ..AnimStats::default() };

        let world = scene.world_mut();
        roster.clear();
        for index in 0..arena.fighter_count() {
            let (entity, kind) = (arena.entity(index), arena.kind(index));
            let cue = timeline.and_then(|show| show.cue_of_fighter(index, arena));
            let Ok((_, mut driver, render, figure, _, _, detail)) = graph_players.get_mut(world, entity)
            else {
                list.stand(entity, arena.drawn(index, alpha));
                roster.push(Fighter { plays: Plays::Nothing, cue });
                continue;
            };
            let speaks = mouth.is_some_and(|(role, _)| names(arena, role, index))
                || dialogue_faces.held().any(|(role, _)| names(arena, role, index));
            let fixed = fixed_fighters.get_mut(index).and_then(Option::as_mut);
            // One falling is posed every frame, its ragdoll stepped on its whole clock; one lying as it fell
            // holds its pose, at the detail its size on screen gives.
            let falling = falls.holds(entity);
            let thinning = if arena.lies(index) && !falling {
                Thinning::Lies
            } else if index == 0 || fixed.is_some() || cue.is_some() || speaks || falling {
                Thinning::Pinned
            } else {
                Thinning::ByLevel
            };
            // Whoever is never thinned also never draws coarser (M5 D5); the others by their size on
            // screen. Written only on a change, so a still fight marks nothing changed.
            if let Some(mut own) = detail {
                let pinned = thinning == Thinning::Pinned;
                let detail = if pinned { CharacterDetail::Whole } else { CharacterDetail::ByError };
                own.set_if_neq(CharacterLevels(detail));
            }
            let stood = (arena.drawn(index, alpha), &*figure);
            let pace = thinning.pace(&levels, &mut driver, stood, (arena, index), held_ticks);
            // Its own clock and whether it's down, for its breath in the cold (M6 Y7).
            if let Some((ticks, defeated)) = arena.presented(index, alpha) {
                driver.bypass_change_detection().set_owner(ticks, defeated);
            }
            let mut plays = match fixed {
                _ if !driver.fits(&render) => Plays::Nothing,
                _ if thinning == Thinning::Lies => Plays::Holds,
                Some(fixed) => {
                    let from = presentation.and_then(|(_, simulation)| simulation).map(|simulation| {
                        let clips = clips_of(kind, &assets.kinds, player, enemies);
                        let versions = versions[usize::from(kind != FighterKind::Playable)];
                        SolvedFrom { simulation, clips, versions }
                    });
                    plays_solved(fixed, &mut driver, impact.as_mut(), from, index, alpha)
                }
                None => Plays::Graph,
            };
            if plays == Plays::Graph && arena.clock_ticks(index).is_none() {
                plays = Plays::Waits;
            }
            let mut listed = Listed::standing(entity, root_of(arena, fixed_fighters, index, alpha));
            (listed.pace, listed.falls, listed.cut) = (pace, falling, arena.is_cut(index));
            listed.lies = thinning == Thinning::Lies;
            listed.ticks = arena.presented(index, alpha).map(|(ticks, _)| ticks + held_ticks);
            list.add(listed);
            roster.push(Fighter { plays, cue });
        }
        stats.time = started.elapsed();
        self.posing_stats = stats;
    }

    /// The versions of what a solved body is bound to that are loaded now, the player's and the enemy's.
    fn solved_versions(&self, content: Option<&Content>) -> [Option<(u32, u32, u32)>; 2] {
        let Some(content) = content else { return [None; 2] };
        let of = |index: usize| self.fixed_fighters[index].is_some();
        let player = || content.playable_versions(content.character_kind()?);
        let enemy = || self.enemy_versions(content).map(|(mesh, skeleton)| (mesh, 0, skeleton));
        [of(0).then(player).flatten(), of(1).then(enemy).flatten()]
    }
}
