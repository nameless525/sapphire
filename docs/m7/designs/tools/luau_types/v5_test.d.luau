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
export type DamageChannel = "physical" | "fire" | "frost" | "arcane" | "bleed" | "poison" | "shock" | "true"
export type MoveMode = "walk" | "crouch" | "prone" | "swim" | "dive" | "climb" | "wall_run" | "glide" | "grapple" | "swing" | "vault" | "dash" | "driving"
export type AlertLevel = "unaware" | "suspicious" | "alert" | "combat"
export type IncapacitateKind = "unconscious" | "bound" | "slept"
-- The last five names are deprecated v4 inputs. luau_api_idl.toml gives their meaning.
export type SchemeKind = "interpersonal_sabotage" | "blackmail_ring" | "syndicate_heist" | "palace_coup" | "armed_revolution" | "foreign_subversion" | "espionage" | "bribery" | "sabotage" | "propaganda" | "coup"
export type JointKind = "distance" | "hinge" | "ball" | "slider" | "fixed" | "six_dof" | "swing_twist" | "cone" | "pulley" | "gear" | "rack_and_pinion" | "path"
export type MotionType = "static" | "kinematic" | "dynamic"
export type CcdMode = "discrete" | "linear_cast"
export type ShapeKind = "sphere" | "box" | "capsule" | "cylinder" | "convex_hull" | "mesh_asset" | "compound"
export type ForceFieldKind = "radial_impulse" | "radial_force" | "directional" | "vortex" | "linear_drag" | "buoyancy_zone"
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
export type MarketOrderSide = "buy" | "sell" | "convoy" | "price_cap"
export type FieldChannel = "thermal" | "moisture" | "aether" | "toxin" | "light" | "sound" | "scent" | "miasma"
export type SeasonKind = "spring" | "summer" | "autumn" | "winter"
export type TimeSkipMode = "analytical_exact" | "until_next_event" | "bounded_days"
export type WorldForgePreset = "high_fantasy" | "sci_fi_opera" | "reverse_isekai" | "litrpg" | "cozy_slow_life" | "academy_politics" | "custom"
export type SimProfileKind = "mobile_compact_25k" | "desktop_aaa_500k" | "mobile_high_100k"
export type TimeControlPolicy = "host_only" | "unanimous_vote" | "local_sleep"
export type WfcStatus = "pending" | "ready" | "contradiction_exhausted" | "stale"
export type WaterSurfaceState = "dry" | "liquid" | "frozen" | "unready"
export type ShelterClass = "open_sky" | "partial_canopy" | "roofed_outdoor" | "sealed_interior"
export type WeatherPreset = "clear" | "overcast" | "rain" | "storm" | "blizzard" | "fog_bank" | "sandstorm" | "aurora" | "mana_storm"
export type NavCutShape = "obb" | "capsule" | "cylinder"
export type NavTileStatus = "ready" | "dirty" | "blocked_temp" | "cow_full"
export type SenseKind = "sight" | "hearing" | "smell" | "taste" | "touch"
export type VocalBand = "silent" | "whisper" | "muffled" | "clear" | "shout"
export type PetStance = "passive" | "defensive" | "aggressive" | "heel" | "attack_target"
export type FlightMode = "grounded" | "flap" | "glide" | "dive" | "stall_recover" | "hover"
export type SwarmCmdKind = "move_to" | "attack_target" | "scatter" | "orbit" | "regroup" | "retreat"
export type MountBondKind = "pet" | "groom" | "feed" | "calm" | "spur"
export type SensoryOcclusionBit = number
declare SensoryOcclusionBit: {
    read BLOCKS_PHYSICS: SensoryOcclusionBit,
    read BLOCKS_WEATHER: SensoryOcclusionBit,
    read BLOCKS_SIGHT: SensoryOcclusionBit,
    read BLOCKS_SOUND: SensoryOcclusionBit,
    read BLOCKS_SCENT: SensoryOcclusionBit,
    read mask: (...SensoryOcclusionBit) -> BitMask64<SensoryOcclusionBit>,
}
export type CollisionLayer = number
export type CollisionMask = BitMask64<CollisionLayer>
declare CollisionLayer: {
    read WORLD_STATIC: CollisionLayer,
    read TERRAIN: CollisionLayer,
    read DYNAMIC_PROP: CollisionLayer,
    read CHARACTER: CollisionLayer,
    read PLAYER: CollisionLayer,
    read VEHICLE: CollisionLayer,
    read PROJECTILE: CollisionLayer,
    read SENSOR: CollisionLayer,
    read DEBRIS: CollisionLayer,
    read RAGDOLL: CollisionLayer,
    read WATER: CollisionLayer,
    read MOVING_PLATFORM: CollisionLayer,
    read DESTRUCTIBLE: CollisionLayer,
    read GRAPPLE_ANCHOR: CollisionLayer,
    read INTERACTABLE: CollisionLayer,
    read CAMERA_BLOCK: CollisionLayer,
    read mask: (...CollisionLayer) -> CollisionMask,
}
declare extern type TimerHandle with end
declare extern type RngStream with end
declare extern type StateMachineHandle with end
declare extern type TimelineHandle with end
declare extern type CandidatePool with end

-- Pinned reusable SoA buffer userdata (full userdata with its own metatable, not a tagged handle; 0 B per-tick alloc).
export type QueryBuffer64 = {
    read count: (self: QueryBuffer64) -> number,
    read actor_at: (self: QueryBuffer64, index: number) -> Actor?,
    read pos_at: (self: QueryBuffer64, index: number) -> vector,
    read hp_at: (self: QueryBuffer64, index: number) -> number,
    read dist_sq_at: (self: QueryBuffer64, index: number) -> number,
    read to_mask64: (self: QueryBuffer64) -> BitMask64<Actor>,
    read hp_buf: buffer,
    read pos_x_buf: buffer,
    read pos_y_buf: buffer,
    read pos_z_buf: buffer,
    read dist_sq_buf: buffer,
    read flags_buf: buffer,
}
export type BatchView = QueryBuffer64 & {
    read capacity: number,
    read vel_buf: buffer,
    read poise_buf: buffer,
    read entity_buf: buffer,
}
export type PhysicsBatchView = {
    read count: (self: PhysicsBatchView) -> number,
    read entity_buf: buffer,
    read pos_x_buf: buffer,
    read pos_y_buf: buffer,
    read pos_z_buf: buffer,
    read vel_x_buf: buffer,
    read vel_y_buf: buffer,
    read vel_z_buf: buffer,
    read ang_vel_buf: buffer,
    read flags_buf: buffer,
}

export type TransformView = { read pos: vector, read rot: Quat, read forward: vector }
export type ObjectCore = {
    read id: ObjectId,
    read def_id: number,
    read mass_g: number,
    read wear_q8: Q8,
    read residue_mask: number,
}
export type ResourcePoolView = { read current: number, read max: number, read lo: number, read hi: number, read phase_q8: Q8 }
export type MarketRow16 = { read price: number, read ask: number, read bid: number, read target: number, read last_gen: number }
export type PortalInfo = { read src_realm: string, read dst_realm: string, read plane_slot: number, read active: boolean, read airlock_m: Meters }
export type RaycastHit = { read entity: Entity, read point: vector, read normal: vector, read distance: Meters }
export type SweepHit = { read entity: Entity, read point: vector, read normal: vector, read distance: Meters }
export type JointOpts = { read anchor_a: vector?, read anchor_b: vector?, read max_length: Meters?, read min_length: Meters?, read stiffness: number?, read stiffness_hz: number?, read damping_ratio: number?, read break_force: Newtons?, read break_torque: NewtonMeters?, read axis: vector? }
export type DamagePacket = { read amount: number, read kind: DamageChannel | string, read poise: number? }
export type AoeBatchSpec = { read amount: number, read kind: DamageChannel | string, read gauge: string?, read gauge_amount: number? }
export type SquadOrderOpts = { read target: Actor?, read anchor: vector? }
export type QueryBatchOpts = { read max_hits: number?, read hostile_only: boolean?, read alive_only: boolean? }
export type BatchQuerySpec = { read origin: vector, read radius_m: Meters, read tag: string?, read max_hits: number?, read hostile_only: boolean?, read alive_only: boolean? }
export type RealmHopOpts = { read preserve_party: boolean? }
export type CraftOpts = { read catalyst: ObjectId?, read quality_floor: number? }
export type MantleProbeView = { read hit: boolean, read ledge_pos: vector, read normal: vector, read height_m: Meters }
export type GroundStateView = { read grounded: boolean, read normal: vector, read slope_deg: Degrees, read surface_mat: string, read coyote_ticks: Ticks }
export type EventScalar = boolean | number | string | vector | Handle64
export type EventPayloadMap = { [string]: EventScalar }

export type QueryHit<T> = { read actor: T, read entity: T, read pos: vector, read dist_sq: number, read hp: number }
export type ActorQueryBuilder = {
    read count: (self: ActorQueryBuilder) -> number,
    read each: (self: ActorQueryBuilder, fn: (QueryHit<Actor>) -> ()) -> (),
    read exists: (self: ActorQueryBuilder) -> boolean,
    read filter: (self: ActorQueryBuilder, pred: (Actor) -> boolean) -> ActorQueryBuilder,
    read filter_alive: (self: ActorQueryBuilder) -> ActorQueryBuilder,
    read filter_hostile: (self: ActorQueryBuilder, caster: Actor) -> ActorQueryBuilder,
    read first: (self: ActorQueryBuilder) -> Actor?,
    read max_by: (self: ActorQueryBuilder, key_fn: (Actor) -> number) -> Actor?,
    read min_by: (self: ActorQueryBuilder, key_fn: (Actor) -> number) -> Actor?,
    read nearest: (self: ActorQueryBuilder) -> Actor?,
    read sort_by: (self: ActorQueryBuilder, key_fn: (Actor) -> number) -> ActorQueryBuilder,
    read to_actor_mask: (self: ActorQueryBuilder) -> ActorMask,
    read to_mask64: (self: ActorQueryBuilder) -> BitMask64<Actor>,
    read top_k: (self: ActorQueryBuilder, k: number) -> ActorQueryBuilder,
}
export type QueryBuilder<T> = {
    read count: (self: QueryBuilder<T>) -> number,
    read each: (self: QueryBuilder<T>, fn: (QueryHit<T>) -> ()) -> (),
    read exists: (self: QueryBuilder<T>) -> boolean,
    read filter: (self: QueryBuilder<T>, pred: (T) -> boolean) -> QueryBuilder<T>,
    read filter_alive: (self: QueryBuilder<T>) -> ActorQueryBuilder,
    read filter_hostile: (self: QueryBuilder<T>, caster: Actor) -> ActorQueryBuilder,
    read first: (self: QueryBuilder<T>) -> T?,
    read max_by: (self: QueryBuilder<T>, key_fn: (T) -> number) -> T?,
    read min_by: (self: QueryBuilder<T>, key_fn: (T) -> number) -> T?,
    read nearest: (self: QueryBuilder<T>) -> T?,
    read sort_by: (self: QueryBuilder<T>, key_fn: (T) -> number) -> QueryBuilder<T>,
    read to_actor_mask: (self: QueryBuilder<T>) -> ActorMask,
    read to_mask64: (self: QueryBuilder<T>) -> BitMask64<T>,
    read top_k: (self: QueryBuilder<T>, k: number) -> QueryBuilder<T>,
}
export type Signal<T, K, F...> = setmetatable<{}, {
    read __metatable: "Event",
    read signature: () -> (T, K, F...),
}>

export type PatronTenet = number
export type SchemeNode = number
export type RulePriority = "critical" | "gameplay" | "flavor" | "early" | "normal" | "late" | number
export type RuleCoalesce = "none" | "per_tick"
export type ClaimResultPayload = {
    read key: string,
    read operation: string,
    read outcome: string,
    read current: boolean,
    read seat: number,
    read rider: Actor?,
    read mount: Actor?,
    read fact: FactId?,
    read quest: QuestId?,
    read joint: JointHandle?,
    read body: RigidBody?,
    read sensor: SensorVolume?,
}

export type RuleOnOpts<T> = {
    read where: ((T) -> boolean)?,
    read cooldown: Ticks?,
    read priority: RulePriority?,
    read confirmed_only: boolean?,
    read atomic: boolean?,
    read coalesce: RuleCoalesce?,
    read key: string?,
    read on_result: ((ClaimResultPayload) -> ())?,
    read min_impulse_ns: number?,
    read layer_mask: CollisionMask?,
    read min_slip: number?,
}

-- Restored 6-state compile-time Rule FSM (Builder -> Filtered -> Cooled -> Prioritized -> Confirmed -> Atomic).
export type RuleAtomic<T> = {
    read run: (self: RuleAtomic<T>, fn: (T) -> ()) -> (),
}
export type RuleConfirmed<T> = {
    read atomic: (self: RuleConfirmed<T>) -> RuleAtomic<T>,
    read run: (self: RuleConfirmed<T>, fn: (T) -> ()) -> (),
}
export type RulePrioritized<T> = {
    read confirmed_only: (self: RulePrioritized<T>) -> RuleConfirmed<T>,
    read atomic: (self: RulePrioritized<T>) -> RuleAtomic<T>,
    read run: (self: RulePrioritized<T>, fn: (T) -> ()) -> (),
}
export type RuleCooled<T> = {
    read priority: (self: RuleCooled<T>, p: number) -> RulePrioritized<T>,
    read confirmed_only: (self: RuleCooled<T>) -> RuleConfirmed<T>,
    read atomic: (self: RuleCooled<T>) -> RuleAtomic<T>,
    read run: (self: RuleCooled<T>, fn: (T) -> ()) -> (),
}
export type RuleFiltered<T> = {
    read cooldown: (self: RuleFiltered<T>, ticks: Ticks) -> RuleCooled<T>,
    read priority: (self: RuleFiltered<T>, p: number) -> RulePrioritized<T>,
    read confirmed_only: (self: RuleFiltered<T>) -> RuleConfirmed<T>,
    read atomic: (self: RuleFiltered<T>) -> RuleAtomic<T>,
    read run: (self: RuleFiltered<T>, fn: (T) -> ()) -> (),
}
export type RuleBuilder<T> = {
    read where: (self: RuleBuilder<T>, pred: (T) -> boolean) -> RuleFiltered<T>,
    read cooldown: (self: RuleBuilder<T>, ticks: Ticks) -> RuleCooled<T>,
    read priority: (self: RuleBuilder<T>, p: number) -> RulePrioritized<T>,
    read confirmed_only: (self: RuleBuilder<T>) -> RuleConfirmed<T>,
    read atomic: (self: RuleBuilder<T>) -> RuleAtomic<T>,
    read run: (self: RuleBuilder<T>, fn: (T) -> ()) -> (),
}

export type TxContext = {
    read check: (self: TxContext, err: SapphireError?) -> (),
    read require: (self: TxContext, cond: boolean, reason: string) -> (),
}

declare Rule: {
    read on: <T, K, F...>(signal: Signal<T, K, F...>, opts: RuleOnOpts<T>?, handler: (T) -> ()) -> (),
    read when: <T, K, F...>(signal: Signal<T, K, F...>, F...) -> RuleBuilder<T>,
}

declare Tx: {
    read run: (fn: (TxContext) -> ()) -> SapphireError?,
}

