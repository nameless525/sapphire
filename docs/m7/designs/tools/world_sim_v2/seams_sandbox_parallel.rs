//! WorldSimCore v2 — Submodule 4: W16–W18 (Seams Unifier, Dual-VM Sandbox & Verifier, Parallel Lockstep & Conservation-Locked LOD).
//!
//! Compiled under `#![forbid(unsafe_code)]`, `std`-only, zero external crates,
//! zero FMA, zero `libm`. W18 uses scoped OS threads for its parallel harness.

use crate::{
    black_box_u64, fnv1a64, measure_us, mix_u64, reduction_pct, KernelReport, SplitMix64,
};
use core::mem::{align_of, offset_of, size_of, size_of_val};

// ============================================================================
// W16 · worldsim_seams_unifier_v2 (D14/D18/D22/D36/D37/D38 Seams)
// ============================================================================

/// Per-page metadata embedded directly in SpatialAtlasSlice21 (16 B exact).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpatialPageMeta16 {
    pub cell_xz: [i16; 2],
    pub realm_floor: u16,
    pub smart_obj_epoch: u16,
    pub dirty_mask: u16,
    pub actor_count: u16,
    pub flags: u32,
}

/// MobileLow Pool 5 Slice 21: EXACT 4,096 B (fixes +272 B ClusterBitPlane544 overflow
/// and UnifiedSpatialBitGrid split-brain while retiring 5 redundant spatial grids).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct SpatialAtlasSlice21Ml {
    /// 24 active 16 m pages × 16 subcells (4 m) × u64 (64-actor mask) = 3,072 B.
    pub actor_subcell_masks: [[u64; 16]; 24],
    /// 8 orthogonal world channels × 384 subcells (6 × u64) = 384 B.
    pub channel_l0_4m: [[u64; 6]; 8],
    /// 8 channels × 24-page summary (1 bit/page) = 32 B.
    pub channel_l1_16m: [u32; 8],
    /// 24 × 16 B = 384 B embedded page metadata (replaces SimScratch sidecar).
    pub page_meta: [SpatialPageMeta16; 24],
    /// 64 B actor slot -> local rank remap.
    pub slot_remap: [u8; 64],
    /// 160 B header, anchor coords, tick generation, and page hash LUT.
    pub header_and_guards: [u64; 20],
}

/// DesktopAAA Pool 5 Slice 21: EXACT 32,768 B (48 active 16 m pages × 256-actor masks).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct SpatialAtlasSlice21Da {
    /// 48 pages × 16 subcells × [u64; 4] (256 actors) = 24,576 B.
    pub actor_subcell_masks: [[[u64; 4]; 16]; 48],
    /// 8 channels × 768 subcells (12 × u64) = 768 B.
    pub channel_l0_4m: [[u64; 12]; 8],
    /// 8 channels × 48-page summary = 64 B.
    pub channel_l1_16m: [u64; 8],
    /// 48 × 16 B = 768 B page metadata.
    pub page_meta: [SpatialPageMeta16; 48],
    /// 256 B actor slot remap.
    pub slot_remap: [u8; 256],
    /// 6,336 B 2 m dense melee/crowd overlay + header.
    pub dense_2m_overlay_and_hdr: [u8; 6336],
}

/// Persistent NonMaxU16 PolityId (0..=65,534; 0xFFFF = ABSENT).
pub const POLITY_ID_ABSENT: u16 = 0xFFFF;

/// Fixed ActiveQuestRow40 (40 B exact) storing persistent NonMaxU16 PolityId
/// instead of a transient hot-roster index.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActiveQuestRow40 {
    pub quest_id: u32,
    pub issuer_npc_id: u32,
    pub root_fact_slot: u32,
    pub district_id: u32,
    /// bits 0..16 = persistent NonMaxU16 PolityId; 16..28 = journal_pin_slot; 28..32 = flags.
    pub polity_and_pin: u32,
    pub stage_mask: u32,
    pub trigger_count: u32,
    pub flags: u32,
    pub deadline_sec: u64,
}

impl ActiveQuestRow40 {
    #[inline]
    pub fn pack_polity_and_pin(polity_id: u16, pin_slot: u16, flags: u8) -> u32 {
        (polity_id as u32) | (((pin_slot as u32) & 0x0FFF) << 16) | (((flags as u32) & 0x0F) << 28)
    }

    #[inline]
    pub fn polity_id(&self) -> u16 {
        (self.polity_and_pin & 0xFFFF) as u16
    }
}

/// Compact Subject/Rumor -> Quest/Storylet Inverted CSR entry (8 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubjectQuestSub8 {
    pub subject_id: u32,
    /// kind:2 | quest_or_story_slot:10 | is_storylet:1 | has_next:1 | fail_edge:1 | pad:1.
    pub subject_kind_and_slot: u16,
    pub next_idx: u16,
}

impl SubjectQuestSub8 {
    pub const NONE: u16 = 0xFFFF;

    #[inline]
    pub fn new(subject_id: u32, kind: u8, quest_slot: u16, next_idx: u16) -> Self {
        let has_next = if next_idx != Self::NONE { 1u16 } else { 0u16 };
        let packed = ((kind as u16) & 0x3)
            | ((quest_slot & 0x3FF) << 2)
            | (has_next << 13);
        Self {
            subject_id,
            subject_kind_and_slot: packed,
            next_idx,
        }
    }

    #[inline]
    pub fn kind(&self) -> u8 {
        (self.subject_kind_and_slot & 0x3) as u8
    }

    #[inline]
    pub fn quest_slot(&self) -> usize {
        ((self.subject_kind_and_slot >> 2) & 0x3FF) as usize
    }
}

/// L5 NV4 SemanticEpisodeRag Retraction & Disclosure Pre-Filter (1,280 B exact).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct SragValidFilterMl {
    /// 256 B: 2,048 hot episode slots (1 = live & non-retracted).
    pub valid_bits: [u64; 32],
    /// 1,024 B: mirrored SO1 RootFactEpochTable low-16 rev.
    pub root_epoch_map: [u16; 512],
}

impl SragValidFilterMl {
    pub fn new_all_valid() -> Self {
        Self {
            valid_bits: [u64::MAX; 32],
            root_epoch_map: [1u16; 512],
        }
    }

    #[inline]
    pub fn is_valid(&self, slot: usize) -> bool {
        ((self.valid_bits[slot >> 6] >> (slot & 63)) & 1) != 0
    }

    #[inline]
    pub fn retract_slot(&mut self, slot: usize) {
        self.valid_bits[slot >> 6] &= !(1u64 << (slot & 63));
    }

    #[inline]
    pub fn retract_root_fact(&mut self, root_slot: usize, ep_roots: &[u16]) {
        self.root_epoch_map[root_slot & 511] =
            self.root_epoch_map[root_slot & 511].wrapping_add(1);
        for (slot, &r) in ep_roots.iter().enumerate() {
            if (r as usize) == root_slot {
                self.retract_slot(slot);
            }
        }
    }
}

/// Unified 16-soldier FormationSquad mask pair (4 B exact, replacing 8 B u64 casualty mask).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SquadBitState4 {
    pub alive_mask: u16,
    pub tier1_promoted_mask: u16,
}

/// Contiguous WS5 MesoSliceLease16 (16 B exact).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MesoSliceLease16 {
    pub first_id: u32,
    pub count: u32,
    pub owner_key: u64,
}

/// Unified GP2/BT1 supply-coupled Lanchester bridge (16 B exact), one per army cohort.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArmySupplyBridge16 {
    /// Fraction of a casualty not yet applied, Q16. Persisted, so slow attrition is never lost.
    pub loss_carry_q16: u16,
    pub cohort_slot: u8,
    /// bits 0..=4 `MesoSliceLease16` row, bits 5..=6 zero, bit 7 owner (0 = GP2, 1 = BT1).
    pub lease_and_owner: u8,
    pub supply_days_q8: u16,
    pub ammo_q8: u16, // 0..=256
    pub morale_q15: i16, // 0..=32,767
    pub pending_tombstones: u16,
    /// One bit per squad. A cohort binds at most 32 squads (512 soldiers), see `cohort_squad_mask`.
    pub active_squad_mask: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ArmyOwner {
    MacroGp2 = 0,
    LiveBt1 = 1,
}

pub const COHORT_MAX_SQUADS: usize = 32;

/// `active_squad_mask` of a cohort of `squads` full squads. `None` for an empty cohort and for more
/// than 32 squads: a larger army is split into several cohorts before it is bound.
pub fn cohort_squad_mask(squads: usize) -> Option<u32> {
    (1..=COHORT_MAX_SQUADS).contains(&squads).then(|| u32::MAX >> (COHORT_MAX_SQUADS - squads))
}

impl ArmySupplyBridge16 {
    #[inline]
    pub fn owner(&self) -> ArmyOwner {
        if self.lease_and_owner >> 7 == 0 { ArmyOwner::MacroGp2 } else { ArmyOwner::LiveBt1 }
    }
}

/// GP2-cooked lethality of one attacker class against one defender class, casualties per
/// attacker per step in Q16. `aimed` is the square law, `area` the linear law at 512 defenders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttritionCoeffs {
    pub aimed_q16: u16,
    pub area_q16: u16,
}

/// 32 B Compact Heritable/Editable DNA Delta (-87.5% vs 256 B PackedCharacterDNA).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SparseDnaDelta32 {
    pub base_template_id: u16,
    pub swatch_palette_idx: u16,
    pub h9_morph_compact: u32,
    /// 12 dominant sculpt deltas packed as (lane_idx: u6 [0..63] | delta_q10: i10 [-512..+511]).
    pub sparse_sculpts: [u16; 12],
}

impl SparseDnaDelta32 {
    #[inline]
    pub fn pack_lane_delta(lane: u8, delta: i16) -> u16 {
        let l = (lane as u16) & 0x3F;
        let d = (delta.clamp(-512, 511) as i32 & 0x3FF) as u16;
        l | (d << 6)
    }

    #[inline]
    pub fn unpack_lane_delta(packed: u16) -> (usize, i16) {
        let lane = (packed & 0x3F) as usize;
        let raw = (packed >> 6) & 0x3FF;
        let signed = if (raw & 0x200) != 0 {
            (raw | 0xFC00) as i16
        } else {
            raw as i16
        };
        (lane, signed)
    }

    pub fn expand_to_64(&self, base_template: &[i16; 64], out: &mut [i16; 64]) {
        *out = *base_template;
        for &entry in &self.sparse_sculpts {
            if entry == 0 {
                continue;
            }
            let (lane, delta) = Self::unpack_lane_delta(entry);
            out[lane] = out[lane].saturating_add(delta);
        }
    }
}

/// 16 B Unified Authoritative Appearance & Scent Snapshot (replaces 5x wardrobe scans).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppearanceSnapshot16 {
    pub body_revision: u32,
    pub coverage_and_style: u32,
    pub armor_rating_q8: [u8; 4],
    pub disguise_and_scent: u16,
    pub stature_and_flags: u16,
}

/// Legacy Revision-Stamped 16×16 .icell Room-to-Room Acoustic Matrix (520 B payload, 576 B aligned).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct PortalAcousticCacheMl {
    pub icell_id: u32,
    pub sound_portal_rev: u32,
    /// [dist_dm: u8 | loss_db_q1: u7 | open_direct: u1].
    pub room_pair_entry: [[u16; 16]; 16],
    pub _pad: [u8; 56],
}

/// 4 B Pareto acoustic path label (`PortalAcousticCacheV2`, paths up to 63.5 m).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PortalPath32 {
    /// Distance in 0.25 m: `0..=254` is 0.00 to 63.50 m, 255 is unreachable.
    pub dist_q2: u8,
    /// Attenuation loss in 0.5 dB: `0..=254`, 255 is unreachable.
    pub loss_db_q1: u8,
    /// Bits 0-1 hops, bit 2 `open_direct` (same room, or one hop with loss <= 3 dB), bit 3 valid,
    /// bits 4-7 `exit_portal` (index of the door in the destination room's own list).
    pub hops_and_flags: u8,
    /// Bits 0-3 destination room, bit 7 slot. `0x40 | link index` for a BS3 result.
    pub path_id: u8,
}

impl PortalPath32 {
    /// Empty slot or unreachable room. Readers test the valid bit; 255 keeps a careless range test closed.
    pub const NONE: Self = Self { dist_q2: 255, loss_db_q1: 255, hops_and_flags: 0, path_id: 0 };

    #[inline]
    pub const fn to_u32(self) -> u32 {
        (self.dist_q2 as u32)
            | ((self.loss_db_q1 as u32) << 8)
            | ((self.hops_and_flags as u32) << 16)
            | ((self.path_id as u32) << 24)
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        (self.hops_and_flags & 8) != 0
    }
}

/// 24 B cross-realm BS3 acoustic link, byte-identical in OpsStudio O8.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bs3PortalLink24 {
    pub entry_plane: u8,
    pub exit_plane: u8,
    pub entry_room: u8,
    pub exit_room: u8,
    pub open_q8: u8,
    pub loss_db_q1: u8,
    pub exit_portal: u8,
    pub flags: u8,
    pub rot_s3: u32,
    pub entry_pos_q2: [i16; 3],
    pub exit_pos_q2: [i16; 3],
}

/// 2,256 B Top-2 Pareto PortalAcousticCacheV2 (retains e.g. both `(6 m, 1 dB)` AND `(3 m, 4 dB)`).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct PortalAcousticCacheV2 {
    pub icell_id: u32,
    pub sound_portal_rev: u32,
    /// Bits 0-15 dirty rooms.
    pub flags: u32,
    pub bs3_link_count: u32,
    pub pairs: [[[PortalPath32; 2]; 16]; 16], // 16 × 16 × 2 × 4 B = 2,048 B
    pub bs3_links: [Bs3PortalLink24; 8],     // 8 × 24 B = 192 B
}

impl PortalAcousticCacheV2 {
    pub const fn zeroed() -> Self {
        Self {
            icell_id: 0,
            sound_portal_rev: 0,
            flags: 0,
            bs3_link_count: 0,
            pairs: [[[PortalPath32 {
                dist_q2: u8::MAX,
                loss_db_q1: u8::MAX,
                hops_and_flags: 0,
                path_id: 0,
            }; 2]; 16]; 16],
            bs3_links: [Bs3PortalLink24 {
                entry_plane: 0,
                exit_plane: 0,
                entry_room: 0,
                exit_room: 0,
                open_q8: 0,
                loss_db_q1: 0,
                exit_portal: 0,
                flags: 0,
                rot_s3: 0,
                entry_pos_q2: [0; 3],
                exit_pos_q2: [0; 3],
            }; 8],
        }
    }

    /// Filter for the two cached labels only. A miss cannot establish
    /// absence of a third in-range path. Speech witnesses need the full
    /// aperture-, policy- and revision-aware search in G13.
    #[inline]
    pub fn max_hearing_passes(&self, src: usize, dst: usize, intra_dist_q2: u8, max_dist_q2: u8, max_loss_q1: u8) -> bool {
        if src >= 16 || dst >= 16 { return false; }
        let candidates = self.pairs[src][dst];
        for p in candidates {
            if !p.is_valid() {
                continue;
            }
            let total_d = p.dist_q2 as u16 + intra_dist_q2 as u16;
            if total_d < 255 && total_d <= u16::from(max_dist_q2)
                && p.loss_db_q1 < 255 && p.loss_db_q1 <= max_loss_q1
            {
                return true;
            }
        }
        false
    }
}

/// Canonical non-wrapping run-local actor identity (8 B exact, fixes u32 40-yr wrap).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct ActorId64(pub u64);

/// Persistent L4 macro-swarm cluster proxy (16 B legacy layout).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwarmClusterProxy16 {
    pub origin_xz_q4: [i16; 2],
    pub origin_y_q4: i16,
    pub alive_count: u16,
    pub habitat_id: u16,
    pub species_and_flags: u16,
    pub goal_poly_and_vel: u32,
}

/// Upgraded 24 B chunked L4 macro-swarm cluster proxy:
/// supports `±2,097 km` (`64 m` `chunk_xz`), `+4.5 km` sky islands (`y_band_and_meta`),
/// `realm_id`, and `alive_mask: u16` individual combat/spell kill tombstones.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwarmClusterProxy24 {
    pub chunk_xz: [i16; 2],
    pub local_xyz_q4: [i16; 3],
    pub alive_mask: u16,
    pub realm_id: u16,
    pub habitat_id: u16,
    pub species_and_flags: u16,
    pub y_band_and_meta: u16,
    pub goal_poly_and_vel: u32,
}

impl SwarmClusterProxy24 {
    /// Construct cleanly from exact `i32` world Q4 coordinates (`1/16 m`, spans `±2,097 km` XZ chunks / `±32 km` sky bands).
    #[inline]
    pub fn from_world_q4(
        world_q4: [i32; 3],
        alive_mask: u16,
        realm_id: u16,
        habitat_id: u16,
        species_and_flags: u16,
    ) -> Self {
        let cx = world_q4[0]
            .div_euclid(1024)
            .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        let cz = world_q4[2]
            .div_euclid(1024)
            .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        let cy = world_q4[1].div_euclid(4096).clamp(-128, 127) as i8;
        let lx = (world_q4[0] - i32::from(cx) * 1024)
            .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        let ly = (world_q4[1] - i32::from(cy) * 4096)
            .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        let lz = (world_q4[2] - i32::from(cz) * 1024)
            .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        Self {
            chunk_xz: [cx, cz],
            local_xyz_q4: [lx, ly, lz],
            alive_mask,
            realm_id,
            habitat_id,
            species_and_flags,
            y_band_and_meta: ((cy as u8) as u16) << 8,
            goal_poly_and_vel: 0,
        }
    }

    #[inline]
    pub fn to_world_q4(self) -> [i32; 3] {
        let cy = ((self.y_band_and_meta >> 8) as u8) as i8;
        [
            i32::from(self.chunk_xz[0]) * 1024 + i32::from(self.local_xyz_q4[0]),
            i32::from(cy) * 4096 + i32::from(self.local_xyz_q4[1]),
            i32::from(self.chunk_xz[1]) * 1024 + i32::from(self.local_xyz_q4[2]),
        ]
    }

    #[inline]
    pub fn kill_member(&mut self, slot: usize) -> bool {
        if slot >= 16 {
            return false;
        }
        let bit = 1u16 << slot;
        if (self.alive_mask & bit) == 0 {
            return false;
        }
        self.alive_mask &= !bit;
        true
    }
}

/// Conserved BS1 Outbreak & BT4 Angling Biomass Escrow (8 B legacy layout).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bs1HarvestEscrow8 {
    pub habitat_id: u16,
    pub species_id: u16,
    pub escrowed_mass: u16,
    pub committed_harvest: u16,
}

/// Upgraded 12 B Conserved BS1 Outbreak & BT4 Angling Biomass Escrow (`u32` Q8 biomass, zero `u16` 300-unit overflow).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bs1HarvestEscrow12 {
    pub escrowed_mass: u32,
    pub committed_harvest: u32,
    pub habitat_id: u16,
    pub species_id: u16,
}

