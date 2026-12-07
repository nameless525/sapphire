//! Painted sheets on a stage (M6 N4b): which levels a tier's effects atlas takes, what loading one gives, and the
//! placeholder map that shows N4a's generated sheets on the shipped library's emitters.
//!
//! **The placeholder map** ([`PLACEHOLDER_SHEETS`]) is a development tool, never content: the shipped library
//! names no sheet, so the fight that ships draws as it did, and the map lays the placeholders over a copy of it,
//! for `--vfx sheets` (the `vfx-sheets` golden) and a development build's `--effect-sheets on` (the `effect-sheets`
//! probe, sheets against shapes on the fight that ships). Its sparks' flashes show the spark burst, their streaks
//! the slash streak, and the dust's puffs the smoke puff, each its sheet in place of its shape with everything else
//! as shipped.

use sapphire_assets::AssetId;
use sapphire_assets::effect_sheet::AtlasTop;
use sapphire_render::quality::TierId;
use sapphire_render::{EffectAtlas, VfxSheet};
use sapphire_vfx::EffectLibrary;

/// The levels a tier's effects atlas takes: Mobile-Low's from 128², the rest from 256² (N4a's budgets).
pub fn atlas_top(tier: TierId) -> AtlasTop {
    match tier {
        TierId::MobileLow => AtlasTop::Half,
        TierId::DesktopHigh | TierId::DesktopLow | TierId::MobileHigh => AtlasTop::Whole,
    }
}

/// A library's effects atlas, loaded (`Content::load_effect_atlas`): the atlas, which its library lets go with it,
/// and each sheet's ID and where the atlas holds it, which its effects world shows them by.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedAtlas {
    pub atlas: EffectAtlas,
    pub sheets: Vec<(AssetId, VfxSheet)>,
}

/// N4a's placeholders in `content/effects/sheets/`, by their sources' IDs.
const SPARK_BURST: AssetId = AssetId::from_text("44d753af-3d0d-43f6-a82b-de85bd7ee7f5");
const SLASH_STREAK: AssetId = AssetId::from_text("3269bd9d-62b1-4efd-b166-c36e06347a09");
const SMOKE_PUFF: AssetId = AssetId::from_text("9a7b0e25-8891-4931-a16a-f9fc723da1d9");

/// The placeholder map (see the [module docs](self)): an effect of the shipped library, one of its emitters by
/// name, and the sheet laid on it.
pub const PLACEHOLDER_SHEETS: [(&str, &str, AssetId); 8] = [
    ("hit_spark", "flash", SPARK_BURST),
    ("cut_spark", "flash", SPARK_BURST),
    ("heavy_spark", "flash", SPARK_BURST),
    ("hit_spark", "sparks", SLASH_STREAK),
    ("cut_spark", "sparks", SLASH_STREAK),
    ("heavy_spark", "sparks", SLASH_STREAK),
    ("finish_burst", "sparks", SLASH_STREAK),
    ("dust_puff", "puff", SMOKE_PUFF),
];

/// Lays [`PLACEHOLDER_SHEETS`] over `library`, where it has the effect and the emitter: how many it laid.
pub fn lay_placeholder_sheets(library: &mut EffectLibrary) -> usize {
    let mut laid = 0;
    for (effect, emitter, sheet) in PLACEHOLDER_SHEETS {
        let Some(id) = library.find(effect) else { continue };
        let place =
            library.effect(id).and_then(|effect| effect.emitters.iter().position(|e| e.name == emitter));
        if let Some(place) = place {
            laid += usize::from(library.set_sheet(id, place, Some(sheet)));
        }
    }
    laid
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every row lands on the shipped library, which names no sheet of its own (the fight that ships draws as it
    /// did), and the map names only what the shipped content holds.
    #[test]
    fn the_map_lands_whole_on_the_shipped_library() {
        let shipped = EffectLibrary::default_effects();
        assert!(
            !shipped.has_sheets(),
            "the shipped library names no sheet: the fight that ships is unchanged"
        );
        let mut laid = shipped.clone();
        assert_eq!(lay_placeholder_sheets(&mut laid), PLACEHOLDER_SHEETS.len());
        assert_eq!(laid.sheets(), {
            let mut ids = vec![SPARK_BURST, SLASH_STREAK, SMOKE_PUFF];
            ids.sort();
            ids
        });
        // Nothing but the sheets moved.
        let mut cleared = laid.clone();
        for (effect, emitter, _) in PLACEHOLDER_SHEETS {
            let id = cleared.find(effect).expect("an effect");
            let place = cleared.effect(id).and_then(|e| e.emitters.iter().position(|e| e.name == emitter));
            assert!(cleared.set_sheet(id, place.expect("an emitter"), None));
        }
        assert_eq!(cleared, shipped);
        let content = concat!(env!("CARGO_MANIFEST_DIR"), "/../../content/effects/sheets");
        for (name, id) in
            [("spark_burst", SPARK_BURST), ("slash_streak", SLASH_STREAK), ("smoke_puff", SMOKE_PUFF)]
        {
            let meta = std::fs::read_to_string(format!("{content}/{name}.sheet.ron.meta")).expect("its meta");
            assert!(meta.contains(&id.to_string()), "{name}: {meta}");
        }
    }

    #[test]
    fn mobile_low_takes_its_atlas_from_half_the_size() {
        assert_eq!(atlas_top(TierId::MobileLow), AtlasTop::Half);
        for tier in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh] {
            assert_eq!(atlas_top(tier), AtlasTop::Whole, "{tier}");
        }
    }
}
