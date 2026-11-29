//! The wardrobe (M6 W19): the character's kind in another of its looks, a costume or skin variant its playable
//! document lists. The wardrobe's screen is documents (`content/ui/wardrobe.ui.ron`, its rows in
//! `content/ui/menus.ron`), each row a [`MenuCommand::Wear`](game_ui::menus::MenuCommand::Wear) by the look's
//! place in the kind's list. The show only hears it ([`GameShow::take_wear`]); whoever holds the stage wears it
//! here, between frames, and the game keeps it in the save ([`Game::wear`](crate::game::Game::wear)), which a
//! game standing again puts on ([`wear_saved_look`]).
//!
//! A look is drawing alone: the simulation reads no look, so wearing one moves no checksum, and what it draws
//! through was prewarmed with the packs' pipeline keys, so wearing one builds no pipeline.

use sapphire_serialize::AssetId;
use sapphire_stage::{FrameHooks, Stage};

use crate::LOG_TARGET;
use crate::show::GameShow;

/// The look the wardrobe last asked for, worn by the character's kind and kept in the save. Does nothing
/// unless a row asked since this was last called. A place past the kind's list, or a look that doesn't load,
/// leaves the kind in what it wore, and says so in the log.
pub fn follow_wardrobe<H: FrameHooks<GameShow>>(stage: &mut Stage<GameShow, H>) {
    let Some(place) = stage.show.take_wear() else { return };
    let Some(kind) = stage.content.character_kind() else { return };
    let looks = stage.content.playable(kind).map_or(&[][..], |playable| &playable.looks);
    let Some(look) = look_at(looks, place) else {
        tracing::warn!(target: LOG_TARGET, %kind, place, "the wardrobe asked for a look the kind doesn't list");
        return;
    };
    match stage.wear(kind, look) {
        Ok(()) => {
            // A party's members of the kind draw it too, so a swap keeps it.
            stage.show.shown.fight.show.follow_look(&mut stage.scene, &stage.content, stage.character);
            stage.show.keep_look(kind, look);
        }
        Err(error) => tracing::warn!(target: LOG_TARGET, %error, "the wardrobe's look isn't worn"),
    }
}

/// The look the save keeps for the character's kind, worn: as the game stands, whose content loads every kind
/// in its own. Nothing if the save keeps none, or there's no save.
pub fn wear_saved_look<H: FrameHooks<GameShow>>(stage: &mut Stage<GameShow, H>) {
    let Some(kind) = stage.content.character_kind() else { return };
    let saved = stage.show.game().and_then(|game| game.progress()).and_then(|progress| progress.look(kind));
    if saved.is_none() || stage.content.worn(kind) == saved {
        return;
    }
    match stage.wear(kind, saved) {
        Ok(()) => stage.show.shown.fight.show.follow_look(&mut stage.scene, &stage.content, stage.character),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "the saved look isn't worn, so the kind wears its own");
        }
    }
}

/// The look the wardrobe's row at `place` names for the playable kind whose looks are `looks`: 0 its own.
#[must_use]
pub fn look_at(looks: &[AssetId], place: u8) -> Option<Option<AssetId>> {
    match usize::from(place).checked_sub(1) {
        None => Some(None),
        Some(index) => looks.get(index).copied().map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rows_place_names_the_kinds_own_look_or_one_it_lists() {
        let (dusk, dawn) = (AssetId::from_bytes([1; 16]), AssetId::from_bytes([2; 16]));
        let looks = [dusk, dawn];
        assert_eq!(look_at(&looks, 0), Some(None), "its own");
        assert_eq!(look_at(&looks, 1), Some(Some(dusk)));
        assert_eq!(look_at(&looks, 2), Some(Some(dawn)));
        assert_eq!(look_at(&looks, 3), None, "past its list");
        assert_eq!(look_at(&[], 0), Some(None), "a kind with no looks still has its own");
    }
}
