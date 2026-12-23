//! The memory ledger (M3 Z1, M6 X2): what the engine holds, by its own accounting, beside what the OS counts
//! the process as holding, one row a pool, read the same way by the stats overlay and a bench's memory line.
//!
//! - **Its rows** ([`LEDGER_ROWS`]) are bytes after a frame: the asset server's resident bytes (all, meshes,
//!   textures), the renderer's mesh pool and uploaded textures, the frame graph's transient pool, and, since
//!   M6 X2, the bytes on their way in or out that no pool counts: textures a raise replaced still waiting for
//!   the last frame that may read them, the raises' staging the GPU may not have copied yet, and what the
//!   asset server decoded and holds for the GPU. Since the M6 backfill, the decoded sound the mixer holds
//!   (M6 U1's counter, given to the ledger as a number: the renderer knows nothing of audio). Since M6 S1c, the
//!   shadow maps, which no pool counts: persistent textures, not the graph's transients. The process's
//!   footprint comes last.
//! - **Memoryless attachments count as nothing** where the adapter says they save memory (the transient
//!   pool's `TransientStats::bytes`), and their estimate stands in a row of its own.
//! - **Estimates, not the GPU's figures:** textures and transients are their payloads (alignment, padding and
//!   compression aside), and the asset server's bytes are cooked bytes. The rows overlap in places (an
//!   uploaded texture's levels are the asset server's resident bytes and the renderer's texture bytes both),
//!   so their sum is no figure: compare each with its budget, and the process with spec §3.1.

use sapphire_assets::{AssetKind, AssetStats};
use sapphire_rhi::TransientStats;

use crate::RenderStats;

