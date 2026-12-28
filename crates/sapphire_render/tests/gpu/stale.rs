//! What the renderer keeps between frames against what a renderer with nothing kept draws: a seeded sequence changes
//! a small world as a game does (camera, cuts, sun, weather, wind, terrain edits, field cells, water, meshes, poses,
//! materials, lights, tiers, rungs, sizes, insets, lost frames), then the world holds still and a new renderer given
//! only the world as it stands draws the same frames.
//!
//! A few seeds run by default, since each tier and look they reach compiles its shaders, which on a cold cache takes
//! far longer than drawing. They catch a fault put back: both of the kept twins' a draw list told nothing of a replaced
//! mesh, the lost twins' a lost frame's shadows, insets and poses taken for drawn, and the held world's 72 an inset
//! that reads the main view's occlusion and 100 grass that keeps the last tier's ground. `SAPPHIRE_STALE_SEED` and
//! `_SEEDS` choose others, `_FRAMES` how long each runs, `_TIER` one tier, `_ONLY` and `_WITHOUT` which of `FEATURES`
//! change, `_SHRINK` cuts a failing sequence to the steps it needs and prints them, and `_DUMP` names a folder for its
//! pictures.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec2, Vec3};
use sapphire_assets::material::{
    AlignedVec, AlphaMode, AnimeCharacterMaterial, EnvironmentMaterial, Material, MaterialDocument,
    Wind as WindResponse,
};
use sapphire_assets::mesh::{FoliageVertex, Lod, Mesh, SlotMaterial, Submesh};
use sapphire_assets::probes::ProbeGrid;
use sapphire_assets::reflections::{ReflectionProbe, ReflectionProbes};
use sapphire_assets::texture::Swizzle;
use sapphire_look::{Precipitation, PrecipitationKind};
use sapphire_render::graph::{FrameGraph, GraphExecutor};
use sapphire_render::precipitation::encode_height;
use sapphire_render::quality::{OptionalPass, OptionalPasses, TierTable};
use sapphire_render::terrain::{TerrainLook, TerrainShape, TerrainTile, TerrainTiles};
use sapphire_render::{
    AmbientLight, CameraData, CascadeCache, CasterCulling, Celestial, CharacterBody, CharacterFace,
    CharacterInstance, CharacterLighting, CoverLattice, DirectionalLight, FieldChunk, FieldImpostor,
    FieldInstance, FieldKind, Fog, FogVolume, FogVolumeShape, FramePacketRing, FroxelAir, HeightFog,
    InsetView, InstanceId, LightKind, LocalLight, MaterialDrive, MaterialHandle, MeshHandle, MeshInstance,
    PrecipitationFrame, ProbeKeys, ReflectionProbesHandle, RenderSettings, RenderStats, Renderer, ShelterMap,
    SkyDisc, SkyGradient, SkyLayers, StormDeck, StormSky, UiDrawList, UiQuad, Underwater, ViewData,
    WaterHandle, WaterLook, Weather, Wind, WindField, WindVolume,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, TransientDesc, wgpu};

use super::ambient::{grid, open};
use super::foliage::{STILL, disc_atlas, flat, mesh as parts, square, stored};
use super::render::{bend, colored, skinned_sphere, sphere};
use super::water::{Lake, OPEN, still};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// A deterministic generator (xorshift), so failures reproduce.
#[derive(Clone)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 20) % n as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn unit(&mut self) -> f32 {
        self.below(1000) as f32 / 1000.0
    }
    fn within(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }
    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
    fn color(&mut self) -> Vec3 {
        Vec3::new(self.unit(), self.unit(), self.unit())
    }
}

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(default)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Family {
    Character,
    World,
    Leaf,
}

/// The meshes a slot may hold, by the family whose materials draw them.
const SHAPES: [Family; 7] = [
    Family::Character,
    Family::Character,
    Family::World,
    Family::World,
    Family::World,
    Family::Leaf,
    Family::Leaf,
];
const FAMILIES: [Family; 10] = [
    Family::Character,
    Family::Character,
    Family::Character,
    Family::World,
    Family::World,
    Family::World,
    Family::World,
    Family::Leaf,
    Family::Leaf,
    Family::Leaf,
];

/// Terrain under everything: 4 × 4 cells of 32 m, 1 m a sample.
const SHAPE: TerrainShape = TerrainShape {
    first: [-2, -3],
    cells: [4, 4],
    cell_size: 32.0,
    spacing: 1.0,
    height_min: -16.0,
    height_max: 48.0,
};
/// Where an inset's instances stand, away from the world's lights and shadows as a showcase does, and the first of
/// their ids.
const AWAY: Vec3 = Vec3::new(3000.0, 0.0, 0.0);
const SHOWN: u64 = 900_000;
const LAYERS: [[u8; 3]; 3] = [[200, 120, 90], [90, 200, 110], [110, 110, 200]];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Mound {
    at: Vec2,
    radius: f32,
    rise: f32,
    layer: u32,
    hole: bool,
}

impl Mound {
    fn new(rng: &mut Rng) -> Self {
        Self {
            at: Vec2::new(rng.within(-20.0, 20.0), rng.within(-30.0, 6.0)),
            radius: rng.within(3.0, 14.0),
            rise: rng.within(-3.0, 4.0),
            layer: rng.below(3) as u32,
            hole: rng.chance(25),
        }
    }
}

fn tile(mounds: &[Mound], cell: [i32; 2]) -> TerrainTile {
    let side = SHAPE.side();
    let mut tile = TerrainTile {
        control: Vec::new(),
        tint: vec![[255; 4]; (side * side) as usize],
        heights: Vec::new(),
    };
    for j in 0..side {
        for i in 0..side {
            let at = Vec2::new(
                cell[0] as f32 * SHAPE.cell_size + i as f32,
                cell[1] as f32 * SHAPE.cell_size + j as f32,
            );
            let mut height = 1.0 * (at.x / 9.0).sin() * (at.y / 11.0).cos();
            let mut control = (cell[0] + 2) as u32 % 3;
            for mound in mounds {
                let share = 1.0 - at.distance(mound.at) / mound.radius;
                if share > 0.0 {
                    height += mound.rise * share;
                    control = mound.layer | u32::from(mound.hole && share > 0.7) << 16;
                }
            }
            tile.heights.push(((height + 16.0) / 64.0 * 65535.0).round().clamp(0.0, 65535.0) as u16);
            tile.control.push(control);
        }
    }
    tile
}

fn cells() -> impl Iterator<Item = [i32; 2]> {
    (0..SHAPE.cells[1] as i32)
        .flat_map(|z| (0..SHAPE.cells[0] as i32).map(move |x| [x + SHAPE.first[0], z + SHAPE.first[1]]))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    shape: usize,
    material: usize,
    /// Freed and uploaded again.
    made: u32,
    /// Replaced in place.
    revised: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    mesh: usize,
    transform: Mat4,
    pose: Option<[f32; 3]>,
    opacity: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Body {
    at: Vec3,
    made: u32,
    running: bool,
    frozen: bool,
    shown: bool,
    material: bool,
}

/// What a frame's packet says beside the world's instances.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    sun: DirectionalLight,
    sky: SkyGradient,
    ambient: AmbientLight,
    tint: Vec3,
    weather: Weather,
    frost: f32,
    sea: f32,
    fog: Fog,
    volume: Option<FogVolume>,
    storm: StormSky,
    wind: WindField,
    falls: Option<Precipitation>,
    shelter: Option<Arc<ShelterMap>>,
    rings: f32,
    emission: f32,
    exposure: f32,
    probe_key: usize,
    froxels: bool,
    celestial: Celestial,
    layers: SkyLayers,
    day_night: f32,
}

/// The world as it stands: everything a renderer has to be told to draw it.
#[derive(Clone, Debug, PartialEq)]
struct World {
    tier: usize,
    size: (u32, u32),
    scale: f32,
    shed: bool,
    outlines: f32,
    bias: f32,
    hold: bool,
    compacted: u32,
    eye: Vec3,
    yaw: f32,
    pitch: f32,
    time: f64,
    look: Look,
    materials: Vec<(u64, u32)>,
    meshes: Vec<Slot>,
    placed: BTreeMap<u64, Placed>,
    next: u64,
    terrain: Option<u32>,
    mounds: Vec<Mound>,
    kinds: u32,
    /// The field's plants' material and meshes, each with its revision.
    leaf: (u64, u32),
    sown: [(usize, u32); 3],
    field: BTreeMap<[i32; 2], u64>,
    lakes: BTreeMap<u32, Body>,
    ocean: Option<u32>,
    grid: Option<u32>,
    probes: Option<u32>,
    lights: Vec<LocalLight>,
    inset: Option<u32>,
    walkers: Vec<Vec3>,
}

