//! The traversal view (M6 A20, spec §5.22): what each fighter's traversal probes would find if it pressed jump on
//! the next tick, drawn through `sapphire_core::debug_draw` as the combat views are. `dev` builds alone have it: a
//! shipping build compiles none of this, and its `--debug-draw traversal` is refused.
//!
//! `--debug-draw traversal` turns it on, and so does the cvar `combat.view_traversal`, which the overlay's combat
//! panel lists. For each fighter on the field whose set names traversal moves (the heroine's today):
//!
//! - **On the ground, with no move running: the ledge probe** ([`traversal::probe_traced`]), each of its casts as
//!   it makes them, a ray grey where it went on and white to where it met scenery, the capsule's casts green with
//!   room and red without. **A ledge candidate** is a cross where the mantle's or the vault's warp would bring the
//!   root, labelled with its kind and height, when the set has a move for it (`mantle_for` past
//!   `HEIGHT_SLACK`, or a vault); a ledge it has none for, or a refusal past finding a face, is labelled why.
//! - **Off a face: the grab's ray** ([`traversal::grab_ray`]) from the hands along the facing, and **the attach
//!   point** a press would grab, with its normal, when it's climbable and within the approach. In the air, not
//!   gliding and past the coyote time, **the glide's opening ray** ([`traversal::glide_ray`]) down from the feet,
//!   green when nothing meets it (a press opens a glide) and red when the ground's that near.
//! - **The zone's grapple anchors** (M6 A18), always, each an orange ball, with an arrow toward the side it's
//!   grappled from if it has a cone. In the air past the coyote time, for a set with a grapple, **the grapple's
//!   rays** ([`traversal::grapple_ray`]) from the hands toward the anchors a press would try, nearest first
//!   ([`traversal::nearest_anchors`], at most [`traversal::GRAPPLE_RAYS`]): red to what's in the way of each
//!   hidden one, and green to the first in sight, with an orange cross at the hang the pull brings the feet to,
//!   where the press stops trying.
//! - **A press's precedence,** as the systems': a ledge a press would take forces its move, so over one nothing
//!   else is drawn; an attach point a press would grab wins over a grapple and a glide, so with one neither ray is
//!   drawn; and a grapple a press would start wins over a glide, so with one no glide ray is drawn.
//! - **On a face: the hold's ray** from the hands into it, as the controller's next tick casts it, and the attach
//!   point the hands hold. A corner's carry draws its path round its pivot instead, since all but a turn's last
//!   tick cast only their sweep (the last also casts the hold where it ends, and a settle); at the lip, the
//!   top-out's ledge probe. On a stopped clock, as in a hitstop, nothing is drawn, a climber's included: the
//!   controller casts nothing on a face then, and no top-out starts.
//!
//! # Reading, and when
//!
//! As the combat views do: at extract, from `&Simulation`'s public state, through the systems' own functions
//! (`sapphire_gameplay::traversal`'s "Drawing the probes"), so it shows what the next step would cast and can't move
//! a checksum. Its casts run on the simulation's world inside [`PhysicsWorld::uncounted_for_presentation`], so the
//! next step's `PhysicsStats` reads the same with it on or off; the replay test holds both. The rays and their
//! reaches are `traversal`'s own. What it repeats of the systems is their gating (who presses, when a probe runs),
//! the choice of a mantle by height and a press's precedence, which `traversal`'s module docs name with this view:
//! a change to any of them there changes this. Its clock gate reads the last step's delta, where the systems read
//! the next step's; they differ only on the step a clock stops or starts.
//!
//! # What it doesn't show
//!
//! A corner the hold would find on the next tick: those rays depend on where the stick takes the climber, which is
//! the next tick's input. The hold's ray and the corner's path drawn are the climber's as it stands.