declare Events: {
    read is_subscribed: <T, K, F...>(signal: Signal<T, K, F...>) -> boolean,
    read remaining_ticks: (key: string) -> Ticks,
    read emit: (slot: number, payload: EventPayloadMap?) -> SapphireError?,
    read once: (ticks: Ticks, fn: () -> ()) -> TimerHandle,
    read every: (ticks: Ticks, fn: () -> ()) -> TimerHandle,
    read after: (ticks: Ticks, fn: () -> ()) -> TimerHandle,
    read beat: Signal<{ read tick: Ticks }, "beat">,
    read day_tick: Signal<{ read tick: Ticks, read day: number, read season: SeasonKind }, "day_tick">,
    read season_change: Signal<{ read tick: Ticks, read prev_season: SeasonKind, read season: SeasonKind }, "season_change">,
    read weather_change: Signal<{ read tick: Ticks, read region_id: number, read weather: string, read intensity: number }, "weather_change">,
    read portal_crossed: Signal<{ read actor: Actor, read portal: PortalHandle, read src_realm: string, read dest_realm: string }, "portal_crossed">,
    read rollback: Signal<{ read tick: Ticks, read anchor_key: string, read branch_rev: number }, "rollback">,
    read item_transferred: Signal<{ read item: ObjectId, read from: Actor | Entity, read to: Actor | Entity, read mode: string }, "item_transferred">,
    read sdf_carved: Signal<{ read origin: vector, read radius: number, read material_id: number }, "sdf_carved">,
    read document_published: Signal<{ read document: ObjectId, read district_id: number, read author: CitizenId }, "document_published">,
    read manual_carry_changed: Signal<{ read actor: Actor, read target: Entity?, read carrying: boolean }, "manual_carry_changed">,
    read breakthrough: Signal<{ read actor: Actor, read prev_tier: number, read tier: number }, "breakthrough">,
    read evolution: Signal<{ read actor: Actor, read form_key: string }, "evolution">,
    read condition_changed: Signal<{ read actor: Actor, read condition_key: string, read severity: number }, "condition_changed">,
    read thermoreg_band: Signal<{ read actor: Actor, read band: string, read temp_q8: number }, "thermoreg_band">,
    read fracture: Signal<{ read entity: Entity, read pos: vector, read energy: Joules }, "fracture">,
    read sensor_enter: Signal<{ read sensor: SensorVolume, read other: Entity | Actor }, "sensor_enter", { sensor_tag: string?, layer_mask: CollisionMask? }?>,
    read sensor_exit: Signal<{ read sensor: SensorVolume, read other: Entity | Actor }, "sensor_exit", { sensor_tag: string?, layer_mask: CollisionMask? }?>,
    read joint_break: Signal<{ read joint: JointHandle, read body_a: Entity, read body_b: Entity }, "joint_break">,
    read weld_broken: Signal<{ read body_a: Entity, read body_b: Entity, read pos: vector }, "weld_broken">,
    read ice_breakthrough: Signal<{ read actor: Actor, read pos: vector, read load_q8: Q8 }, "ice_breakthrough">,
    read road_ambush: Signal<{ read route_id: number, read pos: vector, read bandit_count: number }, "road_ambush">,
    read actor_spotted: Signal<{ read observer: Actor, read target: Actor, read visibility: number }, "actor_spotted">,
    read sound_heard: Signal<{ read observer: Actor, read origin: vector, read kind: string, read loudness: number }, "sound_heard">,
    read affordance_claimed: Signal<{ read actor: Actor, read target: Entity, read slot: number }, "affordance_claimed">,
    read affordance_result: Signal<{ read key: string, read operation: string, read outcome: string, read current: boolean, read slot: number, read actor: Actor?, read object: Entity? }, "affordance_result", { key: string }>,
    read director_beat: Signal<{ read tick: Ticks, read tension: number, read phase: string }, "director_beat">,
    read field_reaction: Signal<{ read reaction: string, read caster: Actor, read origin: vector }, "field_reaction", { reaction: string }?>,
    read barrier_break: Signal<{ read barrier: Entity, read breaker: Actor?, read pos: vector }, "barrier_break">,
    read circuit_triggered: Signal<{ read circuit_id: number, read origin: vector, read power: number }, "circuit_triggered">,
    read sensor_witness: Signal<{ read sensor: Entity, read subject: Actor, read fact: FactId }, "sensor_witness">,
    read trade_closed: Signal<{ read buyer: Actor, read seller: Actor, read catalyst: ObjectId, read market: number }, "trade_closed">,
    read convoy_arrived: Signal<{ read convoy_id: number, read district_id: number, read cargo_value: number }, "convoy_arrived">,
    read contract_settled: Signal<{ read contract_id: ContractId, read issuer: CitizenId, read payout: CurrencyQ16 }, "contract_settled">,
    read contract_result: Signal<{ read key: string, read outcome: string, read contract: ContractId?, read tick: Ticks }, "contract_result", { key: string }>,
    read shift_complete: Signal<{ read worker: CitizenId, read enterprise_id: number, read wage: number }, "shift_complete">,
    read service_ticket_ordered: Signal<{ read ticket_id: ServiceTicketId, read customer: CitizenId, read enterprise_id: number }, "service_ticket_ordered">,
    read harvest: Signal<{ read plot_id: number, read crop_key: string, read yield_qty: number }, "harvest">,
    read outbreak: Signal<{ read zone_id: number, read pathogen_key: string, read severity: number }, "outbreak">,
    read storylet_fired: Signal<{ read storylet_key: string, read district_id: number }, "storylet_fired">,
    read festival_event: Signal<{ read festival_key: string, read district_id: number, read phase: string }, "festival_event">,
    read vignette_event: Signal<{ read vignette_key: string, read pos: vector }, "vignette_event">,
    read lair_invader_escaped: Signal<{ read lair_id: number, read invader: Actor }, "lair_invader_escaped">,
    read social_act: Signal<{ read actor: CitizenId, read target: CitizenId, read act_key: string }, "social_act">,
    read fact_learned: Signal<{ read fact: FactId, read citizen: CitizenId, read key: string?, read kind_id: number }, "fact_learned", { key: string?, kind_id: number? }?>,
    read milestone: Signal<{ read citizen: CitizenId, read milestone_key: string }, "milestone">,
    read citizen_born: Signal<{ read citizen: CitizenId, read district_id: number }, "citizen_born">,
    read citizen_died: Signal<{ read citizen: CitizenId, read cause: string }, "citizen_died">,
    read offer_received: Signal<{ read from: CitizenId, read to: CitizenId, read kind: string }, "offer_received">,
    read dispatch_arrived: Signal<{ read dispatch_id: number, read recipient: CitizenId }, "dispatch_arrived">,
    read tether_broken: Signal<{ read citizen_a: CitizenId, read citizen_b: CitizenId, read reason: string }, "tether_broken">,
    read docket_enacted: Signal<{ read polity_id: number, read docket_id: number, read passed: boolean }, "docket_enacted">,
    read kuran_cascade: Signal<{ read polity_id: number, read district_id: number, read intensity: number }, "kuran_cascade">,
    read crisis_escalated: Signal<{ read polity_id: number, read crisis_id: number, read stage: number }, "crisis_escalated">,
    read war_declared: Signal<{ read aggressor_polity: number, read defender_polity: number }, "war_declared">,
    read district_flipped: Signal<{ read district_id: number, read prev_polity: number, read new_polity: number }, "district_flipped">,
    read mandate_issued: Signal<{ read polity_id: number, read mandate_id: number, read kind: string }, "mandate_issued">,
    read spy_caught: Signal<{ read polity_id: number, read spy: CitizenId }, "spy_caught">,
    read coup_triggered: Signal<{ read polity_id: number, read scheme_id: number, read leader: CitizenId }, "coup_triggered">,
    read warrant_issued: Signal<{ read polity_id: number, read suspect: CitizenId, read charge_key: string, read warrant: WarrantId }, "warrant_issued">,
    read evidence_verdict: Signal<{ read session_id: number, read suspect: CitizenId, read strength: number }, "evidence_verdict">,
    read trial_verdict: Signal<{ read polity_id: number, read defendant: CitizenId, read guilty: boolean }, "trial_verdict">,
    read org_vote: Signal<{ read org_id: number, read motion_id: number, read passed: boolean }, "org_vote">,
    read phase: Signal<{ read actor: Actor, read phase: number, read health: number }, "phase">,
    read move: Signal<{ read actor: Actor, read move_key: string, read state: string }, "move">,
    read hit: Signal<{ read attacker: Actor, read target: Actor, read damage: number, read kind: string }, "hit">,
    read defeat: Signal<{ read actor: Actor, read killer: Actor? }, "defeat">,
    read move_window: Signal<{ read actor: Actor, read move_key: string, read window: string }, "move_window">,
    read projectile_hit: Signal<{ read projectile: Entity, read shooter: Actor, read target: Entity | Actor, read pos: vector }, "projectile_hit">,
    read parry_deflect: Signal<{ read defender: Actor, read attacker: Actor, read poise_refund: number }, "parry_deflect">,
    read parry_clash: Signal<{ read actor_a: Actor, read actor_b: Actor, read clash_key: string }, "parry_clash">,
    read guard_break: Signal<{ read defender: Actor, read attacker: Actor }, "guard_break">,
    read status_changed: Signal<{ read actor: Actor, read status_key: string, read stacks: number }, "status_changed">,
    read threat_leader_changed: Signal<{ read actor: Actor, read leader: Actor? }, "threat_leader_changed">,
    read boss_phase: Signal<{ read boss: Actor, read phase: number, read health_ratio: number }, "boss_phase">,
    read squad_rout: Signal<{ read squad_id: SquadId, read leader: Actor? }, "squad_rout">,
    read turn_start: Signal<{ read actor: Actor, read turn_index: number, read ap: number }, "turn_start">,
    read dungeon_floor_ready: Signal<{ read dungeon_key: string, read depth: number, read commit_tick: Ticks }, "dungeon_floor_ready">,
    read item_synthesized: Signal<{ read actor: Actor, read item: ObjectId, read recipe_key: string }, "item_synthesized">,
    read loot_rolled: Signal<{ read actor: Actor, read table_key: string, read rarity: string }, "loot_rolled">,
    read fish_hooked: Signal<{ read actor: Actor, read species_key: string, read weight_g: number }, "fish_hooked">,
    read contraption_state: Signal<{ read contraption: Entity, read state: string }, "contraption_state">,
    read dialogue_start: Signal<{ read session_id: number, read speaker: CitizenId, read graph_key: string }, "dialogue_start">,
    read dialogue_choice: Signal<{ read node: string, read speaker: CitizenId, read choice: string, read quest: QuestId? }, "dialogue_choice">,
    read skill_check_rolled: Signal<{ read session_id: number, read skill_key: string, read passed: boolean, read margin: number }, "skill_check_rolled">,
    read dialogue_end: Signal<{ read session_id: number, read speaker: CitizenId, read outcome: string }, "dialogue_end">,
    read quest_started: Signal<{ read quest: QuestId, read key: string }, "quest_started", { key: string }?>,
    read objective_changed: Signal<{ read quest: QuestId, read objective: string, read outcome: string }, "objective_changed", { key: string }?>,
    read quest_completed: Signal<{ read quest: QuestId, read key: string }, "quest_completed", { key: string }?>,
    read quest_failed: Signal<{ read quest: QuestId, read key: string, read reason: string? }, "quest_failed", { key: string }?>,
    read anomaly_spotted: Signal<{ read observer: Actor, read subject: Actor, read pos: vector }, "anomaly_spotted">,
    read disguise_blown: Signal<{ read actor: Actor, read witness: Actor }, "disguise_blown">,
    read stealth_spotted: Signal<{ read observer: Actor, read target: Actor, read alert_level: AlertLevel }, "stealth_spotted">,
    read trespass: Signal<{ read actor: Actor, read zone_id: number, read severity: number }, "trespass">,
    read trap_triggered: Signal<{ read trap: Entity, read victim: Actor, read pos: vector }, "trap_triggered">,
    read heist_alert_changed: Signal<{ read zone_id: number, read prev_level: AlertLevel, read level: AlertLevel }, "heist_alert_changed">,
    read time_volume_thaw: Signal<{ read origin: vector, read radius: number, read caster: Actor }, "time_volume_thaw">,
    read summon_rebelled: Signal<{ read summon: Actor, read caster: Actor }, "summon_rebelled">,
    read scry_detected: Signal<{ read probe: Entity, read detector: Actor }, "scry_detected">,
    read curse_triggered: Signal<{ read target: Actor, read curse_key: string }, "curse_triggered">,
    read threat_stage_changed: Signal<{ read clock_key: string, read stage: number }, "threat_stage_changed">,
    read circle_scuffed: Signal<{ read circle: Entity, read actor: Actor }, "circle_scuffed">,
    read anomaly_triggered: Signal<{ read anomaly: Entity, read subject: Actor, read pos: vector }, "anomaly_triggered">,
    read patron_edict: Signal<{ read patron_key: string, read actor: Actor, read edict_key: string }, "patron_edict">,
    read mount_change: Signal<{ read rider: Actor, read mount: Actor?, read seat: number }, "mount_change">,
    read mount_result: Signal<{ read key: string, read operation: string, read outcome: string, read current: boolean, read seat: number, read rider: Actor?, read mount: Actor? }, "mount_result", { key: string }>,
    read pet_event: Signal<{ read owner: Actor, read pet: Actor, read kind: string }, "pet_event">,
    read tame_complete: Signal<{ read rider: Actor, read mount: Actor }, "tame_complete">,
    read vehicle_enter: Signal<{ read actor: Actor, read vehicle: Entity, read seat: number }, "vehicle_enter">,
    read vehicle_exit: Signal<{ read actor: Actor, read vehicle: Entity, read seat: number }, "vehicle_exit">,
    read vehicle_impact: Signal<{ read vehicle: Entity, read impulse: NewtonSeconds, read pos: vector }, "vehicle_impact">,
    read hitch_broken: Signal<{ read lead: Entity, read trailer: Entity }, "hitch_broken">,
    read platform_board: Signal<{ read actor: Actor, read platform: Entity }, "platform_board">,
    read platform_leave: Signal<{ read actor: Actor, read platform: Entity }, "platform_leave">,
    read water_entry: Signal<{ read entity: Entity | Actor, read pos: vector, read speed: MetersPerSec }, "water_entry">,
    read traversal_chain: Signal<{ read actor: Actor, read chain_len: number }, "traversal_chain">,
    read coop_action_rpc: Signal<{ read key: string, read slot: PlayerSlotId, read variant: string? }, "coop_action_rpc">,
    read coop_vote_started: Signal<{ read vote_id: number, read kind: string, read initiator: PlayerSlotId }, "coop_vote_started">,
    read coop_vote_resolved: Signal<{ read vote_id: number, read passed: boolean }, "coop_vote_resolved">,
    read coop_ping: Signal<{ read slot: PlayerSlotId, read pos: vector, read kind: string }, "coop_ping">,
    read coop_resync: Signal<{ read tick: Ticks, read reason: string }, "coop_resync">,
    read coop_roster_changed: Signal<{ read player_count: number, read joined_slot: PlayerSlotId?, read left_slot: PlayerSlotId? }, "coop_roster_changed">,
    read action_pressed: Signal<{ read key: string, read slot: PlayerSlotId, read charge: number? }, "action_pressed">,
    read ugc_pawn_hired: Signal<{ read pawn: Actor, read hirer: PlayerSlotId, read asset_key: string }, "ugc_pawn_hired">,
    read ugc_pawn_returned: Signal<{ read pawn: Actor, read asset_key: string, read ticks_served: Ticks }, "ugc_pawn_returned">,
    read ugc_blueprint_imported: Signal<{ read asset_key: string, read slot: number }, "ugc_blueprint_imported">,
    read ugc_book_imported: Signal<{ read asset_key: string, read document: ObjectId }, "ugc_book_imported">,
    read item_added: Signal<{ read owner: Actor | Entity, read item: ObjectId, read slot: number, read count: number }, "item_added">,
    read item_removed: Signal<{ read owner: Actor | Entity, read item: ObjectId, read slot: number, read count: number }, "item_removed">,
    read item_equipped: Signal<{ read owner: Actor, read item: ObjectId, read equip_slot: string }, "item_equipped">,
    read inventory_full: Signal<{ read owner: Actor | Entity, read item_key: string }, "inventory_full">,
    read anim_window: Signal<{ read actor: Actor, read window: string, read active: boolean, read tick: Ticks }, "anim_window", { window: string }?>,
    read joint_result: Signal<{ read key: string, read outcome: string, read joint: JointHandle?, read tick: Ticks }, "joint_result", { key: string }>,
    read force_field_result: Signal<{ read key: string, read outcome: string, read field: ForceFieldHandle?, read tick: Ticks }, "force_field_result", { key: string }>,
    read pre_step: Signal<{ read tick: Ticks, read dt_s: Seconds }, "pre_step">,
    read post_step: Signal<{ read tick: Ticks, read active_bodies: number, read contact_count: number }, "post_step">,
    read contact_enter: Signal<{ read body_a: Entity, read body_b: Entity, read point: vector, read normal: vector, read impulse_ns: NewtonSeconds, read mat_a: number, read mat_b: number }, "contact_enter", { layer_mask: CollisionMask?, min_impulse_ns: NewtonSeconds? }?>,
    read contact_stay: Signal<{ read body_a: Entity, read body_b: Entity, read point: vector, read normal: vector, read impulse_ns: NewtonSeconds }, "contact_stay", { layer_mask: CollisionMask?, min_impulse_ns: NewtonSeconds? }?>,
    read contact_exit: Signal<{ read body_a: Entity, read body_b: Entity }, "contact_exit", { layer_mask: CollisionMask? }?>,
    read sensor_stay: Signal<{ read sensor: SensorVolume, read other: Entity | Actor }, "sensor_stay", { sensor_tag: string?, layer_mask: CollisionMask? }?>,
    read destructible_damaged: Signal<{ read entity: Entity, read pos: vector, read impulse_ns: NewtonSeconds, read remaining_integrity: Norm01, read detached_mask: BitMask64<number> }, "destructible_damaged", { tag: string? }?>,
    read character_landed: Signal<{ read actor: Actor, read impact_speed: MetersPerSec, read ground_normal: vector, read support: Entity?, read surface_mat: number }, "character_landed">,
    read wheel_skid: Signal<{ read vehicle: Entity, read wheel_idx: number, read slip_ratio: number, read pos: vector, read surface_mat: number }, "wheel_skid", { min_slip: number? }?>,
    read submerged_changed: Signal<{ read entity: Entity | Actor, read submerged: boolean, read depth_m: Meters, read pos: vector }, "submerged_changed">,
    read body_result: Signal<{ read key: string, read outcome: string, read body: RigidBody?, read tick: Ticks }, "body_result", { key: string }>,
    read sensor_result: Signal<{ read key: string, read outcome: string, read sensor: SensorVolume?, read tick: Ticks }, "sensor_result", { key: string }>,
    read time_skip_complete: Signal<{ read delta_ticks: Ticks, read cuts_run: number, read days_elapsed: SimDays, read mode: TimeSkipMode }, "time_skip_complete", { min_days: SimDays? }?>,
    read worldforge_epoch: Signal<{ read epoch_id: number, read year: SimYears, read seed_lo: number, read polity_count: number, read citizen_count: number }, "worldforge_epoch", { epoch_id: number? }?>,
    read price_shock: Signal<{ read district_id: DistrictId, read commodity_id: number, read old_price_q16: CurrencyQ16, read new_price_q16: CurrencyQ16, read delta_bps: Bps }, "price_shock", { district_id: DistrictId?, commodity_id: number?, min_bps: Bps? }?>,
    read market_cleared: Signal<{ read district_id: DistrictId, read trades_count: number, read volume_q16: CurrencyQ16, read dirty_mask_lo: number }, "market_cleared", { district_id: DistrictId? }?>,
    read tariff_changed: Signal<{ read polity_id: PolityId, read district_id: DistrictId, read commodity_id: number, read old_bps: Bps, read new_bps: Bps }, "tariff_changed", { polity_id: PolityId?, district_id: DistrictId? }?>,
    read enterprise_status: Signal<{ read enterprise: EnterpriseId, read district_id: DistrictId, read state: string, read balance_q16: CurrencyQ16 }, "enterprise_status", { district_id: DistrictId?, state: string? }?>,
    read biosphere_shift: Signal<{ read zone: ZoneHandle, read species_id: number, read biomass_q8: Q8, read carrying_cap_q8: Q8, read cause: string }, "biosphere_shift", { zone: ZoneHandle?, species_id: number? }?>,
    read migration_wave: Signal<{ read from_district: DistrictId, read to_district: DistrictId, read count: number, read reason: string }, "migration_wave", { from_district: DistrictId?, to_district: DistrictId? }?>,
    read routine_changed: Signal<{ read citizen: CitizenId, read prev_activity: RoutineActivity, read next_activity: RoutineActivity, read venue: VenueId? }, "routine_changed", { district_id: DistrictId?, next_activity: RoutineActivity? }?>,
    read governor_lod_changed: Signal<{ read citizen: CitizenId, read prev_tier: number, read next_tier: number, read district_id: DistrictId }, "governor_lod_changed", { next_tier: number? }?>,
    read fact_result: Signal<{ read key: string, read outcome: string, read fact: FactId?, read tick: Ticks }, "fact_result", { key: string }>,
    read rumor_spread: Signal<{ read fact: FactId, read speaker: CitizenId, read listener: CitizenId, read district_id: DistrictId, read confidence_q15: Q15 }, "rumor_spread", { district_id: DistrictId?, min_conf_q15: Q15? }?>,
    read edge_threshold: Signal<{ read citizen_a: CitizenId, read citizen_b: CitizenId, read axis_id: number, read value_q15: AxisQ15, read status: SocialStatus }, "edge_threshold", { axis_id: number?, status: SocialStatus? }?>,
    read memory_formed: Signal<{ read citizen: CitizenId, read template_id: number, read tag_mask: number, read importance_q8: Q8 }, "memory_formed", { tag_mask: number?, min_importance: Q8? }?>,
    read household_changed: Signal<{ read household: HouseholdId, read citizen: CitizenId, read change: string }, "household_changed", { change: string? }?>,
    read fact_retracted: Signal<{ read root_fact: FactId, read district_id: DistrictId, read reason: string }, "fact_retracted", { district_id: DistrictId? }?>,
    read treaty_changed: Signal<{ read polity_a: PolityId, read polity_b: PolityId, read kind: TreatyKind, read state: string, read stress_q8: Q8 }, "treaty_changed", { polity_a: PolityId?, kind: TreatyKind?, state: string? }?>,
    read law_enacted: Signal<{ read polity_id: PolityId, read rule_id: number, read modality: LawModality, read statute: string }, "law_enacted", { polity_id: PolityId?, modality: LawModality? }?>,
    read election_resolved: Signal<{ read polity_id: PolityId, read organ_id: number, read winner: CitizenId?, read turnout_bps: Bps }, "election_resolved", { polity_id: PolityId? }?>,
    read rebellion_started: Signal<{ read polity_id: PolityId, read district_id: DistrictId, read faction_bloc_id: number, read clout_q16: number }, "rebellion_started", { polity_id: PolityId?, district_id: DistrictId? }?>,
    read emergent_spawned: Signal<{ read quest: QuestId, read template_key: string, read district_id: DistrictId, read sponsor: CitizenId? }, "emergent_spawned", { template_key: string?, district_id: DistrictId? }?>,
    read emergent_result: Signal<{ read key: string, read outcome: string, read quest: QuestId?, read tick: Ticks }, "emergent_result", { key: string }>,
    read calendar_vote_started: Signal<{ read vote_id: number, read initiator: PlayerSlotId, read days: SimDays, read mode: TimeSkipMode }, "calendar_vote_started">,
    read calendar_vote_resolved: Signal<{ read vote_id: number, read passed: boolean, read days_applied: SimDays }, "calendar_vote_resolved">,
    read permission_epoch_changed: Signal<{ read epoch: number, read slot: PlayerSlotId, read revoked: boolean }, "permission_epoch_changed">,
    read checkpoint_completed: Signal<{ read save_gen: number, read tick: Ticks, read dirty_bytes: number }, "checkpoint_completed">,
    read migration_applied: Signal<{ read from_ver: number, read to_ver: number, read schema_key: string }, "migration_applied">,
    read schedule_transition: Signal<{ read event_key: string, read active: boolean, read sim_day: SimDays }, "schedule_transition", { event_key: string? }?>,
    read wfc_solve_ready: Signal<{ read session: WfcSessionHandle, read ruleset_key: string, read cell_count: number, read commit_tick: Ticks, read solvable: boolean }, "wfc_solve_ready">,
    read settlement_stamped: Signal<{ read polity_id: PolityId, read blueprint_key: string, read origin: vector, read building_count: number, read commit_tick: Ticks }, "settlement_stamped">,
    read lightning_strike: Signal<{ read strike_id: number, read pos: vector, read intensity: Norm01, read thunder_delay_ticks: Ticks }, "lightning_strike">,
    read swarm_event: Signal<{ read swarm: SwarmHandle, read kind: SwarmCmdKind, read alive_count: number, read centroid: vector }, "swarm_event">,
    read anatomy_broken: Signal<{ read creature: Actor, read zone_id: number, read breaker: Actor?, read pos: vector }, "anatomy_broken">,
    read nav_cut_result: Signal<{ read key: string, read handle: NavCutHandle?, read status: NavTileStatus, read error: SapphireError? }, "nav_cut_result", { key: string }>,
    read goal_reached: Signal<{ read actor: Actor, read goal_pos: vector, read blocked: boolean }, "goal_reached">,
    read tile_rebuilt: Signal<{ read tile_x: number, read tile_z: number, read status: NavTileStatus, read active_cuts: number }, "tile_rebuilt">,
    read perception_alert: Signal<{ read observer: Actor, read target: Actor, read sense: SenseKind, read vocal_band: VocalBand, read alert: AlertLevel }, "perception_alert">,
    read Actor: {
        read anim_window: Signal<{ read actor: Actor, read window: string, read active: boolean, read tick: Ticks }, "anim_window", { window: string }?>,
        read breakthrough: Signal<{ read actor: Actor, read prev_tier: number, read tier: number }, "breakthrough">,
        read condition_changed: Signal<{ read actor: Actor, read condition_key: string, read severity: number }, "condition_changed">,
        read evolution: Signal<{ read actor: Actor, read form_key: string }, "evolution">,
        read thermoreg_band: Signal<{ read actor: Actor, read band: string, read temp_q8: number }, "thermoreg_band">,
    },
    read Ai: {
        read actor_spotted: Signal<{ read observer: Actor, read target: Actor, read visibility: number }, "actor_spotted">,
        read affordance_claimed: Signal<{ read actor: Actor, read target: Entity, read slot: number }, "affordance_claimed">,
        read affordance_result: Signal<{ read key: string, read operation: string, read outcome: string, read current: boolean, read slot: number, read actor: Actor?, read object: Entity? }, "affordance_result", { key: string }>,
        read director_beat: Signal<{ read tick: Ticks, read tension: number, read phase: string }, "director_beat">,
        read perception_alert: Signal<{ read observer: Actor, read target: Actor, read sense: SenseKind, read vocal_band: VocalBand, read alert: AlertLevel }, "perception_alert">,
        read sound_heard: Signal<{ read observer: Actor, read origin: vector, read kind: string, read loudness: number }, "sound_heard">,
    },
    read Arcane: {
        read anomaly_triggered: Signal<{ read anomaly: Entity, read subject: Actor, read pos: vector }, "anomaly_triggered">,
        read circle_scuffed: Signal<{ read circle: Entity, read actor: Actor }, "circle_scuffed">,
        read curse_triggered: Signal<{ read target: Actor, read curse_key: string }, "curse_triggered">,
        read patron_edict: Signal<{ read patron_key: string, read actor: Actor, read edict_key: string }, "patron_edict">,
        read scry_detected: Signal<{ read probe: Entity, read detector: Actor }, "scry_detected">,
        read summon_rebelled: Signal<{ read summon: Actor, read caster: Actor }, "summon_rebelled">,
        read threat_stage_changed: Signal<{ read clock_key: string, read stage: number }, "threat_stage_changed">,
        read time_volume_thaw: Signal<{ read origin: vector, read radius: number, read caster: Actor }, "time_volume_thaw">,
    },
    read Combat: {
        read boss_phase: Signal<{ read boss: Actor, read phase: number, read health_ratio: number }, "boss_phase">,
        read defeat: Signal<{ read actor: Actor, read killer: Actor? }, "defeat">,
        read guard_break: Signal<{ read defender: Actor, read attacker: Actor }, "guard_break">,
        read hit: Signal<{ read attacker: Actor, read target: Actor, read damage: number, read kind: string }, "hit">,
        read move: Signal<{ read actor: Actor, read move_key: string, read state: string }, "move">,
        read move_window: Signal<{ read actor: Actor, read move_key: string, read window: string }, "move_window">,
        read parry_clash: Signal<{ read actor_a: Actor, read actor_b: Actor, read clash_key: string }, "parry_clash">,
        read parry_deflect: Signal<{ read defender: Actor, read attacker: Actor, read poise_refund: number }, "parry_deflect">,
        read phase: Signal<{ read actor: Actor, read phase: number, read health: number }, "phase">,
        read projectile_hit: Signal<{ read projectile: Entity, read shooter: Actor, read target: Entity | Actor, read pos: vector }, "projectile_hit">,
        read squad_rout: Signal<{ read squad_id: SquadId, read leader: Actor? }, "squad_rout">,
        read status_changed: Signal<{ read actor: Actor, read status_key: string, read stacks: number }, "status_changed">,
        read threat_leader_changed: Signal<{ read actor: Actor, read leader: Actor? }, "threat_leader_changed">,
        read turn_start: Signal<{ read actor: Actor, read turn_index: number, read ap: number }, "turn_start">,
    },
    read Coop: {
        read action_pressed: Signal<{ read key: string, read slot: PlayerSlotId, read charge: number? }, "action_pressed">,
        read calendar_vote_resolved: Signal<{ read vote_id: number, read passed: boolean, read days_applied: SimDays }, "calendar_vote_resolved">,
        read calendar_vote_started: Signal<{ read vote_id: number, read initiator: PlayerSlotId, read days: SimDays, read mode: TimeSkipMode }, "calendar_vote_started">,
        read coop_action_rpc: Signal<{ read key: string, read slot: PlayerSlotId, read variant: string? }, "coop_action_rpc">,
        read coop_ping: Signal<{ read slot: PlayerSlotId, read pos: vector, read kind: string }, "coop_ping">,
        read coop_resync: Signal<{ read tick: Ticks, read reason: string }, "coop_resync">,
        read coop_roster_changed: Signal<{ read player_count: number, read joined_slot: PlayerSlotId?, read left_slot: PlayerSlotId? }, "coop_roster_changed">,
        read coop_vote_resolved: Signal<{ read vote_id: number, read passed: boolean }, "coop_vote_resolved">,
        read coop_vote_started: Signal<{ read vote_id: number, read kind: string, read initiator: PlayerSlotId }, "coop_vote_started">,
        read permission_epoch_changed: Signal<{ read epoch: number, read slot: PlayerSlotId, read revoked: boolean }, "permission_epoch_changed">,
    },
    read Craft: {
        read contraption_state: Signal<{ read contraption: Entity, read state: string }, "contraption_state">,
        read dungeon_floor_ready: Signal<{ read dungeon_key: string, read depth: number, read commit_tick: Ticks }, "dungeon_floor_ready">,
        read fish_hooked: Signal<{ read actor: Actor, read species_key: string, read weight_g: number }, "fish_hooked">,
        read item_synthesized: Signal<{ read actor: Actor, read item: ObjectId, read recipe_key: string }, "item_synthesized">,
        read loot_rolled: Signal<{ read actor: Actor, read table_key: string, read rarity: string }, "loot_rolled">,
        read wfc_solve_ready: Signal<{ read session: WfcSessionHandle, read ruleset_key: string, read cell_count: number, read commit_tick: Ticks, read solvable: boolean }, "wfc_solve_ready">,
    },
    read Economy: {
        read contract_result: Signal<{ read key: string, read outcome: string, read contract: ContractId?, read tick: Ticks }, "contract_result", { key: string }>,
        read contract_settled: Signal<{ read contract_id: ContractId, read issuer: CitizenId, read payout: CurrencyQ16 }, "contract_settled">,
        read convoy_arrived: Signal<{ read convoy_id: number, read district_id: number, read cargo_value: number }, "convoy_arrived">,
        read enterprise_status: Signal<{ read enterprise: EnterpriseId, read district_id: DistrictId, read state: string, read balance_q16: CurrencyQ16 }, "enterprise_status", { district_id: DistrictId?, state: string? }?>,
        read harvest: Signal<{ read plot_id: number, read crop_key: string, read yield_qty: number }, "harvest">,
        read market_cleared: Signal<{ read district_id: DistrictId, read trades_count: number, read volume_q16: CurrencyQ16, read dirty_mask_lo: number }, "market_cleared", { district_id: DistrictId? }?>,
        read price_shock: Signal<{ read district_id: DistrictId, read commodity_id: number, read old_price_q16: CurrencyQ16, read new_price_q16: CurrencyQ16, read delta_bps: Bps }, "price_shock", { district_id: DistrictId?, commodity_id: number?, min_bps: Bps? }?>,
        read service_ticket_ordered: Signal<{ read ticket_id: ServiceTicketId, read customer: CitizenId, read enterprise_id: number }, "service_ticket_ordered">,
        read shift_complete: Signal<{ read worker: CitizenId, read enterprise_id: number, read wage: number }, "shift_complete">,
        read tariff_changed: Signal<{ read polity_id: PolityId, read district_id: DistrictId, read commodity_id: number, read old_bps: Bps, read new_bps: Bps }, "tariff_changed", { polity_id: PolityId?, district_id: DistrictId? }?>,
        read trade_closed: Signal<{ read buyer: Actor, read seller: Actor, read catalyst: ObjectId, read market: number }, "trade_closed">,
    },
    read Entity: {
        read document_published: Signal<{ read document: ObjectId, read district_id: number, read author: CitizenId }, "document_published">,
        read item_transferred: Signal<{ read item: ObjectId, read from: Actor | Entity, read to: Actor | Entity, read mode: string }, "item_transferred">,
        read manual_carry_changed: Signal<{ read actor: Actor, read target: Entity?, read carrying: boolean }, "manual_carry_changed">,
        read sdf_carved: Signal<{ read origin: vector, read radius: number, read material_id: number }, "sdf_carved">,
    },
    read Fields: {
        read barrier_break: Signal<{ read barrier: Entity, read breaker: Actor?, read pos: vector }, "barrier_break">,
        read circuit_triggered: Signal<{ read circuit_id: number, read origin: vector, read power: number }, "circuit_triggered">,
        read field_reaction: Signal<{ read reaction: string, read caster: Actor, read origin: vector }, "field_reaction", { reaction: string }?>,
        read sensor_witness: Signal<{ read sensor: Entity, read subject: Actor, read fact: FactId }, "sensor_witness">,
    },
    read Inventory: {
        read inventory_full: Signal<{ read owner: Actor | Entity, read item_key: string }, "inventory_full">,
        read item_added: Signal<{ read owner: Actor | Entity, read item: ObjectId, read slot: number, read count: number }, "item_added">,
        read item_equipped: Signal<{ read owner: Actor, read item: ObjectId, read equip_slot: string }, "item_equipped">,
        read item_removed: Signal<{ read owner: Actor | Entity, read item: ObjectId, read slot: number, read count: number }, "item_removed">,
    },
    read LiveOps: {
        read schedule_transition: Signal<{ read event_key: string, read active: boolean, read sim_day: SimDays }, "schedule_transition", { event_key: string? }?>,
    },
    read Living: {
        read biosphere_shift: Signal<{ read zone: ZoneHandle, read species_id: number, read biomass_q8: Q8, read carrying_cap_q8: Q8, read cause: string }, "biosphere_shift", { zone: ZoneHandle?, species_id: number? }?>,
        read festival_event: Signal<{ read festival_key: string, read district_id: number, read phase: string }, "festival_event">,
        read governor_lod_changed: Signal<{ read citizen: CitizenId, read prev_tier: number, read next_tier: number, read district_id: DistrictId }, "governor_lod_changed", { next_tier: number? }?>,
        read lair_invader_escaped: Signal<{ read lair_id: number, read invader: Actor }, "lair_invader_escaped">,
        read migration_wave: Signal<{ read from_district: DistrictId, read to_district: DistrictId, read count: number, read reason: string }, "migration_wave", { from_district: DistrictId?, to_district: DistrictId? }?>,
        read outbreak: Signal<{ read zone_id: number, read pathogen_key: string, read severity: number }, "outbreak">,
        read routine_changed: Signal<{ read citizen: CitizenId, read prev_activity: RoutineActivity, read next_activity: RoutineActivity, read venue: VenueId? }, "routine_changed", { district_id: DistrictId?, next_activity: RoutineActivity? }?>,
        read storylet_fired: Signal<{ read storylet_key: string, read district_id: number }, "storylet_fired">,
        read vignette_event: Signal<{ read vignette_key: string, read pos: vector }, "vignette_event">,
    },
    read Mounts: {
        read anatomy_broken: Signal<{ read creature: Actor, read zone_id: number, read breaker: Actor?, read pos: vector }, "anatomy_broken">,
        read mount_change: Signal<{ read rider: Actor, read mount: Actor?, read seat: number }, "mount_change">,
        read mount_result: Signal<{ read key: string, read operation: string, read outcome: string, read current: boolean, read seat: number, read rider: Actor?, read mount: Actor? }, "mount_result", { key: string }>,
        read pet_event: Signal<{ read owner: Actor, read pet: Actor, read kind: string }, "pet_event">,
        read swarm_event: Signal<{ read swarm: SwarmHandle, read kind: SwarmCmdKind, read alive_count: number, read centroid: vector }, "swarm_event">,
        read tame_complete: Signal<{ read rider: Actor, read mount: Actor }, "tame_complete">,
    },
    read Narrative: {
        read dialogue_choice: Signal<{ read node: string, read speaker: CitizenId, read choice: string, read quest: QuestId? }, "dialogue_choice">,
        read dialogue_end: Signal<{ read session_id: number, read speaker: CitizenId, read outcome: string }, "dialogue_end">,
        read dialogue_start: Signal<{ read session_id: number, read speaker: CitizenId, read graph_key: string }, "dialogue_start">,
        read skill_check_rolled: Signal<{ read session_id: number, read skill_key: string, read passed: boolean, read margin: number }, "skill_check_rolled">,
    },
    read Nav: {
        read goal_reached: Signal<{ read actor: Actor, read goal_pos: vector, read blocked: boolean }, "goal_reached">,
        read nav_cut_result: Signal<{ read key: string, read handle: NavCutHandle?, read status: NavTileStatus, read error: SapphireError? }, "nav_cut_result", { key: string }>,
        read road_ambush: Signal<{ read route_id: number, read pos: vector, read bandit_count: number }, "road_ambush">,
        read tile_rebuilt: Signal<{ read tile_x: number, read tile_z: number, read status: NavTileStatus, read active_cuts: number }, "tile_rebuilt">,
    },
    read Physics: {
        read body_result: Signal<{ read key: string, read outcome: string, read body: RigidBody?, read tick: Ticks }, "body_result", { key: string }>,
        read character_landed: Signal<{ read actor: Actor, read impact_speed: MetersPerSec, read ground_normal: vector, read support: Entity?, read surface_mat: number }, "character_landed">,
        read contact_enter: Signal<{ read body_a: Entity, read body_b: Entity, read point: vector, read normal: vector, read impulse_ns: NewtonSeconds, read mat_a: number, read mat_b: number }, "contact_enter", { layer_mask: CollisionMask?, min_impulse_ns: NewtonSeconds? }?>,
        read contact_exit: Signal<{ read body_a: Entity, read body_b: Entity }, "contact_exit", { layer_mask: CollisionMask? }?>,
        read contact_stay: Signal<{ read body_a: Entity, read body_b: Entity, read point: vector, read normal: vector, read impulse_ns: NewtonSeconds }, "contact_stay", { layer_mask: CollisionMask?, min_impulse_ns: NewtonSeconds? }?>,
        read destructible_damaged: Signal<{ read entity: Entity, read pos: vector, read impulse_ns: NewtonSeconds, read remaining_integrity: Norm01, read detached_mask: BitMask64<number> }, "destructible_damaged", { tag: string? }?>,
        read force_field_result: Signal<{ read key: string, read outcome: string, read field: ForceFieldHandle?, read tick: Ticks }, "force_field_result", { key: string }>,
        read fracture: Signal<{ read entity: Entity, read pos: vector, read energy: Joules }, "fracture">,
        read ice_breakthrough: Signal<{ read actor: Actor, read pos: vector, read load_q8: Q8 }, "ice_breakthrough">,
        read joint_break: Signal<{ read joint: JointHandle, read body_a: Entity, read body_b: Entity }, "joint_break">,
        read joint_result: Signal<{ read key: string, read outcome: string, read joint: JointHandle?, read tick: Ticks }, "joint_result", { key: string }>,
        read post_step: Signal<{ read tick: Ticks, read active_bodies: number, read contact_count: number }, "post_step">,
        read pre_step: Signal<{ read tick: Ticks, read dt_s: Seconds }, "pre_step">,
        read sensor_enter: Signal<{ read sensor: SensorVolume, read other: Entity | Actor }, "sensor_enter", { sensor_tag: string?, layer_mask: CollisionMask? }?>,
        read sensor_exit: Signal<{ read sensor: SensorVolume, read other: Entity | Actor }, "sensor_exit", { sensor_tag: string?, layer_mask: CollisionMask? }?>,
        read sensor_result: Signal<{ read key: string, read outcome: string, read sensor: SensorVolume?, read tick: Ticks }, "sensor_result", { key: string }>,
        read sensor_stay: Signal<{ read sensor: SensorVolume, read other: Entity | Actor }, "sensor_stay", { sensor_tag: string?, layer_mask: CollisionMask? }?>,
        read weld_broken: Signal<{ read body_a: Entity, read body_b: Entity, read pos: vector }, "weld_broken">,
    },
    read Politics: {
        read coup_triggered: Signal<{ read polity_id: number, read scheme_id: number, read leader: CitizenId }, "coup_triggered">,
        read crisis_escalated: Signal<{ read polity_id: number, read crisis_id: number, read stage: number }, "crisis_escalated">,
        read district_flipped: Signal<{ read district_id: number, read prev_polity: number, read new_polity: number }, "district_flipped">,
        read docket_enacted: Signal<{ read polity_id: number, read docket_id: number, read passed: boolean }, "docket_enacted">,
        read election_resolved: Signal<{ read polity_id: PolityId, read organ_id: number, read winner: CitizenId?, read turnout_bps: Bps }, "election_resolved", { polity_id: PolityId? }?>,
        read evidence_verdict: Signal<{ read session_id: number, read suspect: CitizenId, read strength: number }, "evidence_verdict">,
        read kuran_cascade: Signal<{ read polity_id: number, read district_id: number, read intensity: number }, "kuran_cascade">,
        read law_enacted: Signal<{ read polity_id: PolityId, read rule_id: number, read modality: LawModality, read statute: string }, "law_enacted", { polity_id: PolityId?, modality: LawModality? }?>,
        read mandate_issued: Signal<{ read polity_id: number, read mandate_id: number, read kind: string }, "mandate_issued">,
        read org_vote: Signal<{ read org_id: number, read motion_id: number, read passed: boolean }, "org_vote">,
        read rebellion_started: Signal<{ read polity_id: PolityId, read district_id: DistrictId, read faction_bloc_id: number, read clout_q16: number }, "rebellion_started", { polity_id: PolityId?, district_id: DistrictId? }?>,
        read settlement_stamped: Signal<{ read polity_id: PolityId, read blueprint_key: string, read origin: vector, read building_count: number, read commit_tick: Ticks }, "settlement_stamped">,
        read spy_caught: Signal<{ read polity_id: number, read spy: CitizenId }, "spy_caught">,
        read treaty_changed: Signal<{ read polity_a: PolityId, read polity_b: PolityId, read kind: TreatyKind, read state: string, read stress_q8: Q8 }, "treaty_changed", { polity_a: PolityId?, kind: TreatyKind?, state: string? }?>,
        read trial_verdict: Signal<{ read polity_id: number, read defendant: CitizenId, read guilty: boolean }, "trial_verdict">,
        read war_declared: Signal<{ read aggressor_polity: number, read defender_polity: number }, "war_declared">,
        read warrant_issued: Signal<{ read polity_id: number, read suspect: CitizenId, read charge_key: string, read warrant: WarrantId }, "warrant_issued">,
    },
    read Quest: {
        read emergent_result: Signal<{ read key: string, read outcome: string, read quest: QuestId?, read tick: Ticks }, "emergent_result", { key: string }>,
        read emergent_spawned: Signal<{ read quest: QuestId, read template_key: string, read district_id: DistrictId, read sponsor: CitizenId? }, "emergent_spawned", { template_key: string?, district_id: DistrictId? }?>,
        read objective_changed: Signal<{ read quest: QuestId, read objective: string, read outcome: string }, "objective_changed", { key: string }?>,
        read quest_completed: Signal<{ read quest: QuestId, read key: string }, "quest_completed", { key: string }?>,
        read quest_failed: Signal<{ read quest: QuestId, read key: string, read reason: string? }, "quest_failed", { key: string }?>,
        read quest_started: Signal<{ read quest: QuestId, read key: string }, "quest_started", { key: string }?>,
    },
    read Save: {
        read checkpoint_completed: Signal<{ read save_gen: number, read tick: Ticks, read dirty_bytes: number }, "checkpoint_completed">,
        read migration_applied: Signal<{ read from_ver: number, read to_ver: number, read schema_key: string }, "migration_applied">,
    },
    read Social: {
        read citizen_born: Signal<{ read citizen: CitizenId, read district_id: number }, "citizen_born">,
        read citizen_died: Signal<{ read citizen: CitizenId, read cause: string }, "citizen_died">,
        read dispatch_arrived: Signal<{ read dispatch_id: number, read recipient: CitizenId }, "dispatch_arrived">,
        read edge_threshold: Signal<{ read citizen_a: CitizenId, read citizen_b: CitizenId, read axis_id: number, read value_q15: AxisQ15, read status: SocialStatus }, "edge_threshold", { axis_id: number?, status: SocialStatus? }?>,
        read fact_learned: Signal<{ read fact: FactId, read citizen: CitizenId, read key: string?, read kind_id: number }, "fact_learned", { key: string?, kind_id: number? }?>,
        read fact_result: Signal<{ read key: string, read outcome: string, read fact: FactId?, read tick: Ticks }, "fact_result", { key: string }>,
        read fact_retracted: Signal<{ read root_fact: FactId, read district_id: DistrictId, read reason: string }, "fact_retracted", { district_id: DistrictId? }?>,
        read household_changed: Signal<{ read household: HouseholdId, read citizen: CitizenId, read change: string }, "household_changed", { change: string? }?>,
        read memory_formed: Signal<{ read citizen: CitizenId, read template_id: number, read tag_mask: number, read importance_q8: Q8 }, "memory_formed", { tag_mask: number?, min_importance: Q8? }?>,
        read milestone: Signal<{ read citizen: CitizenId, read milestone_key: string }, "milestone">,
        read offer_received: Signal<{ read from: CitizenId, read to: CitizenId, read kind: string }, "offer_received">,
        read rumor_spread: Signal<{ read fact: FactId, read speaker: CitizenId, read listener: CitizenId, read district_id: DistrictId, read confidence_q15: Q15 }, "rumor_spread", { district_id: DistrictId?, min_conf_q15: Q15? }?>,
        read social_act: Signal<{ read actor: CitizenId, read target: CitizenId, read act_key: string }, "social_act">,
        read tether_broken: Signal<{ read citizen_a: CitizenId, read citizen_b: CitizenId, read reason: string }, "tether_broken">,
    },
    read Stealth: {
        read anomaly_spotted: Signal<{ read observer: Actor, read subject: Actor, read pos: vector }, "anomaly_spotted">,
        read disguise_blown: Signal<{ read actor: Actor, read witness: Actor }, "disguise_blown">,
        read heist_alert_changed: Signal<{ read zone_id: number, read prev_level: AlertLevel, read level: AlertLevel }, "heist_alert_changed">,
        read stealth_spotted: Signal<{ read observer: Actor, read target: Actor, read alert_level: AlertLevel }, "stealth_spotted">,
        read trap_triggered: Signal<{ read trap: Entity, read victim: Actor, read pos: vector }, "trap_triggered">,
        read trespass: Signal<{ read actor: Actor, read zone_id: number, read severity: number }, "trespass">,
    },
    read Ugc: {
        read ugc_blueprint_imported: Signal<{ read asset_key: string, read slot: number }, "ugc_blueprint_imported">,
        read ugc_book_imported: Signal<{ read asset_key: string, read document: ObjectId }, "ugc_book_imported">,
        read ugc_pawn_hired: Signal<{ read pawn: Actor, read hirer: PlayerSlotId, read asset_key: string }, "ugc_pawn_hired">,
        read ugc_pawn_returned: Signal<{ read pawn: Actor, read asset_key: string, read ticks_served: Ticks }, "ugc_pawn_returned">,
    },
    read Vehicles: {
        read hitch_broken: Signal<{ read lead: Entity, read trailer: Entity }, "hitch_broken">,
        read platform_board: Signal<{ read actor: Actor, read platform: Entity }, "platform_board">,
        read platform_leave: Signal<{ read actor: Actor, read platform: Entity }, "platform_leave">,
        read submerged_changed: Signal<{ read entity: Entity | Actor, read submerged: boolean, read depth_m: Meters, read pos: vector }, "submerged_changed">,
        read traversal_chain: Signal<{ read actor: Actor, read chain_len: number }, "traversal_chain">,
        read vehicle_enter: Signal<{ read actor: Actor, read vehicle: Entity, read seat: number }, "vehicle_enter">,
        read vehicle_exit: Signal<{ read actor: Actor, read vehicle: Entity, read seat: number }, "vehicle_exit">,
        read vehicle_impact: Signal<{ read vehicle: Entity, read impulse: NewtonSeconds, read pos: vector }, "vehicle_impact">,
        read water_entry: Signal<{ read entity: Entity | Actor, read pos: vector, read speed: MetersPerSec }, "water_entry">,
        read wheel_skid: Signal<{ read vehicle: Entity, read wheel_idx: number, read slip_ratio: number, read pos: vector, read surface_mat: number }, "wheel_skid", { min_slip: number? }?>,
    },
    read World: {
        read beat: Signal<{ read tick: Ticks }, "beat">,
        read day_tick: Signal<{ read tick: Ticks, read day: number, read season: SeasonKind }, "day_tick">,
        read lightning_strike: Signal<{ read strike_id: number, read pos: vector, read intensity: Norm01, read thunder_delay_ticks: Ticks }, "lightning_strike">,
        read portal_crossed: Signal<{ read actor: Actor, read portal: PortalHandle, read src_realm: string, read dest_realm: string }, "portal_crossed">,
        read rollback: Signal<{ read tick: Ticks, read anchor_key: string, read branch_rev: number }, "rollback">,
        read season_change: Signal<{ read tick: Ticks, read prev_season: SeasonKind, read season: SeasonKind }, "season_change">,
        read time_skip_complete: Signal<{ read delta_ticks: Ticks, read cuts_run: number, read days_elapsed: SimDays, read mode: TimeSkipMode }, "time_skip_complete", { min_days: SimDays? }?>,
        read weather_change: Signal<{ read tick: Ticks, read region_id: number, read weather: string, read intensity: number }, "weather_change">,
        read worldforge_epoch: Signal<{ read epoch_id: number, read year: SimYears, read seed_lo: number, read polity_count: number, read citizen_count: number }, "worldforge_epoch", { epoch_id: number? }?>,
    },
}