/// What a sequence may change, one bit each: a failure shrinks by leaving some out.
const FEATURES: [&str; 29] = [
    "camera", "cut", "sun", "sky", "weather", "wind", "storm", "terrain", "edit", "field", "water", "sea",
    "mesh", "instance", "pose", "material", "light", "spot", "tier", "rung", "size", "inset", "lost", "walk",
    "probe", "hold", "compact", "night", "sown",
];

/// Which of [`FEATURES`] run: those `SAPPHIRE_STALE_ONLY` names, less those `SAPPHIRE_STALE_WITHOUT` does.
fn features() -> u32 {
    let named = |name: &str| std::env::var(name).unwrap_or_default();
    let (only, without) = (named("SAPPHIRE_STALE_ONLY"), named("SAPPHIRE_STALE_WITHOUT"));
    let has = |list: &str, name: &str| list.split(',').any(|item| item == name);
    (0..FEATURES.len())
        .filter(|&index| (only.is_empty() || has(&only, FEATURES[index])) && !has(&without, FEATURES[index]))
        .fold(0, |bits, index| bits | 1 << index)
}

fn on(features: u32, name: &str) -> bool {
    let index = FEATURES.iter().position(|feature| *feature == name).expect("a feature");
    features & 1 << index != 0
}

fn weather(rng: &mut Rng) -> Weather {
    match rng.below(5) {
        0 | 1 => Weather::DRY,
        2 => Weather { wetness: rng.unit(), puddles: rng.unit(), ..Weather::DRY },
        3 => Weather { snow: rng.unit(), ..Weather::DRY },
        _ => Weather { sand: rng.unit(), ..Weather::DRY },
    }
}

fn roof(rng: &mut Rng) -> ShelterMap {
    let mut map = ShelterMap::open([-16.0, -28.0], 1.0, 32);
    for _ in 0..200 {
        let texel = rng.below(map.heights.len());
        map.heights[texel] = encode_height(3.0);
    }
    map
}

fn sun(rng: &mut Rng) -> DirectionalLight {
    let toward = Vec3::new(rng.within(-1.0, 1.0), rng.within(0.5, 1.2), rng.within(-1.0, 1.0)).normalize();
    DirectionalLight {
        direction: -toward,
        color: Vec3::ONE - rng.color() * 0.3,
        intensity: rng.within(0.5, 1.5),
    }
}

fn wind(rng: &mut Rng) -> WindField {
    let direction = Vec3::new(rng.within(-1.0, 1.0), 0.0, rng.within(-1.0, 1.0)).normalize_or(Vec3::X);
    let mut field = WindField::from(Wind { direction, strength: rng.unit() * 2.0, gustiness: rng.unit() });
    if rng.chance(40) {
        let center = Vec3::new(rng.within(-8.0, 8.0), 0.5, rng.within(-16.0, 0.0));
        field.push(WindVolume {
            center,
            radius: 5.0,
            falloff: 1.0,
            velocity: Vec3::X * 3.0,
            swirl: Vec3::ZERO,
            radial: 0.0,
        });
    }
    field
}

fn field_of(variant: u64) -> Vec<(u32, bool, Vec<FieldInstance>)> {
    let mut rng = Rng::new(variant);
    (0..1 + rng.below(4))
        .map(|_| {
            let kind = rng.below(3) as u32;
            let square = Vec2::new(rng.below(2) as f32, rng.below(2) as f32) * 16.0;
            let plants = (0..4 + rng.below(12))
                .map(|_| {
                    let at = square + Vec2::new(rng.within(0.5, 15.5), rng.within(0.5, 15.5));
                    FieldInstance::new(
                        Vec3::new(at.x, 0.2, at.y),
                        rng.below(256) as u8,
                        rng.below(256) as u8,
                        0,
                        0,
                    )
                })
                .collect();
            (kind, kind == 2 && rng.chance(20), plants)
        })
        .collect()
}

impl World {
    fn new(rng: &mut Rng, tier: usize) -> Self {
        let mut world = Self {
            tier,
            size: (96, 64),
            scale: 1.0,
            shed: false,
            outlines: 1.0,
            bias: 0.0,
            hold: false,
            compacted: 0,
            eye: Vec3::new(0.0, 3.0, 8.0),
            yaw: 0.0,
            pitch: -0.15,
            time: 1000.0,
            look: Look {
                sun: sun(rng),
                sky: SkyGradient {
                    zenith: Vec3::new(0.1, 0.3, 0.8),
                    horizon: Vec3::new(0.5, 0.6, 0.8),
                    ground: Vec3::splat(0.2),
                },
                ambient: AmbientLight {
                    sky: Vec3::new(0.4, 0.5, 0.7),
                    ground: Vec3::splat(0.2),
                    intensity: 0.6,
                },
                tint: Vec3::new(0.4, 0.45, 0.65),
                weather: Weather::DRY,
                frost: 0.0,
                sea: 0.0,
                fog: Fog::default(),
                volume: None,
                storm: StormSky::default(),
                wind: WindField::default(),
                falls: None,
                shelter: None,
                rings: 0.0,
                emission: 1.0,
                exposure: 0.0,
                probe_key: 0,
                froxels: false,
                celestial: Celestial::default(),
                layers: SkyLayers::default(),
                day_night: 0.0,
            },
            materials: (0..FAMILIES.len()).map(|_| (rng.next(), 0)).collect(),
            meshes: Vec::new(),
            placed: BTreeMap::new(),
            next: 0,
            terrain: None,
            mounds: Vec::new(),
            kinds: 0,
            leaf: (77, 0),
            sown: [(5, 0), (5, 0), (6, 0)],
            field: BTreeMap::new(),
            lakes: BTreeMap::new(),
            ocean: None,
            grid: None,
            probes: None,
            lights: Vec::new(),
            inset: None,
            walkers: Vec::new(),
        };
        for index in 0..SHAPES.len() + 2 {
            let shape = index % SHAPES.len();
            let material = world.material_for(rng, shape);
            world.meshes.push(Slot { shape, material, made: 0, revised: 0 });
        }
        world
    }

    fn material_for(&self, rng: &mut Rng, shape: usize) -> usize {
        loop {
            let material = rng.below(FAMILIES.len());
            if FAMILIES[material] == SHAPES[shape] {
                return material;
            }
        }
    }

    fn transform(rng: &mut Rng) -> Mat4 {
        let depth = if rng.chance(20) { rng.within(-90.0, -20.0) } else { rng.within(-16.0, 2.0) };
        let at = Vec3::new(rng.within(-9.0, 9.0), rng.within(0.3, 3.0), depth);
        let scale = Vec3::splat(rng.within(0.5, 1.6));
        Mat4::from_scale_rotation_translation(scale, Quat::from_rotation_y(rng.unit() * 6.0), at)
    }

    fn add(&mut self, rng: &mut Rng) {
        let mesh = rng.below(self.meshes.len());
        let placed = Placed { mesh, transform: Self::transform(rng), pose: None, opacity: None };
        self.placed.insert(self.next, placed);
        self.next += 1;
    }

    fn any(&self, rng: &mut Rng) -> Option<u64> {
        if self.placed.is_empty() {
            return None;
        }
        self.placed.keys().nth(rng.below(self.placed.len())).copied()
    }