impl Bs1HarvestEscrow12 {
    #[inline]
    pub fn debit_spawn(&mut self, habitat_biomass: &mut u32, mass_q8: u32) -> bool {
        if *habitat_biomass < mass_q8 {
            return false;
        }
        if let Some(new_esc) = self.escrowed_mass.checked_add(mass_q8) {
            *habitat_biomass -= mass_q8;
            self.escrowed_mass = new_esc;
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn record_kill(&mut self, mass_q8: u32) -> bool {
        if self.escrowed_mass < mass_q8 {
            return false;
        }
        if let Some(new_harv) = self.committed_harvest.checked_add(mass_q8) {
            self.escrowed_mass -= mass_q8;
            self.committed_harvest = new_harv;
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn refund_despawn(&mut self, habitat_biomass: &mut u32, mass_q8: u32) -> bool {
        if self.escrowed_mass < mass_q8 {
            return false;
        }
        if let Some(new_hab) = habitat_biomass.checked_add(mass_q8) {
            self.escrowed_mass -= mass_q8;
            *habitat_biomass = new_hab;
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn record_angling_harvest(&mut self, habitat_biomass: &mut u32, mass_q8: u32) -> bool {
        if *habitat_biomass < mass_q8 {
            return false;
        }
        if let Some(new_harv) = self.committed_harvest.checked_add(mass_q8) {
            *habitat_biomass -= mass_q8;
            self.committed_harvest = new_harv;
            true
        } else {
            false
        }
    }
}

impl Bs1HarvestEscrow8 {
    /// Debit biomass from habitat stock into outbreak escrow at CR3 spawn.
    #[inline]
    pub fn debit_spawn(&mut self, habitat_biomass: &mut u32, mass: u16) -> bool {
        if (*habitat_biomass) < (mass as u32) {
            return false;
        }
        if let Some(new_esc) = self.escrowed_mass.checked_add(mass) {
            *habitat_biomass -= mass as u32;
            self.escrowed_mass = new_esc;
            true
        } else {
            false
        }
    }

    /// Permanently burn escrowed mass on CB1/CB3 kill (recorded into committed_harvest).
    #[inline]
    pub fn record_kill(&mut self, mass: u16) -> bool {
        if self.escrowed_mass < mass {
            return false;
        }
        if let Some(new_harv) = self.committed_harvest.checked_add(mass) {
            self.escrowed_mass -= mass;
            self.committed_harvest = new_harv;
            true
        } else {
            false
        }
    }

    /// Refund surviving escrowed units back to habitat biomass on clean chunk despawn.
    #[inline]
    pub fn refund_despawn(&mut self, habitat_biomass: &mut u32, mass: u16) -> bool {
        if self.escrowed_mass < mass {
            return false;
        }
        self.escrowed_mass -= mass;
        *habitat_biomass += mass as u32;
        true
    }

    /// Debit BT4a angling catch directly against BS1 habitat stock.
    #[inline]
    pub fn record_angling_harvest(&mut self, habitat_biomass: &mut u32, mass: u16) -> bool {
        if (*habitat_biomass) < (mass as u32) {
            return false;
        }
        if let Some(new_harv) = self.committed_harvest.checked_add(mass) {
            *habitat_biomass -= mass as u32;
            self.committed_harvest = new_harv;
            true
        } else {
            false
        }
    }
}

/// Pure-integer 64-entry Q15 sine LUT (0 host `libm`, 0 FMA) for gust phase modulation.
const WIND_SIN_LUT_64_Q15: [i16; 64] = [
    0, 3212, 6393, 9512, 12539, 15446, 18204, 20787, 23170, 25330, 27245, 28898, 30273, 31357,
    32138, 32610, 32767, 32610, 32138, 31357, 30273, 28898, 27245, 25330, 23170, 20787, 18204,
    15446, 12539, 9512, 6393, 3212, 0, -3212, -6393, -9512, -12539, -15446, -18204, -20787,
    -23170, -25330, -27245, -28898, -30273, -31357, -32138, -32610, -32767, -32610, -32138,
    -31357, -30273, -28898, -27245, -25330, -23170, -20787, -18204, -15446, -12539, -9512, -6393,
    -3212,
];

/// Unified L2 Atmospheric Wind Profile (32 B exact POD, signed `alt_m` & explicit zeroed 2B tail padding).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimWindProfile32 {
    pub base_wind_q8: [i16; 3],
    pub gust_amp_q8: u16,
    /// Altitude shear multiplier, Q8, at 8 knots 640 m apart (0..=4,480 m), linear between knots.
    pub alt_shear_lut_q8: [i16; 8],
    /// 0 = Atmosphere, 1 = VacuumSpace (exact 0 wind).
    pub realm_surface_mode: u8,
    pub weather_rev_lo: u8,
    pub gust_phase_q16: u16,
    pub thermal_updraft_q8: i16,
    /// Clockwise turn of the horizontal wind at 4,480 m, Q8 degrees, growing linearly from 0 m.
    pub ekman_veer_q8: i16,
}

impl SimWindProfile32 {
    /// Canonical 32 B little-endian POD byte serialization.
    pub fn to_pod_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out[0..2].copy_from_slice(&self.base_wind_q8[0].to_le_bytes());
        out[2..4].copy_from_slice(&self.base_wind_q8[1].to_le_bytes());
        out[4..6].copy_from_slice(&self.base_wind_q8[2].to_le_bytes());
        out[6..8].copy_from_slice(&self.gust_amp_q8.to_le_bytes());
        for i in 0..8 {
            let off = 8 + i * 2;
            out[off..off + 2].copy_from_slice(&self.alt_shear_lut_q8[i].to_le_bytes());
        }
        out[24] = self.realm_surface_mode;
        out[25] = self.weather_rev_lo;
        out[26..28].copy_from_slice(&self.gust_phase_q16.to_le_bytes());
        out[28..30].copy_from_slice(&self.thermal_updraft_q8.to_le_bytes());
        out[30..32].copy_from_slice(&self.ekman_veer_q8.to_le_bytes());
        out
    }

    /// `None` for a `realm_surface_mode` other than 0 and 1. Every other bit pattern is a valid value.
    pub fn from_pod_bytes(bytes: &[u8; 32]) -> Option<Self> {
        if bytes[24] > 1 {
            return None;
        }
        let mut shear = [0i16; 8];
        for i in 0..8 {
            let off = 8 + i * 2;
            shear[i] = i16::from_le_bytes([bytes[off], bytes[off + 1]]);
        }
        Some(Self {
            base_wind_q8: [
                i16::from_le_bytes([bytes[0], bytes[1]]),
                i16::from_le_bytes([bytes[2], bytes[3]]),
                i16::from_le_bytes([bytes[4], bytes[5]]),
            ],
            gust_amp_q8: u16::from_le_bytes([bytes[6], bytes[7]]),
            alt_shear_lut_q8: shear,
            realm_surface_mode: bytes[24],
            weather_rev_lo: bytes[25],
            gust_phase_q16: u16::from_le_bytes([bytes[26], bytes[27]]),
            thermal_updraft_q8: i16::from_le_bytes([bytes[28], bytes[29]]),
            ekman_veer_q8: i16::from_le_bytes([bytes[30], bytes[31]]),
        })
    }

    /// Pure integer non-FMA L2 wind query supporting signed `alt_m: i16` (caves/valleys `y < 0`
    /// clamp to the 0 m knot), 64-entry Q15 sine-LUT gusting, and local FD1 perturbation.
    #[inline]
    pub fn sample_wind_q8(&self, alt_m: i16, indoor_blocks_weather: bool, fd1_local_q8: [i16; 3]) -> [i16; 3] {
        if self.realm_surface_mode == 1 {
            return [0, 0, 0];
        }
        if indoor_blocks_weather {
            return [fd1_local_q8[0] >> 2, fd1_local_q8[1] >> 2, fd1_local_q8[2] >> 2];
        }
        let a = (alt_m as i32).clamp(0, 4_480);
        let k = (a / 640).min(6);
        let f = a - k * 640;
        let lut = &self.alt_shear_lut_q8;
        let (k0, k1) = (lut[k as usize] as i32, lut[k as usize + 1] as i32);
        let shear_q8 = k0 + (k1 - k0) * f / 640;
        let gust_sin_q15 = WIND_SIN_LUT_64_Q15[((self.gust_phase_q16 >> 10) & 63) as usize] as i32;
        let gust_q8 = ((self.gust_amp_q8 as i32) * gust_sin_q15) >> 15;
        let mut hx = ((self.base_wind_q8[0] as i32 * shear_q8) >> 8) + gust_q8;
        let mut hz = ((self.base_wind_q8[2] as i32 * shear_q8) >> 8) + (gust_q8 >> 1);
        // Veer angle in 1/65,536 turns: 92,160 = 360 degrees in Q8.
        let turn = (self.ekman_veer_q8 as i64 * a as i64 * 65_536 / (4_480 * 92_160)) as i32;
        if turn != 0 {
            let sin_q15 = |p: i32| {
                let i = ((p >> 10) & 63) as usize;
                let t = p & 1_023;
                (WIND_SIN_LUT_64_Q15[i] as i32 * (1_024 - t) + WIND_SIN_LUT_64_Q15[(i + 1) & 63] as i32 * t) >> 10
            };
            let (sn, cs) = (sin_q15(turn) as i64, sin_q15(turn + 16_384) as i64);
            let (x, z) = (hx as i64, hz as i64);
            hx = ((x * cs - z * sn) >> 15) as i32;
            hz = ((z * cs + x * sn) >> 15) as i32;
        }
        let wx = hx + (fd1_local_q8[0] as i32);
        let wy = (((self.base_wind_q8[1] as i32) * shear_q8) >> 8)
            + (self.thermal_updraft_q8 as i32)
            + (fd1_local_q8[1] as i32);
        let wz = hz + (fd1_local_q8[2] as i32);
        [
            wx.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            wy.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            wz.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        ]
    }
}

/// 64 B L5 transient Tier B <-> Tier A pose continuity handoff descriptor (0-pop TSR MVs).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TierBToAHandoff64 {
    pub actor_id: u64,
    pub prev_root_pos_rel: [f32; 3],
    pub prev_root_quat: [f32; 4],
    pub bmt_clip_id: u16,
    pub bmt_phase_q16: u16,
    pub skeleton_gen: u32,
    pub h9_morph_compact: u32,
    pub direction_and_flags: u32,
    pub _pad: [u32; 3],
}

/// Shared L2 2-bit categorical ShelterBitplane (0=Outside, 1=Inside, 2=MixedDoorway, 3=Invalid).
pub const SHELTER_OUTSIDE: u8 = 0;
pub const SHELTER_INSIDE: u8 = 1;
pub const SHELTER_MIXED_DOORWAY: u8 = 2;

#[inline]
pub fn shelter_bitplane_set(plane: &mut [u64], cell_idx: usize, cat: u8) {
    let bit_idx = cell_idx << 1;
    let w = bit_idx >> 6;
    let s = bit_idx & 63;
    plane[w] = (plane[w] & !(3u64 << s)) | (((cat as u64) & 3) << s);
}

#[inline]
pub fn shelter_bitplane_get(plane: &[u64], cell_idx: usize) -> u8 {
    let bit_idx = cell_idx << 1;
    ((plane[bit_idx >> 6] >> (bit_idx & 63)) & 3) as u8
}

/// Fast-path L4 shelter query: resolves Outside/Inside in 1 shift, OBB fallback ONLY on MixedDoorway.
#[inline]
pub fn shelter_needs_obb_fallback(plane: &[u64], cell_idx: usize) -> bool {
    shelter_bitplane_get(plane, cell_idx) == SHELTER_MIXED_DOORWAY
}

// Compile-time ABI layout proofs for W16
const _: () = assert!(size_of::<SpatialPageMeta16>() == 16);
const _: () = assert!(size_of::<SpatialAtlasSlice21Ml>() == 4096);
const _: () = assert!(size_of::<SpatialAtlasSlice21Da>() == 32768);
const _: () = assert!(size_of::<ActiveQuestRow40>() == 40);
const _: () = assert!(size_of::<SubjectQuestSub8>() == 8);
const _: () = assert!(size_of::<SragValidFilterMl>() == 1280);
const _: () = assert!(size_of::<SquadBitState4>() == 4);
const _: () = assert!(size_of::<MesoSliceLease16>() == 16);
const _: () = assert!(size_of::<ArmySupplyBridge16>() == 16);
const _: () = assert!(size_of::<SparseDnaDelta32>() == 32);
const _: () = assert!(size_of::<AppearanceSnapshot16>() == 16);
const _: () = assert!(size_of::<PortalAcousticCacheMl>() == 576);
const _: () = assert!(size_of::<PortalPath32>() == 4);
const _: () = assert!(size_of::<Bs3PortalLink24>() == 24);
const _: () = assert!(size_of::<PortalAcousticCacheV2>() == 2256);
const _: () = assert!(align_of::<PortalAcousticCacheV2>() == 16);
const _: () = assert!(size_of::<ActorId64>() == 8);
const _: () = assert!(size_of::<SwarmClusterProxy16>() == 16);
const _: () = assert!(size_of::<SwarmClusterProxy24>() == 24);
const _: () = assert!(align_of::<SwarmClusterProxy24>() == 8);
const _: () = assert!(offset_of!(SwarmClusterProxy24, goal_poly_and_vel) == 20);
const _: () = assert!(size_of::<Bs1HarvestEscrow8>() == 8);
const _: () = assert!(size_of::<Bs1HarvestEscrow12>() == 12);
const _: () = assert!(align_of::<Bs1HarvestEscrow12>() == 4);
const _: () = assert!(size_of::<SimWindProfile32>() == 32);
const _: () = assert!(align_of::<SimWindProfile32>() == 16);
const _: () = assert!(offset_of!(SimWindProfile32, base_wind_q8) == 0);
const _: () = assert!(offset_of!(SimWindProfile32, gust_amp_q8) == 6);
const _: () = assert!(offset_of!(SimWindProfile32, alt_shear_lut_q8) == 8);
const _: () = assert!(offset_of!(SimWindProfile32, realm_surface_mode) == 24);
const _: () = assert!(offset_of!(SimWindProfile32, weather_rev_lo) == 25);
const _: () = assert!(offset_of!(SimWindProfile32, gust_phase_q16) == 26);
const _: () = assert!(offset_of!(SimWindProfile32, thermal_updraft_q8) == 28);
const _: () = assert!(offset_of!(SimWindProfile32, ekman_veer_q8) == 30);
const _: () = assert!(size_of::<TierBToAHandoff64>() == 64);

pub const PVS_OCCLUDED: u8 = 0;
pub const PVS_OPEN: u8 = 1;
pub const PVS_DYNAMIC_PORTAL: u8 = 2;
/// Cooked pair value only. Every guard below returns `PVS_DYNAMIC_PORTAL`; both take the ray fallback.
pub const PVS_UNKNOWN_VISIBLE: u8 = 3;
pub const CELL_PVS_UNKNOWN_INDEX: usize = usize::MAX;

/// Floor-stratified CellPvs2Bit (`mode=0`: 16×16 outdoor; `mode=1`: 8×8×4 multi-floor).
/// Explicitly guards `floor >= 4` / OOB coords returning `CELL_PVS_UNKNOWN_INDEX`, so floor 4
/// never aliases floor 0 (`4 & 3 == 0`) in buildings of five or more storeys.
#[inline]
pub fn cell_pvs_index(mode: u8, floor: usize, cx: usize, cz: usize) -> usize {
    if mode == 1 {
        if floor >= 4 || cx >= 8 || cz >= 8 {
            return CELL_PVS_UNKNOWN_INDEX;
        }
        (floor << 6) | (cz << 3) | cx
    } else if mode == 0 {
        if cx >= 16 || cz >= 16 {
            return CELL_PVS_UNKNOWN_INDEX;
        }
        (cz << 4) | cx
    } else {
        CELL_PVS_UNKNOWN_INDEX
    }
}

/// `CellPvs2Bit` query. Returns `PVS_DYNAMIC_PORTAL` (2, take the ray fallback) when either cell
/// index is outside `0..256` (for example `CELL_PVS_UNKNOWN_INDEX` from `floor >= 4`), never aliasing.
#[inline]
pub fn cell_pvs_get(pvs_bits: &[u64; 2048], src_cell: usize, dst_cell: usize) -> u8 {
    if src_cell >= 256 || dst_cell >= 256 {
        return PVS_DYNAMIC_PORTAL;
    }
    let bit_idx = (src_cell << 9) | (dst_cell << 1);
    ((pvs_bits[bit_idx >> 6] >> (bit_idx & 63)) & 3) as u8
}

#[inline]
pub fn cell_pvs_set(pvs_bits: &mut [u64; 2048], src_cell: usize, dst_cell: usize, val: u8) {
    if src_cell >= 256 || dst_cell >= 256 {
        return;
    }
    let bit_idx = (src_cell << 9) | (dst_cell << 1);
    let w = bit_idx >> 6;
    let s = bit_idx & 63;
    pvs_bits[w] = (pvs_bits[w] & !(3u64 << s)) | (((val as u64) & 3) << s);
}

/// Conservative high-level multi-floor PVS query guarding `floor >= 4`, cross-sector, and intra-cell `src == dst`.
#[inline]
pub fn cell_pvs_query_mode1_safe(
    pvs_bits: &[u64; 2048],
    src_floor: usize,
    src_cx: usize,
    src_cz: usize,
    dst_floor: usize,
    dst_cx: usize,
    dst_cz: usize,
    same_sector: bool,
) -> u8 {
    if !same_sector {
        return PVS_DYNAMIC_PORTAL;
    }
    let src_idx = cell_pvs_index(1, src_floor, src_cx, src_cz);
    let dst_idx = cell_pvs_index(1, dst_floor, dst_cx, dst_cz);
    if src_idx == CELL_PVS_UNKNOWN_INDEX
        || dst_idx == CELL_PVS_UNKNOWN_INDEX
        || src_idx == dst_idx
    {
        return PVS_DYNAMIC_PORTAL;
    }
    cell_pvs_get(pvs_bits, src_idx, dst_idx)
}

// --- W16 Seam B: Multi-Floor Polygon Graph & D*-Lite Dirty-Cone Flow Repair ---

const FLOW_POLYS: usize = 256;
const FLOW_MAX_DEG: usize = 5;
const FLOW_INF: u16 = u16::MAX;
const FLOW_NONE: u16 = 0xFFFF;

#[derive(Clone)]
struct NavPolyGraph {
    deg: [u8; FLOW_POLYS],
    nbr: [[u16; FLOW_MAX_DEG]; FLOW_POLYS],
    cost: [[u16; FLOW_MAX_DEG]; FLOW_POLYS],
}

impl NavPolyGraph {
    fn build_two_floor_city() -> Self {
        let mut g = Self {
            deg: [0; FLOW_POLYS],
            nbr: [[FLOW_NONE; FLOW_MAX_DEG]; FLOW_POLYS],
            cost: [[0; FLOW_MAX_DEG]; FLOW_POLYS],
        };
        let mut add_edge = |u: usize, v: usize, c: u16| {
            let du = g.deg[u] as usize;
            if du < FLOW_MAX_DEG {
                g.nbr[u][du] = v as u16;
                g.cost[u][du] = c;
                g.deg[u] += 1;
            }
        };
        // 2 floors × 16 × 8 grid = 256 polygons
        for floor in 0..2usize {
            let base = floor * 128;
            for y in 0..8usize {
                for x in 0..16usize {
                    let u = base + y * 16 + x;
                    let c_h = 10 + (((x * 3 + y * 5 + floor * 7) & 7) as u16);
                    let c_v = 11 + (((x * 7 + y * 3 + floor * 5) & 7) as u16);
                    if x > 0 {
                        add_edge(u, u - 1, c_h);
                    }
                    if x + 1 < 16 {
                        add_edge(u, u + 1, c_h);
                    }
                    if y > 0 {
                        add_edge(u, u - 16, c_v);
                    }
                    if y + 1 < 8 {
                        add_edge(u, u + 16, c_v);
                    }
                }
            }
        }
        // 4 spiral stair portals connecting Floor 0 <-> Floor 1
        for &(x, y) in &[(2usize, 2usize), (13, 2), (2, 6), (13, 6)] {
            let u0 = y * 16 + x;
            let u1 = 128 + y * 16 + x;
            add_edge(u0, u1, 24);
            add_edge(u1, u0, 24);
        }
        // Make symmetric edge weights exact (max of both directions)
        for u in 0..FLOW_POLYS {
            for i in 0..g.deg[u] as usize {
                let v = g.nbr[u][i] as usize;
                for j in 0..g.deg[v] as usize {
                    if g.nbr[v][j] as usize == u {
                        let sym = g.cost[u][i].max(g.cost[v][j]);
                        g.cost[u][i] = sym;
                        g.cost[v][j] = sym;
                    }
                }
            }
        }
        g
    }
}

/// Bound on the pushes of one run: one seed per dirty polygon (repair only), one per directed edge and the goal.
/// The two-floor city has 936 directed edges, so 256 + 936 + 1 = 1,193 of these 1,281 keys. `push` checks.
const FLOW_HEAP_CAP: usize = FLOW_POLYS * FLOW_MAX_DEG + 1;

/// Fixed-capacity stack min-heap for Dijkstra and the flow repair, no heap allocation.
struct StackMinHeap {
    keys: [u32; FLOW_HEAP_CAP], // packed (cost:16 << 16) | poly:16
    len: usize,
}

impl StackMinHeap {
    #[inline]
    fn new() -> Self {
        Self {
            keys: [0; FLOW_HEAP_CAP],
            len: 0,
        }
    }

    #[inline]
    fn clear(&mut self) {
        self.len = 0;
    }

    #[inline]
    fn push(&mut self, cost: u16, poly: u16) {
        assert!(self.len < self.keys.len(), "flow heap overflow");
        let mut i = self.len;
        let k = ((cost as u32) << 16) | (poly as u32);
        self.keys[i] = k;
        self.len += 1;
        while i > 0 {
            let p = (i - 1) >> 1;
            if self.keys[p] <= self.keys[i] {
                break;
            }
            self.keys.swap(p, i);
            i = p;
        }
    }

    #[inline]
    fn pop(&mut self) -> Option<(u16, u16)> {
        if self.len == 0 {
            return None;
        }
        let top = self.keys[0];
        self.len -= 1;
        if self.len > 0 {
            self.keys[0] = self.keys[self.len];
            let mut i = 0usize;
            loop {
                let l = (i << 1) + 1;
                if l >= self.len {
                    break;
                }
                let r = l + 1;
                let mut sm = l;
                if r < self.len && self.keys[r] < self.keys[l] {
                    sm = r;
                }
                if self.keys[i] <= self.keys[sm] {
                    break;
                }
                self.keys.swap(i, sm);
                i = sm;
            }
        }
        Some(((top >> 16) as u16, (top & 0xFFFF) as u16))
    }
}

/// Full reverse-Dijkstra oracle from `goal` (also used as baseline).
fn full_reverse_dijkstra(
    g: &NavPolyGraph,
    goal: usize,
    blocked: &[bool; FLOW_POLYS],
    dist: &mut [u16; FLOW_POLYS],
    next_edge: &mut [u16; FLOW_POLYS],
    heap: &mut StackMinHeap,
) -> u64 {
    dist.fill(FLOW_INF);
    next_edge.fill(FLOW_NONE);
    heap.clear();
    let mut work = 0u64;
    if !blocked[goal] {
        dist[goal] = 0;
        next_edge[goal] = goal as u16;
        heap.push(0, goal as u16);
    }
    while let Some((d, u16_id)) = heap.pop() {
        let u = u16_id as usize;
        if d > dist[u] {
            continue;
        }
        work += 1;
        let du = g.deg[u] as usize;
        for i in 0..du {
            let v = g.nbr[u][i] as usize;
            if blocked[v] {
                continue;
            }
            work += 1;
            let cand = d.saturating_add(g.cost[u][i]);
            if cand < dist[v] || (cand == dist[v] && u16_id < next_edge[v]) {
                dist[v] = cand;
                next_edge[v] = u16_id;
                heap.push(cand, v as u16);
            }
        }
    }
    work
}

/// Local flow repair after the polygons in `changed` were blocked or reopened. No heap allocation. The
/// result equals `full_reverse_dijkstra` on the new `blocked` state, distances and next edges.
/// Returns `(work_ops, unblocked_relaxed_polys)`.
fn dstar_lite_dirty_cone_repair(
    g: &NavPolyGraph,
    goal: usize,
    changed: &[usize],
    blocked: &[bool; FLOW_POLYS],
    dist: &mut [u16; FLOW_POLYS],
    next_edge: &mut [u16; FLOW_POLYS],
    heap: &mut StackMinHeap,
) -> (u64, u32) {
    let mut is_dirty = [false; FLOW_POLYS];
    let mut dirty_list = [0u16; FLOW_POLYS];
    let mut dirty_len = 0usize;
    let mut q_head = 0usize;
    let mut work = 0u64;
    let mut unblocked_relaxed = 0u32;

    for &c in changed {
        if !is_dirty[c] {
            is_dirty[c] = true;
            dirty_list[dirty_len] = c as u16;
            dirty_len += 1;
        }
    }

    // Reverse BFS along current parent pointers to find exact downstream dirty cone
    while q_head < dirty_len {
        let x = dirty_list[q_head] as usize;
        q_head += 1;
        work += 1;
        let dx = g.deg[x] as usize;
        for i in 0..dx {
            let v = g.nbr[x][i] as usize;
            if !is_dirty[v] && next_edge[v] == x as u16 {
                is_dirty[v] = true;
                dirty_list[dirty_len] = v as u16;
                dirty_len += 1;
            }
        }
    }

    // Reset dirty cone nodes
    for idx in 0..dirty_len {
        let u = dirty_list[idx] as usize;
        dist[u] = FLOW_INF;
        next_edge[u] = FLOW_NONE;
    }

    // Seed dirty cone boundary from intact non-dirty neighbors
    heap.clear();
    for idx in 0..dirty_len {
        let u = dirty_list[idx] as usize;
        if blocked[u] {
            continue;
        }
        let du = g.deg[u] as usize;
        let mut best_d = FLOW_INF;
        let mut best_n = FLOW_NONE;
        for i in 0..du {
            let v = g.nbr[u][i] as usize;
            if blocked[v] || is_dirty[v] || dist[v] == FLOW_INF {
                continue;
            }
            work += 1;
            let cand = dist[v].saturating_add(g.cost[u][i]);
            if cand < best_d || (cand == best_d && (v as u16) < best_n) {
                best_d = cand;
                best_n = v as u16;
            }
        }
        if best_d != FLOW_INF {
            dist[u] = best_d;
            next_edge[u] = best_n;
            heap.push(best_d, u as u16);
        }
    }

    if is_dirty[goal] && !blocked[goal] {
        dist[goal] = 0;
        next_edge[goal] = goal as u16;
        heap.push(0, goal as u16);
    }

    // Relax outward from every improved node (cuts and reopenings)
    while let Some((d, u16_id)) = heap.pop() {
        let u = u16_id as usize;
        if d > dist[u] {
            continue;
        }
        work += 1;
        unblocked_relaxed += 1;
        let du = g.deg[u] as usize;
        for i in 0..du {
            let v = g.nbr[u][i] as usize;
            if blocked[v] {
                continue;
            }
            work += 1;
            let cand = d.saturating_add(g.cost[u][i]);
            if cand < dist[v] || (cand == dist[v] && u16_id < next_edge[v]) {
                dist[v] = cand;
                next_edge[v] = u16_id;
                heap.push(cand, v as u16);
            }
        }
    }
    (work, unblocked_relaxed)
}

// --- W16 Seam D: Unified Q16.16 Lanchester-Supply Kernel ---

fn army_alive(bridge: &ArmySupplyBridge16, squads: &[SquadBitState4]) -> u32 {
    (0..squads.len())
        .filter(|s| (bridge.active_squad_mask >> s) & 1 == 1)
        .map(|s| squads[s].alive_mask.count_ones())
        .sum()
}

/// Supply, ammunition and starvation of one side. Returns its volley in Q16 soldiers, taken from
/// the pre-battle count.
fn army_supply_step(bridge: &mut ArmySupplyBridge16, alive: u32) -> u32 {
    if bridge.supply_days_q8 > 0 {
        bridge.supply_days_q8 = bridge.supply_days_q8.saturating_sub(2);
        bridge.ammo_q8 = (bridge.ammo_q8 + 8).min(256);
    } else {
        bridge.morale_q15 = (bridge.morale_q15 - 420).max(0);
        bridge.ammo_q8 = bridge.ammo_q8.saturating_sub(24);
    }
    (alive * (bridge.ammo_q8 as u32).clamp(32, 256)) << 8
}

/// Applies `floor(enemy_volley * coeff + carry)` casualties in squad order, lowest lane first.
fn army_loss_step(
    bridge: &mut ArmySupplyBridge16,
    squads: &mut [SquadBitState4],
    alive: u32,
    enemy_volley_q16: u32,
    coeffs: AttritionCoeffs,
) -> u32 {
    let starving = (bridge.supply_days_q8 == 0) as u32;
    let coeff_q16 = (coeffs.aimed_q16 as u64 + ((coeffs.area_q16 as u64 * alive as u64) >> 9)) << starving;
    let loss_q16 = ((enemy_volley_q16 as u64 * coeff_q16) >> 16) + bridge.loss_carry_q16 as u64;
    let kills = (loss_q16 >> 16).min(alive as u64) as u32;
    bridge.loss_carry_q16 = if kills == alive { 0 } else { (loss_q16 & 0xFFFF) as u16 };
    let mut left = kills;
    let mut mask = bridge.active_squad_mask;
    while mask != 0 && left > 0 {
        let s = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let sq = &mut squads[s];
        while left > 0 && sq.alive_mask != 0 {
            let bit = sq.alive_mask & sq.alive_mask.wrapping_neg();
            sq.alive_mask &= !bit;
            sq.tier1_promoted_mask &= !bit;
            left -= 1;
        }
        if sq.alive_mask == 0 {
            bridge.active_squad_mask &= !(1 << s);
        }
    }
    bridge.pending_tombstones += kills as u16;
    bridge.morale_q15 = (bridge.morale_q15 as i32 - 180 * kills as i32).max(0) as i16;
    kills
}

/// One attrition step between two armies, shared by GP2 and BT1. Both sides read the same
/// pre-battle counts. Returns `(casualties of a, casualties of b)`, or `None` with nothing changed
/// unless `caller` owns both cohorts and each binds at most 32 squads.
pub fn lanchester_supply_step_q16(
    a: (&mut ArmySupplyBridge16, &mut [SquadBitState4], AttritionCoeffs),
    b: (&mut ArmySupplyBridge16, &mut [SquadBitState4], AttritionCoeffs),
    caller: ArmyOwner,
) -> Option<(u32, u32)> {
    if a.0.owner() != caller || b.0.owner() != caller || a.1.len().max(b.1.len()) > COHORT_MAX_SQUADS {
        return None;
    }
    let (na, nb) = (army_alive(a.0, a.1), army_alive(b.0, b.1));
    let va = army_supply_step(a.0, na);
    let vb = army_supply_step(b.0, nb);
    // Each side carries the coefficients of its own weapons against the other side.
    Some((army_loss_step(a.0, a.1, na, vb, b.2), army_loss_step(b.0, b.1, nb, va, a.2)))
}

/// Removes one soldier from a lease table by splitting its row. Returns false when an interior
/// split needs a row and the table is full.
fn lease_remove_by_split(rows: &mut Vec<MesoSliceLease16>, id: u32, cap: usize) -> bool {
    let Some(i) = rows.iter().position(|l| id >= l.first_id && id < l.first_id + l.count) else {
        return true;
    };
    let l = rows[i];
    let left = id - l.first_id;
    let right = l.count - left - 1;
    if left > 0 && right > 0 {
        if rows.len() == cap {
            return false;
        }
        rows[i].count = left;
        rows.insert(i + 1, MesoSliceLease16 { first_id: id + 1, count: right, owner_key: l.owner_key });
    } else if left + right == 0 {
        rows.remove(i);
    } else {
        rows[i] = MesoSliceLease16 { first_id: if left > 0 { l.first_id } else { id + 1 }, count: left + right, ..l };
    }
    true
}

// --- W16 Seam F: 3-Hop .icell Portal Acoustic Matrix ---

/// Slot 0 = least loss (ties: shorter), slot 1 = shortest path strictly shorter than slot 0, else NONE.
fn pareto2_insert(pair: &mut [PortalPath32; 2], candidate: PortalPath32) {
    let key = |p: PortalPath32| (p.loss_db_q1, p.dist_q2, p.hops_and_flags & 3, p.hops_and_flags >> 4);
    let [a, b] = *pair;
    let old_near = if b.is_valid() { b } else { a };
    let low = if key(candidate) < key(a) { candidate } else { a };
    let near = if (candidate.dist_q2, key(candidate)) < (old_near.dist_q2, key(old_near)) {
        candidate
    } else { old_near };
    *pair = [low, if near.dist_q2 < low.dist_q2 { near } else { PortalPath32::NONE }];
}

/// 16-room interior portal graph with aperture-dependent acoustic attenuation.
#[derive(Clone)]
struct RoomPortalGraph16 {
    deg: [u8; 16],
    nbr: [[u8; 4]; 16],
    dist_dm: [[u8; 4]; 16],
    loss_q1: [[u8; 4]; 16],
}

impl RoomPortalGraph16 {
    fn build_tavern_icell() -> Self {
        let mut g = Self {
            deg: [0; 16],
            nbr: [[0; 4]; 16],
            dist_dm: [[0; 4]; 16],
            loss_q1: [[0; 4]; 16],
        };
        let mut connect = |a: usize, b: usize, d: u8, l: u8| {
            let da = g.deg[a] as usize;
            let db = g.deg[b] as usize;
            if da < 4 && db < 4 {
                g.nbr[a][da] = b as u8;
                g.dist_dm[a][da] = d;
                g.loss_q1[a][da] = l;
                g.deg[a] += 1;
                g.nbr[b][db] = a as u8;
                g.dist_dm[b][db] = d;
                g.loss_q1[b][db] = l;
                g.deg[b] += 1;
            }
        };
        // 4x4 room grid with varying door apertures
        for r in 0..4usize {
            for c in 0..4usize {
                let u = r * 4 + c;
                if c + 1 < 4 {
                    connect(u, u + 1, 22 + ((u as u8 * 3) & 7), 4 + ((u as u8 * 5) & 7));
                }
                if r + 1 < 4 {
                    connect(u, u + 4, 26 + ((u as u8 * 5) & 7), 6 + ((u as u8 * 3) & 7));
                }
            }
        }
        g
    }

    /// 3-hop minimum-loss portal propagation between `src` and `dst` (legacy single-entry helper for unit test).
    #[cfg(test)]
    fn query_3hop(&self, src: usize, dst: usize) -> (u16, u64) {
        if src >= 16 || dst >= 16 { return (u16::MAX, 0); }
        if src == dst {
            return (1u16, 1); // dist=0, loss=0, open_direct=1
        }
        let mut best_loss = [255u8; 16];
        let mut best_dist = [255u8; 16];
        best_loss[src] = 0;
        best_dist[src] = 0;
        let mut frontier_mask = 1u16 << src;
        let mut work = 0u64;

        for _hop in 0..3 {
            let prev_loss = best_loss;
            let prev_dist = best_dist;
            let mut next_mask = 0u16;
            let mut fm = frontier_mask;
            while fm != 0 {
                let u = fm.trailing_zeros() as usize;
                fm &= fm - 1;
                let du = self.deg[u] as usize;
                for ei in 0..du {
                    work += 1;
                    let v = self.nbr[u][ei] as usize;
                    let nl = prev_loss[u].saturating_add(self.loss_q1[u][ei]).min(127);
                    let nd = prev_dist[u].saturating_add(self.dist_dm[u][ei]);
                    if nl < best_loss[v] || (nl == best_loss[v] && nd < best_dist[v]) {
                        best_loss[v] = nl;
                        best_dist[v] = nd;
                        next_mask |= 1u16 << v;
                    }
                }
            }
            frontier_mask = next_mask;
            if frontier_mask == 0 {
                break;
            }
        }
        let direct = {
            let mut is_dir = 0u16;
            for ei in 0..self.deg[src] as usize {
                if self.nbr[src][ei] as usize == dst && self.loss_q1[src][ei] <= 6 {
                    is_dir = 1;
                    break;
                }
            }
            is_dir
        };
        let packed =
            ((best_dist[dst] as u16) << 8) | (((best_loss[dst] as u16) & 0x7F) << 1) | direct;
        (packed, work)
    }

    #[cfg(test)]
    fn rebuild_cache(&self, icell_id: u32, rev: u32, cache: &mut PortalAcousticCacheMl) {
        cache.icell_id = icell_id;
        cache.sound_portal_rev = rev;
        for s in 0..16 {
            for d in 0..16 {
                let (packed, _) = self.query_3hop(s, d);
                cache.room_pair_entry[s][d] = packed;
            }
        }
    }

    /// One pair of `pareto_row`: slot 0 is the least loss, slot 1 the shortest path if it is strictly
    /// shorter than slot 0. Paths end at 63.5 m.
    fn query_3hop_pareto(&self, src: usize, dst: usize) -> ([PortalPath32; 2], u64) {
        if dst >= 16 { return ([PortalPath32::NONE; 2], 0); }
        let (row, work) = self.pareto_row(src);
        (row[dst], work)
    }

    /// Local index in room `v` of the door that leads back to room `u` through edge `ei`.
    fn exit_portal(&self, u: usize, ei: usize) -> u8 {
        let v = self.nbr[u][ei] as usize;
        let nth = self.nbr[u][..ei].iter().filter(|&&n| n as usize == v).count();
        (0..self.deg[v] as usize).filter(|&j| self.nbr[v][j] as usize == u).nth(nth).unwrap_or(0) as u8
    }

    /// Keep terminal extrema only. An intermediate third path can be the
    /// sole survivor when its extension must fit both 254 limits. Visit
    /// at most 4 + 16 + 64 directed edges per source, independent of cycles.
    fn pareto_row(&self, src: usize) -> ([[PortalPath32; 2]; 16], u64) {
        let mut row = [[PortalPath32::NONE; 2]; 16];
        if src >= 16 { return (row, 0); }
        row[src][0] = PortalPath32 { dist_q2: 0, loss_db_q1: 0, hops_and_flags: 8 | 4, path_id: 0 };
        let mut work = 0;
        let mut extend = |u: usize, ei: usize, hop: u8, d: u16, loss: u16| {
            work += 1;
            let v = self.nbr[u][ei] as usize;
            let d = d + (u16::from(self.dist_dm[u][ei]) * 2 + 4) / 5;
            let loss = loss + u16::from(self.loss_q1[u][ei]);
            // A round trip to src cannot help either terminal extremum:
            // costs are nonnegative and fewer hops win equal-cost ties.
            if v == src || d >= 255 || loss >= 255 { return None; }
            let direct = u8::from(hop == 1 && loss <= 6) << 2;
            let p = PortalPath32 {
                dist_q2: d as u8,
                loss_db_q1: loss as u8,
                hops_and_flags: hop | direct | 8 | self.exit_portal(u, ei) << 4,
                path_id: 0,
            };
            pareto2_insert(&mut row[v], p);
            Some((v, d, loss))
        };
        for a in 0..self.deg[src] as usize {
            let Some((u, d, l)) = extend(src, a, 1, 0, 0) else { continue; };
            for b in 0..self.deg[u] as usize {
                let Some((v, d, l)) = extend(u, b, 2, d, l) else { continue; };
                for c in 0..self.deg[v] as usize { extend(v, c, 3, d, l); }
            }
        }
        for (dst, pair) in row.iter_mut().enumerate() {
            for (slot, p) in pair.iter_mut().enumerate().filter(|(_, p)| p.is_valid()) {
                p.path_id = dst as u8 | (slot as u8) << 7;
            }
        }
        (row, work)
    }

    fn rebuild_cache_v2(&self, icell_id: u32, rev: u32, cache: &mut PortalAcousticCacheV2) {
        cache.icell_id = icell_id;
        cache.sound_portal_rev = rev;
        for s in 0..16 {
            cache.pairs[s] = self.pareto_row(s).0;
        }
    }
}

/// Seam D work of one tick: 64 casualties, then one battle step against a supplied twin army.
fn seam_d_step(
    casual_ids: &[u32; 64],
    squads: &mut [SquadBitState4; 32],
    coeffs: AttritionCoeffs,
    army: &impl Fn(u8, u16) -> ArmySupplyBridge16,
) -> u64 {
    for &cid in casual_ids {
        let off = (cid - 1000) as usize;
        squads[off >> 4].alive_mask &= !(1u16 << (off & 15));
    }
    let (mut a, mut b, mut foe) = (army(1, 0), army(1, 512), *squads);
    let hit = lanchester_supply_step_q16((&mut a, squads, coeffs), (&mut b, &mut foe, coeffs), ArmyOwner::LiveBt1);
    let (ka, kb) = hit.expect("BT1 owns both");
    let h = mix_u64((ka as u64) << 32 | kb as u64, (a.loss_carry_q16 as u64) << 16 | b.loss_carry_q16 as u64);
    mix_u64(h, (army_alive(&a, squads) as u64) << 32 | army_alive(&b, &foe) as u64)
}

pub fn bench_w16_seams() -> KernelReport {
    let mut rng = SplitMix64::new(0x5A99_1616_0001_0016);

    // Seam A setup: 64 actors across 24 pages × 16 subcells
    let mut actor_page = [0u8; 64];
    let mut actor_sub = [0u8; 64];
    let mut actor_chan = [0u8; 64];
    for a in 0..64 {
        actor_page[a] = (rng.next_u32() % 24) as u8;
        actor_sub[a] = (rng.next_u32() & 15) as u8;
        actor_chan[a] = (rng.next_u32() & 7) as u8;
    }
    let mut queries = [(0usize, 0usize); 16];
    for q in &mut queries {
        *q = ((rng.next_u32() % 24) as usize, (rng.next_u32() & 15) as usize);
    }

    // Base: one bit grid of actors and one of channels, the same facts as the atlas in plain arrays.
    let mut base_grid = vec![0u64; 24 * 16];
    let mut base_channels = [[0u64; 6]; 8];

    let mut atlas_ml = Box::new(SpatialAtlasSlice21Ml {
        actor_subcell_masks: [[0; 16]; 24],
        channel_l0_4m: [[0; 6]; 8],
        channel_l1_16m: [0; 8],
        page_meta: [SpatialPageMeta16::default(); 24],
        slot_remap: [0; 64],
        header_and_guards: [0; 20],
    });

    // Seam B setup: two floors, 256 polygons, one cut in the middle of a corridor.
    let nav_graph = NavPolyGraph::build_two_floor_city();
    let goal_poly = 0usize;
    let cuts = [52usize, 53usize];
    let base_blocked = [false; FLOW_POLYS];
    let mut base_dist = [0u16; FLOW_POLYS];
    let mut base_next = [0u16; FLOW_POLYS];
    let mut init_heap = StackMinHeap::new();
    full_reverse_dijkstra(
        &nav_graph,
        goal_poly,
        &base_blocked,
        &mut base_dist,
        &mut base_next,
        &mut init_heap,
    );
    let mut cut_blocked = base_blocked;
    for &c in &cuts {
        cut_blocked[c] = true;
    }
    let mut oracle_dist = [0u16; FLOW_POLYS];
    let mut oracle_next = [0u16; FLOW_POLYS];
    full_reverse_dijkstra(
        &nav_graph,
        goal_poly,
        &cut_blocked,
        &mut oracle_dist,
        &mut oracle_next,
        &mut init_heap,
    );

    // Pre-allocated flow scratch buffers
    let mut naive_dist = [0u16; FLOW_POLYS];
    let mut naive_next = [0u16; FLOW_POLYS];
    let mut v2_dist = base_dist;
    let mut v2_next = base_next;
    let mut flow_heap = StackMinHeap::new();

    // Seam C setup: 512 quests + SubjectQuestSub8 CSR + 2,048 RAG episodes
    let mut quests = vec![ActiveQuestRow40::default(); 512];
    let mut csr_head = [SubjectQuestSub8::NONE; 128];
    let mut csr_nodes = vec![SubjectQuestSub8::default(); 512];
    let mut csr_len = 0usize;
    for q in 0..512usize {
        let subj = (rng.next_u32() % 2048) + 1;
        let polity = if q % 7 == 0 {
            POLITY_ID_ABSENT
        } else {
            (32_768 + (q as u16 * 57) % 32_760) as u16 // high persistent NonMaxU16 PolityIds!
        };
        quests[q] = ActiveQuestRow40 {
            quest_id: q as u32 + 1,
            issuer_npc_id: subj,
            root_fact_slot: (q % 512) as u32,
            district_id: (q % 64) as u32,
            polity_and_pin: ActiveQuestRow40::pack_polity_and_pin(polity, (q & 4095) as u16, 1),
            stage_mask: 1,
            trigger_count: 0,
            flags: 0,
            deadline_sec: 86_400,
        };
        let bkt = (subj as usize) & 127;
        let idx = csr_len;
        csr_nodes[idx] = SubjectQuestSub8::new(subj, 0, q as u16, csr_head[bkt]);
        csr_head[bkt] = idx as u16;
        csr_len += 1;
    }
    let mut by_subject: Vec<(u32, u16)> = (0..512).map(|q| (quests[q].issuer_npc_id, q as u16)).collect();
    by_subject.sort_unstable();
    let mut event_subjects = [0u32; 64];
    for i in 0..64 {
        event_subjects[i] = if i % 2 == 0 {
            quests[(i * 19) & 511].issuer_npc_id
        } else {
            5000 + i as u32
        };
    }

    // RAG episodes & SO1 retractions + pre-allocated 320 B cold episode records (40 x u64)
    let mut ep_scores = vec![0u16; 2048];
    let mut ep_roots = vec![0u16; 2048];
    let mut ep_retracted = vec![false; 2048];
    let mut cold_ep_records = vec![[0u64; 40]; 2048]; // 320 B cold record per episode
    let mut srag_filter = SragValidFilterMl::new_all_valid();
    for slot in 0..2048usize {
        ep_scores[slot] = (rng.next_u32() & 0x3FFF) as u16;
        ep_roots[slot] = (slot % 512) as u16;
        for k in 0..40 {
            cold_ep_records[slot][k] = ((slot as u64) << 16) ^ (k as u64 * 0x9E37_79B9);
        }
    }
    // Retract 384 root facts (~75% scandal retraction wave, matching D37:322 top-32 scandal scenario!)
    for r in 0..512usize {
        if (r & 3) != 0 {
            srag_filter.retract_root_fact(r, &ep_roots);
            for slot in 0..2048usize {
                if ep_roots[slot] as usize == r {
                    ep_retracted[slot] = true;
                }
            }
        }
    }

    // Seam D setup: 32 squads (512 soldiers), 4 MesoSliceLease16, 64 scattered casualties
    let mut casual_ids = [0u32; 64];
    for i in 0..64 {
        // Non-contiguous interior soldier offsets inside lease [1000..1512)
        casual_ids[i] = 1000 + ((i as u32 * 7 + 3) % 512);
    }

    // Seam E setup: 64 NPCs, 15 wardrobe slots, 4 dirty NPCs this tick
    let mut dna_base = [0i16; 64];
    for i in 0..64 {
        dna_base[i] = ((i as i16) * 11) - 300;
    }
    let mut full_dna_256 = vec![[0u8; 256]; 64];
    let mut sparse_dna_32 = vec![SparseDnaDelta32::default(); 64];
    let mut wardrobes = vec![[0u16; 15]; 64];
    let mut dirty_npcs = [false; 64];
    for n in 0..64 {
        let mut sd = SparseDnaDelta32 {
            base_template_id: (n & 7) as u16,
            swatch_palette_idx: (n * 13) as u16,
            h9_morph_compact: 0x0012_0000 | (n as u32),
            sparse_sculpts: [0u16; 12],
        };
        let mut expanded = dna_base;
        for k in 0..8usize {
            let lane = ((n + k * 7) & 63) as u8;
            let delta = ((k as i16) * 37 - 120).clamp(-512, 511);
            sd.sparse_sculpts[k] = SparseDnaDelta32::pack_lane_delta(lane, delta);
            expanded[lane as usize] = expanded[lane as usize].saturating_add(delta);
        }
        for (i, &val) in expanded.iter().enumerate() {
            let b = val.to_le_bytes();
            full_dna_256[n][i * 2] = b[0];
            full_dna_256[n][i * 2 + 1] = b[1];
        }
        sparse_dna_32[n] = sd;
        for w in 0..15 {
            wardrobes[n][w] = ((n * 17 + w * 29 + 5) & 0xFF) as u16;
        }
        if n % 16 == 0 {
            dirty_npcs[n] = true; // 4 dirty NPCs out of 64
        }
    }
    let mut full_dna_journal = vec![[0u8; 256]; 64];
    let mut sparse_dna_journal = vec![SparseDnaDelta32::default(); 64];
    let mut cached_snaps = vec![AppearanceSnapshot16::default(); 64];
    // Pre-populate cached snapshots for clean NPCs
    for n in 0..64 {
        let mut arm = [0u8; 4];
        let mut cov = 0u32;
        for w in 0..15 {
            let v = wardrobes[n][w] as u32;
            arm[w & 3] = arm[w & 3].wrapping_add((v & 0x1F) as u8);
            cov ^= v.rotate_left((w as u32) & 15);
        }
        cached_snaps[n] = AppearanceSnapshot16 {
            body_revision: 1,
            coverage_and_style: cov,
            armor_rating_q8: arm,
            disguise_and_scent: (wardrobes[n][0] & 0xFF) | ((wardrobes[n][1] & 0x1F) << 8),
            stature_and_flags: 128,
        };
    }

    // Seam F setup: 16-room tavern portal graph + Top-2 Pareto PortalAcousticCacheV2 (128 sound queries)
    let portal_graph = RoomPortalGraph16::build_tavern_icell();
    let mut acoustic_cache = PortalAcousticCacheV2::zeroed();
    portal_graph.rebuild_cache_v2(77, 1, &mut acoustic_cache);
    let mut sound_pairs = [(0usize, 0usize); 128];
    for i in 0..128 {
        sound_pairs[i] = ((i * 5) & 15, (i * 11 + 3) & 15);
    }

    // Verify exact invariants before timing
    let mut naive_work = 0u64;
    let mut v2_work = 0u64;

    // 1) D*-Lite parity check (verifies genuine downstream relaxation, not a dead-end corner!)
    let (dstar_w, dstar_relaxed) = dstar_lite_dirty_cone_repair(
        &nav_graph,
        0,
        &cuts,
        &cut_blocked,
        &mut v2_dist,
        &mut v2_next,
        &mut flow_heap,
    );
    let dstar_exact = v2_dist == oracle_dist && v2_next == oracle_next && dstar_relaxed >= 10;

    // 2) Both sides skip a retracted episode before the cold read. The data must hold such hits.
    let retracted_hits = (0..2048usize).filter(|&s| ep_scores[s] >= 0x3F00 && ep_retracted[s]).count();
    let filter_exact = (0..2048usize).all(|s| srag_filter.is_valid(s) != ep_retracted[s]);

    // 3) The same 64 casualties through a lease table that splits rows, and through squad masks.
    let leases: Vec<MesoSliceLease16> =
        (0..4u32).map(|i| MesoSliceLease16 { first_id: 1000 + i * 128, count: 128, owner_key: 7 }).collect();
    let mut split_rows = leases.clone();
    let split_refused = casual_ids.iter().filter(|&&id| !lease_remove_by_split(&mut split_rows, id, 32)).count();
    let mut squads_check = [SquadBitState4 { alive_mask: 0xFFFF, tier1_promoted_mask: 0 }; 32];
    for &cid in &casual_ids {
        let off = (cid - 1000) as usize;
        squads_check[off >> 4].alive_mask &= !(1u16 << (off & 15));
    }
    // Every id of every untouched lease row is still owned exactly once by row + mask bit.
    let mask_alive: u32 = squads_check.iter().map(|s| s.alive_mask.count_ones()).sum();
    let lease_ok = leases.iter().map(|l| l.count).sum::<u32>() == 512
        && mask_alive as usize == 512 - casual_ids.len()
        && split_refused > 0;
    let coeffs = AttritionCoeffs { aimed_q16: 655, area_q16: 131 };
    let army = |owner: u8, supply: u16| ArmySupplyBridge16 {
        loss_carry_q16: 0,
        cohort_slot: 1,
        lease_and_owner: owner << 7,
        supply_days_q8: supply,
        ammo_q8: 128,
        morale_q15: 20_000,
        pending_tombstones: 0,
        active_squad_mask: u32::MAX,
    };
    let supply_ok_check = {
        let (mut a, mut b) = (army(1, 0), army(1, 512));
        let (mut sa, mut sb) = (squads_check, squads_check);
        let refused = lanchester_supply_step_q16(
            (&mut a, &mut sa, coeffs), (&mut b, &mut sb, coeffs), ArmyOwner::MacroGp2,
        );
        let hit = lanchester_supply_step_q16(
            (&mut a, &mut sa, coeffs), (&mut b, &mut sb, coeffs), ArmyOwner::LiveBt1,
        );
        refused.is_none() && matches!(hit, Some((ka, kb)) if ka > kb && kb > 0) && a.morale_q15 < b.morale_q15
    };

    // 4) DNA round-trip & acoustic cache parity check
    let mut dna_exact = true;
    let mut expanded_tmp = [0i16; 64];
    for n in 0..64 {
        sparse_dna_32[n].expand_to_64(&dna_base, &mut expanded_tmp);
        for i in 0..64 {
            let ref_v = i16::from_le_bytes([full_dna_256[n][i * 2], full_dna_256[n][i * 2 + 1]]);
            if expanded_tmp[i] != ref_v {
                dna_exact = false;
            }
        }
    }
    const DOOR_ROUNDS: usize = 16;
    let rebuild_probes: u64 = (0..16usize).map(|src| portal_graph.pareto_row(src).1).sum();
    let query_probes: u64 = sound_pairs.iter().map(|&(s, d)| portal_graph.query_3hop_pareto(s, d).1).sum();
    let break_even_queries = rebuild_probes * 128 / query_probes.max(1);
    let mut acoustic_exact = true;
    for &(s, d) in &sound_pairs {
        let (ref_p, _) = portal_graph.query_3hop_pareto(s, d);
        if acoustic_cache.pairs[s][d] != ref_p {
            acoustic_exact = false;
        }
    }

    // Base: the standard structure of each seam. Both sides count one unit per 8 B word, record, probe
    // or edge that they read or write. Seams A, D and F and the wardrobe half of E do the same work on
    // both sides; the savings come from the flow repair, the episode bitset and the DNA delta.
    let mut naive_seam_a = 0u64;
    let mut naive_seam_c_quest = 0u64;
    let mut naive_seam_c_rag = 0u64;
    let mut naive_seam_d_alive = 0u64;
    let mut naive_seam_e_wardrobe = 0u64;
    let mut naive_seam_f_acoustic = 0u64;
    let mut base_covers = [0u32; 64];
    for n in 0..64 {
        base_covers[n] = cached_snaps[n].coverage_and_style;
    }
    let mut row_memo = [[[PortalPath32::NONE; 2]; 16]; 16];
    let (base_us, _base_res) = measure_us(3, 32, || {
        let mut acc = 0u64;
        let mut w = 0u64;

        // Seam A base: rebuild both grids, then query.
        base_grid.fill(0);
        base_channels = [[0u64; 6]; 8];
        w += 24 * 16 + 48;
        for a in 0..64usize {
            let idx = actor_page[a] as usize * 16 + actor_sub[a] as usize;
            base_grid[idx] |= 1u64 << a;
            base_channels[actor_chan[a] as usize][idx >> 6] |= 1u64 << (idx & 63);
            w += 2;
        }
        std::hint::black_box(&mut base_channels);
        let mut sa_acc = 0u64;
        for &(p, s) in &queries {
            sa_acc = mix_u64(sa_acc, base_grid[p * 16 + s]);
            w += 1;
        }
        acc = mix_u64(acc, sa_acc);
        naive_seam_a = sa_acc;

        // Seam B base: one full reverse Dijkstra for the cut.
        w += full_reverse_dijkstra(
            &nav_graph,
            goal_poly,
            &cut_blocked,
            &mut naive_dist,
            &mut naive_next,
            &mut flow_heap,
        );
        acc = mix_u64(acc, naive_dist[255] as u64);

        // Seam C base: quests sorted by subject, binary search per event.
        let mut q_acc = 0u64;
        for &subj in &event_subjects {
            let mut i = by_subject.partition_point(|&(s, _)| s < subj);
            w += 9;
            while i < by_subject.len() && by_subject[i].0 == subj {
                let q = &quests[by_subject[i].1 as usize];
                q_acc = q_acc.wrapping_add(q.quest_id as u64 ^ (q.polity_id() as u64));
                i += 1;
                w += 1;
            }
        }
        naive_seam_c_quest = q_acc;
        acc = mix_u64(acc, q_acc);
        let mut rag_top = 0u64;
        for slot in 0..2048usize {
            w += 1;
            if ep_retracted[slot] {
                continue;
            }
            w += 1;
            if ep_scores[slot] >= 0x3F00 {
                w += 40;
                let mut rec_sum = 0u64;
                for &word in &cold_ep_records[slot] {
                    rec_sum ^= word;
                }
                rag_top = rag_top.wrapping_add((ep_scores[slot] as u64) ^ (rec_sum & 0xFFFF));
            }
        }
        naive_seam_c_rag = rag_top;
        acc = mix_u64(acc, rag_top);

        // Seam D: the same masks and the same battle step on both sides, no saving claimed.
        let mut squads = [SquadBitState4 { alive_mask: 0xFFFF, tier1_promoted_mask: 0 }; 32];
        let alive_sum = seam_d_step(&casual_ids, &mut squads, coeffs, &army);
        w += 64 + 4 * 32;
        naive_seam_d_alive = alive_sum;

        // Seam E base: copy 64 full DNA rows, rescan the wardrobes of dirty NPCs into one shared cache.
        for n in 0..64 {
            full_dna_journal[n] = full_dna_256[n];
            w += 32; // 256 B / 8 B words
            if dirty_npcs[n] {
                let mut cov = 0u32;
                for slot in 0..15 {
                    cov ^= (wardrobes[n][slot] as u32).rotate_left((slot as u32) & 15);
                    w += 1;
                }
                base_covers[n] = cov;
            }
        }
        let mut ward_acc = 0u64;
        for _consumer in 0..5 {
            for n in 0..64 {
                ward_acc = mix_u64(ward_acc, base_covers[n] as u64);
            }
            w += 64;
        }
        naive_seam_e_wardrobe = ward_acc;
        acc = mix_u64(acc, ward_acc);

        // Seam F base: 16 rounds of 128 queries between two door changes. A room row is built at its
        // first query after the change and then read from the memo.
        let mut ac_acc = 0u64;
        let mut built = 0u16;
        for _round in 0..DOOR_ROUNDS {
            for &(s, d) in &sound_pairs {
                if built >> s & 1 == 0 {
                    let (row, pw) = portal_graph.pareto_row(s);
                    row_memo[s] = row;
                    built |= 1 << s;
                    w += pw;
                }
                let pareto = row_memo[s][d];
                let packed64 = (pareto[0].to_u32() as u64) | ((pareto[1].to_u32() as u64) << 32);
                ac_acc = mix_u64(ac_acc, packed64);
                w += 1;
            }
        }
        naive_seam_f_acoustic = ac_acc;
        acc = mix_u64(acc, ac_acc);

        naive_work = w;
        black_box_u64(acc)
    });

    // v2, counted by the same rule.
    let mut v2_seam_a = 0u64;
    let mut v2_seam_c_quest = 0u64;
    let mut v2_seam_c_rag = 0u64;
    let mut v2_seam_d_alive = 0u64;
    let mut v2_seam_e_wardrobe = 0u64;
    let mut v2_seam_f_acoustic = 0u64;
    let mut v2_digest = 0u64;
    let (v2_us, _v2_res) = measure_us(3, 32, || {
        let mut acc = 0u64;
        let mut w = 0u64;

        // Seam A v2: single-pass 4,096 B SpatialAtlasSlice21Ml
        for p in 0..24 {
            atlas_ml.actor_subcell_masks[p] = [0u64; 16];
        }
        atlas_ml.channel_l0_4m = [[0u64; 6]; 8];
        atlas_ml.channel_l1_16m = [0u32; 8];
        w += 24 * 16 + 48 + 4;
        for a in 0..64usize {
            let p = actor_page[a] as usize;
            let s = actor_sub[a] as usize;
            let c = actor_chan[a] as usize;
            let sub_global = p * 16 + s;
            atlas_ml.actor_subcell_masks[p][s] |= 1u64 << a;
            atlas_ml.channel_l0_4m[c][sub_global >> 6] |= 1u64 << (sub_global & 63);
            atlas_ml.channel_l1_16m[c] |= 1u32 << p;
            w += 3;
        }
        let mut sa_acc = 0u64;
        for &(p, s) in &queries {
            sa_acc = mix_u64(sa_acc, atlas_ml.actor_subcell_masks[p][s]);
            w += 1;
        }
        v2_seam_a = sa_acc;
        acc = mix_u64(acc, sa_acc);

        // Seam B v2: one local repair for the same cut.
        v2_dist = base_dist;
        v2_next = base_next;
        let (dw, _) = dstar_lite_dirty_cone_repair(
            &nav_graph,
            0,
            &cuts,
            &cut_blocked,
            &mut v2_dist,
            &mut v2_next,
            &mut flow_heap,
        );
        w += dw;
        acc = mix_u64(acc, v2_dist[255] as u64);

        // Seam C v2: SubjectQuestSub8 CSR + SragValidFilterMl bitset skip
        let mut q_acc = 0u64;
        for &subj in &event_subjects {
            let mut idx = csr_head[(subj as usize) & 127];
            w += 1;
            while idx != SubjectQuestSub8::NONE {
                let node = csr_nodes[idx as usize];
                w += 1;
                if node.subject_id == subj {
                    let q = &quests[node.quest_slot()];
                    q_acc = q_acc.wrapping_add(q.quest_id as u64 ^ (q.polity_id() as u64));
                }
                idx = node.next_idx;
            }
        }
        v2_seam_c_quest = q_acc;
        acc = mix_u64(acc, q_acc);
        let mut rag_top = 0u64;
        for word_i in 0..32usize {
            let mut bits = srag_filter.valid_bits[word_i];
            let base = word_i << 6;
            w += 1;
            while bits != 0 {
                let b = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let slot = base + b;
                w += 1;
                if ep_scores[slot] >= 0x3F00 {
                    w += 40;
                    let mut rec_sum = 0u64;
                    for &word in &cold_ep_records[slot] {
                        rec_sum ^= word;
                    }
                    rag_top = rag_top.wrapping_add((ep_scores[slot] as u64) ^ (rec_sum & 0xFFFF));
                }
            }
        }
        v2_seam_c_rag = rag_top;
        acc = mix_u64(acc, rag_top);

        // Seam D: identical to the base.
        let mut squads = [SquadBitState4 { alive_mask: 0xFFFF, tier1_promoted_mask: 0 }; 32];
        v2_seam_d_alive = seam_d_step(&casual_ids, &mut squads, coeffs, &army);
        acc = mix_u64(acc, v2_seam_d_alive);
        w += 64 + 4 * 32;

        // Seam E v2: copy 64 × 32 B SparseDnaDelta32 + dirty-only AppearanceSnapshot16
        for n in 0..64 {
            sparse_dna_journal[n] = sparse_dna_32[n];
            w += 4; // 32 B / 8 B words
            if dirty_npcs[n] {
                let mut arm = [0u8; 4];
                let mut cov = 0u32;
                for slot in 0..15 {
                    let v = wardrobes[n][slot] as u32;
                    arm[slot & 3] = arm[slot & 3].wrapping_add((v & 0x1F) as u8);
                    cov ^= v.rotate_left((slot as u32) & 15);
                    w += 1;
                }
                cached_snaps[n].coverage_and_style = cov;
                cached_snaps[n].armor_rating_q8 = arm;
            }
        }
        // Five consumers read the cached snapshots.
        let mut ward_acc = 0u64;
        for _consumer in 0..5 {
            for n in 0..64 {
                ward_acc = mix_u64(ward_acc, cached_snaps[n].coverage_and_style as u64);
            }
            w += 64;
        }
        v2_seam_e_wardrobe = ward_acc;
        acc = mix_u64(acc, ward_acc);

        // Seam F v2: one rebuild per door revision (all 256 pairs), then one load per query.
        portal_graph.rebuild_cache_v2(77, 1, &mut acoustic_cache);
        w += rebuild_probes;
        let mut ac_acc = 0u64;
        for _round in 0..DOOR_ROUNDS {
            for &(s, d) in &sound_pairs {
                let pair = acoustic_cache.pairs[s][d];
                let packed64 = (pair[0].to_u32() as u64) | ((pair[1].to_u32() as u64) << 32);
                ac_acc = mix_u64(ac_acc, packed64);
                w += 1;
            }
        }
        v2_seam_f_acoustic = ac_acc;
        acc = mix_u64(acc, ac_acc);

        v2_work = w;
        v2_digest = acc;
        black_box_u64(acc)
    });

    // Only structures that differ between the two sides. Quests, episodes, wardrobes, squad masks
    // and the room graph are the same buffers in both closures.
    let base_bytes: u64 = (size_of_val(&base_grid[..])
        + size_of_val(&base_channels)
        + size_of_val(&naive_dist)
        + size_of_val(&naive_next)
        + size_of_val(&by_subject[..])
        + size_of_val(&ep_retracted[..])
        + size_of_val(&full_dna_journal[..])
        + size_of_val(&base_covers)
        + size_of_val(&row_memo)) as u64;
    let v2_bytes: u64 = (size_of::<SpatialAtlasSlice21Ml>()
        + size_of_val(&v2_dist)
        + size_of_val(&v2_next)
        + FLOW_POLYS * (size_of::<bool>() + size_of::<u16>()) // dirty flags and list of the repair
        + size_of_val(&csr_head)
        + size_of_val(&csr_nodes[..])
        + size_of::<SragValidFilterMl>()
        + size_of_val(&sparse_dna_journal[..])
        + size_of_val(&cached_snaps[..])
        + size_of::<PortalAcousticCacheV2>()) as u64;

    // Explicit per-seam semantic output parity checks (A, B, C, D, E, F)
    let seam_a_parity = naive_seam_a == v2_seam_a;
    let seam_c_parity = naive_seam_c_quest == v2_seam_c_quest
        && naive_seam_c_rag == v2_seam_c_rag
        && filter_exact
        && retracted_hits > 0;
    let seam_d_parity = naive_seam_d_alive == v2_seam_d_alive
        && lease_ok
        && supply_ok_check;
    let seam_e_parity = dna_exact && naive_seam_e_wardrobe == v2_seam_e_wardrobe;
    let seam_f_parity = acoustic_exact && naive_seam_f_acoustic == v2_seam_f_acoustic;

    let invariant_ok = seam_a_parity
        && dstar_exact
        && seam_c_parity
        && seam_d_parity
        && seam_e_parity
        && seam_f_parity
        && dstar_w > 0;

    let digest = mix_u64(
        v2_digest,
        fnv1a64(&acoustic_cache.pairs[0][0][0].to_u32().to_le_bytes()),
    );

    KernelReport {
        id: "W16",
        name: "worldsim_seams_unifier_v2",
        subsystem: "D14/D18/D22/D36/D37/D38 Seams",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: naive_work,
        v2_work,
        work_reduction_pct: reduction_pct(naive_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok,
        notes: format!(
            "AtlasML={}B/DA={}B, D*-Lite exact={}(relaxed={}), parity A/C/D/E/F={}/{}/{}/{}/{}, retracted hits skipped by both={}, lease_rows={}->{} (split table refused {}), DNA=32B, acoustic rebuild={} probes, break even with uncached queries at {} queries/door change",
            size_of::<SpatialAtlasSlice21Ml>(),
            size_of::<SpatialAtlasSlice21Da>(),
            dstar_exact,
            dstar_relaxed,
            seam_a_parity,
            seam_c_parity,
            seam_d_parity,
            seam_e_parity,
            seam_f_parity,
            retracted_hits,
            split_rows.len(),
            leases.len(),
            split_refused,
            rebuild_probes,
            break_even_queries
        ),
    }
}

// ============================================================================
// W17 · dualvm_sandbox_cfg_verify_v2 (D32/D35 Sandbox & CFG-Sound Verifier)
// ============================================================================

pub const ABI_V2_HOT_BASE: usize = 0x1000;
pub const ABI_V2_BOARD_BASE: usize = 0x1080;
pub const ABI_V2_OUTPUT_BASE: usize = 0x1180;
pub const ABI_V2_SCRATCH_BASE: usize = 0x1480;
pub const ABI_V2_DATA_SPLIT: usize = 0x3000;
pub const ABI_V2_WINDOW_BYTES: usize = ABI_V2_SCRATCH_BASE - ABI_V2_HOT_BASE; // 1,152 B exact
pub const ABI_V2_OUTPUT_BYTES: usize = ABI_V2_SCRATCH_BASE - ABI_V2_OUTPUT_BASE; // 768 B exact

/// Exact ML dirty-line bitmap footprint: 80 u64 L0 (640 B) + 2 u64 L1 (16 B) = 656 B.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DirtyLineBitmapMl {
    pub l1_summary: [u64; 2],
    pub l0_lines: [u64; 80],
}

/// Exact DA dirty-line bitmap footprint: 1,024 u64 L0 (8,192 B) + 16 u64 L1 (128 B) = 8,320 B.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DirtyLineBitmapDa {
    pub l1_summary: [u64; 16],
    pub l0_lines: [u64; 1024],
}

/// Stack-allocated SmallSpanPlan<N> coalescing contiguous 64 B dirty lines (0 heap allocs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirtySpan {
    pub byte_lo: usize,
    pub byte_hi: usize,
}

pub struct SmallSpanPlan<const N: usize> {
    pub spans: [DirtySpan; N],
    pub len: usize,
    pub overflowed: bool,
}

impl<const N: usize> SmallSpanPlan<N> {
    #[inline]
    pub fn new() -> Self {
        Self {
            spans: [DirtySpan { byte_lo: 0, byte_hi: 0 }; N],
            len: 0,
            overflowed: false,
        }
    }

