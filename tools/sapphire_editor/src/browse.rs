//! What the browser knows beyond the files' names (M6 T10): the cook's asset index, what each asset's thumbnail
//! is drawn from, and where an asset is used. Nothing here touches the GPU: [`crate::thumbs`] draws.
//!
//! **The index** is the pipeline's `index.json` (M6 C2, its `index` module), written beside a cook's loose files
//! (`target/content/loose/<cook>/`). The editor reads only what it shows of it ([`CookIndex`]): every asset's
//! kind, pack, cooked file, what it uses and what uses it, and a texture's thumbnail, a level of its tail the cook already wrote,
//! named by its byte range in the texture's cooked file. An index of another version is refused, and a browser with
//! none shows names only, as it did before thumbnails. The editor can't link the pipeline, so [`INDEX_VERSION`]
//! is held to the pipeline's by hand, and a pipeline test fails when the pipeline's moves.
//!
//! **Thumbnails** ([`Subject`]): a texture's is its index's tail level, uploaded as the renderer would; a mesh's is
//! the mesh drawn by a stage of the editor's own. A prefab (an assembly) is drawn as the mesh the cook made of it:
//! its own, where its sidecar cooks one, else its shape in the first zone under the roots that places it with no
//! material swapped and no mirror, which only an editor's cook makes (`cargo xtask content --cook editor`). A mesh's
//! thumbnail is kept as `target/editor_thumbs/<key>.png`, the key a hash of [`THUMBNAIL_VERSION`], the mesh's
//! cooked bytes and those of what it binds per the index's `uses` (a texture's tail level only), so one whose
//! cook changed is drawn again and one that didn't is read back, never drawn twice. The key holds no version of the
//! renderer, so a change to the look (shading, outlines, grade) must bump [`THUMBNAIL_VERSION`] to draw them again.
//! One that has none says why ([`Missing`]): of a kind that has none, or failed.
//!
//! **Where used** ([`where_used`]): every document under the roots, or open, whose text names the asset's ID (a
//! zone naming a prefab, a material a texture), and, with an index, every asset its cook says uses it (a mesh
//! binding a material), by its source, which may be no document (a mesh's `.glb`). Documents are read whole each time it's asked, never each frame.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;
use sapphire_document::{DocumentSet, Kind};
use sapphire_zone::ZoneDocument;
use serde::Deserialize;

/// The asset index's version this reads: the pipeline's `index::VERSION`.
pub const INDEX_VERSION: u32 = 2;

/// The index's file, beside a cook's loose files.
pub const INDEX_FILE: &str = "index.json";

/// Where a mesh's thumbnails are kept, under the build's `target/`: never committed.
pub const THUMBS_FOLDER: &str = "editor_thumbs";

/// What the browser reads of a cook's `index.json` (see the [module docs](self)).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct CookIndex {
    pub version: u32,
    pub assets: BTreeMap<AssetId, Indexed>,
}

/// One asset of the index, as far as the browser reads it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Indexed {
    /// [`sapphire_assets::AssetKind::name`]: `mesh`, `texture`, `material`.
    pub kind: String,
    /// Its source, relative to the cook's roots.
    pub source: String,
    /// Its cooked file, relative to the cook's loose folder.
    pub output: String,
    /// A part its source cooks beside its own asset: a zone's cell or shape, a texture's level.
    #[serde(default)]
    pub part: bool,
    /// The pack it goes in.
    pub pack: String,
    /// What it reaches, as packing reads it, by ID: a mesh's materials, a material's textures.
    #[serde(default)]
    pub uses: Vec<AssetId>,
    /// What reaches it, by ID.
    #[serde(default)]
    pub used_by: Vec<AssetId>,
    #[serde(default)]
    pub texture: Option<IndexedTexture>,
    #[serde(default)]
    pub mesh: Option<IndexedMesh>,
}

/// A mesh's entry, as far as a thumbnail cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct IndexedMesh {
    /// Its skin's joints: 0 for a mesh that stands still.
    pub joints: u32,
}

/// A texture's entry: its cooked format and the thumbnail its tail holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct IndexedTexture {
    /// As the KTX2 file's `VkFormat`.
    pub vk_format: u32,
    pub thumbnail: IndexThumbnail,
}

