//! Every string the game draws (M3 C3): the game's documents, its cutscenes' subtitles, its dialogues'
//! lines (M3 Q2), its kinds of enemy's names (M4 X2) and its window's title (M3 Z5b) name keys, and only the
//! string tables say what they show, in English and Japanese. Nothing a document, a cutscene or a kind of
//! enemy names is missing from either language, the two have the same keys taking the same variables, no key
//! is one nothing can show, the Japanese says it's machine-quality, and the fonts' character set holds every
//! character the tables use. How a string is added is in `content/loc/en/game_ui.ftl`'s header. `menus.rs`
//! walks every screen in both languages and under pseudo-localization.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_ui::menus::{MenuDocument, MenuScreen, WINDOW_TITLE};
use sapphire_assets::ui::UiDocument;
use sapphire_dialogue::DialogueDocument;
use sapphire_input::{GamepadFamily, Key, PadAxis, PadButton, Source};
use sapphire_pipeline::font::Characters;
use sapphire_platform::Scancode;
use sapphire_strings::{Expression, Part, Pattern, StringTable};
use sapphire_text::{TextStyle, TextSystem, family_list};
use support::{content, document, document_in, kind_names, menus, subtitles, table, testdata, with_help};

const LOCALES: [&str; 2] = ["en", "ja"];

/// The game's documents beside its menus, which the code shows itself: the boot screen (M4 H2) and the zone
/// trip's wipe (M3 W4).
const BESIDE_MENUS: [&str; 2] = ["boot", "zone_wipe"];

fn keys(table: &StringTable) -> BTreeSet<&str> {
    table.entries.iter().map(|entry| table.str(entry.key)).collect()
}

/// What every one of the game's screens names: its keys, and the prefixes its `key_from`s choose whole keys
/// under. The window's title is the one key the app names rather than a screen (M3 Z5b).
fn named() -> (BTreeSet<String>, BTreeSet<String>) {
    let ui = content().join("ui");
    let (mut keys, mut prefixes) = named_in(&menus(), std::slice::from_ref(&ui));
    let beside = BESIDE_MENUS.map(|name| (name.to_owned(), document_in(name, std::slice::from_ref(&ui))));
    let (beside_keys, beside_prefixes) = named_by(beside.into_iter());
    keys.extend(beside_keys);
    prefixes.extend(beside_prefixes);
    keys.insert(WINDOW_TITLE.to_owned());
    (keys, prefixes)
}

/// What every screen of `menus` names, each document from the first of `dirs` that has it: which screens
/// there are is the menus document's, so a screen added there is held here with no change to this file.
fn named_in(menus: &MenuDocument, dirs: &[PathBuf]) -> (BTreeSet<String>, BTreeSet<String>) {
    let documents = menus.screens.iter().map(|screen| (screen.name.clone(), document_in(&screen.name, dirs)));
    named_by(documents)
}

fn named_by(documents: impl Iterator<Item = (String, UiDocument)>) -> (BTreeSet<String>, BTreeSet<String>) {
    let (mut keys, mut prefixes) = (BTreeSet::new(), BTreeSet::new());
    for (screen, document) in documents {
        for (node, text, _) in document.texts() {
            assert!(
                !text.key.is_empty() || text.key_from.is_some(),
                "{screen}: `{}` shows text with no key",
                node.name
            );
            if !text.key.is_empty() {
                keys.insert(text.key.clone());
            }
            if let Some(from) = &text.key_from {
                prefixes.insert(from.prefix.clone());
            }
        }
    }
    (keys, prefixes)
}

/// What every timeline's subtitles say, and who says it: keys a cutscene shows. Then what every dialogue's
/// lines and choices say, and who says them: keys a dialogue's panel shows (M3 Q2). Then every kind of
/// enemy's name: keys the HUD calls its foe (M4 X2).
fn spoken() -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for (line, speaker) in subtitles() {
        keys.insert(line);
        keys.extend(speaker);
    }
    add_said(&content(), &mut keys);
    keys.extend(kind_names().into_keys());
    keys
}

fn add_said(dir: &Path, into: &mut BTreeSet<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            add_said(&path, into);
        } else if path.to_str().is_some_and(|name| name.ends_with(".dialogue.ron")) {
            let dialogue = DialogueDocument::from_ron(&fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            for node in dialogue.nodes {
                if let Some(say) = node.say {
                    into.insert(say.speaker);
                    into.insert(say.line);
                }
                into.extend(node.choices.into_iter().map(|choice| choice.line));
            }
        }
    }
}

fn add_variables(table: &StringTable, expression: Expression, into: &mut BTreeSet<String>) {
    if let Expression::Variable(name) | Expression::NumberVariable { name, .. } = expression {
        into.insert(table.str(name).to_owned());
    }
}