    /// Push `[lo, hi)` into the fixed-capacity stack span plan (coalescing adjacent spans).
    /// Returns `true` if absorbed into `self.spans`, or `false` if full (caller must spill-restore immediately).
    #[inline]
    pub fn push_coalesced(&mut self, lo: usize, hi: usize) -> bool {
        if lo >= hi {
            return true;
        }
        if self.len > 0 && self.spans[self.len - 1].byte_hi == lo {
            self.spans[self.len - 1].byte_hi = hi;
            return true;
        }
        if self.len < N {
            self.spans[self.len] = DirtySpan {
                byte_lo: lo,
                byte_hi: hi,
            };
            self.len += 1;
            true
        } else {
            self.overflowed = true;
            false
        }
    }
}

/// The host ends the guest call; no state was changed or marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestTrap {
    /// The guest touched `[0, 0x1000)`.
    LowPage,
    /// The access ends past the guest memory.
    OutOfBounds,
}

/// Two-level dirty-line tracker without heap allocation.
/// ML 320 KiB guest => WORDS=80, SUM=2 (656 B bitmaps).
/// DA 4 MiB guest   => WORDS=1024, SUM=16 (8,320 B bitmaps).
pub struct DirtyLineTrackerV2<const WORDS: usize, const SUM: usize> {
    pub l1_summary: [u64; SUM],
    pub l0_lines: [u64; WORDS],
    pub scratch_base: usize,
    pub data_split: usize,
    pub mem_len: usize,
}

