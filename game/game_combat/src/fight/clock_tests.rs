//! Every clock a frame reads, through a real fight (review WA-3): a frame `alpha` of the way between its
//! last two steps reads screen effects, particles, the hour and shown time as it reads a pose, each on its
//! own clock, so nothing leads the blow it accents. Each part is tested where it lives; this holds the
//! rule where it counts, from a recorded fight's hit to what the frame's packet says.

use std::path::PathBuf;

use sapphire_cues::CueTable;
use sapphire_gameplay::{ActorId, CueEvent, DialogueId, HitCue};
use sapphire_math::Vec2;
use sapphire_render::VfxFrame;
use sapphire_time::SimDuration;
use sapphire_vfx::{EffectLibrary as VfxLibrary, VfxBudget};
use sapphire_world::screen_effects::EffectLibrary;

use super::scene_tests::{GRAPH_CLIP, Staged, arena_stage, clip, fighting};
use super::*;
use crate::combat::CombatOption;
use crate::combat::{Combat, no_bindings};
use crate::cues::CueShow;

const TICK: f32 = 1.0 / TICK_HZ as f32;

/// A frame's reads between two steps, in the order frames come.
const ALPHAS: [f32; 3] = [0.25, 0.5, 1.0];

/// How fast the probes' particles fly, in metres a second, so where one is says how old it's drawn.
const FLIGHT: f32 = 2.0;

/// The world's probe, and the attacker's: told apart by colour.
const WORLD_COLOR: [f32; 3] = [1.0, 0.0, 0.0];
const ACTOR_COLOR: [f32; 3] = [0.0, 1.0, 0.0];

/// How many seconds the probe layers' ramps take from nothing to all they show, so what they show says
/// how old the frame draws them.
const RAMP: f32 = 60.0;

/// The most a read may differ from the rule, in seconds: a hundredth of a tick, which rounding is well
/// inside and a tick's lead is far outside.
const CLOSE: f32 = TICK * 0.01;

/// One long-lived particle that flies straight along +Y of its placement, in `color` whoever it's fired for.
fn probe_emitter(name: &str, color: [f32; 3]) -> String {
    let [r, g, b] = color;
    format!(
        "(name: \"{name}\", spawn: Burst(count: 1), lifetime: (50.0, 50.0), \
         tinted: false, motion: (speed: ({FLIGHT:?}, {FLIGHT:?})), size: [(0.0, 0.1)], color: [(0.0, ({r:?}, {g:?}, {b:?}))])"
    )
}

/// Two effects of a single particle: one on the world's clock, and one on the attacker's.
fn probe_effects() -> VfxLibrary {
    let (world, actor) = (probe_emitter("flies", WORLD_COLOR), probe_emitter("flies", ACTOR_COLOR));
    VfxLibrary::from_ron(&format!(
        "(type: \"sapphire::vfx::EffectLibrary\", version: 1, data: (effects: [\
         (name: \"world\", emitters: [{world}]), (name: \"actor\", emitters: [{actor}])]))"
    ))
    .expect("valid")
}

/// A preset whose layers ramp evenly for as long as any fight here runs: one on each of a layer's clocks.
fn probe_presets() -> EffectLibrary {
    EffectLibrary::from_ron(&format!(
        "(type: \"sapphire::world::EffectLibrary\", version: 1, data: (presets: [(name: \"probe\", layers: [\
         (radial_blur: (strength: 1.0), envelope: Keys([(0.0, 0.0), ({RAMP:?}, 1.0)])), \
         (inversion: (amount: 1.0), envelope: Keys([(0.0, 0.0), ({RAMP:?}, 1.0)]), clock: Real)])]))"
    ))
    .expect("valid")
}

/// Fires the probes on the cue `cue`, which has to carry a hit, at its target's feet: nothing else fires.
fn probe_table(cue: &str) -> CueTable {
    CueTable::from_ron(&format!(
        "(type: \"sapphire::cues::CueTable\", version: 1, data: (rows: [(cue: \"{cue}\", \
         effects: [(effect: \"world\", at: Feet), (effect: \"actor\", at: Feet, clock: Actor)], \
         screen: Some((preset: \"probe\", center: Preset)))]))"
    ))
    .expect("valid")
}

