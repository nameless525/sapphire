//! The flow on the game's screens (M3 G1): what a menu's row asks of it, and what the title and the HUD show of
//! it. The screens know nothing of the flow: [`flow_command`] reads their [`MenuCommand`]s as its own
//! [`FlowCommand`]s, and [`show_title`] and [`show_hud`] fill their models from it.

use game_ui::menus::{GameMenus, HudModel, MenuCommand, MenuModel, MenuScreen, VoicePack};

use crate::flow::{Banner, Flow, FlowCommand};
use crate::game::SaveStatus;

/// What a menu's command asks of the flow: `None` for what's the interface's own (a setting moved), the
/// dialogue runner's (a line read, an answer chosen, which it ends with [`FlowCommand::DialogueEnded`]) or a
/// playtest's (a mark, M4 F1, whose resume reaches the flow as the pause's end), or the stage's (a look worn, M6 W19;
/// photo mode's choices and picture, M6 W18).
#[must_use]
pub const fn flow_command(command: MenuCommand) -> Option<FlowCommand> {
    Some(match command {
        MenuCommand::NewGame => FlowCommand::NewGame,
        MenuCommand::Continue => FlowCommand::Continue,
        MenuCommand::ToTitle => FlowCommand::ToTitle,
        MenuCommand::Skip => FlowCommand::Skip,
        MenuCommand::Pause => FlowCommand::Pause,
        MenuCommand::Resume => FlowCommand::Resume,
        MenuCommand::Leave => FlowCommand::Leave,
        MenuCommand::SettingsChanged
        | MenuCommand::DialogueNext
        | MenuCommand::DialogueChose(_)
        | MenuCommand::Mark
        | MenuCommand::FlashNoticeRead
        | MenuCommand::Wear(_)
        | MenuCommand::VoicePack
        | MenuCommand::FetchVoices
        | MenuCommand::DeleteVoices
        | MenuCommand::Photo(_) => {
            return None;
        }
    })
}

/// A banner's key in the HUD's strings.
#[must_use]
pub const fn banner_key(banner: Banner) -> &'static str {
    match banner {
        Banner::Checkpoint => "hud-banner-checkpoint",
        Banner::Victory => "hud-banner-victory",
        Banner::Defeat => "hud-banner-defeat",
    }
}

/// The menus as the flow has them: whether there's a run to continue, which the title shows. It allocates
/// nothing.
pub fn show_title(flow: &Flow, menus: &mut GameMenus) {
    menus.set_can_continue(flow.can_continue());
}

/// Use the usual title labels unless the player needs a recovery choice. With none to make, the title says so if the
/// boot's update lacked `room_short` bytes of room.
pub(crate) fn show_save(status: SaveStatus, retry: bool, room_short: Option<u64>, menus: &mut GameMenus) {
    if let Some(title) = menus.model_mut::<MenuModel>(MenuScreen::TITLE) {
        let notice = match status {
            SaveStatus::Ready | SaveStatus::Recovered if retry => "title-tagline-restart",
            SaveStatus::Ready if room_short.is_some() => "title-tagline-update-room",
            SaveStatus::Ready => "",
            SaveStatus::Recovered => "title-tagline-recovered",
            SaveStatus::Incompatible => "title-tagline-incompatible",
            SaveStatus::Damaged => "title-tagline-damaged",
            SaveStatus::Newer => "title-tagline-newer",
            SaveStatus::Unreadable => "title-tagline-unreadable",
            SaveStatus::Failed => "title-tagline-failed",
        };
        title.update_room_megabytes = room_short.map_or(0, room_megabytes);
        if title.save_notice != notice {
            notice.clone_into(&mut title.save_notice);
            title.new_game.clear();
            if matches!(status, SaveStatus::Newer | SaveStatus::Unreadable) {
                title.new_game.push_str("title-new-temporary");
            }
        }
    }
    if status.temporary()
        && let Some(hud) = menus.model_mut::<HudModel>(MenuScreen::HUD)
        && !hud.has_banner
    {
        hud.has_banner = true;
        "hud-banner-unsaved".clone_into(&mut hud.banner);
    }
}

/// `bytes` to free as the title says them: whole megabytes, rounded up as a voice pack's are, and never none.
fn room_megabytes(bytes: u64) -> i32 {
    i32::try_from(VoicePack::megabytes(bytes).max(1)).unwrap_or(i32::MAX)
}

/// The HUD as the flow has it: its banner, and whether what's playing can be skipped. A frame's call allocates
/// nothing: a banner's key fits in what the model's string already holds.
pub fn show_hud(flow: &Flow, model: &mut HudModel) {
    model.can_skip = flow.can_skip();
    model.has_banner = flow.banner().is_some();
    if let Some(banner) = flow.banner() {
        let key = banner_key(banner);
        if model.banner != key {
            model.banner.clear();
            model.banner.push_str(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use game_ui::menus::{MenuDocument, MenuScreen, RowAction};

    use super::*;

    #[test]
    fn the_room_to_free_is_whole_megabytes_rounded_up() {
        for (bytes, megabytes) in
            [(0, 1), (1, 1), (1_000_000, 1), (1_000_001, 2), (1_234_000_001, 1_235), (u64::MAX, i32::MAX)]
        {
            assert_eq!(room_megabytes(bytes), megabytes, "{bytes} bytes");
        }
    }

    #[test]
    fn every_row_that_asks_the_flow_reaches_it() {
        let screens = MenuDocument::from_ron(include_str!("../../../content/ui/menus.ron")).expect("reads");
        let rows = [
            (MenuScreen::TITLE, "continue", FlowCommand::Continue),
            (MenuScreen::TITLE, "new", FlowCommand::NewGame),
            (MenuScreen::TITLE, "leave", FlowCommand::Leave),
            (MenuScreen::PAUSE, "resume", FlowCommand::Resume),
            (MenuScreen::PAUSE, "to-title", FlowCommand::ToTitle),
            (MenuScreen::PAUSE, "leave", FlowCommand::Leave),
            (MenuScreen::HUD, "pause", FlowCommand::Pause),
            (MenuScreen::HUD, "skip", FlowCommand::Skip),
        ];
        for (screen, row, wanted) in rows {
            let Some(RowAction::Command(command)) = screens.entry(screen).and_then(|entry| entry.action(row))
            else {
                panic!("{screen:?}'s {row} asks nothing");
            };
            assert_eq!(flow_command(*command), Some(wanted), "{screen:?}'s {row}");
        }
    }

    #[test]
    fn what_the_interface_and_the_dialogue_keep_never_reaches_the_flow() {
        for command in [
            MenuCommand::SettingsChanged,
            MenuCommand::DialogueNext,
            MenuCommand::DialogueChose(1),
            MenuCommand::Mark,
            MenuCommand::Wear(1),
            MenuCommand::VoicePack,
            MenuCommand::FetchVoices,
            MenuCommand::DeleteVoices,
        ] {
            assert_eq!(flow_command(command), None, "{command:?}");
        }
    }

    #[test]
    fn every_banners_key_fits_in_the_models_first() {
        let held = HudModel::default().banner.capacity();
        for banner in [Banner::Checkpoint, Banner::Victory, Banner::Defeat] {
            assert!(banner_key(banner).len() <= held, "{banner:?} would grow the HUD's string");
        }
    }
}