    fn camera(&self) -> CameraData {
        let toward = Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            -self.yaw.cos() * self.pitch.cos(),
        );
        let aspect = self.size.0 as f32 / self.size.1 as f32;
        CameraData::look_at(self.eye, self.eye + toward, Vec3::Y, 0.9, aspect, 0.05)
    }

    /// One change, as `bits` lets it: what a game does to a frame. `still` leaves the view, and what a kept cascade
    /// is let keep (the wind's sway, the trail's push), as they are.
    fn mutate(&mut self, op: &Op, still: bool) -> Option<()> {
        let rng = &mut Rng::new(op.seed);
        // From the seed, so leaving out a step changes no other's.
        let made = 1 + (rng.next() >> 33) as u32;
        match op.feature {
            "add" => self.add(rng),
            "ground" => {
                self.terrain = Some(made);
                self.mounds = vec![Mound::new(rng)];
            }
            "plant" => {
                self.kinds = self.kinds.max(1);
                self.field.insert([rng.below(2) as i32 - 1, rng.below(3) as i32 - 2], rng.next());
            }
            "camera" if !still => match rng.below(4) {
                0 => {
                    self.eye += Vec3::new(rng.within(-1.0, 1.0), rng.within(-0.3, 0.3), rng.within(-1.0, 1.0))
                }
                1 => self.yaw += rng.within(-0.4, 0.4),
                2 => self.pitch = rng.within(-0.6, 0.2),
                _ => {
                    self.eye =
                        Vec3::new(rng.within(-20.0, 20.0), rng.within(0.5, 12.0), rng.within(-40.0, 12.0))
                }
            },
            "sun" => match rng.below(3) {
                0 => self.look.sun = sun(rng),
                1 => {
                    let turn = Quat::from_rotation_z(rng.within(-0.02, 0.02));
                    self.look.sun.direction = (turn * self.look.sun.direction).normalize();
                }
                _ => self.look.sun.intensity = rng.within(0.0, 1.5),
            },
            "sky" => match rng.below(7) {
                0 => {
                    self.look.sky =
                        SkyGradient { zenith: rng.color(), horizon: rng.color(), ground: rng.color() * 0.3 }
                }
                1 => {
                    self.look.ambient =
                        AmbientLight { sky: rng.color(), ground: rng.color() * 0.4, intensity: rng.unit() }
                }
                2 => self.look.tint = rng.color(),
                3 => {
                    self.look.fog = Fog {
                        height: HeightFog {
                            color: rng.color(),
                            density: rng.unit() * 0.05,
                            falloff: 0.2,
                            base: 0.0,
                        },
                        ..Fog::default()
                    }
                }
                4 => {
                    self.look.volume = rng.chance(60).then(|| FogVolume {
                        center: Vec3::new(rng.within(-8.0, 8.0), 1.0, rng.within(-14.0, 0.0)),
                        shape: FogVolumeShape::Ellipsoid { radii: Vec3::splat(rng.within(1.0, 5.0)) },
                        density: rng.unit(),
                        ..FogVolume::default()
                    });
                }
                5 => self.look.froxels = !self.look.froxels,
                _ => (self.look.emission, self.look.exposure) = (rng.unit() * 2.0, rng.within(-1.0, 1.0)),
            },
            "weather" => match rng.below(5) {
                0 | 1 => self.look.weather = weather(rng),
                2 => self.look.frost = if rng.chance(50) { rng.unit() } else { 0.0 },
                3 => self.look.shelter = rng.chance(60).then(|| Arc::new(roof(rng))),
                _ => {
                    let kind = rng.pick(&[PrecipitationKind::Rain, PrecipitationKind::Snow]);
                    self.look.falls = rng.chance(50).then(|| Precipitation {
                        kind,
                        density: rng.unit(),
                        size: 1.0,
                        speed: 1.0,
                    });
                    self.look.rings = rng.pick(&[0.0, 0.5, 1.0]);
                }
            },
            "wind" if !still => {
                self.look.wind = if rng.chance(30) { WindField::default() } else { wind(rng) };
            }
            "storm" => {
                self.look.storm = StormSky::default();
                // No drift: the deck adds it up over the frames, so where it stands is its past's.
                if rng.chance(60) {
                    let deck = StormDeck { cover: rng.unit(), base: 650.0, darkness: rng.unit(), drift: 1.2 };
                    self.look.storm = StormSky { deck, ..StormSky::default() };
                }
                self.look.sea = rng.unit();
            }
            "terrain" if rng.chance(30) => {
                self.terrain = if self.terrain.is_some() && rng.chance(50) { None } else { Some(made) };
                self.mounds = self.terrain.map(|_| Mound::new(rng)).into_iter().collect();
            }
            "edit" if self.terrain.is_some() => {
                if self.mounds.len() > 3 {
                    self.mounds.remove(0);
                }
                self.mounds.push(Mound::new(rng));
            }
            "field" => {
                let cell = [rng.below(2) as i32 - 1, rng.below(4) as i32 - 3];
                match rng.below(8) {
                    0 => {
                        self.kinds = made;
                        self.field.clear();
                    }
                    1..=4 => {
                        let cell = *self.field.keys().nth(rng.below(self.field.len().max(1)))?;
                        self.field.remove(&cell);
                    }
                    _ if self.kinds > 0 => {
                        self.field.insert(cell, rng.next());
                    }
                    _ => return None,
                }
            }
            "sown" => match rng.below(3) {
                0 => self.leaf = (rng.next(), made),
                _ => self.sown[rng.below(3)] = (5 + rng.below(2), made),
            },
            "water" => {
                let index = rng.below(3) as u32;
                let at =
                    Vec3::new(-4.0 + 5.0 * index as f32, 1.4 + 0.2 * index as f32, rng.within(-6.0, 0.0));
                match (self.lakes.get_mut(&index), rng.below(6)) {
                    (Some(_), 0) => {
                        self.lakes.remove(&index);
                    }
                    (Some(lake), 1 | 2) => lake.frozen = !lake.frozen,
                    (Some(lake), 3) => lake.shown = !lake.shown,
                    (Some(lake), 4) => lake.material = !lake.material,
                    _ => {
                        let running = rng.chance(40);
                        let lake = Body {
                            at,
                            made,
                            running,
                            frozen: rng.chance(30),
                            shown: rng.chance(80),
                            material: rng.chance(50),
                        };
                        self.lakes.insert(index, lake);
                    }
                }
            }
            "sea" if rng.chance(30) => self.ocean = if self.ocean.is_some() { None } else { Some(made) },
            "mesh" => {
                let shown = self.any(rng).filter(|_| rng.chance(70));
                let which = shown.map_or(rng.below(self.meshes.len()), |id| self.placed[&id].mesh);
                let shape = rng.below(SHAPES.len());
                let material = self.material_for(rng, shape);
                let slot = &mut self.meshes[which];
                (slot.shape, slot.material) = (shape, material);
                if rng.chance(50) {
                    slot.made = made
                } else {
                    slot.revised = made
                }
                self.placed
                    .values_mut()
                    .filter(|placed| placed.mesh == which)
                    .for_each(|placed| placed.pose = None);
            }
            "instance" => match rng.below(6) {
                0 | 1 => self.add(rng),
                2 if self.placed.len() > 5 => {
                    let id = self.any(rng)?;
                    self.placed.remove(&id);
                }
                3 => {
                    let (id, mesh) = (self.any(rng)?, rng.below(self.meshes.len()));
                    let placed = self.placed.get_mut(&id).expect("placed");
                    if placed.mesh != mesh {
                        (placed.mesh, placed.pose) = (mesh, None);
                    }
                }
                4 => {
                    let (id, opacity) = (self.any(rng)?, rng.pick(&[None, Some(1.0), Some(0.5), Some(0.0)]));
                    self.placed.get_mut(&id).expect("placed").opacity = opacity;
                }
                _ => {
                    let (id, mut transform) = (self.any(rng)?, Self::transform(rng));
                    if id >= SHOWN {
                        transform =
                            Mat4::from_translation(AWAY + Vec3::new(rng.unit(), rng.unit(), rng.unit()));
                    }
                    self.placed.get_mut(&id).expect("placed").transform = transform;
                }
            },
            "pose" => {
                let (id, pose) = (self.any(rng)?, [rng.unit(), rng.unit(), rng.unit()]);
                let placed = self.placed.get_mut(&id).expect("placed");
                if self.meshes[placed.mesh].shape != 1 {
                    return None;
                }
                placed.pose = Some(pose);
            }
            "material" => {
                let shown = self.any(rng).filter(|_| rng.chance(70));
                let which = match shown {
                    Some(id) => self.meshes[self.placed[&id].mesh].material,
                    None => rng.below(self.materials.len()),
                };
                self.materials[which] = (rng.next(), made);
            }
            "light" => {
                if self.lights.len() > 3 {
                    self.lights.remove(0);
                }
                let position = Vec3::new(rng.within(-9.0, 9.0), rng.within(1.0, 5.0), rng.within(-14.0, 2.0));
                let shadow = op.spot && rng.chance(50);
                let kind = if shadow || rng.chance(30) {
                    let direction = Vec3::new(rng.within(-0.5, 0.5), -1.0, rng.within(-0.5, 0.5)).normalize();
                    LightKind::Spot { direction, inner_angle: 0.4, outer_angle: 0.7, shadow }
                } else {
                    LightKind::Point
                };
                self.lights.push(LocalLight {
                    position,
                    color: rng.color(),
                    intensity: 5.0,
                    range: 9.0,
                    kind,
                });
            }
            "tier" if rng.chance(12) => self.tier = rng.below(4),
            "night" => match rng.below(4) {
                0 => {
                    self.look.celestial.sphere = Quat::from_rotation_x(rng.unit() * 6.0);
                    let (sun, moon) = (sun(rng), sun(rng));
                    (self.look.celestial.sun, self.look.celestial.moon) = (sun, moon);
                }
                1 => {
                    let mut disc = || SkyDisc {
                        color: rng.color(),
                        intensity: rng.unit() * 8.0,
                        glow: rng.color() * 0.3,
                        glow_radius: rng.unit(),
                    };
                    (self.look.layers.sun, self.look.layers.moon) = (disc(), disc());
                }
                2 => self.look.layers.stars = rng.pick(&[0.0, 0.5, 1.0]),
                _ => self.look.day_night = rng.pick(&[0.0, 0.4, 1.0]),
            },
            "hold" => self.hold = !self.hold && rng.chance(50),
            "compact" => self.compacted = made,
            "rung" => match rng.below(4) {
                3 => self.bias = rng.pick(&[0.0, 1.0, -0.5]),
                0 => self.scale = rng.pick(&[1.0, 0.75, 0.5]),
                1 => self.shed = !self.shed,
                _ => self.outlines = rng.pick(&[1.0, 0.5, 0.0]),
            },
            "size" if rng.chance(30) => self.size = rng.pick(&[(96, 64), (64, 96), (128, 72), (50, 50)]),
            "inset" => {
                self.inset = if self.inset.is_some() && rng.chance(50) { None } else { Some(made) };
                if self.inset.is_some() && self.placed.range(SHOWN..).next().is_none() {
                    for id in [SHOWN, SHOWN + 1] {
                        let transform = Mat4::from_translation(AWAY + Vec3::X * (id - SHOWN) as f32);
                        let mesh = rng.below(self.meshes.len());
                        self.placed.insert(id, Placed { mesh, transform, pose: None, opacity: None });
                    }
                }
            }
            "walk" if !still => {
                if self.walkers.len() > 1 || (!self.walkers.is_empty() && rng.chance(30)) {
                    self.walkers.remove(0);
                } else {
                    self.walkers.push(Vec3::new(rng.within(-4.0, 4.0), 0.2, rng.within(-4.0, 4.0)));
                }
            }
            "probe" => match rng.below(6) {
                0 => self.grid = rng.chance(70).then_some(made),
                1 => self.probes = rng.chance(70).then_some(made),
                2 | 3 => self.look.probe_key = rng.below(2),
                _ => return None,
            },
            _ => return None,
        }
        Some(())
    }

    /// Time passes: walkers walk and the clock runs.
    fn step(&mut self, ticks: u32) {
        self.time += f64::from(ticks) / 60.0;
        for walker in &mut self.walkers {
            *walker += Vec3::new(0.08, 0.0, -0.03);
        }
    }
}

