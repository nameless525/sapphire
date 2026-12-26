//! Posing the fight's fighters each frame (M5 C1): who is posed, at what level, and where.
//!
//! - **A retained list.** A frame gathers its fighters' components from the world into a list it keeps from
//!   one frame to the next, empty ([`reuse_list`]), decides each one's level, prepares each one's work on
//!   the frame's thread in the roster's order (what reads the arena, the simulation and the timeline), runs
//!   the work, then hands what it made back in the roster's order: blades to hands, counts to the frame's
//!   stats. Once the list has held a frame's fighters, none of this allocates.
//! - **Jobs.** A frame with [`JOBS_FROM`] fighters to pose or more runs their work through `evaluate_all`, in
//!   jobs on the compute pool; fewer run one after another on the frame's thread, where they cost less than
//!   handing them out and allocate nothing. Each fighter's work writes only its own components, so the poses
//!   are the same either way, at any thread count. The job system allocates a few small blocks a call
//!   (`sapphire_jobs`' docs), bounded by its threads, not the crowd.
//! - **The simulation's own pair** (`Simulation::overhead_presentation_pair`, the fixed fighters) shows the
//!   bodies the fixed step solved, which it reads its hits from. Nothing here thins them: they publish
//!   every frame, as before. Neither does it thin the one on field, nor a fighter a timeline's track or a
//!   conversation's role names. Everyone else takes the tier's levels ([`sapphire_stage::anim_levels`]),
//!   which decide when presentation poses them and never what the simulation steps.
//! - **Falls (M6 A11).** Before anyone is posed, on the frame's thread, a defeated enemy asks for its fall
//!   and takes a slot ([`super::falls`]); a fighter with one is lent its ragdoll for its graph's frame
//!   ([`GraphEvaluation::with_ragdoll`]), is pinned while it lies there, and its job steps only that
//!   ragdoll. After the jobs, a drop lost in the air is counted and its fighter gets its graph back.

use std::time::Duration;

use sapphire_anim::{AnimStats, FootContact, Mouth, SpringWork, evaluate_all, reuse_list};
use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_gameplay::Simulation;
use sapphire_math::{Mat4, Vec3};
use sapphire_render::CharacterDetail;
use sapphire_sequencer::CharacterCue;
use sapphire_stage::RenderPose;
use sapphire_stage::anim_graph::{ClipTable, FixedBodyRenderer, GraphDriver, GraphEvaluation};
use sapphire_stage::anim_levels::{AnimPace, LevelClock};
use sapphire_stage::animate::{SpringKey, SpringView};
use sapphire_stage::content::Content;
use sapphire_stage::ik::IkDriver;
use sapphire_stage::ragdolls::RagdollDriver;
use sapphire_stage::scene::{CharacterLevels, Figure, Scene};
use sapphire_time::Stopwatch;
use sapphire_world::light_rig::CharacterLightRig;

use super::{FightShow, spring_key};
use crate::arena::{ArenaActors, FighterKind};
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
    render: Mut<'f, RenderPose>,
    figure: Mut<'f, Figure>,
    rig: Mut<'f, CharacterLightRig>,
    /// Whether it may draw coarser (M5 D5): an enemy's, which stays whole while it is pinned.
    levels: Option<Mut<'f, CharacterLevels>>,
    /// Whether it can play into its pose: not for a moment while a new version of its mesh lands.
    fits: bool,
    /// What its role's track says, if a timeline's names it.
    cue: Option<CharacterCue>,
    pace: AnimPace,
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
        render: Mut<'f, RenderPose>,
        figure: Mut<'f, Figure>,
        rig: Mut<'f, CharacterLightRig>,
        view: &'f SpringView,
        key: SpringKey,
        made: (bool, SpringWork, Duration),
    },
}

/// Whether a timeline's or a conversation's `role` names the fighter at `index`.
fn names(arena: &ArenaActors, role: Name, index: usize) -> bool {
    timeline::fighter_of_role(role, arena) == Some(index)
}

impl FighterJob<'_> {
    /// Runs it, touching nothing but its own fighter's components. Allocates nothing.
    fn run(&mut self) {
        match self {
            Self::Graph { evaluation, clips, .. } => evaluation.run(clips),
            Self::Fixed { renderer, driver, render, figure, rig, view, key, made, .. } => {
                *made = renderer.publish(driver, render, figure, rig, view, *key);
            }
        }
    }
}