/// A level the cook wrote, by its byte range in the texture's cooked file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct IndexThumbnail {
    pub level: u32,
    pub width: u32,
    pub height: u32,
    pub offset: u64,
    pub bytes: u64,
}

impl CookIndex {
    /// The index of the cook whose packs are at `packs` (`<target>/content/<cook>`): `<target>/content/loose/<cook>/`.
    #[must_use]
    pub fn loose_of(packs: &Path) -> Option<PathBuf> {
        let cook = packs.file_name()?;
        Some(packs.parent()?.join("loose").join(cook))
    }

    /// Reads the index in `loose`, or says why it can't.
    pub fn read(loose: &Path) -> Result<Self, String> {
        let path = loose.join(INDEX_FILE);
        let text = std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        Self::parse(&text).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// An index's text, refused at another version than [`INDEX_VERSION`].
    pub fn parse(text: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let Version { version } = serde_json::from_str(text).map_err(|error| error.to_string())?;
        if version != INDEX_VERSION {
            return Err(format!(
                "an asset index of version {version}, where the editor reads {INDEX_VERSION}"
            ));
        }
        serde_json::from_str(text).map_err(|error| error.to_string())
    }
}

/// What a thumbnail is drawn from (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    /// A texture's level, `bytes` from `offset` in its cooked file.
    Texture { file: PathBuf, vk_format: u32, width: u32, height: u32, offset: u64, bytes: u64 },
    /// A mesh in a pack, kept at `png` once drawn.
    Mesh { pack: String, mesh: AssetId, png: PathBuf },
}

/// Where a thumbnail of an asset comes from, and why there's none for one that has none.
pub type Found = Result<Subject, Missing>;

/// Why an asset has no thumbnail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Of a kind that has none (a sound, a skinned mesh, a prefab split into cells): nothing's wrong.
    None(String),
    /// It should have one, and something went wrong: a cooked file that doesn't read.
    Failed(String),
}

impl Missing {
    /// Why, in words.
    #[must_use]
    pub fn why(&self) -> &str {
        match self {
            Self::None(why) | Self::Failed(why) => why,
        }
    }
}

/// Changed with anything that changes how a thumbnail is drawn (its size, framing, light or stage), and with any
/// change to the look the renderer gives it (the anime character shading, the outlines, the grade): part of every
/// mesh thumbnail's key, so a new one is drawn rather than an old one read back. The key holds no version of the
/// renderer or its shaders, so a look change that doesn't bump it leaves every kept thumbnail showing the old look,
/// with nothing to say so.
pub const THUMBNAIL_VERSION: u32 = 1;

/// What the browser's thumbnails are drawn from: the cook's index, and the shapes zones place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Thumbnailing {
    /// The cook's loose folder, which the index names files in.
    loose: PathBuf,
    /// Where a mesh's thumbnails are kept.
    thumbs: PathBuf,
    index: CookIndex,
    /// A prefab whose sidecar cooks no mesh, by the zone shape that stands for it: its pack and mesh.
    shapes: BTreeMap<AssetId, (String, AssetId)>,
    /// A prefab a zone splits into its cells (the town), which no one mesh draws whole.
    split: BTreeSet<AssetId>,
    /// A prefab a zone places as it stands whose shape the cook has no mesh of: only an editor's cook makes one.
    uncooked: BTreeSet<AssetId>,
}

