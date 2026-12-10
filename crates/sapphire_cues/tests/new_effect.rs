//! "How to add an effect" (`docs/m6-handoff.md`, M6 N11) walked from nothing, with no Rust: a game's library
//! made from the shipped one with a preset copied, renamed and recoloured as an artist edits the text, cooked
//! into a pack beside its sidecar as `cargo xtask content` cooks it, loaded through the asset server as a fight
//! loads it, and fired by a cue row of the table that names it, in a recorded fight.

mod support;

use std::path::PathBuf;
use std::sync::Arc;

use sapphire_assets::effects::Effects;
use sapphire_assets::{AssetBudgets, AssetServer, Handle, MemoryPackSource};
use sapphire_cues::{CueDispatcher, CueTable};
use sapphire_look::VfxFrame;
use sapphire_pipeline::cook::{Cook, CookOptions, cook_dir};
use sapphire_pipeline::meta;
use sapphire_pipeline::pack::{self, pack_cooked};
use sapphire_vfx::EffectLibrary;
use support::Fight;

const SHIPPED_EFFECTS: &str = include_str!("../../sapphire_vfx/default_effects.ron");
const SHIPPED_TABLE: &str = include_str!("../default_cues.ron");

/// The text of the shipped library's effect `name`, from its opening parenthesis to its closing one: what an artist
/// selects to copy.
fn effect_text<'a>(library: &'a str, name: &str) -> &'a str {
    let named = library.find(&format!("name: \"{name}\",")).expect("the preset");
    let start = library[..named].rfind("\n            (\n").expect("its opening") + 1;
    let end =
        start + library[start..].find("\n            ),\n").expect("its closing") + "\n            ),".len();
    &library[start..end]
}

/// A folder of its own under the system's temporary one, gone when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("sapphire_new_effect_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("content/effects")).expect("a scratch folder");
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn an_effect_copied_from_a_preset_cooks_loads_and_fires_from_its_row() {
    // 1. The library: the shipped one, `impact_spark` copied after its last effect as `ember_hit`, its flash green.
    let copied = effect_text(SHIPPED_EFFECTS, "impact_spark")
        .replacen(r#"name: "impact_spark","#, r#"name: "ember_hit","#, 1)
        .replacen(
            "(0.0, (3.6, 3.0, 2.2)), (1.0, (2.2, 1.0, 0.35))",
            "(0.0, (0.6, 3.6, 1.0)), (1.0, (0.3, 2.2, 0.6))",
            1,
        );
    assert!(copied.contains("(0.6, 3.6, 1.0)"), "the flash's colour, as the shipped library writes it");
    let end = SHIPPED_EFFECTS.rfind("\n        ],\n    ),\n)").expect("the list's end");
    let library = format!("{}\n{copied}{}", &SHIPPED_EFFECTS[..end], &SHIPPED_EFFECTS[end..]);

    // 2. Cooked: a source with no sidecar gets one, and the library cooks into the shared pack.
    let scratch = Scratch::new();
    let content = scratch.0.join("content");
    let source = content.join("effects/combat.effects.ron");
    std::fs::write(&source, &library).expect("written");
    let options = CookOptions { cook: Cook::Desktop, cache: None, locked: false, editor: false };
    let report = cook_dir(&content, &scratch.0.join("loose"), &options).expect("cooks");
    let id = meta::read(&meta::sidecar_path(&source)).expect("a sidecar").id;
    pack_cooked(&report, &scratch.0.join("packs"), None).expect("packs");

    // Loaded as a fight loads it.
    let packs = Arc::new(MemoryPackSource::new());
    let shared = std::fs::read(scratch.0.join("packs/shared.spack")).expect("the shared pack");
    packs.insert(pack::SHARED, shared);
    let mut server = AssetServer::new(packs, AssetBudgets::DESKTOP);
    server.mount_now(pack::SHARED).expect("mounts");
    let handle: Handle<Effects> = server.load(id).expect("listed");
    server.finish(&handle, |upload| panic!("{} was sent to the uploader", upload.kind())).expect("loads");
    let effects = EffectLibrary::from_ron(server.get(&handle).expect("loaded").library()).expect("reads");
    assert!(effects.find("ember_hit").is_some() && effects.find("impact_spark").is_some());

    // 3. The cue row: the table names the library by its sidecar's ID, and a light hit fires the new effect.
    let table = SHIPPED_TABLE
        .replacen("        rows: [", &format!("        effect_library: Some(\"{id}\"),\n        rows: ["), 1)
        .replace(r#"effects: [(effect: "cut_spark")],"#, r#"effects: [(effect: "ember_hit")],"#);
    let table = CueTable::from_ron(&table).expect("the table reads");
    assert_eq!(table.effect_library(), Some(id));
    // A row naming what its library lacks is refused when the fight resolves it, naming it.
    let presets = sapphire_world::screen_effects::EffectLibrary::default_effects();
    let tuning = sapphire_camera::CameraTuning::default_tuning();
    let Err(error) = CueDispatcher::new(&table, &EffectLibrary::default_effects(), &presets, &tuning) else {
        panic!("the compiled-in library has no ember_hit");
    };
    let error = error.to_string();
    assert!(error.contains("ember_hit"), "{error}");

    // 4. Fired: in a recorded fight, every light hit's frame shows the green flash, and nothing green shows before
    //    the first.
    let mut fight = Fight::with_library("arena-fight-still", &table, effects);
    let mut frame = VfxFrame::default();
    let green = |frame: &VfxFrame| {
        frame.sprites.iter().any(|sprite| sprite.color.y > 1.5 && sprite.color.y > 3.0 * sprite.color.x)
    };
    let (mut hits, mut green_frames) = (0, 0);
    while let Some(landed) = fight.step() {
        fight.vfx.write_frame(&mut frame, 1.0);
        if hits == 0 && landed == 0 {
            assert!(!green(&frame), "no flash before a hit");
        }
        hits += landed;
        green_frames += usize::from(green(&frame));
    }
    assert!(hits > 0 && green_frames > 0, "{hits} hits, {green_frames} frames with the new flash");
}
