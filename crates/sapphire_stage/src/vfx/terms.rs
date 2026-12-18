//! The look's terms on a stage (M6 N5): stepped timing and banded light laid over a copy of the shipped library,
//! whose effects the cue rows play take no banded light, and of which a blow's sparks alone are on twos as shipped (M6
//! N15); the presets at its end (M6 N11) take both.
//!
//! - **The placeholder map's terms** ([`lay_placeholder_terms`]): every emitter [`PLACEHOLDER_SHEETS`] paints, on
//!   twos, and of those the lit ones (the dust's puffs) in banded light. A development build's `--effect-terms on`
//!   lays them over `--effect-sheets on`'s map, the arm of the kill line's probe that prices the terms against the
//!   sheets alone.
//! - **Banded dust** ([`lay_banded_dust`]): the dust's puffs in banded light, as shapes, grown so their bands read,
//!   for the `banded-dust` show and the `vfx-banded-dust` golden.
//! - **Banded petals** ([`lay_banded_petals`], M6 N7): the shipped petals, mesh particles, in banded light, for the
//!   `mesh-particles` show and the `vfx-mesh-particles` goldens.
//! - **Banded strips** ([`lay_banded_strips`], M6 N6b): every ribbon and beam in banded light, its colour made an
//!   albedo, the `banded-strips` probe's arm (a development build's `--strip-bands on`); and the `strip-banded`
//!   show's effects ([`strip_show`]), a sword's streak and the shipped arc, each beside its banded twin, for the
//!   `vfx-strip-banded` golden.

use sapphire_vfx::{Effect, EffectId, EffectLibrary, EmitterDesc, Light, Stepping};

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
    let Some(id) = library.find("petal_burst") else { return false };
    let Some(index) = library.effect(id).and_then(|effect| {
        effect.emitters.iter().position(|emitter| emitter.name == "petals" && emitter.render.is_mesh())
    }) else {
        return false;
    };
    library.set_look(id, index, Light::Banded, None)
}

/// How much bigger the `banded-dust` show's puffs are than the shipped ones, and how much of them shows at their
/// most: enough for a puff to cover the pixels its three bands and its rim need to read in a golden.
const SHOWN_DUST: (f32, f32) = (3.0, 0.9);

/// Lays banded light on the shipped dust's puffs, on ones as they ship, grown by [`SHOWN_DUST`] so the bands read:
/// whether it found them and they took it.
pub fn lay_banded_dust(library: &mut EffectLibrary) -> bool {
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
    let Ok(mut grown) = EffectLibrary::new(effects) else { return false };
    if !lay(&mut grown, DUST, None) {
        return false;
    }
    *library = grown;
    true
}

/// How much of a banded strip is light over what's behind it (`EmitterDesc::additive`), at most: lit, a strip is a
/// surface, so it mostly covers what's behind, and its bands read over a bright wall.
const BANDED_STRIP_ADDITIVE: f32 = 0.25;

/// Bands `emitter` if it's a strip, saying whether it did (M6 N6b): banded light, its colour an albedo (scaled so its
/// brightest channel over its life is at most 1, its hue kept: a strip's emissive colour blooms past 1) and at most
/// [`BANDED_STRIP_ADDITIVE`] light.
fn band_strip(emitter: &mut EmitterDesc) -> bool {
    if !emitter.render.is_strip() {
        return false;
    }
    emitter.light = Light::Banded;
    let brightest = emitter.color.0.iter().flat_map(|(_, color)| *color).fold(1.0, f32::max);
    for (_, color) in &mut emitter.color.0 {
        *color = color.map(|channel| channel / brightest);
    }
    emitter.additive = emitter.additive.min(BANDED_STRIP_ADDITIVE);
    true
}

/// Lays banded light on every strip of `library` (M6 N6b), as [`band_strip`] does: how many it banded, 0 leaving it
/// as it was. The `banded-strips` probe's arm, over the fight's library with `--vfx-ribbons on`'s strips.
pub fn lay_banded_strips(library: &mut EffectLibrary) -> usize {
    let mut effects = library.effects().to_vec();
    let banded =
        effects.iter_mut().flat_map(|effect| &mut effect.emitters).map(band_strip).filter(|&b| b).count();
    match EffectLibrary::new(effects) {
        Ok(laid) if banded > 0 => {
            *library = laid;
            banded
        }
        _ => 0,
    }
}

