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
export type IntimacyPresentation = "fade_to_black"
export type SocialNormMode = "canonical" | "relaxed" | "strict" | "strict_witness_law"
export type TutorialHintMode = "full" | "minimal" | "off" | "adaptive_contextual"
export type RenderWorkflow = "standard_pbr" | "stylized_pbr" | "anime_character"
export type AlphaMode = "opaque" | "mask" | "blend" | "transmission_dt"
export type Tonemapper = "anime_film" | "agx" | "khronos_pbr_neutral"
export type SkyModel = "anime_stylized" | "neutral_physical"
export type DecalBlend = "pbr_full" | "albedo_only" | "normal_only" | "emissive_add" | "wetness_puddle"
export type MotionType = "static" | "kinematic" | "dynamic"
export type CcdMode = "discrete" | "linear_cast"
export type ShapeKind = "sphere" | "box" | "capsule" | "cylinder" | "convex_hull" | "mesh_asset" | "compound"
export type VehicleArchetype = "wheeled" | "tracked" | "motorcycle" | "watercraft" | "aircraft" | "moving_platform"
export type RagdollBodyMode = "kinematic" | "spring_anchored" | "tracked" | "limp"
export type PolityForm = "monarchy" | "republic" | "parliament" | "oligarchy" | "theocracy" | "junta" | "syndicate" | "sect" | "megacorp" | "technocracy" | "federation" | "custom"
export type LawModality = "obligatory" | "permitted" | "forbidden" | "immune"
export type SanctionKind = "fine" | "seize" | "warrant" | "exile" | "imprison" | "revoke_office" | "reputation" | "none"
export type TreatyKind = "alliance" | "non_aggression" | "trade_pact" | "vassalage" | "embargo" | "tribute" | "open_borders" | "mutual_defense" | "secret_pact"
export type NeedKind = "hunger" | "energy" | "hygiene" | "social" | "comfort" | "fun" | "safety"
export type SocialAxis = "affinity" | "trust" | "respect" | "fear" | "familiarity" | "romance" | "jealousy" | "rivalry" | "commitment" | "custom_0" | "custom_1" | "custom_2"
export type SocialStatus = "stranger" | "acquaintance" | "friend" | "crush" | "dating" | "exclusive" | "engaged" | "married" | "secret_affair" | "ex" | "rival"
export type RoutineActivity = "sleep" | "eat" | "work" | "commute" | "shop" | "socialize" | "study" | "worship" | "patrol" | "rest" | "festival" | "travel" | "flee" | "custom"
export type CommodityClass = "staple" | "luxury" | "raw_material" | "crafted" | "fuel" | "medicine" | "contraband" | "service"
export type FieldChannel = "thermal" | "moisture" | "aether" | "toxin" | "light" | "sound" | "scent" | "miasma"
export type SeasonKind = "spring" | "summer" | "autumn" | "winter"
export type WorldForgePreset = "high_fantasy" | "sci_fi_opera" | "reverse_isekai" | "litrpg" | "cozy_slow_life" | "academy_politics" | "custom"
export type UiLensMode = "default" | "lore_codex" | "tactical_grid" | "cartography" | "high_contrast_aaa"
export type DaltonizeMode = "off" | "protanopia" | "deuteranopia" | "tritanopia" | "achromatopsia"
export type DrcProfile = "home" | "portable" | "night"
export type MusicQuantizeGrid = "immediate" | "beat" | "bar" | "next_entry" | "phrase"
export type A11yRole = "window" | "panel" | "button" | "toggle" | "slider" | "label" | "list" | "list_item" | "dialog" | "alert" | "tab" | "meter" | "text_input"
export type SdhPriority = "ambient" | "dialogue" | "combat_cue" | "critical_threat"
export type SimProfileKind = "mobile_compact_25k" | "desktop_aaa_500k" | "mobile_high_100k"
export type TimeControlPolicy = "host_only" | "unanimous_vote" | "local_sleep"
export type LookDevMode = "lit" | "albedo_checker" | "roughness" | "metallic" | "normals" | "overdraw" | "tbdr_tiles" | "ml_emulation"
export type DynamicTexFormat = "r8_unorm" | "rgba8_unorm" | "rgba16_float"
export type CustomShaderStage = "fragment_surface" | "fullscreen_post" | "compute"
export type ComputeFallbackKind = "stage_job_simd" | "cpu_tile_graph" | "disable_optional"
declare extern type ActorRef with end
declare extern type CondExpr with end

