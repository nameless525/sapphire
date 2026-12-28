//! Exit test 4's walk (M3 U7): every menu, as the real documents and the real tables say, in both languages and
//! under pseudo-localization, at every aspect, reached through real input values: a pad's, a keyboard's and a
//! finger's, all through `MenuControls`. No GPU and no cooked content: the tables are cooked here from the
//! sources, and the fonts are read from where they're kept.

mod support;

use std::path::Path;

use game_ui::menus::{
    CharacterModel, DialogueChoice, DialogueModel, Flashes, GameMenus, HudModel, MenuCommand, MenuModel,
    MenuScreen, MenuSetup, OPENED_BY_CODE, PlayerSettings, RowAction, ScreenModel, VoicePack,
};
use game_ui::photo::PhotoAsk;
use sapphire_assets::ui::UiModel;
use sapphire_gameplay::assist::TimingAssist;
use sapphire_look::UiDrawList;
use sapphire_math::Vec2;
use sapphire_platform::{Scancode, TouchPhase};
use sapphire_strings::Pattern;
use sapphire_ui::{Atlas, BossBar, FighterValues, HudValues};
use support::walk::{
    CHARACTER, CONTROLS, DISPLAY, Device, GRAPHICS, PHOTO, PRIVACY, REMAP_KEYS, REMAP_PAD, SETTINGS, SOUND,
    SUBTITLES, Walk,
};
use support::{
    Screens, assets, content, document_in, kind_names, menus, screens_of, subtitles, table, testdata,
    with_help,
};

/// The aspects a screen ships at, in points: 4:3, 16:9, the Steam Deck's 16:10 at its 1280×800 (M4 S4) and
/// 21:9, and the smallest phone that runs the game.
const SIZES: [(u32, u32); 6] = [(1024, 768), (1280, 720), (1280, 800), (1680, 720), (844, 390), (667, 375)];

/// The settings' pages (M4 A1): the hub's row that opens each, the page, and each of its rows in the order a
/// walk steps them. The interface's size and the text's come round to where they started, so the rest walks
/// at them, and the graphics page's rows come round too (M4 T3). The privacy policy's page (M4 Z3b) has no row
/// but its way back.
const SETTINGS_PAGES: [(&str, MenuScreen, &[&str]); 7] = [
    (
        "display",
        DISPLAY,
        &["size", "text", "shake", "flashes", "camera", "timing", "size", "size", "text", "text"],
    ),
    (
        "graphics",
        GRAPHICS,
        &[
            "quality", "quality", "quality", "cap", "cap", "cap", "cap", "dynamic", "dynamic", "saver",
            "saver",
        ],
    ),
    ("sound", SOUND, &["volume", "music", "effects", "voice", "mono", "range", "delay", "rumble", "mono"]),
    ("subtitles", SUBTITLES, &["shown", "size", "background", "speakers", "shown"]),
    (
        "controls",
        CONTROLS,
        &["auto-target", "hold-light", "hold-heavy", "hold-dodge", "hold-skill", "hold-lock-on"],
    ),
    ("privacy", PRIVACY, &[]),
    ("licenses", MenuScreen::named("licenses"), &["next", "previous"]),
];

/// The settings' hub, each of its pages and each of their rows, and back out of each.
fn walk_the_settings(walk: &mut Walk, pseudo: bool) {
    walk.check(SETTINGS, pseudo);
    // The Voice pack row's every value laid out (M6 U13b), the longest the update's.
    for pack in [
        VoicePack::Held { megabytes: 240 },
        VoicePack::Download { megabytes: 240 },
        VoicePack::Fetching { percent: 100 },
        VoicePack::UpdateFirst,
        VoicePack::BuiltIn,
    ] {
        walk.menus.set_voice_pack(pack);
        walk.settle();
        walk.check(SETTINGS, pseudo);
    }
    assert!(walk.menus.is_open(SETTINGS));
    for row in ["language", "language"] {
        walk.choose(SETTINGS, row);
        walk.check(SETTINGS, pseudo);
    }
    for (row, page, rows) in SETTINGS_PAGES {
        walk.choose(SETTINGS, row);
        assert!(walk.menus.is_open(page), "{row} opens its page, by {:?} at {:?}", walk.device, walk.size);
        walk.check(page, pseudo);
        for row in rows {
            let range = walk.menus.settings().dynamic_range;
            walk.choose(page, row);
            if page == SOUND && *row == "range" {
                assert_eq!(walk.menus.settings().dynamic_range, range.next());
            }
            if page == SOUND && *row == "delay" {
                assert_eq!(walk.menus.settings().audio_delay, 10);
            }
            walk.check(page, pseudo);
        }
        if page == CONTROLS {
            walk_the_remap_screens(walk, pseudo);
        }
        walk.back(page);
        assert!(walk.menus.tree(page).is_none(), "{page:?} went, by {:?} at {:?}", walk.device, walk.size);
        assert!(walk.menus.is_open(SETTINGS), "back to the hub");
    }
    walk.back(SETTINGS);
}

/// The remap screens (M4 A4): each device's tab, a remap's wait, a press another binding has and the choice it
/// asks for, and back to the controls page. Nothing remapped stays remapped.
fn walk_the_remap_screens(walk: &mut Walk, pseudo: bool) {
    let at = format!("by {:?} at {:?}", walk.device, walk.size);
    walk.choose(CONTROLS, "remap");
    assert!(walk.menus.is_open(REMAP_PAD), "the controls page opens the remap screens, {at}");
    walk.check(REMAP_PAD, pseudo);
    walk.choose(REMAP_PAD, "tab-keyboard");
    assert!(walk.menus.is_open(REMAP_KEYS), "a tab opens its screen, {at}");
    assert!(walk.menus.tree(REMAP_PAD).is_none(), "in place of the other, {at}");
    walk.check(REMAP_KEYS, pseudo);

    // The attack's key, remapped to the heavy attack's: the wait, then what to do about it.
    walk.choose(REMAP_KEYS, "light");
    assert!(
        walk.menus.is_remapping() && walk.menus.is_open(MenuScreen::REMAP_LISTEN),
        "{at}: {:?}",
        walk.wrong
    );
    walk.check(MenuScreen::REMAP_LISTEN, pseudo);
    walk.key(Scancode::K);
    walk.settle();
    assert!(walk.menus.is_open(MenuScreen::REMAP_TAKEN), "K is the heavy attack's, {at}");
    walk.check(MenuScreen::REMAP_TAKEN, pseudo);
    walk.choose(MenuScreen::REMAP_TAKEN, "keep");
    assert!(!walk.menus.is_remapping(), "{at}");
    assert!(walk.menus.tree(MenuScreen::REMAP_TAKEN).is_none(), "{at}");
    assert_eq!(walk.menus.settings().remapped, [], "kept as it was, {at}");

    walk.choose(REMAP_KEYS, "tab-gamepad");
    assert!(walk.menus.is_open(REMAP_PAD), "{at}");
    walk.back(REMAP_PAD);
    assert!(walk.menus.tree(REMAP_PAD).is_none(), "{at}");
    assert!(walk.menus.is_open(CONTROLS), "back to the controls page, {at}");
}

/// The photosensitivity notice over the title (M4 A3): its setting steps there and back, and going on marks it
/// read and leaves the title.
fn walk_the_notice(walk: &mut Walk, pseudo: bool) {
    let at = format!("by {:?} at {:?}", walk.device, walk.size);
    walk.menus.open(MenuScreen::NOTICE);
    walk.settle();
    walk.check(MenuScreen::NOTICE, pseudo);
    walk.choose(MenuScreen::NOTICE, "flashes");
    assert_eq!(walk.menus.settings().flashes, Flashes::Reduced, "{at}");
    assert!(walk.menus.is_open(MenuScreen::NOTICE), "a step stays on the notice, {at}");
    walk.check(MenuScreen::NOTICE, pseudo);
    walk.choose(MenuScreen::NOTICE, "flashes");
    assert_eq!(walk.menus.settings().flashes, Flashes::Normal, "{at}");
    walk.choose(MenuScreen::NOTICE, "continue");
    assert!(walk.menus.settings().flash_notice_read, "{at}");
    assert!(walk.menus.tree(MenuScreen::NOTICE).is_none(), "{at}");
    assert!(walk.menus.is_open(MenuScreen::TITLE), "{at}");
}

#[test]
fn the_title_keeps_the_focus_outline_inside_its_scroll_mask() {
    let title = MenuScreen::TITLE;
    for (can_continue, first) in [(false, "new"), (true, "continue")] {
        let mut walk = Walk::new(assets(), "en", false, (640, 360), Device::Pad);
        walk.menus.set_can_continue(can_continue);
        walk.menus.open(title);
        walk.settle();
        let check = |walk: &Walk, row: &str| {
            let tree = walk.tree(title);
            assert_eq!(tree.focus_name(), Some(row));
            let rect = tree.screen_rect(tree.focus().unwrap());
            let at = walk.list.quads.iter().position(|quad| quad.outline > 0.).expect("focus outline");
            let [left, top, right, bottom] = walk
                .list
                .masks
                .iter()
                .rev()
                .find(|mask| mask.first as usize <= at)
                .and_then(|mask| mask.rect)
                .expect("scroll mask");
            // The stroke extends one point beyond the focused row, including during its focus pulse.
            assert!(rect.min.x >= left + 1. && rect.max.x <= right - 1., "{row}: {rect:?}");
            assert!(rect.min.y >= top + 1. && rect.max.y <= bottom - 1., "{row}: {rect:?}");
        };
        check(&walk, first);
        walk.down();
        walk.up();
        check(&walk, first);
        walk.focus(title, "leave");
        check(&walk, "leave");
    }
}

/// The title says how much room an update lacked in the tagline's place, its number written as the language does, and
/// what takes no number there says what it did.
#[test]
fn the_title_says_how_much_room_an_update_lacks() {
    let title = MenuScreen::TITLE;
    for (locale, room, tagline) in [
        ("en", "The update needs 1,234 MB more free space.", "The first fight"),
        ("ja", "アップデートにはあと1,234 MBの空き容量が必要です。", "はじめての戦い"),
    ] {
        let mut walk = Walk::new(assets(), locale, false, (667, 375), Device::Pad);
        walk.menus.open(title);
        walk.settle();
        for (notice, wanted) in [("title-tagline-update-room", room), ("", tagline)] {
            let model = walk.menus.model_mut::<MenuModel>(title).unwrap();
            model.save_notice = notice.to_owned();
            model.update_room_megabytes = 1_234;
            walk.settle();
            let said = walk.tree(title).strings().find(|(node, _)| *node == "tagline").expect("text").1;
            assert_eq!(said, wanted, "{locale}");
        }
    }
}