/// A recorded fight stepping beside an arena, as `Stage::step` runs them, the probes firing on `cue`.
struct Fight {
    scene: Staged,
    combat: Combat,
}

impl Fight {
    fn new(replay: &str, cue: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/replays")
            .join(format!("{replay}.sreplay"));
        Self::of(&CombatOption::Replay { path, to_end: true }, cue)
    }

    fn of(option: &CombatOption, cue: &str) -> Self {
        let combat = Combat::new(option).expect("it sets up");
        let (mut scene, _) = arena_stage(ArenaShot::Follow);
        let presets = probe_presets();
        let show = CueShow::with_table(probe_table(cue), probe_effects(), VfxBudget::DESKTOP_LOW, &presets)
            .expect("the table finds them");
        scene.show.cues = Some(show);
        scene.world_mut().insert_resource(presets);
        Self { scene, combat }
    }

    /// One fixed step, in the order the app and a capture run one.
    fn step(&mut self) {
        self.scene.step();
        self.combat.step(&mut no_bindings);
        self.scene.follow_simulation(self.combat.simulation(), self.combat.cast());
        self.scene.show_cues(self.combat.simulation());
        self.scene.end_cue_frame(TICK, TICK, 1.0, &mut ());
    }

    fn simulation(&self) -> &Simulation {
        self.combat.simulation()
    }

    /// The first of this step's cues named `cue`, with its hit.
    fn hit_cue(&self, cue: &str) -> Option<(CueEvent, HitCue)> {
        let name = sapphire_core::Name::new(cue);
        let event = self.simulation().cues().find(|event| event.cue == name)?;
        Some((event, event.about.hit_behind()?))
    }

    /// Steps up to the first hit of `cue`, with a frame on each step, as a fight has, so nothing a frame
    /// owes is left to the step before.
    fn run_to_first_hit(&mut self, cue: &str) -> (CueEvent, HitCue) {
        for _ in 0..2000 {
            self.step();
            if let Some(hit) = self.hit_cue(cue) {
                return hit;
            }
            let _ = self.scene.frame_packet(1.0, Some((64, 36)));
            self.scene.end_frame();
        }
        panic!("no {cue} within 2000 ticks");
    }

    /// Where the attacker's pose draws at `alpha`, in ticks on its own clock, by what its graph is given.
    fn pose_ticks(&mut self, attacker: ActorId, alpha: f32) -> f64 {
        let index = self.combat.cast().iter().position(|id| *id == attacker).expect("in the cast");
        let arena = self.scene.show.arena.as_mut().expect("an arena");
        arena.graph_input(index, alpha).expect("a fight is on").ticks
    }

    /// The simulation's world clock at `alpha`, in ticks.
    fn world_ticks(&self, alpha: f32) -> f64 {
        self.simulation().world().resource::<WorldClock>().0.presented_ticks(alpha)
    }

    /// One frame's packet at `alpha`, read as ages: see [`Drawn`].
    fn drawn(&mut self, point: Vec3, alpha: f32) -> Drawn {
        let packet = self.scene.frame_packet(alpha, Some((64, 36)));
        let effects = packet.post.effects;
        let drawn = Drawn {
            world_layer: effects.radial_blur.strength * RAMP,
            real_layer: effects.inversion.amount * RAMP,
            world_particle: age_of(&packet.vfx, WORLD_COLOR, point),
            actor_particle: age_of(&packet.vfx, ACTOR_COLOR, point),
            shown_seconds: packet.time_seconds,
        };
        self.scene.end_frame();
        drawn
    }
}

/// How old a frame draws things, in seconds of each one's own clock.
#[derive(Clone, Copy, Debug, Default)]
struct Drawn {
    world_layer: f32,
    real_layer: f32,
    world_particle: f32,
    actor_particle: f32,
    shown_seconds: f64,
}