/// What the engine holds after a frame, in bytes (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryLedger {
    /// All the asset server holds, cooked, and of it meshes, and textures (tails and the levels above
    /// them alike, M5 M4).
    pub resident: u64,
    pub resident_meshes: u64,
    pub resident_textures: u64,
    /// The renderer's mesh pool in use: vertices and indices.
    pub mesh_pool: u64,
    /// The textures uploaded to the GPU, as the app that uploads them counts them (`Content::texture_bytes`).
    pub textures: u64,
    /// The frame graph's transient textures, memoryless attachments counted as nothing, and those
    /// attachments' own estimate (M6 X2).
    pub transient: u64,
    pub memoryless: u64,
    /// Textures raised or lowered away from and still waiting for the last frame that may read them (M5 M4),
    /// and the raises' new levels staged for copies the GPU may not have made yet (M6 X2).
    pub retiring: u64,
    pub staging: u64,
    /// Bytes the asset server read and decoded and holds for the GPU, waiting for their dependencies or in
    /// the upload queue (M5 B4).
    pub decoded_waiting: u64,
    /// The decoded samples the mixer holds (M6 U1, `sapphire_audio::AudioStats::decoded_bytes`): 0 where nothing
    /// plays sound. The asset server's resident bytes hold the same sounds again, cooked. Every voice language a
    /// session chose stays in the mixer until it's deleted (M6 U13b), so this is the base's lines and every language
    /// chosen since the boot, not one language's.
    pub audio_decoded: u64,
    /// The streamed sounds' cooked Ogg Vorbis bytes the mixer holds (M6 U8b,
    /// `sapphire_audio::StreamStats::encoded_bytes`), its one copy of them: the asset server lets its own go.
    pub audio_encoded: u64,
    /// The held frame's picture (M6 F7, [`HoldStats::bytes`](crate::HoldStats::bytes)): the display's size at
    /// 4 bytes a pixel while a modal screen holds the scene, else 0.
    pub held_frame: u64,
    /// The effects atlases resident (M6 N4b, [`VfxRenderStats::atlas_bytes`](crate::VfxRenderStats::atlas_bytes)):
    /// every loaded library's painted sheets, against the tier's row (32 MiB a library on the desktops, 8 on the
    /// phones): their one copy, since the asset server lets the cooked sheets go once they're up.
    pub effects_atlas: u64,
    /// The footprints' stamp atlas (M6 V7, [`VfxRenderStats::stamp_atlas_bytes`](crate::VfxRenderStats::stamp_atlas_bytes)):
    /// 5,592,400 bytes on every tier once a zone whose ground takes a print declares it, or its first print draws.
    pub stamp_atlas: u64,
    /// The water bodies' surfaces (M6 W3b): their info textures ([`WaterStats::info_bytes`](crate::WaterStats::info_bytes),
    /// W3a's budget 4 MiB a zone on the desktops and 1 MiB on the phones) and their meshes'
    /// vertices and indices ([`WaterStats::mesh_bytes`](crate::WaterStats::mesh_bytes), 12 MiB and 3 MiB).
    pub water: u64,
    /// A zone's terrain on the renderer (M6 W13a, [`TerrainStats`](crate::terrain::TerrainStats)): on the GPU its
    /// page array, coarse map, page table, layer arrays and buffers; on the CPU every tile's heights and control
    /// words, which the renderer keeps to page from, and the layers' textures, which it keeps for a tier change.
    /// The asset server's resident bytes hold the same tiles again, cooked, for as long as the zone holds them
    /// (the stage's `ZoneTerrain`, which gives them to the renderer again on a hot reload or a new renderer); the
    /// textures are the server's own bytes of the layer table, shared, not a second copy (M6 W13b).
    /// Since M6 W13c, `terrain_cpu` holds the ground's layers too ([`Self::with_ground_layers`]).
    pub terrain_gpu: u64,
    pub terrain_cpu: u64,
    /// Of `terrain_cpu`, the layers a zone's terrain paints as its footsteps read them (M6 W13c,
    /// `sapphire_zone::GroundLayers`), which the stage holds and no renderer sees: the zone on stage's and those of
    /// zones coming next. Not a row of its own: a bench's memory line splits it out.
    pub ground_layers: u64,
    /// The characters mirrored in water (M6 W11, [`PlanarReflectionStats::bytes`](crate::PlanarReflectionStats::bytes)):
    /// its target at half the scene's size, held while the renderer mirrors (Mobile-High), else 0.
    pub planar_reflection: u64,
    /// Grass's interaction buffer (M6 W15b, [`GrassTrailStats::bytes`](crate::GrassTrailStats::bytes)): the trail
    /// and last frame's copy, 0.5 MiB on the desktops, 0.125 on Mobile-High and none on Mobile-Low (spec §3.4),
    /// held while a zone's field has grass.
    pub grass_trail: u64,
    /// Deep snow's press in that buffer (M6 V8a, [`SnowPressStats::bytes`](crate::snow_press::SnowPressStats)):
    /// the trenches' buffer it lives in (M6 V8c), 0.5 MiB on the desktops, 0.125 on Mobile-High and none on
    /// Mobile-Low, held while the zone on stage may lay a cover; with the cover patches' lattice window after it in
    /// that buffer (M6 V5e, [`SnowPressStats::lattice_bytes`](crate::snow_press::SnowPressStats)), a quarter of a MiB
    /// on a tier that reads it (Mobile-High since line 78, or any under `--cover-lattice window`; Mobile-Low's would
    /// be alone).
    pub snow_press: u64,
    /// Froxel fog's grid (M6 V14a, [`FroxelStats::bytes`](crate::FroxelStats::bytes)): its two 3D textures, 9 MiB
    /// against spec §3.4's 14 on the desktops, from the first frame a zone that opts in lights it; 0 elsewhere.
    pub froxels: u64,
    /// The shadows (M6 S1c, [`ShadowStats::bytes`](crate::ShadowStats::bytes)), held from the renderer's creation to
    /// its end: the cascades' array, a layer of `resolution`² 4-byte depth for each cascade, the spot layer where
    /// spots cast and the bounds layer where receivers classify; the character atlas (a 1 × 1 stand-in on the
    /// phones); the bounds' squares where receivers classify; the refit map where held cascades split their refits
    /// (M6 S1b); and the receivers' two uniform buffers. Desktop-High's maps are 128 MiB (80 of array, 32 of
    /// atlas, 16 of refit map), Desktop-Low's 32 (20, 8 and 4), each phone's 8 ([`ShadowSettings::map_bytes`](crate::ShadowSettings::map_bytes)).
    pub shadows: u64,
    /// The process, as its OS counts it (`sapphire_platform::process_memory`): 0 where it isn't read.
    pub process: u64,
}

