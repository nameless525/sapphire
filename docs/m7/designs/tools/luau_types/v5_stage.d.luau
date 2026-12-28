--!strict
-- AUTO-GENERATED from luau_api_idl.toml (SapphireHostApi v5.9 / WorldHostAbi v5.9, Luau 0.740).
export type Meters = number
export type Seconds = number
export type Degrees = number
export type Radians = number
export type Norm01 = number
export type Ticks = number
export type Q8 = number
export type Q15 = number
export type Q16 = number
export type PlayerSlotId = number
export type Nits = number
export type Kelvin = number
export type Ev100 = number
export type Millimeters = number
export type FStop = number
export type ColorRgba32 = number
export type Kilograms = number
export type MetersPerSec = number
export type RadPerSec = number
export type Newtons = number
export type NewtonSeconds = number
export type NewtonMeters = number
export type Joules = number
export type Bps = number
export type CurrencyQ16 = number
export type SimDays = number
export type SimMinutes = number
export type SimYears = number
export type AxisQ15 = number
export type Decibels = number
export type Hertz = number
export type Milliseconds = number
export type Pixels = number
export type LocId = number
export type RenderTier = "DH" | "DL" | "MH" | "ML"
export type NoiseKind = "value2" | "grad2" | "grad3" | "worley2_f1" | "worley2_f2" | "fbm2" | "ridged2" | "curl3"
export type WorleyMetric = "euclidean_sq" | "manhattan" | "chebyshev"
export type SapphireError =
  "stale_handle" | "cmd_ring_full" | "move_denied" | "nested_tx" | "so6_denied" | "unconfirmed_tick"
  | "invalid_arg" | "capacity_full" | "coop_live_unpaused" | "thermal_paused" | "thermal_throttled"
  | "cooldown" | "floor_pending" | "not_found" | "quota_exceeded" | "insufficient_items"
  | "unsupported_tier" | "strobe_clamped" | "batch_overflow" | "disclosure_denied"
  | "tier_fallback_required" | "pool_exhausted" | "nav_pending" | "nav_blocked_temp"
declare extern type Entity with end
declare extern type Actor with end
declare extern type CitizenId with end
declare extern type FactId with end
declare extern type ObjectId with end
declare extern type QuestId with end
declare extern type ZoneHandle with end
declare extern type AnimHandle with end
declare extern type MontageHandle with end
declare extern type AudioHandle with end
declare extern type WorldHandle with end
declare extern type LightHandle with end
declare extern type DecalHandle with end
declare extern type MaterialInstHandle with end
declare extern type MeshBatchHandle with end
declare extern type RigidBody with end
declare extern type JointHandle with end
declare extern type SensorVolume with end
declare extern type Vehicle with end
declare extern type MovingPlatform with end
declare extern type WeldGraph with end
declare extern type ForceFieldHandle with end
declare extern type DestructibleHandle with end
declare extern type Contraption with end
-- Living-World HandleKinds inside existing LUTAG 0, 1, 3, 7 (v5.5, +0 LUTAGs).
declare extern type SquadId with end
declare extern type ArmyCohort with end
declare extern type PatronId with end
declare extern type UgcPawnId with end
declare extern type EvidenceSession with end
declare extern type DocumentId with end
declare extern type ContractId with end
declare extern type ServiceTicketId with end
declare extern type PropertyUnitId with end
declare extern type WarrantId with end
declare extern type BlueprintId with end
declare extern type DialogueSession with end
declare extern type ActiveWar with end
declare extern type DistrictId with end
declare extern type VenueId with end
declare extern type PortalHandle with end
declare extern type AnchorId with end
declare extern type WildCamp with end
declare extern type ParlorSession with end
declare extern type WaystoneId with end
declare extern type RealmId with end
declare extern type PolityId with end
declare extern type OrgId with end
declare extern type HouseholdId with end
declare extern type EnterpriseId with end
declare extern type MandateSlot with end
declare extern type GovernanceDocket with end
declare extern type DiplomaticCrisis with end
declare extern type CovertScheme with end
declare extern type VoteHandle with end
-- Stage-only Pillar 05 HandleKinds (143..=149) inside existing LUTAG 4 (v5.6, +0 LUTAGs).
declare extern type UiWidgetHandle with end
declare extern type MotionGraphHandle with end
declare extern type AudioBusHandle with end
declare extern type SoundPatchHandle with end
declare extern type A11yNodeHandle with end
declare extern type StudioPanelHandle with end
declare extern type StudioTxHandle with end
-- v5.7 Procedural Graphics & PCG HandleKinds (150..=154) inside existing LUTAG 4 (+0 LUTAGs).
declare extern type DynamicMeshHandle with end
declare extern type DynamicTexHandle with end
declare extern type CustomPassHandle with end
declare extern type ComputeKernelHandle with end
declare extern type WfcSessionHandle with end
-- v5.8 Pillar-02 World/Nav/Swarm/Cinema/VFX HandleKinds (+3 revived: 56, 141, 142; +6 new: 57..=59, 155..=157; +0 LUTAGs).
declare extern type NavCutHandle with end
declare extern type FlowFieldHandle with end
declare extern type SwarmHandle with end
declare extern type FluidStrandHandle with end
declare extern type ClothPinHandle with end
declare extern type RibbonHandle with end
declare extern type CinemaTrackHandle with end
declare extern type WindVolumeHandle with end
-- LUTAG 9 (StructRef64) & LUTAG 10 (KernelHandle64): zero-GC cursors/handles REJECTED by Handle64.index/gen.
declare extern type StructRef64 with end
declare extern type VfxHandle with end
declare extern type StageSequence with end
declare extern type SceneBinding with end
declare extern type RigHandle with end
declare extern type KernelHandle64 with end
export type RollbackTier = "delta_stripe" | "confirmed_only" | "recompute"
export type JobPhase = "post_physics" | "pre_commit" | "pre_extract"
export type JobOrder = "source" | "target"
export type JobOverflowPolicy = "clamp_canonical" | "fail_deterministic"
export type StructFieldType = "f32" | "i32" | "u32" | "u16" | "u8" | "bool" | "vec3" | "quat" | "handle64"
export type StageCmdOp = "mesh_instance" | "mesh_vis_lod" | "vfx_spawn_particle" | "vfx_param_set" | "decal_spawn" | "light_update" | "mat_param" | "debug_prim"
export type Handle64 = Entity | Actor | CitizenId | FactId | ObjectId | QuestId | ZoneHandle | AnimHandle | MontageHandle | AudioHandle | WorldHandle | LightHandle | DecalHandle | MaterialInstHandle | MeshBatchHandle | RigidBody | JointHandle | SensorVolume | Vehicle | MovingPlatform | WeldGraph | ForceFieldHandle | DestructibleHandle | Contraption | SquadId | ArmyCohort | PatronId | UgcPawnId | EvidenceSession | DocumentId | ContractId | ServiceTicketId | PropertyUnitId | WarrantId | BlueprintId | DialogueSession | ActiveWar | DistrictId | VenueId | PortalHandle | AnchorId | WildCamp | ParlorSession | WaystoneId | RealmId | PolityId | OrgId | HouseholdId | EnterpriseId | MandateSlot | GovernanceDocket | DiplomaticCrisis | CovertScheme | VoteHandle | UiWidgetHandle | MotionGraphHandle | AudioBusHandle | SoundPatchHandle | A11yNodeHandle | StudioPanelHandle | StudioTxHandle | DynamicMeshHandle | DynamicTexHandle | CustomPassHandle | ComputeKernelHandle | WfcSessionHandle | NavCutHandle | FlowFieldHandle | SwarmHandle | FluidStrandHandle | ClothPinHandle | RibbonHandle | CinemaTrackHandle | WindVolumeHandle | VfxHandle | StageSequence | RigHandle
export type BitMask64<T> = setmetatable<{}, { read __metatable: "BitMask64", read __elem: () -> T }>
declare BitMask: {
  read empty: <T>() -> BitMask64<T>,
  read count: <T>(mask: BitMask64<T>) -> number,
  read is_empty: <T>(mask: BitMask64<T>) -> boolean,
  read contains: <T>(mask: BitMask64<T>, item: T) -> boolean,
  read band: <T>(a: BitMask64<T>, b: BitMask64<T>) -> BitMask64<T>,
  read bor: <T>(a: BitMask64<T>, b: BitMask64<T>) -> BitMask64<T>,
}
export type Quat = { read x: number, read y: number, read z: number, read w: number }
export type PoseCadence = "on1s" | "on2s" | "on3s" | "auto_lod" | "dynamic_action" | "rational"
export type ShelterClass = "open_sky" | "partial_canopy" | "roofed_outdoor" | "sealed_interior"
export type WeatherPreset = "clear" | "overcast" | "rain" | "storm" | "blizzard" | "fog_bank" | "sandstorm" | "aurora" | "mana_storm"
export type CinemaGrammarShot = "establishing" | "ots" | "two_shot" | "dutch_tilt" | "dolly_zoom" | "whip_pan" | "rack_focus" | "cutin"
export type CinemaAspect = "ratio_16_9" | "scope_2_39" | "vertical_9_16" | "academy_4_3"
export type WaterlineState = "dry" | "split_waterline" | "submerged"
export type RenderCapFlag = number
declare RenderCapFlag: {
    read KUWAHARA: RenderCapFlag,
    read VOL_CLOUDS: RenderCapFlag,
    read BOKEH_DOF: RenderCapFlag,
    read HDR10: RenderCapFlag,
    read RADIANCE_CASCADES: RenderCapFlag,
    read TRANSMISSION: RenderCapFlag,
    read BINDING_ARRAY: RenderCapFlag,
    read VISBUF_MESHLETS: RenderCapFlag,
    read DH_RT: RenderCapFlag,
    read mask: (...RenderCapFlag) -> BitMask64<RenderCapFlag>,
}
export type ClothPinSlot = number
declare ClothPinSlot: {
    read CAPE_SHOULDER: ClothPinSlot,
    read CAPE_HEM: ClothPinSlot,
    read SKIRT_WAIST: ClothPinSlot,
    read HAIR_ROOT: ClothPinSlot,
    read SLEEVE_CUFF: ClothPinSlot,
    read SASH_BELT: ClothPinSlot,
    read mask: (...ClothPinSlot) -> BitMask64<ClothPinSlot>,
}
export type HandSide = "left" | "right" | "both"
export type IkSpace = "world" | "component" | "bone"
export type HapticSide = "left" | "right" | "both"
export type TriggerEffectMode = "off" | "feedback" | "weapon" | "vibration"
export type RenderWorkflow = "standard_pbr" | "stylized_pbr" | "anime_character"
export type Tonemapper = "anime_film" | "agx" | "khronos_pbr_neutral"
export type SkyModel = "anime_stylized" | "neutral_physical"
export type UpscalerMode = "auto" | "tsr_v2" | "metalfx" | "external_plugin" | "spatial_ml" | "native"
export type GiQuality = "off" | "mobile_probe" | "desktop_clipmap" | "radiance_cascades"
export type AlphaMode = "opaque" | "mask" | "blend" | "transmission_dt"
export type DecalBlend = "pbr_full" | "albedo_only" | "normal_only" | "emissive_add" | "wetness_puddle"
export type MotionType = "static" | "kinematic" | "dynamic"
export type CcdMode = "discrete" | "linear_cast"
export type ShapeKind = "sphere" | "box" | "capsule" | "cylinder" | "convex_hull" | "mesh_asset" | "compound"
export type VehicleArchetype = "wheeled" | "tracked" | "motorcycle" | "watercraft" | "aircraft" | "moving_platform"
export type RagdollBodyMode = "kinematic" | "spring_anchored" | "tracked" | "limp"
export type ImpactFrameKind = "ink_bw" | "inverted_flash" | "dual_color_pop" | "silhouette_only"
export type PerspectiveMode = "third_person" | "first_person" | "top_down" | "side_scroll" | "free"
export type PhotoFormat = "png" | "jpg" | "exr_linear" | "webp"
export type DebugViewMode =
  "lit" | "wireframe" | "overdraw" | "meshlets" | "vsm_pages" | "gi_cascades"
  | "light_clusters" | "normals" | "roughness" | "metallic" | "albedo" | "reactive_mask" | "depth"
  | "physics_colliders" | "physics_contacts" | "physics_broadphase" | "physics_joints" | "physics_velocities" | "physics_islands"
  | "living_districts" | "living_polities" | "living_routines" | "living_markets" | "living_fields" | "living_biosphere" | "living_rumors"
