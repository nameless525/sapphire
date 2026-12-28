//! Exit test 6's text (M4 A2): every screen's smallest text, in pixels, in both languages, at the player's
//! default sizes and at their smallest, on a Steam Deck's 1280×800, at 1920×1080 and on a phone. Valve's
//! floor for a Deck (its compatibility page, read 2026-11-10) is 9 pixels at 1280×800, aiming for 12; it
//! doesn't say which height it means, so a text's size here is its em, the size its style asks for times
//! every scale on it. The default is held to 12 at 1280×800 and the smallest to 9 everywhere. And at the
//! largest text, every screen still fits, at every aspect a screen ships at: on a phone's, the text grows to
//! "large" at most.

mod support;

use game_ui::menus::{
    DialogueModel, GameMenus, HudModel, MenuModel, MenuScreen, MenuSetup, PARTY_DOWN, PARTY_NEXT,
    PlayerSettings, SubtitleSize, Subtitles, TextSize, VoicePack,
};
use sapphire_look::UiDrawList;
use sapphire_math::Vec2;
use sapphire_platform::Timestamp;
use sapphire_ui::{Atlas, HudDesign, HudLayout, Insets, Rect, UiMetrics};
use support::assets;

/// The frames measured: their size in points, and pixels per point at the display's own scale. A phone's is an
/// iPhone's 2556×1179 at 3 pixels a point, the size the M4 simulator runs at.
const FRAMES: [(&str, (u32, u32), f32); 3] =
    [("1280×800", (1280, 800), 1.0), ("1920×1080", (1920, 1080), 1.0), ("phone", (852, 393), 3.0)];

/// Valve's floor, and what it recommends.
const FLOOR: f32 = 9.0;
const AIM: f32 = 12.0;

/// The aspects a screen ships at, in points, as exit test 4's walk has them: the Deck's 16:10 too (M4 Z3c).
const SIZES: [(u32, u32); 6] = [(1024, 768), (1280, 720), (1280, 800), (1680, 720), (844, 390), (667, 375)];

/// The player's smallest sizes: the interface's, and the subtitles'. The text's smallest is its default.
fn smallest(language: &str) -> PlayerSettings {
    PlayerSettings {
        language: language.to_owned(),
        size: "small".to_owned(),
        text_size: TextSize::Normal,
        subtitles: Subtitles { size: SubtitleSize::Small, ..Subtitles::default() },
        ..PlayerSettings::default()
    }
}

/// The largest text, and the largest subtitles, at the interface's default size. (At its largest size, the
/// title, the pause, the character screen and the dialogue had no room on a phone before M4 A2.)
fn largest(language: &str) -> PlayerSettings {
    PlayerSettings {
        language: language.to_owned(),
        size: "normal".to_owned(),
        text_size: TextSize::Larger,
        subtitles: Subtitles { size: SubtitleSize::Larger, ..Subtitles::default() },
        ..PlayerSettings::default()
    }
}

/// The game's menus as `settings` have them, as a playtest build has them: its pause has every row a store
/// build's has, and the mark (M4 F1).
fn menus_with(settings: PlayerSettings) -> GameMenus {
    let support::Screens { assets, menus: screens } = assets();
    GameMenus::new(
        assets,
        Atlas::paint(),
        MenuSetup {
            screens,
            settings,
            bindings: sapphire_controls::default_bindings().unwrap(),
            can_leave: true,
            can_mark: true,
            pseudo: false,
            version: support::VERSION.to_owned(),
        },
    )
    .unwrap()
}