/// How a frame ends.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Runs,
    Unrecorded,
    Dropped,
    Empty,
    NoView,
}

/// One seeded change; each has its own seed, so a failure shrinks by leaving steps out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Op {
    feature: &'static str,
    seed: u64,
    spot: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Op(Op),
    Frame {
        cut: bool,
        end: End,
        ticks: u32,
    },
    /// The view holds still from here on: a cut, with the wind and the walkers gone.
    ///
    /// `plain` takes the characters out, whose maps are drawn again on every turn as they pose, hiding what else would
    /// leave one stale.
    Hold {
        plain: bool,
    },
}

struct Fixtures {
    gpu: Arc<GpuContext>,
    shapes: Vec<AlignedVec>,
    settings: Vec<RenderSettings>,
    atlas: FieldImpostor,
}

fn cook<D: MaterialDocument>(document: &D) -> AlignedVec {
    let swizzles = vec![Swizzle::IDENTITY; document.textures().len()];
    Material::from_document(document, &swizzles).expect("a valid material").to_cooked().expect("cook")
}

fn material(family: Family, seed: u64) -> AlignedVec {
    let mut rng = Rng::new(seed);
    let color = [rng.within(0.1, 1.0), rng.within(0.1, 1.0), rng.within(0.1, 1.0)];
    match family {
        Family::Character => {
            let mut material: AnimeCharacterMaterial = colored(color);
            material.regions[0].shade_color = [0.4, 0.4, 0.6];
            material.light_split.threshold = 0.1;
            material.outline.width = rng.pick(&[0.0, 1.5, 3.0]);
            material.double_sided = rng.chance(20);
            if rng.chance(20) {
                material.alpha = AlphaMode::Mask { cutoff: 0.5 };
            }
            cook(&material)
        }
        Family::World => cook(&EnvironmentMaterial {
            // Under the cutoff a masked surface is all hole.
            base_color: [color[0], color[1], color[2], rng.pick(&[0.2, 1.0])],
            alpha: if rng.chance(40) { AlphaMode::Mask { cutoff: 0.5 } } else { AlphaMode::Opaque },
            roughness: rng.within(0.05, 1.0),
            metallic: if rng.chance(30) { 1.0 } else { 0.0 },
            ..EnvironmentMaterial::default()
        }),
        Family::Leaf => {
            let sway = rng.pick(&[0.0, 0.3]);
            let response = WindResponse { sway, flutter: sway, ..STILL };
            let mut material = flat(color[0], rng.pick(&[0.0, 0.5]), response);
            material.base_color = [color[0], color[1], color[2], rng.pick(&[0.2, 1.0, 1.0])];
            material.base_color_map = None;
            cook(&material)
        }
    }
}

/// `mesh`, a sphere's or a card's, with every slot naming its material by handle.
fn cooked(mut mesh: Mesh) -> AlignedVec {
    for slot in &mut mesh.materials {
        slot.material = SlotMaterial::Asset("7c4b0a9e-3f1d-4c2a-9b8e-5d6f7a8b9c0d".parse().expect("an id"));
    }
    mesh.to_cooked().expect("cook")
}

/// Two crossed cards standing on their root, `turn` about it (which leaves their reach alone, and so the level a field
/// chunk of them holds), their tops swaying, of two levels.
fn plant(turn: f32) -> Mesh {
    let data = [0.0, 0.0, 1.0, 1.0].map(|weight| {
        stored(FoliageVertex {
            sway: weight,
            bend: 0.0,
            flutter: weight,
            phase: 0.3 * weight,
            gradient: weight,
            hang: 0.0,
        })
    });
    let card = |facing: Vec3| {
        let facing = Quat::from_rotation_y(turn) * facing;
        square(Vec3::Y * 0.5, facing, Vec3::Y.cross(facing), 0.5)
    };
    let (mut vertices, mut indices) = card(Vec3::new(0.3, 0.0, 1.0).normalize());
    let (more, turned) = card(Vec3::new(1.0, 0.0, -0.3).normalize());
    indices.extend(turned.into_iter().map(|index| index + vertices.len() as u32));
    vertices.extend(more);
    let mut mesh = parts(vec![(vertices, indices)], None);
    mesh.streams = mesh.streams.clone().with_foliage(&[data, data].concat());
    // The coarse level is the first card alone.
    let first = mesh.indices.len() as u32;
    let coarse: Vec<u32> = mesh.indices[..6].to_vec();
    mesh.indices.extend(coarse);
    mesh.lods.push(Lod {
        vertex_count: 4,
        error: 0.2,
        submeshes: vec![Submesh { first_index: first, index_count: 6, material: 0 }],
    });
    mesh
}

fn block(size: Vec3) -> Mesh {
    let faces = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z];
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for face in faces {
        let across = if face.y.abs() > 0.5 { Vec3::X } else { Vec3::Y.cross(face) };
        let (more, turned) = square(face * 0.5, face, across, 0.5);
        indices.extend(turned.into_iter().map(|index| index + vertices.len() as u32));
        vertices.extend(more);
    }
    for vertex in &mut vertices {
        vertex.position = (Vec3::from(vertex.position) * size).to_array();
    }
    parts(vec![(vertices, indices)], None)
}

impl Fixtures {
    fn new() -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
        let shapes = [
            sphere(colored([1.0; 3])),
            skinned_sphere(colored([1.0; 3])),
            block(Vec3::ONE),
            block(Vec3::new(3.0, 0.3, 2.0)),
            block(Vec3::new(0.5, 5.0, 0.5)),
            plant(0.0),
            plant(0.8),
        ]
        .map(cooked)
        .into();
        let settings = TierTable::shipped()
            .tiers()
            .iter()
            .map(|tier| RenderSettings { temporal: false, adaptation: false, ..tier.render_settings() })
            .collect();
        let atlas = disc_atlas(&gpu, 0.16);
        Self { gpu, shapes, settings, atlas }
    }
}

/// A renderer and what it was last told of a [`World`].
struct Rig<'a> {
    fixtures: &'a Fixtures,
    settings: &'a [RenderSettings],
    renderer: Renderer,
    graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
    told: World,
    materials: Vec<MaterialHandle>,
    meshes: Vec<MeshHandle>,
    leaf: Option<MaterialHandle>,
    sown: Vec<MeshHandle>,
    /// The handle each instance was last sent with.
    sent: BTreeMap<u64, MeshHandle>,
    lakes: BTreeMap<u32, WaterHandle>,
    ocean: Option<WaterHandle>,
    water_material: MaterialHandle,
    probes: Option<ReflectionProbesHandle>,
    fresh: bool,
}

