//! A zone made of nothing but what streaming reads: a square of cells, each with a merged mesh, some
//! instances and some lights, around a backdrop. Streaming's bugs show on it before art can hide them,
//! and a walk's cost on it says what activation costs with no content to blame (M3 W2).
//!
//! Owns the zone's shape and writing it as a pack in memory. Doesn't own streaming, which is
//! `sapphire_world`'s. Dev-only: tests and benches link it, and no shipped build does (R8).
//!
//! It's written as a cooked pack, as a cook would, because a cooker can't be linked from here (R1). The
//! proof that a real cook makes the same shape is `sapphire_pipeline`'s `large_zone` test and the town.
//!
//! [`district`] and [`nature`] are the other zones built here: the benchmark district's simulation half (M5
//! B2) and the benchmark nature zone's (M6 W1), which a fight on either generated zone builds in code, as
//! simulation data stays compiled in. [`course`] is the traversal course's (M6 A14), the yard the traversal
//! rows prove on. [`ZONES`] hands all three over.

pub mod course;
pub mod district;
pub mod nature;

/// The root every benchmark asset's ID derives from (`sapphire_pipeline::bench::BENCH_ROOT` is this): the IDs
/// the zones built here name are the generated files'.
pub const BENCH_ROOT: AssetId = AssetId::from_text("4b0c8e31-5d27-4f6a-9a83-2e61c07db5f4");

/// A circle's sixteen directions, `(cos, sin)` of each sixteenth of a turn, written out so no transcendental
/// is reached: the nature zone's lake outlines and the generator's grass blades are the same on every machine.
pub const DIRECTIONS: [[f32; 2]; 16] = [
    [1.0, 0.0],
    [0.923_879_5, 0.382_683_43],
    [0.707_106_77, 0.707_106_77],
    [0.382_683_43, 0.923_879_5],
    [0.0, 1.0],
    [-0.382_683_43, 0.923_879_5],
    [-0.707_106_77, 0.707_106_77],
    [-0.923_879_5, 0.382_683_43],
    [-1.0, 0.0],
    [-0.923_879_5, -0.382_683_43],
    [-0.707_106_77, -0.707_106_77],
    [-0.382_683_43, -0.923_879_5],
    [0.0, -1.0],
    [0.382_683_43, -0.923_879_5],
    [0.707_106_77, -0.707_106_77],
    [0.923_879_5, -0.382_683_43],
];

/// The zones this crate builds for a scenario to stand on, by the name its `built` gives each: what the replay
/// runner and a development build's fight hand over (`sapphire_gameplay::replay::Scenario::zones`).
pub const ZONES: &[(&str, sapphire_zone::BuildZone)] = &[
    (district::ZONE_NAME, district::built),
    (nature::ZONE_NAME, nature::built),
    (course::ZONE_NAME, course::built),
];