/// Each of the game's screens, alone, settled at `size` pixels: `look` sees it. The HUD says everything it
/// can: a banner, a cutscene's subtitle, with its speaker, and a party's three slots' words (M5 C9), the
/// longer of them where they differ.
fn each_screen(menus: &mut GameMenus, size: (u32, u32), mut look: impl FnMut(&str, &GameMenus, MenuScreen)) {
    let mut list = UiDrawList::default();
    for entry in &support::menus().screens {
        let screen = MenuScreen::named(&entry.name);
        menus.close_all();
        menus.close(MenuScreen::HUD);
        menus.open(screen);
        let subtitles = menus.settings().subtitles.clone();
        if let Some(hud) = menus.model_mut::<HudModel>(screen) {
            hud.has_banner = true;
            hud.follow_subtitle(Some("subtitle-court-gate-warning"), Some("speaker-warden"));
            hud.follow_subtitle_look(&subtitles);
            hud.has_party = true;
            for (key, shown) in [
                (&mut hud.party_first, &mut hud.has_party_first),
                (&mut hud.party_second, &mut hud.has_party_second),
                (&mut hud.party_third, &mut hud.has_party_third),
            ] {
                PARTY_DOWN.clone_into(key);
                *shown = true;
            }
            hud.party_third = PARTY_NEXT.to_owned();
        }
        for frame in 1..=30u64 {
            menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
            list.reset();
            menus.draw(size, &mut list);
        }
        look(&entry.name, menus, screen);
    }
}

/// The smallest text on every screen and the HUD's numbers, the party slots' seconds too, in pixels, with
/// what it is.
fn smallest_text(settings: &PlayerSettings, (size, display): ((u32, u32), f32)) -> (f32, String) {
    let mut menus = menus_with(settings.clone());
    let mut least = (f32::INFINITY, String::new());
    each_screen(&mut menus, size, |name, menus, screen| {
        let tree = menus.tree(screen).expect("open");
        for (node, pixels) in tree.text_pixels() {
            let pixels = pixels * display;
            if pixels < least.0 {
                least = (pixels, format!("{name}'s {node}"));
            }
        }
    });
    // The fight's bars' numbers, drawn by code at the player's size and text size.
    let pixels_per_point = settings.scale();
    let metrics = UiMetrics::of_pixels(size, pixels_per_point, Insets::default());
    let layout = HudLayout::designed(metrics, HudDesign::shipped());
    for (bars, digits) in [("player", layout.player), ("enemy", layout.enemy), ("boss", layout.boss)] {
        let pixels = digits.digit_height * settings.text_size.scale() * pixels_per_point * display;
        if pixels < least.0 {
            least = (pixels, format!("the HUD's {bars} numbers"));
        }
    }
    let pixels = layout.party.digit_height * settings.text_size.scale() * pixels_per_point * display;
    if pixels < least.0 {
        least = (pixels, "the HUD's party seconds".to_owned());
    }
    least
}