export type ResponseLevel = "off" | "springs" | "bodies"
export type PhysicsDebugFlag = number
declare PhysicsDebugFlag: {
    read COLLIDERS: PhysicsDebugFlag,
    read CONTACTS: PhysicsDebugFlag,
    read JOINTS: PhysicsDebugFlag,
    read JOINT_LIMITS: PhysicsDebugFlag,
    read BROADPHASE: PhysicsDebugFlag,
    read VELOCITIES: PhysicsDebugFlag,
    read SLEEP_STATE: PhysicsDebugFlag,
    read COM_INERTIA: PhysicsDebugFlag,
    read VEHICLE_WHEELS: PhysicsDebugFlag,
    read CHARACTER_PROBES: PhysicsDebugFlag,
    read SENSORS: PhysicsDebugFlag,
    read FORCE_FIELDS: PhysicsDebugFlag,
    read DESTRUCTIBLE_BONDS: PhysicsDebugFlag,
    read WATER_GRID: PhysicsDebugFlag,
    read ISLANDS: PhysicsDebugFlag,
    read CLOTH_PROXIES: PhysicsDebugFlag,
    read mask: (...PhysicsDebugFlag) -> BitMask64<PhysicsDebugFlag>,
}
export type LivingDebugFlag = number
declare LivingDebugFlag: {
    read DISTRICTS: LivingDebugFlag,
    read POLITY_BORDERS: LivingDebugFlag,
    read ROUTINES: LivingDebugFlag,
    read CONVOYS: LivingDebugFlag,
    read RUMORS: LivingDebugFlag,
    read FIELDS: LivingDebugFlag,
    read BIOSPHERE: LivingDebugFlag,
    read UNREST: LivingDebugFlag,
    read LOD_TIERS: LivingDebugFlag,
    read WARRANTS: LivingDebugFlag,
    read MARKETS: LivingDebugFlag,
    read SCHEDULES: LivingDebugFlag,
    read mask: (...LivingDebugFlag) -> BitMask64<LivingDebugFlag>,
}
export type PhysicsWorldStatsView = { read active_bodies: number, read sleeping_bodies: number, read contact_count: number, read island_count: number, read tier1_vehicles: number, read tier2_vehicles: number, read static_bp_epoch: number }
export type AovHookSeam = "pre_grade_linear" | "post_grade_display"
export type RenderLayer = "main_view" | "shadow_caster" | "planar_reflection" | "photo_only" | "first_person_hidden"
declare extern type ReceiptBatch with end

declare Color: {
  read rgba: (r: number, g: number, b: number, a: number?) -> ColorRgba32,
}
-- Zero-alloc MaterialParamBlock128 scalar/vector IDs (D17 §5, floats 0..27; control_words immutable).
declare MaterialParam: {
    read BASE_COLOR_R: number,
    read BASE_COLOR_G: number,
    read BASE_COLOR_B: number,
    read BASE_COLOR_A: number,
    read EMISSIVE_R: number,
    read EMISSIVE_G: number,
    read EMISSIVE_B: number,
    read ALPHA_CUTOFF: number,
    read METALLIC: number,
    read ROUGHNESS: number,
    read NORMAL_SCALE: number,
    read AO_STRENGTH: number,
    read DIELECTRIC_F0: number,
    read CLEARCOAT: number,
    read CLEARCOAT_ROUGH: number,
    read ANISOTROPY: number,
    read ANISO_COS: number,
    read ANISO_SIN: number,
    read SSS_WRAP: number,
    read CEL_STEP: number,
    read TINT_R: number,
    read TINT_G: number,
    read TINT_B: number,
    read RIM_INTENSITY: number,
    read TRANSMISSION: number,
    read THICKNESS: number,
    read UV_SCALE_DISSOLVE: number,
    read CEL_RAMP_ROW: number,
    read VEC_BASE_COLOR: number,
    read VEC_EMISSIVE: number,
    read VEC_SSS_OR_RIM_TINT: number,
}
export type RationalTime = { read frame: string, read rate_num: number, read rate_den: number }

-- AnimCore v2 nominal identifiers & options (zero-alloc Stage.anim v5.1).
export type AnimParamId = string | number
export type AnimTriggerId = string | number
export type MotionStyleId = string | number
export type MontageId = string | number
export type AnimLayerId = string | number
export type EffectorId = string
export type FaceTargetId = string | number
export type ExpressionId = string | number
export type HandPresetId = string | number
export type SkinChannelId = string | number
export type HumanBoneId = string | number
export type PhysicsAnimProfileId = string | number
export type SocketId = string
export type ChooserTag = string
export type PoseSetTag = string
export type MontageOpts = { read slot: string?, read rate: number?, read blend_in_ticks: Ticks?, read blend_out_ticks: Ticks?, read start_section: string? }
export type IkTargetOpts = { read rot_euler: vector?, read pole: vector?, read weight: Norm01?, read space: IkSpace?, read blend_ticks: Ticks? }
export type AnimStateView = { read state_hash: number, read normalized_time: Norm01, read blending: boolean, read cadence: PoseCadence }

-- RenderCore v2 concrete Stage DTOs (v5.2).
export type GiParamsSpec = { read quality: GiQuality?, read bounce_scale: number?, read sky_bounce: number?, read normal_bias_m: Meters?, read indoor_blend: Norm01? }
export type ShadowParamsSpec = { read max_dist_m: Meters?, read cascade_bias: number?, read normal_bias_m: Meters?, read contact_shadow_len_m: Meters?, read softness: Norm01? }
export type RenderCapsView = { read max_local_lights: number, read max_decals: number, read supports_kuwahara: boolean, read supports_volumetric_clouds: boolean, read supports_bokeh_dof: boolean, read supports_hdr10: boolean, read supports_radiance_cascades: boolean, read supports_transmission: boolean }
export type HeroLightRigSpec = { read key_dir: vector, read key_color: vector, read key_intensity: number, read rim_color: vector?, read rim_intensity: Norm01?, read shadow_tint: vector?, read azimuth_clamp_deg: Degrees?, read elevation_clamp_deg: Degrees?, read catchlight: boolean? }
export type AtmoSkySpec = { read sky_model: SkyModel, read rayleigh_scale: number?, read mie_scale: number?, read mie_anisotropy: number?, read ozone_scale: number?, read aerial_perspective_m: Meters?, read horizon_tint: vector?, read zenith_tint: vector? }
export type CloudSpec = { read coverage: Norm01, read density: Norm01, read base_alt_m: Meters?, read top_alt_m: Meters?, read wind_vel: vector?, read silver_lining: Norm01?, read cel_step: Norm01? }
export type FogSpec = { read density: number, read height_falloff: number, read start_dist_m: Meters, read inscatter_color: vector, read anisotropy: Norm01?, read volumetric_enabled: boolean? }
export type WaterOpticsSpec = { read absorption_rgb: vector, read scatter_rgb: vector, read foam_threshold: Norm01?, read caustic_intensity: Norm01?, read planar_reflection: boolean? }
export type LightClusterStatsView = { read active_lights: number, read tier_cap: number, read shadow_tiles_used: number, read shadow_tiles_cap: number, read refused_count: number }
export type BloomSpec = { read intensity: Norm01, read threshold: number, read knee: Norm01?, read scatter: Norm01?, read halation: Norm01?, read halation_tint: vector? }
export type ExposureSpec = { read ev_bias: Ev100, read auto_adapt: boolean?, read min_ev: Ev100?, read max_ev: Ev100?, read speed_up: number?, read speed_down: number? }
export type BokehDofSpec = { read enabled: boolean, read focus_dist_m: Meters, read f_stop: FStop, read focal_length_mm: Millimeters?, read max_coc_half_px: number?, read bokeh_thresh: number? }
export type StrobeBudgetView = { read flashes_in_last_sec: number, read max_flashes_per_sec: number, read reduced_flashes_active: boolean, read daltonize_mode: string }
export type DecalOpts = { read opacity: Norm01?, read fade_sec: Seconds?, read lifetime_sec: Seconds?, read blend: DecalBlend?, read priority: number?, read emissive_rgb: vector? }
export type DecalPoolStatsView = { read active_count: number, read tier_cap: number }
export type GpuPassStatsView = { read pass_name: string, read gpu_ms_p50: number, read gpu_ms_p95: number, read draw_calls: number, read triangles: number, read meshlets_culled_pct: number }
export type RenderGraphStatsView = { read total_gpu_ms: number, read pass_count: number, read transient_rt_bytes: number, read aliased_saved_bytes: number, read external_dram_mb: number }
export type VramStatsView = { read total_vram_bytes: number, read budget_bytes: number, read textures_bytes: number, read geometry_bytes: number, read rt_pool_bytes: number, read streaming_headroom_bytes: number }
export type PsoStatsView = { read active_psos: number, read tier_cap: number, read compute_psos: number, read runtime_compiles: number, read warmup_sealed: boolean }

