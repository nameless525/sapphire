//! The effects pane's model (M6 T14): which effect of a library the look-dev stage plays, where, at which tier and
//! time; an effect's layers (its emitters, its trail, its mesh layers and its decals) and their curves; and what a
//! curve's key edit writes, worked out and checked here so the pane and a script write the same bytes. The pane is
//! `app::effects`; the stage is the look-dev stage's one, stood by `sapphire_stage::lookdev::stand` from the
//! description a `sapphire_sandbox --look-dev <shot> --effect <name>@<seconds>` capture stands by
//! ([`EffectsView::effect_at`]), drawn by [`crate::viewport`].
//!
//! - **A curve's keys** are `(t, value)` with `t` from 0 to 1, rising, at most [`MAX_KEYS`] (`sapphire_vfx::Curve`):
//!   a key moves between its neighbours (onto one is allowed, as a curve allows; past one is refused), a key is added
//!   at a time with the value the curve has there, so the curve's shape doesn't change until it's moved, and the last
//!   key can't go. Each edit writes the whole curve as its file spells a curve, `[(0.0, 0.05), (1.0, 0.0)]`.
//! - **What it edits is v4's:** emitters' modules and curves, the trail, mesh layers and decals. What a library of
//!   schema 5 has besides (forces, ground, events, painted sheets, stateless emitters) shows, read only
//!   ([`unedited`]), and its text is never touched, since every edit is a splice of one value.

use std::sync::Arc;

use sapphire_look::VfxDecalShape;
use sapphire_render::quality::TierId;
use sapphire_stage::lookdev::Shot;
use sapphire_stage::vfx::{EffectAt, EffectPlace, MAX_TICKS};
use sapphire_vfx::{Curve, Effect, EffectLibrary, MAX_BEND, MAX_KEYS, Sim};
use serde::{Deserialize, Serialize};

use crate::look::LookShot;

/// How the effects pane shows the stage.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectsView {
    pub shot: LookShot,
    pub tier: TierId,
    pub place: Place,
    /// The effect playing, by name: none plays the library's first.
    pub effect: Option<String>,
    /// The playhead, ticks of the fixed step since the effect started.
    pub ticks: u32,
    /// How long a loop is, ticks: the playhead goes back to 0 past it.
    pub length: u32,
    /// Whether the playhead moves on with the frames, looping.
    pub playing: bool,
}

/// The look-dev stage's hour the pane stands at: `lookdev-town-day`'s.
pub const HOUR: f32 = 13.0;

/// A loop's length unless a person sets one: two seconds.
pub const LENGTH: u32 = 120;

impl Default for EffectsView {
    /// The hero shot on Desktop-High, on the ground, the first effect at its start, paused, over two seconds.
    fn default() -> Self {
        Self {
            shot: LookShot::Hero,
            tier: TierId::DesktopHigh,
            place: Place::Ground,
            effect: None,
            ticks: 0,
            length: LENGTH,
            playing: false,
        }
    }
}

impl EffectsView {
    /// The stage's shot.
    #[must_use]
    pub const fn shot(&self) -> Shot {
        self.shot.shot()
    }

    /// The effect it plays of `library`: the one it names if the library has it, else the first.
    #[must_use]
    pub fn effect_of<'a>(&self, library: &'a EffectLibrary) -> (usize, &'a Effect) {
        let effects = library.effects();
        let at = self
            .effect
            .as_deref()
            .and_then(|name| effects.iter().position(|effect| effect.name == name))
            .unwrap_or(0);
        (at, &effects[at])
    }

    /// What the stage shows of `library`: the effect, at the place and the playhead, as
    /// `sapphire_sandbox --look-dev <shot> --tier <tier> --effect <name>@<seconds> --effect-place <place>` shows it.
    #[must_use]
    pub fn effect_at(&self, library: Arc<EffectLibrary>) -> EffectAt {
        let effect = self.effect_of(&library).1.name.clone();
        EffectAt { library, effect, place: self.place.place(), ticks: self.ticks.min(MAX_TICKS) }
    }

    /// The playhead `frames` ticks on, back to its start past the loop's end.
    #[must_use]
    pub const fn played(&self, frames: u32) -> u32 {
        let length = if self.length == 0 { 1 } else { self.length };
        (self.ticks + frames) % length
    }
}