export type ActionDefSpec = {
    read context: string?,
    read route: string?,
    read op: string?,
    read signal: string?,
    read sim_signal: string?,
    read on_press_flag: string?,
}
export type ActionBundleSpec = {
    read key: string,
    read context: string,
    read route: string,
    read op: string,
    read sim_signal: string,
    read on_press_flag: string?,
}
export type QuestChoiceTrigger = { read dialogue: string, read panel: string, read choice: string }
export type QuestDefeatTrigger = { read boss: string, read role: string }
-- An objective has at most one of on_action, on_choice and on_boss_defeat (SAP015).
export type QuestObjectiveSpec = {
    read key: string,
    read count: number?,
    read on_action: string?,
    read on_choice: QuestChoiceTrigger?,
    read on_boss_defeat: QuestDefeatTrigger?,
}
export type QuestDefSpec = { read key: string, read repeatable: boolean?, read objectives: { QuestObjectiveSpec } }
export type BossPhaseSpec = { read id: number, read brain: string, read move: string }
export type BossDefSpec = { read key: string, read actor: ActorRef, read phases: { BossPhaseSpec } }
export type DialogueFlagWrite = { read flag: string, read value: number }
export type DialogueFaceSpec = { read role: string, read expression: string, read weight: number?, read blend: number? }
export type DialogueChoiceSpec = {
    read id: string,
    read line_key: string,
    read to: string?,
    read when: CondExpr?,
    read set: { DialogueFlagWrite }?,
}
export type DialogueBranchSpec = { read when: CondExpr, read to: string }
export type DialogueBonusSpec = { read when: CondExpr, read add: number }
-- One stable roll for each emitted turn. It passes when the die face plus bonus plus the add of
-- each true bonuses row is at least dc. pass and fail name nodes.
export type DialogueCheckSpec = {
    read key: string,
    read kind: number?,
    read dc: number,
    read sides: number,
    read bonus: number?,
    read bonuses: { DialogueBonusSpec }?,
    read pass: string,
    read fail: string,
}
-- A line node has speaker and line_key, then at most one of next, choices and check. With none of
-- them the conversation ends. A branch node has only branch and otherwise: it takes the first arm
-- that holds, else otherwise.
export type DialogueNodeSpec = {
    read speaker: string?,
    read line_key: string?,
    read vo: string?,
    read faces: { DialogueFaceSpec }?,
    read mouth: string?,
    read set: { DialogueFlagWrite }?,
    read next: string?,
    read choices: { DialogueChoiceSpec }?,
    read branch: { DialogueBranchSpec }?,
    read otherwise: string?,
    read check: DialogueCheckSpec?,
}
export type DialogueDefSpec = { read key: string, read entry: string?, read opens_on: string?, read nodes: { [string]: DialogueNodeSpec }? }
-- SO6 Seal #4 complete contract (intimacy_presentation = "fade_to_black" mandatory).
export type ExperienceDialsSpec = {
    read intimacy_presentation: IntimacyPresentation,
    read social_norm_enforcement: SocialNormMode?,
    read tutorial_hint_mode: TutorialHintMode?,
    read difficulty: number?,
    read pacing: number?,
    read economy_scale: number?,
}
export type PackManifestSpec = { read id: string, read version: string, read mobile_compatible: boolean?, read dependencies: ({ [string]: string } | { string })? }
export type PatchOpKind = "add" | "replace" | "remove" | "ModifyWeightMul" | "ModifyWeightAdd" | "Append" | "RemoveByKey" | "InsertBefore" | "InsertAfter"
export type PatchOpSpec = { read op: PatchOpKind, read path: string?, read key: string?, read mul: number?, read value: (number | string | boolean)? }
export type PatchTableSpec = { read target: string, read ops: { PatchOpSpec } }
export type UiDefSpec = { read anchor: string?, read size: { number }?, read radius: number?, read theme_token: string? }
export type InputMapSpec = { read key: string, read context: string, read route: string, read chord: string? }
export type CameraRigSpec = { read fov_deg: Degrees?, read distance: Meters?, read damping: number?, read focal_length_mm: Millimeters?, read f_stop: FStop?, read sensor_width_mm: Millimeters?, read near_m: Meters?, read far_m: Meters?, read spring_probe_radius_m: Meters?, read letterbox_ratio: number? }
export type MaterialTextureSlotsSpec = { read albedo: string?, read normal: string?, read orm: string?, read emissive: string?, read coat_aniso: string? }
export type MaterialDefSpec = { read workflow: RenderWorkflow?, read shader: string?, read alpha_mode: AlphaMode?, read base_color: { number }?, read metallic: Norm01?, read roughness: Norm01?, read emissive: { number }?, read clearcoat: Norm01?, read clearcoat_roughness: Norm01?, read anisotropy: Norm01?, read sss_wrap: Norm01?, read cel_step: Norm01?, read rim_intensity: number?, read double_sided: boolean?, read textures: MaterialTextureSlotsSpec? }
export type LightingPresetSpec = { read sky_model: SkyModel?, read sun_dir: { number }?, read sun_color: { number }?, read sun_lux: number?, read fog_density: number?, read cloud_coverage: Norm01? }
export type PostProfileSpec = { read tonemap: Tonemapper?, read bloom_intensity: Norm01?, read bloom_threshold: number?, read exposure_ev: Ev100?, read lut_key: string?, read paper_white_nits: Nits? }
export type VfxSheetSpec = { read atlas_key: string, read rows: number, read cols: number, read sharp_layer: boolean?, read tboc_priority: number? }
export type DecalAtlasSpec = { read texture_key: string, read blend: DecalBlend?, read max_active: number?, read entries: { string } }
export type CustomEventDefSpec = { read fields: { [string]: "number" | "string" | "boolean" | "vector" | "handle" }, read max_per_tick: number? }
export type StateTreeDefSpec = { read root: string, read states: { [string]: { read evaluator: string?, read transition: string? } } }
-- Concrete cook definition specs (strict domain-typed schemas).
export type CookMeta = { read key: string, read label: string?, read tags: { string }? }
export type ActorDefSpec = CookMeta & { read hp: number?, read faction: string?, read rig: string? }
export type CodexEntrySpec = CookMeta & { read category: string?, read body_key: string? }
export type CollisionLayersSpec = CookMeta & { read layers: { string }, read collides_with: { [string]: { string } }? }
export type PhysicsMaterialSpec = CookMeta & { read static_friction: number, read dynamic_friction: number, read restitution: Norm01, read density_kg_m3: Kilograms?, read acoustic_surface: string?, read tire_grip_mul: number?, read buoyancy_drag: number?, read fracture_toughness_j_m2: Joules? }
export type VehicleDefSpec = CookMeta & { read archetype: VehicleArchetype, read mass_kg: Kilograms, read com_offset: { number }?, read wheel_count: number?, read max_torque_nm: NewtonMeters?, read suspension_hz: number?, read suspension_damping: number?, read seat_count: number? }
export type DestructibleDefSpec = CookMeta & { read chunk_asset: string, read break_force_n: Newtons, read break_energy_j: Joules, read debris_budget: number?, read anchor_mask: number? }
export type RagdollProfileSpec = CookMeta & { read default_mode: RagdollBodyMode, read drive_freq_hz: number, read damping_ratio: number, read max_torque_nm: NewtonMeters, read regions: { string }? }
export type ContraptionDefSpec = CookMeta & { read slots: number?, read power_budget: number? }
export type CreatureDefSpec = CookMeta & { read habitat: string?, read stature: number? }
export type CurrencyDefSpec = CookMeta & { read symbol: string, read precision: number? }
export type DomainPackSpec = CookMeta & { read version: string, read modules: { string }? }
export type DungeonDefSpec = CookMeta & { read floors: number?, read seed_salt: number? }
export type EconomyRulesSpec = CookMeta & { read tax_bps: Bps?, read tariff_bps: Bps?, read inflation_cap: number?, read currency_key: string?, read allow_credit: boolean? }
export type EntityDefSpec = CookMeta & { read mass_g: number?, read archetype: string? }
export type ItemDefSpec = CookMeta & { read mass_g: number?, read max_stack: number?, read slot: string? }
export type LawCodeSpec = CookMeta & { read statutes: { string }, read default_modality: LawModality?, read appeals_enabled: boolean? }
export type LootTableSpec = CookMeta & { read rolls: number?, read entries: { string } }
export type MandatePolicySpec = CookMeta & { read quorum: number?, read duration_days: SimDays?, read veto_threshold_bps: Bps? }
export type MarriageLawSpec = CookMeta & { read consent_required: boolean, read max_spouses: number?, read min_age_years: SimYears?, read dowry_bps: Bps? }
export type MasteryTreeSpec = CookMeta & { read root_node: string, read max_rank: number? }
export type MovesetDefSpec = CookMeta & { read weapon_class: string, read moves: { string } }
export type PolityDefSpec = CookMeta & { read capital: string?, read law_code: string?, read form: PolityForm?, read tax_bps: Bps?, read tariff_bps: Bps?, read currency_key: string? }
export type ProjectileDefSpec = CookMeta & { read speed_mps: MetersPerSec, read radius_m: Meters }
export type RecipeDefSpec = CookMeta & { read output_item: string, read station: string? }
export type ResourcePoolDefSpec = CookMeta & { read max_value: number, read regen_per_sec: number? }
export type RuleOverrideTraitSpec = CookMeta & { read domain: string, read priority: number? }
export type SaveMigrationSpec = CookMeta & { read from_version: number, read to_version: number }
export type SkillDefSpec = CookMeta & { read attribute: string?, read max_level: number? }
export type SocialCustomsSpec = CookMeta & { read norms: { string }, read formality_bps: Bps?, read rumor_decay_days: SimDays? }
export type SocialMicrotheorySpec = CookMeta & { read weight: number, read trigger: string, read axis: SocialAxis?, read delta_q15: AxisQ15? }
export type StoryletDefSpec = CookMeta & { read priority: number?, read cooldown_ticks: Ticks?, read min_era_years: SimYears? }
export type StringsDefSpec = CookMeta & { read locale: string, read entries: { [string]: string } }
export type WorldDefSpec = CookMeta & { read seed: number?, read era_years: SimYears?, read preset: WorldForgePreset?, read days_per_year: SimDays? }
-- SapphireHostApi v5.4 Value Struct & SoA Table Cook Schemas (`SC8`, `SC11`).
export type StructFieldSpec = { read name: string, read kind: StructFieldType, read offset: number? }
export type ValueStructSpec = { read fields: { StructFieldSpec }, read align: number?, read layout: string? }
export type SoaTableSpec = { read struct_name: string, read capacity_mc: number, read capacity_da: number, read rollback: RollbackTier, read double_buffered: boolean?, read hot_near_cap: number? }
export type StageValueStructSpec = { read fields: { StructFieldSpec }, read align: number?, read layout: string? }
export type StageSoaTableSpec = { read struct_name: string, read capacity_mc: number, read capacity_da: number }
-- SapphireHostApi v5.5 Living-World Declarative Cook Schemas (`D23`/`D26`–`D29`/`D32`–`D34`/`D37`).
export type SocietyDefSpec = CookMeta & { read culture_key: string, read social_axes: { SocialAxis }?, read default_norms: { string }, read household_size_avg: number?, read hospitality_bps: Bps? }
export type DeonticRuleSpec = CookMeta & { read statute_key: string, read modality: LawModality, read sanction: SanctionKind, read action_tag: string, read fine_q16: CurrencyQ16?, read precedence: number?, read pred_guard: string? }
export type RoutineSlotSpec = { read start_min: SimMinutes, read duration_min: SimMinutes, read activity: RoutineActivity, read venue_tag: string?, read priority: number? }
export type RoutineDefSpec = CookMeta & { read role_key: string, read slots: { RoutineSlotSpec }, read seasons: { SeasonKind }?, read rest_need: NeedKind? }
export type CommodityDefSpec = CookMeta & { read class: CommodityClass, read base_price_q16: CurrencyQ16, read spoilage_bps: Bps?, read weight_g: number?, read staple_weight: number? }
export type MarketDefSpec = CookMeta & { read district_key: string, read currency_key: string, read commodities: { string }, read base_tariff_bps: Bps?, read clearing_interval_min: SimMinutes? }
export type TreatyTemplateSpec = CookMeta & { read kind: TreatyKind, read default_duration_days: SimDays, read tariff_delta_bps: Bps?, read mutual_defense: boolean?, read tribute_q16: CurrencyQ16? }
export type BiomeDefSpec = CookMeta & { read temp_base_c: number, read moisture_q8: Q8, read season_amp_c: number?, read carrying_cap_q16: number, read native_species: { string }? }
export type SpeciesDefSpec = CookMeta & { read trophic_level: number, read growth_bps: Bps, read prey_keys: { string }?, read harvest_commodity: string?, read migration_radius_m: Meters? }
export type FieldChannelDefSpec = CookMeta & { read channel: FieldChannel, read diffusivity: Norm01, read decay_bps: Bps, read clamp_min: number?, read clamp_max: number? }
export type RealmSeedSpec = { read key: string, read biome_keys: { string }, read time_dilation: number?, read gravity: number? }
export type PolitySeedSpec = { read key: string, read form: PolityForm, read society_key: string, read district_count: number, read tax_bps: Bps? }
export type WorldForgePresetSpec = CookMeta & { read preset: WorldForgePreset, read history_years: SimYears, read seed: number, read realms: { RealmSeedSpec }, read polities: { PolitySeedSpec }, read citizen_target: number? }
export type EmergentObjectiveSpec = { read key: string, read kind: string, read target_role: string, read count: number? }
export type EmergentQuestSpec = CookMeta & { read trigger_event: string, read min_unrest_q8: Q8?, read cooldown_days: SimDays?, read reward_q16: CurrencyQ16?, read objectives: { EmergentObjectiveSpec } }
-- SapphireHostApi v5.6 Pillar 05 UX/Audio/A11y/Studio/Save/Co-op/LiveOps Cook Schemas (strictly typed).
export type UiThemeDefSpec = { read lens: UiLensMode?, read paper_white_nits: Nits?, read min_contrast_ratio: number?, read font_family: string?, read high_contrast_aaa: boolean?, read tokens: { [string]: ColorRgba32 }? }
export type UiSpringPresetSpec = { read name: string, read stiffness: number, read damping: number, read mass: number?, read on2s: boolean? }
export type UiMotionGraphDefSpec = { read springs: { UiSpringPresetSpec }, read respect_reduce_motion: boolean?, read max_active_springs: number? }
export type AudioBusDefSpec = { read parent: string?, read gain_db: Decibels?, read max_voices: number?, read lpf_hz: Hertz?, read pause_immune: boolean? }
export type MixSnapshotDefSpec = { read bus_gains_db: { [string]: Decibels }, read fade_ms: Milliseconds?, read drc_profile: DrcProfile? }
export type MusicGraphDefSpec = { read bpm: number, read beats_per_bar: number, read default_grid: MusicQuantizeGrid, read stems: { string }, read pickup_beats: number? }
export type SoundPatchDefSpec = { read max_cycles: number, read sample_rate_hz: Hertz?, read params: { string }, read anti_denormal: boolean? }
export type A11yPresetDefSpec = { read daltonize: DaltonizeMode?, read daltonize_severity: Norm01?, read ui_scale_pct: number?, read reduce_motion: boolean?, read menu_tts: boolean?, read sdh_min_priority: SdhPriority?, read camera_shake: Norm01? }
export type StudioPanelDefSpec = { read title_loc_key: string, read default_lookdev: LookDevMode?, read dock_slot: string?, read dev_only: boolean? }
export type LiveOpsEventWindowSpec = { read event_key: string, read start_day: SimDays, read end_day: SimDays, read feature_flag: string? }
export type LiveOpsScheduleSpec = CookMeta & { read content_revision: number, read feature_flags: { [string]: boolean }?, read windows: { LiveOpsEventWindowSpec } }
export type SaveSchemaDefSpec = CookMeta & { read schema_version: number, read max_dirty_stripes: number?, read wal_barriers: number?, read prepared_continue: boolean? }
export type CoopPolicyDefSpec = CookMeta & { read profile: SimProfileKind, read max_players: number, read time_control: TimeControlPolicy, read max_rollback_ticks: Ticks?, read allow_solo_coop_switch: boolean? }
-- SapphireHostApi v5.7 Procedural Graphics & Luau PCG Cook Schemas (strictly typed).
export type TerrainGraphNodeSpec = { read id: string, read op: string, read inputs: { string }?, read freq_q16: Q16?, read amp_q16: Q16?, read noise_kind: NoiseKind? }
export type TerrainGraphSpec = { read seed: number, read tile_size_m: Meters, read base_freq_q16: Q16, read max_octaves: number, read nodes: { TerrainGraphNodeSpec }, read preserve_authored_strokes: boolean? }
export type ErosionPassSpec = { read iterations: number, read rain_q16: Q16, read sediment_cap_q16: Q16, read thermal_talus_q16: Q16, read active_tile_threshold_q16: Q16, read priority_flood: boolean }
export type ScatterRuleSpec = { read biome_key: string, read min_radius_m: Meters, read max_slope_deg: Degrees, read moisture_min_q8: Q8, read road_exclusion_m: Meters, read morton_cluster_size: number, read prefab_keys: { string } }
export type WfcTileSpec = { read id: number, read weight: number, read allow_rot90: boolean?, read socket_n: number, read socket_e: number, read socket_s: number, read socket_w: number }
export type WfcRulesetSpec = { read max_wfc_tiles: number, read tile_size_m: Meters, read lead_ticks: Ticks, read require_connectivity: boolean, read tiles: { WfcTileSpec } }
export type GrammarProdSpec = { read symbol: string, read rule: string, read weight: number?, read max_depth: number? }
export type GrammarRuleSpec = { read style_key: string, read max_grammar_depth: number, read lot_min_m: Meters, read collar_stitch_bs2: boolean, read productions: { GrammarProdSpec } }
export type ShaderGraphNodeSpec = { read id: string, read op: string, read inputs: { string }?, read param_slot: number? }
export type MaterialGraphParamSpec = { read name: string, read slot: number, read default_val: number }
export type MaterialGraphSpec = { read workflow: RenderWorkflow, read max_nodes: number, read mobile_prune: boolean, read nodes: { ShaderGraphNodeSpec }, read params: { MaterialGraphParamSpec } }
export type VfxGraphSpec = { read max_particles_ml: number, read max_particles_dh: number, read max_nodes: number, read nodes: { ShaderGraphNodeSpec }, read strobe_safe: boolean }
export type CustomShaderSpec = { read stage: CustomShaderStage, read wgsl_asset: string, read entry_point: string, read tiers: { "DL" | "DH" }, read mobile_fallback: RenderWorkflow, read max_samplers: number, read single_exit_verified: boolean }
export type ComputeKernelSpec = { read wgsl_asset: string, read entry_point: string, read workgroup_size: { number }, read workgroup_sram_bytes: number, read ssbo_bindings: number, read tiers: { "DL" | "DH" }, read mobile_fallback: ComputeFallbackKind, read readback: false }
-- SapphireHostApi v5.8 Pillar-02 Mount, Swarm, Cinema & Animation Cook Schemas (strictly typed).
export type MountSeatSpec = { read socket: string, read is_driver: boolean?, read ik_hands: { string }? }
export type MountProfileSpec = { read label: string?, read flight_capable: boolean?, read max_speed_mps: MetersPerSec, read stall_speed_mps: MetersPerSec?, read climb_rate_mps: MetersPerSec?, read turn_rate_deg_s: Degrees?, read max_stamina: Norm01?, read seats: { MountSeatSpec }? }
export type SwarmArchetypeSpec = { read label: string?, read max_boids_ml: number, read max_boids_dh: number, read sep_weight: number, read align_weight: number, read cohesion_weight: number, read vat_clip_key: string? }
export type CinemaGrammarShot = "establishing" | "ots" | "two_shot" | "dutch_tilt" | "dolly_zoom" | "whip_pan" | "rack_focus" | "cutin"
export type CinemaAspect = "ratio_16_9" | "scope_2_39" | "vertical_9_16" | "academy_4_3"
export type MovieSequenceSpec = { read rate_num: number, read rate_den: number, read duration_frames: number, read aspect: CinemaAspect?, read cast_roles: { string }?, read default_shot: CinemaGrammarShot? }
export type CutinPresetSpec = { read camera_shot: CinemaGrammarShot?, read duration_sec: Seconds, read max_flashes: number, read flash_nits_cap: Nits?, read spatial_halo_px: Pixels?, read aspect: CinemaAspect?, read strobe_safe: boolean }
export type PoseCadence = "on1s" | "on2s" | "on3s" | "auto_lod" | "dynamic_action" | "rational"
export type AnimChooserEntrySpec = { read tags: { string }, read clip_key: string, read priority: number?, read cadence: PoseCadence? }
export type AnimChooserSpec = { read fallback_clip: string, read entries: { AnimChooserEntrySpec } }
export type IkChainSpec = { read name: string, read root_bone: string, read tip_bone: string, read max_stretch: number? }
export type IkRigSpec = { read skeleton_key: string, read chains: { IkChainSpec }, read foot_lock: boolean?, read angular_limit_deg: Degrees? }