impl MemoryLedger {
    /// The ledger from the counters that keep it: the renderer's, the transient pool's, the asset
    /// server's, the textures the app uploaded, the decoded sound its mixer holds and the cooked sound it streams
    /// from, and the process's footprint.
    pub fn of(
        render: &RenderStats,
        transients: &TransientStats,
        assets: &AssetStats,
        textures: u64,
        audio_decoded: u64,
        audio_encoded: u64,
        process: u64,
    ) -> Self {
        Self {
            resident: assets.resident.iter().sum(),
            resident_meshes: assets.resident[AssetKind::Mesh.index()],
            resident_textures: assets.resident[AssetKind::Texture.index()]
                + assets.resident[AssetKind::TextureLevel.index()],
            mesh_pool: render.mesh_pool_bytes,
            textures,
            transient: transients.bytes,
            memoryless: transients.memoryless_bytes,
            retiring: render.mip_streaming.retiring_bytes,
            staging: render.mip_streaming.staging_bytes,
            decoded_waiting: assets.decoded_waiting,
            audio_decoded,
            audio_encoded,
            held_frame: render.hold.bytes,
            effects_atlas: render.vfx.atlas_bytes,
            stamp_atlas: render.vfx.stamp_atlas_bytes,
            water: render.water.info_bytes + render.water.mesh_bytes,
            terrain_gpu: render.terrain.gpu_bytes,
            terrain_cpu: render.terrain.cpu_bytes,
            ground_layers: 0,
            planar_reflection: render.planar_reflection.bytes,
            grass_trail: render.grass_trail.bytes,
            snow_press: render.grass_trail.press.bytes + render.grass_trail.press.lattice_bytes,
            froxels: render.froxels.bytes,
            shadows: render.shadows.bytes,
            process,
        }
    }

    /// The ledger with `bytes` of the ground's layers (M6 W13c), which the stage holds and the renderer knows
    /// nothing of: in [`Self::ground_layers`], and within the terrain's CPU row.
    #[must_use]
    pub fn with_ground_layers(self, bytes: u64) -> Self {
        Self { ground_layers: bytes, terrain_cpu: self.terrain_cpu + bytes, ..self }
    }
}

/// One of the ledger's rows: the field a bench's memory line logs it as, in MiB (the scale report reads it by
/// that name), the overlay's name for it, and how it reads.
#[derive(Clone, Copy, Debug)]
pub struct LedgerRow {
    pub field: &'static str,
    pub name: &'static str,
    pub read: fn(&MemoryLedger) -> u64,
}