/// Where in front of the character the pane plays the effect: the stage's [`EffectPlace`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    /// On the paving beside it.
    #[default]
    Ground,
    /// At the height of its blade's hits, turned to the camera's side.
    Hit,
}

impl Place {
    pub const ALL: [Self; 2] = [Self::Ground, Self::Hit];

    #[must_use]
    pub const fn place(self) -> EffectPlace {
        match self {
            Self::Ground => EffectPlace::Ground,
            Self::Hit => EffectPlace::Hit,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ground => "Ground",
            Self::Hit => "Hit",
        }
    }
}

/// A layer of an effect, by its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Layer {
    Emitter(usize),
    Trail,
    Mesh(usize),
    Decal(usize),
}

impl Layer {
    /// Every layer `effect` has, in the document's order.
    #[must_use]
    pub fn all(effect: &Effect) -> Vec<Self> {
        let mut layers: Vec<Self> = (0..effect.emitters.len()).map(Self::Emitter).collect();
        layers.extend(effect.trail.as_ref().map(|_| Self::Trail));
        layers.extend((0..effect.meshes.len()).map(Self::Mesh));
        layers.extend((0..effect.decals.len()).map(Self::Decal));
        layers
    }

    /// Its path under the effect at `effect`: `effects[2].emitters[0]`.
    #[must_use]
    pub fn path(self, effect: usize) -> String {
        match self {
            Self::Emitter(at) => format!("effects[{effect}].emitters[{at}]"),
            Self::Trail => format!("effects[{effect}].trail?"),
            Self::Mesh(at) => format!("effects[{effect}].meshes[{at}]"),
            Self::Decal(at) => format!("effects[{effect}].decals[{at}]"),
        }
    }

    /// What the tree calls it in `effect`: its kind and its name, if it has one.
    #[must_use]
    pub fn label(self, effect: &Effect) -> String {
        let named = |kind: &str, at: usize, name: Option<&str>| match name.filter(|name| !name.is_empty()) {
            Some(name) => format!("{kind} {name}"),
            None => format!("{kind} {}", at + 1),
        };
        match self {
            Self::Emitter(at) => named("Emitter", at, effect.emitters.get(at).map(|e| e.name.as_str())),
            Self::Trail => "Trail".to_owned(),
            Self::Mesh(at) => named("Mesh", at, effect.meshes.get(at).map(|m| m.name.as_str())),
            Self::Decal(at) => named("Decal", at, effect.decals.get(at).map(|d| d.name.as_str())),
        }
    }

    /// Its curves in `effect`, each by its name, its field under the layer, what it holds and what its keys may be.
    #[must_use]
    pub fn curves(self, effect: &Effect) -> Vec<(&'static str, &'static str, Keys, KeyBounds)> {
        let (any, share) = (KeyBounds::all(Bounds::NOT_NEGATIVE), KeyBounds::all(Bounds::SHARE));
        match self {
            Self::Emitter(at) => effect.emitters.get(at).map_or_else(Vec::new, |emitter| {
                vec![
                    ("Size", "size", Keys::of(&emitter.size.0), any),
                    ("Color", "color", Keys::of_color(&emitter.color.0), any),
                    ("Alpha", "alpha", Keys::of(&emitter.alpha.0), share),
                ]
            }),
            Self::Trail => effect.trail.as_ref().map_or_else(Vec::new, |trail| {
                // A trail's alpha ends at 0, or its tail pops as points retire.
                let fading = KeyBounds { last: Bounds::ZERO, ..share };
                vec![
                    ("Width", "width", Keys::of(&trail.width.0), any),
                    ("Color", "color", Keys::of_color(&trail.color.0), any),
                    ("Alpha", "alpha", Keys::of(&trail.alpha.0), fading),
                    ("Core color", "core.color", Keys::of_color(&trail.core.color.0), any),
                ]
            }),
            Self::Mesh(at) => effect.meshes.get(at).map_or_else(Vec::new, |mesh| {
                let mut curves = vec![("Scale", "scale", Keys::of_color(&mesh.scale.0), any)];
                // A layer that only bends leaves its colour out: there's no curve to edit.
                if !mesh.color.0.is_empty() {
                    curves.push(("Color", "color", Keys::of_color(&mesh.color.0), any));
                }
                curves.push(("Alpha", "alpha", Keys::of(&mesh.alpha.0), share));
                if let Some(erosion) = &mesh.erosion {
                    curves.push(("Erosion", "erosion?.threshold", Keys::of(&erosion.threshold.0), share));
                }
                if let Some(distortion) = &mesh.distortion {
                    let bend = KeyBounds::all(Bounds::to(MAX_BEND));
                    curves.push(("Strength", "distortion?.strength", Keys::of(&distortion.strength.0), bend));
                }
                curves
            }),
            Self::Decal(at) => effect.decals.get(at).map_or_else(Vec::new, |decal| {
                vec![
                    ("Fill", "fill", Keys::of(&decal.fill.0), share),
                    ("Color", "color", Keys::of_color(&decal.color.0), any),
                    ("Alpha", "alpha", Keys::of(&decal.alpha.0), share),
                ]
            }),
        }
    }

