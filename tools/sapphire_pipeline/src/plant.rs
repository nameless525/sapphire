//! `sapphire_pipeline gen-plant` (M6 G8): one plant's sources in a game's own content, from its species' spec, so a
//! person adds a tree or ground cover to a zone with a document and a command, and no change to the benchmark's
//! lists ([`crate::bench::trees`], [`crate::bench::cover`]), whose generators it runs.
//!
//! A spec is a `<name>.tree.ron` ([`crate::tree`]) or a `<name>.cover.ron` ([`crate::tree::cover`]). It writes the
//! species' folder, `<out>/<name>/`: a model an age or a variant with its sidecar, the atlas it paints (none for a
//! grass clump) and its materials. Each file's ID is its path's under [`PLANT_ROOT`], the same on every run and
//! machine and none the benchmark's, so a spec changed and run again keeps every ID a zone names.
//!
//! **A changed spec takes `--force`** ([`Existing::Replace`]): without it a file that differs from what the spec makes
//! now is kept, since the last run's output and a hand edit look the same, and the command says so
//! ([`Plant::kept_note`]). It replaces hand edits too.
//!
//! **A plant's name is its own in a content tree,** trees and covers alike, since two of one name claim the same IDs.
//! A folder holding the other form's plant is refused, with `--force` or without: their atlases and materials have the
//! same file names, so each would take some of the other's. One name in two folders is the cook's to refuse.

use std::fs;
use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;

use crate::bench::{self, BenchError};
use crate::check::Role;
use crate::meta;
use crate::samples::{Existing, Generated, write_prepared};
use crate::tree::{self, cover};

/// The root every generated plant's ID derives from ([`plant_id`]).
pub const PLANT_ROOT: AssetId = AssetId::from_text("6e7fc3b5-2b51-4c55-9a7e-0c3a4f5d8e21");

/// The ID of the file at `path` of a plant's sources: `<name>/<file>`.
#[must_use]
pub fn plant_id(path: &str) -> AssetId {
    PLANT_ROOT.sub_asset(path)
}

/// A plant written: what was done with each file, and its models by the IDs a foliage document's kinds name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plant {
    pub generated: Generated,
    /// Each age's or variant's model, under the folder it was written into, with its ID.
    pub models: Vec<(PathBuf, AssetId)>,
    /// Model sidecars needing attention and possible leftovers from an earlier spec.
    pub warnings: Vec<String>,
}

impl Plant {
    /// What to say of files kept though the spec makes others now, if any were: the plant isn't its spec's until
    /// they're replaced.
    #[must_use]
    pub fn kept_note(&self) -> Option<String> {
        let kept = self.generated.kept.len();
        (kept > 0).then(|| {
            format!(
                "the plant isn't its spec's: {kept} kept file(s) differ from what the spec makes now, made from an \
                 earlier spec or atlas or changed by hand. `--force` replaces them all, changes by hand too"
            )
        })
    }
}

