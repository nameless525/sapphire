//! The look's terms on a stage (M6 N5): stepped timing and banded light laid over a copy of the shipped library,
//! whose effects the cue rows play take neither (the presets at its end, M6 N11, take both), so the fight that ships
//! draws as it did.
//!
//! - **The placeholder map's terms** ([`lay_placeholder_terms`]): every emitter [`PLACEHOLDER_SHEETS`] paints, on
//!   twos, and of those the lit ones (the dust's puffs) in banded light. A development build's `--effect-terms on`
//!   lays them over `--effect-sheets on`'s map, the arm of the kill line's probe that prices the terms against the
//!   sheets alone.
//! - **Banded dust** ([`lay_banded_dust`]): the dust's puffs in banded light, as shapes, grown so their bands read,
//!   for the `banded-dust` show and the `vfx-banded-dust` golden.
//! - **Banded petals** ([`lay_banded_petals`], M6 N7): the shipped petals, mesh particles, in banded light, for the
//!   `mesh-particles` show and the `vfx-mesh-particles` goldens.

use sapphire_vfx::{EffectLibrary, Light, Stepping};

use super::PLACEHOLDER_SHEETS;

/// The effect `banded-dust` plays, and its lit emitter.
const DUST: (&str, &str) = ("dust_puff", "puff");

/// Gives emitter `emitter` of effect `effect` of `library` banded light if it's lit, else its own, and `step`: whether
/// it has one and took them (`set_look` refuses either on a stateless emitter).
fn lay(library: &mut EffectLibrary, (effect, emitter): (&str, &str), step: Option<Stepping>) -> bool {
    let Some(id) = library.find(effect) else { return false };
    let Some((place, light)) = library.effect(id).and_then(|effect| {
        let place = effect.emitters.iter().position(|e| e.name == emitter)?;
        Some((place, effect.emitters[place].light))
    }) else {
        return false;
    };
    let light = if light == Light::Lit { Light::Banded } else { light };
    library.set_look(id, place, light, step)
}

/// Lays the placeholder map's terms over `library`: each emitter [`PLACEHOLDER_SHEETS`] paints on twos, the lit ones
/// banded. How many it laid.
pub fn lay_placeholder_terms(library: &mut EffectLibrary) -> usize {
    PLACEHOLDER_SHEETS
        .iter()
        .filter(|&&(effect, emitter, _)| lay(library, (effect, emitter), Some(Stepping::Twos)))
        .count()
}

/// Lays banded light on the shipped `petal_burst`'s petals (M6 N7), the `mesh-particles` show's: mesh particles in
/// the key light's painted bands by each face. `false`, changing nothing, if the library has no such emitter.
pub fn lay_banded_petals(library: &mut EffectLibrary) -> bool {
    library.find("petal_burst").is_some_and(|petals| library.set_look(petals, 0, Light::Banded, None))
}

/// How much bigger the `banded-dust` show's puffs are than the shipped ones, and how much of them shows at their
/// most: enough for a puff to cover the pixels its three bands and its rim need to read in a golden.
const SHOWN_DUST: (f32, f32) = (3.0, 0.9);