impl FightShow {
    /// Poses each fighter for this frame (see the [module docs](self)): plays its graph from what the last
    /// step said of it, solves its feet and its look at who it's fighting, or publishes the body the
    /// simulation solved for it, and moves each warrior's blade to its hand. A fighter whose mesh is
    /// changing keeps the pose it has until it fits.
    pub(super) fn animate_fighters(
        &mut self,
        scene: &mut Scene,
        player: &ClipTable<'_>,
        enemies: &[ClipTable<'_>],
        alpha: f32,
        presentation: Option<(&Content, Option<&Simulation>)>,
    ) {
        profiling::scope!("animate fighters");
        self.sample_timeline(alpha);
        let simulation = presentation.and_then(|(_, simulation)| simulation);
        let moves = simulation.map(Simulation::move_library);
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
        let face_dt = std::mem::take(&mut self.face_dt);
        let (jobs_on, levels) = (scene.anim_jobs(), scene.level_view());
        let ragdoll_quality = scene.ragdoll_quality();
        let mut view = scene.spring_view();
        let Self {
            arena: Some(arena),
            graph_players: Some(graph_players),
            timeline,
            timeline_generation,
            dialogue_faces,
            held_face,
            held_ticks,
            assets,
            fixed_fighters,
            impact,
            posing,
            fighter_jobs,
            falls,
            cues,
            ..
        } = self
        else {
            return;
        };
        let arena = &mut **arena;
        let (generation, held_ticks, kinds) = (*timeline_generation, *held_ticks, &assets.kinds);
        let timeline = timeline.as_ref();

        // Falls (M6 A11), on this thread, before anyone is posed: what stood anew or left gives its ragdoll
        // back, then each enemy whose defeat landed asks for one, thrown by the blow that felled it.
        let burst = falls.take_burst(arena.followed_tick());
        let fixed = fixed_fighters.each_ref().map(Option::is_some);
        falls.ask_all(arena, fixed, (burst, alpha, held_ticks), scene.ragdoll_slots_mut());

        let world = scene.world_mut();

        let mut gathered: Vec<Gathered<'_>> = reuse_list(std::mem::take(posing));
        for (entity, driver, render, figure, rig, _, levels) in graph_players.iter_mut(world) {
            let Some(index) = arena.place_of_entity(entity) else {
                continue;
            };
            let fits = driver.fits(&render);
            gathered.push(Gathered {
                index,
                fall: None,
                driver,
                render,
                figure,
                rig,
                levels,
                fits,
                cue: None,
                pace: AnimPace::FULL,
            });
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

        // Each fighter's level, before anyone takes a place in the springs' rotation, since a fighter held
        // or with its springs out takes none.
        for fighter in &mut gathered {
            let index = fighter.index;
            fighter.cue = timeline.and_then(|show| show.cue_of_fighter(index, arena));
            let speaks = mouth.is_some_and(|(role, _)| names(arena, role, index))
                || dialogue_faces.held().any(|(role, _)| names(arena, role, index));
            let fixed = fixed_fighters.get(index).is_some_and(Option::is_some);
            // One falling is posed every frame, its ragdoll stepped on its whole clock; one lying as it fell
            // holds its pose, at the detail its size on screen gives.
            let lies = arena.lies(index) && fighter.fall.is_none();
            let pinned =
                !lies && (index == 0 || fixed || fighter.cue.is_some() || speaks || fighter.fall.is_some());
            // Whoever is never thinned also never draws coarser (M5 D5); the others by their size on
            // screen. Written only on a change, so a still fight marks nothing changed.
            if let Some(levels) = &mut fighter.levels {
                let detail = if pinned { CharacterDetail::Whole } else { CharacterDetail::ByError };
                levels.set_if_neq(CharacterLevels(detail));
            }
            fighter.pace = match arena.clock_ticks(index) {
                _ if lies => AnimPace::Hold { off_screen: false },
                Some(ticks) if !pinned => {
                    let clock = LevelClock {
                        tick: (ticks + held_ticks).max(0.0) as u64,
                        place: u32::try_from(index).unwrap_or(u32::MAX),
                        cut: arena.is_cut(index),
                    };
                    let place = arena.drawn(index, alpha);
                    levels.pace(fighter.driver.level_mut(), place, &fighter.figure, clock)
                }
                _ => {
                    fighter.driver.level_mut().pose_full();
                    AnimPace::FULL
                }
            };
        }
        // Everyone whose springs may step takes their place in the frame's rotation before anyone runs (M5 C2).
        for fighter in &gathered {
            let steps = !fighter.fits || matches!(fighter.pace, AnimPace::Update(level) if level.springs);
            if steps && fighter.driver.has_springs() {
                view.enter(spring_key(fighter.index, arena.kind(fighter.index)));
            }
        }
        let view = &view;

        let stick_released = arena
            .player_seen()
            .is_some_and(|actor| actor.controls.current.stick == sapphire_gameplay::Stick::CENTER);
        let mut fixed_slots = fixed_fighters.each_mut().map(Option::as_mut);
        let mut work: Vec<FighterJob<'_>> = reuse_list(std::mem::take(fighter_jobs));
        if let Some(cues) = cues.as_mut() {
            cues.forget_footed();
        }
        for fighter in gathered.drain(..) {
            let Gathered { index, mut driver, render, figure, rig, fits, cue, pace, fall, .. } = fighter;
            // Its own clock and whether it's down, for its breath in the cold (M6 Y7).
            if let Some((ticks, defeated)) = arena.presented(index, alpha) {
                driver.bypass_change_detection().set_owner(ticks, defeated);
            }
            if !fits {
                continue;
            }
            let drawn = arena.kind(index);
            let clips = match drawn {
                FighterKind::Playable => player,
                FighterKind::Enemy(kind) => {
                    let slot = kinds.get(kind).map_or(0, |kind| kind.graph_slot);
                    enemies.get(slot).unwrap_or(&enemies[0])
                }
            };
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
            let level = match pace {
                AnimPace::Update(level) => level,
                // One lying as its fall came to rest: nothing runs, so its pose stays as the ragdoll left it.
                AnimPace::Hold { .. } if arena.lies(index) => {
                    stats.characters += 1;
                    stats.held += 1;
                    continue;
                }
                AnimPace::Hold { off_screen } => {
                    stats.characters += 1;
                    stats.held += 1;
                    stats.thinned += 1;
                    stats.off_screen += u32::from(off_screen);
                    if off_screen {
                        driver.rest_off_screen();
                    }
                    continue;
                }
            };
            if let Some(fixed) = fixed_slots.get_mut(index).and_then(Option::take) {
                // A restart can render between detaching a simulation and attaching its replacement.
                // Keep the last fixed pose rather than handing its graph body authority for a frame.
                let Some((content, Some(simulation))) = presentation else {
                    stats.characters += 1;
                    stats.held += 1;
                    continue;
                };
                let versions = match drawn {
                    FighterKind::Playable => {
                        content.character_kind().and_then(|kind| content.playable_versions(kind))
                    }
                    FighterKind::Enemy(_) => warrior_versions,
                };
                fixed.renderer.check_source(clips, versions);
                let ready = if let Some(impact) = impact.as_mut()
                    && impact.is_held(simulation)
                {
                    let ready = fixed.renderer.read_impact(&impact.samples[index]);
                    impact.presented[index] |= ready;
                    ready
                } else {
                    let ready = fixed.renderer.read_simulation(simulation, fixed.actor, alpha);
                    if ready
                        && let Some(impact) = impact.as_ref()
                        && let Some(release) = &impact.release
                        && release.valid(impact.actors.map(|actor| simulation.body_stamp(actor)))
                    {
                        fixed.renderer.release_impact(&impact.samples[index], &release.origins[index]);
                    }
                    ready
                };
                if ready {
                    stats.characters += 1;
                    let key = spring_key(index, drawn);
                    let renderer = &mut fixed.renderer;
                    let made = (false, SpringWork::default(), Duration::ZERO);
                    work.push(FighterJob::Fixed {
                        index,
                        renderer,
                        driver,
                        render,
                        figure,
                        rig,
                        view,
                        key,
                        made,
                    });
                    continue;
                }
                if simulation.tick() != 0 {
                    stats.characters += 1;
                    continue;
                }
                // The title and a freshly reset arena can draw before the first body step.
                // At tick zero the ordinary graph poses the idle fighters without advancing combat.
                driver.player.pose_mut().clear_body_presentation();
            }
            let gather = index == 0 && stick_released && driver.has_ik();
            driver.player.request_grounded_gather(gather);
            // A level past the nearest poses on a whole tick, the latest its clock has reached; the nearest
            // between ticks, where transforms draw.
            let at = if level.interval <= 1 { alpha } else { 1.0 };
            // After that, since it spends a cut and a landing, which wait for a frame the graph plays.
            let Some(mut input) = arena.graph_input(index, at) else { continue };
            // A timeline's character track plays its row in the combat slot over whatever the simulation
            // says (M3 Q3), on a clock that goes on through a cutscene that holds the simulation's.
            input.ticks += held_ticks;
            // The hits it took, on the same clock, for its moves' side variants and its impact (M6 A8):
            // presentation's alone, so they reach the player beside its input, never in it.
            driver.player.set_hits(arena.hits(index));
            // Only a fighter a role names has a track: `hero`, `foe`, or the first of a kind of enemy by its
            // name (M5 C5). A crowd's others play what the simulation says (the whole walk's ultimate among
            // three found this, M3 G1c).
            if let Some(combat) = cue.as_ref().and_then(timeline::staged_row) {
                input.combat = Some(combat);
            }
            stats.characters += 1;
            stats.thinned += u32::from(level.is_thinned());
            let place = arena.drawn(index, at);
            if let Some(ik) = driver.ik_mut() {
                // Feet and look rest past the tier's band for them, and come back over their fades.
                ik.set_resting(!level.ik);
                // A track's look key over who it's fighting (M5 C5).
                ik.set_look_target(cue.and_then(|cue| cue.look).or_else(|| arena.look_target(index, at)));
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
            let key = spring_key(index, drawn);
            let evaluation = GraphEvaluation::new(driver, render, figure, rig, input, place, view, key)
                .with_ragdoll(fall, ragdoll_quality);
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
                    stats.teleports += evaluation.driver.player.teleports();
                    stats.count_ragdoll(evaluation.ragdoll_work, evaluation.ragdoll_time);
                    // A fighter whose graph presentation plays, on a frame its pose judged a foot's markers, hears
                    // its plants from those (M6 A6), not from its moves' `step`: a move clip with no markers keeps
                    // its `step`, and so does a fixed body, whose graph isn't played. While a ragdoll holds the
                    // pose the graph isn't shown, so its last frame's mark is ignored.
                    if !evaluation.ragdoll_holds()
                        && evaluation.driver.player.judged_feet()
                        && let (Some(cues), Some(actor)) = (cues.as_mut(), arena.actor_of(index))
                    {
                        cues.foot(actor);
                    }
                    if evaluation.evaluated
                        && let Some(cues) = cues.as_mut()
                    {
                        // What its pose passed this frame (M6 A6): its footsteps, at its feet.
                        let (player, at) = (&evaluation.driver.player, evaluation.world_from_model());
                        cues.fire_contacts(player, at, arena.actor_of(index), arena.underfoot(), &mut rays);
                    }
                    // A stroke her pose passed (M6 A19), at her rendered root, for W5's rings.
                    if evaluation.evaluated && evaluation.driver.player.sent(crate::swim::SWIM_STROKE) {
                        arena.stroke(index, Vec3::from(evaluation.world_from_model().translation));
                    }
                    if evaluation.evaluated {
                        stats.evaluated += 1;
                        stats.joints += evaluation.driver.player.pose().joint_count() as u32;
                        stats.ik += u32::from(evaluation.driver.has_ik());
                        stats.limb_rays += evaluation.driver.ik().map_or(0, IkDriver::limb_rays);
                    }
                    // A fallen warrior's blade stays in its hand as the ragdoll lies.
                    if (evaluation.evaluated || evaluation.ragdoll_wrote)
                        && let Some(hand) = arena.blade_hand(index)
                    {
                        let hand = evaluation.driver.player.pose().model()[hand];
                        arena.hold_blade(index, Mat4::from(hand));
                    }
                    stats.count_springs(evaluation.spring_work, evaluation.spring_time);
                }
                FighterJob::Fixed { index, driver, made: (evaluated, springs, elapsed), .. } => {
                    if evaluated {
                        stats.evaluated += 1;
                        stats.joints += driver.player.pose().joint_count() as u32;
                        if index == 1
                            && let Some(hand) = arena.blade_hand(index)
                        {
                            let hand = driver.player.pose().model()[hand];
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
        stats.ragdolls_refused = slots.take_refused();
        stats.ragdolls_lost = slots.take_lost();
        stats.time = started.elapsed();
        scene.set_anim_stats(stats);
    }
}