/// Writes the plant the spec at `spec` describes into `<out>/<name>/`, its atlas `atlas` a side (else the size its
/// role's budget allows: 1,024 for a tree, 512 for ground cover, which a larger atlas is stored at on desktop, as its
/// row's smaller side is on the phones), as `existing` says of a file there that differs.
/// Refused, with nothing written, for a file that isn't a species' spec, a spec that doesn't hold, one whose file
/// isn't named for it, an atlas that isn't a power of two from 64 to 2,048 (1,024 for ground cover), or a folder that
/// holds a plant of the other form.
pub fn write(spec: &Path, atlas: Option<u32>, out: &Path, existing: Existing) -> Result<Plant, BenchError> {
    let invalid = |why: String| BenchError::Invalid { path: spec.to_owned(), why };
    let file = spec.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let sized = |default: u32, most: u32| {
        let atlas = atlas.unwrap_or(default);
        let fits = atlas.is_power_of_two() && (64..=most).contains(&atlas);
        fits.then_some(atlas)
            .ok_or_else(|| invalid(format!("an atlas of {atlas}: a power of two from 64 to {most}")))
    };
    let named = |stem: &str, name: &str| {
        if stem == name {
            return Ok(());
        }
        Err(invalid(format!("it names its species `{name}`: a spec's file is named for its species")))
    };
    let mut sources = Vec::new();
    let (name, role) = if let Some(stem) = file.strip_suffix(tree::SPEC_EXTENSION) {
        let species = tree::read(spec)?;
        named(stem, &species.name)?;
        alone(&out.join(&species.name), Role::Tree).map_err(invalid)?;
        bench::trees::species_sources_as(&species, sized(1024, 2048)?, &plant_id, &mut sources)?;
        (stem, Role::Tree)
    } else if let Some(stem) = file.strip_suffix(cover::SPEC_EXTENSION) {
        let species = cover::read(spec)?;
        named(stem, &species.name)?;
        alone(&out.join(&species.name), Role::Cover).map_err(invalid)?;
        bench::cover::species_sources_as(&species, sized(512, 1024)?, &plant_id, &mut sources)?;
        (stem, Role::Cover)
    } else {
        let why =
            format!("a plant's spec is a `*{}` or a `*{}`", tree::SPEC_EXTENSION, cover::SPEC_EXTENSION);
        return Err(invalid(why));
    };
    let planned: Vec<_> = sources
        .iter()
        .filter(|source| source.path.ends_with(".glb"))
        .map(|source| out.join(&source.path))
        .collect();
    let outputs = (sources.into_iter())
        .flat_map(|source| {
            let (name, id) = (source.path.clone(), plant_id(&source.path));
            source.into_outputs(name, id)
        })
        .collect();
    let generated = write_prepared(out, outputs, existing)?;
    let mut models = Vec::new();
    let mut warnings = Vec::new();
    for path in &planned {
        let sidecar = meta::sidecar_path(path);
        match meta::read(&sidecar) {
            Ok(meta) if meta.cook && matches!(meta.importer, meta::ImportSettings::Gltf(_)) => {
                models.push((path.clone(), meta.id))
            }
            Ok(_) => warnings.push(format!("{} does not cook a glTF model", sidecar.display())),
            Err(error) => warnings.push(format!("cannot read {} ({error})", sidecar.display())),
        }
    }
    // Only flag pairs that still carry the generator's identity and role. A hand
    // edit or an old kind may still depend on them even with --force.
    let prefix = format!("{name}_");
    if let Ok(entries) = fs::read_dir(out.join(name)) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(file) = path.file_name().and_then(|file| file.to_str()) else { continue };
            if file.starts_with(&prefix)
                && file.ends_with(".glb")
                && !planned.contains(&path)
                && path.is_file()
                && let Ok(meta) = meta::read(&meta::sidecar_path(&path))
                && meta.budget.and_then(|budget| budget.role) == Some(role)
                && meta.id == plant_id(&format!("{name}/{file}"))
            {
                warnings.push(format!("{} ({}) is no longer generated. Check dependent foliage kinds before removing it and its sidecar", path.display(), meta.id));
            }
        }
    }
    warnings.sort();
    Ok(Plant { generated, models, warnings })
}