fn target(gpu: &GpuContext, (width, height): (u32, u32)) -> wgpu::Texture {
    gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// A drawn frame.
struct Drawn {
    pixels: Vec<[u8; 4]>,
    size: (u32, u32),
}

impl<'a> Rig<'a> {
    /// A renderer that starts with `world` as it stands.
    fn new(fixtures: &'a Fixtures, settings: &'a [RenderSettings], world: &World) -> Self {
        let mut renderer = Renderer::new(&fixtures.gpu, FORMAT, settings[world.tier]).expect("renderer");
        let materials: Vec<MaterialHandle> = world
            .materials
            .iter()
            .zip(FAMILIES)
            .map(|(&(seed, _), family)| {
                let bytes = material(family, seed);
                renderer.upload_material(Material::read(&bytes).expect("valid"), |_| None).expect("upload")
            })
            .collect();
        let bytes = cook(&sapphire_assets::material::WaterMaterial { ripple_strength: 0.3, ..still() });
        let water_material =
            renderer.upload_material(Material::read(&bytes).expect("valid"), |_| None).expect("upload");
        let meshes = world
            .meshes
            .iter()
            .map(|slot| {
                let mesh = Mesh::read(&fixtures.shapes[slot.shape]).expect("valid");
                renderer.upload_mesh(mesh, &[materials[slot.material]]).expect("upload")
            })
            .collect();
        let told = World {
            placed: BTreeMap::new(),
            terrain: None,
            mounds: Vec::new(),
            kinds: 0,
            field: BTreeMap::new(),
            lakes: BTreeMap::new(),
            ocean: None,
            grid: None,
            probes: None,
            ..world.clone()
        };
        Self {
            fixtures,
            settings,
            renderer,
            graph: GraphExecutor::new(),
            packets: FramePacketRing::new(),
            target: target(&fixtures.gpu, world.size),
            told,
            materials,
            meshes,
            leaf: None,
            sown: Vec::new(),
            sent: BTreeMap::new(),
            lakes: BTreeMap::new(),
            ocean: None,
            water_material,
            probes: None,
            fresh: true,
        }
    }

    fn set_grid(&mut self, world: &World) {
        let bytes = grid_of(world).map(|grid| grid.to_cooked().expect("cook"));
        let read = bytes.as_ref().map(|bytes| ProbeGrid::read(bytes).expect("a valid grid"));
        self.renderer.set_probe_grid(read).expect("the grid fits");
    }

    /// Tells the renderer what of `world` changed since it was last told, but for what a packet says.
    fn tell(&mut self, world: &World) {
        let told = std::mem::replace(&mut self.told, world.clone());
        if told.tier != world.tier {
            let mut build =
                self.renderer.build_tier(&self.fixtures.gpu, self.settings[world.tier]).expect("builds");
            while !build.is_ready() {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let bytes = grid_of(&told).map(|grid| grid.to_cooked().expect("cook"));
            let read = bytes.as_ref().map(|bytes| ProbeGrid::read(bytes).expect("a valid grid"));
            self.renderer.take_tier(build, read).expect("taken");
        }
        if self.fresh || told.shed != world.shed || told.tier != world.tier {
            let shed = [OptionalPass::Gtao, OptionalPass::SkyFaceRate, OptionalPass::BloomLevel];
            let passes = if world.shed { shed.into_iter().collect() } else { OptionalPasses::NONE };
            self.renderer.set_shed(passes).expect("in place");
        }
        self.renderer.set_render_scale(world.scale);
        self.renderer.set_outline_distance(world.outlines);
        self.renderer.set_rung_lod_bias(world.bias).expect("a bias");
        if told.compacted != world.compacted {
            self.renderer.compact_meshes();
        }
        if told.size != world.size {
            self.target = target(&self.fixtures.gpu, world.size);
        }
        self.renderer.set_target_size(world.size);
        for (index, (&(seed, rev), was)) in world.materials.iter().zip(&told.materials).enumerate() {
            if rev != was.1 {
                let bytes = material(FAMILIES[index], seed);
                let read = Material::read(&bytes).expect("valid");
                self.renderer.update_material(self.materials[index], read, |_| None).expect("update");
            }
        }
        for (index, (slot, was)) in world.meshes.iter().zip(&told.meshes).enumerate() {
            let mesh = Mesh::read(&self.fixtures.shapes[slot.shape]).expect("valid");
            let material = self.materials[slot.material];
            if slot.made != was.made {
                self.renderer.free_mesh(self.meshes[index]);
                self.meshes[index] = self.renderer.upload_mesh(mesh, &[material]).expect("upload");
            } else if slot.revised != was.revised {
                self.renderer.update_mesh(self.meshes[index], mesh, |_| Some(material)).expect("update");
            }
        }
        if told.terrain != world.terrain {
            let tiles = world.terrain.map(|_| TerrainTiles {
                shape: SHAPE,
                tiles: cells().map(|cell| tile(&world.mounds, cell)).collect(),
                look: TerrainLook::plain(&LAYERS),
            });
            self.renderer.set_terrain(tiles).expect("terrain");
        } else if told.mounds != world.mounds {
            let edits: Vec<_> = cells()
                .map(|cell| (cell, tile(&world.mounds, cell)))
                .filter(|(cell, tile)| self.renderer.terrain_tile(*cell) != Some(tile))
                .collect();
            self.renderer.edit_terrain(edits).expect("an edit");
        }
        let replanted = told.kinds != world.kinds;
        if replanted {
            self.sow(world);
            let kinds: Vec<FieldKind> = self
                .sown
                .iter()
                .copied()
                .enumerate()
                .map(|(index, mesh)| FieldKind {
                    mesh,
                    casts_shadows: index != 1,
                    ring_grass: index == 1,
                    impostor: (index == 2).then(|| self.fixtures.atlas.clone()),
                    vine: false,
                    palettes: 0,
                })
                .collect();
            self.renderer.set_field_kinds(&kinds).expect("kinds");
        }
        if let Some(leaf) = self.leaf.filter(|_| !replanted) {
            if told.leaf != world.leaf {
                let bytes = material(Family::Leaf, world.leaf.0);
                let read = Material::read(&bytes).expect("valid");
                self.renderer.update_material(leaf, read, |_| None).expect("update");
            }
            for (index, (sown, was)) in world.sown.iter().zip(&told.sown).enumerate() {
                if sown != was {
                    let mesh = Mesh::read(&self.fixtures.shapes[sown.0]).expect("valid");
                    self.renderer.update_mesh(self.sown[index], mesh, |_| Some(leaf)).expect("update");
                }
            }
        }
        for cell in told.field.keys().filter(|_| !replanted) {
            if !world.field.contains_key(cell) {
                self.renderer.remove_field_cell(*cell);
            }
        }
        for (cell, variant) in &world.field {
            if replanted || told.field.get(cell) != Some(variant) {
                self.place(*cell, *variant);
            }
        }
        self.tell_water(&told, world);
        if told.grid != world.grid {
            self.set_grid(world);
        }
        if told.probes != world.probes {
            self.renderer.set_reflection_probes(None).expect("hidden");
            if let Some(old) = self.probes.take() {
                self.renderer.free_reflection_probes(old);
            }
            if let Some(variant) = world.probes {
                let bytes = probes_of(variant).to_cooked().expect("cook");
                let read = ReflectionProbes::read(&bytes).expect("valid");
                let handle = self.renderer.upload_reflection_probes(read).expect("fits");
                self.renderer.set_reflection_probes(Some(handle)).expect("shown");
                self.probes = Some(handle);
            }
        }
        self.fresh = false;
    }

    /// The field's meshes, made anew: the field keeps the kinds' meshes as set.
    fn sow(&mut self, world: &World) {
        let bytes = material(Family::Leaf, world.leaf.0);
        let read = Material::read(&bytes).expect("valid");
        let leaf = self.renderer.upload_material(read, |_| None).expect("upload");
        self.leaf = Some(leaf);
        self.sown = world
            .sown
            .iter()
            .map(|&(shape, _)| {
                let mesh = Mesh::read(&self.fixtures.shapes[shape]).expect("valid");
                self.renderer.upload_mesh(mesh, &[leaf]).expect("upload")
            })
            .collect();
    }

    fn place(&mut self, cell: [i32; 2], variant: u64) {
        let origin = Vec3::new(cell[0] as f32 * 32.0, 0.0, cell[1] as f32 * 32.0);
        let mut plants = field_of(variant);
        for plant in plants.iter_mut().flat_map(|(.., plants)| plants) {
            plant.position = (Vec3::from(plant.position) + origin).to_array();
        }
        let chunks: Vec<FieldChunk<'_>> = plants
            .iter()
            .map(|(kind, far, plants)| {
                let roots = || plants.iter().map(|plant| Vec3::from(plant.position));
                FieldChunk {
                    kind: *kind,
                    roots_min: roots().fold(Vec3::MAX, Vec3::min),
                    roots_max: roots().fold(Vec3::MIN, Vec3::max),
                    instances: plants,
                    far: *far,
                }
            })
            .collect();
        self.renderer.place_field_cell(cell, &chunks).expect("a cell");
    }

    fn tell_water(&mut self, told: &World, world: &World) {
        let look = |body: &Body, material| WaterLook {
            material: body.material.then_some(material),
            probe: None,
            shore_margin: 0.0,
            shown: body.shown,
            frozen: body.frozen,
            ..WaterLook::default()
        };
        for (index, was) in &told.lakes {
            if world.lakes.get(index).is_none_or(|lake| lake.made != was.made) {
                self.renderer.free_water(self.lakes.remove(index).expect("held"));
            }
        }
        for (index, body) in &world.lakes {
            let look = look(body, self.water_material);
            match self.lakes.get(index) {
                Some(&handle) if told.lakes.get(index) != Some(body) => {
                    self.renderer.set_water_look(handle, look)
                }
                Some(_) => {}
                None => {
                    let lake = Lake::new(OPEN, 4).moved(body.at);
                    let lake = if body.running { lake.running(2.0) } else { lake };
                    let handle = self.renderer.upload_water(lake.surface(), look).expect("a body");
                    self.lakes.insert(*index, handle);
                }
            }
        }
        if told.ocean != world.ocean {
            if let Some(old) = self.ocean.take() {
                self.renderer.free_water(old);
            }
            if world.ocean.is_some() {
                let look =
                    WaterLook { material: Some(self.water_material), shown: true, ..WaterLook::default() };
                self.ocean = Some(self.renderer.upload_sea(-0.3, None, look).expect("a sea"));
            }
        }
    }

    /// Tells the renderer of `world` and draws a frame of it that ends as `end` says.
    fn frame(&mut self, world: &World, cut: bool, end: End, label: &dyn Fn() -> String) {
        let scope = self.fixtures.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        let posed: Vec<u64> = world
            .placed
            .iter()
            .filter(|(id, placed)| {
                placed.pose.is_some() && self.told.placed.get(id).and_then(|told| told.pose) != placed.pose
            })
            .map(|(id, _)| *id)
            .collect();
        let gone: Vec<u64> =
            self.told.placed.keys().filter(|id| !world.placed.contains_key(id)).copied().collect();
        let told = self.told.placed.clone();
        self.tell(world);
        let packet = self.packets.begin();
        if end != End::NoView {
            let mut view = ViewData::new(world.camera());
            view.cut = cut;
            packet.views.push(view);
        }
        world.look.fill(packet, world);
        for id in gone {
            packet.instances.removed.push(InstanceId(id));
            self.sent.remove(&id);
        }
        for (&id, placed) in &world.placed {
            let mesh = self.meshes[placed.mesh];
            let moved =
                told.get(&id).is_none_or(|was| was.transform != placed.transform || was.mesh != placed.mesh);
            if moved || self.sent.insert(id, mesh) != Some(mesh) {
                self.sent.insert(id, mesh);
                packet.instances.changed.push(MeshInstance {
                    id: InstanceId(id),
                    mesh,
                    transform: placed.transform,
                });
            }
            if let Some(opacity) = placed.opacity {
                packet.characters.push(character(
                    id,
                    placed.transform.w_axis.truncate(),
                    opacity,
                    world.look.sun,
                ));
            }
        }
        for id in posed {
            let [angle, lift, weight] = world.placed[&id].pose.expect("posed");
            packet.push_skinned(InstanceId(id), bend(angle, lift), [weight]);
        }
        for (index, &walker) in world.walkers.iter().enumerate() {
            packet.characters.push(character(1_000_000 + index as u64, walker, 1.0, world.look.sun));
        }
        if world.inset.is_some() {
            let eye = AWAY + Vec3::new(0.0, 1.0, 8.0);
            let camera = CameraData::look_at(eye, AWAY, Vec3::Y, 0.6, 1.0, 0.05);
            // No plants: a held picture keeps the sway it was drawn with, as it does the clock.
            let shows = |placed: &Placed| SHAPES[world.meshes[placed.mesh].shape] != Family::Leaf;
            let ids: Vec<InstanceId> = (world.placed.range(SHOWN..))
                .filter(|(_, placed)| shows(placed))
                .map(|(&id, _)| InstanceId(id))
                .collect();
            packet.push_inset(
                InsetView {
                    soft_backdrop: if world.inset.is_some_and(|variant| variant % 3 == 0) {
                        0.05
                    } else {
                        0.0
                    },
                    ..InsetView::new(1, camera, (32, 32), world.look.ambient)
                },
                ids,
            );
            let mut ui = UiDrawList { viewport: [96.0, 64.0], ..UiDrawList::default() };
            ui.push_inset_quad(1, UiQuad::picture([0.0, 0.0], [32.0, 0.0], [0.0, 32.0], 255));
            packet.ui.clone_from(&ui);
        }
        self.renderer.prepare(&self.fixtures.gpu, self.packets.current());
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        match end {
            End::Runs | End::Dropped => {
                let target = graph.import_texture("target", &view);
                let recorded = self.renderer.record(&mut graph, target).is_some();
                assert!(recorded || world.hold, "{}: nothing recorded", label());
                if end == End::Runs {
                    self.graph.execute(&self.fixtures.gpu, graph).expect("a valid graph");
                }
            }
            End::Empty => {
                let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
                let desc = TransientDesc { width: 0, height: 0, format: FORMAT, sample_count: 1, usage };
                let empty = graph.create_texture("empty", desc);
                assert!(self.renderer.record(&mut graph, empty).is_none());
            }
            End::Unrecorded | End::NoView => {}
        }
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{}: {error:?}", label());
        let _ = self.fixtures.gpu.device().poll(wgpu::PollType::Poll);
    }

    fn read(&self) -> Drawn {
        let size = (self.target.width(), self.target.height());
        let gpu = &self.fixtures.gpu;
        let padded = (size.0 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(padded * size.1),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device().create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(size.1),
                },
            },
            self.target.size(),
        );
        gpu.queue().submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let mapped = buffer.get_mapped_range(..).expect("mapped");
        let pixels = mapped
            .chunks_exact(padded as usize)
            .flat_map(|row| row[..size.0 as usize * 4].as_chunks::<4>().0.iter().copied())
            .collect();
        Drawn { pixels, size }
    }
}