/// How far the probe in `color` has flown from `point`, as a time.
fn age_of(frame: &VfxFrame, color: [f32; 3], point: Vec3) -> f32 {
    let color = Vec3::from(color);
    let sprite = frame.sprites.iter().find(|sprite| sprite.color == color).expect("the probe's particle");
    sprite.position.distance(point) / FLIGHT
}

fn close(read: f32, rule: f64, what: &str, frame: &str) {
    assert!(
        (f64::from(read) - rule).abs() < f64::from(CLOSE),
        "{what} reads {read} s, not {rule} s: {frame}"
    );
}

/// What happens to one hit from the step it lands on: which clocks stood still, or ran slow, and whether
/// every frame read every clock the way it reads the pose.
#[derive(Clone, Copy, Debug, Default)]
struct Watched {
    frames: u32,
    /// Steps on which the attacker's clock stood still while the world's ran on.
    attacker_frozen: u32,
    /// Steps on which the world's clock ran slower than the real one.
    world_slowed: u32,
}

/// From the frame of a hit on, every read at every alpha is the rule's, to a hundredth of a tick, until
/// the next hit or `steps` have gone. It's the frame's clock against the fighters' own: a layer or a
/// particle on the world's clock against that clock read at `alpha`, one on the attacker's against the
/// time its pose is drawn at, and a real layer against the steps gone by, each from the hit on, none
/// before it. What the hit starts reads from where it begins, whatever the frame's alpha.
fn watch(replay: &str, cue: &str, steps: u32) -> Watched {
    let mut fight = Fight::new(replay, cue);
    let (event, hit) = fight.run_to_first_hit(cue);
    let attacker = event.from.actor().expect("an actor's");
    // Where the probes start: at the feet of whoever it lands on, since a blow on a character's face draws off it.
    let started = fight.simulation().actor(hit.target).expect("in the fight").position;
    let tick = fight.simulation().tick();
    let (world_at_hit, pose_at_hit) = (fight.world_ticks(1.0), fight.pose_ticks(attacker, 1.0));
    let ticks_to_seconds = |ticks: f64| ticks.max(0.0) / f64::from(TICK_HZ);
    let mut watched = Watched::default();
    let mut last = Drawn::default();
    for step in 0..=steps {
        if step > 0 {
            fight.step();
            if fight.hit_cue(cue).is_some() {
                break;
            }
        }
        let world_delta = fight.simulation().world().resource::<WorldClock>().0.last_delta();
        let actor = fight.simulation().actor(attacker).expect("still there");
        watched.frames += 1;
        watched.attacker_frozen += u32::from(step > 0 && actor.clock_delta == SimDuration::ZERO);
        watched.world_slowed += u32::from(step > 0 && world_delta < SimDuration::from_ticks(1));
        for alpha in ALPHAS {
            let pose = fight.pose_ticks(attacker, alpha);
            let world = fight.world_ticks(alpha);
            let drawn = fight.drawn(started, alpha);
            let frame = format!(
                "{step} steps after tick {tick}, alpha {alpha}: world step {world_delta:?}, \
                 attacker's {:?}, pose {} ticks from the hit: {drawn:?}",
                actor.clock_delta,
                pose - pose_at_hit,
            );
            let real = f64::from(step) - f64::from(1.0 - alpha);
            close(drawn.world_layer, ticks_to_seconds(world - world_at_hit), "the world's layer", &frame);
            close(drawn.world_particle, ticks_to_seconds(world - world_at_hit), "the world's spark", &frame);
            close(drawn.real_layer, ticks_to_seconds(real), "the real layer", &frame);
            close(drawn.actor_particle, ticks_to_seconds(pose - pose_at_hit), "the attacker's spark", &frame);
            // The first frame shows them all at the same tick, the pose not past it.
            if step == 0 {
                assert_eq!(drawn.world_layer, 0.0, "{frame}");
                assert_eq!(drawn.real_layer, 0.0, "{frame}");
                assert_eq!(drawn.world_particle, 0.0, "{frame}");
                assert_eq!(drawn.actor_particle, 0.0, "{frame}");
                assert!(pose <= pose_at_hit, "{frame}");
            }
            // Frozen, the attacker's spark and pose hold there to the bit, at every alpha.
            if actor.clock_delta == SimDuration::ZERO {
                assert_eq!(pose, time_ticks(actor.clock_now), "{frame}");
                assert_eq!(drawn.actor_particle, last.actor_particle, "{frame}, after {last:?}");
            }
            // And nothing a frame shows steps back.
            assert!(drawn.world_layer >= last.world_layer, "{frame}, after {last:?}");
            assert!(drawn.world_particle >= last.world_particle - CLOSE, "{frame}, after {last:?}");
            assert!(drawn.actor_particle >= last.actor_particle - CLOSE, "{frame}, after {last:?}");
            assert!(drawn.shown_seconds >= last.shown_seconds, "{frame}, after {last:?}");
            last = drawn;
        }
    }
    watched
}