/// Whether the plant folder `folder` holds no plant of another form than `form`, as its models' sidecars cast them:
/// else why not. A folder that isn't there holds none, and a sidecar that doesn't read is the cook's to refuse.
fn alone(folder: &Path, form: Role) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(folder) else { return Ok(()) };
    let other = (entries.flatten().map(|entry| entry.path()))
        .filter(|path| path.to_str().is_some_and(|path| path.ends_with(".glb.meta")))
        .filter_map(|path| meta::read(&path).ok()?.budget?.role)
        .find(|role| matches!(role, Role::Tree | Role::Cover) && *role != form);
    let Some(other) = other else { return Ok(()) };
    let kind = |role| if role == Role::Tree { "tree" } else { "cover" };
    Err(format!(
        "{} holds a {} of this name, and this is a {}: a plant's name is its own in a content tree, trees and \
         covers alike, so rename one, or delete the folder",
        folder.display(),
        kind(other),
        kind(form)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cook::Cook;
    use crate::test_util::TempDir;

    const GRASS: &str = include_str!("../../../bench/cover/species/meadow_grass.cover.ron");
    const TREE: &str = include_str!("../../../bench/trees/species/broadleaf.tree.ron");
    const BUSH: &str = include_str!("../../../bench/cover/species/bush.cover.ron");

    #[test]
    fn a_plants_sources_keep_their_ids_and_a_hand_edit() {
        let dir = TempDir::new("gen-plant");
        let spec = dir.path().join("ember_grass.cover.ron");
        fs::write(&spec, GRASS.replace("name: \"meadow_grass\"", "name: \"ember_grass\"")).expect("written");
        let out = dir.path().join("content");
        let first = write(&spec, None, &out, Existing::Keep).expect("writes");
        let model = out.join("ember_grass/ember_grass_clump.glb");
        assert_eq!(first.models, [(model.clone(), plant_id("ember_grass/ember_grass_clump.glb"))]);
        let meta = meta::read(&meta::sidecar_path(&model)).expect("its sidecar");
        assert_eq!(meta.id, first.models[0].1, "its sidecar's ID is the one it says");
        assert_ne!(meta.id, bench::asset_id(bench::cover::PART, "ember_grass/ember_grass_clump.glb"));
        // Run again nothing moves, and what a person changed by hand stays unless it's told to replace it.
        let again = write(&spec, None, &out, Existing::Keep).expect("writes");
        assert_eq!((again.generated.created.len(), again.generated.kept.len()), (0, 0));
        let material = out.join("ember_grass/blades.material.ron");
        fs::write(&material, "mine").expect("written");
        let kept = write(&spec, None, &out, Existing::Keep).expect("writes");
        assert_eq!(kept.generated.kept, std::slice::from_ref(&material));
        assert_eq!(fs::read_to_string(&material).expect("there"), "mine");
        write(&spec, None, &out, Existing::Replace).expect("writes");
        assert_ne!(fs::read_to_string(&material).expect("there"), "mine");
    }

    /// A plant at the largest atlas `gen-plant` takes meets its role's row in `check` as made, a tree and a cover
    /// alike: the atlas is painted as asked and stored on each cook at its row's side (M6 Z3).
    #[test]
    fn a_plant_at_the_largest_atlas_meets_its_row() {
        let dir = TempDir::new("gen-plant-largest");
        let out = dir.path().join("content");
        for (file, text, atlas) in [("broadleaf.tree.ron", TREE, 2048), ("bush.cover.ron", BUSH, 1024)] {
            let spec = dir.path().join(file);
            fs::write(&spec, text).expect("written");
            write(&spec, Some(atlas), &out, Existing::Keep).expect("writes");
        }
        let report = crate::check::check(&out).expect("checks");
        let sizes: Vec<(&str, Option<Cook>)> = (report.findings.iter())
            .filter(|finding| finding.rule == crate::check::Rule::MapSize)
            .map(|finding| (finding.source.as_str(), finding.cook))
            .collect();
        assert!(sizes.is_empty(), "{sizes:?}: {report}");
        let maps: Vec<(Role, [u32; 2])> =
            (report.meshes.iter()).map(|mesh| (mesh.role, [mesh.cooks[0].map, mesh.cooks[1].map])).collect();
        assert!(
            maps.contains(&(Role::Tree, [1024, 512])) && maps.contains(&(Role::Cover, [512, 256])),
            "{maps:?}"
        );
    }

    #[test]
    fn a_changed_spec_is_said_to_need_force_and_keeps_its_ids() {
        let dir = TempDir::new("gen-plant-changed");
        let spec = dir.path().join("meadow_grass.cover.ron");
        fs::write(&spec, GRASS).expect("written");
        let out = dir.path().join("content");
        let first = write(&spec, None, &out, Existing::Keep).expect("writes");
        assert_eq!(first.kept_note(), None);
        let model = &first.models[0].0;
        let was = fs::read(model).expect("there");
        let seed = GRASS.lines().find(|line| line.trim_start().starts_with("seed:")).expect("its seed");
        fs::write(&spec, GRASS.replacen(seed, "    seed: 90210,", 1)).expect("written");
        let kept = write(&spec, None, &out, Existing::Keep).expect("writes");
        assert_eq!(kept.generated.kept, std::slice::from_ref(model));
        assert_eq!(fs::read(model).expect("there"), was, "the old model stands");
        let note = kept.kept_note().expect("it says so");
        assert!(
            note.starts_with("the plant isn't its spec's: 1 kept file(s)")
                && note.contains("`--force` replaces them all"),
            "{note}"
        );
        let forced = write(&spec, None, &out, Existing::Replace).expect("writes");
        assert_eq!((forced.generated.replaced.len(), forced.kept_note()), (1, None));
        assert_ne!(fs::read(model).expect("there"), was, "the changed spec's model");
        assert_eq!(forced.models, first.models, "by the same ID");
    }

    /// A failed forced rerun preserves every model, sidecar, atlas and material.
    fn rejected_edits(name: &str, original: &str, edits: &[String], wanted: &[&str]) {
        let dir = TempDir::new(&format!("gen-plant-refused-{name}"));
        let out = dir.path().join("content");
        let spec = dir.path().join(name);
        fs::write(&spec, original).unwrap();
        let files = write(&spec, Some(64), &out, Existing::Keep).unwrap().generated.created;
        let snapshot = || files.iter().map(|path| fs::read(path).unwrap()).collect::<Vec<_>>();
        let before = snapshot();
        for edit in edits {
            fs::write(&spec, edit).unwrap();
            let error = write(&spec, Some(64), &out, Existing::Replace).unwrap_err().to_string();
            assert!(wanted.iter().all(|part| error.contains(*part)), "{error}");
            assert_eq!(before, snapshot());
        }
    }

    #[test]
    fn trees_need_bark_at_every_age_before_replacing_any_file() {
        rejected_edits(
            "broadleaf.tree.ron",
            TREE,
            &[TREE.replace("leader: 0.42", "leader: 0.1"), TREE.replace("thinnest: 0.022", "thinnest: 1.0")],
            &["broadleaf_young", "Bark", "wood.thinnest"],
        );
    }

    #[test]
    fn vines_need_thinnable_clumps_in_every_variant_before_replacing_any_file() {
        const VINE: &str = include_str!("../../../bench/cover/species/vine.cover.ron");
        rejected_edits(
            "vine.cover.ron",
            VINE,
            &[VINE.replace("strands: 5", "strands: 1"), VINE.replace("cards: 14", "cards: 2")],
            &["vine_", "clump", "form.strands", "form.cards"],
        );
    }

    #[test]
    fn reported_models_follow_retained_sidecars_and_renamed_variants() {
        let dir = TempDir::new("gen-plant-sidecars");
        let spec = dir.path().join("meadow_grass.cover.ron");
        fs::write(&spec, GRASS).unwrap();
        let out = dir.path().join("content");
        let run = |mode| write(&spec, None, &out, mode).unwrap();
        let first = run(Existing::Keep);
        let (model, original) = &first.models[0];
        let sidecar = meta::sidecar_path(model);
        let custom = AssetId::from_bytes([42; 16]);
        let text = fs::read_to_string(&sidecar).unwrap();
        fs::write(&sidecar, text.replace(&original.to_string(), &custom.to_string())).unwrap();
        assert_eq!(run(Existing::Keep).models[0].1, custom);
        fs::write(&sidecar, "broken").unwrap();
        let broken = run(Existing::Keep);
        assert!(broken.models.is_empty() && broken.warnings[0].contains("clump.glb.meta"));
        assert_eq!(run(Existing::Replace).models, first.models);
        fs::write(&spec, GRASS.replace("clump", "tuft")).unwrap();
        let renamed = run(Existing::Replace);
        assert_eq!(renamed.warnings.len(), 1);
        assert!(renamed.warnings[0].contains(&original.to_string()) && model.exists());
        fs::remove_file(model).unwrap();
        fs::remove_file(sidecar).unwrap();
        assert!(run(Existing::Keep).warnings.is_empty());
    }

    #[test]
    fn a_tree_and_a_cover_of_one_name_are_never_mixed() {
        let dir = TempDir::new("gen-plant-twin");
        let out = dir.path().join("content");
        let spec = |file: &str, text: &str, name: &str| {
            let spec = dir.path().join(file);
            fs::write(&spec, text.replacen(&format!("name: \"{name}\""), "name: \"twin\"", 1))
                .expect("written");
            spec
        };
        let tree = spec("twin.tree.ron", TREE, "broadleaf");
        let cover = spec("twin.cover.ron", GRASS, "meadow_grass");
        write(&tree, Some(64), &out, Existing::Keep).expect("writes");
        let files = || {
            let names =
                fs::read_dir(out.join("twin")).expect("there").flatten().map(|entry| entry.file_name());
            names.collect::<std::collections::BTreeSet<_>>()
        };
        let trees = files();
        for existing in [Existing::Keep, Existing::Replace] {
            let why = write(&cover, Some(64), &out, existing).expect_err("refused").to_string();
            assert!(why.contains("holds a tree of this name, and this is a cover"), "{why}");
        }
        assert_eq!(files(), trees, "nothing written");
        fs::remove_dir_all(out.join("twin")).expect("removed");
        write(&cover, Some(64), &out, Existing::Keep).expect("writes");
        let why = write(&tree, Some(64), &out, Existing::Keep).expect_err("refused").to_string();
        assert!(why.contains("holds a cover of this name, and this is a tree"), "{why}");
    }

    #[test]
    fn what_isnt_a_plants_spec_is_refused_and_writes_nothing() {
        let dir = TempDir::new("gen-plant-refused");
        let out = dir.path().join("content");
        let refused = |file: &str, text: &str, atlas: Option<u32>| {
            let spec = dir.path().join(file);
            fs::write(&spec, text).expect("written");
            write(&spec, atlas, &out, Existing::Keep).expect_err("refused").to_string()
        };
        assert!(refused("ember.cover.ron", GRASS, None).contains("names its species `meadow_grass`"));
        assert!(
            refused("meadow_grass.cover.ron", GRASS, Some(100)).contains("a power of two from 64 to 1024")
        );
        assert!(refused("meadow_grass.ron", GRASS, None).contains("`*.tree.ron` or a `*.cover.ron`"));
        assert!(!out.exists(), "nothing written");
    }
}