-- Domain-typed views, options and nominal tag types (strict concrete schemas).
export type MetricId = number | string
export type StatuteKey = string | number
export type EvolutionOption = string
export type CurseTag = string
export type TraitTag = string
export type StatusTag = string
-- Bit index of one hurtbox of the actor, stored in iframe_hurtbox_mask (D36).
export type HurtboxMask = number
-- Signed count of 1/256 steps.
export type SignedQ8 = number
-- Set of actor slots, up to 256 on DesktopAAA. Only :to_actor_mask() makes one.
declare extern type ActorMask with end
export type QuestEvent = { read quest: QuestId }
export type MoveCancelTag = string
export type ContractView = { read id: ContractId, read active: boolean, read reward: number }
export type WarrantView = { read active: boolean, read charge: string, read severity: number, read fact_id: FactId }
export type RollbackAnchorView = { read key: string, read tick: Ticks, read valid: boolean }
export type AnchorOpts = { read label: string?, read keep_cold: boolean? }
export type MountStateView = { read mount: Actor, read seat: number }
export type CalendarView = { read era: number, read year: number, read day: number, read hour: number, read tick: Ticks }
export type RealmInfoView = { read key: string, read plane_slot: number, read gravity: number, read active: boolean }
export type WeatherView = { read kind: string, read intensity: Norm01, read wind: vector, read temp_c: number }
export type BoundsView = { read min: vector, read max: vector }
export type ParryClashEvent = { read actor_a: Actor, read actor_b: Actor, read clash_key: string }
export type StateSpecEntry = { read on_enter: string?, read on_exit: string?, read duration_ticks: Ticks?, read next: (string | { string })?, read terminal: boolean? }
export type StateMachineSpec = { read initial: string, read max_instances: number?, read states: { [string]: StateSpecEntry } }
export type TimelineSpec = { read duration_ticks: Ticks, read markers: { [string]: Ticks } }
export type DialogueSessionView = { read id: number, read speaker: CitizenId, read node: string, read active: boolean }
export type SkillRollView = { read passed: boolean, read total: number, read dc: number, read margin: number }
export type GovHookInput = { read polity_id: PolityId | number, read docket_id: number, read actor: CitizenId?, read pool: CandidatePool? }
export type GovHookResult = { read allow: boolean, read weight: number, read reason: string? }
export type FactSpec = { read kind: string, read key: string, read subject: CitizenId?, read value_i32: number? }
export type FilterOpts = { read min_score: number?, read faction: string?, read exclude_mask: BitMask64<CitizenId>? }
-- payload: palace_coup takes SchemeNode bits 0 to 4. Any other kind takes nil or 0, else invalid_arg.
export type CovertSchemeOpts = { read target_polity: PolityId?, read payload: BitMask64<any>?, read budget: number?, read duration_ticks: Ticks? }
export type HomeLedgerView = { read household: HouseholdId, read balance: number, read upkeep: number, read debt: number }
export type RoomStateView = { read unit: PropertyUnitId, read room_idx: number, read occupied: boolean, read comfort_q8: Q8 }
export type SettleDebtOpts = { read amount: number, read currency: string? }
export type ServiceTicketView = { read ticket: ServiceTicketId, read kind: string, read open: boolean, read fee: number }
export type ServiceFulfillOpts = { read quality_q8: Q8?, read tip: number? }
export type ActorSpawnOpts = { read faction: string?, read level: number?, read yaw_rad: Radians? }
export type ActorStateView = { read active: boolean, read level: number, read value: number, read label: string? }
export type NpcIntentOpts = { read priority: number?, read target: Entity | Actor?, read duration_ticks: Ticks? }
export type NpcPadView = { read pleasure: number, read arousal: number, read dominance: number }
export type ArcaneActionOpts = { read power: number?, read radius_m: Meters?, read ticks: Ticks? }
export type ArcanePactView = { read active: boolean, read patron: string, read devotion: number }
export type ArcaneProbeView = { read active: boolean, read origin: vector, read radius_m: Meters }
export type ArcaneStateView = { read active: boolean, read charge: number, read remaining_ticks: Ticks }
export type CombatActionOpts = { read power: number?, read channel: DamageChannel?, read ticks: Ticks? }
export type CombatStateView = { read active: boolean, read poise: number, read armor_q8: Q8, read frame: number }
export type TimeVoteStateView = { read active: boolean, read votes_for: number, read votes_needed: number }
export type CraftActionOpts = { read quality_floor: number?, read catalyst: ObjectId?, read count: number? }
export type CraftStateView = { read active: boolean, read progress: Norm01, read quality_q8: Q8 }
export type EconomyActionOpts = { read amount: number?, read currency: string?, read rate_q8: Q8? }
export type EconomyStateView = { read balance: number, read rate: number, read active: boolean }
export type EntityActionOpts = { read yaw_rad: Radians?, read owner: Entity | Actor?, read tag: string? }
export type EntityStateView = { read active: boolean, read mass_g: number, read wear_q8: Q8 }
export type FieldActionOpts = { read radius_m: Meters?, read delta: number?, read ticks: Ticks? }
export type FieldCircuitView = { read active: boolean, read charge: number, read threshold: number }
export type LivingActivityOpts = { read zone: ZoneHandle?, read intensity: Norm01?, read duration_ticks: Ticks? }
export type LivingStateView = { read active: boolean, read rank: number, read progress: Norm01 }
export type MountActionOpts = { read seat: number?, read speed_scale: number? }
export type MountStatusView = { read active: boolean, read stamina: Norm01, read count: number }
export type NarrativeActionOpts = { read tone: string?, read urgency: Norm01? }
export type NpcTimbreView = { read pitch: number, read cadence: number, read voice_id: string }
export type NavActionOpts = { read goal: vector?, read speed_mps: MetersPerSec?, read radius_m: Meters? }
export type NavStateView = { read active: boolean, read remaining_m: Meters, read blocked: boolean }
export type PhysicsActionOpts = { read force: number?, read damping: number?, read target: vector? }
export type PhysicsStateView = { read active: boolean, read mass_kg: Kilograms, read stress: Norm01, read normal: vector, read com: vector?, read broken: boolean?, read reaction_force_n: Newtons?, read surface_mat: string?, read ice_thickness_m: Meters?, read member_count: number? }
export type ShapeDesc = { read kind: ShapeKind, read radius_m: Meters?, read half_height_m: Meters?, read half_extents: vector?, read asset_key: string? }
export type RigidBodyDesc = { read shape: ShapeDesc, read pos: vector, read rot: Quat?, read motion_type: MotionType, read mass_kg: Kilograms?, read layer: CollisionLayer?, read mask: CollisionMask?, read ccd: CcdMode?, read material_key: string?, read gravity_factor: number?, read linear_damping: number?, read angular_damping: number? }
export type BodyInfoView = { read motion_type: MotionType, read mass_kg: Kilograms, read is_sleeping: boolean, read ccd: CcdMode, read gravity_factor: number, read linear_damping: number, read angular_damping: number, read layer: CollisionLayer, read mask: CollisionMask, read linear_vel: vector, read angular_vel: vector }
export type JointLimitsDesc = { read linear_min: vector?, read linear_max: vector?, read angular_min_deg: vector?, read angular_max_deg: vector?, read cone_half_deg: Degrees?, read twist_min_deg: Degrees?, read twist_max_deg: Degrees? }
export type JointDriveDesc = { read freq_hz: number, read damping_ratio: number, read target_pos: vector?, read target_vel: vector?, read target_angle_deg: Degrees?, read target_ang_vel: RadPerSec?, read max_force_n: Newtons?, read max_torque_nm: NewtonMeters? }
export type SensorDesc = { read shape: ShapeDesc, read pos: vector, read rot: Quat?, read tag: string, read layer_mask: CollisionMask? }
export type DestructibleInfoView = { read intact_chunks: BitMask64<number>, read integrity: Norm01, read remaining_mass_kg: Kilograms, read fractured_count: number }
export type BuoyancyProfileDesc = { read buoyancy_factor: number, read linear_drag: number, read angular_drag: number, read draft_offset_m: Meters? }
export type ForceFieldDesc = { read kind: ForceFieldKind, read pos: vector, read radius_m: Meters, read dir: vector?, read strength: Newtons, read falloff_exp: number?, read layer_mask: CollisionMask?, read duration_ticks: Ticks? }
export type PhysicsWorldStatsView = { read active_bodies: number, read sleeping_bodies: number, read contact_count: number, read island_count: number, read tier1_vehicles: number, read tier2_vehicles: number, read static_bp_epoch: number }
export type CharacterTuningDesc = { read max_slope_deg: Degrees?, read step_height_m: Meters?, read gravity_scale: number?, read push_strength_n: Newtons?, read stick_to_floor_m: Meters?, read inherit_platform_vel: boolean? }
export type WheeledControlDesc = { read throttle: number, read brake: Norm01, read handbrake: Norm01?, read steer: number, read boost: Norm01?, read gear_override: number? }
export type MotorcycleControlDesc = { read throttle: number, read brake: Norm01, read steer: number, read lean_target_deg: Degrees, read wheelie: Norm01? }
export type AircraftControlDesc = { read pitch: number, read roll: number, read yaw: number, read throttle: Norm01, read collective: number?, read flaps: Norm01? }
export type PoliticsActionOpts = { read target_polity: PolityId?, read statute: string?, read amount: number?, read actor: CitizenId? }
export type PoliticsStateView = { read active: boolean, read score: number, read count: number, read label: string? }
export type ProgressionActionOpts = { read amount: number?, read label: string? }
export type SquadOrderView = { read active: boolean, read order_key: string, read members: number }
export type SocialActionOpts = { read target: CitizenId?, read topic: string?, read intensity: Norm01? }
export type SocialOfferView = { read active: boolean, read kind: string, read accepted: boolean }
export type SocialStateView = { read active: boolean, read score: number, read count: number }
export type DistrictMacroView = { read district: DistrictId, read population: number, read prosperity_q8: Q8, read unrest_q8: Q8 }
export type StealthActionOpts = { read silent: boolean?, read duration_ticks: Ticks?, read key: string? }
export type StealthStateView = { read active: boolean, read suspicion: Norm01, read locked: boolean }
export type DoorStateView = { read open: boolean, read locked: boolean, read wedged: boolean }
export type LockStateView = { read locked: boolean, read difficulty: number, read jammed: boolean }
export type TrapStateView = { read armed: boolean, read triggered: boolean, read owner: Actor? }
export type HeistAlertView = { read level: AlertLevel, read heat: Norm01, read witnesses: number }
export type UgcActionOpts = { read key: string?, read slot: number? }
export type UgcAssetView = { read id: string, read version: number, read valid: boolean }
export type VehicleActionOpts = { read throttle: number?, read steer: number?, read brake: Norm01?, read handbrake: Norm01?, read boost: Norm01?, read trailer: Entity?, read rider: Actor?, read seat: number?, read pitch: number?, read roll: number?, read yaw: number?, read path_key: string? }
export type VehicleSpawnOpts = { read yaw_rad: Radians?, read owner: Actor?, read fuel: Norm01? }
export type VehicleStateView = { read active: boolean, read speed_mps: MetersPerSec, read integrity: Norm01, read rpm: number?, read gear: number?, read grounded: boolean?, read submerged: boolean? }
export type WorldActionOpts = { read value: number?, read label: string?, read ticks: Ticks? }
export type WorldStateView = { read active: boolean, read value: number, read tick: Ticks }
-- SapphireHostApi v5.4 Zero-GC Value Structs, SoA Tables & L4 Compute Jobs DTOs.
export type SoaTableView<T = StructRef64> = { read len: (self: SoaTableView<T>) -> number, read at: (self: SoaTableView<T>, row: number) -> T?, read find_by_id: (self: SoaTableView<T>, entity_id: number) -> T?, read lane: (self: SoaTableView<T>) -> T }
export type SoaTableInfoView = { read name: string, read capacity: number, read live_rows: number, read row_bytes: number, read rollback_tier: RollbackTier, read double_buffered: boolean }
export type SimCmdSink = { read emit: (self: SimCmdSink, target_id: number, kind: number, val0: number, val1: number, pos: vector, flags: number?) -> () }
export type JobUniforms = { [string]: number | boolean | vector }
export type SoaTableBinding<T = StructRef64> = { [string]: SoaTableView<T> }
export type SimJobOpts = { read phase: JobPhase?, read chunk: number?, read max_cmds_per_chunk_mc: number, read max_cmds_per_chunk_da: number, read order: JobOrder?, read overflow: JobOverflowPolicy?, read aot: boolean?, read after: { string }?, read confirmed_only: boolean? }
export type SimKernelFn<T = StructRef64, U = JobUniforms> = (lane: T, uniforms: U, cmds: SimCmdSink) -> ()
export type JobStatsView = { read chunks_run: number, read cmds_emitted: number, read cmds_clamped: number, read fuel_used: number, read fuel_cap: number, read quarantined_kernels: number }
export type ReduceSum<T> = { read value: T }
export type ReduceMin<T> = { read value: T }
export type ReduceMax<T> = { read value: T }
export type ReduceSumExact = { read value: number }