fn time_ticks(time: sapphire_time::SimTime) -> f64 {
    sapphire_stage::anim_graph::time_ticks(time)
}

/// A hit landing through a real fight (G3's `fight`): its first frame shows the effects and the pose at
/// one tick, its hitstop holds what's on the attacker's clock with the pose while the world's effects
/// burn on, and they go on together when it thaws.
#[test]
fn a_hit_shows_with_its_pose_and_stays_with_it_through_hitstop() {
    let watched = watch("fight", "hit_landed", 40);
    assert!(watched.attacker_frozen > 0, "the hit's hitstop is in the watch: {watched:?}");
    assert!(watched.attacker_frozen < watched.frames - 1, "and so is the thaw: {watched:?}");
}

/// The same through G4's slow motion (`dodge-counter`): a counter landing in a world slowed by the
/// perfect dodge that opened it, whose screen effect and world spark slow down together with the
/// simulation's own clock, though the screen effect is on the scene's.
#[test]
fn a_hit_shows_with_its_pose_and_stays_with_it_through_slow_motion() {
    let watched = watch("dodge-counter", "hit_counter", 40);
    assert!(watched.world_slowed > 0, "the slow motion is in the watch: {watched:?}");
    assert!(watched.attacker_frozen > 0, "and so is the hit's hitstop: {watched:?}");
}

/// Steps go on coming while a conversation holds the fight, so its frames' alphas go round as ever: each draws
/// the attacker and its spark where the latest step left them, not back and forth from the step before.
#[test]
fn a_fight_held_by_a_conversation_draws_on_its_latest_step() {
    let option = CombatOption::Fight { script: Some("fight-back".to_owned()), party: false };
    let mut fight = Fight::of(&option, "hit_landed");
    let (event, hit) = fight.run_to_first_hit("hit_landed");
    let attacker = event.from.actor().expect("an actor's");
    let started = fight.simulation().actor(hit.target).expect("hit").position;
    // On past the hitstop, to a step that moved them.
    for _ in 0..60 {
        fight.step();
        if fight.pose_ticks(attacker, 0.0) < fight.pose_ticks(attacker, 1.0) {
            break;
        }
    }
    let (pose, spark) = (fight.pose_ticks(attacker, 1.0), fight.drawn(started, 1.0).actor_particle);
    assert!(fight.pose_ticks(attacker, 0.25) < pose && fight.drawn(started, 0.25).actor_particle < spark);

    let greeting = sapphire_dialogue::DialogueDocument::from_ron(
        r#"(type:"sapphire::dialogue::DialogueDocument",version:2,
        data:(start:"ask",nodes:[
        (name:"ask",say:(speaker:"dialogue-guide-name",line:"dialogue-guide-ask"))
        ]))"#,
    );
    let greeting = greeting.unwrap().cook(&sapphire_dialogue::FlagRegistry::default(), |_| Ok(())).unwrap();
    let Fight { mut scene, combat } = fight;
    let mut held = super::Fight {
        combat: Some(combat),
        show: std::mem::take(&mut scene.show),
        dialogue: DialogueRunner::new(vec![Arc::new(greeting)]),
        ..super::Fight::default()
    };
    held.dialogue.open(DialogueId::from_raw(0), held.combat.as_mut().expect("on")).unwrap();
    assert!(held.holds_step());
    scene.show = held.show;
    let mut fight = Fight { scene, combat: held.combat.expect("on") };
    for alpha in [0.25, 0.75, 0.25] {
        let drawn_at = fight.scene.show.alpha_of_fighters(alpha);
        assert_eq!(fight.pose_ticks(attacker, drawn_at), pose, "the pose, alpha {alpha}");
        assert_eq!(fight.drawn(started, alpha).actor_particle, spark, "its spark, alpha {alpha}");
    }
}

