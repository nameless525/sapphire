//! The HUD's words on a phone, against what `sapphire_ui::CombatHud` draws beside them: they stay off what the
//! device covers, and level with the slots they're about.

mod support;

use game_ui::menus::{HudModel, MenuCommand, MenuScreen, PARTY_DOWN, PARTY_NEXT};
use game_ui::screen::{ScreenStack, StackSetup};
use sapphire_look::UiDrawList;
use sapphire_math::Vec2;
use sapphire_platform::Timestamp;
use sapphire_ui::{Atlas, HudDesign, HudLayout, Insets, Rect, UiMetrics, UiTree};
use support::walk::{Device, Walk};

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
        names_enemy: false,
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

/// At the largest interface a phone hasn't the points for the HUD at its full size: 667×375 and 844×390 are
/// these, at 1.2 points to one. Its words shrink with what's drawn beside them, and a finger still finds the
/// pause.
#[test]
fn the_words_shrink_with_the_hud_where_it_has_to_fit() {
    for size in [(556, 312), (703, 325)] {
        for locale in ["en", "ja"] {
            let at = format!("{locale}, {size:?}");
            let mut walk = Walk::new(support::assets(), locale, false, size, Device::Finger);
            walk.menus.open(MenuScreen::HUD);
            *walk.menus.model_mut::<HudModel>(MenuScreen::HUD).unwrap() = full_hud();
            walk.settle();

            let frame = Vec2::new(size.0 as f32, size.1 as f32);
            let layout = HudLayout::designed(UiMetrics::new(frame, Insets::default()), HudDesign::shipped());
            assert!(layout.scale < 1.0, "{at}: the drawn HUD shrinks");
            let tree = walk.tree(MenuScreen::HUD);
            let share = |name| rect(tree, name).center() / tree.size();
            for (row, slot) in ROWS.iter().zip(&layout.party.rows) {
                let middle = share(row).y * frame.y;
                assert!((middle - slot.chip.y).abs() < 0.5, "{at}: {row} at {middle}, {slot:?}");
            }
            let pause = share("pause");
            assert!(walk.menus.hud_takes(pause), "{at}");
            // The edge of it, which a finger's place in the wrong points would miss.
            let corner = rect(tree, "pause");
            let edge = Vec2::new(corner.min.x + 4.0, corner.center().y) / tree.size() * frame;
            walk.tap(edge);
            assert_eq!(walk.commands, [MenuCommand::Pause], "{at}");
        }
    }
}