declare Actor: {
    read apply_buff: (actor: Actor, buff_key: string, ticks: Ticks) -> SapphireError?,
    read breakthrough: (actor: Actor, tier: number) -> SapphireError?,
    read by_role: (key: string) -> Actor?,
    read capture: (caster: Actor, target: Actor) -> SapphireError?,
    read citizen: (actor: Actor) -> CitizenId?,
    read colossal_limb_hp: (actor: Actor, limb_idx: number) -> number,
    read condition_severity: (actor: Actor, condition_key: string) -> number,
    read delta_pool: (actor: Actor, name: string, delta: number) -> SapphireError?,
    read deploy: (owner: Actor, slot: number, pos: vector) -> SapphireError?,
    read despawn: (actor: Actor) -> SapphireError?,
    read evolution_options: (actor: Actor) -> BitMask64<EvolutionOption>,
    read evolve: (actor: Actor, form_key: string) -> SapphireError?,
    read faction: (actor: Actor) -> number,
    read health: (actor: Actor) -> number,
    read incapacitation: (actor: Actor) -> ActorStateView?,
    read is_alive: (actor: Actor) -> boolean,
    read is_civilian: (actor: Actor) -> boolean,
    read is_defeated: (actor: Actor) -> boolean,
    read locomotion_mode: (actor: Actor) -> MoveMode,
    read max_health: (actor: Actor) -> number,
    read pool: (actor: Actor, name: string) -> number,
    read possess: (slot: PlayerSlotId, target: Actor) -> SapphireError?,
    read rupture_limb: (actor: Actor, limb_idx: number) -> SapphireError?,
    read set_locomotion_mode: (actor: Actor, mode: MoveMode) -> SapphireError?,
    read spawn: (def_key: string, pos: vector, opts: ActorSpawnOpts?) -> SapphireError?,
    read thermoreg: (actor: Actor) -> ActorStateView,
    read treat_condition: (actor: Actor, condition_key: string, amount: number) -> SapphireError?,
}

