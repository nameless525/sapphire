//! The `library-*` shows (M6 N11): each of the shipped preset library's three sets (`sapphire_vfx::presets`) laid
//! out round the character, for its golden and for looking at them. Combat's and magic's presets end by themselves,
//! so each is laid again every [`PERIOD`], at a tick such that on each period's [`MOMENT`] every one stands at the age
//! it reads best at; the goldens capture there. The world's loop, so each is placed once at the start, in a breeze.

use sapphire_math::Vec3;
use sapphire_vfx::presets::{self, PresetSet};
use sapphire_vfx::{EffectId, EffectLibrary, Light, Placement, WindSample};

/// How often combat's and magic's presets are laid again, in ticks.
pub(super) const PERIOD: u32 = 120;
/// The tick of each period at which every one of them stands at its [`Laid::age`]: the goldens' 150 is the second
/// period's.
pub(super) const MOMENT: u32 = 30;

/// The world set's breeze: across the view from the camera's left, as the `forces` show's.
pub(super) const BREEZE: WindSample = WindSample { velocity: Vec3::new(1.2, 0.0, 0.3) };

/// Where a preset is laid, and how.
#[derive(Clone, Copy, Debug)]
pub(super) struct Laid {
    pub name: &'static str,
    pub at: Vec3,
    /// Its turn about +Y, radians: a dash runs across the view, breath toward the camera.
    pub turn: f32,
    /// Where its beams reach, if it has any.
    pub target: Option<Vec3>,
    /// Its age at the period's [`MOMENT`], in ticks: when it reads best (the world's ignore it).
    pub age: u32,
    /// What multiplies its coloured layers (`VfxWorld::set_tint`, M6 N15): combat's presets are written near white,
    /// for whoever strikes to colour, so the show lends them two fighters' elements. White leaves a preset's own.
    pub tint: Vec3,
}

/// The two elements the combat set is shown in: a cool one, the blade's, and a warm one, a foe's.
const COOL: Vec3 = Vec3::new(0.16, 0.67, 1.0);
const WARM: Vec3 = Vec3::new(1.0, 0.2, 0.04);

impl Laid {
    pub(super) fn placement(&self) -> Placement {
        let placement = Placement::turned(self.at, sapphire_math::det::quat_from_rotation_y(self.turn));
        match self.target {
            Some(target) => placement.with_target(target),
            None => placement,
        }
    }
}

const fn laid(name: &'static str, at: Vec3, age: u32) -> Laid {
    Laid { name, at, turn: 0.0, target: None, age, tint: Vec3::ONE }
}

const fn tinted(tint: Vec3, laid: Laid) -> Laid {
    Laid { tint, ..laid }
}

/// The camera stands on +Z looking along -Z, the character at the origin facing it.
const COMBAT: [Laid; 8] = [
    tinted(WARM, laid("impact_spark", Vec3::new(-0.75, 1.35, -0.9), 6)),
    // Round the character at blade height.
    tinted(COOL, laid("slash_crescent", Vec3::new(0.0, 0.0, -0.2), 8)),
    // Running across the view, right to left, behind the character.
    Laid {
        turn: -std::f32::consts::FRAC_PI_2,
        tint: COOL,
        ..laid("dash_streak", Vec3::new(1.2, 0.45, -2.2), 12)
    },
    tinted(COOL, laid("crit_burst", Vec3::new(0.95, 1.25, -1.3), 6)),
    tinted(COOL, laid("guard_shards", Vec3::new(-1.35, 0.0, -2.6), 14)),
    tinted(WARM, laid("parry_flash", Vec3::new(0.45, 1.75, -0.7), 4)),
    laid("step_dust", Vec3::new(0.55, 0.02, -1.0), 10),
    laid("land_dust", Vec3::new(1.45, 0.0, -3.0), 16),
];

const MAGIC: [Laid; 8] = [
    // Spread so no two additive presets stack in the picture: the charge and the fireball high either side, the
    // release's pillar far behind the character, the lance across the back above its head, the chain low on the
    // left, the shimmer against the hall's windows, and the rune circle on the ground in view behind it, at its right.
    laid("charge_up", Vec3::new(-1.5, 1.5, -2.0), 50),
    laid("charge_release", Vec3::new(0.0, 0.0, -7.0), 10),
    Laid { target: Some(Vec3::new(-0.6, 2.8, -4.0)), ..laid("beam_lance", Vec3::new(-2.4, 2.2, -4.0), 12) },
    Laid { target: Some(Vec3::new(-1.0, 1.0, -4.2)), ..laid("chain_tether", Vec3::new(-2.1, 0.3, -3.0), 20) },
    laid("fire_burst", Vec3::new(1.4, 1.9, -2.4), 12),
    laid("heat_shimmer", Vec3::new(-1.6, 0.0, -2.8), 60),
    // Round the character's body, and on the ground beside it.
    laid("spirit_orbit", Vec3::ZERO, 60),
    laid("rune_circle", Vec3::new(0.2, 0.01, -4.6), 45),
];

