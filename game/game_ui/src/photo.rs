//! Photo mode's screen (M6 W18): what its rows ask ([`PhotoAsk`]) and what its document's paths read
//! ([`PhotoModel`]). The screen is documents (`content/ui/photo.ui.ron`, its rows in `content/ui/menus.ron`),
//! opened from the pause and shown alone, so neither the pause nor the HUD draws under it. What each choice
//! means for the stage, and the picture it takes, are the game flow's (`game_flow::photo`): this only names
//! them.

use bevy_reflect::Reflect;
use sapphire_math::Vec2;
use sapphire_ui::{UiPointer, UiPointerKind, UiPointerPhase, UiTree};
use serde::{Deserialize, Serialize};

/// What a photo mode row asks: each but [`Self::Capture`] steps one choice on to its next, round to its first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PhotoAsk {
    /// The camera an eighth of a turn round the character.
    Turn,
    /// How far the camera stands from the character.
    Distance,
    /// Where the picture is sharp: depth of field's focus.
    Focus,
    /// The grade over the world's.
    Look,
    /// The hour.
    Hour,
    /// The weather.
    Weather,
    /// The character's expression.
    Expression,
    /// Takes the picture.
    Capture,
}

/// What photo mode's document reads: each choice's key, `photo-<row>-<name>`, which its row's value shows, and
/// what the last picture came to, `photo-saved-<none|touch|saving|done|private|failed>`.
#[derive(Clone, Debug, PartialEq, Eq, Reflect)]
pub struct PhotoModel {
    pub distance: String,
    pub focus: String,
    pub look: String,
    pub hour: String,
    pub weather: String,
    pub expression: String,
    /// `none` or `touch` until a picture is taken, then `done` or `failed`.
    pub saved: String,
}

impl Default for PhotoModel {
    /// What the screen shows as it opens: every choice as the world has it.
    fn default() -> Self {
        Self {
            distance: "photo-distance-middle".to_owned(),
            focus: "photo-focus-off".to_owned(),
            look: "photo-look-world".to_owned(),
            hour: "photo-hour-now".to_owned(),
            weather: "photo-weather-now".to_owned(),
            expression: "photo-expression-own".to_owned(),
            saved: "photo-saved-none".to_owned(),
        }
    }
}

impl PhotoModel {
    /// Shows the choice `name` of `row` in `field`, as the key `photo-<row>-<name>`: nothing written when it's
    /// already there, and nothing allocated once the field has held a key as long.
    pub fn show(field: &mut String, row: &str, name: &str) {
        let shown = field
            .strip_prefix("photo-")
            .and_then(|rest| rest.strip_prefix(row))
            .and_then(|rest| rest.strip_prefix('-'));
        if shown != Some(name) {
            field.clear();
            for part in ["photo-", row, "-", name] {
                field.push_str(part);
            }
        }
    }
}

/// A drag that started on the picture stays with it, even when crossing the panel.
#[derive(Debug, Default)]
pub(crate) struct Orbit(Option<(u32, Vec2)>);

impl Orbit {
    pub fn update(&mut self, tree: &UiTree, pointers: &[UiPointer]) -> Vec2 {
        let mut turn = Vec2::ZERO;
        for pointer in pointers.iter().filter(|pointer| pointer.kind == UiPointerKind::Touch) {
            if let Some((id, last)) = &mut self.0 {
                if *id == pointer.id {
                    if pointer.phase != UiPointerPhase::Cancel {
                        turn += pointer.position - *last;
                        *last = pointer.position;
                    }
                    if matches!(pointer.phase, UiPointerPhase::Cancel | UiPointerPhase::Up) {
                        self.0 = None;
                    }
                }
            } else if pointer.phase == UiPointerPhase::Down
                && let Some(panel) = tree.find("panel")
                && !tree.screen_rect(panel).contains(pointer.position)
            {
                self.0 = Some((pointer.id, pointer.position));
            }
        }
        turn
    }
}