declare Ai: {
    read EQS_REQ_STRIDE: number,
    read EQS_SCORE_PT_STRIDE: number,
    read SENSORY_REPORT_STRIDE: number,
    read attack_token_owner: (target: Actor) -> Actor?,
    read audibility: (observer: Actor, pos: vector) -> number,
    read brain_target: (actor: Actor) -> Actor?,
    read bt_interrupt: (actor: Actor, subtree_key: string) -> SapphireError?,
    read bt_set_blackboard_f32: (actor: Actor, key: string, val: number) -> SapphireError?,
    read bt_set_blackboard_i32: (actor: Actor, key: string, val: number) -> SapphireError?,
    read director_directive: (directive_key: string, intensity: number) -> SapphireError?,
    read director_tension: () -> number,
    read emit_scent: (origin: vector, radius: number, kind: string) -> SapphireError?,
    read emit_sound: (origin: vector, radius: number, kind: string) -> SapphireError?,
    read emit_sound_band: (origin: vector, radius_m: Meters, band: VocalBand, fact_id: FactId?) -> SapphireError?,
    read eqs_best_point: (observer: Actor, query_key: string, target_pos: vector) -> vector?,
    read eqs_query: (actor: Actor, query_key: string, out_buf: buffer, max_pts: number) -> number,
    read eqs_query_batch: (req_buf: buffer, out_buf: buffer, count: number) -> number,
    read eqs_query_buf: (actor: Actor, query_key: string, out_buf: buffer, max_pts: number) -> number,
    read give_brain: (actor: Actor) -> SapphireError?,
    read light_gem_fast: (actor: Actor) -> (Norm01, ShelterClass),
    read npc_need: (citizen: CitizenId, need_key: string) -> number,
    read npc_pad: (citizen: CitizenId) -> NpcPadView,
    read perception_batch: (observers_buf: buffer, out_buf: buffer, count: number) -> number,
    read propose_npc_intent: (citizen: CitizenId, intent_key: string, opts: NpcIntentOpts?) -> SapphireError?,
    read query_smart_objects_buf: (origin: vector, radius_m: Meters, tag_hash: number, out_handles_buf: buffer, max_count: number) -> number,
    read release_attack_token: (attacker: Actor, target: Actor) -> (),
    read request_attack_token: (attacker: Actor, target: Actor, priority: number?) -> boolean,
    read reserve_affordance: (actor: Actor, target: Entity, slot: number, key: string) -> SapphireError?,
    read sense_visibility: (observer: Actor, target: Actor) -> number,
    read set_alert_level: (actor: Actor, level: AlertLevel) -> SapphireError?,
    read set_brain: (actor: Actor, brain_key: string) -> SapphireError?,
    read set_var: (actor: Actor, key: string, value: number | boolean | string) -> SapphireError?,
    read smart_object_owner: (obj: Entity, slot: number?) -> Actor?,
    read statetree_send_event: (actor: Actor, event_key: string) -> SapphireError?,
    read statetree_state_fast: (actor: Actor) -> (number, number, AlertLevel, number),
    read statetree_var: (actor: Actor, key: string) -> number | boolean | string?,
}

declare Arcane: {
    read activate: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read active_curses: (actor: Actor) -> BitMask64<CurseTag>,
    read advance_threat_clock: (clock_key: string, delta: number) -> SapphireError?,
    read blessing: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read circle_state: (caster: Actor, key: string?) -> ArcaneStateView?,
    read create_circle: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read curse: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read eject_stasis: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read enchant_item: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read enchant_state: (caster: Actor, key: string?) -> ArcaneStateView?,
    read inscribe_node: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read mind_read_result: (caster: Actor, key: string?) -> ArcaneStateView?,
    read offer_devotion: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read patron_devotion: (actor: Actor, patron_key: string) -> BitMask64<PatronTenet>,
    read probe_mind_read: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read quickdraw_slot: (caster: Actor, key: string?) -> ArcaneStateView?,
    read rope_arrow: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read scry_probe: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read scry_probe_state: (caster: Actor, probe_key: string?) -> ArcaneProbeView?,
    read scuff_node: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read spatial_quickdraw: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read stasis_container: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read stasis_state: (caster: Actor, key: string?) -> ArcaneStateView?,
    read summon_pact: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read summon_pact_info: (caster: Actor, pact_key: string?) -> ArcanePactView?,
    read threat_clock: (caster: Actor) -> number,
    read time_volume: (caster: Actor, origin: vector, radius_m: Meters, scale: number, exempt: (ActorMask | BitMask64<Actor>)?, ticks: Ticks) -> SapphireError?,
    read time_volume_scale: (caster: Actor) -> number,
    read transmute_brick: (caster: Actor, target_or_pos: Entity | Actor | vector, opts: ArcaneActionOpts?) -> SapphireError?,
    read transmute_preview: (caster: Actor, key: string?) -> ArcaneStateView?,
}

declare Character: {
    read apply_impulse: (actor: Actor, impulse: vector) -> SapphireError?,
    read dash: (actor: Actor, dir: vector, dist_m: Meters) -> SapphireError?,
    read ground_state: (actor: Actor) -> GroundStateView,
    read ground_state_fast: (actor: Actor) -> (boolean, vector, Degrees, number, Entity?, vector),
    read is_grounded: (actor: Actor) -> boolean,
    read jump: (actor: Actor, impulse_scale: Norm01?) -> SapphireError?,
    read mantle_probe: (actor: Actor, max_height_m: Meters) -> MantleProbeView?,
    read move_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read move_wish: (actor: Actor, wish_vel: vector) -> SapphireError?,
    read set_capsule: (actor: Actor, radius: Meters, height: Meters, check_clearance: boolean?) -> SapphireError?,
    read set_collision_mask: (actor: Actor, mask: CollisionMask) -> SapphireError?,
    read set_max_speed: (actor: Actor, speed_mps: MetersPerSec) -> SapphireError?,
    read set_mode: (actor: Actor, mode: MoveMode) -> SapphireError?,
    read set_tuning: (actor: Actor, opts: CharacterTuningDesc) -> SapphireError?,
    read swing_attach: (actor: Actor, anchor: vector, rope_len: Meters, stiffness: number?) -> SapphireError?,
    read swing_pump: (actor: Actor, pump_dir: vector, thrust_n: Newtons) -> SapphireError?,
    read swing_release: (actor: Actor, boost_vel: vector?) -> SapphireError?,
    read teleport_checked: (actor: Actor, pos: vector, rot: Quat?) -> SapphireError?,
    read velocity: (actor: Actor) -> vector,
    read wall_state: (actor: Actor) -> (boolean, vector, number, number),
}

declare Codex: {
    read add_annotation: (key: string) -> SapphireError?,
    read annotation_count: () -> number,
    read discover: (key: string) -> SapphireError?,
    read discovered_count: () -> number,
    read has_annotation: (key: string) -> boolean,
    read is_discovered: (key: string) -> boolean,
    read remove_annotation: (key: string) -> SapphireError?,
}

declare Combat: {
    read aoe_apply_batch: (view: BatchView | QueryBuffer64, mask: BitMask64<Actor>, spec: AoeBatchSpec) -> SapphireError?,
    read aoe_damage_and_gauge: (targets: BitMask64<Actor>, spec: AoeBatchSpec) -> SapphireError?,
    read aoe_pulse: (origin: vector, radius: number, packet: DamagePacket) -> SapphireError?,
    read apply_hitstop: (actor: Actor, ticks: Ticks) -> SapphireError?,
    read apply_status: (target: Actor, status_key: string, stacks: number, ticks: Ticks) -> SapphireError?,
    read armor_profile: (actor: Actor) -> CombatStateView,
    read boss_advance_phase: (actor: Actor, next_phase: number) -> SapphireError?,
    read boss_phase: (actor: Actor) -> number,
    read break_bar: (actor: Actor) -> number,
    read cancel_move: (actor: Actor) -> SapphireError?,
    read cleanse_status: (actor: Actor, tags: BitMask64<StatusTag>) -> SapphireError?,
    read combo_count: (actor: Actor) -> number,
    read command_squad: (leader: Actor, order: string, opts: SquadOrderOpts?) -> SapphireError?,
    read damage: (target: Actor, amount: number, kind: string?) -> SapphireError?,
    read damage_packet: (target: Actor, packet: DamagePacket) -> SapphireError?,
    read end_turn: (actor: Actor) -> SapphireError?,
    read force_move: (actor: Actor, move_key: string) -> SapphireError?,
    read give_soft_lock: (actor: Actor) -> SapphireError?,
    read interrupt_cast: (target: Actor) -> SapphireError?,
    read is_guard_broken: (actor: Actor) -> boolean,
    read lock_target: (actor: Actor) -> Actor?,
    read modify_threat: (actor: Actor, source: Actor, delta: number) -> SapphireError?,
    read move_state: (actor: Actor) -> CombatStateView,
    read on_parry_clash: (fn: (ParryClashEvent) -> ()) -> (),
    read open_cancel_window: (actor: Actor, mask: BitMask64<MoveCancelTag>, ticks: Ticks) -> SapphireError?,
    read order_siege_attack: (squad_id: number, target: Entity) -> SapphireError?,
    read parry_active: (actor: Actor) -> boolean,
    read poise: (actor: Actor) -> number,
    read poise_posture: (actor: Actor) -> number,
    read projectile_info: (proj: Entity) -> CombatStateView?,
    read queue_tactical_order: (actor: Actor, order_key: string, target: Actor?) -> SapphireError?,
    read register_damage_formula: (formula_key: string, fn: (DamagePacket) -> number) -> (),
    read remaining_ap: (actor: Actor) -> number,
    read request_clash: (a: Actor, b: Actor, clash_key: string) -> SapphireError?,
    read set_iframes: (actor: Actor, mask: BitMask64<HurtboxMask>, ticks: Ticks) -> SapphireError?,
    read set_tactical_pause: (paused: boolean) -> SapphireError?,
    read siege_info: (siege_id: number) -> CombatStateView?,
    read spawn_projectile: (caster: Actor, def_key: string, origin: vector, dir: vector) -> SapphireError?,
    read squad_info: (squad_id: SquadId | number) -> CombatStateView?,
    read stagger: (target: Actor, poise_delta: number) -> SapphireError?,
    read stance: (actor: Actor) -> string,
    read start_move: (actor: Actor, move_key: string) -> SapphireError?,
    read status_remaining: (actor: Actor, status_key: string) -> Ticks,
    read status_stacks: (actor: Actor, status_key: string) -> number,
    read swap_weapon: (actor: Actor, slot: number) -> SapphireError?,
    read tactical_mode: () -> boolean,
    read telegraph: (actor: Actor, telegraph_key: string, ticks: Ticks) -> SapphireError?,
    read top_threat: (actor: Actor) -> Actor?,
    read trigger_parry_window: (actor: Actor, ticks: Ticks) -> SapphireError?,
    read window: (actor: Actor) -> string?,
}

declare Coop: {
    read COOP_PEER_ROW_STRIDE: number,
    read active_player_count: () -> number,
    read cancel_time_vote: () -> SapphireError?,
    read is_authority: () -> boolean,
    read is_confirmed_tick: () -> boolean,
    read is_multiplayer: () -> boolean,
    read is_predicted_tick: () -> boolean,
    read player_actor: (slot: PlayerSlotId) -> Actor?,
    read player_at: (slot: PlayerSlotId) -> Actor?,
    read player_citizen: (slot: PlayerSlotId) -> CitizenId?,
    read players: () -> BitMask64<PlayerSlotId>,
    read primary_actor: () -> Actor?,
    read primary_citizen: () -> CitizenId?,
    read profile_fast: () -> (number, number, number, number),
    read read_peers_batch: (out_buf: buffer, max_peers: number) -> number,
    read request_calendar_vote: (days: SimDays, mode: TimeSkipMode) -> SapphireError?,
    read request_time_vote: (rate: number) -> SapphireError?,
    read session_limits_fast: () -> (number, number, number, Ticks),
    read slot_of: (subject: Actor | CitizenId) -> PlayerSlotId?,
    read time_control_policy: () -> TimeControlPolicy,
    read time_vote_state: () -> TimeVoteStateView?,
    read time_vote_state_fast: () -> (boolean, number, number, number, Ticks),
}

declare Craft: {
    read WFC_CELL_STRIDE: number,
    read angling_state: (actor: Actor, key: string?) -> CraftStateView?,
    read bind_socket: (actor: Actor, target_key: string, opts: CraftActionOpts?) -> SapphireError?,
    read cast_angling_line: (actor: Actor, target_key: string, opts: CraftActionOpts?) -> SapphireError?,
    read contraption_state: (actor: Actor, key: string?) -> CraftStateView?,
    read dungeon_floor: (actor: Actor, key: string?) -> CraftStateView?,
    read dungeon_room_state: (actor: Actor, key: string?) -> CraftStateView?,
    read fabricate: (actor: Actor, target_key: string, opts: CraftActionOpts?) -> SapphireError?,
    read generate_dungeon_floor: (dungeon_key: string, depth: number) -> SapphireError?,
    read loot_pity: (actor: Actor) -> number,
    read roll_loot: (actor: Actor, target_key: string, opts: CraftActionOpts?) -> SapphireError?,
    read salvage: (actor: Actor, target_key: string, opts: CraftActionOpts?) -> SapphireError?,
    read solve_wfc: (ruleset_key: string, seed: number, dims: vector, lead_ticks: Ticks?) -> (WfcSessionHandle?, SapphireError?),
    read synthesize: (actor: Actor, recipe_key: string, opts: CraftOpts?) -> ObjectId,
    read trigger_contraption: (actor: Actor, target_key: string, opts: CraftActionOpts?) -> SapphireError?,
    read wfc_result_buf: (session: WfcSessionHandle, out_buf: buffer, max_cells: number) -> number,
    read wfc_status_fast: (session: WfcSessionHandle) -> (WfcStatus, number, Ticks),
}

declare Economy: {
    read MARKET_ROW_STRIDE: number,
    read TRADE_ORDER_STRIDE: number,
    read clock_shift: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read coin_integrity: (district_id: number, key: string?) -> number,
    read complete_contract: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read contract_info: (contract_id: ContractId | number) -> ContractView?,
    read create_obligation: (district_id: number, spec: EconomyActionOpts, key: string?) -> SapphireError?,
    read debase_currency: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read dispatch_convoy: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read employment_info: (district_id: number, key: string?) -> EconomyStateView?,
    read enterprise_pnl: (district_id: number, key: string?) -> EconomyStateView?,
    read exchange_rate: (district_id: number, key: string?) -> number,
    read execute_trade: (buyer: Actor, seller: Actor, item_key: string, qty: number, unit_price: number) -> SapphireError?,
    read fulfill_service_ticket: (ticket: ServiceTicketId, opts: ServiceFulfillOpts) -> SapphireError?,
    read harvest_plot: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read hire_staff: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read home_district: (citizen: CitizenId) -> DistrictId?,
    read home_enterprise: (citizen: CitizenId) -> EnterpriseId?,
    read home_ledger: (home: HouseholdId) -> HomeLedgerView?,
    read home_unit_id: (citizen: CitizenId) -> PropertyUnitId?,
    read irrigate_plot: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read livestock_count: (district_id: number, key: string?) -> number,
    read market_price: (item_key: string, market_id: number) -> MarketRow16,
    read market_quote_fast: (district: DistrictId, commodity_id: number, mint_id: number?) -> (CurrencyQ16, CurrencyQ16, number, number, number),
    read mint_coin: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read mint_key: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read obligation_due: (contract_id: ContractId) -> number,
    read on_price_eval: (fn: (MarketRow16) -> number) -> (),
    read pack_trade_order: (buf: buffer, idx: number, actor: Handle64, district_id: number, commodity_id: number, side_flags: number, qty: number, limit_q16: CurrencyQ16, expected_gen: number, expiry_rel: Ticks, nonce: number, mint_id: number?) -> (),
    read plant_crop: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read plot_state: (district_id: number, key: string?) -> EconomyStateView?,
    read post_contract: (district_id: number, spec: EconomyActionOpts, key: string?) -> SapphireError?,
    read price_cap: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read primary_household: (citizen: CitizenId) -> HouseholdId?,
    read read_markets_batch: (keys_buf: buffer, out_buf: buffer, count: number) -> number,
    read revoke_key: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read service_ticket_info: (ticket: ServiceTicketId) -> ServiceTicketView?,
    read set_enterprise_price: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read set_tariff: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read settle_debt: (contract_id: ContractId, opts: SettleDebtOpts) -> SapphireError?,
    read submit_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read submit_orders_batch: (orders_buf: buffer, count: number) -> SapphireError?,
    read tend_livestock: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
    read tenure_owner: (district_id: number) -> number,
    read transfer_tenure: (district_id: number, spec: EconomyActionOpts) -> SapphireError?,
}