#[test]
#[allow(
    clippy::print_stdout,
    reason = "the sizes measured are the exit test's numbers, read with --nocapture"
)]
fn every_screens_smallest_text_is_legible_on_a_deck_and_everywhere_else() {
    let mut wrong = Vec::new();
    let mut said = Vec::new();
    for language in ["en", "ja"] {
        let default = PlayerSettings { language: language.to_owned(), ..PlayerSettings::default() };
        for (settings, sizes) in [(&default, "default"), (&smallest(language), "smallest")] {
            for (frame, size, display) in FRAMES {
                let (pixels, what) = smallest_text(settings, (size, display));
                said.push(format!("{language}, {sizes} sizes, {frame}: {pixels:.1} px, {what}"));
                let floor = if sizes == "default" && frame == "1280×800" { AIM } else { FLOOR };
                if pixels < floor {
                    wrong.push(format!("{language}, {sizes} sizes, {frame}: {what} is {pixels:.1} px"));
                }
            }
        }
    }
    println!("{}", said.join("\n"));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Larger text is larger, and the default is as designed.
#[test]
fn the_text_size_reaches_every_screen_and_the_subtitles_theirs() {
    let at = |settings: PlayerSettings, size| {
        let mut menus = menus_with(settings);
        let mut sizes = Vec::new();
        each_screen(&mut menus, size, |name, menus, screen| {
            let tree = menus.tree(screen).unwrap();
            sizes.extend(tree.text_pixels().map(|(node, pixels)| (format!("{name}'s {node}"), pixels)));
        });
        sizes
    };
    let default = at(PlayerSettings::default(), (1280, 800));
    let larger = PlayerSettings {
        text_size: TextSize::Larger,
        subtitles: Subtitles { size: SubtitleSize::Large, ..Subtitles::default() },
        ..PlayerSettings::default()
    };
    assert!(default.iter().any(|(node, _)| node == "hud's subtitle-line"), "{default:?}");
    // The subtitles' size is on top of the text's. On a phone's frame the text's is "large" at most.
    for (size, text) in [((1280, 800), 1.5), ((844, 390), 1.25)] {
        let normal = if size == (1280, 800) { default.clone() } else { at(PlayerSettings::default(), size) };
        let larger = at(larger.clone(), size);
        assert_eq!(normal.len(), larger.len());
        for ((node, normal), (_, large)) in normal.iter().zip(&larger) {
            let times = if node.starts_with("hud's subtitle-") { text * 1.25 } else { text };
            assert!((large / normal - times).abs() < 1e-4, "{node} at {size:?}: {normal} to {large}");
        }
    }
}

#[test]
fn every_screen_fits_at_the_largest_sizes_at_every_aspect() {
    let mut wrong = Vec::new();
    for language in ["en", "ja"] {
        let mut menus = menus_with(largest(language));
        for size in SIZES {
            each_screen(&mut menus, size, |name, menus, screen| {
                let overflowing = menus.tree(screen).unwrap().overflowing();
                if !overflowing.is_empty() {
                    wrong.push(format!("{language}, {name} at {size:?}: {overflowing:?} doesn't fit"));
                }
            });
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The interface's largest size fits every screen at every aspect too, at the text's own size (M4 Z3c). On a
/// phone 375 or 390 points tall the pause's rows pushed its title off the top and the character screen's
/// column ran past its back and the dialogue's answers past the top, until each scrolled under what stays:
/// the pause's rows under its title, the character's stats with its skills, over the line that says what one
/// does and the way back, and the dialogue's answers over its line.
#[test]
fn every_screen_fits_at_the_largest_interface_size_at_every_aspect() {
    let mut wrong = Vec::new();
    for language in ["en", "ja"] {
        let settings = PlayerSettings {
            language: language.to_owned(),
            size: "large".to_owned(),
            ..PlayerSettings::default()
        };
        let mut menus = menus_with(settings);
        for size in SIZES {
            each_screen(&mut menus, size, |name, menus, screen| {
                let overflowing = menus.tree(screen).unwrap().overflowing();
                if !overflowing.is_empty() {
                    wrong.push(format!("{language}, {name} at {size:?}: {overflowing:?} doesn't fit"));
                }
            });
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The title's version label (0.1.0) shows what the app handed it, in its corner, inside the frame and clear of
/// the menu: at every aspect a screen ships at, in both languages, at the default sizes, the smallest, the
/// largest text and the largest interface. Where there's no room beside the menu it wraps under it.
#[test]
fn the_titles_version_shows_clear_of_its_menu_at_every_size() {
    let mut wrong = Vec::new();
    let mut beside = 0;
    for language in ["en", "ja"] {
        let default = PlayerSettings { language: language.to_owned(), ..PlayerSettings::default() };
        let large = PlayerSettings { size: "large".to_owned(), ..default.clone() };
        for (sizes, settings) in [
            ("default", default),
            ("smallest", smallest(language)),
            ("largest text", largest(language)),
            ("large", large),
        ] {
            let mut menus = menus_with(settings);
            menus.open(MenuScreen::TITLE);
            let mut list = UiDrawList::default();
            for size in SIZES {
                for frame in 1..=30u64 {
                    menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
                    list.reset();
                    menus.draw(size, &mut list);
                }
                let at = format!("{language}, {sizes} sizes, {size:?}");
                let tree = menus.tree(MenuScreen::TITLE).expect("open");
                let node = |name| tree.find(name).unwrap_or_else(|| panic!("the title has a {name}"));
                let (version, menu) = (node("version"), node("menu"));
                let label = tree.strings().find(|(name, _)| *name == "version-text").map(|(_, text)| text);
                if label != Some(support::VERSION) {
                    wrong.push(format!("{at}: the label says {label:?}"));
                }
                let (version, menu) = (tree.rect(version), tree.rect(menu));
                let frame = Rect { min: Vec2::ZERO, max: tree.size() };
                if !frame.contains_rect(version) {
                    wrong.push(format!("{at}: the label's at {version:?}, outside {frame:?}"));
                }
                if version.overlaps(menu) {
                    wrong.push(format!("{at}: the label at {version:?} meets the menu at {menu:?}"));
                }
                // In the bottom corner: below the menu's top, and beside it unless there's no room.
                if version.max.y < menu.min.y {
                    wrong.push(format!("{at}: the label at {version:?} is above the menu at {menu:?}"));
                }
                if version.min.x >= menu.max.x {
                    beside += 1;
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(beside > 0, "the label never stood beside the menu");
}

/// Every line a subtitle shows, a cutscene's and a fight's voice lines' (M4 A2), stays on the screen at the
/// largest text and subtitles, at every aspect, in both languages (M4 Z3c): its band within the frame, and
/// nothing of the HUD out of its frame. At the default sizes, `menus.rs` holds a cutscene's to two lines as
/// well; at these, on a phone, the longest reaches a little above the frame's middle.
#[test]
fn every_subtitle_stays_on_the_screen_at_the_largest_sizes_at_every_aspect() {
    let mut lines = support::subtitles();
    let cues = sapphire_cues::default_table();
    let spoken = cues.rows().iter().filter_map(|row| row.line.as_deref());
    lines.extend(spoken.map(|line| {
        let key = format!("{}{line}", game_combat::cues::CAPTION_PREFIX);
        (key, Some(game_ui::menus::PLAYER_SPEAKER.to_owned()))
    }));
    assert!(lines.iter().any(|(line, _)| line.starts_with("subtitle-perfect")), "{lines:?}");
    let mut wrong = Vec::new();
    for language in ["en", "ja"] {
        let settings = largest(language);
        let mut menus = menus_with(settings.clone());
        menus.open(MenuScreen::HUD);
        let mut list = UiDrawList::default();
        for size in SIZES {
            for (line, speaker) in &lines {
                let hud = menus.model_mut::<HudModel>(MenuScreen::HUD).expect("the HUD is up");
                hud.follow_subtitle(Some(line), speaker.as_deref());
                hud.follow_subtitle_look(&settings.subtitles);
                for frame in 1..=30u64 {
                    menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
                    list.reset();
                    menus.draw(size, &mut list);
                }
                let at = format!("{language}, {size:?}: {line}");
                let tree = menus.tree(MenuScreen::HUD).unwrap();
                let band = tree.screen_rect(tree.find("subtitle-band").unwrap());
                let (width, height) = (size.0 as f32, size.1 as f32);
                if band.min.x < 0.0 || band.max.x > width || band.max.y > height || band.min.y < 0.0 {
                    wrong.push(format!("{at}: the band's at {band:?} in {size:?}"));
                }
                let overflowing = tree.overflowing();
                if !overflowing.is_empty() {
                    wrong.push(format!("{at}: {overflowing:?} doesn't fit"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What the title says about the save or an update, in its tagline's place, is far longer than the tagline: each such
/// notice stays on the screen, at the default sizes and at the largest, at every aspect, in both languages.
#[test]
fn every_notice_in_the_tagline_s_place_fits_the_title_at_every_aspect() {
    let mut wrong = Vec::new();
    for language in ["en", "ja"] {
        let table = support::table(language);
        let keys = table.entries.iter().map(|entry| table.str(entry.key));
        let notices: Vec<&str> = keys.filter(|key| key.starts_with("title-tagline-")).collect();
        assert!(notices.len() > 1, "{notices:?}");
        let default = PlayerSettings { language: language.to_owned(), ..PlayerSettings::default() };
        let largest = PlayerSettings { size: "large".to_owned(), ..largest(language) };
        for (sizes, settings) in [("default", default), ("largest", largest)] {
            let mut menus = menus_with(settings);
            menus.open(MenuScreen::TITLE);
            let mut list = UiDrawList::default();
            for size in SIZES {
                for &notice in &notices {
                    let model = menus.model_mut::<MenuModel>(MenuScreen::TITLE).expect("the title is up");
                    model.save_notice = notice.to_owned();
                    model.update_room_megabytes = 99_999;
                    for frame in 1..=30u64 {
                        menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
                        list.reset();
                        menus.draw(size, &mut list);
                    }
                    let overflowing = menus.tree(MenuScreen::TITLE).unwrap().overflowing();
                    if !overflowing.is_empty() {
                        wrong.push(format!("{language}, {sizes} sizes, {size:?}: {notice}: {overflowing:?}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a remap says of a press another action has stays on its panel at the largest text, whatever key or
/// button it names, in both languages.
#[test]
fn a_taken_press_s_line_stays_on_its_panel_whatever_it_names() {
    use sapphire_input::{GamepadFamily, Key, Source};

    let mut wrong = Vec::new();
    for language in ["en", "ja"] {
        let mut menus = menus_with(largest(language));
        let mut list = UiDrawList::default();
        for screen in [MenuScreen::REMAP_TAKEN, MenuScreen::REMAP_LISTEN] {
            menus.close_all();
            menus.open(screen);
            for size in SIZES {
                for key in [Key::K, Key::Space, Key::LeftShift, Key::Backspace] {
                    let named = sapphire_controls::glyph(&Source::Key(key), GamepadFamily::Xbox).into_owned();
                    let remap = &mut menus.model_mut::<MenuModel>(screen).expect("the screen is up").remap;
                    remap.pressed.clone_from(&named);
                    remap.kept = true;
                    for frame in 1..=30u64 {
                        menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
                        list.reset();
                        menus.draw(size, &mut list);
                    }
                    let overflowing = menus.tree(screen).unwrap().overflowing();
                    if !overflowing.is_empty() {
                        wrong.push(format!("{language}, {screen:?} at {size:?}, {named}: {overflowing:?}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The Voice pack row's every value stays in its row at the largest text, at every aspect, in both languages.
#[test]
fn every_voice_pack_value_stays_in_its_row_at_the_largest_text() {
    const SETTINGS: MenuScreen = MenuScreen::named("settings");
    let mut wrong = Vec::new();
    for language in ["en", "ja"] {
        let mut menus = menus_with(largest(language));
        menus.open(SETTINGS);
        let mut list = UiDrawList::default();
        for size in SIZES {
            for pack in [
                VoicePack::BuiltIn,
                VoicePack::Held { megabytes: 240 },
                VoicePack::Download { megabytes: 240 },
                VoicePack::Fetching { percent: 100 },
                VoicePack::UpdateFirst,
            ] {
                menus.set_voice_pack(pack);
                for frame in 1..=30u64 {
                    menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
                    list.reset();
                    menus.draw(size, &mut list);
                }
                let overflowing = menus.tree(SETTINGS).unwrap().overflowing();
                if !overflowing.is_empty() {
                    wrong.push(format!("{language}, {size:?}, {pack:?}: {overflowing:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn long_headings_wrap_inside_the_notice_and_remapping_panel() {
    for language in ["en", "ja"] {
        let mut menus = menus_with(largest(language));
        let mut list = UiDrawList::default();
        for (screen, size) in [(MenuScreen::NOTICE, (360, 700)), (MenuScreen::REMAP_LISTEN, (1280, 800))] {
            menus.open(screen);
            for frame in 1..=30 {
                menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
                list.reset();
                menus.draw(size, &mut list);
            }
            let tree = menus.tree(screen).unwrap();
            let overflow = tree.overflowing();
            assert!(
                !overflow.iter().any(|(node, _)| *node == "title"),
                "{language} {screen:?}: {overflow:?}"
            );
            if language == "en" && screen == MenuScreen::NOTICE {
                assert!(tree.rect(tree.find("title").unwrap()).height() > 80.);
            }
        }
    }
}

#[test]
fn short_phones_keep_the_heading_and_reachable_actions_at_both_largest_sizes() {
    for language in ["en", "ja"] {
        let mut menus = menus_with(PlayerSettings { size: "large".to_owned(), ..largest(language) });
        menus.set_can_continue(true);
        menus.set_display_scale(3.);
        let mut list = UiDrawList::default();
        let mut frame = 0;
        for name in ["title", "character", "remap_keys", "remap_pad", "notice"] {
            let screen = MenuScreen::named(name);
            menus.close_all();
            menus.open(screen);
            for (width, height) in [(667, 375), (720, 360), (844, 390)] {
                for _ in 0..30 {
                    frame += 1;
                    menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
                    list.reset();
                    menus.draw((width * 3, height * 3), &mut list);
                }
                let tree = menus.tree(screen).unwrap();
                let overflow = tree.overflowing();
                assert!(overflow.is_empty(), "{language} {name} at {width}: {overflow:?}");
                if screen == MenuScreen::TITLE {
                    let heading = tree.screen_rect(tree.find("name").unwrap());
                    let actions = tree.screen_rect(tree.find("foot").unwrap());
                    assert!(heading.min.y >= 0. && heading.max.y <= actions.min.y);
                    assert_eq!(tree.focus_name(), Some("continue"));
                    assert!(tree.focus_in_view());
                    assert!(actions.height() >= 48.);
                }
            }
        }
    }
}

/// A conversation's answers give way to its line in a small window, down to a list that scrolls: at both
/// largest sizes it's still wholly on screen, with the first answer in it, for a finger or a mouse to reach.
/// Where not even that fits, what runs off is the top: the first answer's middle stays, and a line's "next",
/// under it, stays whole.
#[test]
fn a_small_windows_conversation_keeps_its_answers_on_screen() {
    for language in ["en", "ja"] {
        let mut menus = menus_with(PlayerSettings { size: "large".to_owned(), ..largest(language) });
        let scale = menus.settings().scale();
        let mut list = UiDrawList::default();
        let mut frame = 0;
        menus.open(MenuScreen::DIALOGUE);
        for size in [(667, 375), (480, 270), (400, 250), (393, 300), (320, 400), (320, 240), (640, 200)] {
            let height = size.1 as f32 / scale;
            // The guide's greeting, which goes on by "next", and the question, with its three answers.
            for (line, asks) in [("dialogue-guide-greet", false), ("dialogue-guide-ask", true)] {
                let model = menus.model_mut::<DialogueModel>(MenuScreen::DIALOGUE).unwrap();
                model.speaker = "dialogue-guide-name".to_owned();
                model.line = line.to_owned();
                model.next = !asks;
                for (choice, line) in [
                    (&mut model.first, "dialogue-guide-choice-light"),
                    (&mut model.second, "dialogue-guide-choice-again"),
                    (&mut model.third, "dialogue-guide-choice-leave"),
                ] {
                    choice.shown = asks;
                    line.clone_into(&mut choice.line);
                }
                model.fourth.shown = false;
                for _ in 0..30 {
                    frame += 1;
                    menus.update(Timestamp::from_nanos(1_000_000_000 + frame * 16_666_667));
                    list.reset();
                    menus.draw(size, &mut list);
                }
                let tree = menus.tree(MenuScreen::DIALOGUE).unwrap();
                let [answers, first, panel, next] = ["choices", "first", "panel", "next"]
                    .map(|node| tree.screen_rect(tree.find(node).unwrap()));
                let at = format!("{language} {line} at {size:?}: {answers:?}, over {panel:?}");
                assert!(panel.max.y <= height, "{at}");
                if !asks {
                    assert!(next.min.y >= 0.0 && next.max.y <= height, "{at}: {next:?}");
                    continue;
                }
                assert!(answers.max.y <= panel.min.y, "{at}");
                assert!(answers.contains_rect(first) && first.center().y > 0.0, "{at}: {first:?}");
                // The list's 44 points, the gap under it and the root's padding.
                if panel.max.y - panel.min.y + 44.0 + 6.0 + 20.0 <= height {
                    assert!(answers.min.y >= 0.0, "{at}");
                }
            }
        }
    }
}

/// What a party's slots say stays level with each slot, which `sapphire_ui::CombatHud` draws at one height
/// whatever the text's size, at the smallest and the largest text and at every aspect.
#[test]
fn a_partys_words_stay_level_with_their_slots_at_every_text_size() {
    let mut wrong = Vec::new();
    for settings in ["en", "ja"].iter().flat_map(|language| [smallest(language), largest(language)]) {
        // The interface's default size, which the slots are laid out at.
        let settings = PlayerSettings { size: "normal".to_owned(), ..settings };
        for size in SIZES {
            let mut menus = menus_with(settings.clone());
            let layout = HudLayout::designed(
                UiMetrics::of_pixels(size, settings.scale(), Insets::default()),
                HudDesign::shipped(),
            );
            each_screen(&mut menus, size, |_, menus, screen| {
                if screen != MenuScreen::HUD {
                    return;
                }
                let tree = menus.tree(screen).expect("open");
                for (row, slot) in
                    ["party-first", "party-second", "party-third"].iter().zip(&layout.party.rows)
                {
                    let middle = tree.screen_rect(tree.find(row).expect("a row")).center().y;
                    if (middle - slot.chip.y).abs() > 0.5 {
                        wrong.push(format!(
                            "{}, {:?} text at {size:?}: {row}'s middle is at {middle}, its slot's at {}",
                            settings.language, settings.text_size, slot.chip.y
                        ));
                    }
                }
            });
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn slow_loading_text_follows_the_menu_scale_without_resizing_the_wipe() {
    use game_ui::wipe::{WipeAsk, ZoneWipe};
    let mut layer = assets().assets;
    layer.documents = vec![support::document_in("zone_wipe", &[support::content().join("ui")])];
    let mut wipe = ZoneWipe::new(layer, Atlas::paint()).unwrap();
    let mut menus = menus_with(largest("en"));
    menus.open(MenuScreen::HUD);
    let mut list = UiDrawList::default();
    let mut now = 0;
    for (size, scale) in
        [((1280, 720), TextSize::Larger.scale()), ((844, 390), game_ui::screen::PHONE_TEXT_SCALE)]
    {
        for _ in 0..110 {
            now += 16_666_667;
            menus.update(Timestamp::from_nanos(now));
            wipe.follow(Some(WipeAsk::Cover), 1. / 60.);
            wipe.follow_warm_up(Default::default());
            list.reset();
            menus.draw_with_wipe(size, &mut list, &mut wipe);
        }
        let pixels = wipe.tree().text_pixels().find(|(node, _)| *node == "loading-text").unwrap().1;
        assert!((pixels - 16. * scale * size.1 as f32 / 720.).abs() < 0.01, "{pixels}");
        assert_eq!(list.viewport, [size.0 as f32, size.1 as f32]);
    }
}