    /// Its plain numbers in `effect`, each by its name, its field under the layer, its value and what it may be:
    /// what the pane edits by dragging, besides its curves. The rest of its fields are Properties'.
    #[must_use]
    pub fn numbers(self, effect: &Effect) -> Vec<(&'static str, &'static str, f32, Bounds)> {
        use Bounds as B;
        match self {
            Self::Emitter(at) => effect.emitters.get(at).map_or_else(Vec::new, |emitter| {
                let (lifetime, speed) = (emitter.lifetime, emitter.motion.speed);
                // A sub-emitter starts at its event, with no delay.
                let fired = effect
                    .emitters
                    .iter()
                    .any(|other| other.events.iter().any(|e| e.emitter == emitter.name));
                vec![
                    ("Delay", "delay", emitter.delay, if fired { B::ZERO } else { B::NOT_NEGATIVE }),
                    ("Lifetime, least", "lifetime[0]", lifetime.0, B::new(B::ABOVE_ZERO.low, lifetime.1)),
                    ("Lifetime, most", "lifetime[1]", lifetime.1, B::new(lifetime.0, f32::MAX)),
                    ("Speed, least", "motion.speed[0]", speed.0, B::to(speed.1)),
                    ("Speed, most", "motion.speed[1]", speed.1, B::new(speed.0, f32::MAX)),
                    ("Spread", "motion.spread", emitter.motion.spread, B::to(180.0)),
                    ("Gravity", "motion.gravity", emitter.motion.gravity, B::FINITE),
                    ("Drag", "motion.drag", emitter.motion.drag, B::NOT_NEGATIVE),
                    ("Additive", "additive", emitter.additive, B::SHARE),
                    ("Soft", "soft", emitter.soft, B::ABOVE_ZERO),
                ]
            }),
            Self::Trail => effect.trail.as_ref().map_or_else(Vec::new, |trail| {
                vec![
                    ("Lifetime", "lifetime", trail.lifetime, B::ABOVE_ZERO),
                    ("Glow reach", "glow_reach", trail.glow_reach, B::ABOVE_ZERO),
                    ("Additive", "additive", trail.additive, B::SHARE),
                    ("Soft", "soft", trail.soft, B::ABOVE_ZERO),
                    ("Start fade", "start_fade", trail.start_fade, B::NOT_NEGATIVE),
                ]
            }),
            Self::Mesh(at) => effect.meshes.get(at).map_or_else(Vec::new, |mesh| {
                vec![
                    ("Delay", "delay", mesh.delay, B::NOT_NEGATIVE),
                    ("Lifetime", "lifetime", mesh.lifetime, B::ABOVE_ZERO),
                    ("Spin", "spin", mesh.spin, B::FINITE),
                    ("Additive", "additive", mesh.additive, B::SHARE),
                    ("Soft", "soft", mesh.soft, B::ABOVE_ZERO),
                ]
            }),
            Self::Decal(at) => effect.decals.get(at).map_or_else(Vec::new, |decal| {
                let size = VfxDecalShape::from(decal.shape).size();
                vec![
                    ("Delay", "delay", decal.delay, B::NOT_NEGATIVE),
                    ("Lifetime", "lifetime", decal.lifetime, B::ABOVE_ZERO),
                    ("Linger", "linger", decal.linger, B::NOT_NEGATIVE),
                    ("Outline", "outline", decal.outline, B::to(size * 0.5)),
                    ("Body", "body", decal.body, B::SHARE),
                    ("Noise", "noise", decal.noise, B::to(size * 0.25)),
                ]
            }),
        }
    }
}

