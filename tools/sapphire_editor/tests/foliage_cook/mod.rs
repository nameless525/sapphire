//! The foliage pane's tests' content and cook (M6 G7), shared by its kittests (`panes.rs`), their script twins and
//! the round trip (`scripts.rs`) and the journal's test of a stroke (`journal.rs`): the grove of `sapphire_zone`'s
//! tests, with a sidecar, on flat ground and a 32 m grid. The cook is this test's own pack, written as the cooker
//! writes one, by ID, and replaced whole through a rename: a zone naming the grove, the grove's kinds (`.sfoliage`),
//! and each cell's set placed by `sapphire_zone`'s own `scatter_set`, through the tile the document names for it, read
//! from beside it. The pipeline's cook of the same is its own tests'. The viewport's test of the cell drawn in 3D
//! (`viewport_stage.rs`, M6 G2c) names the shipped foliage samples' meshes for its kinds ([`Grove::with`]). The zone's
//! colliders (M6 G10, for a wall stroke): a floor whose top is the ground, and a wall on it ([`WALL_FACE`]).
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use sapphire_assets::pack::{Codec, PackAsset, write_pack};
use sapphire_assets::{AssetId, AssetKind};
use sapphire_editor::cook::{CookRefusal, CookResult, Cooked, Runner, Running};
use sapphire_editor::foliage::{Plan, plan};
use sapphire_editor::{Editor, Options};
use sapphire_zone::foliage::{GroundPoint, StrokeTile, Surroundings, scatter_set};
use sapphire_zone::grid::{CellCoord, Grid};
use sapphire_zone::{CookedScatterCell, CookedZoneFoliage, FoliageDocument};

pub const GROVE: &str = include_str!("../../../../crates/sapphire_zone/testdata/grove.foliage.ron");
pub const FOLIAGE_ID: &str = "0f011a9e-0000-4000-8000-000000000001";
/// The zone naming the grove.
pub const ZONE: AssetId = AssetId::from_text("0f011a9e-0000-4000-8000-0000000000c1");
pub const GRID: Grid = Grid { cell_size: 32.0 };
/// The zone's colliders (M6 G10).
pub const COLLIDERS: AssetId = AssetId::from_text("0f011a9e-0000-4000-8000-0000000000c2");
/// The wall's face toward −X: the plane x = 7.5, from 0 to 4 m up, z within 4 to 12.
pub const WALL_FACE: f32 = 7.5;

/// The floor (its top at 0, 32 m a side about the origin) and the wall standing on it, 1 m thick and 4 m tall.
fn colliders() -> Vec<u8> {
    use sapphire_colliders::{ColliderDocument, ColliderEntry, ColliderShape, Group, Rotation};
    let entry = |name: &str, half_extents: [f32; 3], position: [f32; 3]| ColliderEntry {
        name: name.to_owned(),
        shape: ColliderShape::Box { half_extents },
        position,
        rotation: Rotation::None,
        groups: vec![Group::World],
    };
    let colliders = vec![
        entry("floor", [16.0, 0.5, 16.0], [0.0, -0.5, 0.0]),
        entry("wall", [0.5, 2.0, 4.0], [WALL_FACE + 0.5, 2.0, 8.0]),
    ];
    ColliderDocument { colliders }.cook().expect("cooks").to_cooked().expect("cooked").to_vec()
}

/// The grove's content folder and its cook's.
#[derive(Clone, Debug)]
pub struct Grove {
    pub root: PathBuf,
    pub cook: PathBuf,
    pub foliage: PathBuf,
    /// A mesh instance its zone places, if any, and where (M6 G2c): what the viewport's preview lays out
    /// beside the plants. Its bounds are a 2 m cube around it. With one, the pack holds a square for its mesh
    /// and for each of the grove's kinds, so that a zone's streamer can load what it places.
    pub instance: Option<(AssetId, [f32; 3])>,
}