fn character(id: u64, base: Vec3, opacity: f32, key: DirectionalLight) -> CharacterInstance {
    CharacterInstance {
        id: InstanceId(id),
        lighting: CharacterLighting::unstyled(key),
        face: CharacterFace::default(),
        body: CharacterBody::capsule(base, base + Vec3::Y, 0.3),
        opacity,
        drive: MaterialDrive::NONE,
    }
}

fn grid_of(world: &World) -> Option<ProbeGrid> {
    let variant = world.grid?;
    let mut rng = Rng::new(u64::from(variant));
    let colors = [rng.color(), rng.color()];
    Some(grid(&[6.0, 18.0], rng.unit(), |_, key| colors[key], open))
}

fn probes_of(variant: u32) -> ReflectionProbes {
    let mut rng = Rng::new(u64::from(variant) + 9);
    let half = |value: f32| half::f16::from_f32(value).to_bits();
    let count = 1 + rng.below(3);
    let probes = (0..count)
        .map(|index| {
            let x = -6.0 + 5.0 * index as f32;
            ReflectionProbe {
                name: format!("probe {index}"),
                position: [x, 1.5, -3.0],
                parallax_min: [x - 3.0, -2.0, -9.0],
                parallax_max: [x + 3.0, 5.0, 3.0],
            }
        })
        .collect();
    let size = 32;
    let texels = (0..count * 2)
        .flat_map(|_| {
            let color = rng.color();
            let texel = [half(color.x), half(color.y), half(color.z), half(0.3)];
            std::iter::repeat_n(texel, 6 * (size * size) as usize).flatten()
        })
        .collect();
    ReflectionProbes { size, key_hours: vec![6.0, 18.0], probes, texels }
}

impl Look {
    fn fill(&self, packet: &mut sapphire_render::FramePacket, world: &World) {
        packet.sun = self.sun;
        packet.sky = self.sky;
        packet.ambient = self.ambient;
        packet.shadow_tint = self.tint;
        packet.weather = self.weather;
        packet.frost = self.frost;
        packet.sea = self.sea;
        packet.fog = self.fog;
        packet.fog_volumes.extend(self.volume);
        packet.storm = self.storm;
        packet.wind = self.wind;
        packet.precipitation = PrecipitationFrame {
            layers: [self.falls, None, None],
            shelter: self.shelter.clone(),
            rings: self.rings,
            water: None,
        };
        packet.emission_scale = self.emission;
        packet.celestial = self.celestial;
        packet.sky_layers = self.layers;
        packet.day_night = self.day_night;
        packet.post.exposure = self.exposure;
        packet.probe_keys = ProbeKeys::single(self.probe_key as u32);
        packet.reflection_keys = ProbeKeys::single(self.probe_key as u32);
        packet.froxels = self.froxels.then_some(FroxelAir { sun_share: 0.5, lookups_off: false });
        packet.time_seconds = world.time;
        packet.hold_scene = world.hold;
        packet.lights.extend_from_slice(&world.lights);
        if world.ocean.is_some() && world.eye.y < -0.3 {
            packet.underwater = Some(Underwater {
                surface_y: -0.3,
                tint: Vec3::new(0.1, 0.4, 0.5),
                density: 0.1,
                frozen: false,
            });
        }
    }
}