/// What a layer's number, or each number of a curve's key, may be, as the effects library's check holds it (each
/// layer's `problem` in `sapphire_vfx`): from `low` to `high`, both kept. The pane holds what a drag writes to it:
/// a library that doesn't read refuses every edit the pane makes after, the rest of that drag's included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub low: f32,
    pub high: f32,
}

impl Bounds {
    /// Any finite number.
    pub const FINITE: Self = Self { low: f32::MIN, high: f32::MAX };
    /// 0 or more.
    pub const NOT_NEGATIVE: Self = Self { low: 0.0, high: f32::MAX };
    /// Above 0: from a thousandth, the finest the pane writes.
    pub const ABOVE_ZERO: Self = Self { low: 0.001, high: f32::MAX };
    /// A share, 0 to 1.
    pub const SHARE: Self = Self { low: 0.0, high: 1.0 };
    /// 0 alone.
    pub const ZERO: Self = Self { low: 0.0, high: 0.0 };

    /// From `low` to `high`, or to `low` alone if `high` is under it.
    #[must_use]
    pub const fn new(low: f32, high: f32) -> Self {
        Self { low, high: high.max(low) }
    }

    /// From 0 to `high`.
    #[must_use]
    pub const fn to(high: f32) -> Self {
        Self::new(0.0, high)
    }

    /// `value` held to them.
    #[must_use]
    pub const fn clamp(self, value: f32) -> f32 {
        value.clamp(self.low, self.high)
    }

    /// As a drag's range, for egui's `DragValue`.
    #[must_use]
    pub fn range(self) -> std::ops::RangeInclusive<f64> {
        f64::from(self.low)..=f64::from(self.high)
    }
}

/// What a curve's keys may be: each number of each key within `every`, and of the last key within `last`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyBounds {
    pub every: Bounds,
    pub last: Bounds,
}

impl KeyBounds {
    /// The same for every key.
    #[must_use]
    pub const fn all(every: Bounds) -> Self {
        Self { every, last: every }
    }

    /// Key `key`'s of a curve of `count` keys.
    #[must_use]
    pub const fn of(self, key: usize, count: usize) -> Bounds {
        if key + 1 == count { self.last } else { self.every }
    }
}

/// What an effect of a library of schema 5 has that the pane doesn't edit (M6 N2, N3, N4a, N8a, for N12): each
/// line names a layer and what it has. Its text stays as it is through every edit the pane makes.
#[must_use]
pub fn unedited(effect: &Effect) -> Vec<String> {
    let mut lines = Vec::new();
    for emitter in &effect.emitters {
        let mut has = Vec::new();
        if !emitter.forces.is_empty() {
            has.push(format!("{} forces", emitter.forces.len()));
        }
        if emitter.collide.is_some() {
            has.push("a ground".to_owned());
        }
        if !emitter.events.is_empty() {
            has.push(format!("{} events", emitter.events.len()));
        }
        if emitter.sheet.is_some() {
            has.push("a painted sheet".to_owned());
        }
        if emitter.sim == Sim::Stateless {
            has.push("the stateless path".to_owned());
        }
        if emitter.wrap.is_some() {
            has.push("a wrap box".to_owned());
        }
        if !has.is_empty() {
            lines.push(format!("Emitter {}: {}", emitter.name, has.join(", ")));
        }
    }
    lines
}