use sapphire_assets::material::{AnimeCharacterMaterial, Material};
use sapphire_assets::mesh::{
    MaterialSlot, Mesh, PositionFormat, SlotMaterial, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use sapphire_assets::pack::{Codec, PackAsset, PackError, write_pack};
use sapphire_assets::texture::{Swizzle, Texture, TextureDesc, TextureFormat, TextureTail, full_mip_count};
use sapphire_assets::texture_level::TextureLevel;
use sapphire_assets::{AssetId, AssetKind};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_zone::{
    CookedExit, CookedInstance, CookedLight, CookedLightShape, PlaceContents, Zone, ZoneCell,
    ZonePresentation, ZoneSimulation,
};

const ROOT: AssetId = AssetId::from_text("7d0f1c52-3a6e-4b1f-9a44-51c7e2b08d36");

/// What a synthetic zone holds.
#[derive(Clone, Copy, Debug)]
pub struct SyntheticZone {
    /// Cells a side: a square of `side * side` cells, one corner at the zone's origin.
    pub side: i32,
    pub cell_size: f32,
    /// In each cell, besides its merged mesh.
    pub instances: u32,
    pub lights: u32,
    /// A side of the grid a merged mesh is, in quads: `2 * quads * quads` triangles.
    pub quads: u32,
    /// A side of the RGBA8 texture each cell's mesh draws with, through a material of its own, so that
    /// a walk has textures and materials to give back as well as meshes. 0 has them all share one
    /// untextured material.
    pub texture: u32,
}

impl SyntheticZone {
    /// A large one: 32 x 32 cells of 64 m, about 2 km a side, of 2,048 triangles a cell, 8 instances and
    /// 2 lights.
    pub const LARGE: Self =
        Self { side: 32, cell_size: 64.0, instances: 8, lights: 2, quads: 32, texture: 0 };

    /// A small one for tests that look at every cell.
    pub const SMALL: Self = Self { side: 8, cell_size: 32.0, instances: 2, lights: 1, quads: 2, texture: 0 };

    /// The zone's ID.
    #[must_use]
    pub fn id() -> AssetId {
        ROOT.sub_asset("zone")
    }

    /// The merged mesh of cell `(x, z)`.
    #[must_use]
    pub fn cell_mesh(x: i32, z: i32) -> AssetId {
        ROOT.sub_asset(&format!("cell/{x}/{z}"))
    }

    /// The texture of cell `(x, z)`, for a zone with [`Self::texture`].
    #[must_use]
    pub fn cell_texture(x: i32, z: i32) -> AssetId {
        ROOT.sub_asset(&format!("cell texture/{x}/{z}"))
    }

    /// The backdrop's mesh.
    #[must_use]
    pub fn backdrop_mesh() -> AssetId {
        ROOT.sub_asset("backdrop")
    }

    /// The mesh the instances share.
    #[must_use]
    pub fn instance_mesh() -> AssetId {
        ROOT.sub_asset("instance")
    }

    /// The pack that holds it all, with `extra` besides.
    ///
    /// # Panics
    ///
    /// If the zone it builds isn't one a cook could make.
    pub fn pack(self, extra: Vec<PackAsset>) -> Result<Vec<u8>, PackError> {
        self.pack_under(ROOT, Vec::new(), extra, |_| {})
    }

    /// [`Self::pack`] with no extras, each cell's proxy (M6 J7b) the instances' mesh: for a streamer's test.
    ///
    /// # Panics
    ///
    /// If the zone it builds isn't one a cook could make.
    pub fn proxied_pack(self) -> Result<Vec<u8>, PackError> {
        self.pack_under(ROOT, Vec::new(), Vec::new(), |zone| {
            zone.presentation.proxies = vec![Some(Self::instance_mesh()); zone.presentation.cells.len()];
        })
    }

    /// Where [`Self::far_pack`]'s backdrop stands its two instances, the second far dressing (M6 W22b).
    pub const BACKDROP_INSTANCES: [[f32; 3]; 2] = [[-40.0, 0.0, -40.0], [-80.0, 0.0, -80.0]];

    /// [`Self::pack`] with no extras, its backdrop holding two of the instances' meshes at
    /// [`Self::BACKDROP_INSTANCES`], the second far dressing (M6 W22b): for a streamer's test.
    ///
    /// # Panics
    ///
    /// If the zone it builds isn't one a cook could make.
    pub fn far_pack(self) -> Result<Vec<u8>, PackError> {
        self.pack_under(ROOT, Vec::new(), Vec::new(), |zone| {
            let presentation = &mut zone.presentation;
            let held = Self::BACKDROP_INSTANCES.map(|position| CookedInstance {
                mesh: Self::instance_mesh(),
                position,
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0; 3],
            });
            presentation.instances.splice(0..0, held);
            for cell in &mut presentation.cells {
                cell.contents.first_instance += 2;
            }
            let backdrop = presentation.backdrop.as_mut().expect("the synthetic zone has a backdrop");
            backdrop.instance_count = 2;
            backdrop.bounds_min = [-81.0, -1.0, -81.0];
            presentation.far = vec![1];
        })
    }

    /// The scatter set of cell `(x, z)` in [`Self::scattered_pack`] (M6 G2b).
    #[must_use]
    pub fn scatter_set(x: i32, z: i32) -> AssetId {
        ROOT.sub_asset(&format!("scatter/{x}/{z}"))
    }

    /// [`Self::pack`] with no extras, its zone with foliage (M6 G2b): in each cell of its square's west half a
    /// scatter set of `x + 1` plants of one kind along the cell's diagonal, cell `(x, z)` holding
    /// [`Self::scatter_set`]. For a streamer's test: it names a foliage it doesn't hold.
    ///
    /// # Panics
    ///
    /// If the zone it builds isn't one a cook could make.
    pub fn scattered_pack(self) -> Result<Vec<u8>, PackError> {
        let (extra, foliage) = self.foliage_under(ROOT, false);
        self.pack_under(ROOT, Vec::new(), extra, |zone| zone.presentation.foliage = Some(foliage))
    }

    /// The foliage [`Self::foliage_pack`] names (M6 G2d).
    #[must_use]
    pub fn foliage_id() -> AssetId {
        ROOT.sub_asset("foliage")
    }

    /// The mesh of kind `kind` (0 the tree, 1 the grass) of [`Self::foliage_pack`]'s foliage.
    #[must_use]
    pub fn foliage_mesh(kind: u32) -> AssetId {
        ROOT.sub_asset(&format!("foliage mesh/{kind}"))
    }

    /// [`Self::scattered_pack`] made whole for a stage, with `extra` besides (M6 G2d): the foliage it names, of two kinds, a tree
    /// ([`FoliageModel::Tree`](sapphire_zone::foliage::FoliageModel)) and a grass, each a mesh of its own (an
    /// upright card with a foliage stream, through a foliage material of its own), and in each cell of its
    /// square's west half its `x + 1` trees. Its sets hold no grass, as no cooked set has since M6 W15a: a zone's
    /// grass is its ring's, over a terrain's cover, and this zone has no terrain, so the grass kind places none.
    ///
    /// # Panics
    ///
    /// If the zone it builds isn't one a cook could make.
    pub fn foliage_pack(self, mut extra: Vec<PackAsset>) -> Result<Vec<u8>, PackError> {
        let (plants, foliage) = self.foliage_under(ROOT, true);
        extra.extend(plants);
        self.pack_under(ROOT, Vec::new(), extra, |zone| zone.presentation.foliage = Some(foliage))
    }

    /// As [`Self::foliage_pack`], with the zone's far trees (M6 W16c): every cell's trees, gathered from its sets
    /// as a cook gathers them, in one set the presentation names ([`Self::far_trees_id`]).
    ///
    /// # Errors
    ///
    /// As [`Self::foliage_pack`].
    ///
    /// # Panics
    ///
    /// If the sets it builds can't be read back, which they always can.
    pub fn far_foliage_pack(self, mut extra: Vec<PackAsset>) -> Result<Vec<u8>, PackError> {
        let (plants, foliage) = self.foliage_under(ROOT, true);
        let (far, far_id) = self.far_trees_under(ROOT);
        extra.extend(plants);
        extra.push(far);
        self.pack_under(ROOT, Vec::new(), extra, |zone| {
            zone.presentation.foliage = Some(foliage);
            zone.presentation.far_trees = Some(far_id);
        })
    }

    /// The far trees [`Self::far_foliage_pack`]'s zone names.
    #[must_use]
    pub fn far_trees_id() -> AssetId {
        ROOT.sub_asset(sapphire_zone::foliage::FAR_TREES_PART)
    }

    /// The far trees [`Self::room_far_trees`] makes for room `room`.
    #[must_use]
    pub fn room_far_trees_id(room: u32) -> AssetId {
        room_root(room).sub_asset(sapphire_zone::foliage::FAR_TREES_PART)
    }

    /// Room `room`'s far trees (M6 W16c), of [`Self::room_foliage`]'s sets as [`Self::far_foliage_pack`] has
    /// them: the asset to pack, and the ID its zone's presentation names.
    ///
    /// # Panics
    ///
    /// If the sets it builds can't be read back, which they always can.
    #[must_use]
    pub fn room_far_trees(self, room: u32) -> (PackAsset, AssetId) {
        self.far_trees_under(room_root(room))
    }

    /// The far trees of the sets [`Self::foliage_under`] makes under `root`: every cell's trees, gathered as a
    /// cook gathers them, and their ID.
    fn far_trees_under(self, root: AssetId) -> (PackAsset, AssetId) {
        use sapphire_zone::foliage::ScatterSet;
        let sets: Vec<_> = (0..self.side / 2)
            .flat_map(|x| (0..self.side).map(move |z| (x, z)))
            .map(|(x, z)| self.cell_set(x, z).to_cooked().expect("a synthetic set writes"))
            .collect();
        let read: Vec<_> =
            sets.iter().map(|bytes| ScatterSet::read(bytes).expect("a synthetic set reads")).collect();
        let far = ScatterSet::far_trees(read, |kind| kind == 0).expect("a synthetic zone's trees fit");
        let id = root.sub_asset(sapphire_zone::foliage::FAR_TREES_PART);
        (asset(id, AssetKind::Scatter, &far.to_cooked().expect("writes")), id)
    }

    /// The foliage [`Self::room_foliage`] names for room `room`.
    #[must_use]
    pub fn room_foliage_id(room: u32) -> AssetId {
        room_root(room).sub_asset("foliage")
    }

    /// The mesh of kind `kind` of room `room`'s foliage.
    #[must_use]
    pub fn room_foliage_mesh(room: u32, kind: u32) -> AssetId {
        room_root(room).sub_asset(&format!("foliage mesh/{kind}"))
    }

    /// Room `room`'s foliage as [`Self::foliage_pack`] has it, its foliage, kinds and meshes the room's own: the
    /// assets to pack, and what its zone's presentation names (for [`Self::dressed_zone_pack`]).
    #[must_use]
    pub fn room_foliage(self, room: u32) -> (Vec<PackAsset>, sapphire_zone::CookedZoneFoliage) {
        self.foliage_under(room_root(room), true)
    }

    /// Cell `[x, z]`'s scatter set: `x + 1` trees of kind 0 along its diagonal.
    fn cell_set(self, x: i32, z: i32) -> sapphire_zone::foliage::ScatterSet {
        use sapphire_zone::foliage::{Placed, ScatterInstance, ScatterSet};
        let corner = [x as f32 * self.cell_size, z as f32 * self.cell_size];
        let placed: Vec<Placed> = (0..=x)
            .map(|plant| {
                let along = (plant as f32 + 0.5) / (x + 1) as f32 * self.cell_size;
                let at = [corner[0] + along, 0.0, corner[1] + along];
                Placed { kind: 0, id: plant as u64, instance: ScatterInstance::new(at, 0, 128, 0, 0) }
            })
            .collect();
        ScatterSet::from_placed([x, z], placed)
    }

    /// The scatter sets of the cells in the square's west half under `root`: `x + 1` trees of kind 0 along the
    /// cell's diagonal; and with `grass` the foliage they name, its tree and its grass, and its kinds' meshes and
    /// materials too. The sets hold no grass, as no cooked set has since M6 W15a.
    fn foliage_under(self, root: AssetId, grass: bool) -> (Vec<PackAsset>, sapphire_zone::CookedZoneFoliage) {
        let mut extra = Vec::new();
        let mut cells = Vec::new();
        for x in 0..self.side / 2 {
            for z in 0..self.side {
                let set = self.cell_set(x, z);
                let bytes = set.to_cooked().expect("a synthetic set writes");
                let id = root.sub_asset(&format!("scatter/{x}/{z}"));
                extra.push(asset(id, AssetKind::Scatter, &bytes));
                cells.push(sapphire_zone::CookedScatterCell { coord: [x, z], scatter: id });
            }
        }
        cells.sort_by_key(|cell| cell.coord);
        if grass {
            extra.extend(foliage_kinds(root));
        }
        (extra, sapphire_zone::CookedZoneFoliage { foliage: root.sub_asset("foliage"), cells })
    }

    /// The zone numbered `room`, for a test of going between zones: one of a family, asset IDs of its own.
    #[must_use]
    pub fn room_id(room: u32) -> AssetId {
        room_root(room).sub_asset("zone")
    }

    /// The mesh the instances share in the zone numbered `room` ([`Self::room_id`]).
    #[must_use]
    pub fn room_instance_mesh(room: u32) -> AssetId {
        room_root(room).sub_asset("instance")
    }

    /// The cooked bytes of [`Self::room_instance_mesh`], as its pack holds them.
    #[must_use]
    pub fn instance_patch_bytes(room: u32) -> Vec<u8> {
        patch([0.0; 3], 1.0, 1, room_root(room).sub_asset("material"))
    }

    /// The pack of the zone [`Self::room_id`] names, with its `exits`, and `extra` besides.
    ///
    /// # Panics
    ///
    /// If the zone it builds isn't one a cook could make.
    pub fn room_pack(
        self,
        room: u32,
        exits: Vec<CookedExit>,
        extra: Vec<PackAsset>,
    ) -> Result<Vec<u8>, PackError> {
        self.pack_under(room_root(room), exits, extra, |_| {})
    }

    /// As [`Self::room_pack`], the zone's presentation dressed by `dress` before it's cooked: a look of its own
    /// (M5 M6), whose assets `extra` holds.
    ///
    /// # Panics
    ///
    /// If the zone it builds isn't one a cook could make.
    pub fn dressed_room_pack(
        self,
        room: u32,
        exits: Vec<CookedExit>,
        extra: Vec<PackAsset>,
        dress: impl FnOnce(&mut ZonePresentation),
    ) -> Result<Vec<u8>, PackError> {
        self.pack_under(room_root(room), exits, extra, |zone| dress(&mut zone.presentation))
    }

    /// As [`Self::dressed_room_pack`], the whole zone dressed by `dress`: a look its simulation has to match, as
    /// a water body's drawn surface has to its volume (M6 W3b).
    ///
    /// # Panics
    ///
    /// If the zone it builds isn't one a cook could make.
    pub fn dressed_zone_pack(
        self,
        room: u32,
        exits: Vec<CookedExit>,
        extra: Vec<PackAsset>,
        dress: impl FnOnce(&mut Zone),
    ) -> Result<Vec<u8>, PackError> {
        self.pack_under(room_root(room), exits, extra, dress)
    }

    fn pack_under(
        self,
        root: AssetId,
        exits: Vec<CookedExit>,
        extra: Vec<PackAsset>,
        dress: impl FnOnce(&mut Zone),
    ) -> Result<Vec<u8>, PackError> {
        let material_id = root.sub_asset("material");
        let mut assets = extra;
        assets.push(asset(material_id, AssetKind::Material, &material_bytes(None)));
        assets.push(asset(
            root.sub_asset("instance"),
            AssetKind::Mesh,
            &patch([0.0; 3], 1.0, 1, material_id),
        ));
        let backdrop = self.cell_size * self.side as f32;
        assets.push(asset(
            root.sub_asset("backdrop"),
            AssetKind::Mesh,
            &patch([0.0; 3], backdrop, 1, material_id),
        ));

        let mut cells = Vec::with_capacity((self.side * self.side) as usize);
        let mut instances = Vec::new();
        let mut lights = Vec::new();
        for x in 0..self.side {
            for z in 0..self.side {
                let corner = [x as f32 * self.cell_size, 0.0, z as f32 * self.cell_size];
                let mesh = root.sub_asset(&format!("cell/{x}/{z}"));
                let material = if self.texture == 0 {
                    material_id
                } else {
                    let texture = root.sub_asset(&format!("cell texture/{x}/{z}"));
                    let material = root.sub_asset(&format!("cell material/{x}/{z}"));
                    assets.push(asset(texture, AssetKind::Texture, &texture_bytes(self.texture, x, z)));
                    assets.push(asset(material, AssetKind::Material, &material_bytes(Some(texture))));
                    material
                };
                assets.push(asset(
                    mesh,
                    AssetKind::Mesh,
                    &patch(corner, self.cell_size, self.quads, material),
                ));
                let first_instance = instances.len() as u32;
                let first_light = lights.len() as u32;
                let spot = |n: u32, of: u32| {
                    let along = (n as f32 + 0.5) / of as f32 * self.cell_size;
                    [corner[0] + along, 0.0, corner[2] + along]
                };
                instances.extend((0..self.instances).map(|n| CookedInstance {
                    mesh: root.sub_asset("instance"),
                    position: spot(n, self.instances),
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [2.0, 2.0, 2.0],
                }));
                lights.extend((0..self.lights).map(|n| CookedLight {
                    position: spot(n, self.lights),
                    color: [1.0, 0.8, 0.6],
                    intensity: 10.0,
                    range: 8.0,
                    shape: CookedLightShape::Point,
                    at_night: false,
                    flicker: None,
                }));
                cells.push(ZoneCell {
                    coord: [x, z],
                    contents: PlaceContents {
                        mesh: Some(mesh),
                        bounds_min: [corner[0], -1.0, corner[2]],
                        bounds_max: [corner[0] + self.cell_size, 4.0, corner[2] + self.cell_size],
                        first_instance,
                        instance_count: self.instances,
                        first_light,
                        light_count: self.lights,
                    },
                });
            }
        }
        let mut zone = Zone {
            simulation: ZoneSimulation {
                colliders: None,
                spawners: Vec::new(),
                patrols: Vec::new(),
                triggers: Vec::new(),
                checkpoints: Vec::new(),
                navigation: None,
                encounters: Vec::new(),
                exits,
                water: Vec::new(),
                terrain: None,
                anchors: Vec::new(),
                props: Vec::new(),
            },
            presentation: ZonePresentation {
                cell_size: self.cell_size,
                backdrop: Some(PlaceContents {
                    mesh: Some(root.sub_asset("backdrop")),
                    bounds_min: [0.0, -1.0, 0.0],
                    bounds_max: [backdrop, 1.0, backdrop],
                    first_instance: 0,
                    instance_count: 0,
                    first_light: 0,
                    light_count: 0,
                }),
                cells,
                instances,
                lights,
                probes: None,
                reflections: None,
                day: None,
                rigs: None,
                splines: Vec::new(),
                sky: None,
                wind: None,
                weather: None,
                fog: None,
                water: Vec::new(),
                rooms: Vec::new(),
                weather_plan: None,
                foliage: None,
                atmosphere: Default::default(),
                terrain: None,
                wind_volumes: Vec::new(),
                surfaces: None,
                sounds: Default::default(),
                effects: Vec::new(),
                proxies: Vec::new(),
                shelter: None,
                fog_volumes: Vec::new(),
                beams: Vec::new(),
                ambience: Default::default(),
                floaters: Vec::new(),
                far: Vec::new(),
                froxels: None,
                far_trees: None,
                props: Vec::new(),
            },
        };
        dress(&mut zone);
        let bytes = zone.to_cooked().expect("a synthetic zone is a valid one");
        assets.push(asset(root.sub_asset("zone"), AssetKind::Zone, &bytes));
        write_pack(assets)
    }
}

