//! The look rule's warnings (M6 W23, `zone::look_rule`) through a whole cook: on every run of it, cooked, cached
//! or up to date, and never in a cooked byte. The rule's lines and words are tested beside it.

use sapphire_assets::material::{DistanceStylization, EnvironmentMaterial};
use sapphire_zone::Zone;

use super::clip_tests::{Tree, by_id};
use super::*;
use crate::material::MaterialSettings;
use crate::test_util::read_aligned;

const ZONE: AssetId = AssetId::from_bytes([0x71; 16]);
const GROUND: AssetId = AssetId::from_bytes([0x72; 16]);

/// The look-dev day, which keeps the rule, and the same day with a grey midday far fog and shade.
fn days() -> (String, String) {
    let day = include_str!("../../../../content/lookdev/lookdev_day.ron");
    let midday = day.find("time: 13.0,").expect("a 13:00 key");
    let (before, from) = day.split_at(midday);
    let grey = from.replacen("far: (color: (1.0, 1.0, 1.0)", "far: (color: (0.6, 0.6, 0.6)", 1).replacen(
        "shadow_tint: (0.3, 0.42, 0.78)",
        "shadow_tint: (0.5, 0.5, 0.6)",
        1,
    );
    let drifted = format!("{before}{grey}");
    assert_eq!(drifted.matches("(0.6, 0.6, 0.6)").count() + drifted.matches("(0.5, 0.5, 0.6)").count(), 2);
    (day.to_owned(), drifted)
}

/// A tree of one zone under `day` and one ground losing `desaturation` by 400 m.
fn tree(name: &str, day: &str, desaturation: f32) -> Tree {
    let tree = Tree::new(name);
    tree.write("day.ron", day.as_bytes());
    let text = r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 16.0), day: Some("day.ron")))"#;
    let zone = tree.write("town.zone.ron", text.as_bytes());
    tree.sidecar(&zone, ZONE, ImportSettings::Zone(zone::ZoneSettings::default()));
    let ground = EnvironmentMaterial {
        distance: DistanceStylization { start: 30.0, end: 400.0, desaturation },
        ..EnvironmentMaterial::default()
    };
    let path = tree.write("ground.material.ron", sapphire_serialize::to_ron(&ground).unwrap().as_bytes());
    tree.sidecar(&path, GROUND, ImportSettings::Material(MaterialSettings::default()));
    tree
}

/// A drifted day warns on its zone and a drab material on itself whether the cook made them, found them as they
/// were or took them from the cache, the same words and the same bytes each time; putting both right ends it.
#[test]
fn a_document_off_the_look_rule_warns_on_every_cook_and_cooks_the_same() {
    let (day, drifted) = days();
    let tree = tree("look-rule", &drifted, 0.4);
    let mut bytes = Vec::new();
    for status in [CookStatus::Cooked, CookStatus::UpToDate, CookStatus::Cached] {
        if status == CookStatus::Cached {
            fs::remove_dir_all(tree.out()).unwrap();
        }
        let report = tree.cook();
        let (zone, ground) = (by_id(&report, ZONE), by_id(&report, GROUND));
        assert_eq!((zone.status, ground.status), (status, status));
        assert_eq!(
            zone.warning.as_deref(),
            Some(
                "its day \"day.ron\" breaks the look rule: at 13:00 `fog.far.color` is (0.6, 0.6, 0.6), a channel \
                 more than 0.2 from 1 by day (it tints the sky's horizon); at 13:00 `shadow_tint` is (0.5, 0.5, \
                 0.6), of saturation 0.1667, under 0.3"
            ),
            "{status:?}"
        );
        assert_eq!(
            ground.warning.as_deref(),
            Some(
                "it breaks the look rule: `distance.desaturation` is 0.4 by 400 m, over 0.15 for open land (an \
                 `end` past 250 m, to 1000 m), where the fog carries depth"
            ),
            "{status:?}"
        );
        assert_eq!(report.assets.iter().filter(|asset| asset.warning.is_some()).count(), 2, "{status:?}");
        bytes.push([zone, ground].map(|asset| fs::read(&asset.output).unwrap()));
    }
    assert!(bytes.iter().all(|cooked| *cooked == bytes[0]), "the same bytes however they came");
    let cooked = read_aligned(&by_id(&tree.cook(), ZONE).output);
    let held = Zone::read(&cooked).unwrap().presentation.day.as_ref().map(|day| day.as_str());
    assert_eq!(held, Some(drifted.as_str()), "the day cooks as it's written");

    tree.write("day.ron", day.as_bytes());
    let ground = EnvironmentMaterial {
        distance: DistanceStylization { start: 30.0, end: 400.0, desaturation: 0.1 },
        ..EnvironmentMaterial::default()
    };
    tree.write("ground.material.ron", sapphire_serialize::to_ron(&ground).unwrap().as_bytes());
    let report = tree.cook();
    assert!(report.assets.iter().all(|asset| asset.warning.is_none()), "both put right");
}