impl Thumbnailing {
    /// For the cook whose packs are at `packs`, and the zones under the roots of `documents`. `Err` says why there
    /// are none: no index, most likely, since nothing's cooked.
    pub fn of(packs: &Path, documents: &DocumentSet) -> Result<Self, String> {
        let loose = CookIndex::loose_of(packs).ok_or("the cook's folder has no loose folder beside it")?;
        let index = CookIndex::read(&loose)?;
        let target = packs.parent().and_then(Path::parent).ok_or("the cook isn't under a target folder")?;
        let mut shapes = BTreeMap::new();
        let mut split = BTreeSet::new();
        let mut uncooked = BTreeSet::new();
        for (path, kind) in documents.sidecars().documents() {
            if kind != Kind::Zone {
                continue;
            }
            let (Some(stem), Some(id)) = (Kind::Zone.stem(path), source_id(documents, path)) else {
                continue;
            };
            let Some(zone) =
                std::fs::read_to_string(path).ok().and_then(|text| ZoneDocument::from_ron(&text).ok())
            else {
                continue;
            };
            // With its layers (M6 T8b), whose placements the cook made shapes of as it did the zone's own. One that
            // won't read leaves the zone's own, which is what's known.
            let directory = path.parent().unwrap_or(Path::new(""));
            let read = |named: &str| {
                std::fs::read_to_string(directory.join(named)).map_err(|error| error.to_string())
            };
            let zone =
                if zone.layers.is_empty() { zone } else { zone.clone().read_whole(read).unwrap_or(zone) };
            for placement in &zone.placements {
                if placement.split.is_some() {
                    split.insert(placement.prefab);
                    continue;
                }
                let plain = placement.materials.is_empty() && placement.mirror() == [1.0; 3];
                if plain && !shapes.contains_key(&placement.prefab) {
                    let mesh = id.sub_asset(&placement.shape_name());
                    if index.assets.contains_key(&mesh) {
                        shapes.insert(placement.prefab, (sapphire_zone::pack_name(stem), mesh));
                    } else {
                        uncooked.insert(placement.prefab);
                    }
                }
            }
        }
        uncooked.retain(|prefab| !shapes.contains_key(prefab));
        Ok(Self { loose, thumbs: target.join(THUMBS_FOLDER), index, shapes, split, uncooked })
    }

    /// The index this read.
    #[must_use]
    pub fn index(&self) -> &CookIndex {
        &self.index
    }

    /// Every pack a mesh's thumbnail can be drawn from, sorted: what the thumbnails' stage lays out at its load,
    /// so that none of them builds a pipeline when it's drawn.
    #[must_use]
    pub fn packs(&self) -> Vec<String> {
        let own = (self.index.assets.values())
            .filter(|entry| {
                entry.kind == "mesh" && !entry.part && entry.mesh.is_none_or(|mesh| mesh.joints == 0)
            })
            .map(|entry| entry.pack.clone());
        let shapes = self.shapes.values().map(|(pack, _)| pack.clone());
        let packs: BTreeSet<String> = own.chain(shapes).collect();
        packs.into_iter().collect()
    }

    /// What `id`'s thumbnail is drawn from, or why it has none. A mesh's names its PNG by a hash of what's drawn
    /// (`key`), read here, so call it once an asset, not each frame.
    pub fn subject(&self, id: AssetId) -> Found {
        let own = self.index.assets.get(&id);
        if let Some(Indexed { texture: Some(texture), output, .. }) = own {
            let IndexThumbnail { width, height, offset, bytes, .. } = texture.thumbnail;
            let file = self.loose.join(output);
            return Ok(Subject::Texture { file, vk_format: texture.vk_format, width, height, offset, bytes });
        }
        let none = |why: &str| Err(Missing::None(why.to_owned()));
        let (pack, mesh) = match own {
            Some(Indexed { mesh: Some(mesh), .. }) if mesh.joints > 0 => {
                return none("a skinned mesh, which only a character's stage poses");
            }
            Some(entry) if entry.kind == "mesh" => (entry.pack.clone(), id),
            _ if self.split.contains(&id) && !self.shapes.contains_key(&id) => {
                return none("split into its zone's cells, which no one mesh draws whole");
            }
            _ => match self.shapes.get(&id) {
                Some(shape) => shape.clone(),
                None => {
                    return match own {
                        Some(entry) => Err(Missing::None(format!("a {} has no thumbnail", entry.kind))),
                        None if self.uncooked.contains(&id) => none(
                            "the cook has no mesh of the shape a zone places it as: an editor's cook makes one (cargo xtask content --cook editor)",
                        ),
                        None => none(
                            "no zone places it as it stands (unmirrored, its materials its own), which is the shape a prefab's thumbnail draws",
                        ),
                    };
                }
            },
        };
        let png = self.thumbs.join(format!("{}.png", self.key(mesh).map_err(Missing::Failed)?));
        Ok(Subject::Mesh { pack, mesh, png })
    }