/// A curve's keys, as the widget handles them: each a time and a value of one number or three.
#[derive(Clone, Debug, PartialEq)]
pub struct Keys {
    pub keys: Vec<(f32, Vec<f32>)>,
    /// Whether each value is a colour's three numbers (or a scale's), not one.
    pub color: bool,
}

impl Keys {
    #[must_use]
    pub fn of(keys: &[(f32, f32)]) -> Self {
        Self { keys: keys.iter().map(|(t, value)| (*t, vec![*value])).collect(), color: false }
    }

    #[must_use]
    pub fn of_color(keys: &[(f32, [f32; 3])]) -> Self {
        Self { keys: keys.iter().map(|(t, value)| (*t, value.to_vec())).collect(), color: true }
    }

    /// How many numbers a value has.
    #[must_use]
    pub const fn width(&self) -> usize {
        if self.color { 3 } else { 1 }
    }

    /// The value at `t`, linear between keys and level past the ends, as the effects crate samples a curve.
    #[must_use]
    pub fn sample(&self, t: f32) -> Vec<f32> {
        if self.keys.is_empty() {
            return vec![0.0; self.width()];
        }
        if self.color {
            let curve =
                Curve(self.keys.iter().map(|(t, value)| (*t, [value[0], value[1], value[2]])).collect());
            curve.sample(t).to_vec()
        } else {
            let curve: Curve<f32> = Curve(self.keys.iter().map(|(t, value)| (*t, value[0])).collect());
            vec![curve.sample(t)]
        }
    }

    /// One number of the value at `t` ([`Self::sample`]'s `channel`), worked out over the keys as they are, with
    /// nothing allocated: what the curve widget draws its line from, 65 times a channel a frame while it plays.
    #[must_use]
    pub fn at(&self, t: f32, channel: usize) -> f32 {
        let Some((first, rest)) = self.keys.split_first() else {
            return 0.0;
        };
        let mut previous = first;
        if t <= previous.0 {
            return previous.1[channel];
        }
        for key in rest {
            if t <= key.0 {
                let span = key.0 - previous.0;
                let share = if span > 0.0 { (t - previous.0) / span } else { 1.0 };
                let (a, b) = (previous.1[channel], key.1[channel]);
                return a + (b - a) * share;
            }
            previous = key;
        }
        previous.1[channel]
    }

    /// The keys as a document spells a curve: `[(0.0, 0.05), (1.0, 0.0)]`, a colour `(4.5, 3.6, 2.2)`.
    #[must_use]
    pub fn literal(&self) -> String {
        let keys: Vec<String> = self
            .keys
            .iter()
            .map(|(t, value)| match value.as_slice() {
                [one] => format!("({t:?}, {one:?})"),
                many => {
                    let parts: Vec<String> = many.iter().map(|part| format!("{part:?}")).collect();
                    format!("({t:?}, ({}))", parts.join(", "))
                }
            })
            .collect();
        format!("[{}]", keys.join(", "))
    }

    /// Key `key` moved to time `t` with `value`, or why not: a key past its neighbour, a time outside 0 to 1, a value
    /// that isn't finite or isn't the curve's width.
    pub fn moved(&self, key: usize, t: f32, value: &[f32]) -> Result<Self, String> {
        let Some(old) = self.keys.get(key) else {
            return Err(format!("the curve has no key {key}: it has {}", self.keys.len()));
        };
        check(t, value, self.width())?;
        if (old.0.to_bits(), &old.1) == (t.to_bits(), &value.to_vec()) {
            return Err("the key is there already".to_owned());
        }
        if let Some(before) = key.checked_sub(1).and_then(|before| self.keys.get(before))
            && t < before.0
        {
            return Err(format!("{t} is before the key before it, at {}: a key keeps its place", before.0));
        }
        if let Some(after) = self.keys.get(key + 1)
            && t > after.0
        {
            return Err(format!("{t} is past the key after it, at {}: a key keeps its place", after.0));
        }
        let mut keys = self.clone();
        keys.keys[key] = (t, value.to_vec());
        Ok(keys)
    }