impl Grove {
    /// The grove under `dir`'s `content/g/`, with its sidecar, and an empty cook folder beside it.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self::with(dir, GROVE)
    }

    /// [`Self::new`] with the document `text` in the grove's place.
    #[must_use]
    pub fn with(dir: &Path, text: &str) -> Self {
        let root = dir.join("content");
        let foliage = root.join("g").join("grove.foliage.ron");
        fs::create_dir_all(foliage.parent().expect("a folder")).expect("its folder");
        fs::write(&foliage, text).expect("the grove");
        let id = AssetId::from_text(FOLIAGE_ID);
        let sidecar = sapphire_document::identity::sidecar_text(id, None);
        fs::write(sapphire_document::identity::sidecar_path(&foliage), sidecar).expect("its sidecar");
        let cook = dir.join("cook");
        fs::create_dir_all(&cook).expect("the cook's folder");
        Self { root, cook, foliage, instance: None }
    }

    /// Each cell's set as the grove on disk places it, with the tiles its document names, by cell.
    #[must_use]
    pub fn sets(&self) -> BTreeMap<CellCoord, Vec<u8>> {
        let text = fs::read_to_string(&self.foliage).expect("the grove");
        let document = FoliageDocument::from_ron(&text).expect("it reads");
        document.check().expect("it checks");
        let tiles = self.tiles();
        let flat = |_: f32, _: f32| Some(GroundPoint { height: 0.0, normal: [0.0, 1.0, 0.0] });
        let mut sets = BTreeMap::new();
        for cell in document.cells(GRID).expect("its cells") {
            let tile = document.stroke_tile(cell).map(|id| tiles.get(&id).expect("its tile is beside it"));
            let tile = tile.map(|bytes| {
                let tile = StrokeTile::read(bytes).expect("a tile");
                tile.check_on(GRID, cell).expect("of its cell");
                tile
            });
            let set = scatter_set(&document, &flat, &Surroundings::default(), GRID, cell, tile.as_ref())
                .expect("placed");
            sets.insert(cell, set.to_cooked().expect("cooked").to_vec());
        }
        sets
    }

    /// Every foliage tile under the content folder, by its sidecar's ID.
    #[must_use]
    pub fn tiles(&self) -> BTreeMap<AssetId, Vec<u8>> {
        let mut tiles = BTreeMap::new();
        for entry in fs::read_dir(self.foliage.parent().expect("a folder")).expect("its folder") {
            let path = entry.expect("an entry").path();
            if path.to_str().is_some_and(|name| name.ends_with(".foliagetile")) {
                let id = sapphire_editor::cooked::sidecar_id(&path).expect("a tile's ID");
                tiles.insert(id, fs::read(&path).expect("the tile"));
            }
        }
        tiles
    }

    /// The ID a cell's set is cooked under.
    #[must_use]
    pub fn set_id(cell: CellCoord) -> AssetId {
        ZONE.sub_asset(&format!("scatter.{}.{}", cell.x, cell.z))
    }

    /// Cooks the grove as it is on disk: the pack replaced whole, as a cook replaces it. Its sets, by cell.
    pub fn cook(&self) -> BTreeMap<CellCoord, Vec<u8>> {
        let sets = self.sets();
        let cells: Vec<CookedScatterCell> = sets
            .keys()
            .map(|cell| CookedScatterCell { coord: [cell.x, cell.z], scatter: Self::set_id(*cell) })
            .collect();
        let instances = self.instance.map_or_else(String::new, |(mesh, [x, y, z])| {
            format!(r#"instances: [(id: "rock", mesh: "{mesh}", at: ({x:?}, {y:?}, {z:?}))],"#)
        });
        let document = sapphire_zone::ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (
                grid: (cell_size: 32.0),
                spawners: [(name: "start", position: (1.0, 0.0, 1.0), spawns: "player")],
                {instances}
            ))"#
        ))
        .expect("parses");
        let mut geometry = sapphire_zone::ZoneGeometry::default();
        if let Some((_, at)) = self.instance {
            let bounds =
                sapphire_zone::Bounds { min: at.map(|value| value - 1.0), max: at.map(|value| value + 1.0) };
            geometry.instances.push(bounds);
        }
        let mut zone = document.cook(geometry).expect("cooks");
        let foliage = AssetId::from_text(FOLIAGE_ID);
        zone.presentation.foliage = Some(CookedZoneFoliage { foliage, cells: cells.clone() });
        zone.simulation.colliders = Some(COLLIDERS);
        // Each asset lists what it references, as a cook's pack does: the zone its colliders (M6 G10).
        let encode = |id, kind: AssetKind, bytes: &[u8]| {
            let references = kind.references(bytes).expect("its references");
            PackAsset::encode(id, kind, Codec::None, bytes, references, 1).expect("encoded")
        };
        let text = fs::read_to_string(&self.foliage).expect("the grove");
        let kinds = (FoliageDocument::from_ron(&text).expect("it reads").cook(foliage, |_| Vec::new()))
            .expect("cooks");
        let mut assets = vec![
            encode(ZONE, AssetKind::Zone, &zone.to_cooked().expect("cooked")),
            encode(foliage, AssetKind::Foliage, &kinds.to_cooked().expect("cooked")),
            encode(COLLIDERS, AssetKind::Colliders, &colliders()),
        ];
        for (cell, bytes) in &sets {
            assets.push(encode(Self::set_id(*cell), AssetKind::Scatter, bytes));
        }
        if let Some((mesh, _)) = self.instance {
            let kinds = [
                "2b0f0d43-6d4e-4b59-9b1f-5f3c6f0b8e21",
                "8f5a7c1e-0c3d-4e1b-a2f6-3d9e4b7c5a10",
                "4d2c6b8a-1e3f-4a5b-9c7d-0e1f2a3b4c5d",
            ];
            for id in kinds.into_iter().map(AssetId::from_text).chain([mesh]) {
                assets.push(encode(id, AssetKind::Mesh, &square()));
            }
        }
        let pack = write_pack(assets).expect("a pack");
        let staged = self.cook.join("grove.spack.new");
        fs::write(&staged, pack).expect("written");
        fs::rename(staged, self.cook.join("grove.spack")).expect("in place");
        sets
    }
}

