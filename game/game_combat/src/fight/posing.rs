//! Posing the fight's fighters each frame (M5 C1), as [`super::listing`] has listed them.
//!
//! - **A retained list.** A frame gathers its fighters' components from the world into a list it keeps from
//!   one frame to the next, empty ([`reuse_list`]), prepares each one's work on the frame's thread in the
//!   roster's order (what reads the arena, the simulation and the timeline), runs the work, then hands what it
//!   made back in the roster's order: blades to hands, counts to the frame's stats. Once the list has held a
//!   frame's fighters, none of this allocates.
//! - **Jobs.** A frame with [`JOBS_FROM`] fighters to pose or more runs their work through `evaluate_all`, in
//!   jobs on the compute pool; fewer run one after another on the frame's thread, where they cost less than
//!   handing them out and allocate nothing. Each fighter's work writes only its own components, so the poses
//!   are the same either way, at any thread count. The job system allocates a few small blocks a call
//!   (`sapphire_jobs`' docs), bounded by its threads, not the crowd.
//! - **Falls (M6 A11).** A fighter with one is lent its ragdoll for its graph's frame
//!   ([`GraphEvaluation::with_ragdoll`]), and its job steps only that ragdoll. After the jobs, a drop lost in the
//!   air is counted and its fighter gets its graph back.

use std::time::Duration;

use sapphire_anim::{FootContact, Mouth, SpringWork, evaluate_all, reuse_list};
use sapphire_ecs::prelude::*;
use sapphire_gameplay::MoveLibrary;
use sapphire_math::{Mat4, Vec3};
use sapphire_stage::anim_graph::ClipTable;
use sapphire_stage::animate::{SpringKey, SpringView};
use sapphire_stage::bodies::{Drawn, FixedBodyRenderer, GraphDriver, GraphEvaluation};
use sapphire_stage::ik::IkDriver;
use sapphire_stage::ragdolls::RagdollDriver;
use sapphire_stage::scene::Scene;
use sapphire_time::Stopwatch;

use super::listing::{Fighter, Plays, names};
use super::{FightShow, KindAssets, spring_key};
use crate::arena::FighterKind;
use crate::{faces, timeline};

/// How many fighters a frame poses before it hands them to jobs: fewer cost less on the frame's own thread
/// than handing them out, and allocate nothing at all.
pub(super) const JOBS_FROM: usize = 12;

/// One fighter's components for a frame, gathered from the world before any is posed.
pub(super) struct Gathered<'f> {
    index: usize,
    /// Its ragdoll, while it falls or lies there (M6 A11).
    fall: Option<&'f mut RagdollDriver>,
    driver: Mut<'f, GraphDriver>,
    drawn: Drawn<'f>,
}

/// What a fighter's job does this frame.
#[expect(
    clippy::large_enum_variant,
    reason = "the jobs live in a list kept from frame to frame, so boxing a graph's evaluation would \
              allocate for each fighter each frame, where the list's size costs nothing"
)]
pub(super) enum FighterJob<'f> {
    /// Its graph's frame, with its IK and springs.
    Graph { index: usize, evaluation: GraphEvaluation<'f>, clips: &'f ClipTable<'f> },
    /// The body the simulation solved for it, published, with its springs.
    Fixed {
        index: usize,
        renderer: &'f mut FixedBodyRenderer,
        driver: Mut<'f, GraphDriver>,
        drawn: Drawn<'f>,
        root: Mat4,
        view: &'f SpringView,
        key: SpringKey,
        made: (bool, SpringWork, Duration),
    },
}

/// The clips `kind`'s graph plays from: the player's own, or `enemies`' by the slot its kind plays, of `kinds`.
pub(super) fn clips_of<'c>(
    kind: FighterKind,
    kinds: &[KindAssets],
    player: &'c ClipTable<'c>,
    enemies: &'c [ClipTable<'c>],
) -> &'c ClipTable<'c> {
    let FighterKind::Enemy(kind) = kind else { return player };
    let slot = kinds.get(kind).map_or(0, |kind| kind.graph_slot);
    enemies.get(slot).unwrap_or(&enemies[0])
}