fn room_root(room: u32) -> AssetId {
    ROOT.sub_asset(&format!("room/{room}"))
}

fn asset(id: AssetId, kind: AssetKind, bytes: &[u8]) -> PackAsset {
    let mut aligned = AlignedVec::<16>::new();
    aligned.extend_from_slice(bytes);
    let dependencies = kind.references(&aligned).expect("a synthetic asset is a valid one");
    PackAsset::encode(id, kind, Codec::Lz4, bytes, dependencies, 3).expect("a synthetic asset encodes")
}

/// A square of one color, a cell's own, so that it costs a real texture's GPU memory and a pack little.
fn texture_bytes(side: u32, x: i32, z: i32) -> Vec<u8> {
    let desc = TextureDesc {
        format: TextureFormat::Rgba8UnormSrgb,
        width: side,
        height: side,
        mip_level_count: 1,
        swizzle: Swizzle::IDENTITY,
    };
    let texel = [x as u8, z as u8, 128, 255];
    let texels = texel.repeat((side * side) as usize);
    Texture { desc, levels: vec![&texels] }.to_ktx2().expect("a synthetic texture is a valid one")
}

fn material_bytes(base_color_map: Option<AssetId>) -> Vec<u8> {
    let document = AnimeCharacterMaterial { base_color_map, ..AnimeCharacterMaterial::default() };
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let material = Material::from_document(&document, &swizzles).expect("the default material is valid");
    material.to_cooked().expect("the default material cooks").into_vec()
}