fn apart(a: &Drawn, b: &Drawn) -> (usize, u8) {
    assert_eq!(a.size, b.size);
    let worst = |a: &[u8; 4], b: &[u8; 4]| (0..4).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
    a.pixels
        .iter()
        .zip(&b.pixels)
        .map(|(a, b)| worst(a, b))
        .fold((0, 0), |(count, most), by| (count + usize::from(by > 0), most.max(by)))
}

fn dump(name: &str, drawn: &Drawn) {
    let Ok(folder) = std::env::var("SAPPHIRE_STALE_DUMP") else { return };
    let mut bytes = format!("P6\n{} {}\n255\n", drawn.size.0, drawn.size.1).into_bytes();
    bytes.extend(drawn.pixels.iter().flat_map(|pixel| pixel[..3].iter().copied()));
    std::fs::write(format!("{folder}/{name}.ppm"), bytes).expect("a dump");
}

/// The frames both renderers draw of the world held still: long enough for the light's latch, the sky cube's turns and
/// the probes' to end, snow filling the press and the clock letting the grass spring back first.
fn settle(rig: &mut Rig<'_>, world: &World, frames: u32, cut: bool, label: &dyn Fn() -> String) {
    let mut world = world.clone();
    world.hold = false;
    let walkers = std::mem::take(&mut world.walkers);
    let snow = Precipitation { kind: PrecipitationKind::Snow, density: 1.0, size: 1.0, speed: 1.0 };
    world.look.falls = Some(snow);
    world.time += 1000.0;
    rig.frame(&world, false, End::Runs, label);
    world.time += 1000.0;
    if cut {
        // Nothing in view, so nothing holds the level or the distance's verdict it had.
        let mut away = world.clone();
        (away.eye, away.pitch) = (Vec3::new(0.0, 9000.0, 0.0), 1.2);
        rig.frame(&away, true, End::Runs, label);
    }
    rig.frame(&world, cut, End::Runs, label);
    world.look.falls = None;
    world.walkers = walkers;
    world.time += 1000.0;
    for _ in 0..frames {
        rig.frame(&world, false, End::Runs, label);
    }
}

/// The steps `seed` names: a world, `frames` frames of changes, then, for every other seed, the view held still while
/// a few last changes come one at a time, so that nothing after one hides what it left stale.
fn script(seed: u64, bits: u32, frames: u32) -> Vec<Step> {
    let mut rng = Rng::new(seed ^ 0x5ca1_ab1e);
    let spot = on(bits, "spot") && rng.chance(50);
    // A tile's casters and the trail that pushes them are never both here: a tile doesn't redraw for the push.
    let walk = !spot;
    let mut steps = Vec::new();
    let op = |rng: &mut Rng, steps: &mut Vec<Step>, feature| {
        steps.push(Step::Op(Op { feature, seed: rng.next(), spot }));
    };
    // Those that change the world by themselves, of the ones on.
    let live: Vec<&str> =
        FEATURES.into_iter().filter(|name| on(bits, name) && (walk || *name != "walk")).collect();
    let any = |rng: &mut Rng, steps: &mut Vec<Step>| {
        let feature = rng.pick(&live);
        op(rng, steps, feature);
    };
    for _ in 0..8 {
        op(&mut rng, &mut steps, "add");
    }
    if on(bits, "terrain") {
        op(&mut rng, &mut steps, "ground");
    }
    if on(bits, "field") {
        (0..3).for_each(|_| op(&mut rng, &mut steps, "plant"));
    }
    for _ in 0..frames {
        if rng.chance(50) {
            (0..=rng.below(4)).for_each(|_| any(&mut rng, &mut steps));
        }
        let lost = on(bits, "lost") && rng.chance(12);
        let ends = [End::Unrecorded, End::Dropped, End::Empty, End::NoView];
        let end = if lost { rng.pick(&ends) } else { End::Runs };
        let cut = on(bits, "cut") && rng.chance(4);
        steps.push(Step::Frame { cut, end, ticks: rng.pick(&[1, 1, 1, 2, 10]) });
    }
    if seed % 2 == 1 {
        let still = |steps: &mut Vec<Step>| steps.push(Step::Frame { cut: false, end: End::Runs, ticks: 1 });
        // Something of each to change.
        for (feature, made) in [
            ("terrain", "ground"),
            ("field", "plant"),
            ("field", "plant"),
            ("field", "plant"),
            ("sown", "sown"),
        ] {
            if on(bits, feature) {
                op(&mut rng, &mut steps, made);
            }
        }
        (0..4).for_each(|_| op(&mut rng, &mut steps, "add"));
        steps.push(Step::Hold { plain: rng.chance(70) });
        (0..6).for_each(|_| still(&mut steps));
        // Mostly one feature a seed, so that each is often the last thing to change.
        let theme = rng.pick(&live);
        for _ in 0..1 + rng.below(3) {
            if rng.chance(70) {
                op(&mut rng, &mut steps, theme);
            } else {
                any(&mut rng, &mut steps);
            }
            (0..1 + rng.below(3)).for_each(|_| still(&mut steps));
        }
    }
    steps
}

/// Where two renderers part.
#[derive(Clone, Copy, Debug)]
struct Parting {
    what: &'static str,
    count: usize,
    most: u8,
}

/// What the last frame listed to draw in its view: the scene's draws, terrain's patches and the field's.
fn lists(rig: &Rig<'_>) -> ([u32; 5], [u32; 8], [u32; 4], [u32; 4]) {
    let stats = rig.renderer.stats();
    let RenderStats {
        draws, alpha_tested_draws, transparent_draws, outline_draws, foliage_instances, ..
    } = stats;
    let field = stats.foliage_field;
    (
        [draws, alpha_tested_draws, transparent_draws, outline_draws, foliage_instances],
        stats.terrain.patches,
        [field.draws, field.chunks_drawn, field.chunks_fading, field.impostors],
        field.plants_by_level,
    )
}

/// Runs `steps`, then holds the world still on the renderer they ran on and on a new one: where they
/// part, and the world.
fn part(fixtures: &Fixtures, seed: u64, steps: &[Step], name: Option<&str>) -> (Parting, World) {
    let mut settings = fixtures.settings.clone();
    // Half the seeds cull every cascade's casters by its fit, so that the fresh ones' maps compare too.
    for settings in settings.iter_mut().filter(|_| (seed / 8).is_multiple_of(2)) {
        settings.shadows.as_mut().expect("shadows").caster_cull = CasterCulling::Fit;
    }
    let settings = &settings[..];
    let mut world = World::new(&mut Rng::new(seed), env("SAPPHIRE_STALE_TIER", seed / 2 % 4) as usize);
    let mut rig = Rig::new(fixtures, settings, &world);
    let (mut still, mut held) = (false, false);
    for (index, step) in steps.iter().enumerate() {
        match step {
            Step::Op(op) => drop(world.mutate(op, still)),
            &Step::Hold { plain } => {
                (still, held) = (true, true);
                if plain {
                    let shapes: Vec<_> = world.meshes.iter().map(|slot| SHAPES[slot.shape]).collect();
                    world
                        .placed
                        .retain(|&id, placed| id >= SHOWN || shapes[placed.mesh] != Family::Character);
                }
                world.look.wind = WindField::default();
                // Grass stands again before the cut draws every map: a cached one keeps the push it was drawn with.
                world.walkers.clear();
                world.time += 1000.0;
                rig.frame(&world, false, End::Runs, &|| format!("seed {seed} standing"));
            }
            &Step::Frame { cut, end, ticks } => {
                world.step(ticks);
                // The view a still stretch holds is the one its first frame cut to.
                let end = if held || (still && end == End::NoView) { End::Runs } else { end };
                let cut = (cut && !still) || std::mem::take(&mut held);
                rig.frame(&world, cut, end, &|| format!("seed {seed} step {index}"));
            }
        }
    }
    let still = still && !held;
    settle(&mut rig, &world, 40, !still, &|| format!("seed {seed} settling"));
    let kept = rig.read();
    let mut fresh = Rig::new(fixtures, settings, &world);
    settle(&mut fresh, &world, 40, true, &|| format!("seed {seed} fresh"));
    let drawn = fresh.read();
    if let Some(name) = name {
        dump(&format!("{name}-kept"), &kept);
        dump(&format!("{name}-fresh"), &drawn);
        eprintln!("{name} kept {:?}\n{name} fresh {:?}", lists(&rig), lists(&fresh));
    }
    let (count, most) = apart(&kept, &drawn);
    if count > 0 {
        return (Parting { what: "pixels", count, most }, world);
    }
    // What no pixel of so small a frame may read.
    let maps = [&rig, &fresh].map(|rig| rig.renderer.shadow_cascades());
    let shadows = settings[world.tier].shadows.expect("shadows");
    // A fresh map culled to the view may hold more than another, where nothing in view reads it.
    let culled = if shadows.caster_cull == CasterCulling::View {
        (shadows.cascades - shadows.cached_cascades) as usize
    } else {
        0
    };
    let texels = maps[0].iter().zip(&maps[1]).skip(culled).map(|(kept, fresh)| {
        let parted = kept.1.iter().zip(&fresh.1).filter(|(kept, fresh)| kept != fresh).count();
        if kept.0 == fresh.0 { parted } else { usize::MAX / 8 }
    });
    let count = texels.sum();
    if count > 0 {
        return (Parting { what: "maps", count, most: 0 }, world);
    }
    let count = usize::from(rig.renderer.snow_press_texels() != fresh.renderer.snow_press_texels());
    if count > 0 {
        return (Parting { what: "press", count, most: 0 }, world);
    }
    let count = usize::from(lists(&rig) != lists(&fresh));
    (Parting { what: "lists", count, most: 0 }, world)
}