fn variables_of(table: &StringTable, pattern: Pattern, into: &mut BTreeSet<String>) {
    let Pattern::Parts(run) = pattern else { return };
    for &part in table.parts_of(run) {
        match part {
            Part::Text(_) => {}
            Part::Place(expression) => add_variables(table, expression, into),
            Part::Select(index) => {
                let select = table.selects[index as usize];
                add_variables(table, select.selector, into);
                for variant in table.variants_of(select.variants) {
                    variables_of(table, variant.pattern, into);
                }
            }
        }
    }
}

fn variables(table: &StringTable, key: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    variables_of(table, table.entry(key).expect("the key").pattern, &mut found);
    found
}

/// The game's documents are the screens its menus document lists, and those the code shows beside them: a
/// document beside those would show strings no test reads.
#[test]
fn the_game_s_documents_are_its_screens() {
    let mut found: Vec<String> = fs::read_dir(content().join("ui"))
        .unwrap()
        .filter_map(|entry| entry.unwrap().file_name().to_str()?.strip_suffix(".ui.ron").map(str::to_owned))
        .collect();
    found.sort();
    let mut known: Vec<String> = menus().screens.into_iter().map(|screen| screen.name).collect();
    known.extend(BESIDE_MENUS.map(str::to_owned));
    known.sort();
    assert_eq!(found, known);
}

#[test]
fn every_key_a_screen_or_a_cutscene_names_is_in_both_languages() {
    let (mut named, prefixes) = named();
    let spoken = spoken();
    assert!(!spoken.is_empty(), "no cutscene says anything");
    named.extend(spoken);
    for locale in LOCALES {
        let table = table(locale);
        let missing: Vec<_> = named.iter().filter(|key| table.entry(key).is_none()).collect();
        assert!(missing.is_empty(), "{locale} lacks {missing:?}");
        for prefix in &prefixes {
            assert!(
                keys(&table).iter().any(|key| key.starts_with(prefix.as_str())),
                "{locale}: nothing under {prefix}"
            );
        }
    }
}

/// The Voice language row names a voice language as the Language row names a text's (M6 U13a): every language the
/// install voices has its name in both tables, so a voice-only language can't show its key.
#[test]
fn every_voice_language_has_a_name_in_both_languages() {
    for locale in LOCALES {
        let table = table(locale);
        for tag in sapphire_stage::content::VOICE_LANGUAGES {
            let key = format!("settings-language-{tag}");
            assert!(table.entry(&key).is_some(), "{locale} lacks {key}");
        }
    }
}

/// A screen added by documents alone (M3 U9, `menus.rs`'s `a_new_screen_is_documents`) has its keys held as
/// the game's own are, with nothing here naming it: the fixture's are all in both languages, and the same
/// fixture with a key no table has is caught by name.
#[test]
fn a_new_screens_keys_are_held_with_no_change_here() {
    let dirs = [testdata(), content().join("ui")];
    let (keys, _) = named_in(&with_help(), &dirs);
    let (game, _) = named();
    let help = document_in("help", &dirs);
    assert!(
        help.texts().all(|(_, text, _)| text.key.is_empty() || keys.contains(&text.key)),
        "its keys are read"
    );
    for locale in LOCALES {
        let table = table(locale);
        let missing: Vec<_> = keys.iter().filter(|key| table.entry(key).is_none()).collect();
        assert!(missing.is_empty(), "{locale} lacks {missing:?}");
    }

    let source = fs::read_to_string(testdata().join("help.ui.ron")).unwrap();
    let renamed = source.replacen(
        "key: \"settings-language\", style: \"title\"",
        "key: \"help-title\", style: \"title\"",
        1,
    );
    assert_ne!(renamed, source, "the fixture's title as the test knows it");
    let new = UiDocument::from_document(&renamed).unwrap();
    let (keys, _) = named_by(std::iter::once(("help".to_owned(), new)));
    let unknown: Vec<_> =
        keys.iter().filter(|key| !game.contains(*key) && table("en").entry(key).is_none()).collect();
    assert_eq!(unknown, ["help-title"]);
}