/// Texels a side of the synthetic foliage's tree's impostor atlas textures (`foliage_kinds`): a view a texel pair,
/// 12 a side. Each is split as the desktop cook splits one (M6 W16b): a tail from half the side and its level 0.
pub const IMPOSTOR_SIDE: u32 = 24;

/// An impostor atlas's map `map` of one colour, cooked as the desktop cook splits one (M6 W16b): its tail, from
/// half [`IMPOSTOR_SIDE`] down to 1 × 1 (a texture's own asset, `texture`), and the level above it, its level 0.
fn atlas_bytes(texture: AssetId, map: i32) -> (Vec<u8>, Vec<u8>) {
    let format = TextureFormat::Rgba8UnormSrgb;
    let texel = [map as u8, 0, 128, 255];
    let half = IMPOSTOR_SIDE / 2;
    let desc = TextureDesc {
        format,
        width: half,
        height: half,
        mip_level_count: full_mip_count(half, half),
        swizzle: Swizzle::IDENTITY,
    };
    let levels: Vec<Vec<u8>> = (0..desc.mip_level_count)
        .map(|level| {
            let (width, height) = desc.level_extent(level);
            texel.repeat((width * height) as usize)
        })
        .collect();
    let tail = TextureTail {
        texture: Texture { desc, levels: levels.iter().map(Vec::as_slice).collect() },
        above: 1,
    };
    let level = TextureLevel {
        texture,
        level: 0,
        format: format.vk_format(),
        width: IMPOSTOR_SIDE,
        height: IMPOSTOR_SIDE,
        data: texel.repeat((IMPOSTOR_SIDE * IMPOSTOR_SIDE) as usize),
    };
    let tail = tail.to_ktx2().expect("a synthetic tail is a valid one");
    (tail, level.to_cooked().expect("a synthetic level cooks").into_vec())
}