use sapphire_core::cvar::Cvar;
use sapphire_core::debug_draw::{Shape as Draw, Style};
use sapphire_gameplay::traversal::{
    self, APPROACH_COS, Anchor, HEIGHT_SLACK, Ledge, LedgeKind, ProbeCast, Refused, climbable_face,
    hand_reach, hands, into_face, ledge_filter,
};
use sapphire_gameplay::{
    ActorView, ClimbHold, GroundMode, Lip, ResolvedProfile, SimZone, Simulation, TraversalMode, actor_body,
};
use sapphire_math::Vec3;
use sapphire_math::det;
use sapphire_physics::{PhysicsWorld, Pose};
use sapphire_time::SimDuration;

use crate::combat_views::{Canvas, Facade, body_shape};

/// The view's colours.
pub mod palette {
    use sapphire_core::debug_draw::Color;

    /// A ray's length past what it met, or all of one that met nothing.
    pub const RAY: Color = Color::rgb(150, 160, 180);
    /// A ray up to what it met.
    pub const MET: Color = Color::WHITE;
    /// A capsule's cast with room, and a glide's ray that meets nothing: what a press would do.
    pub const ROOM: Color = Color::GREEN;
    /// A capsule's cast without room, and a glide's ray that meets the ground too near.
    pub const NO_ROOM: Color = Color::RED;
    /// A ledge a press would mantle or vault, where the warp would bring the root.
    pub const LEDGE: Color = Color::YELLOW;
    /// Where the hands hold, or would grab.
    pub const ATTACH: Color = Color::MAGENTA;
    /// A corner's carry.
    pub const TURN: Color = Color::CYAN;
    /// A zone's grapple anchor, and the hang a grapple would pull to (M6 A18).
    pub const ANCHOR: Color = Color::ORANGE;
}

static TRAVERSAL: Cvar<bool> = Cvar::new(
    "combat.view_traversal",
    false,
    "The traversal view: ledge probes and candidates, climbing holds, grapple anchors and rays, and glide rays \
     (M6 A20, A18). Needs a fight: `--record` or `--replay`.",
);

/// The view's cvar, for the app's registry, beside [`crate::combat_views::CVARS`].
pub static CVARS: [&dyn sapphire_core::cvar::AnyCvar; 1] = [&TRAVERSAL];

/// Turns the view on, for `--debug-draw traversal`.
pub fn turn_on() {
    TRAVERSAL.set(true).expect("a boolean has no range");
}

/// Draws the view if it's on, from what `sim` shows of itself.
pub(crate) fn draw_current(sim: &Simulation) {
    if TRAVERSAL.get() {
        draw(sim, &mut Facade);
    }
}

/// Metres of the arrow along an attach point's normal, and of a ledge candidate's cross.
const MARK: f32 = 0.25;

/// Draws the view on `canvas`. Allocates nothing.
pub(crate) fn draw(sim: &Simulation, canvas: &mut impl Canvas) {
    let anchors = sim.zone().map_or(&[][..], SimZone::anchors);
    for anchor in anchors {
        let style = Style::new(palette::ANCHOR).on_top();
        canvas.shape(Draw::Sphere { center: anchor.position, radius: ANCHOR_BALL }, style);
        if let Some((heading, _)) = anchor.facing {
            canvas.shape(
                Draw::Arrow { from: anchor.position, to: anchor.position + heading * MARK * 2.0 },
                style,
            );
        }
    }
    sim.physics().uncounted_for_presentation(|world| {
        for actor in sim.actors().filter(|actor| !actor.off_field && !actor.fighter.is_defeated()) {
            fighter(sim, world, &actor, anchors, canvas);
        }
    });
}

/// Metres of an anchor's ball's radius.
const ANCHOR_BALL: f32 = 0.12;