/// Every kind of enemy's name is one the HUD can show (M4 X2, after M3 Z3's bosses): under the prefix of the
/// `key_from` that shows it, a boss's bar's or the enemy's name's, which a cook holds to its fonts, and plain
/// text in every language. So a new kind whose name is missing or misplaced fails here rather than showing
/// the document's own name, another kind's.
#[test]
fn every_kind_of_enemy_s_name_is_one_the_hud_can_show() {
    let hud = document(MenuScreen::HUD);
    let prefix_of = |name: &str| {
        let (_, text, _) = hud.texts().find(|(node, _, _)| node.name == name).expect("the HUD's foe's name");
        text.key_from.as_ref().expect("chosen as the fight goes").prefix.clone()
    };
    let (boss_prefix, enemy_prefix) = (prefix_of("boss-name"), prefix_of("enemy-name"));
    let kinds = kind_names();
    assert!(kinds.values().any(|&boss| boss), "some kind of enemy is a boss");
    for (key, &boss) in &kinds {
        let prefix = if boss { &boss_prefix } else { &enemy_prefix };
        assert!(key.starts_with(prefix.as_str()), "{key} isn't under {prefix}");
        for locale in LOCALES {
            let table = table(locale);
            let entry = table.entry(key).unwrap_or_else(|| panic!("{locale} lacks the name {key}"));
            assert!(matches!(entry.pattern, Pattern::Plain(_)), "{locale}: {key} takes a variable");
        }
    }
}

/// Every cutscene's lines and speakers are keys the HUD's subtitle reads (M3 Q4): under the prefixes of its
/// `key_from`s, which a cook holds to its fonts, and plain text, since a subtitle passes no variable.
#[test]
fn every_subtitle_is_one_the_hud_can_show() {
    let hud = document(MenuScreen::HUD);
    let prefix_of = |name: &str| {
        let (_, text, _) = hud.texts().find(|(node, _, _)| node.name == name).expect("the HUD's subtitle");
        text.key_from.as_ref().expect("chosen as it plays").prefix.clone()
    };
    let (line_prefix, speaker_prefix) = (prefix_of("subtitle-line"), prefix_of("subtitle-speaker"));
    let lines = subtitles();
    assert!(!lines.is_empty(), "no cutscene says anything");
    for (line, speaker) in &lines {
        assert!(line.starts_with(&line_prefix), "{line} isn't under {line_prefix}");
        if let Some(speaker) = speaker {
            assert!(speaker.starts_with(&speaker_prefix), "{speaker} isn't under {speaker_prefix}");
        }
        for locale in LOCALES {
            let table = table(locale);
            for key in std::iter::once(line).chain(speaker) {
                let entry = table.entry(key).unwrap_or_else(|| panic!("{locale} lacks {key}"));
                assert!(matches!(entry.pattern, Pattern::Plain(_)), "{locale}: {key} takes a variable");
            }
        }
    }
}

/// Every voice line a fight's cues speak has a caption (M4 A2): `subtitle-<line>`, a key the HUD's subtitle
/// shows, plain text in every language.
#[test]
fn every_voice_line_in_a_fight_has_a_caption() {
    let table = sapphire_cues::default_table();
    let lines: BTreeSet<_> = table.rows().iter().filter_map(|row| row.line.as_deref()).collect();
    assert!(!lines.is_empty(), "the fight says something");
    for locale in LOCALES {
        let strings = support::table(locale);
        for line in &lines {
            let key = format!("{}{line}", game_combat::cues::CAPTION_PREFIX);
            let entry = strings.entry(&key).unwrap_or_else(|| panic!("{locale} lacks {key}"));
            assert!(matches!(entry.pattern, Pattern::Plain(_)), "{locale}: {key} takes a variable");
        }
    }
    assert!(strings_hold(game_ui::menus::PLAYER_SPEAKER), "the player's side is named");
}

/// Whether every language has `key`.
fn strings_hold(key: &str) -> bool {
    LOCALES.iter().all(|locale| table(locale).entry(key).is_some())
}

#[test]
fn both_languages_have_the_same_keys_taking_the_same_variables() {
    let (en, ja) = (table("en"), table("ja"));
    let only_en: Vec<_> = keys(&en).difference(&keys(&ja)).copied().collect();
    let only_ja: Vec<_> = keys(&ja).difference(&keys(&en)).copied().collect();
    assert!(only_en.is_empty() && only_ja.is_empty(), "only in en: {only_en:?}; only in ja: {only_ja:?}");
    for key in keys(&en) {
        assert_eq!(variables(&en, key), variables(&ja, key), "`{key}` takes different variables");
    }
}

#[test]
fn every_key_is_one_a_screen_or_a_cutscene_can_show() {
    let (mut named, prefixes) = named();
    named.extend(spoken());
    for locale in LOCALES {
        let table = table(locale);
        let dead: Vec<_> = keys(&table)
            .into_iter()
            .filter(|key| {
                !named.contains(*key) && !prefixes.iter().any(|prefix| key.starts_with(prefix.as_str()))
            })
            .collect();
        assert!(dead.is_empty(), "{locale}: no screen or cutscene shows {dead:?}");
    }
}