/// Every row, in the order both readers show them.
pub const LEDGER_ROWS: [LedgerRow; 24] = [
    LedgerRow { field: "resident_mib", name: "Asset server, all", read: |ledger| ledger.resident },
    LedgerRow { field: "resident_meshes_mib", name: "  meshes", read: |ledger| ledger.resident_meshes },
    LedgerRow { field: "resident_textures_mib", name: "  textures", read: |ledger| ledger.resident_textures },
    LedgerRow { field: "mesh_pool_mib", name: "Mesh pool", read: |ledger| ledger.mesh_pool },
    LedgerRow { field: "textures_mib", name: "Textures", read: |ledger| ledger.textures },
    LedgerRow { field: "transient_mib", name: "Transient pool", read: |ledger| ledger.transient },
    LedgerRow {
        field: "memoryless_mib",
        name: "  memoryless, not counted",
        read: |ledger| ledger.memoryless,
    },
    LedgerRow { field: "retiring_mib", name: "Textures retiring", read: |ledger| ledger.retiring },
    LedgerRow { field: "staging_mib", name: "Raises' staging", read: |ledger| ledger.staging },
    LedgerRow {
        field: "decoded_waiting_mib",
        name: "Decoded, waiting",
        read: |ledger| ledger.decoded_waiting,
    },
    LedgerRow { field: "audio_decoded_mib", name: "Decoded audio", read: |ledger| ledger.audio_decoded },
    LedgerRow {
        field: "audio_encoded_mib",
        name: "Streamed audio, cooked",
        read: |ledger| ledger.audio_encoded,
    },
    LedgerRow { field: "held_frame_mib", name: "Held frame", read: |ledger| ledger.held_frame },
    LedgerRow { field: "effects_atlas_mib", name: "Effects atlases", read: |ledger| ledger.effects_atlas },
    LedgerRow { field: "stamp_atlas_mib", name: "Footprints' atlas", read: |ledger| ledger.stamp_atlas },
    LedgerRow { field: "water_mib", name: "Water surfaces", read: |ledger| ledger.water },
    LedgerRow { field: "terrain_gpu_mib", name: "Terrain, GPU", read: |ledger| ledger.terrain_gpu },
    LedgerRow { field: "terrain_cpu_mib", name: "Terrain, CPU", read: |ledger| ledger.terrain_cpu },
    LedgerRow {
        field: "planar_reflection_mib",
        name: "Planar reflection",
        read: |ledger| ledger.planar_reflection,
    },
    LedgerRow { field: "grass_trail_mib", name: "Grass trail", read: |ledger| ledger.grass_trail },
    LedgerRow { field: "snow_press_mib", name: "Snow press", read: |ledger| ledger.snow_press },
    LedgerRow { field: "froxels_mib", name: "Froxel fog", read: |ledger| ledger.froxels },
    LedgerRow { field: "shadows_mib", name: "Shadow maps", read: |ledger| ledger.shadows },
    LedgerRow { field: "process_mib", name: "Process", read: |ledger| ledger.process },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MipStreamingStats;

    /// Each row reads its own counter, the asset server's sums add the right kinds, the new rows (M6 X2)
    /// come from the streamer, the transient pool and the asset server, and decoded audio (the M6 backfill)
    /// from the number the app gives.
    #[test]
    fn rows_read_their_counters_and_sum_their_kinds() {
        let mut assets = AssetStats::default();
        for (index, bytes) in assets.resident.iter_mut().enumerate() {
            *bytes = 1 << index;
        }
        assets.decoded_waiting = 7_000;
        let render = RenderStats {
            mesh_pool_bytes: 11_000,
            hold: crate::HoldStats { bytes: 43_000, ..Default::default() },
            vfx: crate::VfxRenderStats {
                atlas_bytes: 47_000,
                stamp_atlas_bytes: 61_000,
                ..Default::default()
            },
            water: crate::WaterStats { info_bytes: 40_000, mesh_bytes: 9_000, ..Default::default() },
            terrain: crate::terrain::TerrainStats {
                gpu_bytes: 53_000,
                cpu_bytes: 59_000,
                ..Default::default()
            },
            planar_reflection: crate::PlanarReflectionStats { bytes: 61_000, ..Default::default() },
            grass_trail: crate::GrassTrailStats {
                bytes: 61_000,
                press: crate::SnowPressStats { bytes: 67_000, lattice_bytes: 2_000, ..Default::default() },
                ..Default::default()
            },
            froxels: crate::FroxelStats { bytes: 61_000, ..Default::default() },
            shadows: crate::ShadowStats { bytes: 71_000, ..Default::default() },
            mip_streaming: MipStreamingStats {
                retiring_bytes: 13_000,
                staging_bytes: 17_000,
                ..Default::default()
            },
            ..RenderStats::default()
        };
        let transients = TransientStats { bytes: 19_000, memoryless_bytes: 23_000, ..Default::default() };
        let ledger = MemoryLedger::of(&render, &transients, &assets, 29_000, 37_000, 41_000, 31_000);

        let every_kind: u64 = (0..AssetKind::ALL.len()).map(|index| 1u64 << index).sum();
        let textures = (1 << AssetKind::Texture.index()) + (1 << AssetKind::TextureLevel.index());
        let read: Vec<(&str, u64)> = LEDGER_ROWS.iter().map(|row| (row.field, (row.read)(&ledger))).collect();
        assert_eq!(
            read,
            [
                ("resident_mib", every_kind),
                ("resident_meshes_mib", 1 << AssetKind::Mesh.index()),
                ("resident_textures_mib", textures),
                ("mesh_pool_mib", 11_000),
                ("textures_mib", 29_000),
                ("transient_mib", 19_000),
                ("memoryless_mib", 23_000),
                ("retiring_mib", 13_000),
                ("staging_mib", 17_000),
                ("decoded_waiting_mib", 7_000),
                ("audio_decoded_mib", 37_000),
                ("audio_encoded_mib", 41_000),
                ("held_frame_mib", 43_000),
                ("effects_atlas_mib", 47_000),
                ("stamp_atlas_mib", 61_000),
                ("water_mib", 49_000),
                ("terrain_gpu_mib", 53_000),
                ("terrain_cpu_mib", 59_000),
                ("planar_reflection_mib", 61_000),
                ("grass_trail_mib", 61_000),
                ("snow_press_mib", 67_000 + 2_000),
                ("froxels_mib", 61_000),
                ("shadows_mib", 71_000),
                ("process_mib", 31_000),
            ]
        );
        // The ground's layers (M6 W13c) count within the terrain's CPU row, and apart.
        let grounded = ledger.with_ground_layers(61_000);
        assert_eq!((grounded.terrain_cpu, grounded.ground_layers), (120_000, 61_000));
        assert_eq!(ledger.ground_layers, 0);
    }

    /// The bench logs each row by its field, which its report reads by name: no two alike, each in MiB,
    /// and none with a space or `=` to break the line.
    #[test]
    fn fields_are_distinct_log_names() {
        for (index, row) in LEDGER_ROWS.iter().enumerate() {
            assert!(row.field.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_'), "{}", row.field);
            assert!(row.field.ends_with("_mib"), "{}", row.field);
            assert!(LEDGER_ROWS[..index].iter().all(|before| before.field != row.field), "{}", row.field);
        }
    }
}