declare Define: {
    read action: ((key: string, spec: ActionDefSpec) -> ()) & ((spec: ActionBundleSpec) -> ()),
    read actor: (spec: ActorDefSpec) -> (),
    read biome: (spec: BiomeDefSpec) -> (),
    read boss: (spec: BossDefSpec) -> (),
    read codex_entry: (spec: CodexEntrySpec) -> (),
    read collision_layers: (spec: CollisionLayersSpec) -> (),
    read commodity: (spec: CommodityDefSpec) -> (),
    read contraption: (spec: ContraptionDefSpec) -> (),
    read coop_policy: (spec: CoopPolicyDefSpec) -> (),
    read creature: (spec: CreatureDefSpec) -> (),
    read currency: (spec: CurrencyDefSpec) -> (),
    read deontic_rule: (spec: DeonticRuleSpec) -> (),
    read destructible: (spec: DestructibleDefSpec) -> (),
    read dialogue: (spec: DialogueDefSpec) -> (),
    read domain_pack: (spec: DomainPackSpec) -> (),
    read dungeon: (spec: DungeonDefSpec) -> (),
    read economy_rules: (spec: EconomyRulesSpec) -> (),
    read emergent_quest: (spec: EmergentQuestSpec) -> (),
    read entity: (spec: EntityDefSpec) -> (),
    read erosion_pass: (key: string, spec: ErosionPassSpec) -> (),
    read event: (key: string, spec: CustomEventDefSpec) -> (),
    read experience_dials: (spec: ExperienceDialsSpec) -> (),
    read field_channel: (spec: FieldChannelDefSpec) -> (),
    read grammar_rule: (key: string, spec: GrammarRuleSpec) -> (),
    read item: (spec: ItemDefSpec) -> (),
    read law_code: (spec: LawCodeSpec) -> (),
    read liveops_schedule: (spec: LiveOpsScheduleSpec) -> (),
    read loot_table: (spec: LootTableSpec) -> (),
    read mandate_policy: (spec: MandatePolicySpec) -> (),
    read market: (spec: MarketDefSpec) -> (),
    read marriage_law: (spec: MarriageLawSpec) -> (),
    read mastery_tree: (spec: MasteryTreeSpec) -> (),
    read mount_profile: (key: string, spec: MountProfileSpec) -> (),
    read moveset: (spec: MovesetDefSpec) -> (),
    read pack_manifest: (spec: PackManifestSpec) -> (),
    read patch_table: ((target: string, ops: { PatchOpSpec }) -> ()) & ((spec: PatchTableSpec) -> ()),
    read physics_material: (spec: PhysicsMaterialSpec) -> (),
    read polity: (spec: PolityDefSpec) -> (),
    read projectile: (spec: ProjectileDefSpec) -> (),
    read quest: (spec: QuestDefSpec) -> (),
    read ragdoll_profile: (spec: RagdollProfileSpec) -> (),
    read recipe: (spec: RecipeDefSpec) -> (),
    read resource_pool: (spec: ResourcePoolDefSpec) -> (),
    read routine: (spec: RoutineDefSpec) -> (),
    read rule_override_trait: (spec: RuleOverrideTraitSpec) -> (),
    read save_migration: (spec: SaveMigrationSpec) -> (),
    read save_schema: (spec: SaveSchemaDefSpec) -> (),
    read scatter_rule: (key: string, spec: ScatterRuleSpec) -> (),
    read skill: (spec: SkillDefSpec) -> (),
    read soa_table: (name: string, spec: SoaTableSpec) -> (),
    read social_customs: (spec: SocialCustomsSpec) -> (),
    read social_microtheory: (spec: SocialMicrotheorySpec) -> (),
    read society: (spec: SocietyDefSpec) -> (),
    read species: (spec: SpeciesDefSpec) -> (),
    read state_tree: (key: string, spec: StateTreeDefSpec) -> (),
    read storylet: (spec: StoryletDefSpec) -> (),
    read strings: (spec: StringsDefSpec) -> (),
    read swarm_archetype: (key: string, spec: SwarmArchetypeSpec) -> (),
    read terrain_graph: (key: string, spec: TerrainGraphSpec) -> (),
    read treaty_template: (spec: TreatyTemplateSpec) -> (),
    read value_struct: (name: string, spec: ValueStructSpec) -> (),
    read vehicle: (spec: VehicleDefSpec) -> (),
    read wfc_ruleset: (key: string, spec: WfcRulesetSpec) -> (),
    read world: (spec: WorldDefSpec) -> (),
    read worldforge_preset: (spec: WorldForgePresetSpec) -> (),
}

