//! The HUD's words on a phone, against what `sapphire_ui::CombatHud` draws beside them: they stay off what the
//! device covers, and level with the slots they're about.

mod support;

use game_ui::menus::{HudModel, MenuScreen, PARTY_DOWN, PARTY_NEXT};
use game_ui::screen::{ScreenStack, StackSetup};
use sapphire_look::UiDrawList;
use sapphire_math::Vec2;
use sapphire_platform::Timestamp;
use sapphire_ui::{Atlas, HudDesign, HudLayout, Insets, Rect, UiMetrics, UiTree};

/// What holds each of the HUD's words and buttons that has a corner or an edge to keep to.
const PLACED: [&str; 8] =
    ["player", "party-first", "party-second", "party-third", "enemy", "objective", "corner", "subtitle"];
const ROWS: [&str; 3] = ["party-first", "party-second", "party-third"];

/// A HUD that says everything it can.
fn full_hud() -> HudModel {
    let mut hud = HudModel {
        touch: true,
        can_skip: true,
        has_objective: true,
        has_enemy: true,
        has_boss: true,
        has_party: true,
        has_party_first: true,
        has_party_second: true,
        has_party_third: true,
        party_first: PARTY_DOWN.to_owned(),
        party_second: PARTY_DOWN.to_owned(),
        party_third: PARTY_NEXT.to_owned(),
        ..HudModel::default()
    };
    let name = "character-name-wanderer";
    hud.follow_names(Some((name, [Some(name); 3])));
    hud.follow_subtitle(Some("subtitle-court-gate-warning"), Some("speaker-warden"));
    hud
}

fn rect(tree: &UiTree, name: &str) -> Rect {
    tree.screen_rect(tree.find(name).unwrap_or_else(|| panic!("a node {name}")))
}

/// On a phone with a notch, and a tablet whose bars cover its top and bottom, in both languages.
#[test]
fn the_words_keep_off_what_the_device_covers_and_level_with_the_party() {
    let mut wrong = Vec::new();
    for (size, insets) in [
        (Vec2::new(844.0, 390.0), Insets { left: 47.0, top: 0.0, right: 47.0, bottom: 21.0 }),
        (Vec2::new(812.0, 375.0), Insets { left: 50.0, top: 0.0, right: 50.0, bottom: 21.0 }),
        (Vec2::new(1180.0, 820.0), Insets { left: 0.0, top: 24.0, right: 0.0, bottom: 20.0 }),
    ] {
        for locale in ["en", "ja"] {
            let assets = support::assets().assets;
            let setup = StackSetup { locale: locale.to_owned(), pseudo: false, scale: 1.0 };
            let mut stack = ScreenStack::new(assets.tables, assets.fonts, Atlas::paint(), setup).unwrap();
            stack
                .push(
                    &support::document(MenuScreen::HUD),
                    Box::new(full_hud()),
                    Timestamp::from_nanos(1),
                    vec![],
                )
                .unwrap();
            let metrics = UiMetrics::new(size, insets);
            stack.set_metrics(metrics);
            let mut list = UiDrawList::default();
            for second in 1..=3 {
                stack.set_now(Timestamp::from_nanos(second * 1_000_000_000));
                list.reset();
                stack.draw((size.x as u32, size.y as u32), &mut list);
            }

            let tree = stack.tree(0);
            let safe = metrics.safe();
            for name in PLACED {
                let at = rect(tree, name);
                if !safe.contains_rect(at) {
                    wrong.push(format!("{locale}, {size}: {name} at {at:?} leaves {safe:?}"));
                }
            }
            let slots = HudLayout::designed(metrics, HudDesign::shipped()).party.rows;
            for (row, slot) in ROWS.iter().zip(&slots) {
                let at = rect(tree, row);
                if (at.center().y - slot.chip.y).abs() > 0.5 || at.min.x < slot.digits.x - 0.5 {
                    wrong.push(format!("{locale}, {size}: {row} at {at:?} isn't beside {slot:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