declare Entity: {
    read add_tag: (target: Entity | Actor, tag: string) -> SapphireError?,
    read apply_room_blueprint: (room_id: number, blueprint_key: string) -> SapphireError?,
    read attach_fixture: (parent: Entity, child: Entity, socket: string) -> SapphireError?,
    read bounds: (target: Entity | Actor) -> BoundsView?,
    read carry_state: (actor: Actor) -> EntityStateView?,
    read children: (parent: Entity) -> BitMask64<Entity>,
    read clean_room: ((actor: Actor, unit: PropertyUnitId, room_idx: number) -> SapphireError?) & ((actor: Actor, room_id: number) -> SapphireError?),
    read despawn: (target: Entity) -> SapphireError?,
    read fixture_children: (parent: Entity) -> BitMask64<Entity>,
    read forward: (target: Entity | Actor) -> vector,
    read has_tag: (target: Entity | Actor, tag: string) -> boolean,
    read manual_carry: (actor: Actor, target: Entity) -> SapphireError?,
    read material_props: (target: Entity) -> EntityStateView,
    read mend_garment: (actor: Actor, item: ObjectId) -> SapphireError?,
    read mint_document: (author: CitizenId, template_key: string, payload: EntityActionOpts?) -> SapphireError?,
    read nearest_concealment_fixture: (pos: vector, radius: number) -> Entity?,
    read object_core: (obj: ObjectId) -> ObjectCore,
    read object_core_fast: (obj: ObjectId) -> (number, number, Q8, number, number),
    read object_location: (obj: ObjectId) -> vector?,
    read parent: (target: Entity | Actor) -> Entity?,
    read pos: (target: Entity | Actor | RigidBody) -> vector?,
    read provenance: (obj: ObjectId) -> FactId?,
    read provenance_full: (obj: ObjectId) -> (number, number, FactId?, number, number),
    read publish_broadsheet: (district_id: number, doc: ObjectId) -> SapphireError?,
    read remove_tag: (target: Entity | Actor, tag: string) -> SapphireError?,
    read room_state: (unit: PropertyUnitId, room_idx: number) -> RoomStateView?,
    read rot: (target: Entity | Actor) -> Quat?,
    read sdf_carve: (pos: vector, radius: number, strength: number?) -> SapphireError?,
    read sdf_density: (pos: vector) -> number,
    read sdf_fill: (pos: vector, radius: number, material_key: string) -> SapphireError?,
    read set_transforms_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read soft_place: (actor: Actor, pos: vector) -> SapphireError?,
    read spawn: (def_key: string, pos: vector, opts: EntityActionOpts?) -> SapphireError?,
    read tend_hearth: (actor: Actor, fixture: Entity) -> SapphireError?,
    read transfer_object: (obj: ObjectId, dest: Actor | Entity, mode: string) -> SapphireError?,
    read transform: (target: Entity | Actor) -> TransformView,
    read vel: (target: Entity | Actor) -> vector?,
}

declare Fields: {
    read FIELD_SAMPLE_STRIDE: number,
    read SPELL_IMPULSE_CMD_STRIDE: number,
    read apply_gauge: (actor: Actor, gauge_key: string, delta_q8: SignedQ8) -> SapphireError?,
    read aura_gauge: (actor: Actor, gauge_key: string) -> Q8,
    read barrier_hp: (pos: vector) -> number,
    read brick_material: (pos: vector) -> string,
    read carve_sdf_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read chop_ice_hole: (pos: vector, field_key: string, amount: number?) -> SapphireError?,
    read circuit_state: (pos: vector, key: string?) -> FieldCircuitView?,
    read construct: (pos: vector, field_key: string, amount: number?) -> SapphireError?,
    read deplete: (pos: vector, radius_m: Meters, field_key: string, delta: number) -> SapphireError?,
    read hydrology_level: (pos: vector) -> number,
    read inject: (pos: vector, radius_m: Meters, field_key: string, delta: number) -> SapphireError?,
    read inject_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read interrupt_effect: (pos: vector, field_key: string, amount: number?) -> SapphireError?,
    read invoke_effect_graph: (pos: vector, field_key: string, amount: number?) -> SapphireError?,
    read jam_circuit: (pos: vector, field_key: string, amount: number?) -> SapphireError?,
    read pack_spell_impulse: (buf: buffer, idx: number, origin: vector, radius_m: Meters, dir_axis: vector, radial_ns: number, swirl_ns: number, falloff: number, ttl_ticks: Ticks, flags: number?) -> (),
    read sample: (pos: vector, field_key: string) -> number?,
    read sample_batch: (req_out_buf: buffer, count: number) -> number,
    read shift_water_table: (pos: vector, field_key: string, amount: number?) -> SapphireError?,
    read spawn_barrier: (pos: vector, field_key: string, amount: number?) -> SapphireError?,
    read spell_impulse: (pos: vector, field_key: string, amount: number?) -> SapphireError?,
    read submit_spell_impulses_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read suppress: (pos: vector, radius_m: Meters, field_key: string, ticks: Ticks) -> SapphireError?,
    read trigger_circuit: (pos: vector, field_key: string, amount: number?) -> SapphireError?,
}

declare Inventory: {
    read add: (owner: Actor | Entity, item: ObjectId | string, count: number?) -> SapphireError?,
    read capacity: (owner: Actor | Entity) -> number,
    read consume: (owner: Actor, item: ObjectId | string, count: number?) -> SapphireError?,
    read count: (owner: Actor | Entity, item_key: string) -> number,
    read drop: (owner: Actor | Entity, item: ObjectId, pos: vector?) -> SapphireError?,
    read equip: (owner: Actor, item: ObjectId, equip_slot: string) -> SapphireError?,
    read equipment: (owner: Actor, equip_slot: string) -> ObjectId?,
    read find_by_tag: (owner: Actor | Entity, tag: string, out_buf: buffer, max_items: number) -> number,
    read has: (owner: Actor | Entity, item_key: string, count: number?) -> boolean,
    read move_slot: (owner: Actor | Entity, from_slot: number, to_slot: number) -> SapphireError?,
    read remove: (owner: Actor | Entity, item: ObjectId | string, count: number?) -> SapphireError?,
    read slot_item: (owner: Actor | Entity, slot: number) -> ObjectId?,
    read split_stack: (owner: Actor | Entity, slot: number, count: number, dest_slot: number?) -> SapphireError?,
    read unequip: (owner: Actor, equip_slot: string) -> SapphireError?,
    read weight: (owner: Actor | Entity) -> number,
}

declare Jobs: {
    read SIM_CMD_STRIDE: number,
    read SKERNEL_HEADER_STRIDE: number,
    read CMD_DAMAGE: number,
    read CMD_IMPULSE: number,
    read CMD_STATUS: number,
    read CMD_SPAWN_FX: number,
    read define: <T, U>(name: string, opts: SimJobOpts, kernel: SimKernelFn<T, U>) -> KernelHandle64,
    read dispatch: <T, U>(kernel: KernelHandle64, uniforms: U, tables: SoaTableBinding<T>, out_buf: buffer?) -> SapphireError?,
    read dispatch_living_batch: (kernel: KernelHandle64, uniforms_buf: buffer, out_cmds_buf: buffer, max_cmds: number) -> (number, SapphireError?),
    read enqueue_s2: <T, U>(kernel: KernelHandle64, uniforms: U, tables: SoaTableBinding<T>, out_buf: buffer?) -> SapphireError?,
    read fuel_remaining: () -> number,
    read is_quarantined: (kernel: KernelHandle64) -> boolean,
    read pack_sim_cmd: (buf: buffer, index: number, target_id: number, kind: number, val0: number, val1: number, pos: vector, flags: number?) -> (),
    read reduce_max_f32: (kernel: KernelHandle64, slot: number) -> number,
    read reduce_min_f32: (kernel: KernelHandle64, slot: number) -> number,
    read reduce_sum_exact_f32: (kernel: KernelHandle64, slot: number) -> number,
    read reduce_sum_f32: (kernel: KernelHandle64, slot: number) -> number,
    read stats: () -> JobStatsView,
}

declare KernelMath: {
    read NOISE_TILE_REQ_STRIDE: number,
    read atan2: (y: number, x: number) -> Radians,
    read cos: (rad: Radians) -> number,
    read deadband: (x: number) -> number,
    read exp2: (x: number) -> number,
    read log2: (x: number) -> number,
    read noise_curl3_buf: (seed: number, in_xyz_buf: buffer, out_vec3_buf: buffer, count: number, freq_q16: Q16) -> number,
    read noise_fbm2_q16: (seed: number, x_q16: Q16, y_q16: Q16, octaves: number, lacunarity_q16: Q16, gain_q16: Q16, ridged: boolean?) -> Q16,
    read noise_fill_tile_buf: (req_buf: buffer, out_buf: buffer, tile_count: number) -> number,
    read noise_grad2_q16: (seed: number, x_q16: Q16, y_q16: Q16) -> Q16,
    read noise_grad3_q16: (seed: number, x_q16: Q16, y_q16: Q16, z_q16: Q16) -> Q16,
    read noise_hash2_u32: (seed: number, x: number, y: number) -> number,
    read noise_value2_q16: (seed: number, x_q16: Q16, y_q16: Q16) -> Q16,
    read noise_worley2_q16: (seed: number, x_q16: Q16, y_q16: Q16, metric: WorleyMetric?) -> (Q16, Q16),
    read philox_u32: (stream_id: number, entity_id: number, draw_idx: number) -> number,
    read philox_unit_f32: (stream_id: number, entity_id: number, draw_idx: number) -> Norm01,
    read rcp_sqrt: (x: number) -> number,
    read sin: (rad: Radians) -> number,
    read trunc_sat_i32: (x: number) -> number,
}

declare LiveOps: {
    read content_revision_fast: () -> (number, number, number),
    read event_schedule_active: (event_key: string) -> (boolean, SimDays),
    read feature_flag: (flag_key: string) -> boolean,
    read has_patch: (patch_key: string) -> boolean,
    read ugc_quota_fast: () -> (number, number, number),
}

declare Living: {
    read SCHEDULE_SLOT_STRIDE: number,
    read HABITAT_ROW_STRIDE: number,
    read academy_progress: (citizen: CitizenId, key: string?) -> LivingStateView?,
    read adjust_habitat: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read bind_boss_chamber: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read citizen_activity_fast: (citizen: CitizenId) -> (number, VenueId?, number),
    read credential_valid: (citizen: CitizenId, credential_key: string) -> boolean,
    read emit_crowd_shockwave: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read enroll_class: (citizen: CitizenId, opts: LivingActivityOpts) -> SapphireError?,
    read glyph_fluency: (citizen: CitizenId, script_key: string) -> Norm01,
    read guild_rank: (citizen: CitizenId, guild_key: string) -> number,
    read habitat_biomass: (zone_id: number, species_key: string) -> number,
    read hydrate_citizen: (citizen: CitizenId, opts: LivingActivityOpts?) -> SapphireError?,
    read issue_or_forge_credential: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read lair_reachability: (zone_id: number, key: string?) -> LivingStateView?,
    read outbreak_status: (zone_id: number, key: string?) -> LivingStateView?,
    read pitch_camp: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read place_lair_trap: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read publish_work: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read read_habitats_batch: (zones_buf: buffer, out_buf: buffer, count: number) -> number,
    read read_schedules_batch: (ids_buf: buffer, out_buf: buffer, count: number) -> number,
    read schedule_cohort_exception: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read set_crowd_density_bias: (zone_id: ZoneHandle | number, density_scale: Norm01) -> SapphireError?,
    read set_guild_rank: (citizen: CitizenId, guild_key: string, rank: number) -> SapphireError?,
    read stage_show: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read stock_defenders: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read submit_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read submit_subjugation_proof: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read tone_vector: (zone_id: number, key: string?) -> LivingStateView?,
    read trigger_ceremony: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read trigger_outbreak: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read trigger_storylet: (zone_id: number, spec: LivingActivityOpts) -> SapphireError?,
    read trigger_vignette: (zone_id: ZoneHandle | number, spec: LivingActivityOpts) -> SapphireError?,
    read vignette_state: (zone_id: ZoneHandle | number, key: string?) -> LivingStateView?,
    read wild_camp_state: (zone_id: number, key: string?) -> LivingStateView?,
    read world_truth_check: (zone_id: number, key: string) -> boolean,
}

declare Math: {
    read abs: (x: number) -> number,
    read atan2_q15: (y: number, x: number) -> number,
    read ceil: (x: number) -> number,
    read clamp: (x: number, lo: number, hi: number) -> number,
    read cos_q15: (angle_q15: number) -> number,
    read cross: (a: vector, b: vector) -> vector,
    read dist_sq: (a: vector, b: vector) -> number,
    read dot: (a: vector, b: vector) -> number,
    read fixed_div: (num: number, den: number) -> number,
    read floor: (x: number) -> number,
    read lerp: (a: number, b: number, t: number) -> number,
    read max: (a: number, b: number) -> number,
    read min: (a: number, b: number) -> number,
    read normalize: (v: vector) -> vector,
    read sin_q15: (angle_q15: number) -> number,
    read sqrt_f64: (x: number) -> number,
}

declare Mounts: {
    read SWARM_STATE_STRIDE: number,
    read SWARM_CMD_STRIDE: number,
    read adopt_pet: (owner: Actor, pet: Actor) -> SapphireError?,
    read anatomy_zone_fast: (creature: Actor, zone_id: number) -> (number, number, boolean),
    read bond_action: (rider: Actor, mount: Actor, action_key: string) -> SapphireError?,
    read bond_action_v2: (rider: Actor, mount: Actor, kind: MountBondKind) -> SapphireError?,
    read command_pet: (owner: Actor, pet: Actor, cmd: string) -> SapphireError?,
    read command_swarm: (owner: Actor, swarm: SwarmHandle | number, cmd: string) -> SapphireError?,
    read damage_anatomy_zone: (creature: Actor, zone_id: number, amount: number, attacker: Actor?) -> SapphireError?,
    read despawn_swarm: (swarm: SwarmHandle) -> SapphireError?,
    read dismount: (rider: Actor, mount: Actor, seat: number, key: string) -> SapphireError?,
    read flight_state_fast: (mount: Actor) -> (FlightMode, MetersPerSec, Radians, Meters, boolean, Norm01),
    read mount: (rider: Actor, mount: Actor, seat: number, key: string) -> SapphireError?,
    read mount_state: (rider: Actor) -> MountStateView?,
    read mount_state_fast: (rider: Actor) -> (Actor?, number, Norm01),
    read pack_swarm_cmd: (buf: buffer, idx: number, swarm: SwarmHandle, cmd: SwarmCmdKind, dest: vector, target: Actor?, speed_mps: MetersPerSec?) -> (),
    read pet_state: (pet: Actor) -> MountStatusView?,
    read read_swarms_batch: (handles_buf: buffer, out_buf: buffer, count: number) -> number,
    read set_flight_inputs: (mount: Actor, pitch: number, roll: number, yaw: number, throttle: Norm01, tuck_dive: boolean) -> SapphireError?,
    read set_pet_stance: (owner: Actor, pet: Actor, stance: PetStance, target: Actor?) -> SapphireError?,
    read spawn_swarm: (archetype_key: string, origin: vector, count: number, owner: Actor?) -> (SwarmHandle?, SapphireError?),
    read submit_swarm_cmds_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read swarm_state: (swarm: SwarmHandle | number) -> MountStatusView?,
    read tame_progress: (mount: Actor) -> number,
    read wyvern_flight: (mount: Actor, mode: string) -> SapphireError?,
}

declare Narrative: {
    read choose_branch: (session_id: DialogueSession | number, choice_id: number) -> SapphireError?,
    read last_roll: (session_id: DialogueSession | number) -> SkillRollView?,
    read mark_node_visited: (node_key: string) -> SapphireError?,
    read node_visited: (node_key: string) -> boolean,
    read npc_timbre: (citizen: CitizenId) -> NpcTimbreView,
    read session_state: (session_id: DialogueSession | number) -> DialogueSessionView?,
    read start_dialogue: (speaker: CitizenId, graph_key: string) -> SapphireError?,
    read trigger_interjection: (speaker: CitizenId, line_key: string) -> SapphireError?,
}

declare Nav: {
    read NAV_PATH_REQ_STRIDE: number,
    read NAV_PATH_PT_STRIDE: number,
    read agent_state: (actor: Actor, key: string?) -> NavStateView?,
    read board_carriage: (key_or_actor: Actor | string, opts: NavActionOpts?) -> SapphireError?,
    read carriage_route: (actor: Actor, key: string?) -> NavStateView?,
    read clear_nav_cut: (key_or_actor: Actor | string, opts: NavActionOpts?) -> SapphireError?,
    read distance: (from_pos: vector, to_pos: vector) -> Meters?,
    read distance_ex: (from_pos: vector, to_pos: vector, area_mask: number?) -> (Meters?, SapphireError?),
    read find_path_buf: (from_pos: vector, to_pos: vector, out_buf: buffer, max_pts: number) -> number,
    read find_paths_batch: (req_buf: buffer, out_pts_buf: buffer, out_counts_buf: buffer, count: number) -> number,
    read pack_path_req: (buf: buffer, idx: number, from_pos: vector, to_pos: vector, radius_m: Meters, area_mask: number, max_pts: number) -> (),
    read project_point: (pos: vector, radius_m: Meters) -> (vector, boolean),
    read push_nav_cut: (key_or_actor: Actor | string, opts: NavActionOpts?) -> SapphireError?,
    read raycast: (from_pos: vector, to_pos: vector) -> (boolean, vector),
    read reachable: (from_pos: vector, to_pos: vector) -> boolean,
    read reachable_ex: (from_pos: vector, to_pos: vector, area_mask: number?) -> (boolean, SapphireError?),
    read release_flow_field: (field: FlowFieldHandle) -> SapphireError?,
    read release_nav_cut: (handle: NavCutHandle) -> SapphireError?,
    read request_nav_cut: (shape: NavCutShape, pos: vector, rot: Quat, half_extents: vector, area_flags: number, key: string) -> SapphireError?,
    read sample_flow_batch: (field: FlowFieldHandle, pos_buf: buffer, out_dir_buf: buffer, count: number) -> number,
    read set_agent_goal: (key_or_actor: Actor | string, opts: NavActionOpts?) -> SapphireError?,
    read set_offmesh_link_enabled: (link_key: string, enabled: boolean) -> SapphireError?,
    read set_portal_lock: (key_or_actor: Actor | string, opts: NavActionOpts?) -> SapphireError?,
    read set_portal_occlusion: (portal: PortalHandle, flags: BitMask64<SensoryOcclusionBit>) -> SapphireError?,
    read set_transit_closed: (key_or_actor: Actor | string, opts: NavActionOpts?) -> SapphireError?,
    read spline_sample: (spline_key: string, t: number) -> vector,
    read subscribe_flow_field: (goal_pos: vector, radius_m: Meters, area_mask: number?) -> (FlowFieldHandle?, SapphireError?),
    read tile_stats_fast: (pos: vector) -> (NavTileStatus, number, number, number),
    read travel_waystone: (key_or_actor: Actor | string, opts: NavActionOpts?) -> SapphireError?,
    read travel_waystone_id: (actor: Actor, waystone: WaystoneId) -> SapphireError?,
    read waystone: (key: string) -> WaystoneId?,
    read waystone_state: (actor: Actor, key: string?) -> NavStateView?,
    read waystone_state_fast: (waystone: WaystoneId) -> (boolean, boolean, number),
}