    /// A mesh's thumbnail's key: a hash of [`THUMBNAIL_VERSION`], the mesh's cooked bytes and, per the index's
    /// `uses`, those of each asset it reaches and each that one reaches (its materials, and their textures), a
    /// texture by its tail level alone, so a cook that changes any of them draws it again.
    fn key(&self, mesh: AssetId) -> Result<String, String> {
        self.key_at(THUMBNAIL_VERSION, mesh)
    }

    /// [`Self::key`] as a drawing of `version` keys it.
    fn key_at(&self, version: u32, mesh: AssetId) -> Result<String, String> {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&version.to_le_bytes());
        self.hash_cooked(mesh, &mut hasher)?;
        for &reached in self.uses_of(mesh) {
            self.hash_cooked(reached, &mut hasher)?;
            for &further in self.uses_of(reached) {
                self.hash_cooked(further, &mut hasher)?;
            }
        }
        Ok(hasher.finalize().to_hex()[..32].to_owned())
    }

    /// What the index says `id` reaches, by ID.
    fn uses_of(&self, id: AssetId) -> &[AssetId] {
        self.index.assets.get(&id).map_or(&[], |entry| entry.uses.as_slice())
    }

    /// Adds `id`'s cooked bytes to `hasher`: a texture's tail level alone, read by its range, else the whole file.
    fn hash_cooked(&self, id: AssetId, hasher: &mut blake3::Hasher) -> Result<(), String> {
        use std::io::{Read as _, Seek as _, SeekFrom};
        let entry = self.index.assets.get(&id).ok_or_else(|| format!("the cook's index has no {id}"))?;
        let file = self.loose.join(&entry.output);
        let failed = |error: std::io::Error| format!("{}: {error}", file.display());
        hasher.update(id.to_string().as_bytes());
        match entry.texture {
            Some(IndexedTexture { thumbnail: IndexThumbnail { offset, bytes, .. }, .. }) => {
                let mut opened = std::fs::File::open(&file).map_err(failed)?;
                let length = opened.metadata().map_err(failed)?.len();
                if offset.checked_add(bytes).is_none_or(|end| end > length) {
                    return Err(format!(
                        "{}: the index's tail level ({bytes} bytes at {offset}) runs past its {length}",
                        file.display()
                    ));
                }
                opened.seek(SeekFrom::Start(offset)).map_err(failed)?;
                let mut level = vec![0; usize::try_from(bytes).map_err(|_| "a tail too large")?];
                opened.read_exact(&mut level).map_err(failed)?;
                hasher.update(&level);
            }
            None => {
                hasher.update(&std::fs::read(&file).map_err(failed)?);
            }
        }
        Ok(())
    }
}

/// The ID the sidecar beside `path` gives it, by the set's last look.
fn source_id(documents: &DocumentSet, path: &Path) -> Option<AssetId> {
    documents.sidecars().assets().find(|(source, _)| source == path).map(|(_, id)| id)
}

/// One document that uses an asset, and how it's known to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct User {
    pub path: PathBuf,
    /// Its text names the ID.
    pub names: bool,
    /// The cook's index says what it cooks uses the asset.
    pub cooked: bool,
}

/// A RON escape can hide a UUID from the ordinary text search. Decode only quoted strings that
/// contain escapes. Destructive undo must be able to distinguish a failed scan from no matching ID.
pub(crate) fn escaped_id(source: &str, spelled: &str) -> Result<bool, String> {
    use sapphire_document::text::{self, Kind, Node};

    fn matches(node: &Node, source: &str, spelled: &str) -> bool {
        let names = |child| matches(child, source, spelled);
        match &node.kind {
            Kind::Atom => {
                node.string(source).is_some_and(|s| s.contains('\\'))
                    && ron::from_str::<String>(node.text(source))
                        .is_ok_and(|s| s.eq_ignore_ascii_case(spelled))
            }
            Kind::Struct(fields) => fields.iter().any(|field| names(&field.value)),
            Kind::Seq(items) => items.iter().any(names),
            Kind::Map(entries) => entries.iter().any(|(key, value)| names(key) || names(value)),
        }
    }

    if !source.contains('\\') {
        return Ok(false);
    }
    let tree = text::scan(source).map_err(|error| format!("{} at byte {}", error.what, error.at))?;
    Ok(matches(&tree, source, spelled))
}