/// The foliage under `root` (M6 G2d), of a tree (kind 0) and a grass (kind 1), and each kind's mesh and material:
/// an upright card a metre square (the grass's half that), standing on its root and facing +Z, with a foliage
/// stream whose sway rises to its top, through a foliage material of the kind's own colour. The tree has an
/// impostor atlas too (M6 W16), the cook's two textures.
fn foliage_kinds(root: AssetId) -> Vec<PackAsset> {
    use sapphire_assets::material::FoliageMaterial;
    use sapphire_assets::mesh::FoliageVertex;
    use sapphire_zone::foliage::{CookedFoliageKind, Foliage, FoliageModel, ImpostorAtlas};
    let mut assets = Vec::new();
    let mut kinds = Vec::new();
    for (kind, (name, size, colour)) in
        [("tree", 1.0, [0.3, 0.5, 0.2, 1.0]), ("grass", 0.5, [0.5, 0.7, 0.3, 1.0])].into_iter().enumerate()
    {
        let material = root.sub_asset(&format!("foliage material/{kind}"));
        let document =
            FoliageMaterial { base_color: colour, alpha_cutoff: 0.0, ..FoliageMaterial::default() };
        let swizzles = [Swizzle::IDENTITY; FoliageMaterial::TEXTURE_SLOTS.len()];
        let cooked =
            Material::from_document(&document, &swizzles).expect("a synthetic foliage material is valid");
        assets.push(asset(material, AssetKind::Material, &cooked.to_cooked().expect("it cooks").into_vec()));
        let corner = |u: f32, v: f32| Vertex {
            position: [(u - 0.5) * size, v * size, 0.0],
            normal: [0.0, 0.0, 1.0],
            outline_normal: [0.0, 0.0, 1.0],
            uv: [u, 1.0 - v],
            color: VERTEX_COLOR_NEUTRAL,
            flags: VertexFlags::NONE,
        };
        let vertices = [corner(0.0, 0.0), corner(1.0, 0.0), corner(1.0, 1.0), corner(0.0, 1.0)];
        let submeshes = vec![Submesh { first_index: 0, index_count: 6, material: 0 }];
        let slot = MaterialSlot { name: name.into(), material: SlotMaterial::Asset(material) };
        let mut mesh = Mesh::from_vertices(
            &vertices,
            vec![0, 1, 2, 0, 2, 3],
            submeshes,
            vec![slot],
            PositionFormat::Float32,
        );
        let wind = |vertex: &Vertex| FoliageVertex {
            sway: vertex.position[1] / size,
            bend: 0.0,
            flutter: 0.0,
            phase: 0.0,
            gradient: vertex.position[1] / size,
            hang: 0.0,
        };
        let data: Vec<FoliageVertex> = vertices.iter().map(wind).collect();
        mesh.streams = mesh.streams.clone().with_foliage(&data);
        let mesh_id = root.sub_asset(&format!("foliage mesh/{kind}"));
        assets.push(asset(
            mesh_id,
            AssetKind::Mesh,
            &mesh.to_cooked().expect("a synthetic mesh cooks").into_vec(),
        ));
        let model = if kind == 0 { FoliageModel::Tree(mesh_id) } else { FoliageModel::Cover(mesh_id) };
        let id = sapphire_core::Name::new(name).as_u64();
        // The tree's impostor atlas (M6 W16): two small squares of one colour, as a cook names them, each split as
        // the desktop cook splits one (M6 W16b): a tail of half the side, and the level above it.
        let impostor = (kind == 0).then(|| ImpostorAtlas::of(root.sub_asset("foliage"), name));
        if let Some(atlas) = impostor {
            for (map, texture) in [(0, atlas.albedo), (1, atlas.surface)] {
                let (tail, level) = atlas_bytes(texture, map);
                assets.push(asset(texture, AssetKind::Texture, &tail));
                assets.push(asset(TextureLevel::id(texture, 0), AssetKind::TextureLevel, &level));
            }
        }
        kinds.push(CookedFoliageKind {
            id,
            name: name.into(),
            model,
            grass: kind == 1,
            vine: false,
            impostor,
            shed: None,
            palettes: 0,
        });
    }
    let foliage = Foliage { kinds, grass: String::new() }.to_cooked().expect("a synthetic foliage writes");
    assets.push(asset(root.sub_asset("foliage"), AssetKind::Foliage, &foliage));
    assets
}