/// One fighter's probes, if its set names traversal moves.
fn fighter(
    sim: &Simulation,
    world: &PhysicsWorld,
    actor: &ActorView,
    anchors: &[Anchor],
    canvas: &mut impl Canvas,
) {
    let Some(set) = actor.moves.set.and_then(|set| sim.move_library().current(set)) else { return };
    let Some(moves) = set.traversal() else { return };
    let Some(profile) = sim.movement_of(actor.id) else { return };
    let state = &actor.controller.state;
    let running = actor.moves.current.is_some() || actor.clock_delta == SimDuration::ZERO;
    let center = actor.position + profile.feet_to_center();
    let climbs = !moves.mantles.is_empty();
    // A spent stamina grabs no face and opens no glide until the feet stand on the ground again.
    let spent = profile.stamina().is_some_and(|stamina| state.stamina_spent >= stamina);
    // Whether the set has a move for a ledge the probe found: a mantle by its height, as the systems choose one.
    let takes = |ledge: &Ledge| {
        let at = match ledge.kind {
            LedgeKind::Mantle => moves.mantle_for(ledge.height - HEIGHT_SLACK),
            LedgeKind::Vault => moves.vault,
        };
        at.and_then(|at| set.move_at(at)).is_some()
    };
    // A stopped clock or a running move casts nothing next step: no probe, no grab, and on a face no hold or
    // top-out.
    if running {
        return;
    }
    if let Some(hold) = state.climb {
        held(world, actor, profile, &hold, center, &takes, canvas);
        return;
    }
    // A press's precedence, as the systems': a ledge it takes forces a move before anything grabs, a grab before
    // a grapple starts, and a grapple before a glide opens. A swimmer's press is the ledge's alone (M6 A19): a
    // climb out from where it floats.
    if state.mode == GroundMode::Grounded || state.traversal == TraversalMode::Swimming {
        let apex = moves.vault.and_then(|at| set.move_at(at)).map(traversal::vault_apex);
        if ledge(world, actor, profile, state.velocity, apex, &takes, canvas) {
            return;
        }
    }
    let free = matches!(state.traversal, TraversalMode::None | TraversalMode::Gliding);
    if !spent && climbs && free && grab(world, actor, profile, canvas) {
        return;
    }
    // A grapple asks no stamina.
    let aloft = state.mode == GroundMode::Airborne && state.coyote == SimDuration::ZERO;
    let grapples = moves.grapple.and_then(|at| set.move_at(at)).is_some();
    let hang = moves.grapple_hang;
    if aloft && grapples && free && grapple(world, actor, profile, anchors, hang, canvas) {
        return;
    }
    if !spent && aloft && state.traversal == TraversalMode::None {
        let (from, down, reach) = traversal::glide_ray(profile, actor.position);
        let ground = world.cast_ray(from, down, reach, &ledge_filter());
        let color = if ground.is_some() { palette::NO_ROOM } else { palette::ROOM };
        let to = ground.map_or(from + down * reach, |ground| ground.point);
        canvas.shape(Draw::Line { from, to }, Style::new(color).on_top());
    }
}