declare Physics: {
    read CMD_IMPULSE: number,
    read CMD_APPLY_FORCE: number,
    read CMD_TORQUE: number,
    read CMD_SET_VEL: number,
    read CMD_SET_ANG_VEL: number,
    read CMD_IMPULSE_AT_PT: number,
    read CMD_MOVE_KINEMATIC_POS: number,
    read CMD_MOVE_KINEMATIC_ROT: number,
    read CMD_WAKE: number,
    read CMD_SLEEP: number,
    read CMD_SET_GRAVITY_FACTOR: number,
    read CMD_SET_DAMPING: number,
    read CMD_SET_LAYER_MASK_LO: number,
    read CMD_SET_JOINT_MOTOR: number,
    read CMD_SET_ACTUATOR: number,
    read CMD_CHAR_MOVE_WISH: number,
    read CMD_CHAR_JUMP: number,
    read CMD_CHAR_IMPULSE: number,
    read CMD_VEHICLE_CONTROLS: number,
    read CMD_DESTRUCTIBLE_DAMAGE: number,
    read RAY_REQ_STRIDE: number,
    read RAY_HIT_STRIDE: number,
    read RAY_REQ_EX_STRIDE: number,
    read RAY_HIT_EX_STRIDE: number,
    read SWEEP_REQ_STRIDE: number,
    read SWEEP_HIT_STRIDE: number,
    read PHYS_CMD_STRIDE: number,
    read BODY_STATE_STRIDE: number,
    read WHEEL_CONTACT_STRIDE: number,
    read CONTACT_EVENT_STRIDE: number,
    read ENTITY_XFORM_STRIDE: number,
    read PHYS_DEBUG_CMD_STRIDE: number,
    read actuator: (target: Entity, power: number) -> SapphireError?,
    read actuator_state: (entity: Entity) -> PhysicsStateView?,
    read add_compound_child: (root: Entity, child_shape: ShapeDesc, local_pos: vector, local_rot: Quat, child_id: number) -> SapphireError?,
    read apply_force: (target: Entity | Actor, force: vector) -> SapphireError?,
    read apply_force_at_point: (body: Entity | RigidBody, force: vector, world_point: vector) -> SapphireError?,
    read apply_impulse_at_point: (body: Entity | RigidBody, impulse: vector, world_point: vector) -> SapphireError?,
    read autobuild_export_ugc: (slot: number, key: string) -> SapphireError?,
    read autobuild_save: (root: Entity, slot: number) -> SapphireError?,
    read autobuild_spawn: (slot: number, pos: vector) -> SapphireError?,
    read body_info: (body: Entity | RigidBody) -> BodyInfoView?,
    read collide_shape: (shape: ShapeDesc, pos: vector, rot: Quat, mask: CollisionMask?, ignore: Entity?) -> (boolean, Entity?, vector, Meters),
    read constraint_info: (joint: JointHandle) -> PhysicsStateView?,
    read create_joint: (kind: JointKind, body_a: Entity | Actor, body_b: Entity | Actor, opts: JointOpts) -> JointHandle,
    read damage_destructible: (entity: Entity, world_pos: vector, impulse: NewtonSeconds, radius: Meters) -> SapphireError?,
    read destroy_body: (body: Entity | RigidBody) -> SapphireError?,
    read destroy_force_field: (field: ForceFieldHandle) -> SapphireError?,
    read destroy_joint: (joint: JointHandle) -> SapphireError?,
    read destroy_sensor: (sensor: SensorVolume) -> SapphireError?,
    read destructible_info: (entity: Entity) -> DestructibleInfoView?,
    read detach_chunks: (entity: Entity, chunk_mask: BitMask64<number>, impulse: vector?) -> SapphireError?,
    read determinism_hash: () -> (number, number),
    read fracture_body: (target: Entity, impact_pos: vector, energy: Joules) -> SapphireError?,
    read ground_info: (pos: vector) -> PhysicsStateView?,
    read ice_load_state: (pos: vector) -> PhysicsStateView?,
    read ice_tile: (pos: vector, thickness_q8: Q8) -> SapphireError?,
    read impulse: (target: Entity | Actor, impulse: vector) -> SapphireError?,
    read is_sleeping: (body: Entity | RigidBody) -> boolean,
    read joint_reaction: (joint: JointHandle) -> (boolean, Newtons, NewtonMeters, boolean),
    read move_kinematic: (body: Entity | RigidBody, target_pos: vector, target_rot: Quat, dt_ticks: Ticks?) -> SapphireError?,
    read overlap_batch: (req_buf: buffer, out_buf: buffer, count: number, max_hits_per_req: number) -> number,
    read overlap_box: (center: vector, half_extents: vector, mask: (CollisionMask | string)?) -> QueryBuffer64,
    read overlap_capsule: (center: vector, radius: Meters, height: Meters, mask: (CollisionMask | string)?) -> QueryBuffer64,
    read overlap_sphere: (center: vector, radius: Meters, mask: (CollisionMask | string)?) -> QueryBuffer64,
    read pack_cmd: (buf: buffer, index: number, op: number, target: Handle64, v0: vector, s0: number?, flags: number?) -> (),
    read pack_handle: (buf: buffer, offset: number, h: Handle64) -> (),
    read pack_ray: (buf: buffer, index: number, origin: vector, dir: vector, max_dist: Meters, mask: CollisionMask) -> (),
    read point_distance: (point: vector, max_radius: Meters, mask: CollisionMask?, ignore: Entity?) -> (boolean, Entity?, vector, vector, Meters),
    read raycast: (origin: vector, dir: vector, max_dist: Meters, mask: (CollisionMask | string)?) -> RaycastHit?,
    read raycast_all: (origin: vector, dir: vector, max_dist: Meters, out_buf: buffer, max_hits: number, layer_mask: BitMask64<CollisionLayer>?) -> number,
    read raycast_batch: (req_buf: buffer, out_buf: buffer, count: number) -> number,
    read raycast_batch_ex: (req_buf: buffer, out_buf: buffer, count: number) -> number,
    read raycast_fast: (origin: vector, dir: vector, max_dist: Meters, mask: CollisionMask?, ignore: Entity?) -> (boolean, Entity?, vector, vector, Meters, number),
    read read_bodies_batch: (handles_buf: buffer, out_buf: buffer, count: number) -> number,
    read read_contacts_batch: (out_buf: buffer, max_contacts: number, filter_mask: CollisionMask?) -> number,
    read remove_compound_child: (root: Entity, child_id: number) -> SapphireError?,
    read request_body: (desc: RigidBodyDesc, key: string) -> SapphireError?,
    read request_force_field: (desc: ForceFieldDesc, key: string) -> SapphireError?,
    read request_joint: (kind: JointKind, body_a: Entity | Actor, body_b: Entity | Actor, opts: JointOpts, key: string) -> SapphireError?,
    read request_sensor: (desc: SensorDesc, key: string) -> SapphireError?,
    read sample_water: (world_pos: vector) -> (boolean, Meters, vector, vector, Meters, Meters),
    read sensor_occupants: (sensor: SensorVolume, mask: CollisionMask?) -> QueryBuffer64,
    read set_angular_velocity: (body: Entity | RigidBody, ang_vel: vector) -> SapphireError?,
    read set_body_sleep: (body: Entity | RigidBody, asleep: boolean) -> SapphireError?,
    read set_buoyancy_profile: (body: Entity | RigidBody, profile: BuoyancyProfileDesc) -> SapphireError?,
    read set_ccd: (body: Entity | RigidBody, mode: CcdMode) -> SapphireError?,
    read set_collision_filter: (body: Entity | RigidBody, layer: CollisionLayer, mask: CollisionMask) -> SapphireError?,
    read set_contact_monitor: (body: Entity | RigidBody, enabled: boolean, min_impulse_ns: NewtonSeconds?, layer_mask: CollisionMask?) -> SapphireError?,
    read set_damping: (body: Entity | RigidBody, linear: number, angular: number) -> SapphireError?,
    read set_gravity_factor: (body: Entity | RigidBody, factor: number) -> SapphireError?,
    read set_joint_break_threshold: (joint: JointHandle, max_force: Newtons, max_torque: NewtonMeters) -> SapphireError?,
    read set_joint_drive: (joint: JointHandle, drive: JointDriveDesc) -> SapphireError?,
    read set_joint_enabled: (joint: JointHandle, enabled: boolean) -> SapphireError?,
    read set_joint_limits: (joint: JointHandle, limits: JointLimitsDesc) -> SapphireError?,
    read set_mass_properties: (body: Entity | RigidBody, mass_kg: Kilograms, com_local: vector?, inertia_diag: vector?) -> SapphireError?,
    read set_motion_type: (body: Entity | RigidBody, mode: MotionType) -> SapphireError?,
    read set_motor: (joint: JointHandle, target_vel: RadPerSec, max_force: Newtons) -> SapphireError?,
    read set_ragdoll_mode: (actor: Actor, mode: RagdollBodyMode, blend_ticks: Ticks?) -> SapphireError?,
    read set_velocity: (target: Entity | Actor, vel: vector) -> SapphireError?,
    read submit_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read sweep_batch: (req_buf: buffer, out_buf: buffer, count: number) -> number,
    read sweep_box: (origin: vector, half_extents: vector, dir: vector, dist: Meters, mask: (CollisionMask | string)?) -> SweepHit?,
    read sweep_capsule: (origin: vector, dir: vector, dist: Meters, radius: Meters, half_height: Meters, mask: (CollisionMask | string)?) -> SweepHit?,
    read sweep_sphere: (origin: vector, radius: Meters, dir: vector, dist: Meters, mask: (CollisionMask | string)?) -> SweepHit?,
    read telekinesis_grab: (caster: Actor, target: Entity) -> SapphireError?,
    read terrain_sculpt: (pos: vector, radius: Meters, delta: number) -> SapphireError?,
    read throw: (caster: Actor, target: Entity, vel: vector) -> SapphireError?,
    read torque: (target: Entity | Actor, torque: vector) -> SapphireError?,
    read unpack_ray_hit: (buf: buffer, index: number) -> (boolean, Entity?, Meters, vector, number, number),
    read unweld: (body_a: Entity, body_b: Entity) -> SapphireError?,
    read water: (pos: vector, radius: Meters, delta: number) -> SapphireError?,
    read weld: (body_a: Entity, body_b: Entity) -> SapphireError?,
    read weld_com_and_mass: (entity: Entity) -> PhysicsStateView?,
    read weld_graph_info: (entity: Entity) -> PhysicsStateView?,
    read weld_members: (root: Entity) -> QueryBuffer64,
    read world_stats: () -> PhysicsWorldStatsView,
}

declare Politics: {
    read POLITY_STATE_STRIDE: number,
    read advance_selection: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read army_info: (polity_id: number, key: string?) -> PoliticsStateView?,
    read arrest_or_bail: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read assign_spy: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read bloc: (polity_id: number, key: string?) -> PoliticsStateView?,
    read border_policy: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read break_treaty: (from: PolityId, to: PolityId, kind: TreatyKind) -> SapphireError?,
    read cast_organ_vote: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read constitution: (polity_id: number, key: string?) -> PoliticsStateView?,
    read contraband: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read coup_node_capture: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read coup_progress: (scheme_id: number) -> BitMask64<SchemeNode>,
    read covert_scheme: (polity_id: number, key: string?) -> PoliticsStateView?,
    read crisis_state: (polity_id: number, key: string?) -> PoliticsStateView?,
    read custody_state: (polity_id: number, key: string?) -> PoliticsStateView?,
    read declare_war: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read disguise_score: (polity_id: number, key: string?) -> number,
    read district_shockwave: (polity_id: number, key: string?) -> PoliticsStateView?,
    read docket_state: (polity_id: number, key: string?) -> PoliticsStateView?,
    read enact_shockwave_directive: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read escalate_crisis: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read eval_deontic_law: (polity: PolityId, rule_id: number, citizen: CitizenId) -> (number, number),
    read evidence_session: (polity_id: number, key: string?) -> PoliticsStateView?,
    read file_warrant: (polity_id: PolityId, subject: CitizenId, fact_id: FactId, statute: StatuteKey) -> SapphireError?,
    read filter_top_k: (pool: CandidatePool, k: number, metric: MetricId, opts: FilterOpts?) -> BitMask64<CitizenId>,
    read intel_depth: (polity_id: number, key: string?) -> number,
    read issue_mandate: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read jurisdiction_at_fast: (district: DistrictId) -> (PolityId?, number, Bps, number),
    read launch_propaganda: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read mandate_info: (polity_id: PolityId | number, key: string?) -> PoliticsStateView?,
    read march_army: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read on_crime_sentence_eval: (fn: (GovHookInput) -> GovHookResult) -> (),
    read on_gov_eval_decision_rule: (fn: (GovHookInput) -> GovHookResult) -> (),
    read on_gov_eval_observable: (fn: (GovHookInput) -> GovHookResult) -> (),
    read on_gov_event: (fn: (GovHookInput) -> GovHookResult) -> (),
    read on_gov_policy_apply: (fn: (GovHookInput) -> GovHookResult) -> (),
    read on_gov_run_selection_stage: (fn: (GovHookInput) -> GovHookResult) -> (),
    read on_marriage_law_eval: (fn: (GovHookInput) -> GovHookResult) -> (),
    read on_tax_and_tariff_eval: (fn: (GovHookInput) -> GovHookResult) -> (),
    read open_covert_scheme: (polity_id: PolityId, kind: SchemeKind, opts: CovertSchemeOpts?) -> SapphireError?,
    read open_crisis: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read org_info: (polity_id: number, key: string?) -> PoliticsStateView?,
    read organ_info: (polity_id: number, key: string?) -> PoliticsStateView?,
    read pardon: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read policy_knob: (polity_id: number, key: string?) -> PoliticsStateView?,
    read polity_info: (polity_id: number, key: string?) -> PoliticsStateView?,
    read propose_treaty: (from: PolityId, to: PolityId, template_key: string, duration_days: SimDays?) -> SapphireError?,
    read raise_army: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read read_polities_batch: (ids_buf: buffer, out_buf: buffer, count: number) -> number,
    read relation: (polity_id: number, key: string?) -> PoliticsStateView?,
    read request_supply: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read respond_mandate: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read run_evidence_beat: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read set_union_law: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read settlement_info: (polity_id: number, key: string?) -> PoliticsStateView?,
    read sign_peace: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read spy_info: (polity_id: number, key: string?) -> PoliticsStateView?,
    read stamp_modular_settlement: (polity_id: PolityId, blueprint_key: string, origin: vector, seed: number) -> SapphireError?,
    read submit_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read submit_docket: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read submit_gov_hook_result: (polity: PolityId, organ_id: number, pending_key: number, keep_mask: BitMask64<CitizenId>, result_b: number) -> SapphireError?,
    read turn_double_agent: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read union_law: (polity_id: number, key: string?) -> PoliticsStateView?,
    read veto_docket: (polity_id: number, spec: PoliticsActionOpts) -> SapphireError?,
    read war_state: (polity_id: number, key: string?) -> PoliticsStateView?,
    read warrant_status: (warrant_id: WarrantId) -> WarrantView?,
}

declare Progression: {
    read active_trait_overrides: (actor: Actor) -> BitMask64<TraitTag>,
    read assign_squad_role: (squad_id: SquadId | number, actor: Actor, role_key: string) -> SapphireError?,
    read create_rollback_anchor: (anchor_key: string, opts: AnchorOpts?) -> (AnchorId?, SapphireError?),
    read delta_resource_pool: (actor: Actor, pool_key: string, delta: number) -> SapphireError?,
    read grant_mastery_xp: (actor: Actor, tree_key: string, xp: number) -> SapphireError?,
    read grant_trait: (actor: Actor, trait_key: string) -> SapphireError?,
    read issue_squad_order: (squad_id: SquadId | number, order_key: string, target: vector?) -> SapphireError?,
    read mastery_rank: (actor: Actor, tree_key: string) -> number,
    read order_state: (squad_id: SquadId | number) -> SquadOrderView?,
    read resource_pool: (actor: Actor, pool_key: string) -> ResourcePoolView,
    read revoke_trait: (actor: Actor, trait_key: string) -> SapphireError?,
    read rewind_to_anchor: (anchor_id: AnchorId) -> SapphireError?,
    read rollback_anchor_info: (anchor_id: AnchorId) -> RollbackAnchorView?,
    read squad_roster: (squad_id: SquadId | number) -> BitMask64<Actor>,
    read squad_roster_buf: (squad: SquadId | number, out_buf: buffer, max_actors: number) -> number,
    read transfer_sovereign_control: (slot: PlayerSlotId, target: Actor) -> SapphireError?,
    read unlock_node: (actor: Actor, tree_key: string, node_key: string) -> SapphireError?,
    read xp: (actor: Actor, tree_key: string) -> number,
}

declare Query: {
    read actors_near: (origin: vector, radius: number, opts: QueryBatchOpts?) -> QueryBuilder<Actor>,
    read anomalies_in_radius: (origin: vector, radius: number) -> QueryBuilder<Entity>,
    read batch: (spec: BatchQuerySpec) -> BatchView,
    read batch_actors_near: (origin: vector, radius: number, opts: QueryBatchOpts?) -> QueryBuffer64,
    read batch_citizens_in_district: (district: DistrictId, out_buf: buffer, max_count: number) -> number,
    read batch_entities_with_tag: (tag: string, origin: vector, radius: number, opts: QueryBatchOpts?) -> QueryBuffer64,
    read batch_hostiles_near: (caster: Actor, radius: number, opts: QueryBatchOpts?) -> QueryBuffer64,
    read batch_markets: (district: DistrictId?, out_buf: buffer, max_count: number) -> number,
    read batch_polities: (out_buf: buffer, max_count: number) -> number,
    read batch_view: (origin: vector, radius_m: Meters, opts: QueryBatchOpts?) -> BatchView,
    read citizens_in_district: (district_id: number) -> QueryBuilder<CitizenId>,
    read entities_with_tag: (tag: string, origin: vector?, radius: number?) -> QueryBuilder<Entity>,
    read fields_in_aabb: (min_pos: vector, max_pos: vector) -> QueryBuilder<Entity>,
    read hostiles_near: (caster: Actor, radius: number, opts: QueryBatchOpts?) -> QueryBuilder<Actor>,
    read lights_in_radius: (origin: vector, radius: number) -> QueryBuilder<Entity>,
    read mounts_in_radius: (origin: vector, radius: number) -> QueryBuilder<Actor>,
    read objects_in_zone: (zone_id: number) -> QueryBuilder<ObjectId>,
    read ritual_circles_in_radius: (origin: vector, radius: number) -> QueryBuilder<Entity>,
}

declare Quest: {
    read active_count: () -> number,
    read advance: (quest: QuestId, objective: string, delta: number) -> SapphireError?,
    read complete: (quest: QuestId, objective: string) -> SapphireError?,
    read fail: (quest: QuestId, objective: string) -> SapphireError?,
    read get: (key: string) -> QuestId?,
    read is_active: (quest: QuestId) -> boolean,
    read is_branch_locked: (quest: QuestId, branch_key: string) -> boolean,
    read link_contract: (quest: QuestId, contract_id: ContractId | number) -> SapphireError?,
    read objective_progress: (quest: QuestId, objective: string) -> number,
    read objective_state: (quest: QuestId, objective: string) -> string,
    read pin_journal: (quest: QuestId) -> SapphireError?,
    read spawn_emergent: (template_key: string, bindings_buf: buffer, bind_count: number, key: string) -> SapphireError?,
    read start: (quest: QuestId) -> SapphireError?,
    read state: (quest: QuestId) -> string,
}