/// Owed a Japanese reader's pass, and saying so where the next writer sees it.
#[test]
fn the_japanese_says_it_is_machine_quality() {
    for entry in fs::read_dir(content().join("loc/ja")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "ftl") {
            let text = fs::read_to_string(&path).unwrap();
            let marked = text
                .lines()
                .take_while(|line| line.starts_with('#'))
                .any(|line| line.starts_with("###") && line.contains("Machine-quality Japanese"));
            assert!(marked, "{} doesn't say it's machine-quality in its resource comment", path.display());
        }
    }
}

#[test]
fn the_character_set_holds_every_character_the_tables_use() {
    let set = Characters::from_document(&fs::read_to_string(content().join("fonts/ui.charset.ron")).unwrap())
        .unwrap();
    for locale in LOCALES {
        let missing: String = table(locale)
            .characters()
            .into_iter()
            .filter(|&c| !c.is_whitespace() && !set.contains(c))
            .collect();
        assert!(missing.is_empty(), "content/fonts/ui.charset.ron lacks {locale}'s {missing}");
    }
}

/// Every name a remap screen can give a key or a pad's button.
fn glyph_names() -> BTreeSet<String> {
    use GamepadFamily::{Generic, Nintendo, PlayStation, Steam, Xbox};
    use PadButton::{
        Back, DpadDown, DpadLeft, DpadRight, DpadUp, East, Guide, LeftPaddle1, LeftPaddle2, LeftShoulder,
        LeftStick, Misc1, Misc2, Misc3, Misc4, Misc5, Misc6, North, RightPaddle1, RightPaddle2,
        RightShoulder, RightStick, South, Start, Touchpad, West,
    };
    let buttons = [
        South,
        East,
        West,
        North,
        Back,
        Guide,
        Start,
        LeftStick,
        RightStick,
        LeftShoulder,
        RightShoulder,
        DpadUp,
        DpadDown,
        DpadLeft,
        DpadRight,
        Misc1,
        RightPaddle1,
        LeftPaddle1,
        RightPaddle2,
        LeftPaddle2,
        Touchpad,
        Misc2,
        Misc3,
        Misc4,
        Misc5,
        Misc6,
    ];
    let axes = [PadAxis::LeftTrigger, PadAxis::RightTrigger];
    let keys = (0..256).map(|usage| Source::Key(Key::from_scancode(Scancode(usage))));
    let pads = buttons.map(Source::Pad).into_iter().chain(axes.map(Source::PadAxis));
    let mut names: BTreeSet<String> =
        keys.map(|key| sapphire_controls::glyph(&key, Xbox).into_owned()).collect();
    for source in pads {
        for family in [Xbox, Steam, PlayStation, Nintendo, Generic] {
            names.insert(sapphire_controls::glyph(&source, family).into_owned());
        }
    }
    names
}

/// A key's or a button's name reaches a screen as a variable, which no cook holds to the fonts: every
/// character of every one is in the shipped character set, and in a font of the role that shows it, in every
/// language.
#[test]
fn every_key_and_button_s_name_draws_in_both_languages() {
    let set = Characters::from_document(&fs::read_to_string(content().join("fonts/ui.charset.ron")).unwrap())
        .unwrap();
    let ui = content().join("ui");
    let mut roles = BTreeSet::new();
    for screen in menus().screens {
        let document = document_in(&screen.name, std::slice::from_ref(&ui));
        let named = document.texts().filter(|(_, text, _)| text.args.iter().any(|arg| arg.name == "glyph"));
        roles.extend(named.map(|(_, _, role)| role.to_owned()));
    }
    assert!(!roles.is_empty(), "no screen shows a key's name");
    let characters: BTreeSet<char> = glyph_names().iter().flat_map(|name| name.chars()).collect();
    assert!(characters.contains(&'\u{25cb}'), "a PlayStation pad's circle");

    let mut system = TextSystem::new();
    for font in support::assets().assets.fonts {
        system.register_font(Arc::new(font.file));
    }
    for locale in LOCALES {
        let table = table(locale);
        for role in &roles {
            let chain = table.font_chain(role).expect("the role's fonts");
            let families = family_list(chain.iter().map(String::as_str));
            let style = TextStyle {
                families: &families,
                size: 18.0,
                weight: 700.0,
                line_height: 1.3,
                locale: Some(locale),
            };
            let mut undrawn = String::new();
            for &character in &characters {
                let shaped = system.shape(character.encode_utf8(&mut [0; 4]), &style, 1.0, None);
                if !set.contains(character) || shaped.glyphs.iter().any(|glyph| glyph.id == 0) {
                    undrawn.push(character);
                }
            }
            assert_eq!(
                undrawn, "",
                "{locale}: `{role}` can't draw these characters of keys' and buttons' names"
            );
        }
    }
}
