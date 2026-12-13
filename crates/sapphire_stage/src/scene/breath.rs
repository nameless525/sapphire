//! Breath in the cold (M6 Y7): a small puff at each character's mouth, among the world's own effects
//! ([`WorldEffects::spawn`], counted against the world's budget like any of its effects), while the frame's
//! temperature is `Cold` (a faint one, [`BREATH_FAINT`]) or `Freezing` (full, [`BREATH`]). Presentation only:
//! nothing here reads or moves the simulation, and the puffs draw from the world's own random streams, never the
//! simulation's, so a replay is the same bytes with it on or off.
//!
//! - **Who breathes:** the characters whose heads stand within [`REACH`] of the camera, the nearest first, at most
//!   the tier's [`breathers`] (6, 6, 4 and 2 up the tiers from Mobile-Low): spec §3.3's "Particles, world" row
//!   pays for them, and a crowd past the camera's few nearest goes unseen at a puff's size anyway. A character
//!   standing as [`Breathless`](super::Breathless) (a kind whose look says it doesn't breathe, M6 Y9) never does,
//!   and takes no slot.
//! - **When:** each on a breathing period of its own on the world's clock, its first breath staggered by its
//!   entity so a party doesn't breathe as one: [`CALM`] seconds a breath at rest, falling toward [`EXERTED`] at
//!   once when its root has moved faster than [`EXERTING_SPEED`] over the last [`WINDOW`] (read every frame, from
//!   a few samples of where it was, on its own clock) and easing back over [`RECOVERY`]. That is every shipped
//!   dodge and backstep, a perfect dodge's in its slow motion too, the heaviest knockbacks, a running jump, a slide
//!   or a fall, and never a run: no shipped kind runs that fast. The root is its transform's translation, which
//!   carries root motion and none of a stride's swing; a frame whose step is a cut or a snap (past [`LEAP`] or
//!   [`SNAP_SPEED`]), or whose clock went back, starts the reading again rather than counting, and a clock that
//!   stood still reads nothing. The stage can't read a move's intent here, only its speed,
//!   which is what a gasp follows.
//! - **Where:** the middle of its head (its figure's, which follows the skeleton) [`MOUTH`] forward and down, the
//!   effect turned to the head's facing so a puff leaves along the face's forward.
//! - **What it costs:** one effect a breath, at most the breathers' puffs in flight (a puff lives under two
//!   seconds and a breath takes 1.5 s or more, so about one each), none past the world's cap on effects, which
//!   the world counts dropped.
//!
//! A character the frame doesn't list within reach is forgotten. Allocates only as more characters breathe than
//! ever before.

use std::collections::HashMap;

use sapphire_ecs::bevy_ecs::entity::Entity;
use sapphire_math::{Mat3, Quat, Vec3};
use sapphire_render::quality::TierId;
use sapphire_vfx::{EffectHandle, Placement};
use sapphire_world::effects::WorldEffects;
use sapphire_world::weather::Temperature;

/// The world library's breath in freezing air, and the faint one in the cold: N11's `cold_breath`'s look, one breath a
/// play.
pub(crate) const BREATH: &str = "breath";
pub(crate) const BREATH_FAINT: &str = "breath_faint";
/// How near the camera a character's head breathes, in meters.
pub(crate) const REACH: f32 = 12.0;
/// Seconds a breath at rest, and at the most exerted.
pub(crate) const CALM: f64 = 3.6;
pub(crate) const EXERTED: f64 = 1.5;
/// Meters a second its root moves, over at least the last [`WINDOW`] (to a sample's spacing or a frame more),
/// past which it breathes as exerted. A run's 6.5 at the most (the lancer's; the hero's 3.6, a zone walk's 6) stays
/// a meter a second under it; at any phase, every shipped dodge reads 10.2 or more and the lancer's backstep 7.88
/// or more from 20 to 144 frames a second (11.5 and 8.8 from 30).
pub(crate) const EXERTING_SPEED: f32 = 7.5;
/// Seconds its root's speed is read over, so one frame's jitter can't exert it.
pub(crate) const WINDOW: f64 = 0.15;
/// How many samples of its root it keeps, at most one each [`SPACING`]: enough that one is always [`WINDOW`] old.
const SAMPLES: usize = 12;
const SPACING: f64 = WINDOW / 8.0;
/// Meters a second past which one frame's step is a cut or a snap, not a move: no dodge is that fast.
const SNAP_SPEED: f32 = 25.0;
/// Seconds for exertion to ease 63% of the way back to calm.
pub(crate) const RECOVERY: f64 = 8.0;
/// Meters its root moves in one frame past which the move is a cut or a teleport, at any frame's length.
const LEAP: f32 = 2.0;
/// Where the mouth is from the middle of the head, in meters: forward along its face, and down.
pub(crate) const MOUTH: (f32, f32) = (0.11, 0.06);