impl<const WORDS: usize, const SUM: usize> DirtyLineTrackerV2<WORDS, SUM> {
    pub fn new(scratch_base: usize, data_split: usize, mem_len: usize) -> Self {
        assert!(mem_len <= WORDS << 12 && WORDS <= SUM << 6, "the bitmaps do not cover the guest memory");
        Self {
            l1_summary: [0u64; SUM],
            l0_lines: [0u64; WORDS],
            scratch_base,
            data_split,
            mem_len,
        }
    }

    #[inline]
    fn mark_line(&mut self, line: usize) {
        let w = line >> 6;
        self.l0_lines[w] |= 1u64 << (line & 63);
        self.l1_summary[w >> 6] |= 1u64 << (w & 63);
    }

    /// End of a nonempty access, or its trap. It costs the same for every length.
    #[inline]
    fn check_access(&self, addr: usize, len: usize) -> Result<usize, GuestTrap> {
        if addr < ABI_V2_HOT_BASE {
            return Err(GuestTrap::LowPage);
        }
        match addr.checked_add(len) {
            Some(end) if end <= self.mem_len => Ok(end),
            _ => Err(GuestTrap::OutOfBounds),
        }
    }

    /// Store barrier for scalar and SIMD stores (width 1 to 16): marks the first and the last line, so
    /// an unaligned store across a 64 B line leaves nothing behind. A store that touches
    /// `[0, 0x1000)` or ends past the memory traps. `[0x1000, scratch_base)` is not tracked: the host copies the hot-to-board
    /// window on every entry and `reset_warm` always clears OUTPUT.
    #[inline]
    pub fn mark_store_le16(&mut self, addr: usize, width: usize) -> Result<(), GuestTrap> {
        if width == 0 {
            return Ok(());
        }
        let end = self.check_access(addr, width)?;
        if end <= self.scratch_base {
            return Ok(());
        }
        let lo_addr = addr.max(self.scratch_base);
        let hi_addr = end - 1;
        let lo_line = lo_addr >> 6;
        let hi_line = hi_addr >> 6;
        self.mark_line(lo_line);
        self.mark_line(hi_line);
        Ok(())
    }

    /// Range barrier for memory.copy and memory.fill, with the same traps.
    pub fn mark_range(&mut self, addr: usize, len: usize) -> Result<(), GuestTrap> {
        if len == 0 {
            return if addr > self.mem_len { Err(GuestTrap::OutOfBounds) } else { Ok(()) };
        }
        let end = self.check_access(addr, len)?;
        if end <= self.scratch_base {
            return Ok(());
        }
        let lo_line = addr.max(self.scratch_base) >> 6;
        let hi_line = (end - 1) >> 6;
        for line in lo_line..=hi_line {
            self.mark_line(line);
        }
        Ok(())
    }

    /// Drains the dirty lines and restores them from the data image (zero below `data_split` and past
    /// the end of a short image). OUTPUT `[0x1180, 0x1480)` is zeroed on every route, traps included.
    pub fn reset_warm(&mut self, mem: &mut [u8], data_baseline: &[u8]) -> (usize, usize) {
        let mut copied = 0usize;
        let mut span_count = 0usize;

        // Unconditional 768 B OutboundCommandRing zeroing (0 cross-tick leak even on trap!)
        let out_hi = ABI_V2_SCRATCH_BASE.min(mem.len());
        if ABI_V2_OUTPUT_BASE < out_hi {
            mem[ABI_V2_OUTPUT_BASE..out_hi].fill(0);
            copied += out_hi - ABI_V2_OUTPUT_BASE;
        }

        let mut plan = SmallSpanPlan::<16>::new();
        for s_idx in 0..SUM {
            let mut sb = self.l1_summary[s_idx];
            self.l1_summary[s_idx] = 0;
            while sb != 0 {
                let sbit = sb.trailing_zeros() as usize;
                sb &= sb - 1;
                let w = (s_idx << 6) | sbit;
                let mut bits = self.l0_lines[w];
                self.l0_lines[w] = 0;
                while bits != 0 {
                    let lo = bits.trailing_zeros();
                    let run = (bits >> lo).trailing_ones();
                    let hi = lo + run;
                    let byte_lo = (((w << 6) + lo as usize) << 6).max(self.scratch_base);
                    let byte_hi = (((w << 6) + hi as usize) << 6).min(mem.len());
                    if byte_lo < byte_hi && !plan.push_coalesced(byte_lo, byte_hi) {
                        // Overflow spill: restore immediately once (never double-restored!)
                        copied += Self::restore_span(
                            mem,
                            data_baseline,
                            self.data_split,
                            byte_lo,
                            byte_hi,
                        );
                        span_count += 1;
                    }
                    bits &= u64::MAX.checked_shl(hi).unwrap_or(0);
                }
            }
        }
        for i in 0..plan.len {
            let sp = plan.spans[i];
            copied += Self::restore_span(mem, data_baseline, self.data_split, sp.byte_lo, sp.byte_hi);
            span_count += 1;
        }
        (copied, span_count)
    }

    #[inline]
    fn restore_span(
        mem: &mut [u8],
        data_baseline: &[u8],
        data_split: usize,
        byte_lo: usize,
        byte_hi: usize,
    ) -> usize {
        let mut n = 0usize;
        if byte_lo < data_split {
            let z_hi = byte_hi.min(data_split);
            mem[byte_lo..z_hi].fill(0);
            n += z_hi - byte_lo;
        }
        if byte_hi > data_split {
            let d_lo = byte_lo.max(data_split);
            let b_off = d_lo - data_split;
            let len = byte_hi - d_lo;
            let have = data_baseline.len().saturating_sub(b_off).min(len);
            if have > 0 {
                mem[d_lo..d_lo + have].copy_from_slice(&data_baseline[b_off..b_off + have]);
            }
            mem[d_lo + have..byte_hi].fill(0);
            n += len;
        }
        n
    }
}

// --- W17 Part 2: CFG-Sound SimKernelVM Fuel & VSKIP Verifier ---

pub const OP_HALT: u8 = 0x00;
pub const OP_VFUEL_BLOCK: u8 = 0x01;
pub const OP_VLOAD_F32: u8 = 0x02;
pub const OP_VLOAD_U32: u8 = 0x03;
pub const OP_VSTORE_F32: u8 = 0x04;
pub const OP_VADD_F32: u8 = 0x05;
pub const OP_VMUL_F32: u8 = 0x06;
pub const OP_VLOOKUP_TABLE: u8 = 0x07;
pub const OP_VCMP_GT: u8 = 0x08;
pub const OP_VSKIP_IF_MASK_ZERO: u8 = 0x09;
pub const OP_VLOOP_BEGIN: u8 = 0x0A;
pub const OP_VLOOP_END: u8 = 0x0B;
pub const OP_AUX_PAYLOAD: u8 = 0x0C;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimKernelOp {
    pub op: u8,
    pub dst: u8,
    pub a: u8,
    pub b: u8,
    pub imm32: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct SimKernelMeta {
    pub max_chunks: u32,
    pub step_fuel_cap: u32,
    pub table_slot_count: u8,
    pub max_col: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegTy {
    Uninit,
    F32,
    U32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyErrorV2 {
    EmptyProgram,
    TooManyOps,
    MissingHalt,
    PostHaltUnreachableCode,
    ForgedFuelBlock,
    RegOutOfBounds,
    MaskOutOfBounds,
    UninitializedReg(u8),
    RegTypeMismatch(u8),
    UninitializedMask(u8),
    JumpOutOfBounds,
    JumpIntoAuxPayload,
    SkipCrossFrameId,
    LoopMismatch,
    StepFuelOverrun,
    FuelArithmeticOverflow,
    TableSlotOutOfBounds,
    ColOutOfBounds,
    InvalidOpcode(u8),
}

const VM_NUM_REGS: usize = 16;
const VM_NUM_MASKS: usize = 8;
const VM_MAX_OPS: usize = 256;

#[derive(Clone, Copy)]
struct CfgAbstractState {
    reg_ty: [RegTy; VM_NUM_REGS],
    mask_init: [bool; VM_NUM_MASKS],
    has_incoming: bool,
}

impl CfgAbstractState {
    #[inline]
    fn empty() -> Self {
        Self {
            reg_ty: [RegTy::Uninit; VM_NUM_REGS],
            mask_init: [false; VM_NUM_MASKS],
            has_incoming: false,
        }
    }

    /// Sound dominance intersection at CFG merge point.
    #[inline]
    fn intersect_with(&mut self, other: &Self) {
        if !self.has_incoming {
            self.reg_ty = other.reg_ty;
            self.mask_init = other.mask_init;
            self.has_incoming = true;
            return;
        }
        for i in 0..VM_NUM_REGS {
            if self.reg_ty[i] != other.reg_ty[i] {
                self.reg_ty[i] = RegTy::Uninit;
            }
        }
        for i in 0..VM_NUM_MASKS {
            self.mask_init[i] &= other.mask_init[i];
        }
    }
}

#[inline]
fn op_weight_v2(op: u8) -> u32 {
    match op {
        OP_VLOAD_F32 | OP_VLOAD_U32 | OP_VSTORE_F32 => 2,
        OP_VADD_F32 | OP_VMUL_F32 | OP_VCMP_GT => 1,
        OP_VLOOKUP_TABLE => 4,
        _ => 0,
    }
}

/// Legacy unsound v1 verifier (reproduces all audited vulnerabilities as baseline/negative control).
pub fn verify_kernel_v1_unsound(meta: &SimKernelMeta, ops: &[SimKernelOp]) -> Result<u32, VerifyErrorV2> {
    if ops.is_empty() {
        return Err(VerifyErrorV2::EmptyProgram);
    }
    let mut reg_ty = [RegTy::Uninit; VM_NUM_REGS];
    let mut mask_init = [false; VM_NUM_MASKS];
    let mut static_fuel = 0u32;
    let mut declared_bb = 0u32;
    let mut actual_bb = 0u32;
    let mut saw_halt = false;

    for &ins in ops {
        match ins.op {
            OP_HALT => {
                if actual_bb > declared_bb {
                    return Err(VerifyErrorV2::ForgedFuelBlock);
                }
                // BUG: resets counters and allows post-HALT instructions without checking post-loop!
                declared_bb = 0;
                actual_bb = 0;
                saw_halt = true;
            }
            OP_VFUEL_BLOCK => {
                if actual_bb > declared_bb {
                    return Err(VerifyErrorV2::ForgedFuelBlock);
                }
                static_fuel = static_fuel.saturating_add(ins.imm32);
                declared_bb = ins.imm32;
                actual_bb = 0;
            }
            OP_VLOAD_F32 => {
                if (ins.dst as usize) >= VM_NUM_REGS {
                    return Err(VerifyErrorV2::RegOutOfBounds);
                }
                reg_ty[ins.dst as usize] = RegTy::F32;
            }
            OP_VLOAD_U32 => {
                if (ins.dst as usize) >= VM_NUM_REGS {
                    return Err(VerifyErrorV2::RegOutOfBounds);
                }
                reg_ty[ins.dst as usize] = RegTy::U32;
            }
            OP_VADD_F32 | OP_VMUL_F32 => {
                if (ins.a as usize) >= VM_NUM_REGS || (ins.b as usize) >= VM_NUM_REGS || (ins.dst as usize) >= VM_NUM_REGS {
                    return Err(VerifyErrorV2::RegOutOfBounds);
                }
                if reg_ty[ins.a as usize] != RegTy::F32 || reg_ty[ins.b as usize] != RegTy::F32 {
                    return Err(VerifyErrorV2::UninitializedReg(ins.a));
                }
                reg_ty[ins.dst as usize] = RegTy::F32;
            }
            OP_VSTORE_F32 => {
                if (ins.dst as usize) >= VM_NUM_REGS || reg_ty[ins.dst as usize] != RegTy::F32 {
                    return Err(VerifyErrorV2::UninitializedReg(ins.dst));
                }
            }
            OP_VLOOKUP_TABLE => {
                // BUG: omits ins.a < meta.table_slot_count bounds check!
                if (ins.dst as usize) >= VM_NUM_REGS || (ins.b as usize) >= VM_NUM_REGS {
                    return Err(VerifyErrorV2::RegOutOfBounds);
                }
                if reg_ty[ins.b as usize] != RegTy::U32 {
                    return Err(VerifyErrorV2::RegTypeMismatch(ins.b));
                }
                reg_ty[ins.dst as usize] = RegTy::F32;
            }
            OP_VCMP_GT => {
                if (ins.dst as usize) >= VM_NUM_MASKS || (ins.a as usize) >= VM_NUM_REGS || (ins.b as usize) >= VM_NUM_REGS {
                    return Err(VerifyErrorV2::RegOutOfBounds);
                }
                if reg_ty[ins.a as usize] != RegTy::F32 || reg_ty[ins.b as usize] != RegTy::F32 {
                    return Err(VerifyErrorV2::UninitializedReg(ins.a));
                }
                mask_init[ins.dst as usize] = true;
            }
            OP_VSKIP_IF_MASK_ZERO => {
                // BUG: does NOT intersect reg_ty at skip target PC!
                if (ins.dst as usize) >= VM_NUM_MASKS || !mask_init[ins.dst as usize] {
                    return Err(VerifyErrorV2::UninitializedMask(ins.dst));
                }
            }
            OP_VLOOP_BEGIN | OP_VLOOP_END | OP_AUX_PAYLOAD => {}
            other => return Err(VerifyErrorV2::InvalidOpcode(other)),
        }
        actual_bb = actual_bb.saturating_add(op_weight_v2(ins.op));
    }
    if !saw_halt {
        return Err(VerifyErrorV2::MissingHalt);
    }
    // BUG: checks only single-chunk static_fuel <= step_fuel_cap (64x overrun!)
    if static_fuel > meta.step_fuel_cap {
        return Err(VerifyErrorV2::StepFuelOverrun);
    }
    Ok(static_fuel)
}

/// SimKernelVM v2 verifier over the control-flow graph, no heap allocation. A loop charges 1 per
/// iteration at its full multiplier, nests at most 4 deep and runs at most 64 iterations, and every
/// load and store checks its column.
/// Rejects code after HALT, registers set only on a skipped path, a step fuel total above the cap,
/// table slots out of range, a skip across a loop frame, and orphan AUX payloads.
pub fn verify_kernel_v2(meta: &SimKernelMeta, ops: &[SimKernelOp]) -> Result<u32, VerifyErrorV2> {
    if ops.is_empty() {
        return Err(VerifyErrorV2::EmptyProgram);
    }
    if ops.len() > VM_MAX_OPS {
        return Err(VerifyErrorV2::TooManyOps);
    }

    let mut cur = CfgAbstractState {
        reg_ty: [RegTy::Uninit; VM_NUM_REGS],
        mask_init: [false; VM_NUM_MASKS],
        has_incoming: true,
    };
    let mut merge_at = [CfgAbstractState::empty(); VM_MAX_OPS];
    let mut pc_frame = [0u16; VM_MAX_OPS];
    let mut skips = [(0usize, 0u16); 64];
    let mut skip_len = 0usize;

    let mut loop_stack = [(0u16, 1u32, CfgAbstractState::empty()); 4]; // (frame_id, saved_mult, entry_state)
    let mut loop_depth = 0usize;
    let mut next_frame_id = 1u16;
    let mut current_mult = 1u32;

    let mut static_fuel = 0u32;
    let mut declared_bb_fuel = 0u32;
    let mut actual_bb_weight = 0u32;
    let mut saw_halt = false;

    let check_f = |r: u8, st: &CfgAbstractState| -> Result<(), VerifyErrorV2> {
        if (r as usize) >= VM_NUM_REGS {
            return Err(VerifyErrorV2::RegOutOfBounds);
        }
        match st.reg_ty[r as usize] {
            RegTy::Uninit => Err(VerifyErrorV2::UninitializedReg(r)),
            RegTy::F32 => Ok(()),
            RegTy::U32 => Err(VerifyErrorV2::RegTypeMismatch(r)),
        }
    };
    let check_u = |r: u8, st: &CfgAbstractState| -> Result<(), VerifyErrorV2> {
        if (r as usize) >= VM_NUM_REGS {
            return Err(VerifyErrorV2::RegOutOfBounds);
        }
        match st.reg_ty[r as usize] {
            RegTy::Uninit => Err(VerifyErrorV2::UninitializedReg(r)),
            RegTy::U32 => Ok(()),
            RegTy::F32 => Err(VerifyErrorV2::RegTypeMismatch(r)),
        }
    };
    let check_m = |m: u8, st: &CfgAbstractState| -> Result<(), VerifyErrorV2> {
        if (m as usize) >= VM_NUM_MASKS {
            return Err(VerifyErrorV2::MaskOutOfBounds);
        }
        if !st.mask_init[m as usize] {
            return Err(VerifyErrorV2::UninitializedMask(m));
        }
        Ok(())
    };

    for pc in 0..ops.len() {
        // Reject ANY instruction after OP_HALT (defeats VSKIP-past-HALT 0-fuel bypass!).
        if saw_halt {
            return Err(VerifyErrorV2::PostHaltUnreachableCode);
        }

        // Apply CFG dominance intersection AND BB fuel boundary reset at any VSKIP merge target!
        if merge_at[pc].has_incoming {
            if actual_bb_weight > declared_bb_fuel {
                return Err(VerifyErrorV2::ForgedFuelBlock);
            }
            declared_bb_fuel = 0;
            actual_bb_weight = 0;
            cur.intersect_with(&merge_at[pc]);
        }

        let cur_frame = if loop_depth > 0 {
            loop_stack[loop_depth - 1].0
        } else {
            0
        };
        pc_frame[pc] = cur_frame;
        let ins = ops[pc];

        match ins.op {
            OP_AUX_PAYLOAD => {
                return Err(VerifyErrorV2::InvalidOpcode(OP_AUX_PAYLOAD));
            }
            OP_HALT => {
                if loop_depth != 0 {
                    return Err(VerifyErrorV2::LoopMismatch);
                }
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyErrorV2::ForgedFuelBlock);
                }
                declared_bb_fuel = 0;
                actual_bb_weight = 0;
                saw_halt = true;
            }
            OP_VFUEL_BLOCK => {
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyErrorV2::ForgedFuelBlock);
                }
                let add = ins
                    .imm32
                    .checked_mul(current_mult)
                    .ok_or(VerifyErrorV2::FuelArithmeticOverflow)?;
                static_fuel = static_fuel
                    .checked_add(add)
                    .ok_or(VerifyErrorV2::FuelArithmeticOverflow)?;
                declared_bb_fuel = ins.imm32;
                actual_bb_weight = 0;
            }
            OP_VLOAD_F32 => {
                if (ins.dst as usize) >= VM_NUM_REGS {
                    return Err(VerifyErrorV2::RegOutOfBounds);
                }
                if ins.b > meta.max_col {
                    return Err(VerifyErrorV2::ColOutOfBounds);
                }
                cur.reg_ty[ins.dst as usize] = RegTy::F32;
            }
            OP_VLOAD_U32 => {
                if (ins.dst as usize) >= VM_NUM_REGS {
                    return Err(VerifyErrorV2::RegOutOfBounds);
                }
                if ins.b > meta.max_col {
                    return Err(VerifyErrorV2::ColOutOfBounds);
                }
                cur.reg_ty[ins.dst as usize] = RegTy::U32;
            }
            OP_VSTORE_F32 => {
                check_f(ins.dst, &cur)?;
                if ins.b > meta.max_col {
                    return Err(VerifyErrorV2::ColOutOfBounds);
                }
            }
            OP_VADD_F32 | OP_VMUL_F32 => {
                if (ins.dst as usize) >= VM_NUM_REGS {
                    return Err(VerifyErrorV2::RegOutOfBounds);
                }
                check_f(ins.a, &cur)?;
                check_f(ins.b, &cur)?;
                cur.reg_ty[ins.dst as usize] = RegTy::F32;
            }
            OP_VLOOKUP_TABLE => {
                if (ins.dst as usize) >= VM_NUM_REGS {
                    return Err(VerifyErrorV2::RegOutOfBounds);
                }
                if ins.a >= meta.table_slot_count {
                    return Err(VerifyErrorV2::TableSlotOutOfBounds);
                }
                check_u(ins.b, &cur)?;
                cur.reg_ty[ins.dst as usize] = RegTy::F32;
            }
            OP_VCMP_GT => {
                if (ins.dst as usize) >= VM_NUM_MASKS {
                    return Err(VerifyErrorV2::MaskOutOfBounds);
                }
                check_f(ins.a, &cur)?;
                check_f(ins.b, &cur)?;
                cur.mask_init[ins.dst as usize] = true;
            }
            OP_VSKIP_IF_MASK_ZERO => {
                // Close VSKIP fuel-block bypass: validate & reset BB fuel at branch split!
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyErrorV2::ForgedFuelBlock);
                }
                declared_bb_fuel = 0;
                actual_bb_weight = 0;
                check_m(ins.dst, &cur)?;
                let target = pc.checked_add(1).and_then(|p| p.checked_add(ins.imm32 as usize));
                let target = match target {
                    Some(t) if t > pc && t < ops.len() => t,
                    _ => return Err(VerifyErrorV2::JumpOutOfBounds),
                };
                if skip_len >= skips.len() {
                    return Err(VerifyErrorV2::TooManyOps);
                }
                // Snapshot current abstract state onto the skip edge targeting `target`
                merge_at[target].intersect_with(&cur);
                skips[skip_len] = (target, cur_frame);
                skip_len += 1;
            }
            OP_VLOOP_BEGIN => {
                if loop_depth >= loop_stack.len() || ins.imm32 == 0 || ins.imm32 > 64 {
                    return Err(VerifyErrorV2::LoopMismatch);
                }
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyErrorV2::ForgedFuelBlock);
                }
                declared_bb_fuel = 0;
                actual_bb_weight = 0;
                let fid = next_frame_id;
                next_frame_id = next_frame_id.wrapping_add(1);
                loop_stack[loop_depth] = (fid, current_mult, cur);
                loop_depth += 1;
                current_mult = current_mult
                    .checked_mul(ins.imm32)
                    .ok_or(VerifyErrorV2::FuelArithmeticOverflow)?;
                static_fuel = static_fuel
                    .checked_add(current_mult)
                    .ok_or(VerifyErrorV2::FuelArithmeticOverflow)?;
            }
            OP_VLOOP_END => {
                if loop_depth == 0 {
                    return Err(VerifyErrorV2::LoopMismatch);
                }
                if actual_bb_weight > declared_bb_fuel {
                    return Err(VerifyErrorV2::ForgedFuelBlock);
                }
                declared_bb_fuel = 0;
                actual_bb_weight = 0;
                loop_depth -= 1;
                let (_fid, saved_mult, entry_st) = loop_stack[loop_depth];
                // Enforce loop back-edge type & mask compatibility (prevents iteration-2 type escape!)
                for r in 0..VM_NUM_REGS {
                    if entry_st.reg_ty[r] != RegTy::Uninit && cur.reg_ty[r] != entry_st.reg_ty[r] {
                        return Err(VerifyErrorV2::RegTypeMismatch(r as u8));
                    }
                }
                for m in 0..VM_NUM_MASKS {
                    if entry_st.mask_init[m] && !cur.mask_init[m] {
                        return Err(VerifyErrorV2::UninitializedMask(m as u8));
                    }
                }
                current_mult = saved_mult;
            }
            other => return Err(VerifyErrorV2::InvalidOpcode(other)),
        }

        let w = op_weight_v2(ins.op);
        if w > 0 {
            actual_bb_weight = actual_bb_weight
                .checked_add(w)
                .ok_or(VerifyErrorV2::FuelArithmeticOverflow)?;
        }
    }

    // Mandatory post-loop checks
    if !saw_halt {
        return Err(VerifyErrorV2::MissingHalt);
    }
    if loop_depth != 0 {
        return Err(VerifyErrorV2::LoopMismatch);
    }
    if actual_bb_weight > declared_bb_fuel {
        return Err(VerifyErrorV2::ForgedFuelBlock);
    }
    for i in 0..skip_len {
        let (target, expected_frame) = skips[i];
        if ops[target].op == OP_AUX_PAYLOAD {
            return Err(VerifyErrorV2::JumpIntoAuxPayload);
        }
        if pc_frame[target] != expected_frame {
            return Err(VerifyErrorV2::SkipCrossFrameId);
        }
    }

    // Aggregate multi-chunk step fuel check (closes 64x fuel overrun!)
    let total_step_fuel = meta
        .max_chunks
        .checked_mul(static_fuel)
        .ok_or(VerifyErrorV2::FuelArithmeticOverflow)?;
    if total_step_fuel > meta.step_fuel_cap {
        return Err(VerifyErrorV2::StepFuelOverrun);
    }
    Ok(total_step_fuel)
}

/// Quarantine state widened to u64 with saturating_add (closes u32 wrap near u32::MAX!).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuarantineStateV2 {
    pub quarantined_until_tick: u64,
}

impl QuarantineStateV2 {
    #[inline]
    pub fn quarantine(&mut self, current_tick: u64, duration_ticks: u64) {
        self.quarantined_until_tick = current_tick.saturating_add(duration_ticks);
    }

    #[inline]
    pub fn is_quarantined(&self, current_tick: u64) -> bool {
        current_tick < self.quarantined_until_tick
    }
}

// Compile-time ABI layout proofs for W17
const _: () = assert!(ABI_V2_WINDOW_BYTES == 1152);
const _: () = assert!(ABI_V2_OUTPUT_BYTES == 768);
const _: () = assert!(size_of::<DirtyLineBitmapMl>() == 656);
const _: () = assert!(size_of::<DirtyLineBitmapDa>() == 8320);
const _: () = assert!(size_of::<SimKernelOp>() == 8);

fn make_valid_kernel() -> [SimKernelOp; 13] {
    [
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 11 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 0, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 1, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VLOAD_U32, dst: 2, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_VLOOKUP_TABLE, dst: 3, a: 1, b: 2, imm32: 0 },
        SimKernelOp { op: OP_VCMP_GT, dst: 0, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VSKIP_IF_MASK_ZERO, dst: 0, a: 0, b: 0, imm32: 2 },
        // Skipped basic block has its own fuel block
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 1 },
        SimKernelOp { op: OP_VADD_F32, dst: 0, a: 0, b: 3, imm32: 0 },
        // Post-skip merge target starts a fresh basic block with its own fuel block
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 3 },
        SimKernelOp { op: OP_VMUL_F32, dst: 4, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VSTORE_F32, dst: 4, a: 0, b: 2, imm32: 0 },
        SimKernelOp { op: OP_HALT, dst: 0, a: 0, b: 0, imm32: 0 },
    ]
}

fn make_exploit_vskip_fuel_bypass() -> [SimKernelOp; 9] {
    [
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 5 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 0, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 1, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VCMP_GT, dst: 0, a: 0, b: 1, imm32: 0 },
        // VSKIP skips an OP_VFUEL_BLOCK(100) trying to leak its budget across the merge!
        SimKernelOp { op: OP_VSKIP_IF_MASK_ZERO, dst: 0, a: 0, b: 0, imm32: 1 },
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 100 },
        // Merge target with NO fresh OP_VFUEL_BLOCK: must be rejected with ForgedFuelBlock!
        SimKernelOp { op: OP_VMUL_F32, dst: 0, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VSTORE_F32, dst: 0, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_HALT, dst: 0, a: 0, b: 0, imm32: 0 },
    ]
}