/// What a press would find from where `actor` stands: [`traversal::probe`]'s casts and its ledge, or why not.
/// Whether a press would take the ledge, which `takes` says of one the probe found.
fn ledge(
    world: &PhysicsWorld,
    actor: &ActorView,
    profile: &ResolvedProfile,
    velocity: Vec3,
    apex: Option<f32>,
    takes: &impl Fn(&Ledge) -> bool,
    canvas: &mut impl Canvas,
) -> bool {
    let body = actor_body(actor.id);
    let at = world.body_pose(body);
    let shape = world.body_shape(body);
    let mut casts = 0;
    let mut draw_cast = |cast: ProbeCast| match cast {
        ProbeCast::Ray { from, direction, reach, hit } => ray(from, from + direction * reach, hit, canvas),
        ProbeCast::Capsule { lift, direction, reach, clear } => {
            let (Some(at), Some(shape)) = (at, shape) else { return };
            let color = if clear { palette::ROOM } else { palette::NO_ROOM };
            let style = Style::new(color).on_top();
            let (from, to) = (at.position + lift, at.position + lift + direction * reach);
            canvas.shape(Draw::Line { from, to }, style);
            body_shape(shape, Pose::new(to, at.rotation), style, canvas);
        }
    };
    let found = traversal::probe_traced(
        world,
        body,
        actor.position,
        actor.yaw,
        velocity,
        profile,
        apex,
        &mut casts,
        &mut draw_cast,
    );
    let over = actor.position + Vec3::Y * (profile.authored().height + MARK);
    let refusal = Style::new(palette::NO_ROOM).on_top();
    match found {
        Ok(ledge) if takes(&ledge) => {
            let style = Style::new(palette::LEDGE).on_top();
            cross(ledge.target, style, canvas);
            let kind = match ledge.kind {
                LedgeKind::Mantle => "mantle",
                LedgeKind::Vault => "vault",
            };
            canvas.label(ledge.target + Vec3::Y * MARK, style, format_args!("{kind} {:.2} m", ledge.height));
            return true;
        }
        Ok(ledge) => {
            canvas.label(over, refusal, format_args!("no move for a {:.2} m ledge", ledge.height));
        }
        // Walking about meets no face nearly everywhere: only a refusal past one says anything.
        Err(Refused::NoFace) => {}
        Err(refused) => {
            let why = match refused {
                Refused::Approach => "too steep an approach",
                Refused::Height => "no top within the mantle's heights",
                Refused::NoRoom | Refused::NoFace => "no room",
            };
            canvas.label(over, refusal, format_args!("{why}"));
        }
    }
    false
}

/// The grab's ray from the hands along the facing, and the face a press would grab. Whether there's one.
fn grab(
    world: &PhysicsWorld,
    actor: &ActorView,
    profile: &ResolvedProfile,
    canvas: &mut impl Canvas,
) -> bool {
    let (from, forward, reach) = traversal::grab_ray(profile, actor.position, actor.yaw);
    let face = climbable_face(world, profile, from, forward, reach);
    ray(from, from + forward * reach, face.map(|face| face.point), canvas);
    let grabbed = face.filter(|face| forward.dot(into_face(face.normal)) >= APPROACH_COS);
    if let Some(face) = grabbed {
        attach(face.point, face.normal, canvas);
    }
    grabbed.is_some()
}

/// The grapple's rays from the hands toward the anchors a press would try, in its order, and the hang the first
/// in sight would pull to, `hang` under it. Whether a press would start it.
fn grapple(
    world: &PhysicsWorld,
    actor: &ActorView,
    profile: &ResolvedProfile,
    anchors: &[Anchor],
    hang: f32,
    canvas: &mut impl Canvas,
) -> bool {
    let hands = traversal::grapple_hands(profile, actor.position);
    let forward = det::direction_from_yaw(actor.yaw);
    for anchor in traversal::nearest_anchors(anchors, hands, forward).take(traversal::GRAPPLE_RAYS) {
        let (from, toward, length) = traversal::grapple_ray(hands, anchor);
        match world.cast_ray(from, toward, length, &ledge_filter()) {
            Some(hit) => {
                canvas.shape(Draw::Line { from, to: hit.point }, Style::new(palette::NO_ROOM).on_top());
            }
            None => {
                canvas.shape(Draw::Line { from, to: anchor.position }, Style::new(palette::ROOM).on_top());
                let style = Style::new(palette::ANCHOR).on_top();
                cross(anchor.hang(hang), style, canvas);
                canvas.label(anchor.hang(hang) + Vec3::Y * MARK, style, format_args!("grapple"));
                return true;
            }
        }
    }
    false
}