/// A notice in the tagline's place leaves a small phone's title less room for its rows. At the default sizes the longest
/// fits on one line, so it hides nothing more than the tagline does. At the largest text, where one wraps, every
/// device still reaches the last row: a pad and a keyboard by focus, a finger by a drag, a mouse by its wheel.
#[test]
fn a_small_phones_title_reaches_its_last_row_under_every_notice() {
    let title = MenuScreen::TITLE;
    for locale in ["en", "ja"] {
        let table = table(locale);
        let keys = table.entries.iter().map(|entry| table.str(entry.key));
        let notices: Vec<&str> = keys.filter(|key| key.starts_with("title-tagline-")).collect();
        assert!(notices.len() > 1, "{notices:?}");
        for larger in [false, true] {
            for device in [Some(Device::Pad), Some(Device::Keyboard), Some(Device::Finger), None] {
                // No device of the walk's is the mouse, which moves no focus.
                let device_of_walk = device.unwrap_or(Device::Finger);
                let mut walk = Walk::new(assets(), locale, false, (667, 375), device_of_walk);
                if larger {
                    walk.menus.open(DISPLAY);
                    walk.settle();
                    walk.choose(DISPLAY, "text");
                    walk.choose(DISPLAY, "text");
                    assert_eq!(walk.menus.settings().text_size, game_ui::menus::TextSize::Larger);
                    walk.menus.close_all();
                }
                walk.menus.set_can_continue(true);
                walk.menus.open(title);
                walk.settle();
                let room = |walk: &Walk| {
                    let tree = walk.tree(title);
                    tree.screen_rect(tree.find("foot").unwrap()).height()
                };
                let plain = room(&walk);
                for notice in &notices {
                    walk.menus.close_all();
                    walk.menus.open(title);
                    let model = walk.menus.model_mut::<MenuModel>(title).unwrap();
                    model.save_notice = (*notice).to_owned();
                    // What an update lacks at most, about: no release comes near 100 GB.
                    model.update_room_megabytes = 99_999;
                    walk.settle();
                    let at = format!("{locale}, larger {larger}, {device:?}, {notice}");
                    if !larger {
                        assert_eq!(room(&walk), plain, "{at}");
                    }
                    walk.commands.clear();
                    if device.is_some() {
                        walk.choose(title, "leave");
                    } else {
                        wheel_to_and_click(&mut walk, title, "foot", "leave");
                    }
                    assert_eq!(walk.commands, [MenuCommand::Leave], "{at}");
                }
            }
        }
    }
}

/// The photosensitivity notice's words can be longer than a phone is high, and its setting is what a player at
/// risk needs: it's in view from the start, above the way on. Every device still reaches the words' end.
#[test]
fn a_phones_notice_shows_its_setting_from_the_start() {
    use sapphire_input::{PadAxis, RawInput};

    let notice = MenuScreen::NOTICE;
    // The last is a phone of 2280×1080 at three pixels a point.
    for size in [(844, 390), (667, 375), (760, 360)] {
        for (locale, larger) in [("en", false), ("ja", false), ("en", true), ("ja", true)] {
            for device in [Some(Device::Pad), Some(Device::Keyboard), Some(Device::Finger), None] {
                // No device of the walk's is the mouse, which moves no focus.
                let mut walk = Walk::new(assets(), locale, false, size, device.unwrap_or(Device::Finger));
                if larger {
                    walk.menus.open(DISPLAY);
                    walk.settle();
                    walk.choose(DISPLAY, "text");
                    walk.choose(DISPLAY, "text");
                    assert_eq!(walk.menus.settings().text_size, game_ui::menus::TextSize::Larger);
                    walk.menus.close_all();
                }
                walk.menus.open(notice);
                walk.settle();
                walk.check(notice, false);
                let at = format!("{locale} at {size:?}, larger {larger}, {device:?}");
                let rect = |walk: &Walk, node: &str| {
                    let tree = walk.tree(notice);
                    tree.screen_rect(tree.find(node).unwrap())
                };
                let (list, setting, on) =
                    (rect(&walk, "list"), rect(&walk, "flashes"), rect(&walk, "continue"));
                assert!(
                    list.max.y <= setting.min.y && setting.max.y <= on.min.y,
                    "{at}: {list:?} {setting:?}"
                );
                assert!(on.max.y <= size.1 as f32, "{at}: {on:?}");

                let ends = |walk: &Walk| rect(walk, "reduced").max.y <= list.max.y;
                for _ in 0..20 {
                    if ends(&walk) {
                        break;
                    }
                    match device {
                        Some(Device::Pad) => {
                            for value in [1.0, 0.0] {
                                let now = walk.now();
                                let turned = RawInput::PadAxis { pad: 0, axis: PadAxis::RightY, value };
                                walk.menus.controls_mut().push(now, turned);
                                walk.frame();
                            }
                        }
                        Some(Device::Keyboard) => walk.key(Scancode::PAGE_DOWN),
                        Some(Device::Finger) => walk.drag_to(notice, "reduced"),
                        None => walk.wheel(Vec2::new(0.0, -1.0)),
                    }
                    walk.settle();
                }
                assert!(ends(&walk), "{at}: the words' end is out of reach");
                assert!(walk.wrong.is_empty(), "{:?}", walk.wrong);
            }
        }
    }
}

/// Turns the mouse's wheel over `list` until `node` is wholly in it, and clicks it.
fn wheel_to_and_click(walk: &mut Walk, screen: MenuScreen, list: &str, node: &str) {
    use sapphire_input::{MouseButton, RawInput};

    let rect = |walk: &Walk, node: &str| {
        let tree = walk.tree(screen);
        tree.screen_rect(tree.find(node).unwrap())
    };
    let point = |walk: &mut Walk, to: Vec2| {
        let position = to * walk.menus.settings().scale();
        let at = walk.now();
        walk.menus.controls_mut().push(at, RawInput::MouseAt { position });
        walk.frame();
    };
    let over = rect(walk, list).center();
    point(walk, over);
    for _ in 0..10 {
        if rect(walk, list).contains_rect(rect(walk, node)) {
            break;
        }
        walk.wheel(Vec2::new(0.0, -1.0));
        walk.settle();
    }
    let center = rect(walk, node).center();
    assert!(rect(walk, list).contains(center), "{node} isn't in reach of the wheel on {screen:?}");
    point(walk, center);
    let press = |down| RawInput::MouseButton { button: MouseButton::Left, down };
    walk.press(press(true), press(false));
    walk.settle();
}

#[test]
fn settings_fit_the_last_row_inside_the_scroll_mask_at_720p() {
    for locale in ["en", "ja"] {
        for size in [(1280, 720), (1680, 720)] {
            let mut walk = Walk::new(assets(), locale, false, size, Device::Pad);
            walk.menus.open(SETTINGS);
            walk.settle();
            let tree = walk.tree(SETTINGS);
            let mask = tree.screen_rect(tree.find("list").unwrap());
            let row = tree.screen_rect(tree.find("licenses").unwrap());
            // Even before scrolling, keep the bottom rule and space for the focus outline.
            assert!(row.max.y + 1. <= mask.max.y, "{locale} {size:?}: {row:?} in {mask:?}");
        }
    }
}

/// Every menu, by one device.
fn walk_every_menu(walk: &mut Walk, pseudo: bool) {
    walk.menus.open(MenuScreen::TITLE);
    walk.settle();
    walk.check(MenuScreen::TITLE, pseudo);
    walk_the_notice(walk, pseudo);
    if walk.device != Device::Finger {
        assert_eq!(walk.tree(MenuScreen::TITLE).focus_name(), Some("new"), "with nothing to continue");
    }

    // Title to settings, each of its rows, and back.
    walk.choose(MenuScreen::TITLE, "settings");
    walk_the_settings(walk, pseudo);
    assert!(
        walk.menus.tree(SETTINGS).is_none(),
        "its machine took it out, by {:?} at {:?}",
        walk.device,
        walk.size
    );

    // A new game: the title goes, and the fight's words stand behind it.
    walk.menus.open_under(MenuScreen::HUD);
    walk.choose(MenuScreen::TITLE, "new");
    assert!(walk.commands.contains(&MenuCommand::NewGame), "{:?}", walk.commands);
    assert!(walk.menus.tree(MenuScreen::TITLE).is_none());
    assert!(!walk.menus.is_modal());
    walk.check(MenuScreen::HUD, pseudo);

    // The pause, and all it leads to.
    walk.menus.open(MenuScreen::PAUSE);
    walk.settle();
    walk.check(MenuScreen::PAUSE, pseudo);
    walk.choose(MenuScreen::PAUSE, "character");
    walk.check(CHARACTER, pseudo);
    for skill in ["skill-dodge", "skill-art"] {
        if walk.device != Device::Finger {
            walk.focus(CHARACTER, skill);
            let detail = format!("character-detail-{}", skill.strip_prefix("skill-").unwrap());
            let shown = walk.menus.model_mut::<CharacterModel>(CHARACTER).unwrap().detail.clone();
            assert_eq!(shown, detail, "the line follows focus");
            walk.settle();
            walk.check(CHARACTER, pseudo);
        }
    }
    let wardrobe = MenuScreen::named("wardrobe");
    walk.choose(CHARACTER, "wardrobe");
    assert!(walk.menus.is_open(wardrobe));
    walk.check(wardrobe, pseudo);
    for (row, index) in [("dusk", 1), ("own", 0)] {
        walk.choose(wardrobe, row);
        assert!(walk.commands.contains(&MenuCommand::Wear(index)));
        walk.check(wardrobe, pseudo);
    }
    walk.back(wardrobe);
    assert!(walk.menus.is_open(CHARACTER));
    walk.back(CHARACTER);
    // Photo mode (M6 W18): shown alone over the pause, its rows ask the stage, and back goes to the pause.
    walk.choose(MenuScreen::PAUSE, "photo");
    walk.check(PHOTO, pseudo);
    walk.choose(PHOTO, "hour");
    assert!(walk.commands.contains(&MenuCommand::Photo(PhotoAsk::Hour)), "{:?}", walk.commands);
    walk.choose(PHOTO, "capture");
    assert!(walk.commands.contains(&MenuCommand::Photo(PhotoAsk::Capture)), "{:?}", walk.commands);
    // The wheel turns the camera, and only the camera: the panel's list stays where it was.
    let list = walk.tree(PHOTO).find("list").expect("photo mode's list");
    let stood = walk.tree(PHOTO).scroll_offset(list);
    walk.wheel(Vec2::new(0.0, -240.0));
    assert_ne!(walk.menus.turned(), Vec2::ZERO, "the wheel turns the camera");
    walk.settle();
    assert_eq!(walk.tree(PHOTO).scroll_offset(list), stood, "and leaves the list");
    assert_eq!(walk.menus.turned(), Vec2::ZERO, "for the frame it turned");
    walk.back(PHOTO);
    assert!(walk.menus.is_open(MenuScreen::PAUSE), "photo mode goes back to the pause");
    walk.choose(MenuScreen::PAUSE, "settings");
    walk.back(SETTINGS);
    assert!(walk.menus.is_open(MenuScreen::PAUSE), "and the pause is still there");
    walk.choose(MenuScreen::PAUSE, "resume");
    assert!(walk.commands.contains(&MenuCommand::Resume));
    assert!(walk.menus.tree(MenuScreen::PAUSE).is_none());

    // And once more, back to the title.
    walk.menus.open(MenuScreen::PAUSE);
    walk.settle();
    walk.choose(MenuScreen::PAUSE, "to-title");
    assert!(walk.commands.contains(&MenuCommand::ToTitle), "{:?}", walk.commands);
    assert!(walk.menus.tree(MenuScreen::PAUSE).is_none());

    // The dialogue: answers, then a line to go on from.
    walk.menus.open(MenuScreen::DIALOGUE);
    walk.settle();
    walk.check(MenuScreen::DIALOGUE, pseudo);
    walk.choose(MenuScreen::DIALOGUE, "fourth");
    assert!(walk.commands.contains(&MenuCommand::DialogueChose(3)), "{:?}", walk.commands);
    let model = walk.menus.model_mut::<DialogueModel>(MenuScreen::DIALOGUE).unwrap();
    model.next = true;
    for choice in [&mut model.first, &mut model.second, &mut model.third, &mut model.fourth] {
        *choice = DialogueChoice::default();
    }
    walk.settle();
    walk.check(MenuScreen::DIALOGUE, pseudo);
    walk.choose(MenuScreen::DIALOGUE, "next");
    assert!(walk.commands.contains(&MenuCommand::DialogueNext), "{:?}", walk.commands);
    walk.menus.close(MenuScreen::DIALOGUE);
    walk.settle();
    assert!(walk.menus.tree(MenuScreen::DIALOGUE).is_none());
    assert!(!walk.menus.is_modal());
}