export type MandateInfoView = { read key: string, read kind: string, read expires_tick: Ticks, read external_party: CitizenId }
export type ActionRouteSpec = { read op: string, read key: string?, read variant: string?, read target: string?, read param: number? }
export type HudTargetFields = { read hp: string?, read name: string?, read gauge: string?, read prompt: string? }
export type ObjectiveBindFields = { read title: string?, read count: string?, read target: string?, read quest: string?, read objective: string? }
export type PanelVisibleCond = { read flag: string, read equals: boolean | number }
export type PanelBindFields = { read visible_when: PanelVisibleCond?, read title: string? }
export type ListBindSpec = { read item_template: string, read source_key: string, read max_items: number? }
export type ViewModelBindDesc = { read fields: { [string]: string }, read update_hz: number? }
export type ConsentDialogRequest = { read kind: string, read mandate: MandateSlot?, read subject: CitizenId?, read player_slot: PlayerSlotId?, read title_key: string?, read body_key: string? }
export type VfxReceiptBindDesc = { read effect: string, read scale_by: string? }
export type FoleyBindDesc = { read event: string?, read gain_by: string?, read is_shatter: boolean?, read material: string?, read cue: string?, read max_dist_m: Meters?, read chatter_ms: number? }
export type MaterialBindDesc = { read param: string, read source: string }
export type FoleyContactView64 = { read count: number, read total_impulse_ns: NewtonSeconds, read max_speed_mps: MetersPerSec, read dominant_mat_id: number, read surface_flags: number }
export type BeatInfoView = { read bpm: number, read beat: number, read bar: number, read phase: number }
export type SafeAreaInsets = { read top: number, read bottom: number, read left: number, read right: number }
export type VmStatsView = { read live_bytes: number, read hook_allocs: number, read fuel_used: number }
export type MemoryStatsView = { read slab_used_bytes: number, read slab_cap_bytes: number }
export type FrameBudgetView = { read stage_us: number, read budget_us: number, read zero_vm_ratio: number }
export type LayoutPatch = {
    read x: Pixels?,
    read y: Pixels?,
    read w: Pixels?,
    read h: Pixels?,
    read opacity: Norm01?,
    read scale: number?,
    read rot_deg: Degrees?,
    read visible: boolean?,
    read isolated: boolean?,
    read theme_token: string?,
}
-- Pillar 05 v5.6 Stage enums & BitMask64 flag tables (UX/Audio/Loc/A11y/Studio/Platform).
export type ThermalTier = "nominal" | "fair" | "serious" | "critical"
export type InputDeviceFamily = "kb_mouse" | "abxy_hid" | "cross_circle_hid" | "bayx_hid" | "steam_deck" | "touch"
export type DaltonizeMode = "off" | "protanopia" | "deuteranopia" | "tritanopia" | "achromatopsia"
export type DrcProfile = "home" | "portable" | "night"
export type MusicQuantizeGrid = "immediate" | "beat" | "bar" | "next_entry" | "phrase"
export type UiLensMode = "default" | "lore_codex" | "tactical_grid" | "cartography" | "high_contrast_aaa"
export type A11yRole = "window" | "panel" | "button" | "toggle" | "slider" | "label" | "list" | "list_item" | "dialog" | "alert" | "tab" | "meter" | "text_input"
export type SdhPriority = "ambient" | "dialogue" | "combat_cue" | "critical_threat"
export type TextWritingMode = "horizontal_tb" | "vertical_rl" | "vertical_lr"
export type NumberFormatStyle = "decimal" | "percent" | "compact" | "ordinal" | "currency"
export type LookDevMode = "lit" | "albedo_checker" | "roughness" | "metallic" | "normals" | "overdraw" | "tbdr_tiles" | "ml_emulation"
export type PackDeliveryState = "installed" | "queued" | "downloading" | "verifying" | "paused" | "error" | "not_installed"
export type DynamicTexFormat = "r8_unorm" | "rgba8_unorm" | "rgba16_float"
export type A11yFlag = number
declare A11yFlag: {
    read SCREEN_READER: A11yFlag,
    read MENU_TTS: A11yFlag,
    read SDH_CAPTIONS: A11yFlag,
    read HIGH_CONTRAST: A11yFlag,
    read REDUCE_MOTION: A11yFlag,
    read PHOTOSENSITIVE_SAFE: A11yFlag,
    read DYSLEXIA_FONT: A11yFlag,
    read ONE_HANDED: A11yFlag,
    read mask: (...A11yFlag) -> BitMask64<A11yFlag>,
}
export type StudioOverlayFlag = number
declare StudioOverlayFlag: {
    read OFPA_CELLS: StudioOverlayFlag,
    read UI_DAMAGE_TILES: StudioOverlayFlag,
    read AUDIO_PORTALS: StudioOverlayFlag,
    read CAUSAL_LINKS: StudioOverlayFlag,
    read A11Y_BOUNDS: StudioOverlayFlag,
    read HEATMAP_T17A: StudioOverlayFlag,
    read mask: (...StudioOverlayFlag) -> BitMask64<StudioOverlayFlag>,
}
export type LocScalar = string | number | boolean
export type LocArgs = { [string]: LocScalar }
export type SkillRollView = { read passed: boolean, read total: number, read dc: number, read margin: number }
-- SapphireHostApi v5.4 L5 Visual-Only Parallel Jobs DTOs (`SC11`, Stage.render bit 7).
export type StageSoaTableView<T = StructRef64> = { read len: (self: StageSoaTableView<T>) -> number, read at: (self: StageSoaTableView<T>, row: number) -> T?, read lane: (self: StageSoaTableView<T>) -> T }
export type StageCmdSink = { read emit: (self: StageCmdSink, op: number, target_id: number, pos: vector, aux0: number?, aux1: number?, flags: number?) -> () }
export type StageJobUniforms = { [string]: number | boolean | vector }
export type StageSoaBinding<T = StructRef64> = { [string]: StageSoaTableView<T> }
export type StageJobOpts = { read phase: JobPhase?, read chunk: number?, read max_cmds_per_chunk_mc: number, read max_cmds_per_chunk_da: number, read aot: boolean? }
export type StageKernelFn<T = StructRef64, U = StageJobUniforms> = (lane: T, uniforms: U, cmds: StageCmdSink) -> ()
export type StageJobStatsView = { read chunks_run: number, read cmds_emitted: number, read strobe_clamped: number, read fuel_used: number, read fuel_cap: number }

export type StageSignal<T, K> = setmetatable<{}, {
    read __metatable: "StageEvent",
    read signature: () -> (T, K),
}>
export type DirectStageSignal<T, K> = StageSignal<T, K> & ((fn: (T) -> ()) -> ())

export type StageTickReceipts = { read tick: Ticks, read batch: ReceiptBatch, read control_count: number, read target: Actor, read hit_zone: string, read impulse: number, read origin: vector, read pos: vector }
export type StageUiFrame = { read tick: Ticks, read focus_pos: vector, read markers: { vector }, read nav_points: { vector }, read activation: string?, read markers_buf: buffer?, read marker_count: number?, read nav_buf: buffer?, read nav_count: number? }
export type StageFrameRenderView = { read tick: Ticks, read dt_sec: Seconds, read frame_index: number, read camera_pos: vector, read camera_fwd: vector, read thermal_tier: number, read hdr_active: boolean, read display_w: number, read display_h: number }
export type StageSequenceReady = { read sequence: StageSequence, read binding: SceneBinding }
export type StageSceneAck = { read command: string, read ordinal: number, read sequence: StageSequence?, read effective_tick: Ticks?, read error: SapphireError? }
export type StageAnimNotify = { read actor: Actor, read notify_id: string, read phase: Norm01, read tick: Ticks, read chooser_mask: BitMask64<ChooserTag>, read limb_mask: BitMask64<HumanBoneId>, read vel: vector, read yaw_rad: Radians, read target_pos: vector }
export type StageDisplayChangedView = { read width: number, read height: number, read refresh_hz: number, read hdr_max_nits: Nits, read hdr_active: boolean, read thermal_tier: number }