/// Lays banded light on the shipped dust's puffs, on ones as they ship, grown by [`SHOWN_DUST`] so the bands read:
/// whether it found them and they took it.
pub fn lay_banded_dust(library: &mut EffectLibrary) -> bool {
    if !lay(library, DUST, None) {
        return false;
    }
    let mut effects = library.effects().to_vec();
    let puffs = effects
        .iter_mut()
        .filter(|effect| effect.name == DUST.0)
        .flat_map(|effect| &mut effect.emitters)
        .filter(|emitter| emitter.name == DUST.1);
    for puff in puffs {
        let (grown, shown) = SHOWN_DUST;
        puff.size_scale = (puff.size_scale.0 * grown, puff.size_scale.1 * grown);
        let most = puff.alpha.0.iter().map(|&(_, alpha)| alpha).fold(0.0, f32::max).max(1e-3);
        for (_, alpha) in &mut puff.alpha.0 {
            *alpha *= shown / most;
        }
    }
    match EffectLibrary::new(effects) {
        Ok(grown) => {
            *library = grown;
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use sapphire_vfx::EffectId;

    use super::*;

    /// The emitter `emitter` of `effect`, as `library` has it.
    fn emitter<'a>(library: &'a EffectLibrary, effect: &str, emitter: &str) -> &'a sapphire_vfx::EmitterDesc {
        let id: EffectId = library.find(effect).expect("an effect");
        let effect = library.effect(id).expect("its effect");
        effect.emitters.iter().find(|e| e.name == emitter).expect("its emitter")
    }

    /// Every row of the map lands on the shipped library, whose effects but the presets (M6 N11, drawn in both terms
    /// and played by no cue row) take neither term (but N6's `arc_beam`, on twos, which no move plays); the lit puffs
    /// alone go banded, and nothing but the terms moves.
    #[test]
    fn the_terms_land_on_the_maps_emitters_and_nothing_else() {
        let all = EffectLibrary::default_effects();
        let older = all.effects().iter().filter(|effect| {
            !sapphire_vfx::presets::PRESETS.iter().any(|(preset, _)| *preset == effect.name)
        });
        let shipped = EffectLibrary::new(older.cloned().collect()).expect("the older effects alone");
        assert!(!shipped.has_banded(), "the shipped effects the cue rows play take no banded light");
        let stepped = |library: &EffectLibrary| {
            library
                .effects()
                .iter()
                .filter(|effect| effect.name != "arc_beam")
                .flat_map(|effect| &effect.emitters)
                .filter(|e| e.step.is_some())
                .count()
        };
        assert_eq!(stepped(&shipped), 0, "nor stepped timing");
        let mut laid = shipped.clone();
        assert_eq!(lay_placeholder_terms(&mut laid), PLACEHOLDER_SHEETS.len());
        assert_eq!(stepped(&laid), PLACEHOLDER_SHEETS.len());
        assert!(laid.has_banded());
        assert_eq!(emitter(&laid, "dust_puff", "puff").light, Light::Banded);
        assert_eq!(emitter(&laid, "hit_spark", "flash").light, Light::Emissive, "light stays light");
        // Nothing but the terms moved.
        for (effect, name, _) in PLACEHOLDER_SHEETS {
            let id = laid.find(effect).expect("an effect");
            let place = laid.effect(id).and_then(|e| e.emitters.iter().position(|e| e.name == name));
            let light = emitter(&shipped, effect, name).light;
            assert!(laid.set_look(id, place.expect("an emitter"), light, None));
        }
        assert_eq!(laid, shipped);
    }

    #[test]
    fn banded_dust_bands_the_puffs_alone() {
        let shipped = EffectLibrary::default_effects();
        let mut laid = shipped.clone();
        assert!(lay_banded_dust(&mut laid));
        assert_eq!(emitter(&laid, "dust_puff", "puff").light, Light::Banded);
        let (puff, plain) = (emitter(&laid, "dust_puff", "puff"), emitter(&shipped, "dust_puff", "puff"));
        assert_eq!(puff.step, None);
        assert_eq!(puff.size_scale, (plain.size_scale.0 * SHOWN_DUST.0, plain.size_scale.1 * SHOWN_DUST.0));
        assert!(
            puff.alpha.0.iter().any(|&(_, alpha)| (alpha - SHOWN_DUST.1).abs() < 1e-6),
            "{:?}",
            puff.alpha
        );
        // Nothing else moved.
        let others = |library: &EffectLibrary| {
            library.effects().iter().filter(|effect| effect.name != "dust_puff").cloned().collect::<Vec<_>>()
        };
        assert_eq!(others(&laid), others(&shipped));
    }
}