/// The editor's cooker for these tests: each cook the editor asks for (a save's) is [`Grove::cook`] of the files
/// as saved, landed at once.
#[derive(Debug)]
pub struct StandIn(pub Grove);

impl Runner for StandIn {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        self.0.cook();
        Ok(Some(Box::new(Landed)))
    }
}

/// A stand-in's cook, landed.
#[derive(Debug)]
struct Landed;

impl Running for Landed {
    fn finish(&mut self, _: bool) -> Option<CookResult> {
        Some(Ok(Cooked { packs: vec!["grove".to_owned()], files: Vec::new() }))
    }
}

/// An editor on the grove, as `--run` starts one, its cook the grove's and its roots the grove's content.
#[must_use]
pub fn editor(grove: &Grove) -> Editor {
    let mut editor = Editor::new(Options {
        file: Some(grove.foliage.clone()),
        content: Some(grove.cook.clone()),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.documents_mut().set_roots(vec![grove.root.clone()]);
    editor.documents_mut().rescan().expect("a look");
    editor
}

/// The plan of `cell`, `size` a side, drawn from its set as the cook holds it, read back from the packs.
#[must_use]
pub fn plan_of(grove: &Grove, cell: CellCoord, size: u32) -> Plan {
    let cook = sapphire_editor::cooked::Cook::open(&grove.cook).expect("a cook");
    let bytes = cook.read(Grove::set_id(cell)).expect("it reads").expect("the cell's set");
    let set = sapphire_zone::ScatterSet::read(&bytes).expect("a set");
    let text = fs::read_to_string(&grove.foliage).expect("the grove");
    let document = FoliageDocument::from_ron(&text).expect("it reads");
    plan(set, &document, GRID, cell, size)
}

/// The document `text`'s stroke tiles, by cell.
#[must_use]
pub fn tiles_of(text: &str) -> Vec<([i32; 2], AssetId)> {
    let document = FoliageDocument::from_ron(text).expect("it reads");
    document.strokes.iter().map(|entry| (entry.cell, entry.tile)).collect()
}

/// A 1 m square with the default material embedded: a mesh a streamer can load with nothing else.
fn square() -> Vec<u8> {
    use sapphire_assets::material::{AnimeCharacterMaterial, Material};
    use sapphire_assets::mesh::{
        MaterialSlot, Mesh, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
    };
    use sapphire_assets::texture::Swizzle;
    let vertices: Vec<Vertex> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
        .into_iter()
        .map(|[u, v]| Vertex {
            position: [u, 0.0, v],
            normal: [0.0, 1.0, 0.0],
            outline_normal: [0.0, 1.0, 0.0],
            uv: [u, v],
            color: VERTEX_COLOR_NEUTRAL,
            flags: VertexFlags::NONE,
        })
        .collect();
    let indices = vec![0, 2, 1, 1, 2, 3];
    let submeshes = vec![Submesh { first_index: 0, index_count: 6, material: 0 }];
    let document = AnimeCharacterMaterial::default();
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let material = Material::from_document(&document, &swizzles).expect("the default material is valid");
    let slot = MaterialSlot::embedded("ground", material);
    Mesh::from_vertices(&vertices, indices, submeshes, vec![slot], PositionFormat::Float32)
        .to_cooked()
        .expect("a square cooks")
        .into_vec()
}