declare Stage: {
  read IS_DEV: boolean,
  read events: {
    read tick_receipts: DirectStageSignal<StageTickReceipts, "tick_receipts">,
    read frame_ui: DirectStageSignal<StageUiFrame, "frame_ui">,
    read frame_render: DirectStageSignal<StageFrameRenderView, "frame_render">,
    read when: <T, K>(signal: StageSignal<T, K>, fn: (T) -> ()) -> (),
    read sequence_ready: StageSignal<StageSequenceReady, "sequence_ready">,
    read scene_ack: StageSignal<StageSceneAck, "scene_ack">,
    read timeline: StageSignal<{ read sequence: StageSequence, read marker: string, read time: number }, "timeline">,
    read craft_station_beat: StageSignal<{ read station_key: string, read beat_index: number, read quality_q8: number }, "craft_station_beat">,
    read dialogue_turn: StageSignal<{ read speaker: CitizenId, read line_key: string, read duration_sec: number }, "dialogue_turn">,
    read vo_fallback_tier: StageSignal<{ read speaker: CitizenId, read tier: number, read reason: string }, "vo_fallback_tier">,
    read anim_notify: StageSignal<StageAnimNotify, "anim_notify">,
    read display_changed: StageSignal<StageDisplayChangedView, "display_changed">,
    read physics_contact_fx: StageSignal<{ read contacts_buf: buffer, read count: number }, "physics_contact_fx">,
    read cloth_response: StageSignal<{ read actor: Actor, read kind: string, read pin_id: number, read stress: Norm01 }, "cloth_response">,
    read living_world_receipts: StageSignal<{ read tick: Ticks, read citizen_deltas_buf: buffer, read market_deltas_buf: buffer, read polity_deltas_buf: buffer, read counts_packed: number }, "living_world_receipts">,
    read market_ticker: StageSignal<{ read tick: Ticks, read rows_buf: buffer, read count: number }, "market_ticker">,
    read polity_border_changed: StageSignal<{ read tick: Ticks, read district_id: DistrictId, read prev_polity: PolityId, read new_polity: PolityId }, "polity_border_changed">,
    read time_skip_progress: StageSignal<{ read cuts_done: number, read cuts_total: number, read current_year: SimYears, read current_day: SimDays, read done: boolean }, "time_skip_progress">,
    read ui_focus_changed: StageSignal<{ read prev_widget_id: number, read widget_id: number, read by_gamepad: boolean }, "ui_focus_changed">,
    read audio_beat_bar: StageSignal<{ read bar: number, read beat: number, read bpm_mbpm: number, read cue_hash: number }, "audio_beat_bar">,
    read locale_swapped: StageSignal<{ read locale_hash: number, read direction: "ltr" | "rtl", read writing_mode: TextWritingMode, read slab_gen: number }, "locale_swapped">,
    read a11y_prefs_changed: StageSignal<{ read flags: BitMask64<A11yFlag>, read daltonize: DaltonizeMode, read ui_scale_pct: number, read reduce_motion: boolean }, "a11y_prefs_changed">,
    read ime_composition: StageSignal<{ read active: boolean, read cursor_byte: number, read sel_len: number, read inset_bottom: Pixels }, "ime_composition">,
    read studio_selection_changed: StageSignal<{ read count: number, read primary_lo: number, read primary_hi: number, read tx_epoch: number }, "studio_selection_changed">,
    read studio_hot_reload: StageSignal<{ read reload_epoch: number, read prep_us: number, read tier: number, read migrated: boolean }, "studio_hot_reload">,
    read pack_delivery_progress: StageSignal<{ read pack_hash: number, read state: PackDeliveryState, read progress_bps: Bps }, "pack_delivery_progress">,
    read procgen_ready: StageSignal<{ read session: WfcSessionHandle, read cell_count: number, read commit_tick: Ticks, read dirty_chunks: number }, "procgen_ready">,
    read cinema_cut: StageSignal<{ read sequence: StageSequence, read shot_id: number, read take_id: number, read frame_lo: number, read frame_hi: number, read rate_num: number, read rate_den: number, read aspect: CinemaAspect }, "cinema_cut">,
    read waterline_changed: StageSignal<{ read state: WaterlineState, read submerged_depth_m: Meters, read wet_lens_rem_sec: Seconds }, "waterline_changed">,
    read drr_tier_changed: StageSignal<{ read render_scale: Norm01, read upscaler: UpscalerMode, read thermal_tier: number, read gpu_us: number }, "drr_tier_changed">,
  },
  read a11y: {
   read A11Y_NODE_STRIDE: number,
   read SDH_CUE_STRIDE: number,
   read announce_loc: (loc_id: LocId, assertive: boolean, a0: number?) -> SapphireError?,
   read apply_remap_preset: (preset_key: string) -> SapphireError?,
   read flush_tts: () -> (),
   read pack_node_cmd: (buf: buffer, idx: number, node_id: number, parent_id: number, name_loc_id: LocId, role: number, state_flags: number, x: Pixels, y: Pixels, w: Pixels, h: Pixels, value: number?, action_mask: number?) -> (),
   read prefs_fast: () -> (BitMask64<A11yFlag>, number, number, number, number, number),
   read remap_conflict_count: (context: string) -> number,
   read set_comfort_sliders: (camera_shake: Norm01, head_bob: Norm01, motion_blur: Norm01, speedlines: Norm01, reduce_motion: boolean) -> (),
   read set_daltonize: (mode: DaltonizeMode, severity: Norm01) -> (),
   read speak_menu: (loc_id: LocId, priority: number?, interrupt: boolean?) -> SapphireError?,
   read strobe_budget_fast: () -> (number, number, boolean, number),
   read submit_nodes_batch: (buf: buffer, count: number) -> SapphireError?,
   read submit_sdh_batch: (buf: buffer, count: number) -> SapphireError?,
  },
  read anim: {
   read ANIM_CMD_STRIDE: number,
   read anim_stats_fast: () -> (number, number, number, number),
   read apply_bone_impulse: (target: Actor, bone: HumanBoneId, impulse: vector) -> SapphireError?,
   read apply_soft_tissue_impulse: (actor: Actor, bone_id: number, impulse: vector, radius_m: Meters) -> (),
   read batch_submit: (cmd_buf: buffer, count: number) -> SapphireError?,
   read bind_lipsync_voice: (target: Actor, emitter: AudioHandle) -> SapphireError?,
   read clear_ik_target: (target: Actor, effector: EffectorId, blend_ticks: Ticks?) -> SapphireError?,
   read clear_warp_target: (target: Actor, warp_name: string) -> SapphireError?,
   read crossfade_inertial: (target: Actor, state_key: string, half_life_s: Seconds) -> SapphireError?,
   read drive_skin_react: (target: Actor, channel: SkinChannelId, goal: Norm01, half_life_s: Seconds?) -> SapphireError?,
   read force_pose_search: (target: Actor, set_mask: BitMask64<PoseSetTag>?) -> SapphireError?,
   read get_socket_pose_fast: (target: Actor, socket: SocketId) -> (number, number, number, number, number, number, number),
   read get_socket_transform: (target: Actor, socket: SocketId) -> (vector, vector),
   read jump_section: (target: Actor, handle: MontageHandle, section: string) -> SapphireError?,
   read pack_cmd: (buf: buffer, idx: number, target: Actor, op: number, param_or_slot: number, val: vector, aux: number?, blend_ticks: Ticks?) -> (),
   read play_combat_contact: (target: Actor, hit_zone: string, impulse: number) -> SapphireError?,
   read play_cue: (target: Actor, cue_key: string) -> SapphireError?,
   read play_emote: (target: Actor, emote_key: string) -> SapphireError?,
   read play_montage: (target: Actor, montage: MontageId, opts: MontageOpts?) -> MontageHandle?,
   read release_cloth_pin: (pin: ClothPinHandle) -> (),
   read release_fluid_strand: (strand: FluidStrandHandle) -> (),
   read scale_response_strength: (actor: Actor, region: string, scale: number, ramp_ticks: Ticks) -> (),
   read set_audio_to_facs: (target: Actor, enabled: boolean, gain: Norm01?, smoothing: Norm01?) -> SapphireError?,
   read set_bool: (target: Actor, param_id: AnimParamId, value: boolean) -> SapphireError?,
   read set_cadence: (target: Actor, mode: PoseCadence, keep_secondary_smooth: boolean?) -> SapphireError?,
   read set_cadence_rational: (target: Actor, rate_num: number, rate_den: number, fast_vel_mps: MetersPerSec?, keep_secondary_smooth: boolean?) -> SapphireError?,
   read set_camera_cheat: (target: Actor, cheat_preset: string, weight: Norm01, blend_ticks: Ticks?) -> SapphireError?,
   read set_chooser_tags: (target: Actor, tag_mask: BitMask64<ChooserTag>) -> SapphireError?,
   read set_cloth_pin: (target: Actor, pin_mask: number) -> SapphireError?,
   read set_cloth_pin_mask: (actor: Actor, pin_mask: BitMask64<ClothPinSlot>, ramp_ticks: Ticks?) -> (),
   read set_cloth_wind_override: (target: Actor, vel: vector) -> SapphireError?,
   read set_creature_ik_target: (creature: Actor, limb_idx: number, pos: vector, weight: Norm01?) -> SapphireError?,
   read set_expression: (target: Actor, preset: ExpressionId, weight: Norm01, half_life_s: Seconds?) -> SapphireError?,
   read set_face_blend: (target: Actor, shape_key: FaceTargetId, weight: Norm01, half_life_s: Seconds?) -> SapphireError?,
   read set_facial_weights_buf: (target: Actor, weights_buf: buffer, count: number) -> SapphireError?,
   read set_foot_lock: (target: Actor, enabled: boolean) -> SapphireError?,
   read set_gaze_target: (target: Actor, pos_or_actor: vector | Actor, weight: Norm01?) -> SapphireError?,
   read set_hand_gesture: (target: Actor, side: HandSide, preset: HandPresetId, weight: Norm01?) -> SapphireError?,
   read set_ik_target: (target: Actor, effector: EffectorId, pos: vector, opts: IkTargetOpts?) -> SapphireError?,
   read set_int: (target: Actor, param_id: AnimParamId, value: number) -> SapphireError?,
   read set_layer_weight: (target: Actor, layer: AnimLayerId, weight: Norm01, blend_ticks: Ticks?) -> SapphireError?,
   read set_motion_db: (target: Actor, db_key: string) -> SapphireError?,
   read set_motion_style: (target: Actor, style_id: MotionStyleId, blend_ticks: Ticks?) -> SapphireError?,
   read set_param: (target: Actor, param_id: AnimParamId, value: number) -> SapphireError?,
   read set_physics_profile: (target: Actor, profile: PhysicsAnimProfileId, body_mask: BitMask64<HumanBoneId>?, blend_ticks: Ticks?) -> SapphireError?,
   read set_play_rate: (target: Actor, handle: MontageHandle, rate: number) -> SapphireError?,
   read set_response_level: (actor: Actor, level: ResponseLevel) -> (),
   read set_rig_param: (target: Actor, param_id: number, value: number) -> SapphireError?,
   read set_scene_intensity: (sequence: StageSequence, value: Norm01) -> SapphireError?,
   read set_scene_tempo: (sequence: StageSequence, scale: number) -> SapphireError?,
   read set_slime_impulse: (slime: Actor, impulse: vector, squash_bias: Norm01?) -> SapphireError?,
   read set_trajectory_hint: (target: Actor, vel: vector, facing_rad: Radians) -> SapphireError?,
   read set_warp_target: (target: Actor, warp_name: string, pos: vector, yaw_rad: Radians?) -> SapphireError?,
   read set_wing_state: (creature: Actor, flap_phase: Norm01, tuck: Norm01, bank_rad: Radians) -> SapphireError?,
   read spawn_fluid_drip: (actor: Actor, anchor: string, style_key: string, volume_ml: number) -> (),
   read spawn_fluid_strand: (a: Actor, anchor_a: string, b: Actor, anchor_b: string, style_key: string) -> (),
   read start_scene: (sequence: StageSequence, binding: SceneBinding) -> SapphireError?,
   read state_info: (target: Actor) -> AnimStateView,
   read stop_montage: (target: Actor, handle: MontageHandle, blend_out_ticks: Ticks?) -> SapphireError?,
   read stop_scene: (sequence: StageSequence) -> SapphireError?,
   read trigger: (target: Actor, trigger_id: AnimTriggerId) -> SapphireError?,
   read trigger_getup_match: (target: Actor, blend_ticks: Ticks?) -> SapphireError?,
   read trigger_ragdoll: (target: Actor, impulse: vector, body_mask: BitMask64<HumanBoneId>?, recovery_ticks: Ticks?) -> SapphireError?,
   read trigger_smear: (target: Actor, limb_mask: BitMask64<HumanBoneId>, strength: Norm01, duration_ticks: Ticks) -> SapphireError?,
   read try_attach_cloth_pin: (actor: Actor, bone: HumanBoneId, anchor_pos: vector, stiffness: Norm01?) -> (ClothPinHandle?, SapphireError?),
   read try_spawn_fluid_strand: (a: Actor, anchor_a: string, b: Actor, anchor_b: string, style_key: string) -> (FluidStrandHandle?, SapphireError?),
  },
  read audio: {
   read AUDIO_CMD_STRIDE: number,
   read AUDIO_RTPC_STRIDE: number,
   read AUD_OP_POST: number,
   read AUD_OP_STOP: number,
   read AUD_OP_POS_VEL: number,
   read AUD_OP_BUS_GAIN: number,
   read AUD_OP_STEM_GAIN: number,
   read AUD_OP_DUCK: number,
   read AUD_OP_PORTAL_OCCL: number,
   read AUD_OP_PATCH_PARAM: number,
   read AUD_OP_QUANT_CUE: number,
   read AUD_OP_FOLEY_TRIGGER: number,
   read attach_emitter: (handle: AudioHandle, entity: Entity | Actor, socket: SocketId?) -> SapphireError?,
   read batch_post: (cmd_buf: buffer, count: number) -> SapphireError?,
   read beat_info: () -> BeatInfoView,
   read beat_info_fast: () -> (number, number, number, number, number, number),
   read duck_bus: (bus_key: string, db: number, hold_sec: number) -> (),
   read mixer_stats_fast: () -> (number, number, number, number, number),
   read music_cue: (cue_key: string, intensity: number?) -> (),
   read pack_cmd: (buf: buffer, idx: number, op: number, id_or_bus: number, target: (Entity | Actor | AudioHandle | SoundPatchHandle)?, pos: vector?, param: number?, flags: number?) -> (),
   read pack_rtpc: (buf: buffer, idx: number, rtpc_id: number, target_id: number, value: number, slew_ms: Milliseconds?) -> (),
   read pop_mix: (snapshot_key: string, fade_sec: number?) -> (),
   read post_event: (event_key: string, pos: vector?) -> number,
   read post_event_handle: (event_key: string, pos: vector?) -> AudioHandle?,
   read push_mix: (snapshot_key: string, fade_sec: number?) -> (),
   read quantize_cue: (cue_key: string, grid: MusicQuantizeGrid, fade_s: Seconds?) -> SapphireError?,
   read set_bus_gain: (bus: string, gain: Norm01, fade_s: Seconds) -> SapphireError?,
   read set_drc_profile: (profile: DrcProfile) -> (),
   read set_listener_hrtf: (enabled: boolean) -> (),
   read set_music_stem: (stem: string, gain: Norm01, fade_s: Seconds) -> SapphireError?,
   read set_portal_occlusion: (portal: PortalHandle, aperture: Norm01, lpf_hz: Hertz) -> (),
   read set_rtpc: (rtpc_key: string, value: number) -> (),
   read set_sound_patch_param: (handle: SoundPatchHandle, param_id: number, value: number) -> SapphireError?,
   read set_state: (group: string, state: string) -> (),
   read set_switch: (group: string, state: string, target: Entity?) -> (),
   read spawn_sound_patch: (patch_key: string, pos: vector?) -> SoundPatchHandle?,
   read state: (group: string, state: string) -> (),
   read stop_event: (playing_id: number, fade_ms: number?) -> (),
   read stop_voice: (handle: AudioHandle | SoundPatchHandle, fade_s: Seconds?) -> (),
   read submit_batch: (buf: buffer, count: number) -> SapphireError?,
   read submit_rtpc_batch: (buf: buffer, count: number) -> SapphireError?,
   read switch: (group: string, state: string, target: Entity?) -> (),
  },
  read camera: {
   read add_trauma: (amount: Norm01) -> (),
   read blend_spline: (spline_key: string, duration_sec: Seconds) -> SapphireError?,
   read clear_takeover: (blend_sec: Seconds?) -> (),
   read cycle_lock_target: (dir: number) -> SapphireError?,
   read lock_sub_zone: (zone_id: number) -> SapphireError?,
   read notify_cut: () -> (),
   read screen_to_ray: (uv_x: Norm01, uv_y: Norm01) -> (vector, vector),
   read set_dof: (focus_dist: Meters, aperture: FStop) -> (),
   read set_focus_target: (target: Actor | Entity | vector, track_speed: number?) -> SapphireError?,
   read set_fov_kick: (delta_deg: Degrees, duration_sec: Seconds) -> (),
   read set_handheld: (amplitude_m: Meters, freq_hz: number, roll_deg: Degrees?) -> (),
   read set_letterbox: (ratio: number, blend_sec: Seconds?) -> (),
   read set_lock_on: (target: Actor?) -> SapphireError?,
   read set_perspective: (mode: PerspectiveMode, hide_mask: BitMask64<Entity>?) -> SapphireError?,
   read set_physical_lens: (focal_length_mm: Millimeters, f_stop: FStop, sensor_width_mm: Millimeters?, focus_dist_m: Meters?) -> (),
   read set_preset: (preset_key: string, blend_sec: Seconds?) -> SapphireError?,
   read set_spring_arm: (dist_m: Meters, offset: vector, probe_radius_m: Meters) -> SapphireError?,
   read world_to_screen: (pos: vector) -> (number, number, boolean),
   read y_cutaway: (height_m: Meters?) -> (),
  },
  read cinema: {
   read CINEMA_TRACK_CMD_STRIDE: number,
   read bind_cast_role: (sequence: StageSequence, role_key: string, actor: Actor) -> SapphireError?,
   read play: (sequence: StageSequence) -> SapphireError?,
   read request_skip_vote: () -> SapphireError?,
   read seek: (sequence: StageSequence, time: number | RationalTime) -> SapphireError?,
   read seek_rational: (sequence: StageSequence, frame: string, rate_num: number, rate_den: number) -> SapphireError?,
   read seek_rational_i64: (sequence: StageSequence, frame_lo: number, frame_hi: number, rate_num: number, rate_den: number) -> SapphireError?,
   read set_aov_hook: (seam: AovHookSeam, hook_key: string?) -> SapphireError?,
   read set_aspect_preset: (aspect: CinemaAspect, blend_sec: Seconds?) -> (),
   read set_camera_grammar_shot: (shot: CinemaGrammarShot, target: Actor | vector, secondary: (Actor | vector)?, duration_sec: Seconds?) -> SapphireError?,
   read set_paused: (sequence: StageSequence, paused: boolean) -> SapphireError?,
   read set_playback_rate: (sequence: StageSequence, rate: number) -> SapphireError?,
   read set_shutter_angle: (angle_deg: Degrees, taps: number?) -> SapphireError?,
   read shot_info_fast: (sequence: StageSequence) -> (boolean, number, number, number, number, number, number),
   read stop: (sequence: StageSequence | CinemaTrackHandle, blend_out_sec: Seconds?) -> SapphireError?,
   read submit_track_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read trigger_cutin: (preset_key: string, caster: Actor, target: Actor?, duration_sec: Seconds?) -> (CinemaTrackHandle?, SapphireError?),
  },
  read debug: {
   read DEBUG_TRACE_STRIDE: number,
   read causal_mark_event: (tag_id: number, subject: Entity | Actor | FactId, val_i32: number) -> (),
   read causal_trace_buf: (subject: Entity | Actor | FactId, max_hops: number, out_buf: buffer) -> number,
   read digest_diff_fast: (tick_lo: Ticks, tick_hi: Ticks) -> (boolean, Ticks, number, number),
   read draw_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read draw_box: (center: vector, half_extents: vector, color: (ColorRgba32 | string)?) -> (),
   read draw_capsule: (center: vector, radius: Meters, height: Meters, color: (ColorRgba32 | string)?) -> (),
   read draw_frustum: (origin: vector, forward: vector, up: vector, fov_deg: Degrees, aspect: number, near_m: Meters, far_m: Meters, color: (ColorRgba32 | string)?) -> (),
   read draw_line: (a: vector, b: vector, color: (ColorRgba32 | string)?) -> (),
   read draw_living_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read draw_nav_path: (points: { vector }, color: (ColorRgba32 | string)?) -> (),
   read draw_physics_body: (entity: Entity | Actor, color: ColorRgba32?) -> (),
   read draw_polyline_buf: (pts_buf: buffer, count: number, color: ColorRgba32?) -> (),
   read draw_ray: (origin: vector, dir: vector, length: Meters, color: (ColorRgba32 | string)?) -> (),
   read draw_sphere: (center: vector, radius: Meters, color: (ColorRgba32 | string)?) -> (),
   read draw_text: (pos: vector, text: string, color: (ColorRgba32 | string)?) -> (),
   read draw_text_id: (screen_pos: vector, fmt_id: number, a0: number?, a1: number?) -> (),
   read flight_crumb_id: (crumb_id: number, a0: number?, a1: number?) -> (),
   read log: (channel: string, msg: string) -> (),
   read mcp_emit_event: (topic_id: number, code: number, payload_buf: buffer?, len: number?) -> (),
   read mcp_query_ccs_buf: (domain_mask: number, out_buf: buffer, max_bytes: number) -> number,
   read mcp_speculative_diff: (patch_buf: buffer, patch_count: number, ticks: Ticks, out_diff_buf: buffer) -> (number, SapphireError?),
   read pack_trace_cmd: (buf: buffer, idx: number, op: number, id_or_fmt: number, pos: vector, a0: number?, a1: number?, color: ColorRgba32?) -> (),
   read request_srepro_capture: (reason_tag: string) -> SapphireError?,
   read set_living_world_overlay: (flags: BitMask64<LivingDebugFlag>) -> (),
   read set_physics_overlay: (flags: BitMask64<PhysicsDebugFlag>) -> (),
   read submit_trace_batch: (buf: buffer, count: number) -> SapphireError?,
  },
  read decal: {
   read clear_tag: (tag: string) -> (),
   read remove: (handle: DecalHandle) -> (),
   read set_emissive: (handle: DecalHandle, rgb: vector, strength: number) -> SapphireError?,
   read set_fade: (handle: DecalHandle, fade_sec: Seconds) -> SapphireError?,
   read set_opacity: (handle: DecalHandle, opacity: Norm01) -> SapphireError?,
   read spawn: (decal_key: string, pos: vector, rot: Quat, half_extents: vector, opts: DecalOpts?) -> DecalHandle,
   read spawn_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read stats: () -> DecalPoolStatsView,
   read stats_fast: () -> (number, number, number),
   read try_spawn: (decal_key: string, pos: vector, rot: Quat, half_extents: vector, opts: DecalOpts?) -> (DecalHandle?, SapphireError?),
  },
  read foley: {
   read bind_receipt: (key: string, desc: FoleyBindDesc) -> (),
   read contact_at_fast: (receipts: ReceiptBatch, control_index: number, ordinal: number) -> (string?, string?, string?, NewtonSeconds),
   read contact_count_fast: (receipts: ReceiptBatch, control_index: number) -> number,
   read contacts: (receipts: ReceiptBatch, control_index: number?) -> FoleyContactView64,
   read submit_batch: (buf: buffer, count: number) -> SapphireError?,
   read surface_material: (pos: vector) -> string,
   read trigger_foley: (cue_key: string, pos: vector, intensity: number?) -> (),
  },
  read input: {
   read action_glyph: (key: string) -> (string?, string),
   read active_device: () -> InputDeviceFamily,
   read bind_action: (key: string, route: ActionRouteSpec) -> (),
   read lean_q8: () -> number?,
   read play_haptic: (key: string) -> SapphireError?,
   read play_haptic_curve: (slot: PlayerSlotId, curve_buf: buffer) -> SapphireError?,
   read play_local_haptic_curve: (curve_buf: buffer) -> SapphireError?,
   read pop_context: (ctx: string) -> SapphireError?,
   read push_context: (ctx: string, priority: number) -> SapphireError?,
   read send_coop_action: (key: string, variant: string) -> SapphireError?,
   read set_local_trigger_effect: (side: HapticSide, mode: TriggerEffectMode, start_pos: Norm01, force: Norm01) -> SapphireError?,
   read set_trigger_effect: (slot: PlayerSlotId, side: HapticSide, mode: TriggerEffectMode, start_pos: Norm01, force: Norm01) -> SapphireError?,
   read submit_intent: (key: string) -> SapphireError?,
  },
  read jobs: {
   read STAGE_CMD_STRIDE: number,
   read STG_MESH_INSTANCE: number,
   read STG_MESH_VIS_LOD: number,
   read STG_VFX_SPAWN_PARTICLE: number,
   read STG_VFX_PARAM_SET: number,
   read STG_DECAL_SPAWN: number,
   read STG_LIGHT_UPDATE: number,
   read STG_MAT_PARAM: number,
   read STG_DEBUG_PRIM: number,
   read at: <T>(table: StageSoaTableView<T>, row: number) -> T?,
   read define: <T, U>(name: string, opts: StageJobOpts, kernel: StageKernelFn<T, U>) -> KernelHandle64,
   read despawn_row: <T>(table: StageSoaTableView<T>, instance_id: number) -> SapphireError?,
   read dispatch: <T, U>(kernel: KernelHandle64, uniforms: U, tables: StageSoaBinding<T>, out_buf: buffer?) -> SapphireError?,
   read enqueue: <T, U>(kernel: KernelHandle64, uniforms: U, tables: StageSoaBinding<T>, out_buf: buffer?) -> SapphireError?,
   read fuel_remaining: () -> number,
   read get_f32: (ref: StructRef64, field_id: number) -> number,
   read len: <T>(table: StageSoaTableView<T>) -> number,
   read pack_stage_cmd: (buf: buffer, index: number, op: number, target_id: number, pos: vector, aux0: number?, aux1: number?, flags: number?) -> (),
   read set_f32: (ref: StructRef64, field_id: number, value: number) -> SapphireError?,
   read spawn_row: <T>(table: StageSoaTableView<T>, instance_id: number) -> SapphireError?,
   read stats: () -> StageJobStatsView,
   read submit_cmds: (cmd_buf: buffer, count: number) -> SapphireError?,
   read table: <T>(name: string) -> StageSoaTableView<T>,
  },
  read light: {
   read HERO_LIGHT_RIG_STRIDE: number,
   read bind_preset: (preset_key: string, blend_sec: Seconds?) -> SapphireError?,
   read clear_hero_rig: (target: Actor) -> (),
   read cluster_stats: () -> LightClusterStatsView,
   read cluster_stats_fast: () -> (number, number, number, number, number),
   read invalidate_probes: (center: vector?, radius_m: Meters?) -> (),
   read pack_hero_rig: (buf: buffer, idx: number, key_dir: vector, key_color: vector, key_intensity: number, rim_color: vector, rim_intensity: Norm01, catchlight: boolean, flags: number?) -> (),
   read release_wind_volume: (handle: WindVolumeHandle) -> (),
   read remove_light: (handle: LightHandle) -> (),
   read set_clouds: (spec: CloudSpec) -> SapphireError?,
   read set_fog: (spec: FogSpec) -> SapphireError?,
   read set_hero_rig: (target: Actor, rig: HeroLightRigSpec) -> SapphireError?,
   read set_ibl_tint: (sky_tint: vector, ground_bounce: vector, intensity: number) -> (),
   read set_light_color_temp: (handle: LightHandle, temp_k: Kelvin, intensity: number) -> SapphireError?,
   read set_moon: (dir: vector, color_rgb: vector, lux_scale: number, phase: Norm01?) -> (),
   read set_ocean_state: (sea_state: number, swell_dir: vector, swell_amp_m: Meters, chop: Norm01, foam_bias: Norm01?) -> (),
   read set_sky_atmo: (spec: AtmoSkySpec) -> SapphireError?,
   read set_sun: (dir: vector, color_rgb: vector, lux_scale: number, angular_deg: Degrees?) -> (),
   read set_underwater_optics: (absorption_rgb: vector, caustic_strength: Norm01, shaft_strength: Norm01, wet_lens_sec: Seconds?) -> (),
   read set_water_optics: (spec: WaterOpticsSpec) -> SapphireError?,
   read spawn_area: (pos: vector, rot: Quat, color_rgb: vector, intensity: number, width_m: Meters, height_m: Meters, range_m: Meters) -> LightHandle,
   read spawn_point: (pos: vector, color_rgb: vector, intensity: number, radius_m: Meters, shadow: boolean?) -> LightHandle,
   read spawn_spot: (pos: vector, dir: vector, color_rgb: vector, intensity: number, range_m: Meters, inner_deg: Degrees, outer_deg: Degrees, shadow: boolean?) -> LightHandle,
   read spawn_wind_volume: (pos: vector, radius_m: Meters, vel_or_axis: vector, vortex_strength: number?) -> (WindVolumeHandle?, SapphireError?),
   read submit_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read submit_hero_rigs_batch: (actors_buf: buffer, rigs_buf: buffer, count: number) -> SapphireError?,
   read try_spawn_point: (pos: vector, color_rgb: vector, intensity: number, radius_m: Meters, shadow: boolean?) -> (LightHandle?, SapphireError?),
   read try_spawn_spot: (pos: vector, dir: vector, color_rgb: vector, intensity: number, range_m: Meters, inner_deg: Degrees, outer_deg: Degrees, shadow: boolean?) -> (LightHandle?, SapphireError?),
   read update_light: (handle: LightHandle, pos: vector, color_rgb: vector, intensity: number, radius_m: Meters?) -> SapphireError?,
  },
  read loc: {
   read LOC_FORMAT_REQ_STRIDE: number,
   read active_chain_fast: () -> (number, number, number),
   read format: (key: string, args: LocArgs?) -> string,
   read format_args: (loc_id: string, a0: LocScalar?, a1: LocScalar?, a2: LocScalar?, a3: LocScalar?) -> string,
   read format_batch_buf: (reqs_buf: buffer, count: number, out_text_buf: buffer) -> number,
   read format_currency_q16_buf: (amount_q16: CurrencyQ16, currency_key: string, out_buf: buffer, offset: number, cap: number) -> number,
   read format_duration: (seconds: number) -> string,
   read format_id_buf: (loc_id: LocId, out_buf: buffer, offset: number, cap: number, a0: number?, a1: number?, a2: number?, a3: number?) -> number,
   read format_number: (value: number, style: NumberFormatStyle?) -> string,
   read has_key: (key: string) -> boolean,
   read locale: () -> string,
   read plural_category: (value: number) -> "zero" | "one" | "two" | "few" | "many" | "other",
   read request_locale_swap: (bcp47: string) -> SapphireError?,
   read resolve_id: (key: string) -> LocId,
   read swap_status_fast: () -> (boolean, number, number),
   read text_direction: () -> "ltr" | "rtl",
   read writing_mode: () -> TextWritingMode,
  },
  read map: {
   read MAP_PIN_STRIDE: number,
   read add_pin: (pin_key: string, pos: vector, icon: string) -> (),
   read is_revealed: (pos: vector) -> boolean,
   read remove_pin: (pin_key: string) -> (),
   read screen_to_world: (screen_pos: vector) -> vector?,
   read set_guiding_current: (target: vector?) -> (),
   read set_territory_overlay: (colors_buf: buffer, district_count: number) -> (),
   read set_zoom: (level: number) -> (),
   read submit_pins_batch: (pins_buf: buffer, count: number) -> SapphireError?,
   read world_to_screen: (pos: vector) -> vector,
  },
  read material: {
   read bind_receipt: (key: string, desc: MaterialBindDesc) -> (),
   read clear_texture_override: (inst: MaterialInstHandle, slot: number) -> SapphireError?,
   read create_instance: (base_material_key: string) -> MaterialInstHandle,
   read drive_character: (target: Actor, drive_key: string, value: number) -> SapphireError?,
   read pack_param_cmd: (buf: buffer, idx: number, target: Entity | Actor | MaterialInstHandle, slot: number, param_id: number, val: number, flags: number?) -> (),
   read release_instance: (inst: MaterialInstHandle) -> (),
   read set_anisotropy: (target: Entity | Actor | MaterialInstHandle, slot: number, strength: Norm01, rotation_rad: Radians) -> SapphireError?,
   read set_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read set_cel_rim: (target: Entity | Actor | MaterialInstHandle, slot: number, cel_step: Norm01, rim_intensity: number, rim_tint: vector) -> SapphireError?,
   read set_clearcoat: (target: Entity | Actor | MaterialInstHandle, slot: number, factor: Norm01, roughness: Norm01) -> SapphireError?,
   read set_color: (target: Entity | Actor | MaterialInstHandle, param: string, r: Norm01, g: Norm01, b: Norm01, a: Norm01?) -> SapphireError?,
   read set_color_id: (entity: Entity | Actor | MaterialInstHandle, slot: number, param_id: number, rgb: vector, alpha: Norm01) -> SapphireError?,
   read set_dissolve: (target: Entity | Actor | MaterialInstHandle, amount: Norm01) -> (),
   read set_emissive: (target: Entity | Actor | MaterialInstHandle, slot: number, rgb: vector, strength: number) -> SapphireError?,
   read set_float: (target: Entity | Actor | MaterialInstHandle, param: string, value: number) -> (),
   read set_hair_marschner: (target: Entity | Actor | MaterialInstHandle, slot: number, shift: number, primary_rough: Norm01, secondary_tint: vector) -> SapphireError?,
   read set_pbr: (target: Entity | Actor | MaterialInstHandle, slot: number, base_rgb: vector, metallic: Norm01, roughness: Norm01) -> SapphireError?,
   read set_scalar: (entity: Entity | Actor | MaterialInstHandle, slot: number, param_id: number, val: number) -> SapphireError?,
   read set_scar: (target: Actor, slot: number, uv: vector, intensity: number) -> SapphireError?,
   read set_sss: (target: Entity | Actor | MaterialInstHandle, slot: number, wrap: Norm01, tint_rgb: vector) -> SapphireError?,
   read set_texture_override: (inst: MaterialInstHandle, slot: number, tex_handle: DynamicTexHandle) -> SapphireError?,
   read set_transmission: (target: Entity | Actor | MaterialInstHandle, slot: number, factor: Norm01, ior: number, thickness_m: Meters?) -> SapphireError?,
   read set_wetness: (target: Entity | Actor | MaterialInstHandle, wetness: Norm01) -> (),
   read try_create_instance: (base_material_key: string) -> (MaterialInstHandle?, SapphireError?),
  },
  read mesh: {
   read CORE_VERTEX_ML16_STRIDE: number,
   read DYN_MESH_UPLOAD_STRIDE: number,
   read CROWD_INSTANCE_STRIDE: number,
   read SWARM_INSTANCE_STRIDE: number,
   read clear_material_override: (target: Entity | Actor, slot: number?) -> SapphireError?,
   read create_dynamic_mesh: (max_verts: number, max_indices: number, material_key: string?) -> (DynamicMeshHandle?, SapphireError?),
   read create_instance_batch: (mesh_key: string, max_instances: number, material_key: string?) -> MeshBatchHandle,
   read dynamic_mesh_stats_fast: () -> (number, number, number, number),
   read extrude_spline_mesh: (handle: DynamicMeshHandle, pts_buf: buffer, count: number, radius_m: Meters, segments: number) -> SapphireError?,
   read pack_crowd_instance: (buf: buffer, idx: number, pos: vector, yaw_rad: Radians, scale: number, clip_id: number, phase: Norm01, tint: ColorRgba32, flags: number?) -> (),
   read pack_vertex_ml16: (buf: buffer, idx: number, pos: vector, oct_nrm: number, uv_u32: number, rgba32: ColorRgba32) -> (),
   read release_dynamic_mesh: (handle: DynamicMeshHandle) -> SapphireError?,
   read release_instance_batch: (batch: MeshBatchHandle) -> (),
   read set_impostor_crowd_buf: (archetype_key: string, crowd_buf: buffer, count: number) -> SapphireError?,
   read set_lod_bias: (target: Entity | Actor, lod_bias: number) -> SapphireError?,
   read set_material_override: (target: Entity | Actor, slot: number, inst: MaterialInstHandle) -> SapphireError?,
   read set_outline_override: (target: Entity | Actor, width_scale: number, color_rgb: vector?) -> SapphireError?,
   read set_render_layers: (target: Entity | Actor, layer_mask: BitMask64<RenderLayer>) -> SapphireError?,
   read set_visibility: (target: Entity | Actor, visible: boolean) -> SapphireError?,
   read submit_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read submit_dynamic_uploads_batch: (cmd_buf: buffer, vtx_buf: buffer, idx_buf: buffer, count: number) -> SapphireError?,
   read submit_instances_buf: (mesh_key: string, xform_buf: buffer, count: number, meta_buf: buffer?) -> SapphireError?,
   read submit_swarm_buf: (archetype_key: string, swarm_buf: buffer, count: number) -> SapphireError?,
   read try_create_instance_batch: (mesh_key: string, max_instances: number, material_key: string?) -> (MeshBatchHandle?, SapphireError?),
   read update_instance_batch: (batch: MeshBatchHandle, xform_buf: buffer, count: number, offset: number?) -> SapphireError?,
   read upload_dynamic_mesh: (handle: DynamicMeshHandle, vtx_buf: buffer, vtx_count: number, idx_buf: buffer, idx_count: number, bounds_min: vector, bounds_max: vector) -> SapphireError?,
  },
  read narrative: {
   read listen_in: (target: Actor, enabled: boolean) -> (),
   read query_rag_preview: (query_key: string, out_buf: buffer, max_rows: number) -> number,
   read request_line_skip: () -> SapphireError?,
   read set_camera_override: (rig_key: string, blend_sec: number?) -> SapphireError?,
   read show_dice_roll_ui: (roll: SkillRollView) -> (),
  },
  read photo: {
   read capture: (format: PhotoFormat?) -> SapphireError?,
   read enter: () -> SapphireError?,
   read exit: () -> SapphireError?,
   read is_active: () -> boolean,
   read is_paused: () -> boolean,
   read micro_step_cloth: (steps: number) -> SapphireError?,
   read set_hero_light: (dir: vector, intensity: number) -> SapphireError?,
   read set_manga_layout: (layout_key: string) -> SapphireError?,
   read set_pose: (target: Actor, pose_key: string) -> SapphireError?,
   read speech_bubble: (text: string, pos: vector) -> SapphireError?,
  },
  read platform: {
   read accessibility_flags: () -> number,
   read action_device_family: () -> InputDeviceFamily,
   read battery_saver: () -> boolean,
   read delivery_pack_status: (pack_key: string) -> (PackDeliveryState, Bps),
   read display_metrics_fast: () -> (Pixels, Pixels, Hertz, Nits, boolean, number),
   read display_refresh_hz: () -> number,
   read request_pack_download: (pack_key: string) -> SapphireError?,
   read safe_area_insets: () -> SafeAreaInsets,
   read safe_area_insets_fast: () -> (Pixels, Pixels, Pixels, Pixels),
   read thermal_tier: () -> number,
  },
  read post: {
   read bind_profile: (profile_key: string, blend_sec: Seconds?) -> SapphireError?,
   read drr_stats_fast: () -> (Norm01, UpscalerMode, number, number, boolean),
   read reset_upscaler_history: () -> (),
   read set_bloom: (spec: BloomSpec) -> (),
   read set_bokeh_dof: (spec: BokehDofSpec) -> SapphireError?,
   read set_color_grade: (lift: vector, gamma: vector, gain: vector, temp_shift: number?, tint_shift: number?) -> (),
   read set_exposure: (spec: ExposureSpec) -> (),
   read set_hdr_output: (paper_white_nits: Nits, ui_nits: Nits?) -> SapphireError?,
   read set_light_shafts: (intensity: Norm01, decay: Norm01, tint_rgb: vector?) -> (),
   read set_lut: (lut_key: string, weight: Norm01) -> SapphireError?,
   read set_motion_blur: (shutter_angle_deg: Degrees, max_velocity_px: number?) -> (),
   read set_screen_tone: (strength: Norm01, shadow_split: Norm01, scale: number?) -> (),
   read set_speedlines: (intensity: Norm01, anchor_uv_x: Norm01, anchor_uv_y: Norm01, clear_radius: Norm01?) -> (),
   read set_strobe_guard: (strict_reduced_flashes: boolean) -> (),
   read set_tonemap: (mode: Tonemapper, contrast: number?, saturation: number?) -> (),
   read set_upscaler: (mode: UpscalerMode, render_scale: Norm01?, sharpness: Norm01?) -> SapphireError?,
   read set_vignette_grain: (vignette_intensity: Norm01, vignette_smooth: Norm01, film_grain: Norm01) -> (),
   read strobe_budget: () -> StrobeBudgetView,
   read strobe_budget_fast: () -> (number, number, boolean, number),
   read submit_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read trigger_impact_frame: (kind: ImpactFrameKind, duration_frames: number, ink_rgb: vector?, paper_rgb: vector?) -> SapphireError?,
  },
  read profiler: {
   read assert_zero_allocs: () -> (),
   read audio_ui_stats_fast: () -> (number, number, number, number),
   read begin_zone: (label: string) -> (),
   read counter: (name: string, value: number) -> (),
   read counter_id: (counter_id: number, value: number) -> (),
   read end_zone: (label: string) -> (),
   read frame_budget: () -> FrameBudgetView,
   read frame_budget_fast: () -> (number, number, number, number),
   read gpu_pass_begin: (label_id: number) -> (),
   read gpu_pass_end: (label_id: number) -> (),
   read gpu_pass_stats: (pass_name: string?) -> GpuPassStatsView,
   read job_fuel_stats_fast: () -> (number, number, number, number),
   read memory_stats: () -> MemoryStatsView,
   read pso_stats: () -> PsoStatsView,
   read render_graph_stats: () -> RenderGraphStatsView,
   read render_graph_stats_fast: () -> (number, number, number, number, number),
   read scope_begin: (scope_id: number) -> (),
   read scope_end: (scope_id: number) -> (),
   read vm_stats: () -> VmStatsView,
   read vm_stats_fast: () -> (number, number, number, number),
   read vram_stats: () -> VramStatsView,
   read worldsim_stats_fast: () -> (number, Bps, number, number, number),
  },
  read render: {
   read DYN_TEX_UPLOAD_STRIDE: number,
   read CUSTOM_DISPATCH_STRIDE: number,
   read INTERACT_SPLAT_STRIDE: number,
   read active_tier: () -> RenderTier,
   read capabilities: () -> RenderCapsView,
   read caps_fast: () -> (RenderTier, number, number, number, BitMask64<RenderCapFlag>),
   read create_batch_buf: (max_cmds: number) -> buffer,
   read create_dynamic_texture: (w: number, h: number, format: DynamicTexFormat) -> (DynamicTexHandle?, SapphireError?),
   read dispatch_compute: (kernel_key: string, gx: number, gy: number, gz: number, bind_buf: buffer, param_buf: buffer) -> SapphireError?,
   read generate_texture_mips: (tex: DynamicTexHandle) -> SapphireError?,
   read invalidate_gi: (region_center: vector?, radius_m: Meters?) -> (),
   read invalidate_vsm_static: (bounds_center: vector, radius_m: Meters) -> (),
   read pack_handle: (buf: buffer, byte_offset: number, handle: Handle64) -> (),
   read pack_interact_splat: (buf: buffer, idx: number, pos: vector, radius_m: Meters, dir_xz: vector, strength: Norm01, depth_m: Meters, channel_flags: number) -> (),
   read procgen_gpu_stats_fast: () -> (number, number, number, number, number, number),
   read release_dynamic_texture: (tex: DynamicTexHandle) -> SapphireError?,
   read set_debug_view: (mode: DebugViewMode) -> SapphireError?,
   read set_foliage_params: (lod_bias: number, wind_bend_scale: number, grass_density_scale: Norm01?) -> (),
   read set_gi_params: (spec: GiParamsSpec) -> SapphireError?,
   read set_hero_light: (target: Actor, dir: vector, intensity: number) -> (),
   read set_ink_params: (width: number, threshold: number) -> (),
   read set_kuwahara: (enabled: boolean, radius: number?) -> SapphireError?,
   read set_kuwahara_v2: (enabled: boolean, radius: number, anisotropy: Norm01, sharpness: number, mask_flags: number?) -> SapphireError?,
   read set_lut_blend: (lut_key: string, weight: Norm01) -> (),
   read set_meshlet_lod_bias: (sse_error_px: number, lod_bias: number?) -> (),
   read set_shadow_params: (spec: ShadowParamsSpec) -> SapphireError?,
   read set_snow_params: (depth_scale: number, melt_rate: number, persist_sec: Seconds?) -> (),
   read set_style_preset: (preset_key: string) -> SapphireError?,
   read set_terrain_lod_bias: (lod_bias: number, snow_depth_scale: number?) -> (),
   read set_weather_fx: (weather_key: string, intensity: Norm01) -> (),
   read set_workflow_defaults: (workflow: RenderWorkflow) -> SapphireError?,
   read submit_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read submit_custom_pass: (pass_key: string, mesh_handle: DynamicMeshHandle, bind_buf: buffer, param_buf: buffer) -> SapphireError?,
   read submit_interact_splats_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read submit_texture_uploads_batch: (cmd_buf: buffer, px_buf: buffer, count: number) -> SapphireError?,
   read upload_texture_rect: (tex: DynamicTexHandle, x: number, y: number, w: number, h: number, px_buf: buffer) -> SapphireError?,
  },
  read sim_read: {
   read WFC_CELL_STRIDE: number,
   read calendar_fast: () -> (number, number, number, number, number, Ticks),
   read citizen_card_fast: (citizen: CitizenId) -> (number, number, number, SimDays, number),
   read coop_net_telemetry_fast: () -> (Milliseconds, Milliseconds, Bps, number, Ticks, number),
   read interior_state_fast: () -> (boolean, number, ShelterClass),
   read local_player: () -> Actor?,
   read local_slot: () -> PlayerSlotId?,
   read mandate_info: (mandate: MandateSlot) -> MandateInfoView?,
   read market_ticker_buf: (district: DistrictId, out_buf: buffer, max_rows: number) -> number,
   read pending_mandate_for_slot: (receipts: ReceiptBatch | StageTickReceipts, slot: PlayerSlotId) -> MandateSlot?,
   read physics_stats: () -> PhysicsWorldStatsView,
   read physics_stats_fast: () -> (number, number, number, number, number),
   read polity_summary_buf: (out_buf: buffer, max_rows: number) -> number,
   read swim_state_fast: (actor: Actor) -> (number, number, Norm01, vector),
   read weather_env_fast: () -> (WeatherPreset, Norm01, vector, ShelterClass),
   read wfc_result_buf: (session: WfcSessionHandle, out_buf: buffer, max_cells: number) -> number,
   read worldsim_stats_fast: () -> (number, number, number, number, number, number),
  },
  read studio: {
   read STUDIO_PATCH_STRIDE: number,
   read abort_tx: (tx: StudioTxHandle) -> (),
   read begin_tx: (label_key: string) -> StudioTxHandle?,
   read commit_tx: (tx: StudioTxHandle) -> SapphireError?,
   read hot_reload_stats_fast: () -> (number, number, number, number),
   read mcp_invoke_tool: (tool_key: string, args_buf: buffer, len: number, out_buf: buffer) -> (number, SapphireError?),
   read ofpa_cell_lock_fast: (cell_x: number, cell_z: number) -> (boolean, number, number),
   read pack_field_patch: (buf: buffer, idx: number, node_lo: number, node_hi: number, field_hash: number, patch_op: number, v0: number, v1: number?, v2: number?, v3: number?) -> (),
   read pie_state_fast: () -> (boolean, boolean, number),
   read selection_buf: (out_ids_buf: buffer, max_count: number) -> number,
   read set_lookdev_mode: (mode: LookDevMode, ev_offset: Ev100?) -> (),
   read set_studio_overlay: (flags: BitMask64<StudioOverlayFlag>) -> (),
   read submit_field_patch_batch: (tx: StudioTxHandle, buf: buffer, count: number) -> SapphireError?,
   read trigger_gpu_capture: (label_key: string) -> SapphireError?,
  },
  read ui: {
   read UI_PATCH_STRIDE: number,
   read UI_SPRING_STRIDE: number,
   read UI_OP_RECT: number,
   read UI_OP_OPACITY: number,
   read UI_OP_SCALE: number,
   read UI_OP_ROT: number,
   read UI_OP_TEXT_ID: number,
   read UI_OP_COLOR: number,
   read UI_OP_VISIBLE: number,
   read UI_OP_ANCHOR_PILL: number,
   read bind_consent_prompt: (kind: string) -> (),
   read bind_list: (list_key: string, spec: ListBindSpec) -> (),
   read bind_objective: (panel_key: string, fields: ObjectiveBindFields) -> (),
   read bind_panel: (panel: string, fields: PanelBindFields) -> (),
   read bind_target: (target_key: string, fields: HudTargetFields) -> (),
   read bind_viewmodel: (panel: string, schema_key: string, binding: ViewModelBindDesc) -> (),
   read focus_widget: (widget_id: string) -> SapphireError?,
   read hud_layout_fast: (widget_id: number) -> (Pixels, Pixels, Pixels, Pixels, Norm01, number),
   read ime_state_fast: () -> (boolean, Pixels, Pixels, Pixels, Pixels),
   read pack_patch_cmd: (buf: buffer, idx: number, widget_id: number, op: number, x: Pixels, y: Pixels, w: Pixels, h: Pixels, val0: number?, val1: number?, flags: number?) -> (),
   read pack_spring_cmd: (buf: buffer, idx: number, widget_id: number, prop_id: number, target: number, vel: number, stiffness: number, damping: number, flags: number?) -> (),
   read patch_layout: (widget_key: string, patch: LayoutPatch) -> (),
   read pop_screen: (screen_key: string?) -> (),
   read push_screen: (screen_key: string) -> (),
   read request_consent_dialog: (req: ConsentDialogRequest) -> SapphireError?,
   read set_conlang_fluency: (script_id: number, fluency: Norm01) -> (),
   read set_diegetic_dissolve: (hud_group: string, weight: Norm01, fade_s: Seconds?) -> (),
   read set_focus: (widget_key: string) -> (),
   read set_ime_rect: (x: Pixels, y: Pixels, w: Pixels, h: Pixels) -> (),
   read set_layout_isolated: (widget_id: number, isolated: boolean) -> (),
   read set_motion_state: (widget_id: string, state: string, spring_preset: string?) -> SapphireError?,
   read set_paper_white_nits: (nits: Nits) -> (),
   read set_theme: (theme_key: string) -> (),
   read set_theme_lens: (lens: UiLensMode, blend_s: Seconds?) -> (),
   read show_caption: (speaker: string, text: string, duration_sec: number) -> (),
   read show_caption_id: (speaker_loc_id: LocId, text_loc_id: LocId, duration_s: Seconds, a0: number?) -> (),
   read show_threat_arcs: (enabled: boolean) -> (),
   read show_toast: (toast_key: string, text: string, duration_sec: number) -> (),
   read show_toast_id: (toast_key: string, loc_id: LocId, duration_s: Seconds, a0: number?, a1: number?) -> (),
   read submit_patch_batch: (buf: buffer, count: number) -> SapphireError?,
   read submit_spring_batch: (buf: buffer, count: number) -> SapphireError?,
   read theme_metrics_fast: () -> (Nits, number, number, number),
   read ui_patch4: (widget_key: string, x: number, y: number, w: number, h: number) -> (),
  },
  read vfx: {
   read VFX_SPAWN_CMD_STRIDE: number,
   read bind_receipt: (key: string, desc: VfxReceiptBindDesc) -> (),
   read flash_light: (pos: vector, radius: number, intensity: number, duration_sec: number) -> (),
   read pack_cmd: (buf: buffer, idx: number, effect_hash: number, pos: vector, rot_dir: vector, scale: number, dur_sec: Seconds, tint: ColorRgba32, flags: number?) -> (),
   read release_ribbon: (ribbon: RibbonHandle) -> (),
   read set_color: (handle: VfxHandle, param: string, r: number, g: number, b: number, a: number?) -> (),
   read set_param: (handle: VfxHandle, param: string, value: number) -> (),
   read set_param_f32: (handle: VfxHandle, param_id: number, val: number) -> SapphireError?,
   read set_param_vec3: (handle: VfxHandle, param_id: number, val: vector) -> SapphireError?,
   read set_rate: (handle: VfxHandle, rate_scale: number) -> (),
   read set_ribbon_points_buf: (ribbon: RibbonHandle, pts_buf: buffer, count: number) -> SapphireError?,
   read set_sharp_layer: (handle: VfxHandle, sharp: boolean) -> SapphireError?,
   read set_tboc_priority: (handle: VfxHandle, priority: number) -> SapphireError?,
   read spawn: (effect_key: string, pos: vector, rot: Quat?) -> VfxHandle,
   read spawn_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
   read spawn_beam: (effect_key: string, start_pos: vector, end_pos: vector, duration_sec: number) -> VfxHandle,
   read spawn_decal: (decal_key: string, pos: vector, normal: vector, radius: number) -> (),
   read spawn_ribbon: (effect_key: string, target: Entity | Actor, socket: string) -> VfxHandle,
   read spawn_slash_ribbon: (effect_key: string, target: Actor, base_socket: string, tip_socket: string, duration_sec: Seconds, hitstop_freeze: boolean?) -> VfxHandle,
   read stop: (handle: VfxHandle) -> (),
   read try_spawn: (effect_key: string, pos: vector, rot: Quat?) -> (VfxHandle?, SapphireError?),
   read try_spawn_ribbon_rail: (effect_key: string, max_points: number, width_m: Meters, sharp: boolean?) -> (RibbonHandle?, SapphireError?),
   read vfx_stats_fast: () -> (number, number, number, number),
  },
}

declare KernelMath: {
  read NOISE_TILE_REQ_STRIDE: number,
  read noise_curl3_buf: (seed: number, in_xyz_buf: buffer, out_vec3_buf: buffer, count: number, freq_q16: Q16) -> number,
  read noise_fbm2_q16: (seed: number, x_q16: Q16, y_q16: Q16, octaves: number, lacunarity_q16: Q16, gain_q16: Q16, ridged: boolean?) -> Q16,
  read noise_fill_tile_buf: (req_buf: buffer, out_buf: buffer, tile_count: number) -> number,
  read noise_grad2_q16: (seed: number, x_q16: Q16, y_q16: Q16) -> Q16,
  read noise_grad3_q16: (seed: number, x_q16: Q16, y_q16: Q16, z_q16: Q16) -> Q16,
  read noise_hash2_u32: (seed: number, x: number, y: number) -> number,
  read noise_value2_q16: (seed: number, x_q16: Q16, y_q16: Q16) -> Q16,
  read noise_worley2_q16: (seed: number, x_q16: Q16, y_q16: Q16, metric: WorleyMetric?) -> (Q16, Q16),
}