/// Every document that uses the asset `id` (see the [module docs](self)), by path, but the asset's own source.
/// The text of a document open is its text as edited.
#[must_use]
pub fn where_used(id: AssetId, documents: &DocumentSet, index: Option<&CookIndex>) -> Vec<User> {
    fn user<'a>(users: &'a mut BTreeMap<PathBuf, User>, path: &Path) -> &'a mut User {
        users.entry(path.to_owned()).or_insert_with(|| User {
            path: path.to_owned(),
            names: false,
            cooked: false,
        })
    }
    let own = documents.sidecars().source_of(id);
    let spelled = id.to_string();
    let mut users: BTreeMap<PathBuf, User> = BTreeMap::new();
    let open: BTreeMap<&Path, AssetId> =
        documents.ids().filter_map(|open| Some((documents.path(open)?, open))).collect();
    let listed: BTreeSet<&Path> =
        documents.sidecars().documents().map(|(path, _)| path).chain(open.keys().copied()).collect();
    for path in listed {
        if own.as_deref() == Some(path) {
            continue;
        }
        let text = match open.get(path) {
            Some(document) => documents.any(*document).map(|document| document.text().to_owned()),
            None => std::fs::read_to_string(path).ok(),
        };
        if text.is_some_and(|text| text.contains(&spelled) || escaped_id(&text, &spelled).unwrap_or(false)) {
            user(&mut users, path).names = true;
        }
    }
    if let Some(index) = index {
        let users_of = index.assets.get(&id).map(|entry| entry.used_by.as_slice()).unwrap_or_default();
        for by in users_of {
            // A part (a zone's cell, a texture's level) has no sidecar: its source is its owner's.
            let source = documents.sidecars().source_of(*by).or_else(|| {
                let source = &index.assets.get(by)?.source;
                let spelled = |path: &PathBuf| path.to_string_lossy().replace('\\', "/");
                documents.sidecars().assets().map(|(path, _)| path).find(|path| {
                    // On a folder's boundary: `myzones/a.ron` isn't `zones/a.ron`.
                    let path = spelled(path);
                    path == *source || path.ends_with(&format!("/{source}"))
                })
            });
            if let Some(source) = source.filter(|source| own.as_ref() != Some(source)) {
                user(&mut users, &source).cooked = true;
            }
        }
    }
    users.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_of_another_version_is_refused_and_what_isnt_read_is_passed_over() {
        let id = "2c0ce8b4-10c6-4cdd-b546-4249a9601188";
        let text = format!(
            r#"{{"version": 2, "source_findings": {{}}, "cook": "desktop", "assets": {{"{id}": {{"kind": "texture", "source": "a.png",
            "output": "a.ktx2", "pack": "content", "bytes": 3, "uses": [], "used_by": [],
            "texture": {{"vk_format": 145, "width": 256, "height": 256, "thumbnail": {{"level": 1, "width": 128,
            "height": 128, "offset": 80, "bytes": 16384}}}}}}}}}}"#
        );
        let index = CookIndex::parse(&text).expect("reads");
        let entry = &index.assets[&id.parse::<AssetId>().expect("an ID")];
        assert_eq!(entry.texture.map(|texture| texture.thumbnail.offset), Some(80));
        let later =
            CookIndex::parse(&text.replacen("\"version\": 2", "\"version\": 3", 1)).expect_err("refused");
        assert!(later.contains("version 3"), "{later}");
    }

    /// A mesh's thumbnail's key follows what it's drawn from: the mesh's bytes, a material's, a texture's tail
    /// level and the drawing's version; a texture's bytes above its tail don't move it.
    #[test]
    fn a_thumbnails_key_follows_what_its_mesh_draws_with() {
        let loose = std::env::temp_dir().join(format!("sapphire_editor_key_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&loose);
        std::fs::create_dir_all(&loose).expect("a folder");
        let (mesh, material, texture) = (
            "2c0ce8b4-10c6-4cdd-b546-4249a9601188",
            "30ccc7f0-62ba-410e-9d3d-1d3e77ee1d1e",
            "c532189a-26a8-424b-81a8-edc34f3b8440",
        );
        let text = format!(
            r#"{{"version": 2, "assets": {{
            "{mesh}": {{"kind": "mesh", "source": "m.glb", "output": "m.bin", "pack": "p", "uses": ["{material}"]}},
            "{material}": {{"kind": "material", "source": "a.ron", "output": "a.bin", "pack": "p",
                "uses": ["{texture}"], "used_by": ["{mesh}"]}},
            "{texture}": {{"kind": "texture", "source": "t.png", "output": "t.ktx2", "pack": "p",
                "used_by": ["{material}"], "texture": {{"vk_format": 145,
                "thumbnail": {{"level": 1, "width": 4, "height": 4, "offset": 9, "bytes": 4}}}}}}}}}}"#
        );
        let thumbnailing = Thumbnailing {
            loose: loose.clone(),
            thumbs: loose.join("thumbs"),
            index: CookIndex::parse(&text).expect("reads"),
            ..Thumbnailing::default()
        };
        let write = |name: &str, bytes: &[u8]| std::fs::write(loose.join(name), bytes).expect("written");
        write("m.bin", b"mesh");
        write("a.bin", b"material");
        write("t.ktx2", b"top leveltail");
        let mesh: AssetId = mesh.parse().expect("an ID");
        let key = || thumbnailing.key(mesh).expect("a key");
        let first = key();
        write("t.ktx2", b"TOP LEVELtail");
        assert_eq!(key(), first, "only the tail level is drawn from");
        write("t.ktx2", b"top leveltale");
        let tail = key();
        assert_ne!(tail, first, "a new tail level");
        write("a.bin", b"materia2");
        let material = key();
        assert_ne!(material, tail, "a new material");
        write("m.bin", b"mesh2");
        let changed = key();
        assert_ne!(changed, material, "a new mesh");
        assert_ne!(
            thumbnailing.key_at(THUMBNAIL_VERSION + 1, mesh).expect("a key"),
            changed,
            "a new drawing"
        );
        let _ = std::fs::remove_dir_all(&loose);
    }

    /// On a cook with no zone shapes (a desktop cook, which the editor falls back to), a prefab a zone places as
    /// it stands says an editor's cook would draw it; one no zone places that way says so.
    #[test]
    fn a_prefab_without_its_shape_cooked_says_which_cook_draws_it() {
        let dir = std::env::temp_dir().join(format!("sapphire_editor_uncooked_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let write = |name: &str, text: &str| {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
            std::fs::write(path, text).expect("written");
        };
        let (zone, placed, mirrored) = (
            "c17be04f-2a65-4e3d-8b90-6df1a4c3e752",
            "2c0ce8b4-10c6-4cdd-b546-4249a9601188",
            "30ccc7f0-62ba-410e-9d3d-1d3e77ee1d1e",
        );
        let meta = |id: &str, importer: &str| {
            format!(
                "(type: \"sapphire::assets::AssetMeta\", version: 1, data: (id: \"{id}\", importer: {importer}(())))"
            )
        };
        write(
            "z/yard.zone.ron",
            &format!(
                r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0), placements: [
                    (id: "a", prefab: "{placed}", at: (0.0, 0.0, 0.0)),
                    (id: "b", prefab: "{mirrored}", at: (2.0, 0.0, 0.0), scale: (-1.0, 1.0, 1.0)),
                ]))"#
            ),
        );
        write("z/yard.zone.ron.meta", &meta(zone, "Zone"));
        write("target/content/loose/desktop/index.json", r#"{"version": 2, "assets": {}}"#);
        let mut documents = DocumentSet::new(vec![dir.join("z")]);
        documents.rescan().expect("scans");
        let thumbnailing =
            Thumbnailing::of(&dir.join("target/content/desktop"), &documents).expect("an index");
        let why = |id: &str| match thumbnailing.subject(id.parse().expect("an ID")) {
            Err(Missing::None(why)) => why,
            other => panic!("{id}: {other:?}"),
        };
        assert!(why(placed).contains("editor's cook"), "{}", why(placed));
        assert!(why(mirrored).starts_with("no zone places it as it stands"), "{}", why(mirrored));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_loose_folder_is_beside_the_packs() {
        let packs = Path::new("repo").join("target").join("content").join("editor");
        let loose = CookIndex::loose_of(&packs).expect("a folder");
        assert_eq!(loose, Path::new("repo").join("target").join("content").join("loose").join("editor"));
    }
}