/// How many characters breathe at once on `tier`, the nearest the camera.
#[must_use]
pub fn breathers(tier: TierId) -> usize {
    match tier {
        TierId::DesktopHigh | TierId::DesktopLow => 6,
        TierId::MobileHigh => 4,
        TierId::MobileLow => 2,
    }
}

/// What the breath did as of the last frame (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BreathStats {
    /// Characters breathing: within reach in the cold, at most the tier's.
    pub breathing: u32,
    /// Puffs playing among the world's effects.
    pub puffs: u32,
}

/// One character's breathing: how far through its breath it is (0 to 1), how exerted (0 to 1), where its root
/// was last frame and lately on its own clock, and the frame it was listed in.
#[derive(Clone, Copy, Debug)]
struct Breather {
    phase: f64,
    exertion: f64,
    root: Vec3,
    /// Its own clock's reading, in seconds, when it was last listed.
    at: f64,
    trail: Trail,
    frame: u64,
}

/// Where a character's root was lately: a ring of `(seconds, root)` samples, one at most each [`SPACING`], the
/// newest at `next - 1`. Fixed in size, so reading a speed allocates nothing.
#[derive(Clone, Copy, Debug)]
struct Trail {
    at: [(f64, Vec3); SAMPLES],
    len: usize,
    next: usize,
}

impl Trail {
    /// Starts at `root` at `seconds`, forgetting what came before.
    fn from(seconds: f64, root: Vec3) -> Self {
        Self { at: [(seconds, root); SAMPLES], len: 1, next: 1 }
    }

    /// Keeps `root` at `seconds` if the newest sample is [`SPACING`] old.
    fn keep(&mut self, seconds: f64, root: Vec3) {
        if seconds - self.at[(self.next + SAMPLES - 1) % SAMPLES].0 >= SPACING {
            self.at[self.next] = (seconds, root);
            self.next = (self.next + 1) % SAMPLES;
            self.len = (self.len + 1).min(SAMPLES);
        }
    }

    /// Meters a second from the newest sample at least [`WINDOW`] before `seconds` to `root` now, if one is that
    /// old.
    fn speed(&self, seconds: f64, root: Vec3) -> Option<f32> {
        (1..=self.len)
            .map(|back| self.at[(self.next + SAMPLES - back) % SAMPLES])
            .find(|&(at, _)| seconds - at >= WINDOW)
            .map(|(at, from)| root.distance(from) / (seconds - at) as f32)
    }
}

/// A character listed within reach this frame: how far its head stands from the camera, where its puff leaves
/// from, and whether a breath ends this frame.
#[derive(Clone, Copy, Debug)]
struct Near {
    entity: Entity,
    distance: f32,
    mouth: Placement,
    due: bool,
}

/// Every breathing character's period and the puffs in flight. See the [module docs](self).
#[derive(Default)]
pub(super) struct Breathing {
    breathers: HashMap<Entity, Breather>,
    near: Vec<Near>,
    puffs: Vec<EffectHandle>,
    /// The frame being stepped, its time on the world's clock and the time since the last one, in seconds.
    frame: u64,
    seconds: f64,
    elapsed: f64,
    stats: BreathStats,
}