/// The `strip-banded` show's sword streak (M6 N6b): a ribbon whose effect's place the show swings round a circle, its
/// particles left where they're born, so it draws the path the blade's tip took over its last 0.3 s, narrowing to
/// its tail, as a sword's trail does.
const STREAK: &str = r#"(
    type: "sapphire::vfx::EffectLibrary",
    version: 5,
    data: (
        effects: [
            (
                name: "blade_streak",
                emitters: [
                    (
                        name: "streak",
                        spawn: Rate(per_second: 60.0, duration: 0.0),
                        lifetime: (0.3, 0.3),
                        size: [(0.0, 0.4)],
                        color: [(0.0, (1.6, 2.2, 3.2)), (1.0, (0.9, 1.4, 3.0))],
                        alpha: [(0.0, 1.0), (0.6, 0.9), (1.0, 0.0)],
                        render: Ribbon(width: [(0.0, 1.0), (1.0, 0.15)], uv: Stretch),
                    ),
                ],
            ),
        ],
    ),
)"#;

/// The effects the `strip-banded` show plays, appended to `library` (M6 N6b): the sword's streak ([`STREAK`]) and the
/// shipped `arc_beam`, emissive, then each one's banded twin ([`band_strip`], named with `_banded`). Their IDs in that
/// order, or `None` if `library` has no `arc_beam`.
pub(crate) fn strip_show(library: &mut EffectLibrary) -> Option<[EffectId; 4]> {
    let streak = EffectLibrary::from_ron(STREAK).ok()?.effects().first()?.clone();
    let arc = library.effect(library.find("arc_beam")?)?.clone();
    let twin = |effect: &Effect| {
        let mut twin = effect.clone();
        twin.name = format!("{}_banded", effect.name);
        twin.emitters.iter_mut().for_each(|emitter| {
            band_strip(emitter);
        });
        twin
    };
    let (banded_streak, banded_arc) = (twin(&streak), twin(&arc));
    let mut effects = library.effects().to_vec();
    effects.extend([streak, banded_streak, banded_arc]);
    *library = EffectLibrary::new(effects).ok()?;
    let id = |name: &str| library.find(name);
    Some([id("blade_streak")?, id("arc_beam")?, id("blade_streak_banded")?, id("arc_beam_banded")?])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The emitter `emitter` of `effect`, as `library` has it.
    fn emitter<'a>(library: &'a EffectLibrary, effect: &str, emitter: &str) -> &'a EmitterDesc {
        let id: EffectId = library.find(effect).expect("an effect");
        let effect = library.effect(id).expect("its effect");
        effect.emitters.iter().find(|e| e.name == emitter).expect("its emitter")
    }

    /// Every row of the map lands on the shipped library, whose effects but the presets (M6 N11, drawn in both terms)
    /// take no banded light, and no stepped timing but a blow's sparks, on twos (M6 N15), and N6's `arc_beam`, which no
    /// move plays; the lit puffs alone go banded, and nothing but the terms moves.
    #[test]
    fn the_terms_land_on_the_maps_emitters_and_nothing_else() {
        let all = EffectLibrary::default_effects();
        let shipped = crate::vfx::without_presets(&all);
        assert!(
            !shipped.has_banded() && !shipped.has_banded_strips(),
            "the shipped effects the cue rows play take no banded light"
        );
        let stepped = |library: &EffectLibrary| {
            library
                .effects()
                .iter()
                .filter(|effect| effect.name != "arc_beam")
                .flat_map(|effect| &effect.emitters)
                .filter(|e| e.step.is_some())
                .count()
        };
        let blows = ["hit_spark", "cut_spark", "heavy_spark", "finish_burst"];
        for blow in blows {
            assert_eq!(emitter(&shipped, blow, "sparks").step, Some(Stepping::Twos), "{blow}");
        }
        assert_eq!(stepped(&shipped), blows.len(), "and no other stepped timing");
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
            let (light, step) = (emitter(&shipped, effect, name).light, emitter(&shipped, effect, name).step);
            assert!(laid.set_look(id, place.expect("an emitter"), light, step));
        }
        assert_eq!(laid, shipped);
    }

    #[test]
    fn banded_petals_select_the_named_mesh_and_leave_other_emitters_alone() {
        let shipped = EffectLibrary::default_effects();
        let mut effects = shipped.effects().to_vec();
        let petals = effects.iter_mut().find(|effect| effect.name == "petal_burst").unwrap();
        let mut flash = emitter(&shipped, "dust_puff", "puff").clone();
        flash.name = "flash".into();
        petals.emitters.insert(0, flash.clone());
        let mut laid = EffectLibrary::new(effects.clone()).unwrap();
        assert!(lay_banded_petals(&mut laid));
        assert_eq!(emitter(&laid, "petal_burst", "flash"), &flash);
        assert_eq!(emitter(&laid, "petal_burst", "petals").light, Light::Banded);
        effects.iter_mut().find(|effect| effect.name == "petal_burst").unwrap().emitters.remove(1);
        let mut absent = EffectLibrary::new(effects).unwrap();
        assert!(!lay_banded_petals(&mut absent));
        assert_eq!(emitter(&absent, "petal_burst", "flash"), &flash);
    }

    #[test]
    fn an_oversize_dust_puff_keeps_its_original_light() {
        let mut effects = EffectLibrary::default_effects().effects().to_vec();
        let dust = effects.iter_mut().find(|effect| effect.name == DUST.0).unwrap();
        dust.emitters.iter_mut().find(|emitter| emitter.name == DUST.1).unwrap().size_scale.1 = f32::MAX;
        let mut library = EffectLibrary::new(effects.clone()).unwrap();
        assert!(!lay_banded_dust(&mut library));
        assert_eq!(library.effects(), effects);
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

    /// M6 N6b: the probe's arm bands every strip of the shipped library alone (N6's `energy_ribbon` stream and
    /// `arc_beam`'s arc and fork, and the presets' ribbons and beams, M6 N11), their colours albedos with their hues
    /// (each key scaled by one factor, its brightest over 1 brought to 1), and moves nothing else; the show appends its
    /// four effects, each banded twin as its emissive one but for its light, colour and share of light.
    #[test]
    fn banded_strips_band_the_strips_alone() {
        let shipped = EffectLibrary::default_effects();
        let strips: Vec<(&str, &str)> = (shipped.effects().iter())
            .flat_map(|effect| {
                let strips = effect.emitters.iter().filter(|emitter| emitter.render.is_strip());
                strips.map(|emitter| (effect.name.as_str(), emitter.name.as_str()))
            })
            .collect();
        for named in [("energy_ribbon", "stream"), ("arc_beam", "arc"), ("arc_beam", "fork")] {
            assert!(strips.contains(&named), "{named:?}");
        }
        let mut laid = shipped.clone();
        assert_eq!(lay_banded_strips(&mut laid), strips.len());
        assert!(laid.has_banded_strips(), "the strips banded");
        assert_eq!(
            laid.has_banded(),
            shipped.has_banded(),
            "strips alone: the quads' banded light as shipped"
        );
        for &(effect, name) in &strips {
            let (banded, plain) = (emitter(&laid, effect, name), emitter(&shipped, effect, name));
            assert_eq!(banded.light, Light::Banded, "{effect}");
            let brightest = |emitter: &EmitterDesc| {
                emitter.color.0.iter().flat_map(|(_, color)| *color).fold(0.0, f32::max)
            };
            let scale = brightest(plain).max(1.0);
            assert!(brightest(banded) <= 1.0 + 1e-6, "{effect}.{name}: {}", brightest(banded));
            for ((at, banded), (was_at, plain)) in banded.color.0.iter().zip(&plain.color.0) {
                assert_eq!(at, was_at, "{effect}.{name}");
                for (banded, plain) in banded.iter().zip(plain) {
                    assert!(
                        (banded - plain / scale).abs() < 1e-6,
                        "{effect}.{name}: {banded} against {plain}"
                    );
                }
            }
            assert_eq!(
                EmitterDesc {
                    light: plain.light,
                    color: plain.color.clone(),
                    additive: plain.additive,
                    ..banded.clone()
                },
                *plain
            );
        }
        // Without the presets' own banded quads (M6 N11), banding the strips bands no quad.
        let mut older = crate::vfx::without_presets(&shipped);
        assert!(lay_banded_strips(&mut older) > 0);
        assert!(older.has_banded_strips() && !older.has_banded(), "strips alone");
        // Every other emitter as it was.
        for (effect, before) in laid.effects().iter().zip(shipped.effects()) {
            for (now, was) in effect.emitters.iter().zip(&before.emitters) {
                if !was.render.is_strip() {
                    assert_eq!(now, was, "{}.{}: quads stay as they were", before.name, was.name);
                }
            }
        }
        let mut shown = shipped.clone();
        let [streak, arc, banded_streak, banded_arc] = strip_show(&mut shown).expect("the show's effects");
        assert_eq!(&shown.effects()[..shipped.effects().len()], shipped.effects(), "appended");
        for (plain, banded) in [(streak, banded_streak), (arc, banded_arc)] {
            let (plain, banded) = (shown.effect(plain).unwrap(), shown.effect(banded).unwrap());
            assert!(plain.emitters.iter().all(|e| e.light == Light::Emissive && e.render.is_strip()));
            assert!(banded.emitters.iter().all(|e| e.light == Light::Banded && e.additive <= 0.25));
        }
    }
}