/// A climber's hold: the ray its next tick casts from the hands into the face and where they hold, or a corner's
/// carry, all of whose ticks but the last cast only their sweep; at the lip, a top-out's probe.
fn held(
    world: &PhysicsWorld,
    actor: &ActorView,
    profile: &ResolvedProfile,
    hold: &ClimbHold,
    center: Vec3,
    takes: &impl Fn(&Ledge) -> bool,
    canvas: &mut impl Canvas,
) {
    if let Some(turn) = hold.turn {
        let style = Style::new(palette::TURN).on_top();
        match turn.pivot {
            Some(pivot) => {
                canvas.shape(Draw::Line { from: turn.start, to: pivot }, style);
                canvas.shape(Draw::Line { from: pivot, to: turn.end }, style);
            }
            None => canvas.shape(Draw::Line { from: turn.start, to: turn.end }, style),
        }
        canvas.shape(Draw::Arrow { from: turn.end, to: turn.end + turn.onto * MARK }, style);
        return;
    }
    let from = hands(profile, center);
    let into = into_face(hold.normal);
    let reach = hand_reach(profile);
    let face = climbable_face(world, profile, from, into, reach);
    ray(from, from + into * reach, face.map(|face| face.point), canvas);
    if let Some(face) = face.filter(|face| face.normal.dot(hold.normal) >= APPROACH_COS) {
        attach(face.point, face.normal, canvas);
    }
    if hold.lip == Lip::Reached {
        // At the lip a top-out probes from where it hangs, standing still and with no vault.
        ledge(world, actor, profile, Vec3::ZERO, None, takes, canvas);
    }
}

/// A ray from `from` to `to`, white to what it met and grey past it.
fn ray(from: Vec3, to: Vec3, hit: Option<Vec3>, canvas: &mut impl Canvas) {
    match hit {
        Some(at) => {
            canvas.shape(Draw::Line { from, to: at }, Style::new(palette::MET).on_top());
            canvas.shape(Draw::Line { from: at, to }, Style::new(palette::RAY).on_top());
        }
        None => canvas.shape(Draw::Line { from, to }, Style::new(palette::RAY).on_top()),
    }
}

/// Where hands hold a face, with its normal.
fn attach(at: Vec3, normal: Vec3, canvas: &mut impl Canvas) {
    let style = Style::new(palette::ATTACH).on_top();
    canvas.shape(Draw::Sphere { center: at, radius: 0.05 }, style);
    canvas.shape(Draw::Arrow { from: at, to: at + normal * MARK }, style);
}

/// A cross over the ground at `at`.
fn cross(at: Vec3, style: Style, canvas: &mut impl Canvas) {
    for side in [Vec3::X, Vec3::Z] {
        canvas.shape(Draw::Line { from: at - side * MARK, to: at + side * MARK }, style);
    }
}

#[cfg(test)]
mod tests {
    use std::fmt;
    use std::fs;
    use std::path::{Path, PathBuf};

    use sapphire_core::alloc::{self, PER_THREAD_COUNTS};
    use sapphire_core::debug_draw::{Color, LabelText};
    use sapphire_gameplay::replay::{
        ARCHITECTURE, ChecksumFile, Player, Replay, Scenario, checksums_file_name,
    };
    use sapphire_script::scenarios::ALL;

    use super::*;

    /// What the view drew: each shape's colour, and the labels' text.
    #[derive(Default)]
    struct Sketch {
        shapes: Vec<(Draw, Color)>,
        labels: Vec<String>,
    }

    impl Canvas for Sketch {
        fn shape(&mut self, shape: Draw, style: Style) {
            self.shapes.push((shape, style.color));
        }

        fn label(&mut self, _at: Vec3, _style: Style, text: fmt::Arguments<'_>) {
            self.labels.push(text.to_string());
        }
    }

    impl Sketch {
        fn count(&self, color: Color) -> usize {
            self.shapes.iter().filter(|(_, drawn)| *drawn == color).count()
        }
    }