impl Breathing {
    /// Forgets every character (warm air, or the cold characters or the world's effects off). Their puffs play
    /// out.
    pub(super) fn clear(&mut self) {
        self.breathers.clear();
        self.near.clear();
        self.puffs.clear();
        self.stats = BreathStats::default();
    }

    /// Starts a frame at `seconds` on the world's clock, as the soaking does.
    pub(super) fn begin(&mut self, seconds: f64) {
        self.elapsed = if self.frame == 0 { 0.0 } else { (seconds - self.seconds).max(0.0) };
        self.seconds = seconds;
        self.frame += 1;
        self.near.clear();
    }

    /// Lists `entity`'s character this frame, the middle of its head at `head` facing `forward` with its crown
    /// toward `up`, its root (its transform's translation) at `root` as its own clock reads `clock` seconds (the
    /// world's with none), the camera at `camera`: none past [`REACH`]. Steps its breath by the frame's time, and
    /// reads its root's speed on its own clock, so a dodge in a perfect dodge's slow motion, which runs the dodger
    /// at its own speed against the world's slowed clock, reads as fast as it moves.
    pub(super) fn list(
        &mut self,
        entity: Entity,
        (head, forward, up): (Vec3, Vec3, Vec3),
        (root, clock): (Vec3, Option<f64>),
        camera: Vec3,
    ) {
        let distance = head.distance(camera);
        if distance.is_nan() || distance > REACH {
            return;
        }
        let Some(facing) = facing(forward, up) else { return };
        let (frame, elapsed) = (self.frame, self.elapsed);
        let at = clock.unwrap_or(self.seconds);
        let breather = self.breathers.entry(entity).or_insert_with(|| Breather {
            phase: stagger(entity),
            exertion: 0.0,
            root,
            at,
            trail: Trail::from(at, root),
            frame,
        });
        let mut due = false;
        if breather.frame != frame {
            breather.exertion *= (-elapsed / RECOVERY).exp();
            let (moved_for, step) = (at - breather.at, root.distance(breather.root));
            if moved_for < 0.0
                || step > LEAP
                || (step > 0.0 && f64::from(step) > f64::from(SNAP_SPEED) * moved_for)
            {
                // Its clock went back, or a cut or a snap: its speed is read afresh from here.
                breather.trail = Trail::from(at, root);
            } else if moved_for > 0.0 {
                if breather.trail.speed(at, root).is_some_and(|speed| speed > EXERTING_SPEED) {
                    breather.exertion = 1.0;
                }
                breather.trail.keep(at, root);
            }
        }
        if breather.frame != frame && elapsed > 0.0 {
            let period = CALM + (EXERTED - CALM) * breather.exertion;
            breather.phase += elapsed / period;
            if breather.phase >= 1.0 {
                breather.phase = breather.phase.fract();
                due = true;
            }
        }
        breather.root = root;
        breather.at = at;
        breather.frame = frame;
        let forward = facing * Vec3::Z;
        let down = facing * Vec3::NEG_Y;
        let mouth = Placement::turned(head + forward * MOUTH.0 + down * MOUTH.1, facing);
        self.near.push(Near { entity, distance, mouth, due });
    }