impl FighterJob<'_> {
    /// Runs it, touching nothing but its own fighter's components. Allocates nothing.
    fn run(&mut self) {
        match self {
            Self::Graph { evaluation, clips, .. } => evaluation.run(clips),
            Self::Fixed { renderer, driver, drawn, root, view, key, made, .. } => {
                *made = renderer.publish(driver, drawn, *root, view, *key);
            }
        }
    }
}

impl FightShow {
    /// Poses each fighter as it's listed (see the [module docs](self)): plays its graph from what the last
    /// step said of it, solves its feet and its look at who it's fighting, or publishes the body the
    /// simulation solved for it, and moves each warrior's blade to its hand. A fighter whose mesh is
    /// changing keeps the pose it has until it fits.
    pub(super) fn pose_fighters(
        &mut self,
        scene: &mut Scene,
        player: &ClipTable<'_>,
        enemies: &[ClipTable<'_>],
        alpha: f32,
        moves: Option<&MoveLibrary>,
    ) {
        profiling::scope!("animate fighters");
        let started = Stopwatch::start();
        let mouth = self.dialogue_faces.mouth(self.said);
        let face_dt = std::mem::take(&mut self.face_dt);
        let (jobs_on, ragdoll_quality) = (scene.anim_jobs(), scene.ragdoll_quality());
        let Self {
            arena: Some(arena),
            graph_players: Some(graph_players),
            spring_view: Some(view),
            timeline_generation,
            dialogue_faces,
            held_face,
            held_ticks,
            assets,
            fixed_fighters,
            roster,
            posing_stats,
            posing,
            fighter_jobs,
            falls,
            cues,
            ..
        } = self
        else {
            return;
        };
        let (arena, view) = (&mut **arena, &*view);
        let (generation, held_ticks, kinds) = (*timeline_generation, *held_ticks, &assets.kinds);
        let mut stats = std::mem::take(posing_stats);

        let (world, list) = scene.world_and_list();
        let mut gathered: Vec<Gathered<'_>> = reuse_list(std::mem::take(posing));
        for (entity, driver, render, figure, rig, ..) in graph_players.iter_mut(world) {
            if let Some(index) = arena.place_of_entity(entity) {
                let drawn = Drawn::new(render, figure, rig);
                gathered.push(Gathered { index, fall: None, driver, drawn });
            }
        }
        gathered.sort_unstable_by_key(|fighter| fighter.index);
        for (entity, fall) in falls.held() {
            // A fighter without a graph leaves a gap in the sorted roster.
            if let Some(index) = arena.place_of_entity(entity)
                && let Ok(place) = gathered.binary_search_by_key(&index, |fighter| fighter.index)
            {
                gathered[place].fall = Some(fall);
            }
        }

        let stick_released = arena
            .player_seen()
            .is_some_and(|actor| actor.controls.current.stick == sapphire_gameplay::Stick::CENTER);
        let mut fixed_slots = fixed_fighters.each_mut().map(Option::as_mut);
        let mut work: Vec<FighterJob<'_>> = reuse_list(std::mem::take(fighter_jobs));
        if let Some(cues) = cues.as_mut() {
            cues.forget_footed();
        }
        for fighter in gathered.drain(..) {
            let Gathered { index, mut driver, drawn, fall } = fighter;
            let Some(&Fighter { plays, cue }) = roster.get(index) else { continue };
            let Some(listed) = list.of(arena.entity(index)).filter(|_| plays != Plays::Nothing) else {
                continue;
            };
            let kind = arena.kind(index);
            let clips = clips_of(kind, kinds, player, enemies);
            // What its role's track says, a timeline's face before a conversation's (M5 C5).
            if let Some(face) = driver.face_mut() {
                let order = cue.and_then(|cue| cue.face).map(|face| faces::timeline_order(generation, face));
                let said = || {
                    dialogue_faces.held().find(|&(role, _)| names(arena, role, index)).map(|(_, order)| order)
                };
                // Photo mode's expression over both, on the player alone (M6 W18).
                if index == 0 {
                    faces::drive_held(face, face_dt, *held_face, order.or_else(said));
                    if matches!(held_face, faces::HeldFace::Release) {
                        *held_face = faces::HeldFace::None;
                    }
                } else {
                    faces::drive(face, face_dt, order.or_else(said));
                }
                // The voiced line's role's mouth (M5 C6); every other's shut.
                let speaking = mouth.filter(|&(role, _)| names(arena, role, index));
                face.set_mouth(speaking.map_or(Mouth::CLOSED, |(_, mouth)| mouth));
                // Its track's face curves at the playhead, over all that (M6 A23).
                let curves = cue.iter().flat_map(|cue| cue.curves).flatten();
                face.set_curves(curves.map(|curve| (curve.expression, curve.weight)));
            }
            // And its face clip, a clip block of its graph, over whatever the body plays (M6 A23).
            let face_clip = cue.and_then(|cue| cue.face_clip).map(|clip| (clip.clip, clip.seconds));
            if driver.set_face_clip(face_clip, clips).is_err() {
                stats.face_clips_refused += 1;
            }
            let level = match plays {
                Plays::Nothing | Plays::Holds => continue,
                Plays::Solved => {
                    if let Some(fixed) = fixed_slots.get_mut(index).and_then(Option::take) {
                        work.push(FighterJob::Fixed {
                            index,
                            renderer: &mut fixed.renderer,
                            driver,
                            drawn,
                            root: listed.root,
                            view,
                            key: spring_key(index, kind),
                            made: (false, SpringWork::default(), Duration::ZERO),
                        });
                    }
                    continue;
                }
                Plays::Graph(level) => level,
            };
            let gather = index == 0 && stick_released && driver.has_ik();
            driver.request_grounded_gather(gather);
            // Levels decide when to pose. Sample on the same clock even across a promotion
            // inside this tick, so a newly full-rate fighter cannot seek backwards.
            // Asked only of who's posed, since it spends a cut and a landing, which wait for a frame the graph plays.
            let Some(mut input) = arena.graph_input(index, alpha) else { continue };
            // A timeline's character track plays its row in the combat slot over whatever the simulation
            // says (M3 Q3), on a clock that goes on through a cutscene that holds the simulation's.
            input.ticks += held_ticks;
            // The hits it took, on the same clock, for its moves' side variants and its impact (M6 A8):
            // presentation's alone, so they reach the player beside its input, never in it.
            driver.set_hits(arena.hits(index));
            // Only a fighter a role names has a track: `hero`, `foe`, or the first of a kind of enemy by its
            // name (M5 C5). A crowd's others play what the simulation says (the whole walk's ultimate among
            // three found this, M3 G1c).
            if let Some(combat) = cue.as_ref().and_then(timeline::staged_row) {
                input.combat = Some(combat);
            }
            if let Some(ik) = driver.ik_mut() {
                // Feet and look rest past the tier's band for them, and come back over their fades.
                ik.set_resting(!level.ik);
                // A track's look key over who it's fighting (M5 C5).
                ik.set_look_target(cue.and_then(|cue| cue.look).or_else(|| arena.look_target(index, alpha)));
                // Hands and feet on the face it climbs (M6 A16b).
                ik.set_climb_face(arena.climb_face(index));
                // Hands on a mantle's ledge or a grapple's anchor, wherever the move's warp took it (M6 A18).
                ik.set_hands_on(arena.hands_aim(index));
                // Read plants in the move's own root space so extra gameplay travel
                // cannot turn a stationary shoe into a skating shoe.
                ik.set_foot_contact(if input.locomotion.grounded && !input.defeated {
                    if input.combat.is_none() {
                        // Both fighters author heel and forefoot rolls. Pin the
                        // loaded sole landmark rather than the ankle between them.
                        FootContact::RollingStance
                    } else {
                        moves
                            .zip(input.combat)
                            .and_then(|(moves, combat)| {
                                arena.authored_foot_motion(index, combat.position, moves)
                            })
                            .map_or(FootContact::Sole, FootContact::Authored)
                    }
                } else {
                    FootContact::Sole
                });
            }
            let evaluation =
                GraphEvaluation::new(driver, drawn, input, listed).with_ragdoll(fall, ragdoll_quality);
            work.push(FighterJob::Graph { index, evaluation, clips });
        }

        if jobs_on && work.len() >= JOBS_FROM {
            stats.jobs = u32::try_from(evaluate_all(&mut work, FighterJob::run)).unwrap_or(u32::MAX);
        } else {
            work.iter_mut().for_each(FighterJob::run);
        }

        // Footsteps' rays (M6 A6), on the ground's statics-only copy.
        let mut rays = sapphire_physics::RayTally::default();
        for job in work.drain(..) {
            match job {
                FighterJob::Graph { index, evaluation, .. } => {
                    stats.teleports += evaluation.driver.played().teleports();
                    evaluation.ragdoll_work.count_in(&mut stats, evaluation.ragdoll_time);
                    // A fighter whose graph presentation plays, on a frame its pose judged a foot's markers, hears
                    // its plants from those (M6 A6), not from its moves' `step`: a move clip with no markers keeps
                    // its `step`, and so does a fixed body, whose graph isn't played. While a ragdoll holds the
                    // pose the graph isn't shown, so its last frame's mark is ignored.
                    if !evaluation.ragdoll_holds()
                        && evaluation.driver.played().judged_feet()
                        && let (Some(cues), Some(actor)) = (cues.as_mut(), arena.actor_of(index))
                    {
                        cues.foot(actor);
                    }
                    if evaluation.evaluated
                        && let Some(cues) = cues.as_mut()
                    {
                        // What its pose passed this frame (M6 A6): its footsteps, at its feet.
                        let (player, at) = (evaluation.driver.played(), evaluation.world_from_model());
                        cues.fire_contacts(player, at, arena.actor_of(index), arena.underfoot(), &mut rays);
                    }
                    // A stroke her pose passed (M6 A19), at her rendered root, for W5's rings.
                    if evaluation.evaluated && evaluation.driver.played().sent(crate::swim::SWIM_STROKE) {
                        arena.stroke(index, Vec3::from(evaluation.world_from_model().translation));
                    }
                    if evaluation.evaluated {
                        stats.evaluated += 1;
                        stats.joints += evaluation.driver.played().pose().joint_count() as u32;
                        stats.ik += u32::from(evaluation.driver.has_ik());
                        stats.limb_rays += evaluation.driver.ik().map_or(0, IkDriver::limb_rays);
                    }
                    // A fallen warrior's blade stays in its hand as the ragdoll lies.
                    if (evaluation.evaluated || evaluation.ragdoll_wrote)
                        && let Some(hand) = arena.blade_hand(index)
                    {
                        let hand = evaluation.driver.played().pose().model()[hand];
                        arena.hold_blade(index, Mat4::from(hand));
                    }
                    stats.count_springs(evaluation.spring_work, evaluation.spring_time);
                }
                FighterJob::Fixed { index, driver, made: (evaluated, springs, elapsed), .. } => {
                    if evaluated {
                        stats.evaluated += 1;
                        stats.joints += driver.played().pose().joint_count() as u32;
                        if index == 1
                            && let Some(hand) = arena.blade_hand(index)
                        {
                            let hand = driver.played().pose().model()[hand];
                            arena.hold_blade(index, Mat4::from(hand));
                        }
                    }
                    stats.count_springs(springs, elapsed);
                }
            }
        }
        // Footsteps' own count, apart from IK's `limb_rays`, which the bench reads for climbing alone.
        stats.footstep_rays += rays.rays;
        *posing = reuse_list(gathered);
        *fighter_jobs = reuse_list(work);
        let slots = scene.ragdoll_slots_mut();
        (stats.ragdolls_meeting, stats.ragdolls_rested) = falls.after_frame(arena, slots);
        falls.count_powered(&mut stats);
        stats.ragdolls = slots.held();
        stats.ragdolls_refused += slots.take_refused();
        stats.ragdolls_lost = slots.take_lost();
        stats.time += started.elapsed();
        scene.set_anim_stats(stats);
    }
}