/// Photo mode opens over a pause in a conversation or a cutscene too, so the feet and the head its camera keeps to
/// are where a frame draws the player, held on the latest step or not.
#[test]
fn the_players_feet_and_head_are_where_a_frame_draws_her() {
    let option = CombatOption::Fight { script: Some("fight-back".to_owned()), party: false };
    let mut fight = Fight::of(&option, "hit_landed");
    let feet = |fight: &Fight, alpha| fight.scene.show.player_feet(alpha).expect("feet");
    for _ in 0..600 {
        fight.step();
        if feet(&fight, 0.0).distance(feet(&fight, 1.0)) > 0.01 {
            break;
        }
    }
    let (before, latest) = (feet(&fight, 0.25), feet(&fight, 1.0));
    assert!(before.distance(latest) > 0.005, "she moved on the last step: {before} to {latest}");
    for held in [false, true] {
        if held {
            fight.scene.show.draw_latest();
        }
        let _ = fight.scene.frame_packet(0.25, Some((64, 36)));
        fight.scene.end_frame();
        let player = fight.scene.show.arena.as_ref().expect("an arena").entity(0);
        let drawn = fight.scene.world().get::<RenderTransform>(player).expect("drawn").0.w_axis.truncate();
        assert_eq!(drawn, if held { latest } else { before }, "held {held}");
        assert_eq!(feet(&fight, 0.25), drawn, "her feet, held {held}");
        let head = fight.scene.show.player_head(0.25).expect("a head");
        assert_eq!(head, drawn + Vec3::Y * PLAYER_EYES, "her head, held {held}");
    }
}

/// Shown time never steps back through a whole fight, in frames that come as a window's do, late in each
/// step and then early in the next: slow motion's first step used to take it back by most of a tick.
#[test]
fn shown_time_never_steps_back_through_a_fight() {
    let mut fight = Fight::new("dodge-counter", "hit_counter");
    fight.scene.time_of_day_mut().clock_mut().set_day_length(Some(240.0));
    let world_ticks = fight.simulation().world().resource::<WorldClock>().0.ticks();
    assert_eq!(world_ticks, 0);
    let (mut shown, mut hours) = (f64::MIN, 0.0_f32);
    let mut slowed = 0;
    for _ in 0..1000 {
        fight.step();
        let clock = &fight.scene.world().resource::<WorldClock>().0;
        slowed += u32::from(clock.last_delta() < SimDuration::from_ticks(1));
        for alpha in [0.0, 0.9] {
            let seconds = fight.scene.frame_packet(alpha, Some((64, 36))).time_seconds;
            let hour = fight.scene.time_of_day().frame().hours;
            fight.scene.end_frame();
            assert!(seconds >= shown, "alpha {alpha}: {seconds} after {shown}");
            assert!(hour >= hours, "alpha {alpha}: the hour {hour} after {hours}");
            (shown, hours) = (seconds, hour);
        }
    }
    assert!(slowed > 0, "the fight's slow motion reached the clock these read");
}