fn make_exploit_loop_backedge_type_escape() -> [SimKernelOp; 9] {
    [
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 4 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 0, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 1, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VLOOP_BEGIN, dst: 0, a: 0, b: 0, imm32: 2 },
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 3 },
        SimKernelOp { op: OP_VADD_F32, dst: 0, a: 0, b: 1, imm32: 0 },
        // Overwrites loop-entry F32 reg r1 with U32 before back-edge!
        SimKernelOp { op: OP_VLOAD_U32, dst: 1, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_VLOOP_END, dst: 0, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_HALT, dst: 0, a: 0, b: 0, imm32: 0 },
    ]
}

fn make_exploit_post_halt_bypass() -> [SimKernelOp; 8] {
    [
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 5 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 0, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 1, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VCMP_GT, dst: 0, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VSKIP_IF_MASK_ZERO, dst: 0, a: 0, b: 0, imm32: 1 },
        SimKernelOp { op: OP_HALT, dst: 0, a: 0, b: 0, imm32: 0 },
        // Unmetered post-HALT payload reached via VSKIP!
        SimKernelOp { op: OP_VMUL_F32, dst: 0, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VSTORE_F32, dst: 0, a: 0, b: 0, imm32: 0 },
    ]
}

fn make_exploit_vskip_uninit_reg() -> [SimKernelOp; 10] {
    [
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 5 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 0, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_VLOAD_F32, dst: 1, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VCMP_GT, dst: 0, a: 0, b: 1, imm32: 0 },
        SimKernelOp { op: OP_VSKIP_IF_MASK_ZERO, dst: 0, a: 0, b: 0, imm32: 2 },
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 2 },
        // r5 ONLY initialized inside skipped region!
        SimKernelOp { op: OP_VLOAD_F32, dst: 5, a: 0, b: 2, imm32: 0 },
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 2 },
        // Reading r5 after skip merges with Uninit!
        SimKernelOp { op: OP_VSTORE_F32, dst: 5, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_HALT, dst: 0, a: 0, b: 0, imm32: 0 },
    ]
}

fn make_exploit_table_oob() -> [SimKernelOp; 5] {
    [
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 10 },
        SimKernelOp { op: OP_VLOAD_U32, dst: 1, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_VLOOKUP_TABLE, dst: 2, a: 9, b: 1, imm32: 0 }, // table 9 >= 4!
        SimKernelOp { op: OP_VSTORE_F32, dst: 2, a: 0, b: 0, imm32: 0 },
        SimKernelOp { op: OP_HALT, dst: 0, a: 0, b: 0, imm32: 0 },
    ]
}

/// `depth` nested empty loops of `iters` iterations and no fuel block.
fn make_exploit_empty_loops(depth: usize, iters: u32) -> Vec<SimKernelOp> {
    let op = |op, imm32| SimKernelOp { op, dst: 0, a: 0, b: 0, imm32 };
    let mut ops = vec![op(OP_VLOOP_BEGIN, iters); depth];
    ops.resize(2 * depth, op(OP_VLOOP_END, 0));
    ops.push(op(OP_HALT, 0));
    ops
}

fn make_exploit_u32_column_oob() -> [SimKernelOp; 3] {
    [
        SimKernelOp { op: OP_VFUEL_BLOCK, dst: 0, a: 0, b: 0, imm32: 2 },
        SimKernelOp { op: OP_VLOAD_U32, dst: 0, a: 0, b: 255, imm32: 0 },
        SimKernelOp { op: OP_HALT, dst: 0, a: 0, b: 0, imm32: 0 },
    ]
}

/// Every hostile program with its limits and the error that v2 must return.
fn hostile_programs() -> Vec<(Vec<SimKernelOp>, SimKernelMeta, VerifyErrorV2)> {
    let ok = SimKernelMeta { max_chunks: 64, step_fuel_cap: 4096, table_slot_count: 4, max_col: 8 };
    // The valid kernel costs 15 per chunk, 960 for 64 chunks. v1 compares 15 with the cap.
    let small_cap = SimKernelMeta { step_fuel_cap: 200, ..ok };
    vec![
        (make_exploit_post_halt_bypass().to_vec(), ok, VerifyErrorV2::PostHaltUnreachableCode),
        (make_exploit_vskip_uninit_reg().to_vec(), ok, VerifyErrorV2::UninitializedReg(5)),
        (make_exploit_vskip_fuel_bypass().to_vec(), ok, VerifyErrorV2::ForgedFuelBlock),
        (make_exploit_loop_backedge_type_escape().to_vec(), ok, VerifyErrorV2::RegTypeMismatch(1)),
        (make_valid_kernel().to_vec(), small_cap, VerifyErrorV2::StepFuelOverrun),
        (make_exploit_table_oob().to_vec(), ok, VerifyErrorV2::TableSlotOutOfBounds),
        (make_exploit_empty_loops(4, 64), ok, VerifyErrorV2::StepFuelOverrun),
        (make_exploit_empty_loops(5, 1), ok, VerifyErrorV2::LoopMismatch),
        (make_exploit_u32_column_oob().to_vec(), ok, VerifyErrorV2::ColOutOfBounds),
    ]
}

pub fn bench_w17_sandbox_verifier() -> KernelReport {
    // Both sides reset the same 320 KiB guest.
    const V2_MEM_LEN: usize = 320 * 1024;
    const NAIVE_MEM_LEN: usize = V2_MEM_LEN;
    const GUESTS_PER_TICK: usize = 8;

    let mut naive_baseline = vec![0u8; NAIVE_MEM_LEN];
    let mut naive_mem = vec![0u8; NAIVE_MEM_LEN];
    let mut v2_data_baseline = vec![0u8; V2_MEM_LEN - ABI_V2_DATA_SPLIT];
    let mut v2_mem = vec![0u8; V2_MEM_LEN];

    let mut rng = SplitMix64::new(0x5A99_1717_0002_0017);
    for (i, b) in naive_baseline[ABI_V2_DATA_SPLIT..].iter_mut().enumerate() {
        *b = ((i.wrapping_mul(31) ^ (i >> 5)) & 0xFF) as u8;
    }
    v2_data_baseline.copy_from_slice(&naive_baseline[ABI_V2_DATA_SPLIT..V2_MEM_LEN]);
    naive_mem.copy_from_slice(&naive_baseline);
    v2_mem[ABI_V2_DATA_SPLIT..].copy_from_slice(&v2_data_baseline);

    // 8 guest mutation traces per tick, INCLUDING unaligned v128.store cross-64B-line writes
    // (0x14BC = 60 mod 64, 0x2FF8 straddling DATA_SPLIT=0x3000) and direct trap-time OUTPUT writes!
    let mut write_sites = [[(0usize, 0usize); 8]; GUESTS_PER_TICK];
    for g in 0..GUESTS_PER_TICK {
        write_sites[g][0] = (0x14BC + g * 128, 16); // unaligned v128 crossing 64 B line!
        write_sites[g][1] = (0x2FF8, 16); // unaligned v128 straddling DATA_SPLIT 0x3000!
        write_sites[g][2] = (0x11A0 + g * 16, 16); // direct trap-time OUTPUT write!
        for k in 3..8 {
            let off = 0x3400 + ((rng.next_u32() as usize) % (V2_MEM_LEN - 0x3500));
            let addr = (off & !3) + 2; // intentionally unaligned
            write_sites[g][k] = (addr, 8);
        }
    }

    // Reset check before the timed arms: no byte of the eight guests may survive.
    let mut tracker = DirtyLineTrackerV2::<80, 2>::new(ABI_V2_SCRATCH_BASE, ABI_V2_DATA_SPLIT, V2_MEM_LEN);
    let mut zero_leak_ok = true;
    for g in 0..GUESTS_PER_TICK {
        for &(addr, width) in &write_sites[g] {
            for b in 0..width {
                v2_mem[addr + b] ^= 0xA5;
            }
            tracker.mark_store_le16(addr, width).expect("a legal store");
        }
        let _ = tracker.reset_warm(&mut v2_mem, &v2_data_baseline);
        // Verify ZERO leaked bytes in [0x1180..0x3000) and exact .data parity in [0x3000..)
        if v2_mem[ABI_V2_OUTPUT_BASE..ABI_V2_DATA_SPLIT]
            .iter()
            .any(|&b| b != 0)
            || v2_mem[ABI_V2_DATA_SPLIT..] != v2_data_baseline[..]
        {
            zero_leak_ok = false;
        }
    }

    // Every hostile program passes the unsound v1 verifier and fails v2 with its own error.
    let valid_ops = make_valid_kernel();
    let exp_halt = make_exploit_post_halt_bypass();
    let exp_vskip = make_exploit_vskip_uninit_reg();
    let exp_tbl = make_exploit_table_oob();
    let meta_ok = SimKernelMeta { max_chunks: 64, step_fuel_cap: 4096, table_slot_count: 4, max_col: 8 };
    let hostile = hostile_programs();
    let v1_accepts = hostile.iter().filter(|(ops, meta, _)| verify_kernel_v1_unsound(meta, ops).is_ok()).count();
    let v2_rejects = hostile.iter().filter(|(ops, meta, want)| verify_kernel_v2(meta, ops) == Err(*want)).count();
    let redteam_ok = verify_kernel_v2(&meta_ok, &valid_ops).is_ok()
        && v1_accepts == hostile.len()
        && v2_rejects == hostile.len();

    let mut q_v2 = QuarantineStateV2::default();
    let near_u32_max: u64 = (u32::MAX as u64) - 10;
    q_v2.quarantine(near_u32_max, 60);
    let quarantine_ok = q_v2.is_quarantined(near_u32_max + 20)
        && !q_v2.is_quarantined(near_u32_max + 60);

    // Base: full reset of 8 guests. The host copies the hot-to-board window on both sides, so neither
    // side counts it.
    let mut naive_work = 0u64;
    let mut naive_reset = 0u64;
    let (base_us, _base_res) = measure_us(3, 16, || {
        let mut acc = 0u64;
        let mut bytes_touched = 0u64;
        let mut lines_wiped = 0u64;
        for g in 0..GUESTS_PER_TICK {
            for &(addr, width) in &write_sites[g] {
                for b in 0..width {
                    naive_mem[addr + b] ^= 0xA5;
                }
            }
            naive_mem[ABI_V2_OUTPUT_BASE..ABI_V2_DATA_SPLIT].fill(0);
            naive_mem[ABI_V2_DATA_SPLIT..]
                .copy_from_slice(&naive_baseline[ABI_V2_DATA_SPLIT..]);
            let reset_b = (NAIVE_MEM_LEN - ABI_V2_OUTPUT_BASE) as u64;
            bytes_touched += reset_b;
            lines_wiped += reset_b >> 6;
            acc = mix_u64(acc, naive_mem[ABI_V2_DATA_SPLIT + g] as u64);
        }
        acc = mix_u64(acc, verify_kernel_v1_unsound(&meta_ok, &valid_ops).unwrap_or(0) as u64);
        naive_reset = bytes_touched;
        naive_work = lines_wiped;
        black_box_u64(acc)
    });

    // v2: tracked reset of the same guests, plus the v2 verifier over four programs.
    let mut v2_work = 0u64;
    let mut v2_reset = 0u64;
    let mut v2_digest = 0u64;
    let (v2_us, _v2_res) = measure_us(3, 16, || {
        let mut acc = 0u64;
        let mut bytes_touched = 0u64;
        let mut lines_wiped = 0u64;
        for g in 0..GUESTS_PER_TICK {
            for &(addr, width) in &write_sites[g] {
                for b in 0..width {
                    v2_mem[addr + b] ^= 0xA5;
                }
                tracker.mark_store_le16(addr, width).expect("a legal store");
            }
            let (copied, spans) = tracker.reset_warm(&mut v2_mem, &v2_data_baseline);
            bytes_touched += copied as u64;
            lines_wiped += ((copied + 63) >> 6) as u64;
            acc = mix_u64(acc, (copied as u64) ^ ((spans as u64) << 24));
        }
        acc = mix_u64(acc, verify_kernel_v2(&meta_ok, &valid_ops).unwrap_or(0) as u64);
        acc = mix_u64(acc, verify_kernel_v2(&meta_ok, &exp_halt).is_err() as u64);
        acc = mix_u64(acc, verify_kernel_v2(&meta_ok, &exp_vskip).is_err() as u64);
        acc = mix_u64(acc, verify_kernel_v2(&meta_ok, &exp_tbl).is_err() as u64);
        v2_reset = bytes_touched;
        v2_work = lines_wiped;
        v2_digest = acc;
        black_box_u64(acc)
    });

    // The tracked reset and the full reset leave the same bytes.
    let reset_mem_parity =
        v2_mem[ABI_V2_OUTPUT_BASE..V2_MEM_LEN] == naive_mem[ABI_V2_OUTPUT_BASE..V2_MEM_LEN];
    let invariant_ok = zero_leak_ok && redteam_ok && quarantine_ok && reset_mem_parity;
    let digest = mix_u64(v2_digest, fnv1a64(&v2_mem[ABI_V2_OUTPUT_BASE..ABI_V2_SCRATCH_BASE + 128]));
    // Resident memory. Bytes rewritten per tick are traffic and go into the notes.
    let naive_bytes = NAIVE_MEM_LEN as u64;
    let v2_bytes = (V2_MEM_LEN + size_of::<DirtyLineBitmapMl>()) as u64;

    KernelReport {
        id: "W17",
        name: "dualvm_sandbox_cfg_verify_v2",
        subsystem: "D32/D35 Dual-VM Sandbox & Verifier",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: naive_work,
        v2_work,
        work_reduction_pct: reduction_pct(naive_work as f64, v2_work as f64),
        baseline_bytes: naive_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(naive_bytes as f64, v2_bytes as f64),
        digest,
        invariant_ok,
        notes: format!(
            "dirty-line bitmap={}B, ABI={}B, v128+trap zero_leak={}, mem_parity={}, hostile programs rejected {}/{} (v1 accepts {}), u64_quarantine={}, reset_bytes_per_tick={}->{}",
            size_of::<DirtyLineBitmapMl>(),
            ABI_V2_WINDOW_BYTES,
            zero_leak_ok,
            reset_mem_parity,
            v2_rejects,
            hostile.len(),
            v1_accepts,
            quarantine_ok,
            naive_reset,
            v2_reset,
        ),
    }
}

// ============================================================================
// W18 · morton_parallel_lockstep_v2 (D24/D25 Parallel Lockstep & LOD Bridge)
// ============================================================================

/// 32 × 32 2D Morton chunk grid = 1,024 chunks × 64 lanes = 65,536 citizens (DA scale).
pub const MORTON_GRID_DIM: usize = 32;
pub const MORTON_CHUNKS: usize = MORTON_GRID_DIM * MORTON_GRID_DIM; // 1,024
pub const LANES_PER_CHUNK: usize = 64;
/// 32 districts of 32 Morton-consecutive chunks.
#[inline]
pub const fn district_of_chunk(chunk_idx: usize) -> usize {
    chunk_idx >> 5
}
pub const TOTAL_CITIZENS: usize = MORTON_CHUNKS * LANES_PER_CHUNK; // 65,536
// This private fixture has one 32-unit, one-item transfer at most per citizen.
// Its source and destination are 16-bit addresses, including 65,535. Never
// compress a general SimCmd32 or a 100k profile with this specialization.
const _: () = assert!(TOTAL_CITIZENS == 1 << 16);
const DEST_BUCKETS: usize = TOTAL_CITIZENS / 16;

/// 2D Morton-Ordered 64-Citizen SoA hot chunk (1,024 B EXACT, L1D-resident!).
#[repr(C, align(64))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ChunkSoA64 {
    /// 256 B: persistent citizen IDs (0 = unoccupied).
    pub ids: [u32; LANES_PER_CHUNK],
    /// 512 B: packed [wealth_q16: u32 (0..32) | stock_qty: u16 (32..48) | need_q8: u8 (48..56) | flags: u8 (56..64)].
    pub needs_wealth: [u64; LANES_PER_CHUNK],
    /// 256 B: packed [morton_xy: u16 (0..16) | venue_id: u12 (16..28) | reserved 0 (28..32)].
    /// The district is `district_of_chunk(chunk_idx)` and is never stored per citizen.
    pub venue_links: [u32; LANES_PER_CHUNK],
}

impl ChunkSoA64 {
    #[inline]
    pub fn pack_nw(wealth_q16: u32, stock_qty: u16, need_q8: u8, flags: u8) -> u64 {
        (wealth_q16 as u64)
            | ((stock_qty as u64) << 32)
            | ((need_q8 as u64) << 48)
            | ((flags as u64) << 56)
    }

    #[inline]
    pub fn unpack_nw(nw: u64) -> (u32, u16, u8, u8) {
        (
            (nw & 0xFFFF_FFFF) as u32,
            ((nw >> 32) & 0xFFFF) as u16,
            ((nw >> 48) & 0xFF) as u8,
            ((nw >> 56) & 0xFF) as u8,
        )
    }
}

/// Associative & Commutative 256-byte lattice hash (LtHashSim256, 256 B EXACT).
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LtHashSim256 {
    pub lanes: [u32; 64],
}

impl LtHashSim256 {
    #[inline]
    pub fn zero() -> Self {
        Self { lanes: [0u32; 64] }
    }

    /// Associative and commutative fold across arbitrary worker counts W in {1, 2, 4, 8}.
    #[inline]
    pub fn add_assign(&mut self, rhs: &Self) {
        for i in 0..64 {
            self.lanes[i] = self.lanes[i].wrapping_add(rhs.lanes[i]);
        }
    }

    #[inline]
    pub fn fold_chunk(&mut self, chunk_idx: usize, chunk: &ChunkSoA64) {
        for lane in 0..64 {
            self.lanes[lane] = self.lanes[lane].wrapping_add(Self::lane_term(chunk_idx, chunk, lane));
        }
    }

    #[inline]
    fn lane_term(chunk_idx: usize, chunk: &ChunkSoA64, lane: usize) -> u32 {
        let k = ((chunk_idx as u64) << 32) | chunk.ids[lane] as u64;
        let h = mix_u64(mix_u64(k, chunk.needs_wealth[lane]), chunk.venue_links[lane] as u64);
        (h ^ (h >> 32)) as u32
    }

    pub fn finalize_u64(&self) -> u64 {
        let mut bytes = [0u8; 256];
        for i in 0..64 {
            let b = self.lanes[i].to_le_bytes();
            bytes[i * 4..i * 4 + 4].copy_from_slice(&b);
        }
        fnv1a64(&bytes)
    }
}

/// Private transfer record between two citizens of any two chunks (32 B). It is not the host command
/// `SimCmd32`, which has another layout.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChunkXferDelta32 {
    pub sort_key: u64,
    pub src_chunk_lane: u32,
    pub dst_chunk_lane: u32,
    pub wealth_delta_q16: i32,
    pub stock_delta: i16,
    pub kind: u16,
    pub epoch_tag: u32,
    pub _pad: u32,
}

/// Legacy naive 64 B AoS citizen struct (4x larger hot footprint than 16 B/citizen ChunkSoA64!).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct CitizenAos64 {
    pub id: u32,
    pub wealth_q16: u32,
    pub stock_qty: u16,
    pub need_q8: u8,
    pub flags: u8,
    pub venue_link: u32,
    pub cold_pad: [u32; 12], // 48 B cold biography/portrait/social fields dragged into cache
}

/// Double-Entry Conservation-Locked L4 Meso Cohort Pool (32 districts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MesoCohortRow {
    pub pop_count: u64,
    pub total_wealth_q16: u64,
    pub total_stock_qty: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConservationTotals {
    pub citizens: u128,
    pub wealth_q16: u128,
    pub stock_qty: u128,
}

// Compile-time ABI layout proofs for W18
const _: () = assert!(size_of::<ChunkSoA64>() == 1024);
const _: () = assert!(size_of::<LtHashSim256>() == 256);
const _: () = assert!(size_of::<ChunkXferDelta32>() == 32);
const _: () = assert!(size_of::<CitizenAos64>() == 64);

/// 2D Morton bit-interleaving encode/decode for the 32×32 chunk grid.
#[inline]
pub fn morton2d_encode(x: u16, y: u16) -> u32 {
    let part = |v: u16| -> u32 {
        let mut n = v as u32;
        n = (n | (n << 8)) & 0x00FF_00FF;
        n = (n | (n << 4)) & 0x0F0F_0F0F;
        n = (n | (n << 2)) & 0x3333_3333;
        n = (n | (n << 1)) & 0x5555_5555;
        n
    };
    part(x) | (part(y) << 1)
}

#[inline]
pub fn morton2d_decode(code: u32) -> (u16, u16) {
    let compact = |mut n: u32| -> u16 {
        n &= 0x5555_5555;
        n = (n | (n >> 1)) & 0x3333_3333;
        n = (n | (n >> 2)) & 0x0F0F_0F0F;
        n = (n | (n >> 4)) & 0x00FF_00FF;
        n = (n | (n >> 8)) & 0x0000_FFFF;
        n as u16
    };
    (compact(code), compact(code >> 1))
}

/// Pure deterministic citizen step rule (identical for AoS serial and Morton SoA parallel!).
#[inline]
fn step_citizen_pure(
    id: u32,
    wealth_q16: u32,
    stock_qty: u16,
    need_q8: u8,
    flags: u8,
    venue_link: u32,
    venue_tariffs: &[u32; 64],
    nbr_avg_wealth: u32,
) -> (u32, u16, u8, u8, Option<(u32, i32, i16)>) {
    if (flags & 4) == 0 || id == 0 {
        return (wealth_q16, stock_qty, need_q8, flags, None);
    }
    let venue = ((venue_link >> 16) & 63) as usize;
    let tariff = venue_tariffs[venue];

    // Deterministic fixed-point production / consumption step (0 FMA, 0 float)
    let mut w = wealth_q16;
    let mut s = stock_qty;
    let mut n = need_q8;

    // 16-step deterministic trade/craft/need/tax micro-kernel (pure integer, 0 FMA, 0 float)
    let mut mix = (id ^ venue_link).wrapping_mul(0x9E37_79B9);
    for r in 0..16u32 {
        mix = mix.wrapping_mul(0x85EB_CA6B).rotate_left(13) ^ tariff ^ r;
        let wage = 16 + ((mix ^ nbr_avg_wealth) & 63);
        let cost = 12 + ((tariff.wrapping_add(r * 7)) & 31);
        w = w.saturating_add(wage).saturating_sub(cost);
        if (mix & 3) == 0 && s < 60_000 {
            s = s.saturating_add(1);
        } else if (mix & 7) == 5 && s > 1 {
            s = s.saturating_sub(1);
        }
        let delta_n = ((mix >> 8) & 3) as u8;
        n = n.saturating_add(delta_n).min(250);
    }
    // Emit deterministic cross-chunk transfer for every 16th citizen
    let cmd = if (id & 15) == 7 && w >= 64 && s >= 2 {
        let dst_chunk = venue_link.wrapping_add(id >> 4) & (MORTON_CHUNKS as u32 - 1);
        let dst_lane = ((id.wrapping_mul(13)) & 63) as u32;
        let dst_cl = (dst_chunk << 6) | dst_lane;
        Some((dst_cl, 32i32, 1i16))
    } else {
        None
    };
    (w, s, n, flags, cmd)
}

/// One bit per source. For this rule id % 16 = 7 implies dst % 16 = 11
/// (7 * 13 mod 16). This leaves exactly 4,096 possible destination buckets.
/// Prepend sources in reverse address order to obtain stable (dst, src)
/// order, without atomics, per-chunk quotas, general records or sort scratch.
struct LockstepWorkspace {
    emit: Vec<u64>,
    head: Vec<u16>,
    occupied: [u64; DEST_BUCKETS / 64],
    link: Vec<u16>,
    worker_hashes: [LtHashSim256; 8],
}

impl LockstepWorkspace {
    fn new() -> Self {
        Self {
            emit: vec![0; MORTON_CHUNKS],
            head: vec![0; DEST_BUCKETS],
            occupied: [0; DEST_BUCKETS / 64],
            link: vec![0; TOTAL_CITIZENS],
            worker_hashes: [LtHashSim256::zero(); 8],
        }
    }

    fn bytes(&self) -> usize {
        size_of_val(&self.emit[..]) + size_of_val(&self.head[..])
            + size_of_val(&self.occupied) + size_of_val(&self.link[..])
            + size_of_val(&self.worker_hashes)
    }

    fn gather(&mut self, opening: &[ChunkSoA64]) {
        self.occupied.fill(0);
        for c in (0..MORTON_CHUNKS).rev() {
            let mut mask = self.emit[c];
            while mask != 0 {
                let lane = 63 - mask.leading_zeros() as usize;
                mask ^= 1 << lane;
                let src = ((c << 6) | lane) as u16;
                let id = opening[c].ids[lane];
                let venue = opening[c].venue_links[lane];
                let dc = venue.wrapping_add(id >> 4) as usize & (MORTON_CHUNKS - 1);
                let dl = (id.wrapping_mul(13) & 63) as usize;
                debug_assert_eq!(dl & 15, 11);
                let bucket = (dc << 2) | (dl >> 4);
                let word = &mut self.occupied[bucket >> 6];
                let bit = 1u64 << (bucket & 63);
                // A self link terminates a list. All 65,536 source addresses are legal.
                self.link[src as usize] = if *word & bit == 0 { src } else { self.head[bucket] };
                self.head[bucket] = src;
                *word |= bit;
            }
        }
    }

    #[inline]
    fn drain_in_order(&self, mut apply: impl FnMut(usize, usize)) -> u64 {
        let mut n = 0;
        for (word, &bits) in self.occupied.iter().enumerate() {
            let mut mask = bits;
            while mask != 0 {
                let bucket = word * 64 + mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let dst = (bucket << 4) | 11;
                let mut src = self.head[bucket] as usize;
                loop {
                    apply(src, dst);
                    n += 1;
                    let next = self.link[src] as usize;
                    if src == next { break; }
                    src = next;
                }
            }
        }
        n
    }
}

/// Scoped threads model the host dispatch here. They include OS spawn cost
/// and do not establish a shipping allocation-free worker-pool gate.
fn step_morton_parallel_lockstep(
    workers: usize,
    opening: &[ChunkSoA64],
    next: &mut [ChunkSoA64],
    venue_tariffs: &[u32; 64],
    ws: &mut LockstepWorkspace,
) -> (LtHashSim256, u64) {
    assert!((1..=8).contains(&workers));
    assert_eq!((opening.len(), next.len()), (MORTON_CHUNKS, MORTON_CHUNKS));
    let active_hashes = &mut ws.worker_hashes[..workers];

    std::thread::scope(|s| {
        let mut next_rem = &mut next[..];
        let mut emit_rem = &mut ws.emit[..];
        let mut hash_rem = &mut active_hashes[..];

        for w_idx in 0..workers {
            let chunk_start = w_idx * MORTON_CHUNKS / workers;
            let chunks_per_worker = (w_idx + 1) * MORTON_CHUNKS / workers - chunk_start;
            let (out_slice, rest_next) = next_rem.split_at_mut(chunks_per_worker);
            next_rem = rest_next;
            let (emit, rest_emit) = emit_rem.split_at_mut(chunks_per_worker);
            emit_rem = rest_emit;
            let (hash_slot, rest_hash) = hash_rem.split_at_mut(1);
            hash_rem = rest_hash;

            let mut work_fn = move || {
                let mut local_hash = LtHashSim256::zero();

                for local_c in 0..chunks_per_worker {
                    let c = chunk_start + local_c;
                    let src_c = &opening[c];
                    let dst_c = &mut out_slice[local_c];
                    // Fair 2-sample spatial neighbor aggregate (matches AoS 1:1 with zero artificial work!)
                    let nbr_c = &opening[(c + 1) & (MORTON_CHUNKS - 1)];
                    let nbr_w0 = (nbr_c.needs_wealth[0] & 0xFFFF_FFFF) as u32;
                    let nbr_w1 = (nbr_c.needs_wealth[32] & 0xFFFF_FFFF) as u32;
                    let nbr_avg = (nbr_w0 >> 1).wrapping_add(nbr_w1 >> 1);

                    let mut mask = 0u64;

                    let mut grp = 0usize;
                    while grp < LANES_PER_CHUNK {
                        for k in 0..4usize {
                            let lane = grp + k;
                            let id = src_c.ids[lane];
                            let (mut w, mut st, mut nd, fl) =
                                ChunkSoA64::unpack_nw(src_c.needs_wealth[lane]);
                            let vl = src_c.venue_links[lane];
                            dst_c.ids[lane] = id;
                            dst_c.venue_links[lane] = vl;
                            if (fl & 4) == 0 || id == 0 {
                                dst_c.needs_wealth[lane] = ChunkSoA64::pack_nw(w, st, nd, fl);
                                continue;
                            }
                            let venue = ((vl >> 16) & 63) as usize;
                            let tariff = venue_tariffs[venue];
                            let mut mix = (id ^ vl).wrapping_mul(0x9E37_79B9);
                            for r in 0..16u32 {
                                mix = mix.wrapping_mul(0x85EB_CA6B).rotate_left(13) ^ tariff ^ r;
                                let wage = 16 + ((mix ^ nbr_avg) & 63);
                                let cost = 12 + ((tariff.wrapping_add(r * 7)) & 31);
                                w = w.saturating_add(wage).saturating_sub(cost);
                                // Branchless stock update: (mix & 3)==0 and (mix & 7)==5 are mutually exclusive
                                let inc = u16::from((mix & 3) == 0 && st < 60_000);
                                let dec = u16::from((mix & 7) == 5 && st > 1);
                                st = st + inc - dec;
                                let delta_n = ((mix >> 8) & 3) as u8;
                                let n_sum = (nd as u16) + (delta_n as u16);
                                nd = if n_sum > 250 { 250 } else { n_sum as u8 };
                            }
                            dst_c.needs_wealth[lane] = ChunkSoA64::pack_nw(w, st, nd, fl);
                            if (id & 15) == 7 && w >= 64 && st >= 2 {
                                mask |= 1u64 << lane;
                            }
                        }
                        grp += 4;
                    }
                    emit[local_c] = mask;
                    local_hash.fold_chunk(c, dst_c);
                }
                hash_slot[0] = local_hash;
            };

            // Execute the last slice on the calling thread to eliminate 1 OS thread spawn!
            if w_idx + 1 == workers {
                work_fn();
            } else {
                s.spawn(work_fn);
            }
        }
    });

    let mut total_hash = LtHashSim256::zero();
    for hash in &ws.worker_hashes[..workers] {
        total_hash.add_assign(hash);
    }
    ws.gather(opening);
    let total_cmds = ws.drain_in_order(|src, dst| {
        let (sc, sl) = (src >> 6, src & 63);
        let (dc, dl) = (dst >> 6, dst & 63);
        if src == dst || next[dc].ids[dl] == 0 {
            return;
        }
        let (sw, ss, sn, sf) = ChunkSoA64::unpack_nw(next[sc].needs_wealth[sl]);
        let (dw, ds, dn, df) = ChunkSoA64::unpack_nw(next[dc].needs_wealth[dl]);
        // Every source was eligible after its local update and has one
        // outbound command. Earlier inbound credits cannot reduce its funds.
        let (transfer_w, transfer_s) = (32, 1);
        debug_assert!(sw >= transfer_w && ss >= transfer_s);
        if (sf & 4) != 0
            && (df & 4) != 0
            && dw.checked_add(transfer_w).is_some()
            && ds.checked_add(transfer_s).is_some()
        {
            for (c, l) in [(sc, sl), (dc, dl)] {
                total_hash.lanes[l] = total_hash.lanes[l].wrapping_sub(LtHashSim256::lane_term(c, &next[c], l));
            }
            next[sc].needs_wealth[sl] = ChunkSoA64::pack_nw(sw - transfer_w, ss - transfer_s, sn, sf);
            next[dc].needs_wealth[dl] = ChunkSoA64::pack_nw(dw + transfer_w, ds + transfer_s, dn, df);
            for (c, l) in [(sc, sl), (dc, dl)] {
                total_hash.lanes[l] = total_hash.lanes[l].wrapping_add(LtHashSim256::lane_term(c, &next[c], l));
            }
        }
    });

    // Work proxy, not bus traffic: input and output 64-byte state lines,
    // two neighbour samples per chunk, one visit per canonical transfer.
    (total_hash, (MORTON_CHUNKS as u64) * 34 + total_cmds)
}