#[test]
fn every_menu_walks_fits_and_comes_from_the_tables_by_every_device_at_every_aspect() {
    let mut wrong = Vec::new();
    for (locale, pseudo) in [("en", false), ("ja", false), ("en", true)] {
        for size in SIZES {
            for device in [Device::Pad, Device::Keyboard, Device::Finger] {
                let mut walk = Walk::new(assets(), locale, pseudo, size, device);
                walk_every_menu(&mut walk, pseudo);
                wrong.extend(walk.wrong.into_iter().map(|line| format!("{locale}, pseudo {pseudo}: {line}")));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A playtest build's pause (M4 F1, Z3c) has a sixth row, the mark, and still walks and fits by every device at
/// every aspect, in both languages: its rows scroll under its title on a phone.
#[test]
fn a_playtests_pause_walks_and_fits_by_every_device_at_every_aspect() {
    let mut wrong = Vec::new();
    for locale in ["en", "ja"] {
        for size in SIZES {
            for device in [Device::Pad, Device::Keyboard, Device::Finger] {
                let at = format!("{locale}, {size:?}, {device:?}");
                let mut walk = Walk::playtest(assets(), locale, false, size, device);
                walk.menus.open_under(MenuScreen::HUD);
                walk.menus.open(MenuScreen::PAUSE);
                walk.settle();
                walk.check(MenuScreen::PAUSE, false);
                // The last row first, so a list that scrolls has to.
                walk.focus(MenuScreen::PAUSE, "leave");
                walk.settle();
                walk.check(MenuScreen::PAUSE, false);
                walk.choose(MenuScreen::PAUSE, "mark");
                assert!(walk.commands.contains(&MenuCommand::Mark), "{at}");
                assert!(walk.menus.tree(MenuScreen::PAUSE).is_none(), "{at}");
                wrong.extend(walk.wrong.into_iter().map(|line| format!("{locale}: {line}")));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_settings_show_what_they_are_and_the_language_moves_every_screen() {
    let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Keyboard);
    walk.menus.open(MenuScreen::TITLE);
    walk.settle();
    walk.choose(MenuScreen::TITLE, "settings");
    let string_of = |walk: &Walk, screen, node: &str| {
        walk.tree(screen).strings().find(|(name, _)| *name == node).unwrap().1.to_owned()
    };
    assert_eq!(string_of(&walk, MenuScreen::TITLE, "new-text"), "New game");
    assert_eq!(string_of(&walk, SETTINGS, "language-value"), "English");
    assert_eq!(walk.menus.window_title(), "Sapphire");
    walk.choose(SETTINGS, "language");
    assert_eq!(walk.menus.window_title(), "サファイア", "the window's title follows the language");
    assert_eq!(walk.menus.settings().language, "ja");
    let locale = walk.menus.settings().locale();
    assert_eq!(
        (locale.text.as_str(), locale.voice.as_str()),
        ("ja", "ja"),
        "and the voices, which nobody has chosen (M6 U13a)"
    );
    assert_eq!(string_of(&walk, SETTINGS, "language-value"), "日本語");
    assert_eq!(string_of(&walk, MenuScreen::TITLE, "new-text"), "はじめから", "under it too");
    assert!(walk.commands.contains(&MenuCommand::SettingsChanged));

    // The Voice language row steps the voices alone, and says them in the text's language.
    assert_eq!(string_of(&walk, SETTINGS, "voice-language-text"), "音声言語");
    assert_eq!(string_of(&walk, SETTINGS, "voice-language-value"), "日本語");
    walk.commands.clear();
    walk.choose(SETTINGS, "voice-language");
    let locale = walk.menus.settings().locale();
    assert_eq!((locale.text.as_str(), locale.voice.as_str()), ("ja", "en"), "Japanese menus, English voices");
    assert_eq!(string_of(&walk, SETTINGS, "voice-language-value"), "English");
    assert_eq!(walk.menus.window_title(), "サファイア", "the text's language stays");
    assert!(walk.commands.contains(&MenuCommand::SettingsChanged), "and the app is told to keep it");
    walk.choose(SETTINGS, "voice-language");
    assert_eq!(walk.menus.settings().voice_language, "ja");

    // Its pack (M6 U13b): built in until the app says otherwise, and an installed one deleted on a second press.
    assert_eq!(string_of(&walk, SETTINGS, "voice-pack-value"), "標準");
    walk.commands.clear();
    walk.choose(SETTINGS, "voice-pack");
    assert!(walk.commands.is_empty(), "a built-in pack isn't deleted");
    walk.menus.set_voice_pack(VoicePack::Held { megabytes: VoicePack::megabytes(47_300_001) });
    walk.settle();
    assert_eq!(string_of(&walk, SETTINGS, "voice-pack-value"), "48 MB · 削除");
    walk.choose(SETTINGS, "voice-pack");
    assert_eq!(string_of(&walk, SETTINGS, "voice-pack-value"), "もう一度押すと削除", "it asks again");
    assert!(walk.commands.is_empty(), "the first press deletes nothing");
    // Focus off the row takes the first press back.
    walk.focus(SETTINGS, "voice-language");
    walk.settle();
    assert_eq!(string_of(&walk, SETTINGS, "voice-pack-value"), "48 MB · 削除", "focus left: asked no more");
    walk.choose(SETTINGS, "voice-pack");
    assert_eq!(string_of(&walk, SETTINGS, "voice-pack-value"), "もう一度押すと削除", "a press asks again");
    assert!(walk.commands.is_empty(), "and deletes nothing");
    walk.choose(SETTINGS, "voice-pack");
    assert_eq!(walk.commands, [MenuCommand::DeleteVoices], "the second does");
    assert_eq!(string_of(&walk, SETTINGS, "voice-pack-value"), "48 MB · 削除");
    walk.menus.set_voice_pack(VoicePack::Fetching { percent: 40 });
    walk.settle();
    assert_eq!(string_of(&walk, SETTINGS, "voice-pack-value"), "ダウンロード中 · 40%");
    walk.commands.clear();
    walk.choose(SETTINGS, "voice-pack");
    assert!(walk.commands.is_empty(), "nor is one on its way");
    // One to download is fetched on a press of its row, the confirm, and again on the next, the retry.
    walk.menus.set_voice_pack(VoicePack::Download { megabytes: 48 });
    walk.settle();
    assert_eq!(string_of(&walk, SETTINGS, "voice-pack-value"), "ダウンロード · 48 MB");
    walk.choose(SETTINGS, "voice-pack");
    walk.choose(SETTINGS, "voice-pack");
    assert_eq!(walk.commands, [MenuCommand::FetchVoices, MenuCommand::FetchVoices]);
    walk.commands.clear();
    walk.menus.set_voice_pack(VoicePack::UpdateFirst);
    walk.settle();
    assert_eq!(string_of(&walk, SETTINGS, "voice-pack-value"), "アップデート後にダウンロード");
    walk.choose(SETTINGS, "voice-pack");
    assert!(walk.commands.is_empty(), "nor is one a newer release comes before");

    assert_eq!(string_of(&walk, SETTINGS, "sound-value"), "›", "a page's row says it goes on");
    walk.choose(SETTINGS, "language");
    assert_eq!(walk.menus.settings().language, "en");
    assert_eq!(walk.menus.settings().locale().voice, "ja", "chosen, the voices stay as the text moves");

    walk.choose(SETTINGS, "sound");
    assert!(string_of(&walk, SOUND, "volume-value").starts_with("100"));
    walk.choose(SOUND, "volume");
    assert_eq!(walk.menus.settings().sound, 0, "past the top it comes round");
    assert!(string_of(&walk, SOUND, "volume-value").starts_with('0'));
    walk.choose(SOUND, "volume");
    assert_eq!(walk.menus.settings().sound, 10);
    walk.choose(SOUND, "music");
    assert_eq!((walk.menus.settings().music, walk.menus.settings().sound), (0, 10), "each its own");
    assert_eq!(string_of(&walk, SOUND, "mono-value"), "Off");
    walk.choose(SOUND, "mono");
    assert!(walk.menus.settings().mono);
    assert_eq!(string_of(&walk, SOUND, "mono-value"), "On");
    walk.back(SOUND);

    walk.choose(SETTINGS, "display");
    walk.choose(DISPLAY, "size");
    assert_eq!(walk.menus.settings().size, "large");
    assert!(walk.menus.settings().scale() > 1.0);
    walk.choose(DISPLAY, "flashes");
    assert_eq!(string_of(&walk, DISPLAY, "flashes-value"), "Reduced");
    walk.choose(DISPLAY, "shake");
    assert_eq!(walk.menus.settings().shake, 0);
    assert!(string_of(&walk, DISPLAY, "shake-value").starts_with('0'));
    assert_eq!(string_of(&walk, DISPLAY, "timing-value"), "Off");
    walk.choose(DISPLAY, "timing");
    assert_eq!(walk.menus.settings().timing_assist, TimingAssist::Wide);
    assert_eq!(string_of(&walk, DISPLAY, "timing-value"), "Wide");
    walk.back(DISPLAY);

    walk.choose(SETTINGS, "subtitles");
    walk.choose(SUBTITLES, "background");
    assert_eq!(string_of(&walk, SUBTITLES, "background-value"), "Solid");
    walk.choose(SUBTITLES, "speakers");
    assert!(!walk.menus.settings().subtitles.speakers);
    walk.back(SUBTITLES);

    walk.choose(SETTINGS, "controls");
    assert_eq!(string_of(&walk, CONTROLS, "auto-target-value"), "Normal");
    walk.choose(CONTROLS, "auto-target");
    assert_eq!(string_of(&walk, CONTROLS, "auto-target-value"), "Strong");
    walk.choose(CONTROLS, "hold-dodge");
    assert_eq!(string_of(&walk, CONTROLS, "hold-dodge-value"), "Toggle");
    assert_eq!(string_of(&walk, CONTROLS, "hold-light-value"), "Hold", "only the one chosen");
}

/// Each kind of enemy's foe is named by the key its kind holds, in both languages (M4 X2): a boss's on its
/// bar, in the enemy's name's place, and any other's as the enemy's name, so no kind shows another's. A foe
/// with no name shows none.
#[test]
fn each_kind_of_enemy_is_named_by_its_own_key() {
    let kinds = kind_names();
    assert!(kinds.values().any(|&boss| boss) && kinds.values().any(|&boss| !boss), "bosses and others");
    for (key, &boss) in &kinds {
        let values = HudValues {
            enemy: Some(FighterValues::default()),
            boss: boss.then(BossBar::default),
            ..HudValues::default()
        };
        let (named, unnamed) = if boss { ("boss-name", "enemy-name") } else { ("enemy-name", "boss-name") };
        for locale in ["en", "ja"] {
            let mut walk = Walk::new(assets(), locale, false, (1280, 720), Device::Keyboard);
            walk.menus.open(MenuScreen::HUD);
            walk.menus
                .model_mut::<HudModel>(MenuScreen::HUD)
                .unwrap()
                .follow_fight(Some(&values), Some(key.as_str()));
            walk.settle();
            walk.check(MenuScreen::HUD, false);
            let table = table(locale);
            let Pattern::Plain(span) = table.entry(key).expect("in the table").pattern else {
                panic!("{key} is a plain name")
            };
            let tree = walk.tree(MenuScreen::HUD);
            let shown = |name| tree.is_visible(tree.find(name).expect("a node"));
            let said = |name| tree.strings().find(|(node, _)| *node == name).expect("text").1;
            assert!(shown(named) && !shown(unnamed), "{locale}: {key}");
            assert_eq!(said(named), table.str(span), "{locale}: {key}");

            // The same foe with no name to give shows none.
            walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap().follow_fight(Some(&values), None);
            walk.settle();
            let tree = walk.tree(MenuScreen::HUD);
            let shown = |name| tree.is_visible(tree.find(name).expect("a node"));
            assert!(shown("enemy") && !shown("boss-name") && !shown("enemy-name"), "{locale}: {key}");
        }
    }
}

/// A party's slots say who a press of the swap brings in and who has fallen (M5 C9), in both languages and
/// at every aspect, each level with its slot as `sapphire_ui::CombatHud` lays it out and past where the
/// slot's health and seconds end; with no party, or nothing to say of a member, nothing shows.
#[test]
fn a_partys_slots_say_who_comes_next_and_who_has_fallen() {
    use game_ui::menus::{PARTY_DOWN, PARTY_NEXT};
    use sapphire_ui::{HudDesign, HudLayout, Insets, PartyMember, PartyValues, UiMetrics};

    let mut party = PartyValues::default();
    party.push(PartyMember { hp: 0.6, on_field: true, ..PartyMember::default() });
    party.push(PartyMember { hp: 0.0, down: true, ..PartyMember::default() });
    party.push(PartyMember { hp: 1.0, next: true, ..PartyMember::default() });
    let values = HudValues { party: Some(party), ..HudValues::default() };
    let rows = ["party-first", "party-second", "party-third"];
    let mut wrong = Vec::new();
    for locale in ["en", "ja"] {
        let table = table(locale);
        let said_by = |key: &str| {
            let Pattern::Plain(span) = table.entry(key).expect("in the table").pattern else {
                panic!("{key} is plain text")
            };
            table.str(span).to_owned()
        };
        for size in SIZES {
            let at = format!("{locale}, {size:?}");
            let mut walk = Walk::new(assets(), locale, false, size, Device::Keyboard);
            walk.menus.open(MenuScreen::HUD);
            walk.settle();
            let tree = walk.tree(MenuScreen::HUD);
            assert!(!tree.is_visible(tree.find("party").unwrap()), "{at}: no party, no words");

            walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap().follow_fight(Some(&values), None);
            walk.settle();
            walk.check(MenuScreen::HUD, false);
            let tree = walk.tree(MenuScreen::HUD);
            let node = |name: &str| tree.find(name).unwrap_or_else(|| panic!("a node {name}"));
            let said =
                |name: &str| tree.strings().find(|(node, _)| *node == name).expect("text").1.to_owned();
            assert!(tree.is_visible(node("party")), "{at}");
            assert!(
                !tree.is_visible(node("party-first-tag")),
                "{at}: the one on the field has nothing to say"
            );
            assert!(
                tree.is_visible(node("party-second-tag")) && tree.is_visible(node("party-third-tag")),
                "{at}"
            );
            assert_eq!(said("party-second-text"), said_by(PARTY_DOWN), "{at}");
            assert_eq!(said("party-third-text"), said_by(PARTY_NEXT), "{at}");

            let metrics = UiMetrics::new(Vec2::new(size.0 as f32, size.1 as f32), Insets::default());
            let layout = HudLayout::designed(metrics, HudDesign::shipped());
            for (row, slot) in rows.iter().zip(&layout.party.rows) {
                let rect = tree.screen_rect(node(row));
                if (rect.center().y - slot.chip.y).abs() > 0.5 {
                    wrong.push(format!(
                        "{at}: {row}'s middle at {} isn't its slot's {}",
                        rect.center().y,
                        slot.chip.y
                    ));
                }
                if rect.min.x < slot.digits.x - 0.5 {
                    wrong.push(format!(
                        "{at}: {row} starts at {} over its slot, which runs to {}",
                        rect.min.x, slot.digits.x
                    ));
                }
            }

            // Back to nobody to bring in: the words go with what they said.
            let mut rested = PartyValues::default();
            rested.push(PartyMember { hp: 0.6, on_field: true, ..PartyMember::default() });
            rested.push(PartyMember { hp: 1.0, rest: 0.5, seconds: Some(2), ..PartyMember::default() });
            let values = HudValues { party: Some(rested), ..HudValues::default() };
            walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap().follow_fight(Some(&values), None);
            walk.settle();
            let tree = walk.tree(MenuScreen::HUD);
            for row in rows {
                assert!(!tree.is_visible(tree.find(&format!("{row}-tag")).unwrap()), "{at}: {row}");
            }
            wrong.extend(walk.wrong);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A party of kinds of their own names each slot's member, and the player by the one on the field (M5 C8), in
/// both languages and at every aspect; a party of one kind names nobody, and the player is the heroine.
#[test]
fn a_party_of_kinds_names_each_member() {
    use sapphire_ui::{PartyMember, PartyValues};

    let mut party = PartyValues::default();
    party.push(PartyMember { hp: 0.9, rest: 0.5, seconds: Some(2), ..PartyMember::default() });
    party.push(PartyMember { hp: 1.0, on_field: true, ..PartyMember::default() });
    let values = HudValues { party: Some(party), ..HudValues::default() };
    let (heroine, aster) = ("character-name-wanderer", "character-name-aster");
    let mut wrong = Vec::new();
    for locale in ["en", "ja"] {
        let table = table(locale);
        let said_by = |key: &str| {
            let Pattern::Plain(span) = table.entry(key).expect("in the table").pattern else {
                panic!("{key} is plain text")
            };
            table.str(span).to_owned()
        };
        for size in SIZES {
            let at = format!("{locale}, {size:?}");
            let mut walk = Walk::new(assets(), locale, false, size, Device::Keyboard);
            walk.menus.open(MenuScreen::HUD);
            let model = walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
            model.follow_fight(Some(&values), None);
            model.follow_names(Some((aster, [Some(heroine), Some(aster), None])));
            walk.settle();
            walk.check(MenuScreen::HUD, false);
            let tree = walk.tree(MenuScreen::HUD);
            let shown =
                |name: &str| tree.is_visible(tree.find(name).unwrap_or_else(|| panic!("a node {name}")));
            let said =
                |name: &str| tree.strings().find(|(node, _)| *node == name).expect("text").1.to_owned();
            assert!(shown("party-first-name") && shown("party-second-name"), "{at}");
            assert!(!shown("party-third-name"), "{at}: nobody in the third");
            assert_eq!(said("party-first-name"), said_by(heroine), "{at}");
            assert_eq!(said("party-second-name"), said_by(aster), "{at}");
            assert_eq!(said("player-name"), said_by(aster), "{at}: the one on the field");

            // A party of one kind: the slots name nobody, and the player is the heroine again.
            walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap().follow_names(None);
            walk.settle();
            let tree = walk.tree(MenuScreen::HUD);
            for row in ["party-first", "party-second", "party-third"] {
                assert!(!tree.is_visible(tree.find(&format!("{row}-name")).unwrap()), "{at}: {row}");
            }
            let player = tree.strings().find(|(node, _)| *node == "player-name").expect("text").1.to_owned();
            assert_eq!(player, said_by(heroine), "{at}");
            wrong.extend(walk.wrong);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The character screen names who the HUD does, the member on the field, whose mesh its showcase draws: the
/// heroine with a party of one kind.
#[test]
fn the_character_screen_names_the_member_on_the_field() {
    let mut walk = Walk::new(assets(), "en", false, SIZES[0], Device::Keyboard);
    walk.menus.open(CHARACTER);
    for (on_field, said) in [(None, "Wanderer"), (Some("character-name-aster"), "Aster"), (None, "Wanderer")]
    {
        walk.menus.model_mut::<CharacterModel>(CHARACTER).unwrap().follow_name(on_field);
        walk.settle();
        walk.check(CHARACTER, false);
        let tree = walk.tree(CHARACTER);
        let name = tree.strings().find(|(node, _)| *node == "name").expect("text").1;
        assert_eq!(name, said, "{on_field:?} on the field");
    }
    assert!(walk.wrong.is_empty(), "{}", walk.wrong.join("\n"));
}

/// A cutscene's every line shows on the HUD with its speaker, as the table says it, in both languages and under
/// pseudo-localization, at every aspect (M3 Q4): low on the screen, clear of its edges, in at most two lines,
/// and gone when nothing's said.
#[test]
fn a_cutscenes_subtitles_show_in_every_language_at_every_aspect() {
    /// The subtitle style's line, its size by its line height, in points.
    const LINE: f32 = 20.0 * 1.4;
    let lines = subtitles();
    assert!(!lines.is_empty(), "no cutscene says anything");
    let mut wrong = Vec::new();
    for (locale, pseudo) in [("en", false), ("ja", false), ("en", true)] {
        let table = table(locale);
        for size in SIZES {
            let mut walk = Walk::new(assets(), locale, pseudo, size, Device::Keyboard);
            walk.menus.open(MenuScreen::HUD);
            for (line, speaker) in &lines {
                let at = format!("{locale}, pseudo {pseudo}, {size:?}: {line}");
                let model = walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
                model.follow_subtitle(Some(line), speaker.as_deref());
                walk.settle();
                walk.check(MenuScreen::HUD, pseudo);
                let tree = walk.tree(MenuScreen::HUD);
                let node = |name| tree.find(name).expect("a node");
                let said = |name| tree.strings().find(|(node, _)| *node == name).expect("text").1;
                assert!(tree.is_visible(node("subtitle-line")), "{at}");
                assert_eq!(tree.is_visible(node("subtitle-speaker")), speaker.is_some(), "{at}");
                if !pseudo {
                    for (name, key) in [("subtitle-line", Some(line)), ("subtitle-speaker", speaker.as_ref())]
                    {
                        let Some(key) = key else { continue };
                        let Pattern::Plain(span) = table.entry(key).expect("in the table").pattern else {
                            panic!("{key} is plain text")
                        };
                        assert_eq!(said(name), table.str(span), "{at}");
                    }
                }
                let band = tree.screen_rect(node("subtitle-band"));
                let text = tree.screen_rect(node("subtitle-line"));
                let (width, height) = (size.0 as f32, size.1 as f32);
                if band.min.x < 0.0 || band.max.x > width || band.max.y > height || band.min.y < height * 0.5
                {
                    wrong.push(format!("{at}: the band's at {band:?}"));
                }
                if text.height() > 2.0 * LINE + 1.0 {
                    wrong.push(format!("{at}: {} points tall, over two lines", text.height()));
                }
            }
            let model = walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
            model.follow_subtitle(None, Some("speaker-wanderer"));
            walk.settle();
            let tree = walk.tree(MenuScreen::HUD);
            assert!(!tree.is_visible(tree.find("subtitle").unwrap()), "{locale}: nothing said shows nothing");
            wrong.extend(walk.wrong);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A cutscene has the screen (M3 Q4): the fight's names and objective fade out with `fight_words`, and its
/// subtitle and its way out stay.
#[test]
fn a_cutscene_hides_the_fights_words_and_keeps_its_own() {
    let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Keyboard);
    walk.menus.open(MenuScreen::HUD);
    let fight = ["player", "enemy", "objective"];
    for (words, cutscene) in [(1.0, false), (0.0, true)] {
        let model = walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
        model.fight_words = words;
        model.can_skip = cutscene;
        model.follow_subtitle(cutscene.then_some("subtitle-court-gate-warning"), Some("speaker-warden"));
        walk.settle();
        walk.check(MenuScreen::HUD, false);
        let tree = walk.tree(MenuScreen::HUD);
        for name in fight {
            assert_eq!(tree.opacity(tree.find(name).unwrap()), words, "{name}");
        }
        for name in ["skip", "subtitle"] {
            assert_eq!(tree.is_visible(tree.find(name).unwrap()), cutscene, "{name}");
        }
    }
    assert!(walk.wrong.is_empty(), "{}", walk.wrong.join("\n"));
}

#[test]
fn a_press_goes_to_the_top_screen_only_and_the_hud_takes_only_its_pause() {
    let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Keyboard);
    walk.menus.open(MenuScreen::HUD);
    walk.settle();
    assert!(!walk.menus.is_modal());
    let model = walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
    model.touch = true;
    walk.settle();

    // A key's nothing to it: that's the fight's.
    walk.key(Scancode::RETURN);
    walk.settle();
    assert!(walk.commands.is_empty(), "{:?}", walk.commands);

    let (pause, size) = {
        let tree = walk.tree(MenuScreen::HUD);
        (tree.screen_rect(tree.find("pause").unwrap()).center(), tree.size())
    };
    assert!(walk.menus.hud_takes(pause / size));
    assert!(!walk.menus.hud_takes(Vec2::new(0.25, 0.5)), "the rest of the frame is the fight's");
    walk.tap(pause);
    assert_eq!(walk.commands, [MenuCommand::Pause]);

    walk.commands.clear();
    walk.menus.open(MenuScreen::PAUSE);
    walk.settle();
    assert!(walk.menus.is_modal());
    // Under the pause, its button doesn't answer.
    walk.tap(pause);
    walk.settle();
    assert!(!walk.commands.contains(&MenuCommand::Pause), "{:?}", walk.commands);
}

/// M4 A8: a press on the frame after a screen closes reaches the screen under it, rather than the one leaving,
/// whose way out takes no input. Each device's, from the settings back to the title.
#[test]
fn a_press_while_a_screen_leaves_reaches_the_one_under_it() {
    for device in [Device::Pad, Device::Keyboard] {
        let mut walk = Walk::new(assets(), "en", false, (1280, 720), device);
        walk.menus.open(MenuScreen::TITLE);
        walk.settle();
        walk.choose(MenuScreen::TITLE, "settings");
        assert!(walk.menus.is_open(SETTINGS));
        assert_eq!(walk.tree(MenuScreen::TITLE).focus_name(), Some("settings"));

        // Back, and the very next press: the settings are still on their way out.
        match device {
            Device::Pad => walk.pad(sapphire_input::PadButton::East),
            _ => walk.key(Scancode::ESCAPE),
        }
        assert!(
            !walk.menus.is_open(SETTINGS) && walk.menus.tree(SETTINGS).is_some(),
            "leaving, by {device:?}"
        );
        walk.down();
        assert!(walk.menus.tree(SETTINGS).is_some(), "the press came while they left, by {device:?}");
        walk.settle();
        assert!(walk.menus.tree(SETTINGS).is_none());
        assert_eq!(walk.tree(MenuScreen::TITLE).focus_name(), Some("leave"), "by {device:?}");
    }
}

/// A late frame brings a double tap whole. The second tap was at the row too, and one back still closes what it
/// opened.
#[test]
fn two_taps_in_one_update_open_a_screen_once() {
    for (from, row, opened) in [
        (MenuScreen::TITLE, "settings", SETTINGS),
        (MenuScreen::PAUSE, "photo", PHOTO),
        (REMAP_PAD, "tab-keyboard", REMAP_KEYS),
    ] {
        let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Finger);
        walk.menus.open(from);
        walk.settle();
        let position = {
            let tree = walk.tree(from);
            tree.screen_rect(tree.find(row).unwrap()).center()
        };
        let at = walk.now();
        for phase in [TouchPhase::Down, TouchPhase::Up, TouchPhase::Down, TouchPhase::Up] {
            let tap = sapphire_input::RawInput::Touch { finger: 1, phase, position };
            walk.menus.controls_mut().push(at, tap);
        }
        walk.settle();
        assert!(walk.menus.is_open(opened), "{row} opens its screen");
        walk.back(opened);
        assert!(!walk.menus.is_open(opened), "{row} opened its screen twice");
    }
}

/// A late frame brings a press that opens a screen and a back whole, by the key or the row that goes back. The screen
/// opens over the one it was opened from, which stays and doesn't do what its own back does: leave the game, say.
#[test]
fn a_back_in_the_update_that_opens_a_screen_isnt_the_one_unders() {
    let mut wrong = Vec::new();
    for (from, row, opened) in [
        (MenuScreen::TITLE, "settings", SETTINGS),
        (MenuScreen::PAUSE, "photo", PHOTO),
        (SETTINGS, "display", DISPLAY),
        (REMAP_PAD, "light", MenuScreen::REMAP_LISTEN),
    ] {
        for by_row in [false, true] {
            let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Finger);
            walk.menus.open(from);
            walk.settle();
            walk.drag_to(from, row);
            let tree = walk.tree(from);
            let center = |node: &str| tree.find(node).map(|node| tree.screen_rect(node).center());
            let mut taps = vec![center(row).unwrap()];
            if by_row {
                let Some(back) = center("back") else { continue };
                taps.push(back);
            }
            let at = walk.now();
            for position in taps {
                for phase in [TouchPhase::Down, TouchPhase::Up] {
                    let tap = sapphire_input::RawInput::Touch { finger: 1, phase, position };
                    walk.menus.controls_mut().push(at, tap);
                }
            }
            if !by_row {
                for down in [true, false] {
                    let key = sapphire_input::RawInput::Key { scancode: Scancode::ESCAPE, down };
                    walk.menus.controls_mut().push(at, key);
                }
            }
            walk.settle();
            let up = (walk.menus.is_open(from), walk.menus.is_open(opened));
            if up != (true, true) || !walk.commands.is_empty() {
                wrong.push(format!("{row}, back by row {by_row}: up {up:?}, asked {:?}", walk.commands));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A cutscene's skip shows only while one can be skipped, and a tap on it asks for the skip; the banner shows
/// what it's given, from the tables.
#[test]
fn the_huds_skip_and_banner_show_when_asked() {
    let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Finger);
    walk.menus.open(MenuScreen::HUD);
    walk.settle();
    let skip = walk.tree(MenuScreen::HUD).find("skip").unwrap();
    let banner = walk.tree(MenuScreen::HUD).find("banner").unwrap();
    assert!(!walk.tree(MenuScreen::HUD).is_visible(skip) && !walk.tree(MenuScreen::HUD).is_visible(banner));

    let model = walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
    model.can_skip = true;
    model.has_banner = true;
    model.banner = "hud-banner-victory".to_owned();
    walk.settle();
    let tree = walk.tree(MenuScreen::HUD);
    assert!(tree.is_visible(skip) && tree.is_visible(banner));
    assert!(tree.problems().is_empty(), "{:?}", tree.problems());
    let at = tree.screen_rect(skip).center();
    walk.tap(at);
    assert_eq!(walk.commands, [MenuCommand::Skip]);
}

#[test]
fn back_means_what_each_screen_says() {
    let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Keyboard);
    walk.menus.open(MenuScreen::TITLE);
    walk.settle();
    walk.key(Scancode::ESCAPE);
    walk.settle();
    assert_eq!(walk.commands, [MenuCommand::Leave], "a title has nowhere else to go");
    assert!(walk.menus.is_open(MenuScreen::TITLE), "and it stays until whoever holds it says");
    walk.commands.clear();
    walk.menus.close(MenuScreen::TITLE);
    walk.settle();

    walk.menus.open(MenuScreen::PAUSE);
    walk.settle();
    walk.key(Scancode::ESCAPE);
    walk.settle();
    assert_eq!(walk.commands, [MenuCommand::Resume]);
    assert!(walk.menus.tree(MenuScreen::PAUSE).is_none());
}

/// What opens the pause from the fight closes it, as `combat_bindings.ron` says, and means nothing anywhere else.
#[test]
fn start_and_p_close_the_pause_and_no_other_screen() {
    type Press = (&'static str, fn(&mut Walk));
    let presses: [Press; 2] =
        [("Start", |walk| walk.pad(sapphire_input::PadButton::Start)), ("P", |walk| walk.key(Scancode::P))];
    for (name, press) in presses {
        let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Keyboard);
        walk.menus.open(MenuScreen::TITLE);
        walk.settle();
        press(&mut walk);
        walk.settle();
        assert!(walk.commands.is_empty(), "{name} on the title: {:?}", walk.commands);
        walk.menus.close(MenuScreen::TITLE);
        walk.settle();

        walk.menus.open(MenuScreen::PAUSE);
        walk.settle();
        walk.menus.open(SETTINGS);
        walk.settle();
        press(&mut walk);
        walk.settle();
        assert!(walk.commands.is_empty(), "{name} over the settings: {:?}", walk.commands);
        assert!(walk.menus.is_open(SETTINGS) && walk.menus.is_open(MenuScreen::PAUSE), "{name}");
        walk.menus.close(SETTINGS);
        walk.settle();

        press(&mut walk);
        walk.settle();
        assert_eq!(walk.commands, [MenuCommand::Resume], "{name}");
        assert!(walk.menus.tree(MenuScreen::PAUSE).is_none(), "{name}");
    }
}

#[test]
fn a_slow_wipe_covers_the_hud_and_shares_its_language_and_pages() {
    use game_ui::wipe::{WipeAsk, ZoneWipe};
    use sapphire_look::UiPageState;

    for (locale, loading) in [("en", "Loading"), ("ja", "読み込み中")] {
        let mut layer = assets().assets;
        layer.documents = vec![document_in("zone_wipe", &[content().join("ui")])];
        let mut wipe = ZoneWipe::new(layer, Atlas::paint()).unwrap();
        let mut walk = Walk::new(assets(), locale, false, (1920, 1080), Device::Keyboard);
        walk.menus.open(MenuScreen::HUD);
        let mut pages = UiPageState { store: 1, batch: 0 };
        let mut resident = Vec::new();
        let mut before = Vec::new();
        for frame in 0..150 {
            let ask = match frame {
                0 => None,
                1..=105 => Some(WipeAsk::Cover),
                _ => Some(WipeAsk::Clear),
            };
            wipe.follow(ask, 1.0 / 60.0);
            wipe.follow_warm_up(Default::default());
            walk.frame += 1;
            walk.menus.update(walk.now());
            walk.menus.follow_pages(pages);
            walk.list.reset();
            walk.menus.draw_with_wipe(walk.size, &mut walk.list, &mut wipe);
            let list = &walk.list;
            pages = list.page_state;
            assert_eq!(list.viewport, [1920.0, 1080.0]);
            if frame == 0 {
                resident.clone_from(&list.page_uploads);
                before.clone_from(&list.quads);
                assert!(!resident.is_empty());
            } else {
                for new in &list.page_uploads {
                    assert!(
                        resident.iter().all(|old| old.page != new.page
                            || old.x + old.width <= new.x
                            || new.x + new.width <= old.x
                            || old.y + old.height <= new.y
                            || new.y + new.height <= old.y),
                        "a loading glyph overwrote the HUD"
                    );
                }
            }
            if frame == 50 {
                assert!(wipe.covered());
                let slats = &list.quads[before.len()..];
                assert_eq!(slats.len(), 6);
                for (row, slat) in slats.iter().enumerate() {
                    assert_eq!(slat.origin, [0.0, row as f32 * 180.0]);
                    assert_eq!(slat.axis_x, [1920.0, 0.0]);
                    assert_eq!(slat.axis_y, [0.0, 180.0]);
                    assert_eq!((slat.color[3], slat.color_end[3]), (255, 255));
                }
            }
            if frame == 104 {
                let tree = wipe.tree();
                assert!(tree.is_visible(tree.find("loading-text").unwrap()));
                assert!(tree.strings().any(|(node, text)| node == "loading-text" && text == loading));
            }
        }
        assert!(wipe.clear());
        assert_eq!(walk.list.quads, before);
    }
}

#[test]
fn leaving_settings_cancels_the_first_delete_press() {
    let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Finger);
    walk.menus.set_voice_pack(VoicePack::Held { megabytes: 48 });
    walk.menus.open(MenuScreen::TITLE);
    walk.settle();
    for _ in 0..2 {
        walk.choose(MenuScreen::TITLE, "settings");
        walk.choose(SETTINGS, "voice-pack");
        assert!(walk.commands.is_empty(), "each visit needs a second press");
        walk.key(Scancode::ESCAPE);
        walk.settle();
        assert!(!walk.menus.is_open(SETTINGS));
    }
}

#[test]
fn a_capture_during_entry_closes_the_listener() {
    for key in [Scancode::H, Scancode::ESCAPE, Scancode::K] {
        let mut walk = Walk::new(assets(), "en", false, (1280, 720), Device::Keyboard);
        walk.menus.open(REMAP_KEYS);
        walk.settle();
        walk.focus(REMAP_KEYS, "light");
        walk.key(Scancode::RETURN);
        assert!(walk.menus.is_remapping());
        walk.key(key);
        walk.settle();
        assert!(walk.menus.tree(MenuScreen::REMAP_LISTEN).is_none());
        assert_eq!(walk.menus.is_open(MenuScreen::REMAP_TAKEN), key == Scancode::K);
        assert_eq!(walk.menus.is_remapping(), key == Scancode::K);
        assert_eq!(
            walk.commands,
            if key == Scancode::H { vec![MenuCommand::SettingsChanged] } else { vec![] }
        );
    }
}

#[test]
fn a_platform_with_no_way_out_offers_none() {
    let settings = PlayerSettings::default();
    let Screens { assets, menus: screens } = assets();
    let setup = MenuSetup {
        screens,
        settings,
        bindings: sapphire_controls::default_bindings().unwrap(),
        can_leave: false,
        can_mark: false,
        pseudo: false,
        version: support::VERSION.to_owned(),
    };
    let menus = GameMenus::new(assets, Atlas::paint(), setup).unwrap();
    let mut walk = Walk {
        menus,
        size: (844, 390),
        frame: 0,
        list: UiDrawList::default(),
        device: Device::Keyboard,
        commands: Vec::new(),
        wrong: Vec::new(),
    };
    walk.menus.open(MenuScreen::TITLE);
    walk.settle();
    let tree = walk.tree(MenuScreen::TITLE);
    assert!(!tree.is_visible(tree.find("leave").unwrap()));
    assert_eq!(tree.unreachable(), Vec::<&str>::new());

    let at = walk.now();
    walk.menus.controls_mut().push(
        at,
        sapphire_input::RawInput::GamepadAdded { pad: 0, kind: sapphire_platform::GamepadType::XboxOne },
    );
    walk.key(Scancode::ESCAPE);
    walk.key(Scancode::BACKSPACE);
    walk.pad(sapphire_input::PadButton::East);
    walk.pad(sapphire_input::PadButton::Back);
    assert!(walk.commands.is_empty());
    walk.choose(MenuScreen::TITLE, "settings");
    assert!(walk.menus.is_open(SETTINGS));
    walk.key(Scancode::ESCAPE);
    walk.settle();
    assert!(!walk.menus.is_open(SETTINGS));
    assert!(walk.commands.is_empty());
}

/// What the documents say and what the code does agree: each screen's document is `<name>.ui.ron` with its
/// sidecar's ID, and reads its kind of model, whose document is what its type has; each node that takes
/// focus does something; and each screen comes in and goes out.
#[test]
fn the_documents_and_the_code_agree() {
    let ui = content().join("ui");
    for kind in [
        ScreenModel::Menu,
        ScreenModel::Character,
        ScreenModel::Dialogue,
        ScreenModel::Hud,
        ScreenModel::Photo,
    ] {
        let model = UiModel::from_document(&std::fs::read_to_string(ui.join(kind.file())).unwrap()).unwrap();
        assert_eq!(model, UiModel::of_model(kind.sample().as_ref()), "{kind:?}");
    }
    let menus = menus();
    menus.require(&OPENED_BY_CODE).expect("the screens the code opens");
    for screen in &menus.screens {
        let name = &screen.name;
        let sidecar = std::fs::read_to_string(ui.join(format!("{name}.ui.ron.meta"))).unwrap();
        assert!(
            sidecar.contains(&screen.document.to_string()),
            "{name}: {} isn't in {sidecar}",
            screen.document
        );
        let document = document_in(name, std::slice::from_ref(&ui));
        assert_eq!(document.model.as_deref(), Some(screen.model.file()), "{name} reads its kind's model");
        for node in document.nodes.iter().filter(|node| node.focus.is_some()) {
            let action = screen.action(&node.name);
            assert!(action.is_some(), "nothing's written for {name}'s {}", node.name);
            let fires = node.focus.as_ref().and_then(|focus| focus.fires.as_deref());
            if action == Some(&RowAction::Nothing) && !node.name.starts_with("skill-") {
                assert!(fires.is_some(), "{name}'s {} does nothing at all", node.name);
            }
        }
        for row in &screen.rows {
            assert!(document.nodes.iter().any(|node| node.name == row.node), "{name} has no {}", row.node);
        }
    }
}

/// Focus landing on a menu's node plays its kick, the document's `focus-<node>`: a node without one is lit with
/// no motion where every other has it. The HUD's buttons are pressed, never walked to, so they have none.
#[test]
fn every_node_a_menu_walks_to_has_its_kick() {
    let ui = content().join("ui");
    for screen in menus().screens.iter().filter(|screen| !matches!(screen.model, ScreenModel::Hud)) {
        let document = document_in(&screen.name, std::slice::from_ref(&ui));
        for node in document.nodes.iter().filter(|node| node.focus.is_some()) {
            let kick = format!("focus-{}", node.name);
            let timeline = document.timelines.iter().find(|timeline| timeline.name == kick);
            let timeline = timeline.unwrap_or_else(|| panic!("{} has no `{kick}`", screen.name));
            assert!(
                timeline.tracks.iter().all(|track| track.node == node.name),
                "{}'s `{kick}` moves its own node",
                screen.name
            );
        }
    }
}

/// M3's pillar 1 for screens, as exit test 2 has it for a boss: a screen added with documents alone (its
/// `.ui.ron` and a row in the menus document, here a fixture's) opens from the pause, shows the menus' own
/// values, takes its rows' actions and goes back, all by the game's own menus; and no Rust names a screen
/// but those the code opens itself. `strings.rs` holds its keys.
#[test]
fn a_new_screen_is_documents() {
    let help = MenuScreen::named("help");
    let dirs = [testdata(), content().join("ui")];
    for device in [Device::Pad, Device::Keyboard, Device::Finger] {
        let mut walk = Walk::new(screens_of(with_help(), &dirs), "ja", false, (1280, 720), device);
        walk.menus.open(MenuScreen::PAUSE);
        walk.settle();
        walk.choose(MenuScreen::PAUSE, "settings");
        assert!(walk.menus.is_open(help), "the pause's row opens it, by {device:?}");
        walk.check(help, false);
        let tree = walk.tree(help);
        let shown = tree.strings().find(|(name, _)| *name == "language").expect("the language").1;
        assert_eq!(shown, "日本語", "it shows what the menus' model holds");
        assert!(walk.menus.model_mut::<MenuModel>(help).is_some_and(|model| model.can_leave));

        walk.choose(help, "settings");
        assert!(walk.menus.is_open(SETTINGS), "its row opens another, by {device:?}");
        walk.back(SETTINGS);
        assert!(walk.menus.is_open(help) && !walk.menus.is_open(SETTINGS));
        walk.back(help);
        assert!(!walk.menus.is_open(help), "its machine takes it out, by {device:?}");
        assert!(walk.menus.is_open(MenuScreen::PAUSE));
        assert!(walk.wrong.is_empty(), "{:?}", walk.wrong);
    }

    // A screen's back says what it does: this one's resumes, as the pause's does.
    let mut walk = Walk::new(screens_of(with_help(), &dirs), "en", false, (1280, 720), Device::Keyboard);
    walk.menus.open(help);
    walk.settle();
    walk.key(Scancode::ESCAPE);
    walk.settle();
    assert_eq!(walk.commands, [MenuCommand::Resume]);

    // No Rust names a screen but those the code opens: every other is the documents'.
    let root = content().join("..");
    let mut named = Vec::new();
    for dir in ["game", "apps", "tools", "crates"] {
        rust_naming_screens(&root.join(dir), &mut named);
    }
    assert!(named.is_empty(), "Rust names a screen by name outside its tests: {named:?}");
}

/// Every `.rs` file under `dir`, past its tests, that names a screen by `MenuScreen::named`, which only
/// `game_ui`'s own [`MenuScreen`] consts may: the screens in [`OPENED_BY_CODE`].
fn rust_naming_screens(dir: &Path, into: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(name.as_str(), "target" | "tests" | "testdata") {
                rust_naming_screens(&path, into);
            }
        } else if name.ends_with(".rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            // A file's unit tests are its own: what ships is what comes before them.
            let shipped = text.split("#[cfg(test)]").next().unwrap_or_default();

            let names = shipped.matches("MenuScreen::named(").count();

            if names > 0 {
                into.push(path.display().to_string());
            }
        }
    }
}

/// M4 A8: two of a fight's lines said at once both show, the earlier above the newest on the one band, each
/// with its speaker, in both languages at every aspect, and the band stays on the screen's lower half. With
/// one line, the earlier's nodes take no room, so a single line draws as it did.
#[test]
fn two_lines_said_at_once_both_show_on_the_band() {
    let mut wrong = Vec::new();
    for locale in ["en", "ja"] {
        let table = table(locale);
        let text = |key: &str| {
            let Pattern::Plain(span) = table.entry(key).expect("in the table").pattern else {
                panic!("{key} is plain text")
            };
            table.str(span).to_owned()
        };
        for size in SIZES {
            let at = format!("{locale}, {size:?}");
            let mut walk = Walk::new(assets(), locale, false, size, Device::Keyboard);
            walk.menus.open(MenuScreen::HUD);
            let model = walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
            model.follow_subtitle(Some("subtitle-swap-in"), Some("speaker-wanderer"));
            walk.settle();
            let one = walk
                .tree(MenuScreen::HUD)
                .screen_rect(walk.tree(MenuScreen::HUD).find("subtitle-line").unwrap());

            let model = walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
            model.follow_earlier_subtitle(Some("subtitle-perfect-dodge"), Some("speaker-wanderer"));
            walk.settle();
            walk.check(MenuScreen::HUD, false);
            let tree = walk.tree(MenuScreen::HUD);
            let node = |name| tree.find(name).expect("a node");
            let said = |name| tree.strings().find(|(node, _)| *node == name).expect("text").1.to_owned();
            for name in ["subtitle-earlier-speaker", "subtitle-earlier", "subtitle-speaker", "subtitle-line"]
            {
                assert!(tree.is_visible(node(name)), "{at}: {name}");
            }
            assert_eq!(said("subtitle-earlier"), text("subtitle-perfect-dodge"), "{at}");
            assert_eq!(said("subtitle-line"), text("subtitle-swap-in"), "{at}");
            assert_eq!(said("subtitle-earlier-speaker"), text("speaker-wanderer"), "{at}");
            let (earlier, newest) =
                (tree.screen_rect(node("subtitle-earlier")), tree.screen_rect(node("subtitle-line")));
            assert!(earlier.max.y <= newest.min.y, "{at}: the earlier above, {earlier:?} over {newest:?}");
            assert!((newest.max.y - one.max.y).abs() < 0.5, "{at}: the newest stays where one line stands");
            let band = tree.screen_rect(node("subtitle-band"));
            if band.min.y < size.1 as f32 * 0.5 || band.max.y > size.1 as f32 {
                wrong.push(format!("{at}: the band's at {band:?}"));
            }

            // The earlier one's time is up: the newest alone, as one line draws.
            let model = walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap();
            model.follow_earlier_subtitle(None, Some("speaker-wanderer"));
            walk.settle();
            let tree = walk.tree(MenuScreen::HUD);
            assert!(!tree.is_visible(tree.find("subtitle-earlier").unwrap()), "{at}");
            assert!(
                !tree.is_visible(tree.find("subtitle-earlier-speaker").unwrap()),
                "{at}: no speaker alone"
            );
            let alone = tree.screen_rect(tree.find("subtitle-line").unwrap());
            assert!((alone.min.y - one.min.y).abs() < 0.5 && (alone.max.y - one.max.y).abs() < 0.5, "{at}");
            wrong.extend(walk.wrong);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn movement_under_the_hud_leaves_the_pause_button_free() {
    use sapphire_input::RawInput;
    use sapphire_platform::TouchPhase;
    let mut walk = Walk::new(assets(), "en", false, (844, 390), Device::Finger);
    walk.menus.open(MenuScreen::HUD);
    walk.settle();
    let hud = walk.tree(MenuScreen::HUD);
    let pause = hud.screen_rect(hud.find("pause").unwrap()).center();
    let at = walk.now();
    walk.menus
        .controls_mut()
        .push(at, RawInput::Touch { finger: 0, phase: TouchPhase::Down, position: Vec2::new(85.0, 300.0) });
    walk.frame();
    walk.tap(pause);
    assert_eq!(walk.commands, [MenuCommand::Pause]);
}

#[test]
fn page_keys_read_a_short_privacy_list_without_activating_a_row() {
    for locale in ["en", "ja"] {
        let mut walk = Walk::new(assets(), locale, false, (480, 270), Device::Keyboard);
        walk.menus.open(PRIVACY);
        walk.settle();
        let list = walk.tree(PRIVACY).find("list").unwrap();
        let offset = |walk: &Walk| walk.tree(PRIVACY).scroll_offset(list).unwrap();
        assert_eq!(offset(&walk), 0.0);
        walk.key(Scancode::PAGE_DOWN);
        walk.settle();
        assert!(offset(&walk) > 0.0);
        walk.key(Scancode::PAGE_UP);
        walk.settle();
        assert_eq!(offset(&walk), 0.0);
        assert!(walk.commands.is_empty());
    }
}

#[test]
fn wardrobe_inherits_the_character_angle_then_turns_its_own_preview() {
    use sapphire_input::RawInput;
    use sapphire_platform::TouchPhase;
    let mut walk = Walk::new(assets(), "en", false, (844, 390), Device::Keyboard);
    let room = MenuScreen::named("wardrobe");
    let yaw = |walk: &Walk| {
        let mut views = Vec::new();
        walk.menus.inset_shots(&mut |shot| views.push((shot.inset, shot.yaw)));
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].0, 0);
        views[0].1
    };
    walk.menus.open(CHARACTER);
    walk.settle();
    walk.menus.turn_insets(0.1);
    walk.frame();
    let character = yaw(&walk);
    assert_ne!(character, 0.);
    walk.choose(CHARACTER, "wardrobe");
    assert_eq!(yaw(&walk), character);
    let tree = walk.tree(room);
    let from = tree.screen_rect(tree.find("showcase").unwrap()).center();
    for (phase, dx) in
        [(TouchPhase::Down, 0.), (TouchPhase::Moved, 15.), (TouchPhase::Moved, 80.), (TouchPhase::Up, 80.)]
    {
        let at = walk.now();
        walk.menus
            .controls_mut()
            .push(at, RawInput::Touch { finger: 1, phase, position: from + Vec2::new(dx, 0.) });
        walk.frame();
    }
    assert_ne!(yaw(&walk), character);
    walk.back(room);
    assert_eq!(yaw(&walk), character);
}

#[test]
fn a_drag_turns_the_photo_only_if_it_begins_on_the_picture() {
    use game_ui::photo::PhotoModel;
    use sapphire_input::RawInput;
    use sapphire_platform::{Event, LifecycleEvent, TouchPhase};
    for locale in ["en", "ja"] {
        let mut walk = Walk::new(assets(), locale, false, (844, 390), Device::Finger);
        walk.menus.open(PHOTO);
        walk.settle();
        let tree = walk.tree(PHOTO);
        let list = tree.screen_rect(tree.find("list").unwrap()).center();
        let outside = Vec2::new(700., 160.);
        let drag = |walk: &mut Walk, phase, position| {
            let at = walk.now();
            walk.menus.controls_mut().push(at, RawInput::Touch { finger: 1, phase, position });
            walk.frame();
            walk.menus.turned()
        };
        assert_eq!(drag(&mut walk, TouchPhase::Down, outside), Vec2::ZERO);
        assert_eq!(walk.menus.model_mut::<PhotoModel>(PHOTO).unwrap().saved, "photo-saved-touch");
        assert_eq!(drag(&mut walk, TouchPhase::Moved, list), list - outside);
        assert_eq!(drag(&mut walk, TouchPhase::Canceled, outside), Vec2::ZERO);
        assert_eq!(drag(&mut walk, TouchPhase::Down, list), Vec2::ZERO);
        assert_eq!(drag(&mut walk, TouchPhase::Moved, outside), Vec2::ZERO);
        assert_eq!(drag(&mut walk, TouchPhase::Up, outside), Vec2::ZERO);

        // The OS can cancel a drag while suspended and reuse that finger on the list.
        assert_eq!(drag(&mut walk, TouchPhase::Down, outside), Vec2::ZERO);
        walk.menus.handle_event(&Event::Lifecycle {
            timestamp: walk.now(),
            event: LifecycleEvent::WillEnterBackground,
        });
        assert_eq!(drag(&mut walk, TouchPhase::Down, list), Vec2::ZERO);
        assert_eq!(drag(&mut walk, TouchPhase::Moved, outside), Vec2::ZERO);
        assert_eq!(drag(&mut walk, TouchPhase::Up, outside), Vec2::ZERO);
        assert_eq!(drag(&mut walk, TouchPhase::Down, outside), Vec2::ZERO);
        assert_eq!(drag(&mut walk, TouchPhase::Up, list), list - outside);
        assert!(walk.commands.is_empty());
    }
}

/// A menu's panel is a little see-through, for the world behind it; over another menu it's solid, or that one's
/// words show among its own (seen on a phone: "Settings" with the pause's title through it).
#[test]
fn a_menu_over_another_shows_none_of_its_words() {
    let mut walk = Walk::new(assets(), "en", false, (844, 390), Device::Finger);
    // The alphas each menu's panel fills with, from the bottom of the stack: its nine pieces each.
    let panels = |walk: &Walk| {
        let navy = walk.list.quads.iter().filter(|quad| quad.color[..3] == [12, 16, 34]);
        let mut alphas: Vec<u8> = navy.map(|quad| quad.color[3]).collect();
        assert_eq!(alphas.len() % 9, 0, "{alphas:?}");
        alphas.dedup();
        alphas
    };
    // The HUD's words under the pause are the world's: its panel stays as it's drawn.
    walk.menus.open(MenuScreen::HUD);
    walk.menus.open(MenuScreen::PAUSE);
    walk.settle();
    assert_eq!(panels(&walk), [225]);
    walk.menus.open(SETTINGS);
    walk.settle();
    assert_eq!(panels(&walk), [225, 255]);
    walk.menus.open(GRAPHICS);
    walk.settle();
    assert_eq!(panels(&walk), [225, 255]);
    walk.menus.close(GRAPHICS);
    walk.settle();
    walk.menus.close(SETTINGS);
    walk.settle();
    assert_eq!(panels(&walk), [225]);
    // Photo mode hides the pause, so its panel has only the world behind it.
    walk.menus.open(PHOTO);
    walk.settle();
    assert_eq!(panels(&walk), [245]);
}

#[test]
fn reopening_dialogue_during_exit_updates_the_replacement() {
    let mut walk = Walk::new(assets(), "en", false, (844, 390), Device::Keyboard);
    let panel = MenuScreen::DIALOGUE;
    walk.menus.open(panel);
    walk.settle();
    walk.menus.close(panel);
    assert!(!walk.menus.is_open(panel));
    assert!(walk.menus.tree(panel).is_some());
    walk.menus.open(panel);
    assert!(walk.menus.is_open(panel));
    walk.menus.model_mut::<DialogueModel>(panel).unwrap().line = "dialogue-guide-ask".to_owned();
    walk.settle();
    assert_eq!(walk.menus.model_mut::<DialogueModel>(panel).unwrap().line, "dialogue-guide-ask");
    walk.menus.close(panel);
    walk.settle();
    assert!(walk.menus.tree(panel).is_none());
}

#[test]
fn dismissing_modals_during_entry_or_capture_always_returns_to_the_hud() {
    let mut walk = Walk::new(assets(), "en", false, (844, 390), Device::Keyboard);
    walk.menus.open(MenuScreen::HUD);
    for frames in [0, 3, 30] {
        walk.menus.open(MenuScreen::PAUSE);
        for _ in 0..frames {
            walk.frame();
        }
        walk.menus.close_all();
        walk.menus.close_all();
        walk.settle();
        assert!(!walk.menus.is_modal());
        assert!(walk.menus.tree(MenuScreen::PAUSE).is_none());
        assert!(walk.menus.is_open(MenuScreen::HUD));
    }
    walk.menus.open(REMAP_KEYS);
    walk.settle();
    walk.choose(REMAP_KEYS, "light");
    assert!(walk.menus.is_remapping());
    walk.menus.close_all();
    walk.settle();
    walk.key(Scancode::F);
    assert!(!walk.menus.is_remapping());
    assert!(walk.menus.settings().remapped.is_empty());
}

#[test]
fn a_nonmodal_screen_yields_its_controls_as_soon_as_it_leaves() {
    let mut screens = assets();
    screens.menus.screens.iter_mut().find(|entry| entry.name == "pause").unwrap().modal = false;
    let mut walk = Walk::new(screens, "en", false, (1280, 720), Device::Finger);
    walk.menus.open(MenuScreen::PAUSE);
    walk.settle();
    let tree = walk.tree(MenuScreen::PAUSE);
    let share = tree.screen_rect(tree.find("settings").unwrap()).center() / tree.size();
    assert!(walk.menus.hud_takes(share));
    walk.menus.close(MenuScreen::PAUSE);
    walk.frame();
    assert!(!walk.menus.hud_takes(share));
}

#[test]
fn focus_follows_a_rows_behavior_when_its_node_changes() {
    let mut screens = assets();
    for (screen, a, b) in
        [("character", "skill-dodge", "skill-art"), ("settings", "voice-language", "voice-pack")]
    {
        let entry = screens.menus.screens.iter_mut().find(|s| s.name == screen).unwrap();
        for row in &mut entry.rows {
            if row.node == a {
                b.clone_into(&mut row.node);
            } else if row.node == b {
                a.clone_into(&mut row.node);
            }
        }
    }
    screens.menus.check().unwrap();
    let mut walk = Walk::new(screens, "en", false, (1280, 720), Device::Keyboard);
    walk.menus.open(CHARACTER);
    walk.settle();
    walk.focus(CHARACTER, "skill-art");
    assert_eq!(walk.menus.model_mut::<CharacterModel>(CHARACTER).unwrap().detail, "character-detail-dodge");
    walk.menus.open(SETTINGS);
    walk.menus.set_voice_pack(VoicePack::Held { megabytes: 48 });
    walk.settle();
    walk.choose(SETTINGS, "voice-language");
    assert_eq!(
        walk.menus.model_mut::<MenuModel>(SETTINGS).unwrap().voice_pack,
        "settings-voice-pack-confirm"
    );
    walk.focus(SETTINGS, "voice-pack");
    assert_ne!(
        walk.menus.model_mut::<MenuModel>(SETTINGS).unwrap().voice_pack,
        "settings-voice-pack-confirm"
    );
}

#[test]
fn settings_open_both_packaged_notices_offline_and_return() {
    use std::fs;

    let root = std::env::temp_dir().join(format!("sapphire-notices-{}", std::process::id()));
    let content = root.join("content");
    fs::create_dir_all(&content).unwrap();
    fs::write(root.join("NOTICES.txt"), "dependency text\n".repeat(140)).unwrap();
    fs::write(content.join("NOTICES.txt"), "font text\nlast entry").unwrap();
    let host = sapphire_platform::Host::with_content_at(&content);
    assert!(host.content().read("NOTICES.txt").is_err(), "ordinary asset names remain lowercase");
    let screen = MenuScreen::named("licenses");
    for locale in ["en", "ja"] {
        let mut walk = Walk::new(assets(), locale, false, (667, 375), Device::Keyboard);
        walk.menus.set_notice_source(host.content().clone());
        walk.menus.open(SETTINGS);
        walk.settle();
        walk.choose(SETTINGS, "display");
        walk.choose(DISPLAY, "text");
        walk.choose(DISPLAY, "text");
        assert_eq!(walk.menus.settings().text_size, game_ui::menus::TextSize::Larger);
        walk.back(DISPLAY);
        walk.choose(SETTINGS, "licenses");
        let shows = |walk: &Walk, expected: &str| {
            walk.tree(screen).strings().any(|(node, text)| node == "body" && text.contains(expected))
        };
        walk.check(screen, false);
        assert!(shows(&walk, "dependency text"));
        let list = walk.tree(screen).find("list").unwrap();
        walk.key(Scancode::PAGE_DOWN);
        walk.settle();
        assert!(walk.tree(screen).scroll_offset(list).unwrap() > 0.0);
        walk.choose(screen, "next");
        walk.check(screen, false);
        assert!(shows(&walk, "font text\nlast entry"));
        assert_eq!(walk.tree(screen).scroll_offset(list), Some(0.0));
        walk.choose(screen, "previous");
        assert!(shows(&walk, "dependency text"));
        assert!(walk.wrong.is_empty(), "{:?}", walk.wrong);
        walk.choose(screen, "back");
        assert!(!walk.menus.is_open(screen));
        assert!(walk.menus.is_open(SETTINGS));
    }
    fs::remove_dir_all(root).unwrap();
}