/// The simulation's clock and the scene's take the same steps through a fight's slow motion, and the
/// scene's own is left as it found it, whoever else slowed it.
#[test]
fn the_scenes_world_clock_keeps_with_a_fights_slow_motion() {
    let mut fight = Fight::new("dodge-counter", "hit_counter");
    let mut slowed = 0;
    for _ in 0..1000 {
        fight.step();
        let scene = fight.scene.world().resource::<WorldClock>().0.last_delta();
        let fought = fight.simulation().world().resource::<WorldClock>().0.last_delta();
        assert_eq!(scene, fought, "tick {}", fight.simulation().tick());
        slowed += u32::from(fought < SimDuration::from_ticks(1));
    }
    assert!(slowed > 0, "the fight slowed");
    assert!(
        fight.scene.show.slow_motion.iter().all(Option::is_none),
        "and it ended within the recording: {:?}",
        fight.scene.show.slow_motion
    );
    assert_eq!(fight.scene.world().resource::<WorldClock>().0.scales().len(), 0);

    // One the scene's own controls pushed isn't the fight's to take off.
    let mut fight = Fight::new("dodge-counter", "hit_counter");
    fight.scene.apply(sapphire_stage::scene::SceneActions {
        toggle_slow_motion: true,
        ..sapphire_stage::scene::SceneActions::default()
    });
    for _ in 0..1000 {
        fight.step();
    }
    assert_eq!(fight.scene.world().resource::<WorldClock>().0.scales().len(), 1);
}

/// A hit's shake is on the real clock, and starts from where it begins too: its view is the unshaken one
/// until what's drawn gets to the hit, however long the frame before took.
#[test]
fn a_hits_shake_starts_when_the_pose_gets_there() {
    let table = |shaking: bool| {
        let shake = if shaking { ", shake: Some((preset: \"hit_heavy\"))" } else { "" };
        CueTable::from_ron(&format!(
            "(type: \"sapphire::cues::CueTable\", version: 1, data: (rows: [(cue: \"hit_landed\"{shake})]))"
        ))
        .expect("valid")
    };
    // A frame a step, each halfway between that step and the one before, on the director's own view.
    let views = |shaking: bool| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/fight.sreplay");
        let mut combat =
            Combat::new(&CombatOption::Replay { path, to_end: true }).expect("a committed recording");
        let (mut scene, _) = arena_stage(ArenaShot::Director);
        let presets = EffectLibrary::default_effects();
        let show = CueShow::with_table(
            table(shaking),
            VfxLibrary::default_effects(),
            VfxBudget::DESKTOP_LOW,
            &presets,
        )
        .expect("the table finds it");
        scene.show.cues = Some(show);
        let mut views = Vec::new();
        let mut landed = None;
        for frame in 0..400 {
            scene.step();
            scene.drive_arena_camera(TICK, Vec2::ZERO, 0.0);
            combat.step(&mut no_bindings);
            scene.follow_simulation(combat.simulation(), combat.cast());
            scene.show_cues(combat.simulation());
            scene.end_cue_frame(TICK, TICK, 0.5, &mut ());
            let hit = combat.simulation().cues().any(|cue| cue.about.landed().is_some());
            if hit && landed.is_none() {
                landed = Some(frame);
            }
            let view = scene.frame_packet(0.5, Some((64, 36))).main_view().expect("a view").camera.view;
            views.push(view);
            scene.end_frame();
        }
        (views, landed.expect("the fight lands a hit"))
    };
    let (still, landed) = views(false);
    let (shaken, also) = views(true);
    assert_eq!(landed, also);
    assert_eq!(&still[..=landed], &shaken[..=landed], "up to and including the frame it lands on");
    assert_ne!(still[landed + 1], shaken[landed + 1], "and the frame the pose gets there it's begun");
}

/// A fight with a sword in hand, its graphs posing both fighters, playing the shipped effects from a table
/// that fires none: all the trails here are the blades' own.
fn armed(replay: &str, table: &ClipTable<'_>) -> (Staged, Combat) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/replays")
        .join(format!("{replay}.sreplay"));
    let combat = Combat::new(&CombatOption::Replay { path, to_end: true }).expect("a committed recording");
    let (mut scene, ..) = fighting(table);
    scene.spawn_blade(MeshHandle::from_raw(6), Mat4::IDENTITY);
    let presets = probe_presets();
    let cues = CueTable::from_ron(
        "(type: \"sapphire::cues::CueTable\", version: 1, data: (rows: [(cue: \"never\", \
         effects: [(effect: \"hit_spark\")])]))",
    )
    .expect("valid");
    let show = CueShow::with_table(cues, VfxLibrary::default_effects(), VfxBudget::DESKTOP_LOW, &presets)
        .expect("the table finds them");
    scene.show.cues = Some(show);
    scene.world_mut().insert_resource(presets);
    (scene, combat)
}