declare Ref: {
    read actor: (key: string) -> ActorRef,
}

declare Cond: {
    read flag: (key: string) -> CondExpr,
    read counter_ge: (key: string, value: number) -> CondExpr,
    read all: (conds: { CondExpr }) -> CondExpr,
}

declare Stage: {
    read define: {
        read a11y_preset: (key: string, spec: A11yPresetDefSpec) -> (),
        read anim_chooser: (key: string, spec: AnimChooserSpec) -> (),
        read audio_bus: (key: string, spec: AudioBusDefSpec) -> (),
        read camera_rig: (key: string, spec: CameraRigSpec) -> (),
        read compute_kernel: (key: string, spec: ComputeKernelSpec) -> (),
        read custom_shader: (key: string, spec: CustomShaderSpec) -> (),
        read cutin_preset: (key: string, spec: CutinPresetSpec) -> (),
        read decal_atlas: (key: string, spec: DecalAtlasSpec) -> (),
        read ik_rig: (key: string, spec: IkRigSpec) -> (),
        read input_map: (spec: InputMapSpec) -> (),
        read lighting_preset: (key: string, spec: LightingPresetSpec) -> (),
        read material: (key: string, spec: MaterialDefSpec) -> (),
        read material_graph: (key: string, spec: MaterialGraphSpec) -> (),
        read mix_snapshot: (key: string, spec: MixSnapshotDefSpec) -> (),
        read motion_graph: (key: string, spec: UiMotionGraphDefSpec) -> (),
        read movie_sequence: (key: string, spec: MovieSequenceSpec) -> (),
        read music_graph: (key: string, spec: MusicGraphDefSpec) -> (),
        read post_profile: (key: string, spec: PostProfileSpec) -> (),
        read soa_table: (name: string, spec: StageSoaTableSpec) -> (),
        read sound_patch: (key: string, spec: SoundPatchDefSpec) -> (),
        read studio_panel: (key: string, spec: StudioPanelDefSpec) -> (),
        read ui: (key: string, spec: UiDefSpec) -> (),
        read ui_theme: (key: string, spec: UiThemeDefSpec) -> (),
        read value_struct: (name: string, spec: StageValueStructSpec) -> (),
        read vfx_graph: (key: string, spec: VfxGraphSpec) -> (),
        read vfx_sheet: (key: string, spec: VfxSheetSpec) -> (),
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
