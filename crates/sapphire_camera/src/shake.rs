//! Shakes: a small additive layer on the finished pose, authored as data and fired as cues.
//!
//! **E3's interface.** A cue table resolves a preset's name once, at load and after a reload, with
//! [`CameraTuning::shake_id`](crate::CameraTuning::shake_id), then fires it in the frame after the
//! cue's tick with [`CameraDirector::fire_shake`](crate::CameraDirector::fire_shake)`(id, strength)`.
//! `strength` is that cue's own scale (a hit's weight, say), and
//! [`CameraDirector::set_shake_setting`](crate::CameraDirector::set_shake_setting) is the player's, 0
//! to 1. Firing allocates nothing, can't fail, and never moves the simulation: nothing reads a shake
//! back.
//!
//! **Deterministic given a seed.** The director's seed gives one sequence of noise phases, drawn as
//! shakes fire, and the noise is a function of a shake's age alone, through `sapphire_math::det`'s
//! pinned functions: the same seed and the same fires at the same times give the same offsets, at any
//! frame rate and on every OS. A setting of 0 still draws the phases, so turning shakes off moves
//! nothing else.
//!
//! **On the camera's clock:** a shake plays through hitstop and slow motion, and holds in a pause.

use sapphire_math::rng::Pcg32;
use sapphire_math::{Vec3, det};
use serde::{Deserialize, Serialize};

use crate::tuning::ShakeTuning;

/// The most shakes playing at once. A shake fired past this replaces the one nearest its end.
pub const MAX_SHAKES: usize = 8;

/// The ratio of a channel's two frequencies, so its noise doesn't repeat within a shake's life.
const SECOND_VOICE: f32 = 1.618;
/// The two voices' shares, adding to 1, so a channel's peak is the authored amplitude.
const VOICES: [f32; 2] = [0.65, 0.35];
/// Six channels of two voices each.
const PHASES: usize = 12;

/// A preset by its place in a tuning's list ([`CameraTuning::shake_id`](crate::CameraTuning::shake_id)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShakeId(pub u16);

/// One shake, as authored.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shake {
    /// Seconds from firing to nothing.
    pub duration: f32,
    /// Seconds to reach its peak, so firing doesn't jump. Less than `duration`, leaving time to decay.
    pub attack: f32,
    /// The fall from peak to nothing: 1 is a straight line, more falls away sooner.
    pub falloff: f32,
    /// Its main frequency, in hertz.
    pub frequency: f32,
    /// Peak radians about the view's local x, y and z: pitch, yaw and roll.
    pub rotation: [f32; 3],
    /// Peak metres along the view's right, up and forward.
    pub translation: [f32; 3],
}

impl Shake {
    /// The weight at `age` seconds: up over the attack, down to exactly 0 at the end.
    fn envelope(&self, age: f32) -> f32 {
        if age <= 0.0 || age >= self.duration {
            return 0.0;
        }
        if age < self.attack {
            let rise = age / self.attack;
            return rise * rise * (3.0 - 2.0 * rise);
        }
        let left = 1.0 - (age - self.attack) / (self.duration - self.attack);
        det::pow(left.clamp(0.0, 1.0), self.falloff)
    }
}

/// A preset and the name a tuning knows it by.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedShake {
    pub name: String,
    pub shake: Shake,
}

/// A shake playing. It holds its own copy, so a reload mid-shake doesn't change it.
#[derive(Clone, Copy, Debug)]
struct Layer {
    shake: Shake,
    strength: f32,
    /// Seconds since what it accents was drawn, or still to go before that (below zero).
    age: f32,
    /// Fired since the last [`ShakeStack::advance`], which starts it.
    fresh: bool,
    phases: [f32; PHASES],
}

impl Layer {
    const EMPTY: Self = Self {
        shake: Shake {
            duration: 1.0,
            attack: 1.0,
            falloff: 1.0,
            frequency: 1.0,
            rotation: [0.0; 3],
            translation: [0.0; 3],
        },
        strength: 0.0,
        age: 0.0,
        fresh: false,
        phases: [0.0; PHASES],
    };