/// `steps` with every step left out that the parting does without.
fn shrink(mut steps: Vec<Step>, parts: impl Fn(&[Step]) -> bool) -> Vec<Step> {
    let mut size = steps.len().div_ceil(2);
    loop {
        let (mut at, before) = (0, steps.len());
        while at < steps.len() {
            let mut fewer = steps.clone();
            fewer.drain(at..(at + size).min(steps.len()));
            if parts(&fewer) { steps = fewer } else { at += size }
        }
        if size == 1 && steps.len() == before {
            return steps;
        }
        size = size.div_ceil(2);
    }
}

/// Runs `steps` on two renderers, one of `settings` and one of `plain`, and compares every frame that ran: the first
/// step to part them, and by how much. With `lose`, the plain one runs the frames the other loses.
fn twin(
    fixtures: &Fixtures,
    (settings, plain): (&[RenderSettings], &[RenderSettings]),
    seed: u64,
    steps: &[Step],
    lose: bool,
    name: Option<&str>,
) -> Option<(usize, usize, u8)> {
    let mut world = World::new(&mut Rng::new(seed), env("SAPPHIRE_STALE_TIER", seed / 2 % 4) as usize);
    let mut rigs = [Rig::new(fixtures, settings, &world), Rig::new(fixtures, plain, &world)];
    let (mut still, mut held) = (false, false);
    for (index, step) in steps.iter().enumerate() {
        match step {
            Step::Op(op) => drop(world.mutate(op, still)),
            Step::Hold { .. } => (still, held) = (true, true),
            &Step::Frame { cut, end, ticks } => {
                world.step(ticks);
                let cut = (cut && !still) || std::mem::take(&mut held);
                let label = || format!("seed {seed} step {index}");
                rigs[0].frame(&world, cut, end, &label);
                let ran = if lose && end != End::NoView { End::Runs } else { end };
                rigs[1].frame(&world, cut, ran, &label);
                if end != End::Runs {
                    continue;
                }
                let drawn = rigs.each_ref().map(|rig| rig.read());
                let (count, most) = apart(&drawn[0], &drawn[1]);
                if count > 0 {
                    if let Some(name) = name {
                        dump(&format!("{name}-kept"), &drawn[0]);
                        dump(&format!("{name}-plain"), &drawn[1]);
                        eprintln!("{name} {world:?}");
                    }
                    return Some((index, count, most));
                }
            }
        }
    }
    None
}

/// The seeds a test runs: `few`, or those the environment names.
fn seeds(few: &[u64]) -> Vec<u64> {
    if ["SAPPHIRE_STALE_SEED", "SAPPHIRE_STALE_SEEDS"].iter().all(|name| std::env::var(name).is_err()) {
        return few.to_vec();
    }
    let from = env("SAPPHIRE_STALE_SEED", 1);
    (from..from + env("SAPPHIRE_STALE_SEEDS", 4)).collect()
}

/// Runs the twins of each seed, shrinking what parts them if asked.
fn twins(
    settings: &[RenderSettings],
    plain: &[RenderSettings],
    fixtures: &Fixtures,
    (lose, few): (bool, &[u64]),
    what: &str,
) {
    let mut bits = features();
    if lose {
        // The sky's cube and the grass's trail catch up over the frames after a lost one, and the picture a hold
        // keeps is its first frame's to run.
        for (index, feature) in FEATURES.iter().enumerate() {
            if ["sun", "sky", "storm", "weather", "walk", "wind", "probe", "hold"].contains(feature) {
                bits &= !(1 << index);
            }
        }
    }
    let mut bad = Vec::new();
    for seed in seeds(few) {
        let mut steps = script(seed, bits, env("SAPPHIRE_STALE_FRAMES", 60) as u32);
        let found = twin(fixtures, (settings, plain), seed, &steps, lose, None);
        eprintln!("{what} seed {seed}: {found:?}");
        let Some((at, pixels, most)) = found else { continue };
        bad.push(format!("{what} seed {seed}: step {at}, {pixels} by {most}"));
        if std::env::var("SAPPHIRE_STALE_SHRINK").is_ok() {
            steps.truncate(at + 1);
            let least = shrink(steps, |steps| {
                twin(fixtures, (settings, plain), seed, steps, lose, None)
                    .is_some_and(|(_, count, by)| count * 4 >= pixels && u32::from(by) * 3 >= u32::from(most))
            });
            let name = format!("{what}{seed}");
            let found = twin(fixtures, (settings, plain), seed, &least, lose, Some(&name));
            eprintln!("{name} shrunk: {found:?}\n{least:?}\n");
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Every cascade drawn fresh, so what a held one is let keep parts nothing.
fn unheld(settings: &[RenderSettings], change: impl Fn(&mut RenderSettings)) -> Vec<RenderSettings> {
    let mut settings = settings.to_vec();
    for settings in &mut settings {
        if let Some(shadows) = &mut settings.shadows {
            shadows.cached_cascades = 0;
        }
        change(settings);
    }
    settings
}

/// What each frame keeps (shadow maps, casters culled to the view, draw lists, the cover's lattice) against drawing it
/// all again: every frame is the same.
#[test]
#[ignore = "needs a GPU"]
fn a_frame_that_keeps_draws_as_one_that_draws_it_all_again() {
    let fixtures = Fixtures::new();
    let shipped: Vec<RenderSettings> =
        TierTable::shipped().tiers().iter().map(|tier| tier.render_settings()).collect();
    // Both arms draw the same frames, so their histories are the same too.
    let kept = unheld(&shipped, |settings| {
        settings.cover_surfaces.lattice = CoverLattice::Window;
    });
    // Both arms read the window on lavapipe, which may round it a unit in the last place from the hash
    // (`is_lavapipe`): `cover`'s twin test holds the two there.
    let lavapipe = crate::is_lavapipe(&fixtures.gpu);
    let plain = unheld(&shipped, |settings| {
        settings.cover_surfaces.lattice = if lavapipe { CoverLattice::Window } else { CoverLattice::Hash };
        settings.patch_draw_list = false;
        if let Some(shadows) = &mut settings.shadows {
            shadows.cache = CascadeCache::Turns;
            shadows.caster_cull = CasterCulling::Fit;
        }
    });
    twins(&kept, &plain, &fixtures, (false, &[1, 3]), "kept");
}

/// A frame prepared and never run is not taken for drawn: what runs after it is as if it had run.
#[test]
#[ignore = "needs a GPU"]
fn frames_after_a_lost_one_draw_as_if_it_had_run() {
    let fixtures = Fixtures::new();
    let settings = unheld(&fixtures.settings, |_| {});
    twins(&settings, &settings, &fixtures, (true, &[2, 3]), "lost");
}

/// Shadow maps, draw lists, pictures and uniforms kept through a seed's changes hold what a renderer that saw none of
/// them makes of the world they left.
#[test]
#[ignore = "needs a GPU"]
fn a_world_held_still_draws_as_a_new_renderer_draws_it() {
    let fixtures = Fixtures::new();
    let bits = features();
    let mut bad = Vec::new();
    for seed in seeds(&[1, 72, 100]) {
        let steps = script(seed, bits, env("SAPPHIRE_STALE_FRAMES", seed % 30) as u32);
        let (first, _) = part(&fixtures, seed, &steps, None);
        eprintln!("seed {seed}: {first:?}");
        if first.count == 0 {
            continue;
        }
        let name = format!("seed{seed}");
        bad.push(format!("{name}: {first:?}"));
        if std::env::var("SAPPHIRE_STALE_SHRINK").is_ok() {
            // As strong a parting, or it may shrink to another.
            let least = shrink(steps, |steps| {
                let (now, _) = part(&fixtures, seed, steps, None);
                now.what == first.what
                    && now.count * 4 >= first.count.min(1 << 40)
                    && u32::from(now.most) * 3 >= u32::from(first.most)
            });
            let (least_parting, world) = part(&fixtures, seed, &least, Some(&name));
            eprintln!("{name} shrunk: {least_parting:?}\n{least:?}\n{world:?}\n");
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