/// Compute exact global conservation totals across L4 MesoCohortPool + L0 ChunkSoA64.
pub fn compute_conservation_totals(
    meso: &[MesoCohortRow],
    chunks: &[ChunkSoA64],
) -> ConservationTotals {
    let mut citizens = 0u128;
    let mut wealth_q16 = 0u128;
    let mut stock_qty = 0u128;
    for m in meso {
        citizens += m.pop_count as u128;
        wealth_q16 += m.total_wealth_q16 as u128;
        stock_qty += m.total_stock_qty as u128;
    }
    for c in chunks {
        for lane in 0..LANES_PER_CHUNK {
            let (w, s, _, fl) = ChunkSoA64::unpack_nw(c.needs_wealth[lane]);
            if (fl & 4) != 0 && c.ids[lane] != 0 {
                citizens += 1;
                wealth_q16 += w as u128;
                stock_qty += s as u128;
            }
        }
    }
    ConservationTotals {
        citizens,
        wealth_q16,
        stock_qty,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LodRefusal {
    LaneOccupied,
    LaneEmpty,
    CohortEmpty,
    InvalidAddress,
    InvalidId,
    InvalidImage,
    DuplicateId,
    MemberNotStaged,
    DistrictMismatch,
    Capacity,
    BalanceOverflow,
}

/// Exact state for one individually owned exception to a district aggregate.
/// Other biography, service tickets and ancestry stay with their external
/// owner. This fixture never synthesizes a person by dividing cohort totals.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LodMember16 {
    pub id: u32,
    pub venue_link: u32,
    pub needs_wealth: u64,
}
const _: () = assert!(size_of::<LodMember16>() == 16);

impl LodMember16 {
    fn read(chunk: &ChunkSoA64, lane: usize) -> Self {
        Self {
            id: chunk.ids[lane],
            venue_link: chunk.venue_links[lane],
            needs_wealth: chunk.needs_wealth[lane],
        }
    }

    fn write(self, chunk: &mut ChunkSoA64, lane: usize) {
        chunk.ids[lane] = self.id;
        chunk.venue_links[lane] = self.venue_link;
        chunk.needs_wealth[lane] = self.needs_wealth;
    }

    fn validate(self, chunks: usize) -> Result<usize, LodRefusal> {
        if self.id == 0 || self.id == u32::MAX {
            return Err(LodRefusal::InvalidId);
        }
        let c = (self.venue_link & 0xffff) as usize;
        if c >= chunks || self.venue_link >> 28 != 0 || self.needs_wealth >> 56 & 4 == 0 {
            return Err(LodRefusal::InvalidImage);
        }
        Ok(c)
    }
}

/// The meso totals include the staged members. These are a sorted, sparse,
/// caller-funded journal, never a second population. No mutable access to
/// either owner escapes the bridge until it is released and revalidated.
pub struct LodBridge<'a> {
    meso: &'a mut [MesoCohortRow],
    chunks: &'a mut [ChunkSoA64],
    staged: &'a mut [LodMember16],
    len: usize,
}

impl<'a> LodBridge<'a> {
    /// At activation, validate both owners together. Scratch is one u32 per
    /// hot address and staged member, released before the first transition.
    pub fn bind(
        meso: &'a mut [MesoCohortRow],
        chunks: &'a mut [ChunkSoA64],
        staged: &'a mut [LodMember16],
        len: usize,
        ids: &mut [u32],
    ) -> Result<Self, LodRefusal> {
        if chunks.len() > MORTON_CHUNKS || meso.len() > 32
            || chunks.len() > meso.len() * 32 || staged.len() > TOTAL_CITIZENS
            || len > staged.len() || ids.len() < chunks.len() * 64 + len
        {
            return Err(LodRefusal::Capacity);
        }
        let mut n = 0;
        for (c, chunk) in chunks.iter().enumerate() {
            for lane in 0..64 {
                let member = LodMember16::read(chunk, lane);
                if member == LodMember16::default() { continue; }
                if member.validate(chunks.len())? != c {
                    return Err(LodRefusal::InvalidImage);
                }
                ids[n] = member.id;
                n += 1;
            }
        }
        let mut remainder = [MesoCohortRow::default(); 32];
        remainder[..meso.len()].copy_from_slice(meso);
        for (i, &member) in staged[..len].iter().enumerate() {
            let c = member.validate(chunks.len())?;
            if i > 0 && member.id < staged[i - 1].id {
                return Err(LodRefusal::InvalidImage);
            }
            let row = &mut remainder[district_of_chunk(c)];
            let (w, s, _, _) = ChunkSoA64::unpack_nw(member.needs_wealth);
            row.pop_count = row.pop_count.checked_sub(1).ok_or(LodRefusal::CohortEmpty)?;
            row.total_wealth_q16 = row.total_wealth_q16.checked_sub(w as u64).ok_or(LodRefusal::InvalidImage)?;
            row.total_stock_qty = row.total_stock_qty.checked_sub(s as u64).ok_or(LodRefusal::InvalidImage)?;
            ids[n] = member.id;
            n += 1;
        }
        for row in remainder {
            if row.total_wealth_q16 > row.pop_count.saturating_mul(u32::MAX as u64)
                || row.total_stock_qty > row.pop_count.saturating_mul(u16::MAX as u64)
            {
                return Err(LodRefusal::InvalidImage);
            }
        }
        ids[..n].sort_unstable();
        if ids[..n].windows(2).any(|w| w[0] == w[1]) {
            return Err(LodRefusal::DuplicateId);
        }
        Ok(Self { meso, chunks, staged, len })
    }

    pub fn staged_len(&self) -> usize { self.len }

    pub fn lod_promote_l4_to_l0(&mut self, c: usize, lane: usize, id: u32) -> Result<(), LodRefusal> {
        if id == 0 || id == u32::MAX { return Err(LodRefusal::InvalidId); }
        if c >= self.chunks.len() || lane >= 64 { return Err(LodRefusal::InvalidAddress); }
        if self.chunks[c].ids[lane] != 0 { return Err(LodRefusal::LaneOccupied); }
        let idx = self.staged[..self.len].binary_search_by_key(&id, |m| m.id)
            .map_err(|_| LodRefusal::MemberNotStaged)?;
        let mut member = self.staged[idx];
        if district_of_chunk((member.venue_link & 0xffff) as usize) != district_of_chunk(c) {
            return Err(LodRefusal::DistrictMismatch);
        }
        // The aggregate includes each staged amount exactly once by induction.
        let (w, s, _, _) = ChunkSoA64::unpack_nw(member.needs_wealth);
        let row = &mut self.meso[district_of_chunk(c)];
        row.pop_count -= 1;
        row.total_wealth_q16 -= w as u64;
        row.total_stock_qty -= s as u64;
        member.venue_link = (member.venue_link & 0xffff_0000) | c as u32;
        member.write(&mut self.chunks[c], lane);
        self.staged.copy_within(idx + 1..self.len, idx);
        self.len -= 1;
        self.staged[self.len] = LodMember16::default();
        Ok(())
    }

    pub fn lod_demote_l0_to_l4(&mut self, c: usize, lane: usize) -> Result<(), LodRefusal> {
        if c >= self.chunks.len() || lane >= 64 { return Err(LodRefusal::InvalidAddress); }
        let member = LodMember16::read(&self.chunks[c], lane);
        if member.id == 0 { return Err(LodRefusal::LaneEmpty); }
        if self.len == self.staged.len() { return Err(LodRefusal::Capacity); }
        let row = &mut self.meso[district_of_chunk(c)];
        let (w, s, _, _) = ChunkSoA64::unpack_nw(member.needs_wealth);
        let next = MesoCohortRow {
            pop_count: row.pop_count.checked_add(1).ok_or(LodRefusal::BalanceOverflow)?,
            total_wealth_q16: row.total_wealth_q16.checked_add(w as u64).ok_or(LodRefusal::BalanceOverflow)?,
            total_stock_qty: row.total_stock_qty.checked_add(s as u64).ok_or(LodRefusal::BalanceOverflow)?,
        };
        let idx = self.staged[..self.len].partition_point(|m| m.id < member.id);
        self.staged.copy_within(idx..self.len, idx + 1);
        self.staged[idx] = member;
        self.len += 1;
        *row = next;
        LodMember16::default().write(&mut self.chunks[c], lane);
        Ok(())
    }
}

fn run_lod_conservation_1000(meso: &mut [MesoCohortRow; 32], chunks: &mut [ChunkSoA64]) -> bool {
    let initial = compute_conservation_totals(meso, chunks);
    let mut ids = vec![0; TOTAL_CITIZENS];
    let mut journal = [LodMember16::default(); 500];
    let Ok(mut bridge) = LodBridge::bind(meso, chunks, &mut journal, 0, &mut ids) else { return false; };
    // Demote first, then rehydrate in reverse order. Require *each*
    // original owner, venue, value, need and flag to round-trip.
    for step in 0..500usize {
        let c = (step * 33) & (MORTON_CHUNKS - 1);
        if bridge.lod_demote_l0_to_l4(c, step >> 8).is_err() { return false; }
    }
    if initial != compute_conservation_totals(bridge.meso, bridge.chunks) { return false; }
    for step in (0..500usize).rev() {
        let c = (step * 33) & (MORTON_CHUNKS - 1);
        let lane = step >> 8;
        let id = (c * 64 + lane + 1) as u32;
        if bridge.lod_promote_l4_to_l0(c, lane, id).is_err() { return false; }
    }
    bridge.staged_len() == 0 && initial == compute_conservation_totals(bridge.meso, bridge.chunks)
}

fn build_w18_initial_world() -> (Vec<ChunkSoA64>, Vec<CitizenAos64>, [u32; 64]) {
    let mut rng = SplitMix64::new(0x5A99_1818_0003_0018);
    let mut venue_tariffs = [0u32; 64];
    for v in 0..64 {
        venue_tariffs[v] = 8 + (rng.next_u32() & 63);
    }

    let mut chunks = vec![
        ChunkSoA64 {
            ids: [0; LANES_PER_CHUNK],
            needs_wealth: [0; LANES_PER_CHUNK],
            venue_links: [0; LANES_PER_CHUNK],
        };
        MORTON_CHUNKS
    ];
    let mut aos = vec![
        CitizenAos64 {
            id: 0,
            wealth_q16: 0,
            stock_qty: 0,
            need_q8: 0,
            flags: 0,
            venue_link: 0,
            cold_pad: [0; 12],
        };
        TOTAL_CITIZENS
    ];

    // Populate 32×32 spatial chunks in exact 2D Morton order (65,536 citizens)
    for y in 0..MORTON_GRID_DIM as u16 {
        for x in 0..MORTON_GRID_DIM as u16 {
            let m = morton2d_encode(x, y) as usize;
            for lane in 0..LANES_PER_CHUNK {
                let global_idx = (m << 6) | lane;
                let id = (global_idx as u32) + 1;
                let w = 256 + (rng.next_u32() & 0x3FFF);
                let st = 4 + ((rng.next_u32() & 0x1F) as u16);
                let nd = (rng.next_u32() & 0x3F) as u8;
                let fl = 4u8; // active
                let venue = (rng.next_u32() & 63) as u32;
                let vl = (m as u32) | (venue << 16);

                chunks[m].ids[lane] = id;
                chunks[m].needs_wealth[lane] = ChunkSoA64::pack_nw(w, st, nd, fl);
                chunks[m].venue_links[lane] = vl;

                aos[global_idx] = CitizenAos64 {
                    id,
                    wealth_q16: w,
                    stock_qty: st,
                    need_q8: nd,
                    flags: fl,
                    venue_link: vl,
                    cold_pad: [id; 12],
                };
            }
        }
    }

    (chunks, aos, venue_tariffs)
}

fn chunks_memcmp_eq(a: &[ChunkSoA64], b: &[ChunkSoA64]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for i in 0..a.len() {
        if a[i] != b[i] {
            return false;
        }
    }
    true
}

/// Independent serial specification: scalar rule, one unconstrained packed
/// key per source and a comparison sort, independent of the destination map.
fn step_aos(
    opening_aos: &[CitizenAos64],
    aos_next: &mut [CitizenAos64],
    venue_tariffs: &[u32; 64],
    base_cmds: &mut [u32],
) -> (LtHashSim256, usize) {
    let aos_term = |idx: usize, a: &CitizenAos64| -> u32 {
        let k = (((idx >> 6) as u64) << 32) | a.id as u64;
        let nw = ChunkSoA64::pack_nw(a.wealth_q16, a.stock_qty, a.need_q8, a.flags);
        let h = mix_u64(mix_u64(k, nw), a.venue_link as u64);
        (h ^ (h >> 32)) as u32
    };
    let mut hash = LtHashSim256::zero();
    let mut n = 0usize;
    for chunk_i in 0..MORTON_CHUNKS {
        let nbr_base = ((chunk_i + 1) & (MORTON_CHUNKS - 1)) << 6;
        let nbr_avg = (opening_aos[nbr_base].wealth_q16 >> 1)
            .wrapping_add(opening_aos[nbr_base + 32].wealth_q16 >> 1);
        for lane in 0..LANES_PER_CHUNK {
            let idx = (chunk_i << 6) | lane;
            let c = opening_aos[idx];
            let (w, s, nd, fl, cmd) = step_citizen_pure(
                c.id, c.wealth_q16, c.stock_qty, c.need_q8, c.flags, c.venue_link, venue_tariffs, nbr_avg,
            );
            aos_next[idx] = CitizenAos64 { wealth_q16: w, stock_qty: s, need_q8: nd, flags: fl, ..c };
            hash.lanes[lane] = hash.lanes[lane].wrapping_add(aos_term(idx, &aos_next[idx]));
            if let Some((dst, wd, sd)) = cmd {
                debug_assert_eq!((wd, sd), (32, 1));
                base_cmds[n] = (dst << 16) | idx as u32;
                n += 1;
            }
        }
    }
    // Unique keys: sort order is total even on ties in destination.
    base_cmds[..n].sort_unstable();
    for &cmd in &base_cmds[..n] {
        let (si, di) = ((cmd & 0xffff) as usize, (cmd >> 16) as usize);
        if si == di || aos_next[di].id == 0 {
            continue;
        }
        let tw = 32.min(aos_next[si].wealth_q16);
        let ts = 1.min(aos_next[si].stock_qty);
        if (aos_next[si].flags & 4) != 0
            && (aos_next[di].flags & 4) != 0
            && aos_next[di].wealth_q16.checked_add(tw).is_some()
            && aos_next[di].stock_qty.checked_add(ts).is_some()
        {
            for i in [si, di] {
                hash.lanes[i & 63] = hash.lanes[i & 63].wrapping_sub(aos_term(i, &aos_next[i]));
            }
            aos_next[si].wealth_q16 -= tw;
            aos_next[si].stock_qty -= ts;
            aos_next[di].wealth_q16 += tw;
            aos_next[di].stock_qty += ts;
            for i in [si, di] {
                hash.lanes[i & 63] = hash.lanes[i & 63].wrapping_add(aos_term(i, &aos_next[i]));
            }
        }
    }
    (hash, n)
}

pub fn bench_w18_parallel_lockstep() -> KernelReport {
    let (opening_chunks, opening_aos, venue_tariffs) = build_w18_initial_world();

    // One reference image + one reusable output, including ragged partitions.
    let mut ws = LockstepWorkspace::new();
    let mut next_w1 = opening_chunks.clone();
    let mut v2_next = opening_chunks.clone();
    let reference = step_morton_parallel_lockstep(1, &opening_chunks, &mut next_w1, &venue_tariffs, &mut ws);
    let w_bit_exact = (2..=8).all(|workers| {
        step_morton_parallel_lockstep(workers, &opening_chunks, &mut v2_next, &venue_tariffs, &mut ws)
            == reference && chunks_memcmp_eq(&next_w1, &v2_next)
    });

    // 2. Verify 0 citizen/wealth/item drift across 1,000 L4<->L0 promotions/demotions
    let mut meso = [MesoCohortRow {
        pop_count: 1_000,
        total_wealth_q16: 500_000,
        total_stock_qty: 12_000,
    }; 32];
    let mut lod_chunks = opening_chunks.clone();
    let original_meso = meso;
    let lod_zero_drift = run_lod_conservation_1000(&mut meso, &mut lod_chunks)
        && meso == original_meso && chunks_memcmp_eq(&lod_chunks, &opening_chunks);

    // 3. Natural-order AoS scalar baseline. Bill the full 65,536 keys.
    let mut aos_next = opening_aos.clone();
    let mut base_cmds = vec![0u32; TOTAL_CITIZENS];
    let mut naive_work = 0u64;
    let (base_us, base_digest) = measure_us(2, 3, || {
        let (hash, n) = step_aos(&opening_aos, &mut aos_next, &venue_tariffs, &mut base_cmds);
        naive_work = (2 * TOTAL_CITIZENS + 2 * MORTON_CHUNKS + n) as u64;
        black_box_u64(hash.finalize_u64())
    });

    // Same final state on both sides.
    let aos_soa_parity = (0..TOTAL_CITIZENS).all(|idx| {
        let (c, lane, a) = (idx >> 6, idx & 63, &aos_next[idx]);
        a.id == next_w1[c].ids[lane]
            && a.venue_link == next_w1[c].venue_links[lane]
            && next_w1[c].needs_wealth[lane] == ChunkSoA64::pack_nw(a.wealth_q16, a.stock_qty, a.need_q8, a.flags)
    });

    // 4. v2 on one thread is the reduction. Eight threads are reported separately as scaling.
    let mut v2_work = 0u64;
    let mut run = |workers: usize| {
        measure_us(2, 3, || {
            let (h, wl) =
                step_morton_parallel_lockstep(workers, &opening_chunks, &mut v2_next, &venue_tariffs, &mut ws);
            v2_work = wl;
            black_box_u64(h.finalize_u64())
        })
    };
    let (v2_us, v2_digest) = run(1);
    let (w8_us, w8_digest) = run(8);

    // State, cold rows, transfer buffers and hash payloads. Excludes the
    // host harness, OS threads, call stack and separate LOD control.
    let cold_bytes = (TOTAL_CITIZENS * size_of::<[u32; 12]>()) as u64;
    let hash_bytes = size_of::<LtHashSim256>() as u64;
    let base_bytes = (2 * TOTAL_CITIZENS * size_of::<CitizenAos64>()) as u64
        + size_of_val(&base_cmds[..]) as u64 + hash_bytes;
    let v2_bytes = (2 * MORTON_CHUNKS * size_of::<ChunkSoA64>()) as u64
        + cold_bytes + ws.bytes() as u64 + hash_bytes;

    let invariant_ok =
        w_bit_exact && lod_zero_drift && aos_soa_parity && base_digest == v2_digest && w8_digest == v2_digest;

    KernelReport {
        id: "W18",
        name: "morton_parallel_lockstep_v2",
        subsystem: "D24/D25 Parallel Lockstep & LOD",
        baseline_us: base_us,
        v2_us,
        cpu_reduction_pct: reduction_pct(base_us, v2_us),
        baseline_work: naive_work,
        v2_work,
        work_reduction_pct: reduction_pct(naive_work as f64, v2_work as f64),
        baseline_bytes: base_bytes,
        v2_bytes,
        mem_reduction_pct: reduction_pct(base_bytes as f64, v2_bytes as f64),
        digest: v2_digest,
        invariant_ok,
        notes: format!(
            "ChunkSoA64={}B, W8_us={:.0}, W=1..8 memcmp==0 ({}), AoS_parity={}, LOD_1000_0drift={}, transfer_capacity=65536, work=state lines+neighbor samples+transfers",
            size_of::<ChunkSoA64>(),
            w8_us,
            w_bit_exact,
            aos_soa_parity,
            lod_zero_drift
        ),
    }
}

/// Entry point invoked by crate root `world_sim_core_v2.rs`.
pub fn run_all() -> Vec<KernelReport> {
    vec![
        bench_w16_seams(),
        bench_w17_sandbox_verifier(),
        bench_w18_parallel_lockstep(),
    ]
}