    /// Ends the frame at `temperature` (none with no weather): the `most` nearest listed breathe, each whose
    /// breath ended puffing in `effects`; characters not listed are forgotten. Allocates nothing once its lists
    /// have held as many.
    pub(super) fn end(&mut self, effects: &mut WorldEffects, temperature: Option<Temperature>, most: usize) {
        let frame = self.frame;
        self.breathers.retain(|_, breather| breather.frame == frame);
        self.puffs.retain(|&puff| effects.is_playing(puff));
        let preset = match temperature {
            Some(Temperature::Freezing) => Some(BREATH),
            Some(Temperature::Cold) => Some(BREATH_FAINT),
            Some(Temperature::Warm | Temperature::Mild) | None => None,
        };
        let mut breathing = 0;
        if let Some(preset) = preset {
            self.near.sort_unstable_by(|a, b| {
                a.distance.total_cmp(&b.distance).then(a.entity.to_bits().cmp(&b.entity.to_bits()))
            });
            let near = &self.near[..self.near.len().min(most)];
            breathing = near.len();
            if near.iter().any(|near| near.due)
                && let Some(effect) = effects.find(preset)
            {
                for near in near.iter().filter(|near| near.due) {
                    // A world full of effects counts the puff dropped (`WorldEffectStats::vfx`).
                    if let Some(puff) = effects.spawn(effect, near.mouth) {
                        self.puffs.push(puff);
                    }
                }
            }
        }
        self.stats = BreathStats {
            breathing: u32::try_from(breathing).unwrap_or(u32::MAX),
            puffs: u32::try_from(self.puffs.len()).unwrap_or(u32::MAX),
        };
    }

    /// What it did as of the last frame.
    pub(super) fn stats(&self) -> BreathStats {
        self.stats
    }
}

/// The turn taking +Z to `forward` and +Y as near `up` as it can be: none for a facing with no direction.
fn facing(forward: Vec3, up: Vec3) -> Option<Quat> {
    let forward = forward.try_normalize()?;
    let right = up.cross(forward).try_normalize()?;
    let up = forward.cross(right);
    Some(Quat::from_mat3(&Mat3::from_cols(right, up, forward)).normalize())
}