    /// Each channel's value at this age: the rotation's three, then the translation's.
    fn add_to(&self, rotation: &mut Vec3, translation: &mut Vec3) {
        let weight = self.shake.envelope(self.age) * self.strength;
        if weight <= 0.0 {
            return;
        }
        let turn = std::f32::consts::TAU * self.shake.frequency * self.age;
        let noise = |channel: usize| {
            VOICES[0] * det::sin(turn + self.phases[channel * 2])
                + VOICES[1] * det::sin(turn * SECOND_VOICE + self.phases[channel * 2 + 1])
        };
        for axis in 0..3 {
            rotation[axis] += noise(axis) * self.shake.rotation[axis] * weight;
            translation[axis] += noise(axis + 3) * self.shake.translation[axis] * weight;
        }
    }
}

/// The shakes playing now. Fixed size, so firing and playing allocate nothing. The director holds one;
/// a view that isn't the director's can hold its own and add [`Self::sample`] to its pose.
#[derive(Clone, Debug)]
pub struct ShakeStack {
    layers: [Layer; MAX_SHAKES],
    count: usize,
    rng: Pcg32,
    setting: f32,
}

impl ShakeStack {
    /// The stream a director's shakes draw from, so they don't share a sequence with anything else
    /// seeded from one number.
    const STREAM: u64 = 0x63616d657261; // "camera"

    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self {
            layers: [Layer::EMPTY; MAX_SHAKES],
            count: 0,
            rng: Pcg32::new(seed, Self::STREAM),
            setting: 1.0,
        }
    }

    /// The player's shake setting, 0 (none, for accessibility) to 1 (as authored).
    pub fn set_setting(&mut self, setting: f32) {
        self.setting = if setting.is_finite() { setting.clamp(0.0, 1.0) } else { 0.0 };
    }

    #[cfg(test)]
    fn playing(&self) -> usize {
        self.count
    }

    /// Stops everything playing, at once. The next shake's noise goes on from where the last one's left off.
    pub fn clear(&mut self) {
        self.count = 0;
    }

    /// Stops all shakes and restarts their seeded sequence, preserving the player's shake setting.
    pub fn start_over(&mut self, seed: u64) {
        self.clear();
        self.rng = Pcg32::new(seed, Self::STREAM);
    }

    /// Starts a shake, and says if another had to make way for it.
    /// Silent and invalid requests leave the stack and seeded sequence unchanged.
    pub fn fire(&mut self, shake: Shake, strength: f32) -> bool {
        if !strength.is_finite() || strength <= 0.0 || !shake.playable() {
            return false;
        }
        let mut phases = [0.0; PHASES];
        for phase in &mut phases {
            *phase = self.rng.unit_f32() * std::f32::consts::TAU;
        }
        let layer = Layer { shake, strength, age: 0.0, fresh: true, phases };
        if self.count < MAX_SHAKES {
            self.layers[self.count] = layer;
            self.count += 1;
            return false;
        }
        let mut soonest = 0;
        let mut left = f32::MAX;
        for (index, playing) in self.layers.iter().enumerate() {
            let its_left = playing.shake.duration - playing.age;
            if its_left < left {
                (soonest, left) = (index, its_left);
            }
        }
        self.layers[soonest] = layer;
        true
    }

    /// Ages every shake by `dt` real seconds, and drops those that ended. A shake fired since the last
    /// call doesn't age: it starts `behind` seconds from now, how far this frame draws behind the latest
    /// fixed step ([`CameraFrame::behind`](crate::CameraFrame::behind)). So it begins when what's drawn gets
    /// to the step that fired it, and a hit's shake never leads the blow (review WA-3).
    pub fn advance(&mut self, dt: f32, behind: f32) {
        let seconds = |t: f32| if t.is_finite() { t.max(0.0) } else { 0.0 };
        let (dt, behind) = (seconds(dt), seconds(behind));
        let mut kept = 0;
        for index in 0..self.count {
            let mut layer = self.layers[index];
            layer.age = if layer.fresh { -behind } else { layer.age + dt };
            layer.fresh = false;
            if layer.age < layer.shake.duration {
                self.layers[kept] = layer;
                kept += 1;
            }
        }
        self.count = kept;
    }

    /// The sum of everything playing, scaled by the player's setting and held to the tuning's limits:
    /// radians about local x, y and z, then metres along right, up and forward.
    #[must_use]
    pub fn sample(&self, tuning: &ShakeTuning) -> (Vec3, Vec3) {
        if self.count == 0 || self.setting <= 0.0 {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        let (mut rotation, mut translation) = (Vec3::ZERO, Vec3::ZERO);
        for layer in &self.layers[..self.count] {
            layer.add_to(&mut rotation, &mut translation);
        }
        let limit = |value: Vec3, limit: f32, max: f32| {
            if (0.0..=max).contains(&limit) && value.is_finite() {
                (value * self.setting).clamp(Vec3::splat(-limit), Vec3::splat(limit))
            } else {
                Vec3::ZERO
            }
        };
        (
            limit(rotation, tuning.rotation_limit, ShakeTuning::MAX_ROTATION),
            limit(translation, tuning.translation_limit, ShakeTuning::MAX_TRANSLATION),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THUMP: Shake = Shake {
        duration: 0.4,
        attack: 0.02,
        falloff: 2.0,
        frequency: 24.0,
        rotation: [0.01, 0.01, 0.015],
        translation: [0.01, 0.01, 0.0],
    };

    fn tuning() -> ShakeTuning {
        ShakeTuning { rotation_limit: 0.05, translation_limit: 0.05, presets: Vec::new() }
    }

    /// Everything a stack plays over `frames` steps of `dt`, firing `shake` at the start.
    fn run(seed: u64, frames: u32, dt: f32) -> Vec<(Vec3, Vec3)> {
        let mut stack = ShakeStack::new(seed);
        stack.fire(THUMP, 1.0);
        (0..frames)
            .map(|_| {
                stack.advance(dt, 0.0);
                stack.sample(&tuning())
            })
            .collect()
    }

    #[test]
    fn starting_over_replays_the_seeded_sequence_and_keeps_the_setting() {
        let mut fresh = ShakeStack::new(11);
        fresh.set_setting(0.25);
        let mut used = fresh.clone();
        for _ in 0..12 {
            used.fire(THUMP, 1.0);
            used.advance(0.05, 0.0);
        }
        used.start_over(11);
        assert_eq!(used.playing(), 0);
        assert_eq!(used.setting, 0.25);
        for frame in 0..120 {
            if frame % 20 == 0 {
                used.fire(THUMP, 1.0);
                fresh.fire(THUMP, 1.0);
            }
            used.advance(1.0 / 60.0, 0.0);
            fresh.advance(1.0 / 60.0, 0.0);
            assert_eq!(used.sample(&tuning()), fresh.sample(&tuning()));
        }
    }

    #[test]
    fn a_short_decay_reaches_zero_continuously() {
        let shake = Shake { duration: 0.02, attack: 0.0195, falloff: 1.0, ..THUMP };
        assert!((shake.envelope(0.01975) - 0.5).abs() < 1e-4);
        assert!(shake.envelope(0.019999) < 0.003);
        assert_eq!(shake.envelope(shake.duration), 0.0);
    }

    #[test]
    fn clearing_stops_what_plays_and_the_next_shake_still_fires() {
        let mut stack = ShakeStack::new(7);
        stack.fire(THUMP, 1.0);
        stack.advance(0.0, 0.0);
        stack.advance(0.05, 0.0);
        assert_ne!(stack.sample(&tuning()), (Vec3::ZERO, Vec3::ZERO));
        stack.clear();
        assert_eq!(stack.playing(), 0);
        assert_eq!(stack.sample(&tuning()), (Vec3::ZERO, Vec3::ZERO));
        stack.fire(THUMP, 1.0);
        stack.advance(0.0, 0.0);
        stack.advance(0.05, 0.0);
        assert_ne!(stack.sample(&tuning()), (Vec3::ZERO, Vec3::ZERO));
    }

    #[test]
    fn the_same_seed_gives_the_same_shake_and_another_differs() {
        let first = run(7, 20, 1.0 / 60.0);
        assert_eq!(first, run(7, 20, 1.0 / 60.0));
        assert_ne!(first, run(8, 20, 1.0 / 60.0));
    }

    /// Review WA-3. A hit's frame draws up to a tick before the step that landed it, so its shake starts
    /// when what's drawn gets there, on the real clock from then on: the frame it's fired draws none of
    /// it, and each frame after is as old as the time since.
    #[test]
    fn a_shake_starts_when_the_frame_reaches_its_step() {
        const TICK: f32 = 1.0 / 60.0;
        let age = |stack: &ShakeStack| stack.layers[0].age;
        let mut stack = ShakeStack::new(1);
        stack.fire(THUMP, 1.0);
        // A quarter of the way between the step before and the step it fired on.
        stack.advance(TICK, 0.75 * TICK);
        assert_eq!(stack.sample(&tuning()), (Vec3::ZERO, Vec3::ZERO), "what it accents isn't there yet");
        // The next frame, a whole refresh on, is a quarter of a tick past that step, whatever the time
        // this frame gave. A later frame at another share of its step is the time between them on.
        stack.advance(TICK, 0.75 * TICK);
        assert!((age(&stack) - 0.25 * TICK).abs() < 1e-6, "{}", age(&stack));
        assert_ne!(stack.sample(&tuning()), (Vec3::ZERO, Vec3::ZERO));
        stack.advance(0.5 * TICK, 0.0);
        assert!((age(&stack) - 0.75 * TICK).abs() < 1e-6, "{}", age(&stack));
        // A frame drawn at the latest step reads it from its very start.
        let mut stack = ShakeStack::new(1);
        stack.fire(THUMP, 1.0);
        stack.advance(TICK, 0.0);
        assert_eq!(age(&stack), 0.0);
    }

    #[test]
    fn its_path_doesnt_depend_on_the_frame_rate() {
        let at_60 = run(7, 20, 1.0 / 60.0);
        let at_120 = run(7, 40, 1.0 / 120.0);
        for (frame, sample) in at_60.iter().enumerate() {
            let other = at_120[frame * 2];
            assert!(sample.0.abs_diff_eq(other.0, 1e-4), "{frame}: {sample:?} vs {other:?}");
            assert!(sample.1.abs_diff_eq(other.1, 1e-4), "{frame}: {sample:?} vs {other:?}");
        }
    }

    #[test]
    fn it_rises_from_nothing_and_ends_at_nothing() {
        assert_eq!(THUMP.envelope(-0.01), 0.0);
        assert_eq!(THUMP.envelope(0.0), 0.0);
        assert!((THUMP.envelope(THUMP.attack) - 1.0).abs() < 1e-6);
        assert_eq!(THUMP.envelope(THUMP.duration), 0.0);
        let mut stack = ShakeStack::new(1);
        stack.fire(THUMP, 1.0);
        stack.advance(0.2, 0.0);
        assert_eq!(stack.sample(&tuning()), (Vec3::ZERO, Vec3::ZERO), "on the frame it was fired");
        stack.advance(0.2, 0.0);
        assert_ne!(stack.sample(&tuning()), (Vec3::ZERO, Vec3::ZERO));
        assert_eq!(stack.playing(), 1);
        stack.advance(0.21, 0.0);
        assert_eq!(stack.sample(&tuning()), (Vec3::ZERO, Vec3::ZERO));
        assert_eq!(stack.playing(), 0);
    }

    #[test]
    fn the_players_setting_scales_it_and_zero_is_none() {
        let sample = |setting: f32| {
            let mut stack = ShakeStack::new(3);
            stack.set_setting(setting);
            stack.fire(THUMP, 1.0);
            stack.advance(0.0, 0.0);
            stack.advance(0.05, 0.0);
            stack.sample(&tuning())
        };
        let (full, half) = (sample(1.0), sample(0.5));
        assert!(half.0.abs_diff_eq(full.0 * 0.5, 1e-6));
        assert!(half.1.abs_diff_eq(full.1 * 0.5, 1e-6));
        assert_eq!(sample(0.0), (Vec3::ZERO, Vec3::ZERO));
        assert_eq!(sample(f32::NAN), (Vec3::ZERO, Vec3::ZERO));
    }

    /// Off still draws its phases: a player's setting can't move what later shakes do.
    #[test]
    fn a_setting_of_zero_doesnt_change_the_sequence() {
        let later = |setting: f32| {
            let mut stack = ShakeStack::new(3);
            stack.set_setting(setting);
            stack.fire(THUMP, 1.0);
            stack.advance(1.0, 0.0);
            stack.set_setting(1.0);
            stack.fire(THUMP, 1.0);
            stack.advance(0.0, 0.0);
            stack.advance(0.05, 0.0);
            stack.sample(&tuning())
        };
        assert_eq!(later(0.0), later(1.0));
    }

    #[test]
    fn silent_or_invalid_requests_neither_evict_nor_change_the_next_shake() {
        let mut control = ShakeStack::new(2);
        for _ in 0..MAX_SHAKES {
            control.fire(THUMP, 0.25);
        }
        let mut stack = control.clone();
        for strength in [0.0, -1.0, f32::NAN] {
            assert!(!stack.fire(THUMP, strength));
        }
        assert!(!stack.fire(Shake { rotation: [0.0; 3], translation: [0.0; 3], ..THUMP }, 1.0));
        assert!(!stack.fire(Shake { rotation: [f32::NAN; 3], ..THUMP }, 1.0));
        assert!(!stack.fire(Shake { attack: THUMP.duration, ..THUMP }, 1.0));
        for each in [&mut stack, &mut control] {
            each.advance(0.0, 0.0);
            each.advance(0.05, 0.0);
            assert!(each.fire(THUMP, 1.0));
            each.advance(0.0, 0.0);
            each.advance(0.05, 0.0);
        }
        assert_eq!(stack.sample(&tuning()), control.sample(&tuning()));
    }

    #[test]
    fn invalid_times_are_zero_and_invalid_limits_mute_the_channel() {
        let mut stack = ShakeStack::new(2);
        stack.fire(THUMP, 1.0);
        stack.advance(0.0, f32::NAN);
        stack.advance(0.05, 0.0);
        let sample = stack.sample(&tuning());
        assert_ne!(sample.0, Vec3::ZERO);
        for dt in [f32::NAN, -0.2, f32::INFINITY] {
            stack.advance(dt, 0.0);
            assert_eq!(stack.sample(&tuning()), sample);
        }
        let bad = ShakeTuning { rotation_limit: f32::NAN, translation_limit: -1.0, ..tuning() };
        assert_eq!(stack.sample(&bad), (Vec3::ZERO, Vec3::ZERO));
    }

    #[test]
    fn a_full_stack_makes_way_for_the_newest_and_stays_within_its_limits() {
        let mut stack = ShakeStack::new(5);
        let long = Shake { duration: 2.0, ..THUMP };
        for index in 0..MAX_SHAKES {
            assert!(!stack.fire(if index == 3 { THUMP } else { long }, 40.0));
        }
        assert_eq!(stack.playing(), MAX_SHAKES);
        stack.advance(0.1, 0.0);
        assert!(stack.fire(long, 40.0), "the eighth place is taken");
        assert_eq!(stack.playing(), MAX_SHAKES);
        assert_eq!(stack.layers[3].shake.duration, 2.0, "the one nearest its end made way");
        let (rotation, translation) = {
            stack.advance(0.02, 0.0);
            stack.sample(&tuning())
        };
        assert!(rotation.abs().max_element() <= 0.05, "{rotation}");
        assert!(translation.abs().max_element() <= 0.05, "{translation}");
    }
}