// ============================================================================
// Comprehensive Unit & Red-Team Negative-Control Tests (>= 12 tests)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_w16_abi_sizes_and_multifloor_pvs_isolation() {
        assert_eq!(size_of::<SpatialAtlasSlice21Ml>(), 4096);
        assert_eq!(size_of::<SpatialAtlasSlice21Da>(), 32768);
        assert_eq!(size_of::<SubjectQuestSub8>(), 8);
        assert_eq!(size_of::<SragValidFilterMl>(), 1280);
        assert_eq!(size_of::<SquadBitState4>(), 4);
        assert_eq!(size_of::<ArmySupplyBridge16>(), 16);
        assert_eq!(size_of::<SparseDnaDelta32>(), 32);
        assert_eq!(size_of::<AppearanceSnapshot16>(), 16);
        assert_eq!(size_of::<PortalAcousticCacheMl>(), 576);

        // Floor-stratified CellPvs2Bit mode=1 (8x8x4): Floor 0 occluded, Floor 1 open -> zero aliasing!
        let mut pvs = [0u64; 2048];
        let f0_a = cell_pvs_index(1, 0, 3, 4);
        let f0_b = cell_pvs_index(1, 0, 5, 4);
        let f1_a = cell_pvs_index(1, 1, 3, 4);
        let f1_b = cell_pvs_index(1, 1, 5, 4);
        assert_ne!(f0_a, f1_a);
        cell_pvs_set(&mut pvs, f0_a, f0_b, 0); // occluded on Floor 0
        cell_pvs_set(&mut pvs, f1_a, f1_b, 1); // open on Floor 1
        assert_eq!(cell_pvs_get(&pvs, f0_a, f0_b), 0);
        assert_eq!(cell_pvs_get(&pvs, f1_a, f1_b), 1);
    }

    #[test]
    fn test_w16_dstar_lite_dirty_cone_exact_parity() {
        let g = NavPolyGraph::build_two_floor_city();
        let blocked = [false; FLOW_POLYS];
        let mut d_base = [0u16; FLOW_POLYS];
        let mut n_base = [0u16; FLOW_POLYS];
        let mut heap = StackMinHeap::new();
        let full_w0 = full_reverse_dijkstra(&g, 0, &blocked, &mut d_base, &mut n_base, &mut heap);

        // Test 3 distinct mid-corridor cut patterns (including stair portal cut!)
        for cuts in [&[52usize, 53][..], &[34, 35][..], &[162, 163][..]] {
            let mut b_cut = blocked;
            for &c in cuts {
                b_cut[c] = true;
            }
            let mut d_oracle = [0u16; FLOW_POLYS];
            let mut n_oracle = [0u16; FLOW_POLYS];
            full_reverse_dijkstra(&g, 0, &b_cut, &mut d_oracle, &mut n_oracle, &mut heap);

            let mut d_dstar = d_base;
            let mut n_dstar = n_base;
            let (repair_w, relaxed) =
                dstar_lite_dirty_cone_repair(&g, 0, cuts, &b_cut, &mut d_dstar, &mut n_dstar, &mut heap);
            assert_eq!(d_dstar, d_oracle, "D*-Lite distance mismatch for cuts {:?}", cuts);
            assert_eq!(n_dstar, n_oracle, "D*-Lite next_edge mismatch for cuts {:?}", cuts);
            assert!(repair_w < full_w0, "Dirty-cone repair should do less work than full rebuild");
            assert!(relaxed > 0, "Mid-corridor cut {:?} must relax downstream nodes", cuts);
        }
    }

    /// The first repair handled cuts only: a reopened door left most distances stale, and a blocked
    /// goal never came back.
    #[test]
    fn w16_flow_repair_equals_dijkstra_after_random_cuts_reopenings_and_goal_toggles() {
        let g = NavPolyGraph::build_two_floor_city();
        let mut rng = SplitMix64::new(0x5A99_1616_0009_0001);
        let mut heap = StackMinHeap::new();
        let mut blocked = [false; FLOW_POLYS];
        let (mut dist, mut next) = ([0u16; FLOW_POLYS], [0u16; FLOW_POLYS]);
        let goal = 40;
        full_reverse_dijkstra(&g, goal, &blocked, &mut dist, &mut next, &mut heap);
        let (mut reopened, mut goal_toggles) = (0, 0);
        for round in 0..600 {
            let mut changed: Vec<usize> = (0..1 + rng.next_u32() % 6).map(|_| rng.next_u32() as usize % FLOW_POLYS).collect();
            if round % 10 == 9 {
                changed.push(goal);
                goal_toggles += 1;
            }
            changed.sort_unstable();
            changed.dedup();
            for &c in &changed {
                reopened += usize::from(blocked[c]);
                blocked[c] = !blocked[c];
            }
            dstar_lite_dirty_cone_repair(&g, goal, &changed, &blocked, &mut dist, &mut next, &mut heap);
            let (mut want_d, mut want_n) = ([0u16; FLOW_POLYS], [0u16; FLOW_POLYS]);
            full_reverse_dijkstra(&g, goal, &blocked, &mut want_d, &mut want_n, &mut heap);
            assert_eq!((dist, next), (want_d, want_n), "round {round}, changed {changed:?}");
        }
        assert!(reopened > 300 && goal_toggles == 60);
        let edges: usize = g.deg.iter().map(|&d| d as usize).sum();
        assert_eq!(edges, 936);
        assert!(FLOW_POLYS + edges + 1 <= FLOW_HEAP_CAP, "a seed per polygon, a push per directed edge and the goal fit");
    }

    #[test]
    fn w16_cohort_binds_at_most_32_squads() {
        assert_eq!(cohort_squad_mask(0), None);
        assert_eq!((cohort_squad_mask(1), cohort_squad_mask(16)), (Some(1), Some(0xFFFF)));
        assert_eq!((cohort_squad_mask(32), cohort_squad_mask(33)), (Some(u32::MAX), None));
        // 128 squads are four full cohorts.
        assert_eq!(cohort_squad_mask(128), None);
        assert!([32usize; 4].iter().all(|&n| cohort_squad_mask(n) == Some(u32::MAX)));
        // The battle step refuses an unsplit army instead of ignoring squads 32 and up.
        let full = SquadBitState4 { alive_mask: 0xFFFF, tier1_promoted_mask: 0 };
        let c = AttritionCoeffs { aimed_q16: 655, area_q16: 0 };
        let army = ArmySupplyBridge16 { supply_days_q8: 512, ammo_q8: 256, active_squad_mask: u32::MAX, ..Default::default() };
        for (n, fits) in [(32, true), (33, false)] {
            let (mut a, mut b, mut sa, mut sb) = (army, army, vec![full; n], vec![full; 32]);
            let hit = lanchester_supply_step_q16((&mut a, &mut sa, c), (&mut b, &mut sb, c), ArmyOwner::MacroGp2);
            assert_eq!((hit.is_some(), a == army && b == army), (fits, !fits));
        }
    }

    #[test]
    fn w16_hearing_distance_does_not_saturate_into_range() {
        let mut cache = PortalAcousticCacheV2::zeroed();
        let mut heard = |path: u8, room: u8, max: u8| {
            cache.pairs[1][2][0] = PortalPath32 { dist_q2: path, loss_db_q1: 2, hops_and_flags: 8 | 1, path_id: 2 };
            cache.max_hearing_passes(1, 2, room, max, 12)
        };
        assert!(!heard(200, 200, 255), "100 m is not within 63.75 m");
        assert!(!heard(200, 56, 255) && !heard(200, 55, 255));
        assert!(heard(200, 54, 255));
        assert!(!heard(255, 0, 255), "255 is unreachable even with the valid bit set");
        assert!(heard(254, 0, 254));
        assert!(!heard(0, 255, 255));
        assert!(heard(0, 0, 255));
        for (src, dst) in [(17, 2), (1, 18), (17, 18), (usize::MAX, 2), (1, usize::MAX)] {
            assert!(!cache.max_hearing_passes(src, dst, 0, 255, 255));
        }
        cache.pairs[1][2][0].loss_db_q1 = 255;
        assert!(!cache.max_hearing_passes(1, 2, 0, 255, 255));
        cache.pairs[1][2][0].loss_db_q1 = 254;
        assert!(cache.max_hearing_passes(1, 2, 0, 255, 255));
    }

    #[test]
    fn w16_middle_path_can_be_the_only_valid_extension() {
        let mut g = RoomPortalGraph16 {
            deg: [0; 16], nbr: [[0; 4]; 16], dist_dm: [[0; 4]; 16], loss_q1: [[0; 4]; 16],
        };
        // At room 1, costs (distance,loss) are (102,1), (72,70)
        // and (1,102). Extending by (80,80) twice excludes both extrema.
        g.deg[..3].copy_from_slice(&[3, 1, 1]);
        g.nbr[0][..3].copy_from_slice(&[1, 1, 1]);
        g.dist_dm[0][..3].copy_from_slice(&[255, 180, 1]);
        g.loss_q1[0][..3].copy_from_slice(&[1, 70, 102]);
        for u in 1..=2 {
            g.nbr[u][0] = (u + 1) as u8;
            g.dist_dm[u][0] = 200;
            g.loss_q1[u][0] = 80;
        }
        let (row, work) = g.pareto_row(0);
        assert_eq!((row[1][0].dist_q2, row[1][1].dist_q2), (102, 1));
        assert_eq!((row[3][0].dist_q2, row[3][0].loss_db_q1), (232, 230));
        assert_eq!(row[3][1], PortalPath32::NONE);
        assert_eq!(work, 9);
        assert_eq!(g.query_3hop_pareto(16, 1), ([PortalPath32::NONE; 2], 0));
        assert_eq!(g.query_3hop_pareto(0, 16), ([PortalPath32::NONE; 2], 0));
    }

    #[test]
    fn test_w16_swarm_proxy_escrow_conservation_and_actor_id64() {
        assert_eq!(size_of::<ActorId64>(), 8);
        assert_eq!(size_of::<SwarmClusterProxy16>(), 16);
        assert_eq!(size_of::<Bs1HarvestEscrow8>(), 8);

        // Monotonic ActorId64 cleanly passes 40-year u32 wrap (> 5.05B)
        let a = ActorId64(5_050_000_000);
        let b = ActorId64(5_050_000_001);
        assert!(a < b);

        // BS1 outbreak + BT4 angling 0-leak conservation proof
        let initial_biomass = 2_000u32;
        let mut habitat_biomass = initial_biomass;
        let mut escrow = Bs1HarvestEscrow8 {
            habitat_id: 7,
            species_id: 3,
            escrowed_mass: 0,
            committed_harvest: 0,
        };
        let proxy = SwarmClusterProxy16 {
            origin_xz_q4: [120, -48],
            origin_y_q4: 16,
            alive_count: 300,
            habitat_id: 7,
            species_and_flags: 0x0003,
            goal_poly_and_vel: 0,
        };
        assert!(escrow.debit_spawn(&mut habitat_biomass, proxy.alive_count));
        assert!(escrow.record_kill(115)); // 115 outbreak units killed in combat
        assert!(escrow.refund_despawn(&mut habitat_biomass, 185)); // 185 survivors refunded
        assert!(escrow.record_angling_harvest(&mut habitat_biomass, 40)); // BT4a fish catch
        let total = habitat_biomass + (escrow.escrowed_mass as u32) + (escrow.committed_harvest as u32);
        assert_eq!(total, initial_biomass);
        assert_eq!(escrow.escrowed_mass, 0);
        assert_eq!(escrow.committed_harvest, 155);
    }

    #[test]
    fn test_w16_sim_wind_profile_shelter_bitplane_and_tier_handoff() {
        assert_eq!(size_of::<SimWindProfile32>(), 32);
        assert_eq!(size_of::<TierBToAHandoff64>(), 64);

        // SimWindProfile32: typhoon 40 m/s (10,240 Q8) + 0..4.5 km shear LUT, no ±7.44 m/s clip!
        let mut prof = SimWindProfile32 {
            base_wind_q8: [10_240, 0, -5_120],
            gust_amp_q8: 512,
            alt_shear_lut_q8: [256, 280, 310, 340, 370, 400, 420, 440],
            realm_surface_mode: 0,
            weather_rev_lo: 1,
            gust_phase_q16: 0,
            thermal_updraft_q8: 384,
            ekman_veer_q8: 0,
        };
        let hi_wind = prof.sample_wind_q8(3_400, false, [256, 64, -128]);
        assert!(hi_wind[0] > 14_000, "high-altitude typhoon must exceed ground speed without ±7.44 m/s clip");
        assert_eq!(hi_wind[1], 384 + 64);

        // VacuumSpace guarantees exact 0 wind (no div-by-zero in AeroFlightKernel)
        prof.realm_surface_mode = 1;
        assert_eq!(prof.sample_wind_q8(3_400, false, [256, 64, -128]), [0, 0, 0]);

        // 2-bit ShelterBitplane: Outside/Inside resolve O(1); OBB fallback ONLY on MixedDoorway
        let mut plane = [0u64; 64];
        shelter_bitplane_set(&mut plane, 10, SHELTER_OUTSIDE);
        shelter_bitplane_set(&mut plane, 11, SHELTER_INSIDE);
        shelter_bitplane_set(&mut plane, 12, SHELTER_MIXED_DOORWAY);
        assert!(!shelter_needs_obb_fallback(&plane, 10));
        assert!(!shelter_needs_obb_fallback(&plane, 11));
        assert!(shelter_needs_obb_fallback(&plane, 12));

        let handoff = TierBToAHandoff64 {
            actor_id: ActorId64(42).0,
            prev_root_pos_rel: [1.0, 2.0, 3.0],
            prev_root_quat: [0.0, 0.0, 0.0, 1.0],
            bmt_clip_id: 9,
            bmt_phase_q16: 16_384,
            skeleton_gen: 7,
            h9_morph_compact: 0x0011_2233,
            direction_and_flags: 1,
            _pad: [0; 3],
        };
        assert_eq!(handoff.actor_id, 42);
        assert_eq!(handoff.skeleton_gen, 7);
    }

    #[test]
    fn test_w16_persistent_polity_id_and_srag_retraction_elimination() {
        let row_hi = ActiveQuestRow40 {
            polity_and_pin: ActiveQuestRow40::pack_polity_and_pin(65_534, 42, 3),
            ..Default::default()
        };
        let row_none = ActiveQuestRow40 {
            polity_and_pin: ActiveQuestRow40::pack_polity_and_pin(POLITY_ID_ABSENT, 0, 0),
            ..Default::default()
        };
        assert_eq!(row_hi.polity_id(), 65_534);
        assert_eq!(row_none.polity_id(), POLITY_ID_ABSENT);

        let mut ep_roots = [0u16; 2048];
        for i in 0..2048 {
            ep_roots[i] = (i % 512) as u16;
        }
        let mut filter = SragValidFilterMl::new_all_valid();
        filter.retract_root_fact(17, &ep_roots);
        for slot in 0..2048 {
            if ep_roots[slot] == 17 {
                assert!(!filter.is_valid(slot), "retracted episode must be masked out");
            } else {
                assert!(filter.is_valid(slot), "unretracted episode must stay valid");
            }
        }
    }

    #[test]
    fn test_w16_zero_split_squad_bitstate_and_lanchester_supply() {
        let mut squads = [SquadBitState4 {
            alive_mask: 0xFFFF,
            tier1_promoted_mask: 0,
        }; 32];
        // Apply 64 scattered casualties + Tier-1 promotions with ZERO MesoSliceLease16 splits
        for i in 0..64usize {
            let off = (i * 7 + 3) % 512;
            squads[off >> 4].alive_mask &= !(1u16 << (off & 15));
            let p_off = (i * 5 + 1) % 512;
            if (squads[p_off >> 4].alive_mask & (1u16 << (p_off & 15))) != 0 {
                squads[p_off >> 4].tier1_promoted_mask |= 1u16 << (p_off & 15);
            }
        }
        let army = |owner: u8, supply: u16, ammo: u16| ArmySupplyBridge16 {
            lease_and_owner: owner << 7,
            supply_days_q8: supply,
            ammo_q8: ammo,
            morale_q15: 15_000,
            active_squad_mask: u32::MAX,
            ..Default::default()
        };
        let c = AttritionCoeffs { aimed_q16: 655, area_q16: 0 };
        let alive = |s: &[SquadBitState4]| s.iter().map(|q| q.alive_mask.count_ones()).sum::<u32>();
        // GP2 must not simulate armies owned by BT1, and nothing may change on a refusal.
        let (mut a, mut b, mut foe) = (army(1, 0, 100), army(1, 512, 256), squads);
        let before = (a, b);
        let r = lanchester_supply_step_q16((&mut a, &mut squads, c), (&mut b, &mut foe, c), ArmyOwner::MacroGp2);
        assert_eq!((r, a, b), (None, before.0, before.1));
        let n = alive(&squads);
        let (ka, kb) =
            lanchester_supply_step_q16((&mut a, &mut squads, c), (&mut b, &mut foe, c), ArmyOwner::LiveBt1).unwrap();
        // 448 x 1.0 x 655/65,536 x 2 (starving) = 8.95; 448 x 76/256 x 655/65,536 = 1.32.
        assert_eq!((n, ka, kb), (448, 8, 1));
        assert_eq!((alive(&squads), alive(&foe)), (440, 447));
        assert_eq!((a.pending_tombstones, a.ammo_q8, a.morale_q15), (8, 76, 15_000 - 420 - 8 * 180));
        assert!(squads.iter().all(|q| q.tier1_promoted_mask & !q.alive_mask == 0));
    }

    #[test]
    fn test_w16_lanchester_carry_symmetry_and_square_law() {
        let full = [SquadBitState4 { alive_mask: 0xFFFF, tier1_promoted_mask: 0 }; 32];
        let army = |squads: u32| ArmySupplyBridge16 {
            supply_days_q8: u16::MAX,
            ammo_q8: 256,
            morale_q15: i16::MAX,
            active_squad_mask: if squads == 32 { u32::MAX } else { (1 << squads) - 1 },
            ..Default::default()
        };
        let fight = |na: u32, nb: u32, c: AttritionCoeffs, steps: usize| {
            let (mut a, mut b, mut sa, mut sb) = (army(na), army(nb), full, full);
            for _ in 0..steps {
                lanchester_supply_step_q16((&mut a, &mut sa, c), (&mut b, &mut sb, c), ArmyOwner::MacroGp2).unwrap();
            }
            (army_alive(&a, &sa), army_alive(&b, &sb))
        };
        // The carry keeps slow attrition: 16 soldiers x 13/65,536 per step = 1 casualty per 315 steps.
        let slow = AttritionCoeffs { aimed_q16: 13, area_q16: 0 };
        assert_eq!(fight(1, 1, slow, 315), (16, 16));
        assert_eq!(fight(1, 1, slow, 316), (15, 15));
        // Equal armies stay equal: neither side gains from being resolved first.
        let c = AttritionCoeffs { aimed_q16: 655, area_q16: 131 };
        for steps in [1, 10, 100, 1_000] {
            let (a, b) = fight(20, 20, c, steps);
            assert_eq!(a, b);
        }
        // Square law: 512 against 256 leaves about sqrt(512^2 - 256^2) = 443.
        let (a, b) = fight(32, 16, AttritionCoeffs { aimed_q16: 655, area_q16: 0 }, 2_000);
        assert_eq!(b, 0);
        assert!((440..=447).contains(&a), "{a}");
        // Overwhelming fire removes everyone, never more.
        assert_eq!(fight(32, 1, AttritionCoeffs { aimed_q16: u16::MAX, area_q16: u16::MAX }, 1).1, 0);
    }

    #[test]
    fn test_w16_lease_table_splits_but_masks_do_not() {
        let mut rows = vec![MesoSliceLease16 { first_id: 10, count: 5, owner_key: 1 }];
        assert!(lease_remove_by_split(&mut rows, 12, 2));
        assert_eq!((rows.len(), rows[0].count, rows[1].first_id, rows[1].count), (2, 2, 13, 2));
        assert!(lease_remove_by_split(&mut rows, 10, 2) && lease_remove_by_split(&mut rows, 11, 2));
        assert_eq!(rows, [MesoSliceLease16 { first_id: 13, count: 2, owner_key: 1 }]);
        let mut full = vec![MesoSliceLease16 { first_id: 0, count: 9, owner_key: 1 }];
        assert!(!lease_remove_by_split(&mut full, 4, 1) && full[0].count == 9);
    }

    #[test]
    fn test_w16_sparse_dna_roundtrip_and_portal_acoustic_invalidation() {
        let mut base = [0i16; 64];
        for i in 0..64 {
            base[i] = (i as i16) * 10 - 200;
        }
        let mut delta = SparseDnaDelta32::default();
        delta.sparse_sculpts[0] = SparseDnaDelta32::pack_lane_delta(5, -311);
        delta.sparse_sculpts[1] = SparseDnaDelta32::pack_lane_delta(63, 412);
        let mut out = [0i16; 64];
        delta.expand_to_64(&base, &mut out);
        assert_eq!(out[5], base[5] - 311);
        assert_eq!(out[63], base[63] + 412);
        assert_eq!(out[12], base[12]);

        let mut g = RoomPortalGraph16::build_tavern_icell();
        let mut cache = PortalAcousticCacheMl {
            icell_id: 0,
            sound_portal_rev: 0,
            room_pair_entry: [[0; 16]; 16],
            _pad: [0; 56],
        };
        g.rebuild_cache(1, 1, &mut cache);
        let before = cache.room_pair_entry[0][5];
        // Close a door (increase acoustic loss) and bump sound_portal_rev
        g.loss_q1[0][0] = 60;
        g.rebuild_cache(1, 2, &mut cache);
        let (expected_after, _) = g.query_3hop(0, 5);
        assert_eq!(cache.room_pair_entry[0][5], expected_after);
        assert_ne!(before, expected_after);
    }

    #[test]
    fn test_w17_dirty_line_tracker_v2_catches_unaligned_v128_and_trap_output() {
        let mut mem = vec![0u8; 320 * 1024];
        let mut data_base = vec![0u8; 320 * 1024 - ABI_V2_DATA_SPLIT];
        for (i, b) in data_base.iter_mut().enumerate() {
            *b = ((i * 13 + 7) & 0xFF) as u8;
        }
        mem[ABI_V2_DATA_SPLIT..].copy_from_slice(&data_base);

        let mut tracker = DirtyLineTrackerV2::<80, 2>::new(ABI_V2_SCRATCH_BASE, ABI_V2_DATA_SPLIT, 320 * 1024);
        // Unaligned v128.store at 0x14BC (60 mod 64) spans lines 82 and 83!
        for b in 0..16 {
            mem[0x14BC + b] = 0xEE;
        }
        tracker.mark_store_le16(0x14BC, 16).unwrap();

        // Unaligned v128.store at 0x2FF8 spans DATA_SPLIT (0x3000)!
        for b in 0..16 {
            mem[0x2FF8 + b] ^= 0x55;
        }
        tracker.mark_store_le16(0x2FF8, 16).unwrap();

        // Direct trap-time write into OUTPUT[0x1180..0x1480) without calling abi_emit_batch
        mem[0x1200..0x1220].fill(0xCC);

        let (copied, spans) = tracker.reset_warm(&mut mem, &data_base);
        assert!(copied >= 768 + 256);
        assert!(spans >= 2);
        // No byte survives from OUTPUT to the end of the guest.
        assert!(mem[ABI_V2_OUTPUT_BASE..ABI_V2_DATA_SPLIT].iter().all(|&b| b == 0));
        assert_eq!(&mem[ABI_V2_DATA_SPLIT..], &data_base[..]);

        // Overflow SmallSpanPlan<16> with 20 disjoint non-adjacent dirty lines + 1 coalesced line:
        // verify ZERO double-restore (exact copied == 768 + 21 * 64 = 2,112 B)!
        for i in 0..20usize {
            let addr = 0x3400 + i * 256; // 256 B apart => 20 disjoint 64 B spans (> 16!)
            mem[addr] ^= 0xFF;
            tracker.mark_store_le16(addr, 8).unwrap();
        }
        // Adjacent to span #16 (0x3400 + 15*256 + 64) so it coalesces onto plan.spans[15]!
        let coal_addr = 0x3400 + 15 * 256 + 64;
        mem[coal_addr] ^= 0xFF;
        tracker.mark_store_le16(coal_addr, 8).unwrap();
        let (copied_ovf, _) = tracker.reset_warm(&mut mem, &data_base);
        assert_eq!(copied_ovf, 768 + 21 * 64, "SmallSpanPlan<16> overflow must not double-restore!");
        assert_eq!(&mem[ABI_V2_DATA_SPLIT..], &data_base[..]);
    }

    #[test]
    fn w17_low_page_accesses_trap_and_mark_nothing() {
        let mut t = DirtyLineTrackerV2::<80, 2>::new(ABI_V2_SCRATCH_BASE, ABI_V2_DATA_SPLIT, 320 * 1024);
        assert_eq!(t.mark_store_le16(0x0FFC, 8), Err(GuestTrap::LowPage), "straddles 0x1000");
        assert_eq!(t.mark_store_le16(0, 1), Err(GuestTrap::LowPage));
        assert_eq!(t.mark_store_le16(0x0FFF, 1), Err(GuestTrap::LowPage));
        assert_eq!(t.mark_range(0x0100, 0x4000), Err(GuestTrap::LowPage));
        assert!(t.l0_lines == [0; 80] && t.l1_summary == [0; 2]);
        // The window up to SCRATCH is legal and untracked; an empty store touches nothing.
        assert_eq!((t.mark_store_le16(0x1000, 16), t.mark_range(0x1000, 0x480)), (Ok(()), Ok(())));
        assert_eq!((t.mark_store_le16(0, 0), t.mark_range(0, 0)), (Ok(()), Ok(())));
        assert!(t.l0_lines == [0; 80]);
        assert_eq!(t.mark_range(0x1000, 0x481), Ok(()));
        assert_eq!(t.l0_lines[1], 1 << (0x1480 / 64 - 64));
    }

    #[test]
    fn w17_accesses_past_the_memory_trap_at_once_and_mark_nothing() {
        const LEN: usize = 320 * 1024;
        let mut t = DirtyLineTrackerV2::<80, 2>::new(ABI_V2_SCRATCH_BASE, ABI_V2_DATA_SPLIT, LEN);
        let traps = [(0x2000, u32::MAX as usize), (0x2000, usize::MAX), (LEN - 1, 2), (LEN, 1), (usize::MAX, 1), (0x1000, LEN)];
        for (addr, len) in traps {
            assert_eq!(t.check_access(addr, len), Err(GuestTrap::OutOfBounds)); // before any line is visited
            assert_eq!(t.mark_range(addr, len), Err(GuestTrap::OutOfBounds), "{addr:#x} + {len}");
        }
        for (addr, width) in [(LEN - 15, 16), (LEN, 1), (usize::MAX, 16)] {
            assert_eq!(t.mark_store_le16(addr, width), Err(GuestTrap::OutOfBounds), "{addr:#x} + {width}");
        }
        assert!(t.l0_lines == [0; 80] && t.l1_summary == [0; 2]);
        assert_eq!((t.mark_range(LEN, 0), t.mark_range(LEN + 1, 0)), (Ok(()), Err(GuestTrap::OutOfBounds)));
        // The last valid byte marks one line. A full fill marks every line from SCRATCH on.
        assert_eq!(t.mark_range(LEN - 1, 1), Ok(()));
        assert_eq!((t.l0_lines[79], t.l0_lines[..79].iter().any(|&w| w != 0)), (1 << 63, false));
        assert_eq!(t.mark_range(0x1000, LEN - 0x1000), Ok(()));
        let lines: u32 = t.l0_lines.iter().map(|w| w.count_ones()).sum();
        assert_eq!(lines as usize, (LEN - ABI_V2_SCRATCH_BASE) / 64);
        // A tracker for less memory than its bitmaps cover traps at the memory.
        let mut t = DirtyLineTrackerV2::<80, 2>::new(ABI_V2_SCRATCH_BASE, ABI_V2_DATA_SPLIT, 0x1_0000);
        assert_eq!(t.mark_range(0xFFFF, 2), Err(GuestTrap::OutOfBounds));
        assert_eq!(t.mark_range(0xFFFF, 1), Ok(()));
    }

    #[test]
    fn w17_reset_zeroes_what_a_short_data_image_does_not_cover() {
        let mut mem = vec![0u8; 320 * 1024];
        let image = vec![7u8; 4096];
        mem[ABI_V2_DATA_SPLIT..ABI_V2_DATA_SPLIT + 4096].copy_from_slice(&image);
        let clean = mem.clone();
        let mut t = DirtyLineTrackerV2::<80, 2>::new(ABI_V2_SCRATCH_BASE, ABI_V2_DATA_SPLIT, 320 * 1024);
        // 0x4000 is the end of the image: one store inside, one across the end, one past it.
        for addr in [0x3100, 0x3FF8, 0x5000] {
            mem[addr..addr + 16].fill(0xEE);
            t.mark_store_le16(addr, 16).unwrap();
        }
        assert_eq!(t.reset_warm(&mut mem, &image).0, 768 + 4 * 64);
        assert!(mem == clean);
    }

    #[test]
    fn w17_every_hostile_program_is_rejected() {
        let hostile = hostile_programs();
        assert_eq!(hostile.len(), 9);
        for (i, (ops, meta, want)) in hostile.iter().enumerate() {
            assert!(verify_kernel_v1_unsound(meta, ops).is_ok(), "negative control {i}");
            assert_eq!(verify_kernel_v2(meta, ops), Err(*want), "program {i}");
        }
    }

    #[test]
    fn w17_loops_charge_their_iterations_and_nest_at_most_four_deep() {
        let meta = SimKernelMeta { max_chunks: 1, step_fuel_cap: 4096, table_slot_count: 4, max_col: 8 };
        let verify = |depth, iters| verify_kernel_v2(&meta, &make_exploit_empty_loops(depth, iters));
        assert_eq!(verify(1, 64), Ok(64));
        assert_eq!(verify(2, 8), Ok(8 + 64));
        assert_eq!(verify(4, 4), Ok(4 + 16 + 64 + 256));
        for depth in [2, 3, 4] {
            assert_eq!(verify(depth, 64), Err(VerifyErrorV2::StepFuelOverrun));
        }
        for (depth, iters) in [(5, 1), (5, 64), (8, 8), (1, 0), (1, 65)] {
            assert_eq!(verify(depth, iters), Err(VerifyErrorV2::LoopMismatch), "{depth} x {iters}");
        }
        // Both load types and the store check the same column limit.
        let col = |op, b| {
            let i = |op, b, imm32| SimKernelOp { op, dst: 0, a: 0, b, imm32 };
            verify_kernel_v2(&meta, &[i(OP_VFUEL_BLOCK, 0, 4), i(OP_VLOAD_F32, 0, 0), i(op, b, 0), i(OP_HALT, 0, 0)])
        };
        for op in [OP_VLOAD_F32, OP_VLOAD_U32, OP_VSTORE_F32] {
            assert_eq!((col(op, 8), col(op, 9), col(op, 255)), (Ok(4), Err(VerifyErrorV2::ColOutOfBounds), Err(VerifyErrorV2::ColOutOfBounds)));
        }
    }

    #[test]
    fn test_w17_cfg_verifier_rejects_vskip_fuel_bypass_and_loop_backedge_escape() {
        let meta = SimKernelMeta {
            max_chunks: 16,
            step_fuel_cap: 4096,
            table_slot_count: 4,
            max_col: 8,
        };
        let exp_fuel = make_exploit_vskip_fuel_bypass();
        assert!(verify_kernel_v1_unsound(&meta, &exp_fuel).is_ok());
        assert_eq!(
            verify_kernel_v2(&meta, &exp_fuel),
            Err(VerifyErrorV2::ForgedFuelBlock)
        );

        let exp_loop = make_exploit_loop_backedge_type_escape();
        assert!(verify_kernel_v1_unsound(&meta, &exp_loop).is_ok());
        assert_eq!(
            verify_kernel_v2(&meta, &exp_loop),
            Err(VerifyErrorV2::RegTypeMismatch(1))
        );
    }

    #[test]
    fn test_w17_cfg_verifier_rejects_post_halt_vskip_0fuel_bypass() {
        let meta = SimKernelMeta {
            max_chunks: 16,
            step_fuel_cap: 4096,
            table_slot_count: 4,
            max_col: 8,
        };
        let exploit = make_exploit_post_halt_bypass();
        assert!(verify_kernel_v1_unsound(&meta, &exploit).is_ok());
        assert_eq!(
            verify_kernel_v2(&meta, &exploit),
            Err(VerifyErrorV2::PostHaltUnreachableCode)
        );
    }

    #[test]
    fn test_w17_cfg_verifier_rejects_vskip_uninit_reg_leak() {
        let meta = SimKernelMeta {
            max_chunks: 16,
            step_fuel_cap: 4096,
            table_slot_count: 4,
            max_col: 8,
        };
        let exploit = make_exploit_vskip_uninit_reg();
        assert!(verify_kernel_v1_unsound(&meta, &exploit).is_ok());
        assert_eq!(
            verify_kernel_v2(&meta, &exploit),
            Err(VerifyErrorV2::UninitializedReg(5))
        );
        // Valid kernel where post-skip reads only pre-skip initialized regs MUST pass!
        let valid = make_valid_kernel();
        assert!(verify_kernel_v2(&meta, &valid).is_ok());
    }

    #[test]
    fn test_w17_cfg_verifier_rejects_multichunk_overrun_table_oob_and_quarantine_wrap() {
        let valid = make_valid_kernel();
        let meta_overrun = SimKernelMeta {
            max_chunks: 64,
            step_fuel_cap: 500, // 64 * 15 = 960 > 500
            table_slot_count: 4,
            max_col: 8,
        };
        assert!(verify_kernel_v1_unsound(&meta_overrun, &valid).is_ok());
        assert_eq!(
            verify_kernel_v2(&meta_overrun, &valid),
            Err(VerifyErrorV2::StepFuelOverrun)
        );

        let meta_ok = SimKernelMeta {
            max_chunks: 64,
            step_fuel_cap: 4096,
            table_slot_count: 4,
            max_col: 8,
        };
        let exp_tbl = make_exploit_table_oob();
        assert_eq!(
            verify_kernel_v2(&meta_ok, &exp_tbl),
            Err(VerifyErrorV2::TableSlotOutOfBounds)
        );

        // Quarantine wrap near u32::MAX
        let t: u64 = (u32::MAX as u64) - 5;
        let naive_u32_wrap = (t as u32).wrapping_add(60);
        assert!(naive_u32_wrap < (t as u32), "naive u32 quarantine wraps!");
        let mut q = QuarantineStateV2::default();
        q.quarantine(t, 60);
        assert!(q.is_quarantined(t + 59));
        assert!(!q.is_quarantined(t + 60));
    }

    #[test]
    fn test_w18_morton_parallel_lockstep_bit_exact_w1_2_4_8() {
        let (opening, _, tariffs) = build_w18_initial_world();
        let mut ws = LockstepWorkspace::new();
        let mut out1 = opening.clone();
        let mut out2 = opening.clone();
        let mut out4 = opening.clone();
        let mut out8 = opening.clone();

        let (h1, _) = step_morton_parallel_lockstep(1, &opening, &mut out1, &tariffs, &mut ws);
        let (h2, _) = step_morton_parallel_lockstep(2, &opening, &mut out2, &tariffs, &mut ws);
        let (h4, _) = step_morton_parallel_lockstep(4, &opening, &mut out4, &tariffs, &mut ws);
        let (h8, _) = step_morton_parallel_lockstep(8, &opening, &mut out8, &tariffs, &mut ws);

        assert_eq!(h1, h2);
        assert_eq!(h2, h4);
        assert_eq!(h4, h8);
        assert!(chunks_memcmp_eq(&out1, &out2));
        assert!(chunks_memcmp_eq(&out2, &out4));
        assert!(chunks_memcmp_eq(&out4, &out8));
    }

    /// The step digest used to be folded before the transfers and to add only their amounts.
    #[test]
    fn w18_step_digest_is_the_digest_of_the_final_state() {
        let (opening, _, tariffs) = build_w18_initial_world();
        let mut ws = LockstepWorkspace::new();
        let mut out = opening.clone();
        for workers in [1, 8] {
            let (h, _) = step_morton_parallel_lockstep(workers, &opening, &mut out, &tariffs, &mut ws);
            let mut refold = LtHashSim256::zero();
            for (c, chunk) in out.iter().enumerate() {
                refold.fold_chunk(c, chunk);
            }
            assert_eq!(h, refold);
        }
        assert!(ws.emit.iter().any(|&n| n > 0), "transfers were applied");
    }

    #[test]
    fn w18_digest_separates_a_need_change_from_an_id_change() {
        let digest = |id: u32, need: u8| {
            let mut c = ChunkSoA64 { ids: [0; 64], needs_wealth: [0; 64], venue_links: [0; 64] };
            c.ids[0] = id;
            c.needs_wealth[0] = ChunkSoA64::pack_nw(100, 4, need, 4);
            let mut h = LtHashSim256::zero();
            h.fold_chunk(0, &c);
            h.finalize_u64()
        };
        // An XOR of the three fields gave both states the same term.
        assert_ne!(digest(1, 1), digest(3, 0));
    }

    #[test]
    fn test_w18_conservation_locked_lod_1000_transitions() {
        let (mut chunks, _, _) = build_w18_initial_world();
        let mut meso = [MesoCohortRow {
            pop_count: 500,
            total_wealth_q16: 250_000,
            total_stock_qty: 8_000,
        }; 32];
        let before = compute_conservation_totals(&meso, &chunks);
        let mut journal = [LodMember16::default(); 501];
        for step in 0..500usize {
            let c = (step * 35) & (MORTON_CHUNKS - 1);
            journal[step] = LodMember16 {
                id: 2_000_001 + step as u32,
                venue_link: c as u32 | ((step as u32 * 5) << 16),
                needs_wealth: ChunkSoA64::pack_nw(130 + step as u32, 10, step as u8, 0x85),
            };
        }
        let expected = journal;
        let mut scratch = vec![0; TOTAL_CITIZENS + 500];
        let mut b = LodBridge::bind(&mut meso, &mut chunks, &mut journal, 500, &mut scratch).unwrap();
        for step in 0..500usize {
            let c = (step * 35) & (MORTON_CHUNKS - 1);
            let lane = (step * 7) & 63;
            b.lod_demote_l0_to_l4(c, lane).unwrap();
            assert_eq!(compute_conservation_totals(b.meso, b.chunks), before);
            b.lod_promote_l4_to_l0(c, lane, expected[step].id).unwrap();
            assert_eq!(LodMember16::read(&b.chunks[c], lane), expected[step]);
            assert_eq!(compute_conservation_totals(b.meso, b.chunks), before);
        }
    }

    #[test]
    fn test_w18_promotion_districts_venue_and_refusals() {
        let (mut chunks, _, _) = build_w18_initial_world();
        let row = MesoCohortRow { pop_count: 2, total_wealth_q16: 10, total_stock_qty: 70_000 };
        let mut meso = [row; 32];
        let mut journal = [LodMember16::default(); 1];
        let mut scratch = vec![0; TOTAL_CITIZENS + 1];
        for d in [1usize, 17] {
            let c = d * 32 + 3;
            chunks[c].venue_links[5] = c as u32 | 4_095 << 16;
            let person = LodMember16::read(&chunks[c], 5);
            let mut b = LodBridge::bind(&mut meso, &mut chunks, &mut journal, 0, &mut scratch).unwrap();
            b.lod_demote_l0_to_l4(c, 5).unwrap();
            assert_eq!(b.meso[d].pop_count, 3);
            assert_eq!(b.lod_demote_l0_to_l4(c, 6), Err(LodRefusal::Capacity));
            assert_eq!(b.lod_demote_l0_to_l4(c, 5), Err(LodRefusal::LaneEmpty));
            assert_eq!(b.lod_promote_l4_to_l0(c, 6, person.id), Err(LodRefusal::LaneOccupied));
            assert_eq!(b.lod_promote_l4_to_l0(c, 64, person.id), Err(LodRefusal::InvalidAddress));
            for id in [0, u32::MAX] {
                assert_eq!(b.lod_promote_l4_to_l0(c, 5, id), Err(LodRefusal::InvalidId));
            }
            assert_eq!(b.lod_promote_l4_to_l0(c, 5, 900), Err(LodRefusal::MemberNotStaged));
            assert_eq!(b.staged[0], person);
            b.lod_promote_l4_to_l0(c, 5, person.id).unwrap();
            assert_eq!(LodMember16::read(&b.chunks[c], 5), person);
            assert_eq!(b.meso[d], row);
        }
        assert_eq!(meso[0], row);
        // Last member must fit, including exactly 65,535 units. Reject
        // poison, duplicate and out-of-range venue at bind, before publication.
        LodMember16::default().write(&mut chunks[0], 0);
        meso[0].pop_count = 1;
        journal[0] = LodMember16 {
            id: 800_000,
            venue_link: 1 << 16,
            needs_wealth: ChunkSoA64::pack_nw(10, 65_535, 32, 4),
        };
        let before = meso;
        assert!(matches!(LodBridge::bind(&mut meso, &mut chunks, &mut journal, 1, &mut scratch),
            Err(LodRefusal::InvalidImage)));
        assert_eq!(meso, before);
        meso[0].total_stock_qty = 65_535;
        for (id, venue, refusal) in [(7, 1, LodRefusal::DuplicateId), (u32::MAX, 1, LodRefusal::InvalidId),
            (900_000, 4096, LodRefusal::InvalidImage)]
        {
            journal[0].id = id;
            journal[0].venue_link = venue << 16;
            assert!(matches!(LodBridge::bind(&mut meso, &mut chunks, &mut journal, 1, &mut scratch),
                Err(e) if e == refusal));
        }
        journal[0].venue_link = 1 << 16;
        let mut b = LodBridge::bind(&mut meso, &mut chunks, &mut journal, 1, &mut scratch).unwrap();
        b.lod_promote_l4_to_l0(0, 0, 900_000).unwrap();
        assert_eq!(b.meso[0], MesoCohortRow::default());
    }

    #[test]
    fn w18_lod_checked_debits_and_restore_keep_one_owner() {
        let (mut chunks, _, _) = build_w18_initial_world();
        let mut scratch = vec![0; TOTAL_CITIZENS + 2];
        let mut journal = [LodMember16::default(); 2];
        let mut meso = [MesoCohortRow::default(); 32];
        let saved = chunks[0];
        for (pop, money, stock) in [(u64::MAX, 0, 0), (1 << 50, u64::MAX, 0), (1 << 50, 0, u64::MAX)] {
            let row = MesoCohortRow { pop_count: pop, total_wealth_q16: money, total_stock_qty: stock };
            meso[0] = row;
            let mut b = LodBridge::bind(&mut meso, &mut chunks, &mut journal, 0, &mut scratch).unwrap();
            assert_eq!(b.lod_demote_l0_to_l4(0, 0), Err(LodRefusal::BalanceOverflow));
            assert_eq!(b.meso[0], row);
            assert!(b.chunks[0] == saved);
            assert_eq!(b.staged_len(), 0);
        }
        meso[0] = MesoCohortRow::default();
        {
            let mut b = LodBridge::bind(&mut meso, &mut chunks, &mut journal, 0, &mut scratch).unwrap();
            b.lod_demote_l0_to_l4(0, 0).unwrap();
            b.lod_demote_l0_to_l4(32, 0).unwrap();
        }
        let mut b = LodBridge::bind(&mut meso, &mut chunks, &mut journal, 2, &mut scratch).unwrap();
        assert_eq!(b.lod_promote_l4_to_l0(32, 0, 1), Err(LodRefusal::DistrictMismatch));
        b.lod_promote_l4_to_l0(0, 0, 1).unwrap();
        assert!(b.chunks[0] == saved);
        assert_eq!(b.lod_promote_l4_to_l0(32, 0, 1), Err(LodRefusal::MemberNotStaged));
    }

    #[test]
    fn w18_all_65536_sources_and_ninth_transfer_match_independent_sort() {
        let (mut chunks, mut aos, tariffs) = build_w18_initial_world();
        let mut ws = LockstepWorkspace::new();
        let mut next = chunks.clone();
        let mut expected = aos.clone();
        let mut keys = vec![0; TOTAL_CITIZENS];
        // Full output, then a nine-emitter burst and empty replay on the same scratch.
        for emitters in [TOTAL_CITIZENS, 9, 0] {
            for (i, citizen) in aos.iter_mut().enumerate() {
                let (c, l) = (i / 64, i % 64);
                // Distinct ids, all pointing at a single destination per
                // source chunk. Adjacent target lanes have almost full stock.
                let id = (i as u32) * 16_384 + if i < emitters { 7 } else { 8 };
                citizen.id = id;
                citizen.wealth_q16 = 12_345;
                citizen.stock_qty = if emitters == TOTAL_CITIZENS && l == 27 { 65_532 } else { 128 };
                chunks[c].ids[l] = id;
                chunks[c].needs_wealth[l] = ChunkSoA64::pack_nw(
                    citizen.wealth_q16, citizen.stock_qty, citizen.need_q8, citizen.flags,
                );
            }
            let (control, n) = step_aos(&aos, &mut expected, &tariffs, &mut keys);
            assert_eq!(n, emitters);
            for workers in 1..=8 {
                let (h, _) = step_morton_parallel_lockstep(workers, &chunks, &mut next, &tariffs, &mut ws);
                let mut cursor = 0;
                let count = ws.drain_in_order(|src, dst| {
                    assert_eq!((dst << 16) | src, keys[cursor] as usize);
                    cursor += 1;
                });
                assert_eq!(count, n as u64);
                let mut refold = LtHashSim256::zero();
                for (c, chunk) in next.iter().enumerate() {
                    refold.fold_chunk(c, chunk);
                    for l in 0..64 {
                        let a = &expected[c * 64 + l];
                        assert_eq!(a.id, chunk.ids[l]);
                        assert_eq!(a.venue_link, chunk.venue_links[l]);
                        assert_eq!(ChunkSoA64::unpack_nw(chunk.needs_wealth[l]),
                            (a.wealth_q16, a.stock_qty, a.need_q8, a.flags));
                    }
                }
                assert_eq!(h, refold);
                assert_eq!(h, control);
            }
        }
    }

    #[test]
    fn test_w18_lthash256_associativity_and_morton2d_bijection() {
        for y in 0..MORTON_GRID_DIM as u16 {
            for x in 0..MORTON_GRID_DIM as u16 {
                let code = morton2d_encode(x, y);
                assert!((code as usize) < MORTON_CHUNKS);
                assert_eq!(morton2d_decode(code), (x, y));
            }
        }
        let (chunks, _, _) = build_w18_initial_world();
        let mut h_seq = LtHashSim256::zero();
        for c in 0..16 {
            h_seq.fold_chunk(c, &chunks[c]);
        }
        let mut h_rev = LtHashSim256::zero();
        for c in (0..16).rev() {
            h_rev.fold_chunk(c, &chunks[c]);
        }
        assert_eq!(h_seq, h_rev);
        assert_eq!(h_seq.finalize_u64(), h_rev.finalize_u64());
    }

    #[test]
    fn test_w18_skewed_density_chunk_determinism_w1_2_4_8() {
        // Skewed density: pack > 256 emitters (16/chunk = 512 total!) strictly inside chunks 0..31.
        let (mut opening, _, tariffs) = build_w18_initial_world();
        for c in 0..32usize {
            for lane in 0..16usize {
                // Force id & 15 == 7 so all 16 lanes in chunks 0..31 attempt to emit commands (512 > 256!)
                opening[c].ids[lane] = 0x8000_0000 | ((c as u32) << 10) | ((lane as u32) << 4) | 7;
                opening[c].needs_wealth[lane] = ChunkSoA64::pack_nw(10_000, 100, 10, 4);
            }
        }
        let mut ws = LockstepWorkspace::new();
        let mut out1 = opening.clone();
        let mut out2 = opening.clone();
        let mut out4 = opening.clone();
        let mut out8 = opening.clone();

        let (h1, _) = step_morton_parallel_lockstep(1, &opening, &mut out1, &tariffs, &mut ws);
        let (h2, _) = step_morton_parallel_lockstep(2, &opening, &mut out2, &tariffs, &mut ws);
        let (h4, _) = step_morton_parallel_lockstep(4, &opening, &mut out4, &tariffs, &mut ws);
        let (h8, _) = step_morton_parallel_lockstep(8, &opening, &mut out8, &tariffs, &mut ws);

        assert_eq!(h1, h2);
        assert_eq!(h2, h4);
        assert_eq!(h4, h8);
        assert!(chunks_memcmp_eq(&out1, &out2));
        assert!(chunks_memcmp_eq(&out2, &out4));
        assert!(chunks_memcmp_eq(&out4, &out8));
        // All sixteen forced emitters per chunk must survive.
        for mask in &ws.emit[..32] {
            assert_eq!(mask & 0xffff, 0xffff);
        }
    }

    #[test]
    fn test_w16_cell_pvs_floor_ge_4_guard_and_unknown_visible_no_floor0_alias() {
        // Cook Floor 0 completely OCCLUDED (0) so any silent `floor & 3` wrap from Floor 4/5
        // would falsely return PVS_OCCLUDED (0)!
        let mut pvs = [0u64; 2048];
        for cx in 0..8usize {
            for cz in 0..8usize {
                let s0 = cell_pvs_index(1, 0, cx, cz);
                let d0 = cell_pvs_index(1, 0, (cx + 1) & 7, cz);
                cell_pvs_set(&mut pvs, s0, d0, PVS_OCCLUDED);
            }
        }
        // Floor 0..3 stay valid indices 0..255
        assert!(cell_pvs_index(1, 3, 7, 7) < 256);

        // Floor >= 4 in 5+-storey buildings (and OOB coords) MUST return CELL_PVS_UNKNOWN_INDEX!
        assert_eq!(cell_pvs_index(1, 4, 3, 4), CELL_PVS_UNKNOWN_INDEX);
        assert_eq!(cell_pvs_index(1, 5, 2, 1), CELL_PVS_UNKNOWN_INDEX);
        assert_eq!(cell_pvs_index(1, 0, 8, 0), CELL_PVS_UNKNOWN_INDEX);
        assert_eq!(cell_pvs_index(0, 0, 16, 0), CELL_PVS_UNKNOWN_INDEX);

        // Attempting to write to Floor 4 must NOT stomp Floor 0's occluded entry!
        let f4_idx = cell_pvs_index(1, 4, 3, 4);
        let f0_idx = cell_pvs_index(1, 0, 3, 4);
        let f0_nbr = cell_pvs_index(1, 0, 4, 4);
        cell_pvs_set(&mut pvs, f4_idx, f0_nbr, PVS_OPEN);
        assert_eq!(cell_pvs_get(&pvs, f0_idx, f0_nbr), PVS_OCCLUDED);

        // Querying with Floor 4/5 or index >= 256 returns PVS_DYNAMIC_PORTAL (2)
        assert_eq!(cell_pvs_get(&pvs, f4_idx, f0_nbr), PVS_DYNAMIC_PORTAL);
        assert_eq!(cell_pvs_get(&pvs, f0_idx, f4_idx), PVS_DYNAMIC_PORTAL);
        assert_eq!(cell_pvs_get(&pvs, 260, f0_nbr), PVS_DYNAMIC_PORTAL);
        assert_eq!(
            cell_pvs_query_mode1_safe(&pvs, 4, 3, 4, 4, 5, 4, true),
            PVS_DYNAMIC_PORTAL
        );
        // Intra-cell diagonal and cross-sector queries return the same value
        assert_eq!(
            cell_pvs_query_mode1_safe(&pvs, 0, 3, 4, 0, 3, 4, true),
            PVS_DYNAMIC_PORTAL
        );
        assert_eq!(
            cell_pvs_query_mode1_safe(&pvs, 0, 3, 4, 0, 4, 4, false),
            PVS_DYNAMIC_PORTAL
        );
        assert_eq!(
            cell_pvs_query_mode1_safe(&pvs, 0, 3, 4, 0, 4, 4, true),
            PVS_OCCLUDED
        );
    }

    #[test]
    fn test_w16_sim_wind_profile32_refuses_an_unknown_surface_mode() {
        let good = SimWindProfile32 { base_wind_q8: [256, 0, -128], ..Default::default() }.to_pod_bytes();
        for mode in 0..=255u8 {
            let mut bytes = good;
            bytes[24] = mode;
            let loaded = SimWindProfile32::from_pod_bytes(&bytes);
            assert_eq!(loaded.map(|p| p.to_pod_bytes()), (mode <= 1).then_some(bytes), "mode {mode}");
        }
    }

    #[test]
    fn test_w16_sim_wind_profile32_signed_alt_gust_lut_and_pod() {
        assert_eq!(size_of::<SimWindProfile32>(), 32);
        assert_eq!(offset_of!(SimWindProfile32, ekman_veer_q8), 30);

        let mut prof = SimWindProfile32 {
            base_wind_q8: [512, 0, -256],
            gust_amp_q8: 128,
            alt_shear_lut_q8: [256, 300, 340, 380, 400, 420, 440, 460],
            realm_surface_mode: 0,
            weather_rev_lo: 7,
            gust_phase_q16: 16_384, // +pi/2 => sin = +32767
            thermal_updraft_q8: 48,
            ekman_veer_q8: 0,
        };

        // Signed negative altitude (e.g. -250 m cavern) clamps cleanly to band 0 (shear=256), never u16::MAX!
        let w_neg = prof.sample_wind_q8(-250, false, [0, 0, 0]);
        let w_zero = prof.sample_wind_q8(0, false, [0, 0, 0]);
        assert_eq!(w_neg, w_zero);
        // gust_q8 = (128 * 32767) >> 15 = 127
        assert_eq!(w_neg[0], 512 + 127);
        assert_eq!(w_neg[1], 48);
        assert_eq!(w_neg[2], -256 + (127 >> 1));

        // Flip gust_phase_q16 to -pi/2 (49,152 => sin = -32767)
        prof.gust_phase_q16 = 49_152;
        let w_neg_phase = prof.sample_wind_q8(-250, false, [0, 0, 0]);
        assert_eq!(w_neg_phase[0], 512 - 128); // (128 * -32767) >> 15 == -128 (arithmetic shift)

        // Bytes 30..32 carry the veer.
        prof.ekman_veer_q8 = -30 * 256;
        let bytes = prof.to_pod_bytes();
        assert_eq!(bytes[30..32], (-7_680i16).to_le_bytes());
        assert_eq!(SimWindProfile32::from_pod_bytes(&bytes), Some(prof));

        // Shear is linear between 640 m knots: 1,600 m is the mean of knots 2 and 3.
        let calm = SimWindProfile32 {
            base_wind_q8: [256, 0, 0],
            alt_shear_lut_q8: [256, 320, 384, 512, 576, 640, 704, 768],
            ..Default::default()
        };
        let x = |alt| calm.sample_wind_q8(alt, false, [0; 3])[0];
        assert_eq!([x(0), x(640), x(1_280), x(1_600), x(4_480), x(i16::MAX)], [256, 320, 384, 448, 768, 768]);
        for alt in 0..4_600 {
            assert!((0..=1).contains(&(x(alt + 1) - x(alt))), "no step at {alt} m");
        }
        // 90 degrees of veer at the top turns wind from +x to +z (clockwise from above).
        let veer = SimWindProfile32 { base_wind_q8: [2_560, 0, 0], alt_shear_lut_q8: [256; 8], ekman_veer_q8: 90 * 256, ..Default::default() };
        let v = |alt| veer.sample_wind_q8(alt, false, [0; 3]);
        assert_eq!(v(0), [2_560, 0, 0]);
        assert_eq!((v(4_480)[0], v(4_480)[2]), (0, 2_559));
        // The gust turns with the wind.
        let gust = SimWindProfile32 { gust_amp_q8: 512, gust_phase_q16: 16_384, ..veer };
        let g = gust.sample_wind_q8(4_480, false, [0; 3]);
        assert_eq!((g[0], g[2]), (-255, 3_070));
        assert!((v(2_240)[0] - 1_810).abs() <= 2 && (v(2_240)[2] - 1_810).abs() <= 2);
    }

    #[test]
    fn test_w16_portal_acoustic_cache_v2_pareto_non_dominated_hearing() {
        assert_eq!(size_of::<PortalPath32>(), 4);
        assert_eq!(size_of::<Bs3PortalLink24>(), 24);
        assert_eq!(size_of::<PortalAcousticCacheV2>(), 2256);

        let mut cache = Box::new(PortalAcousticCacheV2::zeroed());
        // Populate Top-2 Pareto skyline: (6 m / 1 dB) AND (3 m / 4 dB)
        cache.pairs[2][5] = [
            PortalPath32 {
                dist_q2: 24,   // 6.0 m
                loss_db_q1: 2, // 1 dB
                hops_and_flags: 8 | 4 | 2,
                path_id: 1,
            },
            PortalPath32 {
                dist_q2: 12,   // 3.0 m
                loss_db_q1: 8, // 4 dB
                hops_and_flags: 8 | 4 | 1,
                path_id: 2,
            },
        ];
        // At 7 m Normal hearing threshold (28 Q2) + 2 m intra-room offset (8 Q2):
        // path 0 (6+2=8 m > 7 m) fails, while retained Pareto path 1 (3+2=5 m <= 7 m) succeeds!
        assert!(cache.max_hearing_passes(2, 5, 8, 28, 12));
        // Strictly dominated query within Whisper (2.0 m = 8 Q2) fails both paths -> false
        assert!(!cache.max_hearing_passes(2, 5, 0, 8, 12));

        // Verify 3-hop Pareto graph rebuild stores both extreme labels coherently
        let g = RoomPortalGraph16::build_tavern_icell();
        g.rebuild_cache_v2(99, 1, &mut cache);
        for s in 0..16 {
            for d in 0..16 {
                let (ref_p, _) = g.query_3hop_pareto(s, d);
                assert_eq!(cache.pairs[s][d], ref_p);
            }
        }
    }

    #[test]
    fn test_w16_swarm_cluster_proxy24_and_bs1_harvest_escrow12_high_world_and_q8_mass() {
        assert_eq!(size_of::<SwarmClusterProxy24>(), 24);
        assert_eq!(size_of::<Bs1HarvestEscrow12>(), 12);

        // Outside legacy +-2047.9 m i16 Q4 range AND +4.5 km sky island height (+4,500 * 16 = 72,000 > i16::MAX)!
        let world_q4 = [12_400 * 16, 4_500 * 16, -18_900 * 16];
        let mut p24 = SwarmClusterProxy24::from_world_q4(world_q4, 0xFFFF, 7, 11, 0x0205);
        assert_eq!(p24.realm_id, 7);
        assert_eq!(p24.to_world_q4(), world_q4);
        assert_eq!(p24.alive_mask.count_ones(), 16);
        assert!(p24.kill_member(5));
        assert!(!p24.kill_member(5));
        assert_eq!(p24.alive_mask.count_ones(), 15);

        // Coordinates beyond +-2,097 km clamp cleanly to i16::MIN..=i16::MAX instead of wrapping
        let clamped_hi = SwarmClusterProxy24::from_world_q4([i32::MAX, 0, i32::MIN], 1, 1, 1, 1);
        assert_eq!(clamped_hi.chunk_xz[0], i16::MAX);
        assert_eq!(clamped_hi.chunk_xz[1], i16::MIN);

        // Legacy u16 escrow overflows at 300 * 256 = 76,800 (> 65,535)!
        let outbreak_q8: u32 = 300 * 256;
        let mut legacy = Bs1HarvestEscrow8 {
            habitat_id: 1,
            species_id: 2,
            escrowed_mass: 65_000,
            committed_harvest: 0,
        };
        let mut bio = 200_000u32;
        assert!(!legacy.debit_spawn(&mut bio, 1_000), "u16 escrow overflows above 65,535");

        // Upgraded u32 Bs1HarvestEscrow12 conserves 76,800+ Q8 mass with zero overflow!
        let mut e12 = Bs1HarvestEscrow12 {
            escrowed_mass: 0,
            committed_harvest: 0,
            habitat_id: 11,
            species_id: 5,
        };
        assert!(e12.debit_spawn(&mut bio, outbreak_q8));
        assert!(e12.record_kill(25_600));
        assert!(e12.refund_despawn(&mut bio, 51_200));
        assert!(e12.record_angling_harvest(&mut bio, 1_280));
        assert_eq!(bio + e12.escrowed_mass + e12.committed_harvest, 200_000);
        assert_eq!(e12.escrowed_mass, 0);
        assert_eq!(e12.committed_harvest, 26_880);
    }

    #[test]
    fn test_w16_query_3hop_pareto_rejects_4hop_bleed() {
        let mut g = RoomPortalGraph16 {
            deg: [0; 16],
            nbr: [[0; 4]; 16],
            dist_dm: [[0; 4]; 16],
            loss_q1: [[0; 4]; 16],
        };
        let mut add_dir = |a: usize, b: usize, d_dm: u8, l_q1: u8| {
            let da = g.deg[a] as usize;
            g.nbr[a][da] = b as u8;
            g.dist_dm[a][da] = d_dm;
            g.loss_q1[a][da] = l_q1;
            g.deg[a] += 1;
        };
        // 4-hop low-loss path: 0 -> 1 -> 2 -> 3 -> 4 (total loss = 4)
        add_dir(0, 1, 10, 1);
        add_dir(1, 2, 10, 1);
        add_dir(2, 3, 10, 1);
        add_dir(3, 4, 10, 1);
        // Only valid 3-hop path: 0 -> 2 -> 3 -> 4 (total loss = 52)
        add_dir(0, 2, 20, 50);
        // Unreachable within 3 hops (4-hop only: 5 -> 6 -> 7 -> 8 -> 9)
        add_dir(5, 6, 10, 1);
        add_dir(6, 7, 10, 1);
        add_dir(7, 8, 10, 1);
        add_dir(8, 9, 10, 1);

        let (pareto, _) = g.query_3hop_pareto(0, 4);
        assert!(pareto[0].is_valid());
        assert_eq!(pareto[0].loss_db_q1, 52, "4-hop path leaked into 3-hop query!");
        assert_eq!(pareto[0].hops_and_flags & 3, 3);

        let (packed, _) = g.query_3hop(0, 4);
        let legacy_loss = ((packed >> 1) & 0x7F) as u8;
        assert_eq!(legacy_loss, 52, "4-hop path leaked into query_3hop!");

        let (unreach, _) = g.query_3hop_pareto(5, 9);
        assert!(!unreach[0].is_valid());
    }

    #[test]
    fn w16_portal_row_matches_an_exhaustive_three_hop_search() {
        fn walk(g: &RoomPortalGraph16, u: usize, hop: u8, d: u32, l: u32, best: &mut [[(u32, u32); 2]; 16]) {
            best[u][0] = best[u][0].min((l, d));
            best[u][1] = best[u][1].min((d, l));
            for ei in 0..if hop < 3 { g.deg[u] as usize } else { 0 } {
                let (nd, nl) = (d + (g.dist_dm[u][ei] as u32 * 2 + 4) / 5, l + g.loss_q1[u][ei] as u32);
                if nd < 255 && nl < 255 {
                    walk(g, g.nbr[u][ei] as usize, hop + 1, nd, nl, best);
                }
            }
        }
        let mut rng = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = |n: u64| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng % n
        };
        let (mut wide_pairs, mut wide_off, mut wide_lost) = (0u32, 0u32, 0u32);
        for round in 0..200u64 {
            let mut g = RoomPortalGraph16 { deg: [0; 16], nbr: [[0; 4]; 16], dist_dm: [[0; 4]; 16], loss_q1: [[0; 4]; 16] };
            // Even rounds: three edges can never reach 255. Odd rounds: they can.
            let (dist, loss) = if round % 2 == 0 { (210, 84) } else { (255, 200) };
            for _ in 0..26 {
                let (a, b, d, l) = (next(16) as usize, next(16) as usize, 1 + next(dist) as u8, next(loss) as u8);
                if a == b || g.deg[a] == 4 || g.deg[b] == 4 {
                    continue;
                }
                for (x, y) in [(a, b), (b, a)] {
                    let k = g.deg[x] as usize;
                    (g.nbr[x][k], g.dist_dm[x][k], g.loss_q1[x][k]) = (y as u8, d, l);
                    g.deg[x] += 1;
                }
            }
            for src in 0..16 {
                let mut best = [[(999, 999); 2]; 16];
                walk(&g, src, 0, 0, 0, &mut best);
                let (row, work) = g.pareto_row(src);
                assert!(work <= 84);
                for dst in (0..16).filter(|&d| d != src) {
                    let [p0, p1] = row[dst];
                    let near = if p1.is_valid() { p1 } else { p0 };
                    let got = [(p0.loss_db_q1 as u32, p0.dist_q2 as u32), (near.dist_q2 as u32, near.loss_db_q1 as u32)];
                    let want = best[dst].map(|b| if b.0 == 999 { (255, 255) } else { b });
                    assert!(p0.is_valid() || row[dst] == [PortalPath32::NONE; 2]);
                    if round % 2 == 0 {
                        assert_eq!(got, want);
                    } else {
                        assert_eq!(got, want, "not exact at the packed boundary");
                        wide_pairs += 1;
                        wide_off += u32::from(got != want);
                        wide_lost += u32::from(!p0.is_valid() && want[0].0 < 255);
                    }
                    for p in [p0, p1].into_iter().filter(|p| p.is_valid()) {
                        let back = g.nbr[dst][(p.hops_and_flags >> 4) as usize] as usize;
                        assert!(back < 16 && ((p.hops_and_flags & 3) != 1 || back == src));
                        assert!(p.hops_and_flags & 4 == 0 || (p.hops_and_flags & 3) == 1 && p.loss_db_q1 <= 6);
                    }
                }
            }
        }
        assert_eq!((wide_pairs, wide_off, wide_lost), (24_000, 0, 0));
        println!("portal row near 255: {wide_pairs} pairs, {wide_off} not the best path, {wide_lost} lost");
    }
}