    /// A key added at time `t` with the value the curve has there, so its shape holds, and where it went; or why not:
    /// a curve with no keys (a layer that only bends has no colour), a curve of [`MAX_KEYS`] already, or a time
    /// outside 0 to 1. A key at a time a key has goes before the first key there: at a step, the curve reads the
    /// earlier key's value at the step itself, which the new key holds, and the step stays where it was.
    pub fn added(&self, t: f32) -> Result<(Self, usize), String> {
        if self.keys.is_empty() {
            return Err("the curve has no keys to shape a new one by: this layer draws no light, so give it a colour \
                 first"
                .to_owned());
        }
        if self.keys.len() >= MAX_KEYS {
            return Err(format!("a curve holds at most {MAX_KEYS} keys"));
        }
        let value = self.sample(t);
        check(t, &value, self.width())?;
        let at = self.keys.iter().position(|(time, _)| *time >= t).unwrap_or(self.keys.len());
        let mut keys = self.clone();
        keys.keys.insert(at, (t, value));
        Ok((keys, at))
    }

    /// Key `key` taken out, or why not: it's the curve's last.
    pub fn removed(&self, key: usize) -> Result<Self, String> {
        if key >= self.keys.len() {
            return Err(format!("the curve has no key {key}: it has {}", self.keys.len()));
        }
        if self.keys.len() == 1 {
            return Err("a curve needs at least one key".to_owned());
        }
        let mut keys = self.clone();
        keys.keys.remove(key);
        Ok(keys)
    }

    /// Key `key`'s time as a drag writes it: `t` held between its neighbours' times and to 0 to 1, at a thousandth.
    #[must_use]
    pub fn dragged_time(&self, key: usize, t: f32) -> f32 {
        let low = key.checked_sub(1).and_then(|before| self.keys.get(before)).map_or(0.0, |key| key.0);
        let high = self.keys.get(key + 1).map_or(1.0, |key| key.0);
        let t = ((t * 1000.0).round() / 1000.0).clamp(0.0, 1.0);
        t.clamp(low, high.max(low))
    }
}

/// Why `t` and `value` can't be a key of a curve `width` numbers wide, if they can't.
fn check(t: f32, value: &[f32], width: usize) -> Result<(), String> {
    if !(0.0..=1.0).contains(&t) {
        return Err(format!("a key's time is from 0 to 1, not {t}"));
    }
    if value.len() != width {
        return Err(format!("a key of this curve has {width} numbers, not {}", value.len()));
    }
    if value.iter().any(|part| !part.is_finite()) {
        return Err("a key's value is a number".to_owned());
    }
    Ok(())
}