/// Where `entity`'s first breath starts in its period, 0 to 1: its index by the golden ratio, so a party listed
/// together breathes apart, and the same entity always the same.
fn stagger(entity: Entity) -> f64 {
    (f64::from(entity.index_u32()) * 0.618_033_988_749_895).fract()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use sapphire_moves::{Button, MoveSetDocument};
    use sapphire_vfx::{EffectLibrary, VfxBudget};

    use super::*;

    fn entity(index: u32) -> Entity {
        Entity::from_raw_u32(index).expect("an index")
    }

    fn world(budget: VfxBudget) -> WorldEffects {
        WorldEffects::new(EffectLibrary::default_effects(), budget)
    }

    /// `characters` (entity index, head's distance down +Z from the camera at the origin) standing still through
    /// `frames` frames of `step` seconds at `temperature`, `most` breathing: the stats each frame.
    fn breathe(
        effects: &mut WorldEffects,
        characters: &[(u32, f32)],
        temperature: Option<Temperature>,
        most: usize,
        (frames, step): (u32, f64),
    ) -> Vec<BreathStats> {
        let mut breathing = Breathing::default();
        let mut stats = Vec::new();
        for frame in 0..frames {
            breathing.begin(f64::from(frame) * step);
            for &(index, distance) in characters {
                let head = Vec3::new(0.0, 0.0, distance);
                breathing.list(
                    entity(index),
                    (head, Vec3::NEG_Z, Vec3::Y),
                    (head - Vec3::Y * 1.6, None),
                    Vec3::ZERO,
                );
            }
            breathing.end(effects, temperature, most);
            effects.step(step as f32);
            stats.push(breathing.stats());
        }
        stats
    }

    #[test]
    fn the_shipped_library_has_both_breaths() {
        let effects = world(VfxBudget::WORLD_DESKTOP_HIGH);
        assert!(effects.find(BREATH).is_some() && effects.find(BREATH_FAINT).is_some());
    }

    #[test]
    fn only_the_cold_breathes_and_only_within_reach() {
        let characters = [(1, 2.0), (2, REACH - 0.5), (3, REACH + 0.5), (4, 40.0)];
        for temperature in [None, Some(Temperature::Warm), Some(Temperature::Mild)] {
            let mut effects = world(VfxBudget::WORLD_DESKTOP_HIGH);
            let stats = breathe(&mut effects, &characters, temperature, 6, (600, 1.0 / 60.0));
            assert!(stats.iter().all(|stats| *stats == BreathStats::default()), "{temperature:?}");
            effects.append_frame(&mut sapphire_look::VfxFrame::default(), 1.0);
            assert_eq!(effects.stats().vfx.effects, 0, "{temperature:?}: nothing spawned");
        }
        for temperature in [Temperature::Cold, Temperature::Freezing] {
            let mut effects = world(VfxBudget::WORLD_DESKTOP_HIGH);
            let stats = breathe(&mut effects, &characters, Some(temperature), 6, (600, 1.0 / 60.0));
            assert!(stats.iter().all(|stats| stats.breathing == 2), "{temperature:?}: the two within reach");
            // Over ten seconds each of the two has breathed out two or three times, a puff living under two.
            let most = stats.iter().map(|stats| stats.puffs).max();
            assert!(stats.iter().any(|stats| stats.puffs > 0), "{temperature:?}");
            assert!(most <= Some(4), "{temperature:?}: {most:?}");
        }
    }

    #[test]
    fn the_tiers_nearest_breathe_first() {
        // Eight in reach, the farthest listed first: a tier's count breathes, the nearest.
        let characters: Vec<(u32, f32)> = (0..8).map(|index| (index + 1, 10.0 - index as f32)).collect();
        for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow] {
            let most = breathers(tier);
            let mut breathing = Breathing::default();
            let mut effects = world(sapphire_world::effects::world_budget(tier));
            breathing.begin(0.0);
            for &(index, distance) in &characters {
                let head = Vec3::new(0.0, 0.0, distance);
                breathing.list(entity(index), (head, Vec3::Z, Vec3::Y), (head, None), Vec3::ZERO);
            }
            breathing.end(&mut effects, Some(Temperature::Freezing), most);
            assert_eq!(breathing.stats().breathing as usize, most, "{tier:?}");
            let chosen: Vec<u32> =
                breathing.near[..most].iter().map(|near| near.entity.index_u32()).collect();
            let nearest: Vec<u32> = (0..most as u32).map(|at| 8 - at).collect();
            assert_eq!(chosen, nearest, "{tier:?}: the nearest");
        }
        assert_eq!(
            [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh, TierId::MobileLow].map(breathers),
            [6, 6, 4, 2]
        );
    }

    #[test]
    fn a_puff_leaves_the_mouth_along_the_face_and_none_past_the_worlds_cap() {
        let mut breathing = Breathing::default();
        // A full world: one effect at most, the puff that fits and none past it.
        let mut effects = world(VfxBudget { max_effects: 1, ..VfxBudget::WORLD_MOBILE_LOW });
        let head = Vec3::new(1.0, 1.6, 3.0);
        let mut spawned = Vec::new();
        for frame in 0..400 {
            breathing.begin(f64::from(frame) / 60.0);
            breathing.list(
                entity(5),
                (head, Vec3::X * 2.0, Vec3::Y),
                (Vec3::new(1.0, 0.0, 3.0), None),
                Vec3::ZERO,
            );
            breathing.list(entity(6), (head, Vec3::X, Vec3::Y), (Vec3::new(1.0, 0.0, 3.0), None), Vec3::ZERO);
            if let Some(near) = breathing.near.iter().find(|near| near.due) {
                spawned.push(near.mouth);
            }
            breathing.end(&mut effects, Some(Temperature::Freezing), 6);
            effects.step(1.0 / 60.0);
            assert!(breathing.stats().puffs <= 1, "within the world's cap");
        }
        let mouth = spawned.first().expect("a breath in 400 frames");
        let expected = head + Vec3::X * MOUTH.0 - Vec3::Y * MOUTH.1;
        assert!(mouth.position.distance(expected) < 1e-5, "{mouth:?}");
        assert!((mouth.rotation * Vec3::Z).distance(Vec3::X) < 1e-5, "it faces the face's forward");
        assert!((mouth.rotation * Vec3::Y).distance(Vec3::Y) < 1e-5);
    }

    #[test]
    fn a_dodge_quickens_the_breath_and_a_run_a_snap_or_a_rewind_doesnt() {
        // Breaths in the first ten seconds of a root moving along X to `along(seconds)`, at `hz` frames a second.
        let breaths = |along: &dyn Fn(f64) -> f32, hz: u32| {
            let mut breathing = Breathing::default();
            let mut effects = world(VfxBudget::WORLD_DESKTOP_HIGH);
            let mut due = 0;
            for frame in 0..20 * hz {
                let seconds = f64::from(frame) / f64::from(hz);
                let root = Vec3::new(along(seconds), 0.0, 0.0);
                let head = root + Vec3::Y * 1.6;
                breathing.begin(seconds);
                breathing.list(entity(9), (head, Vec3::X, Vec3::Y), (root, None), head - Vec3::Z * 3.0);
                due += breathing.near.iter().filter(|near| near.due && seconds < 10.0).count();
                breathing.end(&mut effects, Some(Temperature::Freezing), 6);
            }
            due
        };
        let calm = breaths(&|_| 0.0, 60);
        // Ten seconds: two or three calm breaths (3.6 s).
        assert!((2..=3).contains(&calm), "{calm}");
        // The lancer's run, the fastest shipped, its root swaying 3 cm either way every thirtieth of a second,
        // at 60 and 30 frames a second: calm.
        let run = |seconds: f64| {
            6.5 * seconds as f32 + 0.03 * (2.0 * ((seconds * 30.0).round() % 2.0) - 1.0) as f32
        };
        assert_eq!(breaths(&run, 60), calm);
        assert_eq!(breaths(&run, 30), calm);
        // A dodge every two seconds (0.3 s at 10 m/s), standing between: six or seven exerted breaths (1.5 s).
        let dodges = |seconds: f64| (3.0 * (seconds / 2.0).floor() + 10.0 * (seconds % 2.0).min(0.3)) as f32;
        let dodging = breaths(&dodges, 60);
        assert!((6..=7).contains(&dodging), "{dodging}");
        // Snapped a metre and a half every two seconds, as a fight's start or a shot's restaging places someone,
        // or teleported ten metres: calm.
        assert_eq!(breaths(&|seconds| (seconds / 2.0).floor() as f32 * 1.5, 60), calm);
        assert_eq!(breaths(&|seconds| (seconds / 2.0).floor() as f32 * 10.0, 60), calm);
        // Teleported two and a half metres on frames a fifth of a second long, slower than a snap's speed: a leap.
        let still = breaths(&|_| 0.0, 5);
        assert_eq!(breaths(&|seconds| (seconds / 2.0).floor() as f32 * 2.5, 5), still);

        // The clock going back starts the reading again from where it stands.
        let mut breathing = Breathing::default();
        let mut effects = world(VfxBudget::WORLD_DESKTOP_HIGH);
        for seconds in [0.0, 0.5, 1.0, 0.2] {
            let head = Vec3::Y * 1.6;
            breathing.begin(seconds);
            breathing.list(entity(9), (head, Vec3::X, Vec3::Y), (Vec3::ZERO, None), head - Vec3::Z * 3.0);
            breathing.end(&mut effects, Some(Temperature::Freezing), 6);
        }
        let trail = breathing.breathers[&entity(9)].trail;
        assert_eq!((trail.len, trail.at[0].0), (1, 0.2));
    }

    /// Where a shipped move's keys put its root along its line, in meters, `ticks` (60 a second) from its start.
    fn along(keys: &[(f32, f32)], ticks: f32) -> f32 {
        let (first, last) = (keys[0], keys[keys.len() - 1]);
        if ticks <= first.0 {
            return first.1;
        }
        keys.windows(2).find(|pair| ticks <= pair[1].0).map_or(last.1, |pair| {
            pair[0].1 + (pair[1].1 - pair[0].1) * (ticks - pair[0].0) / (pair[1].0 - pair[0].0)
        })
    }

    /// A perfect dodge's slow motion runs the world at a fifth of its speed and the dodger at its own: on its own
    /// clock the heroine's dodge quickens the breath, where on the world's its every frame reads as a snap.
    #[test]
    fn a_perfect_dodge_quickens_the_breath_on_the_dodgers_own_clock() {
        let (_, shipped) = shipped_evasions();
        let heroine = shipped.iter().find(|(name, _)| name == "player.moves.ron dodge's clip");
        let (_, heroine) = heroine.expect("the heroine's dodge");
        let most = |own: bool| {
            let mut breathing = Breathing::default();
            let mut effects = world(VfxBudget::WORLD_DESKTOP_HIGH);
            let (mut world_seconds, mut mine, mut most) = (0.0f64, 0.0f64, 0.0f64);
            for _ in 0..120 {
                // Triggered on its second tick, at half a second: the world runs at 0.2 for 30 steps.
                let slowed = (0.5 + 2.0 / 60.0..0.5 + 32.0 / 60.0).contains(&mine);
                let root = Vec3::new(0.0, 0.0, -along(heroine, ((mine - 0.5) * 60.0).max(0.0) as f32));
                let head = root + Vec3::Y * 1.6;
                breathing.begin(world_seconds);
                let clock = own.then_some(mine);
                breathing.list(entity(9), (head, Vec3::Z, Vec3::Y), (root, clock), head + Vec3::Z * 3.0);
                most = most.max(breathing.breathers[&entity(9)].exertion);
                breathing.end(&mut effects, Some(Temperature::Freezing), 6);
                world_seconds += if slowed { 0.2 } else { 1.0 } / 60.0;
                mine += 1.0 / 60.0;
            }
            most
        };
        assert_eq!(most(true), 1.0);
        assert!(most(false) < 1.0, "on the world's clock its frames are snaps");
    }

    /// How far a root has gone by each tick: the tick, then metres.
    type Travel = Vec<(f32, f32)>;

    /// How far back a root has gone by each tick, from its keys on the floor, starting where it stands.
    fn travelled(keys: impl Iterator<Item = (u32, [f32; 3])>) -> Travel {
        let mut keys: Vec<_> = keys.map(|(at, [x, _, z])| (at as f32, x.hypot(z))).collect();
        if keys.first().is_none_or(|&(at, _)| at > 0.0) {
            keys.insert(0, (0.0, 0.0));
        }
        keys
    }

    /// The sets of moves the game ships, read from `content/combat`, and their evasive moves, each with how far
    /// its root has gone by each tick: the move the dodge button starts, or a brain's `backstep`. A move's own root
    /// keys and its clip's, the key-pose document beside it of its name, are each an entry.
    fn shipped_evasions() -> (Vec<String>, Vec<(String, Travel)>) {
        let combat = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/combat");
        let folder = |path: &Path| -> Vec<PathBuf> {
            let entries = std::fs::read_dir(path).expect("a folder");
            let mut paths: Vec<_> = entries.map(|entry| entry.expect("an entry").path()).collect();
            paths.sort();
            paths
        };
        let read = |path: &Path| std::fs::read_to_string(path).expect("a document");
        let (mut files, mut evasions) = (Vec::new(), Vec::new());
        for kind in folder(&combat).into_iter().filter(|path| path.is_dir()) {
            let sets =
                folder(&kind).into_iter().filter(|path| path.to_string_lossy().ends_with(".moves.ron"));
            for path in sets {
                let file = path.file_name().expect("a file").to_string_lossy().into_owned();
                let set = MoveSetDocument::parse(&read(&path)).expect("a shipped set");
                let evades = |name: &str| {
                    let intent = set.intents.iter().find(|intent| intent.name == name);
                    intent.is_some_and(|intent| intent.button == Some(Button::Dodge) || name == "backstep")
                };
                for allow in set.neutral.iter().filter(|allow| evades(&allow.intent)) {
                    let found = set.moves.iter().find(|candidate| candidate.name == allow.target);
                    let motion = &found.expect("a move of the set").motion;
                    let clip = kind.join(format!("{}.keypose.ron", allow.target));
                    assert!(!motion.root.is_empty() || clip.is_file(), "{file}: {}'s root", allow.target);
                    if !motion.root.is_empty() {
                        let keys = travelled(motion.root.iter().map(|key| (key.at, key.offset)));
                        evasions.push((format!("{file} {}", allow.target), keys));
                    }
                    if clip.is_file() {
                        let clip = sapphire_pipeline::keypose::read(read(&clip).as_bytes()).expect("a clip");
                        let keys = clip.keys.iter().filter_map(|key| Some((u32::from(key.tick), key.root?)));
                        evasions.push((format!("{file} {}'s clip", allow.target), travelled(keys)));
                    }
                }
                files.push(file);
            }
        }
        (files, evasions)
    }

    /// Every shipped evasive move quickens the breath, its root's keys read from the shipped documents
    /// ([`shipped_evasions`]), at 20, 30, 60 and 144 frames a second and whichever sixteenth of two frames it
    /// starts on. The slowest, the lancer's backstep, reads 8.7 m/s or more against 7.5 (`EXERTING_SPEED`).
    #[test]
    fn every_shipped_dodge_and_backstep_quickens_the_breath() {
        let (files, moves) = shipped_evasions();
        // A new kind's set changes the count, so whoever adds it looks for its evasive move, adds it below, and
        // teaches `shipped_evasions` one that no dodge button starts and isn't called `backstep`.
        assert_eq!(files.len(), 6, "the sets shipped: {files:?}");
        let names: Vec<&str> = moves.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "hero.moves.ron dodge",
                "lancer.moves.ron backstep",
                "lancer.moves.ron backstep's clip",
                "player.moves.ron dodge's clip",
                "wren.moves.ron dodge",
            ]
        );
        for (name, keys) in &moves {
            for hz in [20u32, 30, 60, 144] {
                for offset in 0..16u32 {
                    let lead = 0.4 + f64::from(offset) / (8.0 * f64::from(hz));
                    let mut breathing = Breathing::default();
                    let mut effects = world(VfxBudget::WORLD_DESKTOP_HIGH);
                    let mut most = 0.0f64;
                    for frame in 0..2 * hz {
                        let seconds = f64::from(frame) / f64::from(hz);
                        let ticks = ((seconds - lead) * 60.0).max(0.0) as f32;
                        let root = Vec3::new(0.0, 0.0, -along(keys, ticks));
                        let head = root + Vec3::Y * 1.6;
                        breathing.begin(seconds);
                        breathing.list(
                            entity(9),
                            (head, Vec3::Z, Vec3::Y),
                            (root, None),
                            head + Vec3::Z * 3.0,
                        );
                        most = most.max(breathing.breathers[&entity(9)].exertion);
                        breathing.end(&mut effects, Some(Temperature::Freezing), 6);
                    }
                    assert_eq!(most, 1.0, "{name} at {hz} frames a second, from {lead} s");
                }
            }
        }
    }

    #[test]
    fn the_same_frames_breathe_the_same() {
        let run = || {
            let mut effects = world(VfxBudget::WORLD_DESKTOP_HIGH);
            breathe(
                &mut effects,
                &[(1, 2.0), (2, 4.0), (3, 6.0)],
                Some(Temperature::Freezing),
                6,
                (300, 1.0 / 60.0),
            )
        };
        assert_eq!(run(), run());
        // Entities breathe apart from their first frame.
        assert_ne!(stagger(entity(1)), stagger(entity(2)));
    }
}