const WORLD: [Laid; 8] = [
    // The ground's presets stand back from the frame's bottom edge, each clear of the others (the camera looks a
    // little left of the character's line, so what stands farther back sits farther right), the mist against the
    // hall's dark front.
    laid("campfire", Vec3::new(-2.4, 0.0, -4.0), 0),
    laid("torch_flame", Vec3::new(1.3, 1.7, -3.4), 0),
    laid("chimney_smoke", Vec3::new(0.9, 2.4, -5.0), 0),
    laid("mist_bank", Vec3::new(-1.6, 0.8, -6.0), 0),
    laid("water_splash", Vec3::new(-0.5, 0.0, -3.0), 0),
    laid("petal_drift", Vec3::new(-1.5, 2.6, -2.0), 0),
    // At the character's mouth, out toward the camera.
    laid("cold_breath", Vec3::new(0.0, 1.55, 0.12), 0),
    laid("dust_devil", Vec3::new(1.3, 0.0, -5.0), 0),
];

/// Where `set`'s presets are laid, in the library's order.
pub(super) fn layout(set: PresetSet) -> &'static [Laid; 8] {
    match set {
        PresetSet::Combat => &COMBAT,
        PresetSet::Magic => &MAGIC,
        PresetSet::World => &WORLD,
    }
}

/// The world's own effects whose quads take banded light on threes since M6 N16, the presets' look, though no preset:
/// a character's breath. [`without_presets`] draws them lit and smooth, as they were.
pub(crate) const BANDED_WORLD: [&str; 2] = ["breath", "breath_faint"];

/// `library` without the preset library: what every older show plays, so what each declares and draws is what it
/// did before the presets were shipped (they're the library's last effects, so every older ID holds). The breath,
/// banded on threes since N16 ([`BANDED_WORLD`]), is lit and smooth in it as before, so no older show declares the
/// bands for it.
pub(crate) fn without_presets(library: &EffectLibrary) -> EffectLibrary {
    let older = library
        .names()
        .filter(|name| !presets::PRESETS.iter().any(|(preset, _)| preset == name))
        .filter_map(|name| library.find(name).and_then(|id| library.effect(id)).cloned())
        .map(|mut effect| {
            if BANDED_WORLD.contains(&effect.name.as_str()) {
                let banded = effect.emitters.iter_mut().filter(|emitter| emitter.light == Light::Banded);
                banded.for_each(|emitter| (emitter.light, emitter.step) = (Light::Lit, None));
            }
            effect
        })
        .collect();
    EffectLibrary::new(older).expect("the older effects are valid alone")
}

/// A `library-*` show: its set, its presets' IDs in the shipped library by [`layout`]'s order, and what it
/// declares, from the set's presets alone.
#[derive(Clone, Debug)]
pub(super) struct LibraryShow {
    pub set: PresetSet,
    pub effects: [EffectId; 8],
    /// Whether its presets play effect meshes or mesh particles, decals, bends and stateless particles, and banded
    /// sprites, meshes and strips (M6 N6b).
    pub meshes: bool,
    pub decals: bool,
    pub distortion: bool,
    pub stateless: bool,
    pub banded: bool,
    pub banded_meshes: bool,
    pub banded_strips: bool,
}

impl LibraryShow {
    pub(super) fn new(set: PresetSet, library: &EffectLibrary) -> Self {
        let effects = layout(set).map(|laid| library.find(laid.name).expect("a shipped preset"));
        let presets = effects.iter().map(|&id| library.effect(id).expect("an effect").clone()).collect();
        let set_alone = EffectLibrary::new(presets).expect("the presets are valid alone");
        Self {
            set,
            effects,
            meshes: set_alone.has_meshes(),
            decals: set_alone.has_decals(),
            distortion: set_alone.has_distortion(),
            stateless: set_alone.has_stateless(),
            banded: set_alone.has_banded(),
            banded_meshes: set_alone.has_banded_meshes(),
            banded_strips: set_alone.has_banded_strips(),
        }
    }

    /// The presets to lay on world tick `tick`, with where and their tints: combat's and magic's each at its period's
    /// tick, the world's all at the first.
    pub(super) fn laid_at(&self, tick: u32) -> impl Iterator<Item = (EffectId, Placement, Vec3)> + '_ {
        let world = self.set == PresetSet::World;
        layout(self.set).iter().zip(self.effects).filter_map(move |(laid, id)| {
            let due = if world { tick == 0 } else { (tick + laid.age) % PERIOD == MOMENT % PERIOD };
            due.then(|| (id, laid.placement(), laid.tint))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each set's layout lays the library's presets of that set, in its order, every one.
    #[test]
    fn each_layout_lays_its_sets_presets() {
        for set in [PresetSet::Combat, PresetSet::Magic, PresetSet::World] {
            let names: Vec<&str> = layout(set).iter().map(|laid| laid.name).collect();
            assert_eq!(names, presets::of(set).collect::<Vec<_>>(), "{set:?}");
            assert!(layout(set).iter().all(|laid| laid.age < PERIOD), "{set:?}");
        }
    }
}