/// The tier's name as the pane's picker shows it, with the effects' budget beside it.
#[must_use]
pub fn budget_line(tier: TierId) -> String {
    let budget = sapphire_stage::vfx::budget(tier);
    format!(
        "{}: at most {} particles, {} meshes, {} decals, {} bends",
        tier.name(),
        budget.max_particles,
        budget.max_meshes,
        budget.max_decals,
        budget.max_distortions
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size() -> Keys {
        Keys::of(&[(0.0, 0.04), (0.2, 0.24), (1.0, 0.07)])
    }

    /// A curve writes as a document spells it, one number or three.
    #[test]
    fn a_curve_writes_as_its_file_spells_it() {
        assert_eq!(size().literal(), "[(0.0, 0.04), (0.2, 0.24), (1.0, 0.07)]");
        let color = Keys::of_color(&[(0.0, [4.5, 3.6, 2.2]), (1.0, [2.4, 1.1, 0.4])]);
        assert_eq!(color.literal(), "[(0.0, (4.5, 3.6, 2.2)), (1.0, (2.4, 1.1, 0.4))]");
    }

    /// A key moves between its neighbours, onto one but not past it, within 0 to 1.
    #[test]
    fn a_key_moves_between_its_neighbours() {
        let keys = size();
        let moved = keys.moved(1, 0.5, &[0.3]).expect("between");
        assert_eq!(moved.keys[1], (0.5, vec![0.3]));
        assert!(keys.moved(1, 1.0, &[0.3]).is_ok(), "onto a neighbour");
        assert!(keys.moved(1, 1.01, &[0.3]).is_err());
        assert!(keys.moved(2, 0.1, &[0.3]).unwrap_err().contains("before"));
        assert!(keys.moved(0, 0.3, &[0.3]).unwrap_err().contains("past"));
        assert!(keys.moved(1, 0.5, &[f32::NAN]).is_err());
        assert!(keys.moved(1, 0.5, &[0.1, 0.2, 0.3]).is_err(), "one number");
        assert!(keys.moved(3, 0.5, &[0.3]).is_err());
        assert_eq!(keys.dragged_time(1, 0.9), 0.9);
        assert_eq!(keys.dragged_time(1, 1.4), 1.0);
        assert_eq!(keys.dragged_time(1, -0.2), 0.0);
        assert_eq!(keys.dragged_time(1, 0.12345), 0.123);
    }

    /// A key added keeps the curve's shape, goes in its place, and a ninth is refused; the last key stays.
    #[test]
    fn keys_are_added_up_to_eight_and_the_last_stays() {
        let keys = size();
        let (added, at) = keys.added(0.6).expect("room");
        assert_eq!(at, 2);
        assert!((added.keys[2].1[0] - keys.sample(0.6)[0]).abs() < 1e-6);
        for t in [0.0, 0.3, 0.5, 0.7, 1.0] {
            assert!((added.sample(t)[0] - keys.sample(t)[0]).abs() < 1e-6, "the shape holds at {t}");
        }
        let mut full = keys.clone();
        while full.keys.len() < MAX_KEYS {
            full = full.added(0.9).expect("room").0;
        }
        assert!(full.added(0.5).unwrap_err().contains("at most 8"));
        assert!(keys.added(1.5).is_err());
        let one = Keys::of(&[(0.0, 1.0)]);
        assert!(one.removed(0).unwrap_err().contains("at least one"));
        assert_eq!(keys.removed(1).expect("three").keys.len(), 2);
    }

    /// A key added at a step's time goes before the step, so the curve reads as it did either side of it; a curve
    /// with no keys takes none.
    #[test]
    fn a_key_added_at_a_step_keeps_the_step_and_an_empty_curve_takes_none() {
        let step = Keys::of(&[(0.0, 1.0), (0.5, 1.0), (0.5, 4.0), (1.0, 4.0)]);
        let (added, at) = step.added(0.5).expect("room");
        assert_eq!(at, 1);
        assert_eq!(added.keys[1], (0.5, vec![1.0]));
        for t in [0.0, 0.25, 0.49, 0.5, 0.51, 0.75, 1.0] {
            assert_eq!(added.sample(t), step.sample(t), "the shape holds at {t}");
        }
        let empty = Keys::of_color(&[]);
        assert_eq!(empty.sample(0.5), vec![0.0; 3]);
        assert_eq!(empty.at(0.5, 2), 0.0);
        assert!(empty.added(0.5).unwrap_err().contains("no keys"));
    }

    /// A number of the value at a time, worked out with nothing allocated, is the effects crate's sample of it, at
    /// each key's time (a step's included) and between them.
    #[test]
    fn a_curves_number_at_a_time_is_the_effects_crates() {
        let color = Keys {
            keys: vec![
                (0.0, vec![4.5, 3.6, 2.2]),
                (0.4, vec![1.0, 2.0, 0.0]),
                (0.4, vec![0.0, 0.5, 1.0]),
                (1.0, vec![2.4, 1.1, 0.4]),
            ],
            color: true,
        };
        let number = Keys::of(&[(0.0, 0.04), (0.2, 0.24), (1.0, 0.07)]);
        for keys in [&color, &number] {
            let between = (0..=64).map(|sample| sample as f32 / 64.0 * 1.2 - 0.1);
            for t in between.chain(keys.keys.iter().map(|(t, _)| *t)) {
                let whole = keys.sample(t);
                for (channel, value) in whole.iter().enumerate() {
                    assert_eq!(keys.at(t, channel), *value, "at {t}, channel {channel}");
                }
            }
        }
    }

    /// A mesh layer's erosion and bend strength are curves of its own (schema 4), when it has them.
    #[test]
    fn a_mesh_lists_its_erosion_and_its_bend() {
        let library = EffectLibrary::default_effects();
        let scorch = library.effect(library.find("scorch_mark").expect("shipped")).expect("there");
        let names = |at: usize| -> Vec<&str> {
            Layer::Mesh(at).curves(scorch).iter().map(|(name, ..)| *name).collect()
        };
        let bends: Vec<usize> =
            (0..scorch.meshes.len()).filter(|at| scorch.meshes[*at].distortion.is_some()).collect();
        assert!(!bends.is_empty(), "scorch_mark bends");
        for at in bends {
            assert!(names(at).contains(&"Strength"), "{:?}", names(at));
        }
        let eroding = library
            .effects()
            .iter()
            .flat_map(|effect| effect.meshes.iter().enumerate().map(move |(at, mesh)| (effect, at, mesh)))
            .find(|(.., mesh)| mesh.erosion.is_some());
        let (effect, at, _) = eroding.expect("a shipped mesh erodes");
        assert!(Layer::Mesh(at).curves(effect).iter().any(|(name, ..)| *name == "Erosion"));
    }

    /// Every shipped layer's numbers and keys are within the bounds the pane holds a drag to: none is narrower
    /// than the library's check, or a drag would move a number the library allows.
    #[test]
    fn the_shipped_layers_are_within_their_bounds() {
        let library = EffectLibrary::default_effects();
        for effect in library.effects() {
            for layer in Layer::all(effect) {
                for (name, _, value, bounds) in layer.numbers(effect) {
                    assert_eq!(bounds.clamp(value), value, "{} {name}: {value} in {bounds:?}", effect.name);
                }
                for (name, _, keys, bounds) in layer.curves(effect) {
                    for (key, (_, value)) in keys.keys.iter().enumerate() {
                        let held = bounds.of(key, keys.keys.len());
                        assert!(
                            value.iter().all(|part| held.clamp(*part) == *part),
                            "{} {name}",
                            effect.name
                        );
                    }
                }
            }
        }
        assert_eq!(Bounds::new(0.001, 0.0005), Bounds { low: 0.001, high: 0.001 }, "never upside down");
        assert_eq!(Bounds::SHARE.clamp(1.4), 1.0);
        assert_eq!(Bounds::NOT_NEGATIVE.clamp(-0.2), 0.0);
    }

    /// The pane names the library's effect, or the first; the playhead loops.
    #[test]
    fn the_view_plays_an_effect_on_a_loop() {
        let library = Arc::new(EffectLibrary::default_effects());
        let mut view = EffectsView::default();
        assert_eq!(view.effect_at(Arc::clone(&library)).effect, library.effects()[0].name);
        view.effect = Some("dust_puff".to_owned());
        view.ticks = 100;
        let at = view.effect_at(Arc::clone(&library));
        assert_eq!((at.effect.as_str(), at.ticks), ("dust_puff", 100));
        assert_eq!(view.played(30), 10);
        view.effect = Some("gone".to_owned());
        assert_eq!(view.effect_of(&library).0, 0, "a name it hasn't plays the first");
    }

    /// A shipped effect with forces, a ground and events says so, read only.
    #[test]
    fn what_schema_5_adds_shows() {
        let library = EffectLibrary::default_effects();
        let spark = library.effect(library.find("spark_bounce").expect("shipped")).expect("there");
        let lines = unedited(spark);
        assert!(lines.iter().any(|line| line.contains("a ground")), "{lines:?}");
        let burst = library.effect(library.find("spark_burst").expect("shipped")).expect("there");
        assert!(unedited(burst).iter().any(|line| line.contains("events")));
        let hit = library.effect(library.find("hit_spark").expect("shipped")).expect("there");
        assert!(unedited(hit).is_empty());
        assert_eq!(Layer::all(hit).len(), hit.emitters.len());
    }
}