/// One fixed step of it, in the order the app and a capture run one.
fn armed_step(scene: &mut Staged, combat: &mut Combat) {
    scene.step();
    combat.step(&mut no_bindings);
    scene.follow_simulation(combat.simulation(), combat.cast());
    scene.show_cues(combat.simulation());
    scene.end_cue_frame(TICK, TICK, 1.0, &mut ());
}

/// Where the frame's packet has its ribbons end, and where the world draws each blade.
struct TrailFrame {
    heads: Vec<(Vec3, Vec3)>,
    blades: [Option<Mat4>; 2],
    points: Vec<sapphire_render::VfxRibbonPoint>,
}

fn trail_frame(scene: &mut Staged, table: &ClipTable<'_>, alpha: f32) -> TrailFrame {
    scene.animate_fighters(table, table, alpha);
    let packet = scene.frame_packet(alpha, Some((64, 36)));
    let points = packet.vfx.ribbon_points.clone();
    scene.end_frame();
    let heads = points.iter().filter(|point| point.ends).map(|point| (point.base, point.tip)).collect();
    let world = scene.world();
    let drawn = |entity| world.get::<RenderTransform>(entity).map(|transform| transform.0);
    let player = scene.show.blade.and_then(|held| drawn(held.entity));
    let enemy = scene.show.arena.as_ref().and_then(|arena| arena.blades().nth(1).flatten().and_then(drawn));
    TrailFrame { heads, blades: [player, enemy], points }
}

/// A trail leaves the sword as drawn: what a frame's packet ends a ribbon on is what the same packet draws
/// the blade at, base and tip, at every alpha between a fight's steps, through its hitstops. There, nothing
/// of the strip moves at any alpha. And a new fight forgets it.
#[test]
fn a_trail_leaves_the_sword_as_drawn_and_a_hitstop_holds_it() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = sapphire_anim::Clip::read(&bytes).expect("a valid clip");
    let clips = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut combat) = armed("arena-fight-won", &clips);
    let (mut drawn_on, mut began, mut held) = ([0; 2], [None; 2], 0);
    for _ in 0..combat.ticks_left().expect("a recording") {
        armed_step(&mut scene, &mut combat);
        let sim = combat.simulation();
        let frozen = combat
            .cast()
            .iter()
            .all(|id| sim.actor(*id).is_none_or(|actor| actor.clock_delta == SimDuration::ZERO));
        let before = frozen.then(|| trail_frame(&mut scene, &clips, 1.0).points);
        for alpha in ALPHAS {
            let frame = trail_frame(&mut scene, &clips, alpha);
            if let Some(before) = &before {
                assert_eq!(&frame.points, before, "alpha {alpha}");
                held += usize::from(!before.is_empty());
            }
            // A strip has two samples once the blade has moved from where its trail began. Until a frame
            // closes it, it ends where the blade's drawn, among any others still fading.
            let rails = [crate::trails::player_rails, crate::trails::warrior_rails];
            for place in 0..2 {
                let running = scene.show.cues.as_ref().expect("on").trail_runs_at(place);
                let Some(blade) = frame.blades[place].filter(|_| running) else {
                    began[place] = None;
                    continue;
                };
                let (base, tip) = rails[place](blade);
                let (_, began_tip) = *began[place].get_or_insert((base, tip));
                if began_tip.distance(tip) > 2e-3 {
                    // Its tip on the blade's, and its base somewhere down the blade: a trail is as wide as its
                    // effect says, anchored at the tip (M6 N15).
                    let head = frame.heads.iter().find(|(head_base, head_tip)| {
                        let along = base.distance(*head_base) + head_base.distance(tip);
                        head_tip.distance(tip) < 2e-3 && along - base.distance(tip) < 1e-4
                    });
                    assert!(
                        head.is_some(),
                        "alpha {alpha}, fighter {place}: {base} {tip} in {:?}",
                        frame.heads
                    );
                    drawn_on[place] += 1;
                }
            }
        }
    }
    assert!(drawn_on[0] > 20, "the sword's: {drawn_on:?}");
    assert!(drawn_on[1] > 10, "the warrior's: {drawn_on:?}");
    assert!(held > 0, "a hitstop with a strip showing");

    // Starting over: the tick goes back, the world's effects and what the trails hold go with it.
    let (mut scene, mut combat) = armed("arena-fight-won", &clips);
    while !scene.show.cues.as_ref().expect("on").trails_are_running() {
        armed_step(&mut scene, &mut combat);
        let _ = trail_frame(&mut scene, &clips, 1.0);
    }
    let (_, mut combat) = {
        drop(combat);
        armed("arena-fight-won", &clips)
    };
    scene.step();
    combat.step(&mut no_bindings);
    scene.follow_simulation(combat.simulation(), combat.cast());
    assert!(!scene.show.cues.as_ref().expect("on").trails_are_running(), "the last fight's trail has gone");
    assert!(trail_frame(&mut scene, &clips, 1.0).points.is_empty(), "and so has its strip");
}