declare Rng: {
    read chance: (stream: RngStream, numerator: number, denominator: number) -> boolean,
    read fork: (tag: string) -> RngStream,
    read int: (stream: RngStream, lo: number, hi: number) -> number,
    read u32: (stream: RngStream) -> number,
    read unit: (stream: RngStream) -> number,
    read weighted: (stream: RngStream, weights: { number }) -> number,
}

declare Save: {
    read board: (slot: number) -> number,
    read dirty_stripes_fast: () -> (number, number, number),
    read kv_delete: (key: string) -> SapphireError?,
    read kv_get: (key: string) -> string?,
    read kv_has: (key: string) -> boolean,
    read kv_set: (key: string, val: string) -> SapphireError?,
    read on_config_changed: (fn: (string) -> ()) -> (),
    read on_migrate: (fn: (number, number) -> ()) -> (),
    read request_checkpoint: (tag: string?) -> SapphireError?,
    read set_board: (slot: number, val: number) -> SapphireError?,
    read snapshot_meta_fast: () -> (number, number, Ticks, number),
    read state: <T>(key: string, defaults: T) -> T,
    read state_v2: <T, P>(key: string, schema_ver: number, defaults: T, migrate_fn: ((P) -> T)?) -> T,
}

declare Social: {
    read CITIZEN_STATE_STRIDE: number,
    read SOCIAL_EDGE_STRIDE: number,
    read LIVING_CMD_STRIDE: number,
    read LW_OP_NEED_DELTA: number,
    read LW_OP_SFDB_DELTA: number,
    read LW_OP_RUMOR_QUEUE: number,
    read LW_OP_SCHEDULE_EXC: number,
    read LW_OP_POLITY_STRAIN: number,
    read LW_OP_HABITAT_DELTA: number,
    read LW_OP_FIELD_INJECT: number,
    read LW_OP_ECON_TARIFF: number,
    read actor: (citizen: CitizenId) -> Actor?,
    read bind_origin: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read breach_commitment: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read citizen_core: (citizen: CitizenId, key: string?) -> SocialStateView?,
    read citizen_count: (district_id: DistrictId) -> number,
    read commitment_state: (citizen: CitizenId, key: string?) -> SocialStateView?,
    read continue_as_heir: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read create_commitment: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read district_macro: (district_id: DistrictId) -> DistrictMacroView,
    read dyadic_axes_fast: (a: CitizenId, b: CitizenId) -> (AxisQ15, AxisQ15, AxisQ15, AxisQ15, AxisQ15, number),
    read grievance_level: (citizen: CitizenId, key: string?) -> number,
    read knows_fact: (citizen: CitizenId, fact: FactId) -> boolean?,
    read leverage_held: (citizen: CitizenId, key: string?) -> SocialStateView?,
    read life_stage: (citizen: CitizenId) -> string,
    read meme_strength: (citizen: CitizenId, key: string?) -> number,
    read memory_has_milestone: (citizen: CitizenId, key: string) -> boolean,
    read memory_query_bloom: (citizen: CitizenId, tag_mask: number, out_buf: buffer, max_rows: number) -> number,
    read mentor_youth: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read offer_sheet: (citizen: CitizenId, sheet_key: string?) -> SocialOfferView?,
    read on_social_rule_eval: (fn: (SocialStateView) -> number) -> (),
    read pack_cmd: (buf: buffer, idx: number, op: number, flags: number, aux_u32: number, subject: Handle64, target: Handle64, val0_i32: number, val1_i32: number) -> (),
    read parlor_session: (citizen: CitizenId, key: string?) -> SocialStateView?,
    read pin_milestone: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read place_wager: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read propose_offer_sheet: (from: CitizenId, to: CitizenId, kind: string) -> SapphireError?,
    read propose_sfdb_delta: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read propose_social_act: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read propose_social_status: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read propose_triadic_act: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read read_citizens_batch: (ids_buf: buffer, out_buf: buffer, count: number) -> number,
    read read_edges_batch: (owner: CitizenId, out_buf: buffer, max_edges: number) -> number,
    read record_fact: (speaker: CitizenId, fact_spec: FactSpec) -> FactId,
    read reputation_facet: (citizen: CitizenId, key: string?) -> SocialStateView?,
    read request_record_fact: (speaker: CitizenId, kind_id: number, subject: Handle64, value_i32: number, key: string) -> SapphireError?,
    read respond_offer_sheet: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read retract_fact_root: (root_fact: FactId, reason_id: number) -> SapphireError?,
    read schedule_gathering: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read send_dispatch: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read sfdb_axis: (citizen: CitizenId, key: string?) -> number,
    read social_status: (citizen: CitizenId) -> SocialStatus,
    read speak_epistemic: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read spread_meme: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read start_parlor_game: (citizen: CitizenId, spec: SocialActionOpts) -> SapphireError?,
    read submit_batch: (cmd_buf: buffer, count: number) -> SapphireError?,
    read tether_partner: (citizen: CitizenId) -> CitizenId?,
    read venue_occupancy: (venue_id: VenueId) -> number,
}

declare StateMachine: {
    read current: (machine: StateMachineHandle) -> string,
    read define: (key: string, spec: StateMachineSpec) -> StateMachineHandle,
    read is: (machine: StateMachineHandle, owner: Entity | Actor | QuestId | string, state: string) -> boolean,
    read start: (machine: StateMachineHandle, owner: Entity | Actor | QuestId | string, initial_state: string?) -> SapphireError?,
    read state_of: (key: string) -> string?,
    read ticks_in_state: (machine: StateMachineHandle) -> Ticks,
    read transition: (machine: StateMachineHandle, owner: Entity | Actor | QuestId | string, next_state: string) -> SapphireError?,
}

declare Stealth: {
    read alert_at_least: (actor: Actor, level: AlertLevel) -> boolean,
    read arm_trap: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read attempt_witness_intercept: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read carried_actor: (actor: Actor) -> Actor?,
    read carry_or_conceal: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read disarm_trap: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read door_peep: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read door_state: (target: Entity) -> DoorStateView?,
    read door_wedge: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read glamour: (actor: Actor, disguise_key: string, ticks: Ticks) -> SapphireError?,
    read glamour_state: (actor: Actor, key: string?) -> StealthStateView?,
    read heist_alert: (zone: ZoneHandle) -> HeistAlertView?,
    read incapacitate: (actor: Actor, kind: IncapacitateKind, ticks: Ticks) -> SapphireError?,
    read invader_intel: (actor: Actor, key: string?) -> StealthStateView?,
    read light_gem: (actor: Actor) -> Norm01,
    read lock_state: (target: Entity) -> LockStateView?,
    read pick_lock: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read pickpocket: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read relight_light: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read snuff_light: (actor: Actor, target: Entity | Actor, opts: StealthActionOpts?) -> SapphireError?,
    read suspicion: (actor: Actor) -> Norm01,
    read trap_state: (target: Entity) -> TrapStateView?,
    read trespass_state: (actor: Actor, key: string?) -> StealthStateView?,
    read uniform_access: (actor: Actor, key: string?) -> StealthStateView?,
}

declare Struct: {
    read at: <T>(table: SoaTableView<T>, row: number) -> T?,
    read bind_world_table: <T>(table_key: string) -> SoaTableView<T>,
    read clear_table: <T>(table: SoaTableView<T>) -> SapphireError?,
    read despawn_row: <T>(table: SoaTableView<T>, entity_id: number) -> SapphireError?,
    read find_by_id: <T>(table: SoaTableView<T>, entity_id: number) -> T?,
    read get_f32: (ref: StructRef64, field_id: number) -> number,
    read get_i32: (ref: StructRef64, field_id: number) -> number,
    read get_vec3: (ref: StructRef64, field_id: number) -> vector,
    read len: <T>(table: SoaTableView<T>) -> number,
    read schema_info: <T>(table: SoaTableView<T>) -> SoaTableInfoView,
    read set_f32: (ref: StructRef64, field_id: number, value: number) -> SapphireError?,
    read set_i32: (ref: StructRef64, field_id: number, value: number) -> SapphireError?,
    read set_vec3: (ref: StructRef64, field_id: number, value: vector) -> SapphireError?,
    read spawn_row: <T>(table: SoaTableView<T>, entity_id: number) -> SapphireError?,
    read table: <T>(name: string) -> SoaTableView<T>,
}

declare Ticks: {
    read min: (minutes: number) -> Ticks,
    read sec: (seconds: number) -> Ticks,
}

declare Timeline: {
    read cancel: (timeline: TimelineHandle) -> SapphireError?,
    read define: (key: string, spec: TimelineSpec) -> TimelineHandle,
    read is_running: (timeline: TimelineHandle) -> boolean,
    read start: (timeline: TimelineHandle) -> SapphireError?,
    read step_index: (timeline: TimelineHandle) -> number,
}

declare Timer: {
    read after: (delay: Ticks, fn: () -> ()) -> TimerHandle,
    read arm: (key: string, target: Entity | Actor, ticks: Ticks, payload_i32: number?) -> SapphireError?,
    read cancel: (handle: TimerHandle) -> SapphireError?,
    read cancel_key: (key: string, target: Entity | Actor) -> SapphireError?,
    read define: (key: string, handler: (Entity | Actor, number) -> ()) -> (),
    read every: (interval: Ticks, fn: () -> ()) -> TimerHandle,
    read is_active: (handle: TimerHandle) -> boolean,
    read remaining: (handle: TimerHandle) -> Ticks?,
}

declare Ugc: {
    read blueprint_meta: (asset_key: string, key: string?) -> UgcAssetView?,
    read book_meta: (asset_key: string, key: string?) -> UgcAssetView?,
    read dismiss_pawn: (asset_key: string, opts: UgcActionOpts?) -> SapphireError?,
    read hire_pawn: (asset_key: string, opts: UgcActionOpts?) -> SapphireError?,
    read import_blueprint: (asset_key: string, opts: UgcActionOpts?) -> SapphireError?,
    read import_book: (asset_key: string, opts: UgcActionOpts?) -> SapphireError?,
    read pawn_info: (asset_key: string, key: string?) -> UgcAssetView?,
    read register_world_seed: (asset_key: string, opts: UgcActionOpts?) -> SapphireError?,
    read so6_sanitizer_status: (asset_key: string) -> string,
    read world_seed_meta: (asset_key: string, key: string?) -> UgcAssetView?,
}

declare Vehicles: {
    read attach_hitch: (vehicle: Entity, opts: VehicleActionOpts?) -> SapphireError?,
    read board: (vehicle: Entity, opts: VehicleActionOpts?) -> SapphireError?,
    read board_seat: (vehicle: Entity, rider: Actor, seat_idx: number) -> SapphireError?,
    read buoyancy_state: (vehicle: Entity, key: string?) -> VehicleStateView?,
    read couple_hitch: (lead: Entity, trailer: Entity, max_force: Newtons?) -> SapphireError?,
    read deck_occupants: (vehicle: Entity) -> BitMask64<Actor>,
    read drivetrain_state: (vehicle: Entity) -> (boolean, MetersPerSec, number, number, Norm01, boolean),
    read exit_seat: (vehicle: Entity, rider: Actor, exit_offset: vector?) -> SapphireError?,
    read exit_vehicle: (vehicle: Entity, opts: VehicleActionOpts?) -> SapphireError?,
    read hitch_info: (vehicle: Entity, key: string?) -> VehicleStateView?,
    read launch_watercraft: (vehicle: Entity, opts: VehicleActionOpts?) -> SapphireError?,
    read platform_pose_dvec3: (platform: Entity) -> (number?, number?, number?, number?, number?, number?, number?),
    read platform_pose_f64: (platform: Entity) -> TransformView,
    read platform_set_velocity: (platform: Entity, lin_vel: vector, ang_vel: vector?) -> SapphireError?,
    read release_hitch: (vehicle: Entity, opts: VehicleActionOpts?) -> SapphireError?,
    read set_aircraft_controls: (vehicle: Entity, ctrl: AircraftControlDesc) -> SapphireError?,
    read set_aircraft_trim: (vehicle: Entity, opts: VehicleActionOpts?) -> SapphireError?,
    read set_controls: (vehicle: Entity, opts: VehicleActionOpts?) -> SapphireError?,
    read set_motorcycle_controls: (vehicle: Entity, ctrl: MotorcycleControlDesc) -> SapphireError?,
    read set_platform_path: (vehicle: Entity, opts: VehicleActionOpts?) -> SapphireError?,
    read set_tracked_controls: (vehicle: Entity, left_track: number, right_track: number, brake: Norm01?) -> SapphireError?,
    read set_traffic_tier_pin: (vehicle: Entity, pin_tier1: boolean) -> SapphireError?,
    read set_watercraft_controls: (vehicle: Entity, throttle: number, rudder: number, trim: number?, ballast: Norm01?) -> SapphireError?,
    read set_wheeled_controls: (vehicle: Entity, ctrl: WheeledControlDesc) -> SapphireError?,
    read spawn_vehicle: (def_key: string, pos: vector, opts: VehicleSpawnOpts?) -> SapphireError?,
    read traffic_pod_state: (vehicle: Entity, key: string?) -> VehicleStateView?,
    read tune_suspension: (vehicle: Entity, wheel_idx: number, spring_hz: number, damping_ratio: number, travel_m: Meters) -> SapphireError?,
    read vehicle_state: (vehicle: Entity, key: string?) -> VehicleStateView?,
    read wheel_contacts: (vehicle: Entity, out_buf: buffer, max_wheels: number) -> number,
}

declare World: {
    read WATER_WIND_SAMPLE_STRIDE: number,
    read add_counter: (key: string, delta: number) -> SapphireError?,
    read calendar: () -> CalendarView,
    read calendar_fast: () -> (number, number, number, number, number, Ticks),
    read close_portal: (portal: PortalHandle | Entity) -> SapphireError?,
    read counter: (key: string) -> number,
    read dial: (key: string) -> number | string | boolean,
    read flag: (key: string) -> boolean | number,
    read flag_bool: (key: string) -> boolean,
    read flag_i32: (key: string) -> number,
    read governor_budget: () -> (number, number, number, number),
    read interior_at_fast: (pos: vector) -> (boolean, number, ShelterClass),
    read is_cell_loaded: (pos: vector) -> boolean,
    read is_flight_corridor_ready: (origin: vector, vel: vector, lookahead_sec: Seconds) -> boolean,
    read mark: (tag: string) -> SapphireError?,
    read pcg_seed_fast: () -> (number, number, Ticks),
    read portal_info: (portal: PortalHandle) -> PortalInfo?,
    read profile: () -> string,
    read propose_dial: (key: string, value: number | string | boolean) -> SapphireError?,
    read realm_hop: (actor: Actor, realm: RealmId | string, opts: RealmHopOpts?) -> SapphireError?,
    read realm_info: (realm_key: string?) -> RealmInfoView,
    read sample_biome_shelter_fast: (pos: vector) -> (number, ShelterClass, Norm01, number),
    read sample_water_batch: (req_out_buf: buffer, count: number) -> number,
    read sample_water_fast: (x: Meters, z: Meters) -> (WaterSurfaceState, Meters, vector, vector),
    read sample_wind_batch: (req_out_buf: buffer, count: number) -> number,
    read sample_wind_fast: (pos: vector) -> (vector, MetersPerSec, Norm01),
    read season: () -> SeasonKind,
    read set_activity_flow: (rate: number) -> SapphireError?,
    read set_counter: (key: string, val: number) -> SapphireError?,
    read set_flag: (key: string, value: boolean | number) -> SapphireError?,
    read set_flight_stream_hint: (actor: Actor, speed_mps: MetersPerSec, dir: vector?) -> SapphireError?,
    read set_weather: (preset: WeatherPreset, intensity: Norm01, transition_sec: Seconds?) -> SapphireError?,
    read sim_tick: () -> Ticks,
    read slow_motion: (per_mille: number, steps: Ticks) -> SapphireError?,
    read spawn_portal: (origin: vector, dest_realm: string, opts: WorldActionOpts?) -> SapphireError?,
    read tag_has: (tag: string) -> boolean,
    read tick: () -> Ticks,
    read time_of_day_sec: () -> Seconds,
    read time_skip: (delta_ticks: Ticks) -> SapphireError?,
    read time_skip_checked: (days: SimDays, mode: TimeSkipMode?, key: string?) -> SapphireError?,
    read trigger_lightning: (pos: vector, intensity: Norm01, key: string?) -> SapphireError?,
    read trigger_rollback: (anchor_key: string) -> SapphireError?,
    read water_height: (x: number, z: number) -> number,
    read weather: (pos: vector?) -> WeatherView,
    read weather_fast: (pos: vector?) -> (number, Norm01, number, number, number),
    read worldforge_info: () -> (number, SimYears, number, number),
}

export type MobileBudgetSpec = {
    read max_us: number?,
    read max_allocs: number?,
    read tier: ("ML" | "MH" | "DL" | "DH")?,
    read max_vm_kib: number?,
    read max_base_kib: number?,
    read max_hook_fuel: number?,
    read max_bb_slots: number?,
}

export type TestCtx = {
    read actor: (self: TestCtx, key: string) -> Actor,
    read advance_era_years: (self: TestCtx, years: number) -> (),
    read assert_eq: <T>(self: TestCtx, actual: T, expected: T) -> (),
    read assert_err: (self: TestCtx, err: SapphireError?, expected: SapphireError?) -> (),
    read assert_legacy_v1_parity: (self: TestCtx, fixture_key: string?) -> (),
    read assert_mobile_budget: (self: TestCtx, budget: MobileBudgetSpec?) -> (),
    read assert_near: (self: TestCtx, actual: number, expected: number, eps: number) -> (),
    read assert_rule_ir_lowered: (self: TestCtx, rule_name: string) -> (),
    read assert_save_invariant: (self: TestCtx) -> (),
    read assert_so6_rejected: (self: TestCtx, err: SapphireError?) -> (),
    read assert_stage_cue_rejected: (self: TestCtx, err: SapphireError?) -> (),
    read assert_stage_sim_invariant: (self: TestCtx) -> (),
    read assert_table_eq: <K, V>(self: TestCtx, actual: { [K]: V }, expected: { [K]: V }) -> (),
    read assert_zero_fixed_step_allocs: (self: TestCtx) -> (),
    read bench_cycles: (self: TestCtx, label: string, max_cycles: number) -> number,
    read dialogue: (self: TestCtx, key: string) -> DialogueSessionView,
    read last_commands: (self: TestCtx) -> { string },
    read last_error: (self: TestCtx) -> SapphireError?,
    read mock_event: <T, K, F...>(self: TestCtx, signal: Signal<T, K, F...>, payload: T) -> (),
    read npc: (self: TestCtx, key: string) -> CitizenId,
    read player_actor: (self: TestCtx, slot: PlayerSlotId?) -> Actor,
    read player_citizen: (self: TestCtx, slot: PlayerSlotId?) -> CitizenId,
    read set_coop_peer_slot: (self: TestCtx, slot: PlayerSlotId) -> (),
    read snapshot_digest: (self: TestCtx) -> string,
    read stage_step_frame: (self: TestCtx, dt_sec: number?) -> (),
    read step_ticks: (self: TestCtx, ticks: Ticks) -> (),
}

declare Test: {
    read case: (name: string, fn: (TestCtx) -> ()) -> (),
}