/// A flat grid of `quads * quads` squares from `corner`, `size` across, with one material.
fn patch(corner: [f32; 3], size: f32, quads: u32, material: AssetId) -> Vec<u8> {
    let row = quads + 1;
    let vertices: Vec<Vertex> = (0..row * row)
        .map(|n| {
            let (u, v) = ((n % row) as f32 / quads as f32, (n / row) as f32 / quads as f32);
            Vertex {
                position: [corner[0] + u * size, corner[1], corner[2] + v * size],
                normal: [0.0, 1.0, 0.0],
                outline_normal: [0.0, 1.0, 0.0],
                uv: [u, v],
                color: VERTEX_COLOR_NEUTRAL,
                flags: VertexFlags::NONE,
            }
        })
        .collect();
    let mut indices = Vec::with_capacity((quads * quads * 6) as usize);
    for z in 0..quads {
        for x in 0..quads {
            let at = z * row + x;
            indices.extend_from_slice(&[at, at + row, at + 1, at + 1, at + row, at + row + 1]);
        }
    }
    let submeshes = vec![Submesh { first_index: 0, index_count: indices.len() as u32, material: 0 }];
    let slot = MaterialSlot { name: "ground".into(), material: SlotMaterial::Asset(material) };
    Mesh::from_vertices(&vertices, indices, submeshes, vec![slot], PositionFormat::Float32)
        .to_cooked()
        .expect("a synthetic mesh cooks")
        .into_vec()
}