#[test]
fn overlapping_dodge_and_cinematic_scales_keep_fractional_subticks() {
    use sapphire_gameplay::{SimConfig, TickActions};
    use sapphire_timeline::{Beat, BeatKind, TimelineSimulation};

    for (per_mille, ticks) in [(500, 61), (333, 61), (4, 61), (333, 30)] {
        let mut scene =
            Scene::with_character(MeshHandle::from_raw(0), [[-0.5, 0.0, -0.5], [0.5, 1.8, 0.5]], false);
        let mut show = FightShow::default();
        let mut simulation = Simulation::new(SimConfig::default());
        let id = simulation
            .add_timeline(TimelineSimulation {
                ticks,
                beats: vec![Beat { tick: 0, what: BeatKind::Scale { per_mille } }],
            })
            .expect("timeline");
        simulation.play_timeline(id).expect("started");
        simulation.request_slow_motion(200, 60);
        for _ in 0..64 {
            scene.step();
            simulation.step(&TickActions::NEUTRAL);
            show.follow_slow_motion(&mut scene, &simulation);
            let world = &simulation.world().resource::<WorldClock>().0;
            let shown = &scene.world().resource::<WorldClock>().0;
            assert_eq!(shown.effective_scale(), world.effective_scale());
            assert_eq!(shown.last_delta(), world.last_delta());
            assert_eq!(shown.now(), world.now());
        }
    }
}

#[test]
fn the_fights_scale_change_is_atomic_at_capacity() {
    let mut scene =
        Scene::with_character(MeshHandle::from_raw(0), [[-0.5, 0.0, -0.5], [0.5, 1.8, 0.5]], false);
    let mut show = FightShow::default();
    let mut simulation = Simulation::new(sapphire_gameplay::SimConfig::default());
    for _ in 1..ScaledClock::SCALE_CAPACITY {
        scene.world_clock_mut().0.push_scale(ScaleSource::Debug, 1000).expect("room");
    }
    simulation.world_clock_mut().0.push_scale(ScaleSource::Cinematic, 333).expect("room");
    show.follow_slow_motion(&mut scene, &simulation);
    let before = scene.world().resource::<WorldClock>().0.clone();
    assert_eq!(before.scales().len(), ScaledClock::SCALE_CAPACITY);
    simulation.world_clock_mut().0.push_scale(ScaleSource::PerfectDodge, 200).expect("room");
    show.follow_slow_motion(&mut scene, &simulation);
    assert_eq!(scene.world().resource::<WorldClock>().0, before);
}