    fn replays() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays")
    }

    /// The course's replays, one a station, A19's swim the last.
    const COURSE_REPLAYS: [&str; 6] =
        ["course-walk", "course-mantle", "course-climb", "course-glide", "course-grapple", "course-swim"];

    fn player(name: &str) -> Player {
        let bytes = fs::read(replays().join(format!("{name}.sreplay"))).expect("committed");
        // The course is a zone code builds, as the replay runner holds it.
        let scenarios: Vec<Scenario> = ALL
            .iter()
            .map(|scenario| Scenario { zones: sapphire_synthetic_zone::ZONES, ..*scenario })
            .collect();
        Player::new(Replay::decode(&bytes).expect("reads"), &scenarios).expect("starts")
    }

    /// The property, as the combat views': the view looks at every tick of the course's replays, which mantle, vault,
    /// climb round both corners, top out, glide, grapple and swim, and every checksum comes out as it does with it
    /// off, and as the suite recorded where this architecture has one; so does every step's `PhysicsStats`, which
    /// its casts don't reach. And over them it draws each thing it says it does.
    #[test]
    #[ignore = "runs with CI's dev tests, which take --ignored"]
    fn the_view_on_changes_no_checksum_or_physics_count_of_the_course_replays() {
        let text = fs::read_to_string(replays().join(checksums_file_name(ARCHITECTURE))).ok();
        let recorded = text.map(|text| ChecksumFile::parse(&text).expect("reads"));
        let mut drawn = Sketch::default();
        for name in COURSE_REPLAYS {
            let mut on = player(name);
            let mut off = player(name);
            while on.step() {
                assert!(off.step());
                draw(on.simulation(), &mut drawn);
                assert_eq!(on.simulation().stats().physics, off.simulation().stats().physics, "{name}");
            }
            let (on, off) = (on.finish(), off.finish());
            assert_eq!(on.trail, off.trail, "{name}");
            if let Some(recorded) = recorded.as_ref().and_then(|file| file.get(name)) {
                assert_eq!(recorded.first_difference(&on.trail), None, "{name}");
            }
        }
        for (color, what) in [
            (palette::MET, "a ray meeting scenery"),
            (palette::RAY, "a ray going on"),
            (palette::ROOM, "room for the capsule, and a glide's ray meeting nothing"),
            (palette::NO_ROOM, "a glide's ray meeting the ground"),
            (palette::LEDGE, "a ledge candidate"),
            (palette::ATTACH, "an attach point"),
            (palette::TURN, "a corner's carry"),
            (palette::ANCHOR, "a grapple's anchor and hang"),
        ] {
            assert!(drawn.count(color) > 0, "nothing drew {what}");
        }
        for kind in ["mantle", "vault", "grapple"] {
            assert!(drawn.labels.iter().any(|label| label.starts_with(kind)), "no {kind} labelled");
        }
    }

    /// Each tick, each fighter's drawing apart, over the five course replays: a press's precedence and a carry hold
    /// as the systems' do. Off a face, a ledge a press would take comes with no attach point and no glide ray (the
    /// only line drawn from the feet), an attach point with no glide ray and no grapple, and a grapple a press
    /// would start (its hang's cross) with no glide ray; a carry draws no ray (its path alone);
    /// a stopped clock draws nothing. And a glide ray meeting nothing and a grapple are drawn somewhere, so the
    /// checks aren't empty. Each rule's breaches are counted, so a run with the precedence's code removed names every rule it
    /// breaks: with the grab's and the carry's returns removed, an attach point came with a glide ray on 21 ticks and
    /// a carry with a ray on 37. The courses never stand a ledge a press would take beside a climbable face or a
    /// fall, and stop no clock (they hold no fight), so those rules hold there with nothing to break them.
    #[test]
    #[ignore = "runs with CI's dev tests, which take --ignored"]
    fn each_tick_draws_a_press_in_its_precedence_and_a_carry_without_its_hold() {
        #[derive(Debug, Default, PartialEq)]
        struct Breaches {
            ledge_with_attach: u32,
            ledge_with_glide: u32,
            attach_with_glide: u32,
            attach_with_grapple: u32,
            grapple_with_glide: u32,
            carry_with_ray: u32,
            stopped_with_any: u32,
        }
        let mut breaches = Breaches::default();
        let (mut open_glides, mut carries, mut taken, mut attaches, mut grapples) = (0, 0, 0, 0, 0);
        for name in COURSE_REPLAYS {
            let mut player = player(name);
            while player.step() {
                let sim = player.simulation();
                let anchors = sim.zone().map_or(&[][..], SimZone::anchors);
                sim.physics().uncounted_for_presentation(|world| {
                    for actor in sim.actors().filter(|actor| !actor.off_field && !actor.fighter.is_defeated())
                    {
                        let mut sketch = Sketch::default();
                        fighter(sim, world, &actor, anchors, &mut sketch);
                        let state = &actor.controller.state;
                        let glide = |color: Color| {
                            sketch.shapes.iter().any(|(shape, drawn)| {
                                matches!(shape, Draw::Line { from, .. } if *from == actor.position)
                                    && *drawn == color
                            })
                        };
                        let glide_ray = glide(palette::ROOM) || glide(palette::NO_ROOM);
                        open_glides += u32::from(glide(palette::ROOM));
                        if actor.clock_delta == SimDuration::ZERO {
                            breaches.stopped_with_any += u32::from(!sketch.shapes.is_empty());
                        }
                        match state.climb {
                            Some(hold) if hold.turn.is_some() => {
                                carries += 1;
                                let rays = sketch.count(palette::MET) + sketch.count(palette::RAY);
                                breaches.carry_with_ray += u32::from(rays > 0);
                            }
                            Some(_) => {}
                            None => {
                                let (ledge, attach) =
                                    (sketch.count(palette::LEDGE) > 0, sketch.count(palette::ATTACH) > 0);
                                // The hang's cross: two lines of the anchor's colour (its ball is a sphere).
                                let grapple = sketch.shapes.iter().any(|(shape, drawn)| {
                                    matches!(shape, Draw::Line { .. }) && *drawn == palette::ANCHOR
                                });
                                taken += u32::from(ledge);
                                attaches += u32::from(attach);
                                grapples += u32::from(grapple);
                                breaches.ledge_with_attach += u32::from(ledge && attach);
                                breaches.ledge_with_glide += u32::from(ledge && glide_ray);
                                breaches.attach_with_glide += u32::from(attach && glide_ray);
                                breaches.attach_with_grapple += u32::from(attach && grapple);
                                breaches.grapple_with_glide += u32::from(grapple && glide_ray);
                            }
                        }
                    }
                });
            }
        }
        assert_eq!(breaches, Breaches::default());
        assert!(
            open_glides > 0 && carries > 0 && taken > 0 && attaches > 0 && grapples > 0,
            "{open_glides} open glide rays, {carries} carries, {taken} ledges taken, {attaches} attach points, \
             {grapples} grapples"
        );
    }

    /// The whole of what a frame's view does but the facade's write, which `sapphire_core` holds to the same, over
    /// every tick of the five course replays: ledges, holds, corners, grabs, grapples and glides.
    #[test]
    #[ignore = "runs with CI's dev tests, which take --ignored"]
    fn drawing_allocates_nothing() {
        #[derive(Default)]
        struct Counted {
            shapes: u32,
            labels: u32,
        }
        impl Canvas for Counted {
            fn shape(&mut self, _shape: Draw, _style: Style) {
                self.shapes += 1;
            }
            fn label(&mut self, _at: Vec3, _style: Style, text: fmt::Arguments<'_>) {
                self.labels += u32::from(!LabelText::format(text).as_str().is_empty());
            }
        }
        assert!(alloc::is_installed());
        let mut counted = Counted::default();
        let mut allocations = 0;
        for name in COURSE_REPLAYS {
            let mut player = player(name);
            while player.step() {
                let sim = player.simulation();
                let ((), counts) = alloc::count_in_scope(|| draw(sim, &mut counted));
                allocations += counts.allocations;
            }
        }
        assert!(counted.shapes > 1_000 && counted.labels > 10, "{} {}", counted.shapes, counted.labels);
        if PER_THREAD_COUNTS {
            assert_eq!(allocations, 0);
        }
    }
}
