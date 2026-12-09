//! Photo mode's screen (M6 W18): what its rows ask ([`PhotoAsk`]) and what its document's paths read
//! ([`PhotoModel`]). The screen is documents (`content/ui/photo.ui.ron`, its rows in `content/ui/menus.ron`),
//! opened from the pause and shown alone, so neither the pause nor the HUD draws under it. What each choice
//! means for the stage, and the picture it takes, are the game flow's (`game_flow::photo`): this only names
//! them.

use bevy_reflect::Reflect;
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
/// what the last picture came to, `photo-saved-<none|saving|done|failed>`.
#[derive(Clone, Debug, PartialEq, Eq, Reflect)]
pub struct PhotoModel {
    pub distance: String,
    pub focus: String,
    pub look: String,
    pub hour: String,
    pub weather: String,
    pub expression: String,
    /// `none` until a picture is taken, then `done` or `failed`.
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
