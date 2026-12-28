--!strict
-- SapphireHostApi v5 offline Luau 0.740 runtime test harness (zero `any` escapes).
-- Models Handle64 opaque tagged tokens (LUTAG 0..=10: 8=BitMask64, 9=StructRef64, 10=KernelHandle64),
-- CollisionLayer/PhysicsDebugFlag masks, frozen 32B/48B binary physics/vehicle/job wire buffers,
-- L4 SimJobs + KernelMath + SoaTableView (dom=0) & L5 Stage.jobs + StageSoaTable (dom=1, ST8 clamp),
-- pinned QueryBuffer64/BatchView SoA buffer userdata, Rule.on atomic rollback/coalesce/on_result,
-- World.flag vs World.counter, Character controller, Vehicles, Inventory (Sim bit 31), deterministic Math &
-- Timer.define/arm, Save.state_v2, Stage 24 domains incl. full Stage.anim v5.3 & Stage.profiler/debug,
-- Define.action/experience_dials/event cook, and real fixed-step allocation tracking.

-- Types of the generated v5 declarations, as far as the harness needs them. test_m7_luau_v5.py compares the ones that
-- have the same name there. A handle has one type for every kind, because the harness makes them from plain tables.
type Fault =
    "stale_handle" | "cmd_ring_full" | "move_denied" | "nested_tx" | "so6_denied" | "unconfirmed_tick" | "invalid_arg"
    | "capacity_full" | "coop_live_unpaused" | "thermal_paused" | "thermal_throttled" | "cooldown" | "floor_pending"
    | "not_found" | "quota_exceeded" | "insufficient_items" | "unsupported_tier" | "strobe_clamped" | "batch_overflow"
    | "disclosure_denied" | "tier_fallback_required" | "pool_exhausted" | "nav_pending" | "nav_blocked_temp"
type Vec3 = vector
type Ticks = number
type Seconds = number
type Meters = number
type MetersPerSec = number
type NewtonSeconds = number
type Radians = number
type Degrees = number
type Nits = number
type Pixels = number
type Norm01 = number
type Q8 = number
type Q15 = number
type AxisQ15 = number
type Bps = number
type CurrencyQ16 = number
type SimDays = number
type SimYears = number
type PlayerSlotId = number
type Handle64 = { read kind: string, read idx: number, read gen: number }
type Actor = Handle64
type Entity = Handle64
type Citizen = Handle64
type CitizenId = Handle64
type DistrictId = Handle64
type PolityId = Handle64
type VenueId = Handle64
type FactId = Handle64
type ObjectId = Handle64
type QuestId = Handle64
type JointId = Handle64
type JointHandle = Handle64
type RigidBody = Handle64
type SensorVolume = Handle64
type Vehicle = Handle64
type MovingPlatform = Handle64
type PortalHandle = Handle64
type ZoneHandle = Handle64
type ForceFieldHandle = Handle64
type EnterpriseId = Handle64
type HouseholdId = Handle64
type ContractId = Handle64
type WfcSessionHandle = Handle64
type AlertLevel = "unaware" | "suspicious" | "alert" | "combat"
type LawModality = "obligatory" | "permitted" | "forbidden" | "immune"
type TreatyKind = "alliance" | "non_aggression" | "trade_pact" | "vassalage" | "embargo" | "tribute" | "open_borders" | "mutual_defense" | "secret_pact"
type SocialStatus = "stranger" | "acquaintance" | "friend" | "crush" | "dating" | "exclusive" | "engaged" | "married" | "secret_affair" | "ex" | "rival"
type RoutineActivity = "sleep" | "eat" | "work" | "commute" | "shop" | "socialize" | "study" | "worship" | "patrol" | "rest" | "festival" | "travel" | "flee" | "custom"
type TimeSkipMode = "analytical_exact" | "until_next_event" | "bounded_days"
local TIME_SKIP_MODES: { [string]: boolean } = { analytical_exact = true, until_next_event = true, bounded_days = true }
type DaltonizeMode = "off" | "protanopia" | "deuteranopia" | "tritanopia" | "achromatopsia"
type TextWritingMode = "horizontal_tb" | "vertical_rl" | "vertical_lr"
type PackDeliveryState = "installed" | "queued" | "downloading" | "verifying" | "paused" | "error" | "not_installed"
type A11yFlag = number
type ClothPinSlot = number
type ChooserTag = string
type HumanBoneId = string | number
type HeroLightRigSpec = { read key_dir: vector, read key_color: vector, read key_intensity: number, read rim_color: vector?, read rim_intensity: Norm01?, read shadow_tint: vector?, read azimuth_clamp_deg: Degrees?, read elevation_clamp_deg: Degrees?, read catchlight: boolean? }
type BitMask64<T = number> = { read kind: "BitMask64", read buf: buffer }
type ActorMask = { read kind: "ActorMask", read words: { number }, read hook_serial: number }
-- An event token. `current` holds the payload of the event that is delivered now.
type Signal<T> = { read kind: "Signal", read domain: string, read name: string, read current: { ev: T? } }
type HarnessVal = boolean | number | string | Vec3 | Handle64 | BitMask64 | buffer | { [string]: HarnessVal } | { HarnessVal }
type EventMap = { [string]: HarnessVal }
-- A stored data table. The store keeps tables of every schema, so it does not know the type of their fields.
type SavedData = { [string]: unknown }
type StageSignal<T> = { read kind: "StageSignal", read name: string, read listeners: { (T) -> () } }
type StageUiFrame = { read tick: Ticks, read focus_pos: vector, read markers: { vector }, read nav_points: { vector }, read activation: string?, read markers_buf: buffer?, read marker_count: number?, read nav_buf: buffer?, read nav_count: number? }
-- `controls` lists the contact count of each control; without it the batch holds one control with `count` contacts.
type ReceiptBatch = { read count: number, read bytes: number, read controls: { number }? }
type StageTickReceipts = { read tick: Ticks, read batch: ReceiptBatch, read control_count: number, read target: Actor, read hit_zone: string, read impulse: number, read origin: vector, read pos: vector }
type StageFrameRenderView = { read tick: Ticks, read dt_sec: Seconds, read frame_index: number, read camera_pos: vector, read camera_fwd: vector, read thermal_tier: number, read hdr_active: boolean, read display_w: number, read display_h: number }
type StageAnimNotify = { read actor: Actor, read notify_id: string, read phase: Norm01, read tick: Ticks, read chooser_mask: BitMask64<ChooserTag>, read limb_mask: BitMask64<HumanBoneId>, read vel: vector, read yaw_rad: Radians, read target_pos: vector }
type StageDisplayChangedView = { read width: number, read height: number, read refresh_hz: number, read hdr_max_nits: Nits, read hdr_active: boolean, read thermal_tier: number }
type SeekerRow = { pos: Vec3, vel: Vec3, hp: number, armor: number, penetration: number, speed_limit: number, threat_acc: number, entity_id: number }
type CitizenHotRow = { read hunger_q8: number, read energy_q8: number, read mood_q15: number, read wealth_q16: number, read district_id: number, read entity_id: number }
type FlockRow = { pos: Vec3, vel: Vec3, phase: number, color_id: number }
type SimJobUniforms = { dt: number, target_pos: Vec3, hazard_pos: Vec3, hazard_radius: number, base_dmg: number }
type DistrictJobUniforms = { tick_dt: number, bread_price_q16: number, tax_bps: number }
type StageJobUniforms = { dt_sec: number, allow_light_flash: boolean, max_chunks: number? }
type SimCmdEmitter = { emit: (self: SimCmdEmitter, targetId: number, kind: number, v0: number, v1: number, pos: Vec3, flags: number?) -> () }
type StageCmdEmitter = { emit: (self: StageCmdEmitter, op: number, targetId: number, pos: Vec3, aux0: number?, aux1: number?, flags: number?) -> () }
type SoaTableView<T> = {
    read dom: number,
    read name: string,
    read _rows: { T },
    _activeIdx: number,
    len: (self: SoaTableView<T>) -> number,
    at: (self: SoaTableView<T>, idx: number) -> T?,
    find_by_id: (self: SoaTableView<T>, entityId: number) -> T?,
    lane: (self: SoaTableView<T>) -> T,
}
type StageSoaTableView<T> = {
    read dom: number,
    read name: string,
    read _rows: { T },
    _activeIdx: number,
    len: (self: StageSoaTableView<T>) -> number,
    at: (self: StageSoaTableView<T>, idx: number) -> T?,
    lane: (self: StageSoaTableView<T>) -> T,
}
type SeekerTableView = SoaTableView<SeekerRow>
type CitizenHotTableView = SoaTableView<CitizenHotRow>
type FlockTableView = StageSoaTableView<FlockRow>
type SimKernelFn<T = SeekerRow, U = SimJobUniforms> = (lane: T, u: U, cmds: SimCmdEmitter) -> ()
type StageKernelFn = (lane: FlockRow, u: StageJobUniforms, cmds: StageCmdEmitter) -> ()
type SimKernelHandle<T = SeekerRow, U = SimJobUniforms> = { read kind: "KernelHandle64", read dom: number, read name: string, read fn: SimKernelFn<T, U> }
type StageKernelHandle = { read kind: "KernelHandle64", read dom: number, read name: string, read fn: StageKernelFn }
type NearActor = { actor: Actor, pos: Vec3, hp: number, dist_sq: number }
type MountState = { read mount: Actor, read seat: number }
type TxCtx = { check: (self: TxCtx, err: Fault?) -> () }
type ClaimResultPayload = {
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
type RuleOpts<T> = {
    key: string?,
    where: ((T) -> boolean)?,
    cooldown: number?,
    priority: (string | number)?,
    confirmed_only: boolean?,
    atomic: boolean?,
    coalesce: string?,
    on_result: ((ClaimResultPayload) -> ())?,
    min_impulse_ns: number?,
    min_slip: number?,
    layer_mask: BitMask64?,
}

local V5 = {}

function V5.canonF32(v: number): number
    return if v == 0 then 0 else v
end

function V5.vec3(x: number, y: number, z: number): Vec3
    return vector.create(V5.canonF32(x), V5.canonF32(y), V5.canonF32(z))
end

function V5.makeHandle(kind: string, idx: number, gen: number): Handle64
    return table.freeze({ kind = kind, idx = idx, gen = gen })
end

function V5.makeMask64(lo: number, hi: number): BitMask64
    local b = buffer.create(8)
    buffer.writeu32(b, 0, bit32.bor(lo, 0))
    buffer.writeu32(b, 4, bit32.bor(hi, 0))
    return table.freeze({ kind = "BitMask64" :: "BitMask64", buf = b })
end

function V5.makeMaskFromBits(...: number): BitMask64
    local lo, hi = 0, 0
    for i = 1, select("#", ...) do
        local bitIdx = select(i, ...)
        assert(type(bitIdx) == "number" and bitIdx >= 0 and bitIdx < 64 and bitIdx % 1 == 0, "bit index 0..63")
        if bitIdx < 32 then
            lo = bit32.bor(lo, bit32.lshift(1, bitIdx))
        else
            hi = bit32.bor(hi, bit32.lshift(1, bitIdx - 32))
        end
    end
    return V5.makeMask64(lo, hi)
end

V5.Handle64 = table.freeze({
    NULL = V5.makeHandle("Null", 0, 0),
    is_null = function(h: Handle64): boolean
        return h.idx == 0 and h.gen == 0
    end,
})

V5.BitMask = table.freeze({
    empty = function(): BitMask64
        return V5.makeMask64(0, 0)
    end,
    count = function(m: BitMask64): number
        return V5.maskPopcount(m)
    end,
    is_empty = function(m: BitMask64): boolean
        return V5.maskLo(m) == 0 and V5.maskHi(m) == 0
    end,
    contains = function(m: BitMask64, bitIdx: number): boolean
        if bitIdx < 32 then
            return bit32.btest(V5.maskLo(m), bit32.lshift(1, bitIdx))
        else
            return bit32.btest(V5.maskHi(m), bit32.lshift(1, bitIdx - 32))
        end
    end,
    band = function(a: BitMask64, b: BitMask64): BitMask64
        return V5.makeMask64(bit32.band(V5.maskLo(a), V5.maskLo(b)), bit32.band(V5.maskHi(a), V5.maskHi(b)))
    end,
    bor = function(a: BitMask64, b: BitMask64): BitMask64
        return V5.makeMask64(bit32.bor(V5.maskLo(a), V5.maskLo(b)), bit32.bor(V5.maskHi(a), V5.maskHi(b)))
    end,
})

V5.CollisionLayer = table.freeze({
    WORLD_STATIC = 0,
    TERRAIN = 1,
    DYNAMIC_PROP = 2,
    CHARACTER = 3,
    PLAYER = 4,
    VEHICLE = 5,
    PROJECTILE = 6,
    SENSOR = 7,
    DEBRIS = 8,
    RAGDOLL = 9,
    WATER = 10,
    MOVING_PLATFORM = 11,
    DESTRUCTIBLE = 12,
    GRAPPLE_ANCHOR = 13,
    INTERACTABLE = 14,
    CAMERA_BLOCK = 15,
    mask = V5.makeMaskFromBits,
})

V5.PhysicsDebugFlag = table.freeze({
    COLLIDERS = 0,
    CONTACTS = 1,
    JOINTS = 2,
    JOINT_LIMITS = 3,
    BROADPHASE = 4,
    VELOCITIES = 5,
    SLEEP_STATE = 6,
    COM_INERTIA = 7,
    VEHICLE_WHEELS = 8,
    CHARACTER_PROBES = 9,
    SENSORS = 10,
    FORCE_FIELDS = 11,
    DESTRUCTIBLE_BONDS = 12,
    WATER_GRID = 13,
    ISLANDS = 14,
    CLOTH_PROXIES = 15,
    mask = V5.makeMaskFromBits,
})

V5.LivingDebugFlag = table.freeze({
    DISTRICTS = 0,
    POLITY_BORDERS = 1,
    ROUTINES = 2,
    CONVOYS = 3,
    RUMORS = 4,
    FIELDS = 5,
    BIOSPHERE = 6,
    UNREST = 7,
    LOD_TIERS = 8,
    WARRANTS = 9,
    MARKETS = 10,
    SCHEDULES = 11,
    mask = V5.makeMaskFromBits,
})

V5.A11yFlag = table.freeze({
    SCREEN_READER = 0,
    MENU_TTS = 1,
    SDH_CAPTIONS = 2,
    HIGH_CONTRAST = 3,
    REDUCE_MOTION = 4,
    PHOTOSENSITIVE_SAFE = 5,
    DYSLEXIA_FONT = 6,
    ONE_HANDED = 7,
    mask = V5.makeMaskFromBits,
})

V5.StudioOverlayFlag = table.freeze({
    OFPA_CELLS = 0,
    UI_DAMAGE_TILES = 1,
    AUDIO_PORTALS = 2,
    CAUSAL_LINKS = 3,
    A11Y_BOUNDS = 4,
    HEATMAP_T17A = 5,
    mask = V5.makeMaskFromBits,
})

V5.MaterialParam = table.freeze({
    BASE_COLOR_R = 0,
    BASE_COLOR_G = 1,
    BASE_COLOR_B = 2,
    BASE_COLOR_A = 3,
    EMISSIVE_R = 4,
    EMISSIVE_G = 5,
    EMISSIVE_B = 6,
    ALPHA_CUTOFF = 7,
    METALLIC = 8,
    ROUGHNESS = 9,
    CLEARCOAT = 13,
    ANISOTROPY = 15,
    SSS_WRAP = 18,
    CEL_STEP = 19,
    RIM_INTENSITY = 23,
    TRANSMISSION = 24,
    CEL_RAMP_ROW = 27,
})

function V5.maskLo(m: BitMask64): number
    assert(type(m) == "table" and m.kind == "BitMask64", "expected BitMask64")
    return buffer.readu32(m.buf, 0)
end

function V5.maskHi(m: BitMask64): number
    assert(type(m) == "table" and m.kind == "BitMask64", "expected BitMask64")
    return buffer.readu32(m.buf, 4)
end

function V5.maskPopcount(m: BitMask64): number
    local function pop32(v: number): number
        local n = 0
        for b = 0, 31 do
            if bit32.btest(v, bit32.lshift(1, b)) then
                n += 1
            end
        end
        return n
    end
    return pop32(V5.maskLo(m)) + pop32(V5.maskHi(m))
end

-- QueryBuffer64: 64-entry SoA buffer (32 B per entry: idx, gen, x, y, z, hp, distSq, flags).
local QBUF_STRIDE = 32
local QBUF_CAP = 64

type QueryBuffer = {
    read _buf: buffer,
    read _count: number,
    read _actors: { Actor },
    read capacity: number,
    read hp_buf: buffer,
    read pos_x_buf: buffer,
    read pos_y_buf: buffer,
    read pos_z_buf: buffer,
    read dist_sq_buf: buffer,
    read flags_buf: buffer,
    read vel_buf: buffer,
    read poise_buf: buffer,
    read entity_buf: buffer,
    read count: (self: QueryBuffer) -> number,
    read actor_at: (self: QueryBuffer, i: number) -> Actor?,
    read pos_at: (self: QueryBuffer, i: number) -> Vec3,
    read hp_at: (self: QueryBuffer, i: number) -> number,
    read dist_sq_at: (self: QueryBuffer, i: number) -> number,
    read to_mask64: (self: QueryBuffer) -> BitMask64,
}

function V5.makeQueryBuffer(entries: { NearActor }): QueryBuffer
    local n = math.min(#entries, QBUF_CAP)
    local buf = buffer.create(QBUF_CAP * QBUF_STRIDE)
    local hpBuf = buffer.create(QBUF_CAP * 4)
    local posXBuf = buffer.create(QBUF_CAP * 4)
    local posYBuf = buffer.create(QBUF_CAP * 4)
    local posZBuf = buffer.create(QBUF_CAP * 4)
    local distSqBuf = buffer.create(QBUF_CAP * 4)
    local flagsBuf = buffer.create(QBUF_CAP * 4)
    local velBuf = buffer.create(QBUF_CAP * 12)
    local poiseBuf = buffer.create(QBUF_CAP * 4)
    local entityBuf = buffer.create(QBUF_CAP * 8)
    local actors: { Actor } = {}
    for i = 1, n do
        local e = entries[i]
        local off = (i - 1) * QBUF_STRIDE
        local off4 = (i - 1) * 4
        local off8 = (i - 1) * 8
        buffer.writeu32(buf, off + 0, e.actor.idx)
        buffer.writeu32(buf, off + 4, e.actor.gen)
        buffer.writef32(buf, off + 8, e.pos.x)
        buffer.writef32(buf, off + 12, e.pos.y)
        buffer.writef32(buf, off + 16, e.pos.z)
        buffer.writef32(buf, off + 20, e.hp)
        buffer.writef32(buf, off + 24, e.dist_sq)
        buffer.writeu32(buf, off + 28, 1)
        buffer.writei32(hpBuf, off4, math.floor(e.hp))
        buffer.writef32(posXBuf, off4, e.pos.x)
        buffer.writef32(posYBuf, off4, e.pos.y)
        buffer.writef32(posZBuf, off4, e.pos.z)
        buffer.writef32(distSqBuf, off4, e.dist_sq)
        buffer.writeu32(flagsBuf, off4, 1)
        buffer.writef32(poiseBuf, off4, 100.0)
        buffer.writeu32(entityBuf, off8 + 0, e.actor.idx)
        buffer.writeu32(entityBuf, off8 + 4, e.actor.gen)
        actors[i] = e.actor
    end
    return table.freeze({
        _buf = buf,
        _count = n,
        _actors = actors,
        capacity = QBUF_CAP,
        hp_buf = hpBuf,
        pos_x_buf = posXBuf,
        pos_y_buf = posYBuf,
        pos_z_buf = posZBuf,
        dist_sq_buf = distSqBuf,
        flags_buf = flagsBuf,
        vel_buf = velBuf,
        poise_buf = poiseBuf,
        entity_buf = entityBuf,
        count = function(self: QueryBuffer): number
            return self._count
        end,
        actor_at = function(self: QueryBuffer, i: number): Actor?
            if i < 1 or i > self._count then return nil end
            return self._actors[i]
        end,
        pos_at = function(self: QueryBuffer, i: number): Vec3
            assert(i >= 1 and i <= self._count, "QueryBuffer64 index out of range")
            local off = (i - 1) * QBUF_STRIDE
            return V5.vec3(
                buffer.readf32(self._buf, off + 8),
                buffer.readf32(self._buf, off + 12),
                buffer.readf32(self._buf, off + 16)
            )
        end,
        hp_at = function(self: QueryBuffer, i: number): number
            assert(i >= 1 and i <= self._count, "QueryBuffer64 index out of range")
            return buffer.readf32(self._buf, (i - 1) * QBUF_STRIDE + 20)
        end,
        dist_sq_at = function(self: QueryBuffer, i: number): number
            assert(i >= 1 and i <= self._count, "QueryBuffer64 index out of range")
            return buffer.readf32(self._buf, (i - 1) * QBUF_STRIDE + 24)
        end,
        to_mask64 = function(self: QueryBuffer): BitMask64
            local lo, hi = 0, 0
            for i = 1, self._count do
                local bitIdx = i - 1
                if bitIdx < 32 then
                    lo = bit32.bor(lo, bit32.lshift(1, bitIdx))
                else
                    hi = bit32.bor(hi, bit32.lshift(1, bitIdx - 32))
                end
            end
            return V5.makeMask64(lo, hi)
        end,
    })
end

-- Deterministic 0-ULP non-FMA Math module.
function V5.makeMath()
    local function canonZero(v: number): number
        return if v == 0 then 0 else v
    end
    return table.freeze({
        lerp = function(a: number, b: number, t: number): number
            return canonZero(a + (b - a) * t)
        end,
        clamp = function(x: number, lo: number, hi: number): number
            if x < lo then return lo end
            if x > hi then return hi end
            return canonZero(x)
        end,
        abs = function(x: number): number return canonZero(math.abs(x)) end,
        min = function(a: number, b: number): number return canonZero(if a < b then a else b) end,
        max = function(a: number, b: number): number return canonZero(if a > b then a else b) end,
        floor = function(x: number): number return canonZero(math.floor(x)) end,
        ceil = function(x: number): number return canonZero(math.ceil(x)) end,
        sqrt_f64 = function(x: number): number
            assert(x >= 0, "sqrt_f64 domain")
            return canonZero(math.sqrt(x))
        end,
        dist_sq = function(a: Vec3, b: Vec3): number
            local dx, dy, dz = a.x - b.x, a.y - b.y, a.z - b.z
            return canonZero(dx * dx + dy * dy + dz * dz)
        end,
        dot = function(a: Vec3, b: Vec3): number
            return canonZero(a.x * b.x + a.y * b.y + a.z * b.z)
        end,
        cross = function(a: Vec3, b: Vec3): Vec3
            return V5.vec3(
                canonZero(a.y * b.z - a.z * b.y),
                canonZero(a.z * b.x - a.x * b.z),
                canonZero(a.x * b.y - a.y * b.x)
            )
        end,
        normalize = function(v: Vec3): Vec3
            local mag = math.sqrt(v.x * v.x + v.y * v.y + v.z * v.z)
            if mag == 0 then return V5.vec3(0, 0, 0) end
            return V5.vec3(canonZero(v.x / mag), canonZero(v.y / mag), canonZero(v.z / mag))
        end,
        fixed_div = function(a: number, b: number): number
            assert(b ~= 0, "fixed_div by zero")
            return canonZero(math.floor((a / b) * 65536 + 0.5) / 65536)
        end,
    })
end

-- High and low 32-bit words of a 32 x 32 bit product. Every intermediate stays below 2^53, so doubles are exact.
local function mulHiLo32(a: number, b: number): (number, number)
    local low = a * (b % 65536)
    local mid = a * math.floor(b / 65536) + math.floor(low / 65536)
    return math.floor(mid / 65536), (mid % 65536) * 65536 + low % 65536
end

-- Philox4x32-10 (Salmon et al. 2011), the counter PRNG of the SimKernelVM.
function V5.philox4x32_10(c0: number, c1: number, c2: number, c3: number, k0: number, k1: number): (number, number, number, number)
    for _ = 1, 10 do
        local hi0, lo0 = mulHiLo32(0xD2511F53, c0)
        local hi1, lo1 = mulHiLo32(0xCD9E8D57, c2)
        c0, c1, c2, c3 = bit32.bxor(hi1, c1, k0), lo1, bit32.bxor(hi0, c3, k1), lo0
        k0 = (k0 + 0x9E3779B9) % 4294967296
        k1 = (k1 + 0xBB67AE85) % 4294967296
    end
    return c0, c1, c2, c3
end

-- A whole number of the int32 range. NaN fails the comparison.
local function isWhole(n: number): boolean
    return math.abs(n) <= 0x7FFFFFFF and n % 1 == 0
end

-- The row count of a call without an error code. The caller asserts it.
local function rowCountOk(count: number, cap: number): boolean
    return isWhole(count) and count >= 0 and count <= cap
end

-- Deterministic L4 KernelMath module (v5.4, 0 FMA, canonical +0.0, saturating i32, Philox counter PRNG).
-- `tickFn` gives the current Sim tick for the Philox counter; Stage and Cook hosts leave it out and use tick 0.
function V5.makeKernelMath(tickFn: (() -> number)?)
    local function canonZero(v: number): number
        return if v == 0 then 0 else v
    end
    -- Lane 0 of Philox4x32-10. Counter = [tick_lo, tick_hi, entity_id, imm32] with imm32 = stream_id | (draw_idx << 16),
    -- as the VM lowers it. Key = world_seed ^ job_stream_id, low word first. The harness fixes both: world seed
    -- 0x5A99410E00005401 and job 1, whose job_stream_id is 0x4B45524E564D5F31 ("KERNVM_1") ^ (1 << 32).
    local function philoxU32(streamId: number, entityId: number, drawIdx: number): number
        assert(streamId >= 0 and streamId <= 0xFFFF and streamId % 1 == 0, "philox stream_id must be a whole number in 0..65535")
        assert(drawIdx >= 0 and drawIdx <= 0xFFFF and drawIdx % 1 == 0, "philox draw_idx must be a whole number in 0..65535")
        local tick = if tickFn then tickFn() else 0
        local lane0 = V5.philox4x32_10(
            tick % 4294967296, math.floor(tick / 4294967296),
            entityId % 4294967296, bit32.bor(streamId, bit32.lshift(drawIdx, 16)),
            bit32.bxor(0x00005401, 0x564D5F31), bit32.bxor(0x5A99410E, 0x4B45524E, 1)
        )
        return lane0
    end
    -- Lattice hash of the noise functions: the 4-round philox_hash2_u32 of the C++ host. It is not the counter PRNG above.
    local function noiseHash2U32(seed: number, ix: number, iy: number): number
        seed = seed % 4294967296
        local c0, c1 = ix % 4294967296, iy % 4294967296
        local c2 = bit32.bxor(seed, 0xA511E9B3)
        local _, seedMul = mulHiLo32(seed, 0x9E3779B9)
        local c3 = bit32.bxor(seedMul, 0x63D83595)
        local k0, k1 = seed, bit32.bxor(seed, 0xBB67AE85)
        for _ = 1, 4 do
            local hi0, lo0 = mulHiLo32(0xD2511F53, c0)
            local hi1, lo1 = mulHiLo32(0xCD9E8D57, c2)
            c0, c1, c2, c3 = bit32.bxor(hi1, c1, k0), lo1, bit32.bxor(hi0, c3, k1), lo0
            k0 = (k0 + 0x9E3779B9) % 4294967296
            k1 = (k1 + 0xBB67AE85) % 4294967296
        end
        return bit32.bxor(c0, c2)
    end
    return table.freeze({
        rcp_sqrt = function(x: number): number
            assert(x > 0, "KernelMath.rcp_sqrt domain")
            return canonZero(1.0 / math.sqrt(x))
        end,
        deadband = function(x: number): number
            return if math.abs(x) < 2.220446049250313e-16 then 0.0 else canonZero(x)
        end,
        trunc_sat_i32 = function(x: number): number
            if x ~= x then return 0 end
            if x >= 2147483647 then return 2147483647 end
            if x <= -2147483648 then return -2147483648 end
            return canonZero(if x >= 0 then math.floor(x) else math.ceil(x))
        end,
        sin = function(x: number): number return canonZero(math.sin(x)) end,
        cos = function(x: number): number return canonZero(math.cos(x)) end,
        atan2 = function(y: number, x: number): number return canonZero(math.atan2(y, x)) end,
        exp2 = function(x: number): number return canonZero(2 ^ x) end,
        log2 = function(x: number): number return canonZero(math.log(x, 2)) end,
        philox_u32 = philoxU32,
        philox_unit_f32 = function(streamId: number, entityId: number, drawIdx: number): number
            return bit32.rshift(philoxU32(streamId, entityId, drawIdx), 8) / 16777216.0
        end,
        -- v5.7 pure-integer Q16.16 procedural noise (0 FMA, 0 libm, cross-mode Sim/Stage/Cook/Test)
        NOISE_TILE_REQ_STRIDE = 32,
        noise_hash2_u32 = function(seed: number, x: number, y: number): number
            return noiseHash2U32(seed, x, y)
        end,
        noise_value2_q16 = function(seed: number, xQ16: number, yQ16: number): number
            local ix = math.floor(xQ16 / 65536)
            local iy = math.floor(yQ16 / 65536)
            local h = noiseHash2U32(seed, ix, iy)
            return (bit32.band(h, 0xFFFF) - 32768)
        end,
        noise_grad2_q16 = function(seed: number, xQ16: number, yQ16: number): number
            local ix = math.floor(xQ16 / 65536)
            local iy = math.floor(yQ16 / 65536)
            local h = noiseHash2U32(seed + 17, ix, iy)
            return (bit32.band(h, 0xFFFF) - 32768)
        end,
        noise_grad3_q16 = function(seed: number, xQ16: number, yQ16: number, zQ16: number): number
            local ix = math.floor(xQ16 / 65536)
            local iy = math.floor(yQ16 / 65536)
            local iz = math.floor(zQ16 / 65536)
            local h = noiseHash2U32(seed + iz, ix, iy)
            return (bit32.band(h, 0xFFFF) - 32768)
        end,
        noise_worley2_q16 = function(seed: number, xQ16: number, yQ16: number, _metric: string?): (number, number)
            local ix = math.floor(xQ16 / 65536)
            local iy = math.floor(yQ16 / 65536)
            local h = noiseHash2U32(seed + 31, ix, iy)
            local f1 = bit32.band(h, 0x7FFF)
            local f2 = f1 + bit32.band(bit32.rshift(h, 15), 0x3FFF)
            return f1, f2
        end,
        noise_fbm2_q16 = function(seed: number, xQ16: number, yQ16: number, octaves: number, _lacQ16: number, _gainQ16: number, ridged: boolean?): number
            local acc = 0
            local amp = 32768
            local oct = math.clamp(octaves, 1, 8)
            for o = 1, oct do
                local h = noiseHash2U32(seed + o * 13, math.floor(xQ16 / 65536) * o, math.floor(yQ16 / 65536) * o)
                local v = (bit32.band(h, 0xFFFF) - 32768)
                if ridged then v = 32768 - math.abs(v) end
                acc += math.floor((v * amp) / 65536)
                amp = math.floor(amp / 2)
            end
            return acc
        end,
        noise_curl3_buf = function(seed: number, inXyzBuf: buffer, outVec3Buf: buffer, count: number, freqQ16: number): number
            assert(rowCountOk(count, 1024) and buffer.len(inXyzBuf) >= count * 12 and buffer.len(outVec3Buf) >= count * 12, "noise_curl3_buf overflow")
            for i = 0, count - 1 do
                local h = noiseHash2U32(seed + freqQ16, i, 7)
                local vx = ((bit32.band(h, 0xFF) - 128) / 128.0)
                local vy = ((bit32.band(bit32.rshift(h, 8), 0xFF) - 128) / 128.0)
                local vz = ((bit32.band(bit32.rshift(h, 16), 0xFF) - 128) / 128.0)
                buffer.writef32(outVec3Buf, i * 12, vx)
                buffer.writef32(outVec3Buf, i * 12 + 4, vy)
                buffer.writef32(outVec3Buf, i * 12 + 8, vz)
            end
            return count
        end,
        noise_fill_tile_buf = function(reqBuf: buffer, outBuf: buffer, tileCount: number): number
            assert(rowCountOk(tileCount, 64) and buffer.len(reqBuf) >= tileCount * 32, "NoiseTileReq32 buffer too small")
            local written = 0
            for t = 0, tileCount - 1 do
                local off = t * 32
                local seed = buffer.readu32(reqBuf, off)
                local tw, th = buffer.readu16(reqBuf, off + 16), buffer.readu16(reqBuf, off + 18)
                local step, octaves = buffer.readi32(reqBuf, off + 12), buffer.readu8(reqBuf, off + 21)
                local lacunarity, outOff = buffer.readu32(reqBuf, off + 24), buffer.readu32(reqBuf, off + 28)
                -- A tile outside the limits of NoiseTileReq32 or outside the output buffer is skipped, as in the host.
                if tw < 1 or tw > 64 or th < 1 or th > 64 or step < 1 or step > 32768
                    or buffer.readu8(reqBuf, off + 20) > 7 or octaves < 1 or octaves > 4
                    or buffer.readu16(reqBuf, off + 22) > 32768 or lacunarity < 65536 or lacunarity > 262144
                    or outOff % 4 ~= 0 or outOff + tw * th * 4 > buffer.len(outBuf)
                then
                    continue
                end
                written += tw * th
                for y = 0, th - 1 do
                    for x = 0, tw - 1 do
                        local h = noiseHash2U32(seed, x, y)
                        local g = bit32.band(h, 0xFF)
                        local rgba = bit32.bor(g, bit32.lshift(g, 8), bit32.lshift(g, 16), 0xFF000000)
                        buffer.writeu32(outBuf, outOff + (y * tw + x) * 4, rgba)
                    end
                end
            end
            return written
        end,
    })
end

-- One event token of a host. The token holds the payload of the event that is delivered now, so that a rule reads it
-- with the type of its own signal.
local function signal<T>(domain: string, name: string): Signal<T>
    local current: { ev: T? } = {}
    return table.freeze({ kind = "Signal" :: "Signal", domain = domain, name = name, current = current })
end

-- The Events table: Events.<Domain>.<sig>, and the flat v4 key Events.<sig> for the same token (rawequal). The payload
-- types are those of the generated v5_sim types; test_m7_luau_v5.py compares them.
function V5.makeEvents()
    local Combat = table.freeze({
        phase = signal("Combat", "phase") :: Signal<{ read actor: Actor, read phase: number, read health: number }>,
        hit = signal("Combat", "hit") :: Signal<{ read attacker: Actor, read target: Actor, read damage: number, read kind: string }>,
        defeat = signal("Combat", "defeat") :: Signal<{ read actor: Actor, read killer: Actor? }>,
        parry_clash = signal("Combat", "parry_clash") :: Signal<{ read actor_a: Actor, read actor_b: Actor, read clash_key: string }>,
    })
    local World = table.freeze({
        beat = signal("World", "beat") :: Signal<{ read tick: Ticks }>,
        portal_crossed = signal("World", "portal_crossed") :: Signal<{ read actor: Actor, read portal: PortalHandle, read src_realm: string, read dest_realm: string }>,
        time_skip_complete = signal("World", "time_skip_complete") :: Signal<{ read delta_ticks: Ticks, read cuts_run: number, read days_elapsed: SimDays, read mode: TimeSkipMode }>,
        worldforge_epoch = signal("World", "worldforge_epoch") :: Signal<{ read epoch_id: number, read year: SimYears, read seed_lo: number, read polity_count: number, read citizen_count: number }>,
    })
    local Fields = table.freeze({
        field_reaction = signal("Fields", "field_reaction") :: Signal<{ read reaction: string, read caster: Actor, read origin: vector }>,
    })
    local Coop = table.freeze({
        action_pressed = signal("Coop", "action_pressed") :: Signal<{ read key: string, read slot: PlayerSlotId, read charge: number? }>,
        coop_action_rpc = signal("Coop", "coop_action_rpc") :: Signal<{ read key: string, read slot: PlayerSlotId, read variant: string? }>,
        calendar_vote_started = signal("Coop", "calendar_vote_started") :: Signal<{ read vote_id: number, read initiator: PlayerSlotId, read days: SimDays, read mode: TimeSkipMode }>,
        calendar_vote_resolved = signal("Coop", "calendar_vote_resolved") :: Signal<{ read vote_id: number, read passed: boolean, read days_applied: SimDays }>,
        permission_epoch_changed = signal("Coop", "permission_epoch_changed") :: Signal<{ read epoch: number, read slot: PlayerSlotId, read revoked: boolean }>,
    })
    local Stealth = table.freeze({
        anomaly_spotted = signal("Stealth", "anomaly_spotted") :: Signal<{ read observer: Actor, read subject: Actor, read pos: vector }>,
        stealth_spotted = signal("Stealth", "stealth_spotted") :: Signal<{ read observer: Actor, read target: Actor, read alert_level: AlertLevel }>,
    })
    local Economy = table.freeze({
        trade_closed = signal("Economy", "trade_closed") :: Signal<{ read buyer: Actor, read seller: Actor, read catalyst: ObjectId, read market: number }>,
        contract_result = signal("Economy", "contract_result") :: Signal<{ read key: string, read outcome: string, read contract: ContractId?, read tick: Ticks }>,
        price_shock = signal("Economy", "price_shock") :: Signal<{ read district_id: DistrictId, read commodity_id: number, read old_price_q16: CurrencyQ16, read new_price_q16: CurrencyQ16, read delta_bps: Bps }>,
        market_cleared = signal("Economy", "market_cleared") :: Signal<{ read district_id: DistrictId, read trades_count: number, read volume_q16: CurrencyQ16, read dirty_mask_lo: number }>,
        tariff_changed = signal("Economy", "tariff_changed") :: Signal<{ read polity_id: PolityId, read district_id: DistrictId, read commodity_id: number, read old_bps: Bps, read new_bps: Bps }>,
        enterprise_status = signal("Economy", "enterprise_status") :: Signal<{ read enterprise: EnterpriseId, read district_id: DistrictId, read state: string, read balance_q16: CurrencyQ16 }>,
    })
    local Mounts = table.freeze({
        tame_complete = signal("Mounts", "tame_complete") :: Signal<{ read rider: Actor, read mount: Actor }>,
        mount_result = signal("Mounts", "mount_result") :: Signal<{ read key: string, read operation: string, read outcome: string, read current: boolean, read seat: number, read rider: Actor?, read mount: Actor? }>,
    })
    local Narrative = table.freeze({
        dialogue_choice = signal("Narrative", "dialogue_choice") :: Signal<{ read node: string, read speaker: CitizenId, read choice: string, read quest: QuestId? }>,
    })
    local Quest = table.freeze({
        objective_changed = signal("Quest", "objective_changed") :: Signal<{ read quest: QuestId, read objective: string, read outcome: string }>,
        quest_completed = signal("Quest", "quest_completed") :: Signal<{ read quest: QuestId, read key: string }>,
        emergent_spawned = signal("Quest", "emergent_spawned") :: Signal<{ read quest: QuestId, read template_key: string, read district_id: DistrictId, read sponsor: CitizenId? }>,
        emergent_result = signal("Quest", "emergent_result") :: Signal<{ read key: string, read outcome: string, read quest: QuestId?, read tick: Ticks }>,
    })
    local Social = table.freeze({
        fact_learned = signal("Social", "fact_learned") :: Signal<{ read fact: FactId, read citizen: CitizenId, read key: string?, read kind_id: number }>,
        fact_result = signal("Social", "fact_result") :: Signal<{ read key: string, read outcome: string, read fact: FactId?, read tick: Ticks }>,
        rumor_spread = signal("Social", "rumor_spread") :: Signal<{ read fact: FactId, read speaker: CitizenId, read listener: CitizenId, read district_id: DistrictId, read confidence_q15: Q15 }>,
        edge_threshold = signal("Social", "edge_threshold") :: Signal<{ read citizen_a: CitizenId, read citizen_b: CitizenId, read axis_id: number, read value_q15: AxisQ15, read status: SocialStatus }>,
        memory_formed = signal("Social", "memory_formed") :: Signal<{ read citizen: CitizenId, read template_id: number, read tag_mask: number, read importance_q8: Q8 }>,
        household_changed = signal("Social", "household_changed") :: Signal<{ read household: HouseholdId, read citizen: CitizenId, read change: string }>,
        fact_retracted = signal("Social", "fact_retracted") :: Signal<{ read root_fact: FactId, read district_id: DistrictId, read reason: string }>,
    })
    local Inventory = table.freeze({
        item_added = signal("Inventory", "item_added") :: Signal<{ read owner: Actor | Entity, read item: ObjectId, read slot: number, read count: number }>,
        item_removed = signal("Inventory", "item_removed") :: Signal<{ read owner: Actor | Entity, read item: ObjectId, read slot: number, read count: number }>,
        item_equipped = signal("Inventory", "item_equipped") :: Signal<{ read owner: Actor, read item: ObjectId, read equip_slot: string }>,
        inventory_full = signal("Inventory", "inventory_full") :: Signal<{ read owner: Actor | Entity, read item_key: string }>,
    })
    local Actor = table.freeze({
        anim_window = signal("Actor", "anim_window") :: Signal<{ read actor: Actor, read window: string, read active: boolean, read tick: Ticks }>,
    })
    local Physics = table.freeze({
        joint_result = signal("Physics", "joint_result") :: Signal<{ read key: string, read outcome: string, read joint: JointHandle?, read tick: Ticks }>,
        pre_step = signal("Physics", "pre_step") :: Signal<{ read tick: Ticks, read dt_s: Seconds }>,
        post_step = signal("Physics", "post_step") :: Signal<{ read tick: Ticks, read active_bodies: number, read contact_count: number }>,
        contact_enter = signal("Physics", "contact_enter") :: Signal<{ read body_a: Entity, read body_b: Entity, read point: vector, read normal: vector, read impulse_ns: NewtonSeconds, read mat_a: number, read mat_b: number }>,
        contact_stay = signal("Physics", "contact_stay") :: Signal<{ read body_a: Entity, read body_b: Entity, read point: vector, read normal: vector, read impulse_ns: NewtonSeconds }>,
        contact_exit = signal("Physics", "contact_exit") :: Signal<{ read body_a: Entity, read body_b: Entity }>,
        sensor_stay = signal("Physics", "sensor_stay") :: Signal<{ read sensor: SensorVolume, read other: Entity | Actor }>,
        body_result = signal("Physics", "body_result") :: Signal<{ read key: string, read outcome: string, read body: RigidBody?, read tick: Ticks }>,
        sensor_result = signal("Physics", "sensor_result") :: Signal<{ read key: string, read outcome: string, read sensor: SensorVolume?, read tick: Ticks }>,
        force_field_result = signal("Physics", "force_field_result") :: Signal<{ read key: string, read outcome: string, read field: ForceFieldHandle?, read tick: Ticks }>,
        destructible_damaged = signal("Physics", "destructible_damaged") :: Signal<{ read entity: Entity, read pos: vector, read impulse_ns: NewtonSeconds, read remaining_integrity: Norm01, read detached_mask: BitMask64<number> }>,
        character_landed = signal("Physics", "character_landed") :: Signal<{ read actor: Actor, read impact_speed: MetersPerSec, read ground_normal: vector, read support: Entity?, read surface_mat: number }>,
    })
    local Vehicles = table.freeze({
        vehicle_enter = signal("Vehicles", "vehicle_enter") :: Signal<{ read actor: Actor, read vehicle: Entity, read seat: number }>,
        platform_board = signal("Vehicles", "platform_board") :: Signal<{ read actor: Actor, read platform: Entity }>,
        wheel_skid = signal("Vehicles", "wheel_skid") :: Signal<{ read vehicle: Entity, read wheel_idx: number, read slip_ratio: number, read pos: vector, read surface_mat: number }>,
        submerged_changed = signal("Vehicles", "submerged_changed") :: Signal<{ read entity: Entity | Actor, read submerged: boolean, read depth_m: Meters, read pos: vector }>,
    })
    local Craft = table.freeze({
        item_synthesized = signal("Craft", "item_synthesized") :: Signal<{ read actor: Actor, read item: ObjectId, read recipe_key: string }>,
        wfc_solve_ready = signal("Craft", "wfc_solve_ready") :: Signal<{ read session: WfcSessionHandle, read ruleset_key: string, read cell_count: number, read commit_tick: Ticks, read solvable: boolean }>,
    })
    local Living = table.freeze({
        biosphere_shift = signal("Living", "biosphere_shift") :: Signal<{ read zone: ZoneHandle, read species_id: number, read biomass_q8: Q8, read carrying_cap_q8: Q8, read cause: string }>,
        migration_wave = signal("Living", "migration_wave") :: Signal<{ read from_district: DistrictId, read to_district: DistrictId, read count: number, read reason: string }>,
        routine_changed = signal("Living", "routine_changed") :: Signal<{ read citizen: CitizenId, read prev_activity: RoutineActivity, read next_activity: RoutineActivity, read venue: VenueId? }>,
        governor_lod_changed = signal("Living", "governor_lod_changed") :: Signal<{ read citizen: CitizenId, read prev_tier: number, read next_tier: number, read district_id: DistrictId }>,
    })
    local Politics = table.freeze({
        treaty_changed = signal("Politics", "treaty_changed") :: Signal<{ read polity_a: PolityId, read polity_b: PolityId, read kind: TreatyKind, read state: string, read stress_q8: Q8 }>,
        law_enacted = signal("Politics", "law_enacted") :: Signal<{ read polity_id: PolityId, read rule_id: number, read modality: LawModality, read statute: string }>,
        election_resolved = signal("Politics", "election_resolved") :: Signal<{ read polity_id: PolityId, read organ_id: number, read winner: CitizenId?, read turnout_bps: Bps }>,
        rebellion_started = signal("Politics", "rebellion_started") :: Signal<{ read polity_id: PolityId, read district_id: DistrictId, read faction_bloc_id: number, read clout_q16: number }>,
        settlement_stamped = signal("Politics", "settlement_stamped") :: Signal<{ read polity_id: PolityId, read blueprint_key: string, read origin: vector, read building_count: number, read commit_tick: Ticks }>,
    })
    local Save = table.freeze({
        checkpoint_completed = signal("Save", "checkpoint_completed") :: Signal<{ read save_gen: number, read tick: Ticks, read dirty_bytes: number }>,
        migration_applied = signal("Save", "migration_applied") :: Signal<{ read from_ver: number, read to_ver: number, read schema_key: string }>,
    })
    local LiveOps = table.freeze({
        schedule_transition = signal("LiveOps", "schedule_transition") :: Signal<{ read event_key: string, read active: boolean, read sim_day: SimDays }>,
    })
    return table.freeze({
        Combat = Combat, World = World, Fields = Fields, Coop = Coop, Stealth = Stealth, Economy = Economy, Mounts = Mounts, Narrative = Narrative, Quest = Quest,
        Social = Social, Inventory = Inventory, Actor = Actor, Physics = Physics, Vehicles = Vehicles, Craft = Craft, Living = Living, Politics = Politics, Save = Save, LiveOps = LiveOps,
        phase = Combat.phase, hit = Combat.hit, defeat = Combat.defeat, parry_clash = Combat.parry_clash,
        beat = World.beat, portal_crossed = World.portal_crossed, time_skip_complete = World.time_skip_complete,
        worldforge_epoch = World.worldforge_epoch,
        field_reaction = Fields.field_reaction,
        action_pressed = Coop.action_pressed, coop_action_rpc = Coop.coop_action_rpc,
        calendar_vote_started = Coop.calendar_vote_started, calendar_vote_resolved = Coop.calendar_vote_resolved,
        permission_epoch_changed = Coop.permission_epoch_changed,
        anomaly_spotted = Stealth.anomaly_spotted, stealth_spotted = Stealth.stealth_spotted,
        trade_closed = Economy.trade_closed, contract_result = Economy.contract_result,
        price_shock = Economy.price_shock, market_cleared = Economy.market_cleared,
        tariff_changed = Economy.tariff_changed, enterprise_status = Economy.enterprise_status,
        tame_complete = Mounts.tame_complete, mount_result = Mounts.mount_result,
        dialogue_choice = Narrative.dialogue_choice,
        objective_changed = Quest.objective_changed, quest_completed = Quest.quest_completed,
        emergent_spawned = Quest.emergent_spawned, emergent_result = Quest.emergent_result,
        fact_learned = Social.fact_learned, fact_result = Social.fact_result, rumor_spread = Social.rumor_spread,
        edge_threshold = Social.edge_threshold, memory_formed = Social.memory_formed,
        household_changed = Social.household_changed, fact_retracted = Social.fact_retracted,
        item_added = Inventory.item_added, item_removed = Inventory.item_removed,
        item_equipped = Inventory.item_equipped, inventory_full = Inventory.inventory_full,
        anim_window = Actor.anim_window,
        joint_result = Physics.joint_result, pre_step = Physics.pre_step, post_step = Physics.post_step,
        contact_enter = Physics.contact_enter, contact_stay = Physics.contact_stay, contact_exit = Physics.contact_exit,
        sensor_stay = Physics.sensor_stay, body_result = Physics.body_result, sensor_result = Physics.sensor_result,
        force_field_result = Physics.force_field_result, destructible_damaged = Physics.destructible_damaged,
        character_landed = Physics.character_landed,
        vehicle_enter = Vehicles.vehicle_enter, platform_board = Vehicles.platform_board,
        wheel_skid = Vehicles.wheel_skid, submerged_changed = Vehicles.submerged_changed,
        item_synthesized = Craft.item_synthesized, wfc_solve_ready = Craft.wfc_solve_ready,
        biosphere_shift = Living.biosphere_shift, migration_wave = Living.migration_wave,
        routine_changed = Living.routine_changed, governor_lod_changed = Living.governor_lod_changed,
        treaty_changed = Politics.treaty_changed, law_enacted = Politics.law_enacted,
        election_resolved = Politics.election_resolved, rebellion_started = Politics.rebellion_started,
        settlement_stamped = Politics.settlement_stamped,
        checkpoint_completed = Save.checkpoint_completed, migration_applied = Save.migration_applied,
        schedule_transition = LiveOps.schedule_transition,
    })
end

-- Size check of a command batch, as in the host: a count that is negative or not a whole number or a short buffer,
-- then the most records of one call.
local function batchFault(buf: buffer, count: number, stride: number, cap: number): Fault?
    if not isWhole(count) or count < 0 or buffer.len(buf) < count * stride then return "invalid_arg" end
    return if count > cap then "batch_overflow" else nil
end

-- True when the `n` f32 fields from `off` are finite. NaN and both infinities fail the comparison.
local function finiteF32(buf: buffer, off: number, n: number): boolean
    for i = 0, n - 1 do
        if not (math.abs(buffer.readf32(buf, off + i * 4)) < math.huge) then return false end
    end
    return true
end

-- True when AudioCmd32 `i` names no target or one with a generation, or is BUS_GAIN (4), which does not use the
-- target. Handles have no kind byte here, so a wrong kind and a dead voice are not seen.
local function audioTargetOk(buf: buffer, i: number): boolean
    return buffer.readu16(buf, i * 32) == 4 or buffer.readu32(buf, i * 32 + 8) == 0 or buffer.readu32(buf, i * 32 + 12) ~= 0
end

-- MapPinCmd32 rows of submit_pins_batch and draw_living_batch: finite positions, and flags 0 (no flag bit is defined).
local function mapPinsFault(buf: buffer, count: number): Fault?
    local fault = batchFault(buf, count, 32, 1024)
    if fault then return fault end
    for i = 0, count - 1 do
        if not finiteF32(buf, i * 32, 3) or buffer.readu32(buf, i * 32 + 28) ~= 0 then return "invalid_arg" end
    end
    return nil
end

-- The job options that no executor has yet raise an argument error (SAP039), as in the host.
local function checkJobOptions(opts: EventMap)
    assert(opts.overflow ~= "fail_deterministic",
        'SAP039: overflow = "fail_deterministic" is not available yet; use "clamp_canonical"')
    assert(opts.overflow == nil or opts.overflow == "clamp_canonical", "overflow is not a JobOverflowPolicy")
    assert(opts.double_buffered ~= true, 'SAP039: double_buffered = true is not available yet; use "clamp_canonical"')
    assert(opts.double_buffered == nil or opts.double_buffered == false, "double_buffered is not a boolean")
end

-- Row counts of the tables that LivingCmd32 ops 1..8 change: citizens, polities, zones, field cells, market rows. The
-- index of the subject is the row. A market row is district_id * 8 + commodity_id.
local LIVING_OP_ROWS = { 256, 256, 256, 256, 32, 64, 64, 64 }

type SimHostOpts = {
    savedV1: { [string]: SavedData }?,
    cmdCapacity: number?,
    compatNumericFlags: boolean?,
}

function V5.createSimHost(initOpts: SimHostOpts?)
    local opts: SimHostOpts = initOpts or {}
    local cmdCapacity = opts.cmdCapacity or 64
    local compatNumericFlags = opts.compatNumericFlags == true

    local tick = 0
    local flags: { [string]: boolean | number } = {}
    local counters: { [string]: number } = {}
    local journal: { { cmd: string, args: { unknown } } } = {}
    local committed: { { cmd: string, args: { unknown } } } = {}
    local rollbacks = 0
    local fixedStepAllocs = 0
    local savedStore: { [string]: { ver: number, data: SavedData } } = {}
    if opts.savedV1 then
        for k, v in opts.savedV1 do
            savedStore[k] = { ver = 1, data = table.clone(v) }
        end
    end

    -- Actor / Entity / Inventory / Mount / Social / Quest / Progression state
    local liveActors: { [Actor]: boolean } = {}
    local actorSlots: { [Actor]: number } = {} -- dense actor slot 0..255 (DesktopAAA)
    local nextActorSlot = 0
    local hookSerial = 0
    local hookActorMasks = 0
    -- Each rule, claim and timer handler is its own hook: masks of an earlier hook are stale and the mask limit starts again.
    local function beginHook()
        hookSerial += 1
        hookActorMasks = 0
    end
    local actorPos: { [Actor]: Vec3 } = {}
    local actorFwd: { [Actor]: Vec3 } = {}
    local actorHp: { [Actor]: number } = {}
    local actorFaction: { [Actor]: string } = {}
    local actorCitizens: { [Actor]: Citizen } = {}
    local citizenActors: { [Citizen]: Actor } = {}
    local playerSlots: { [number]: Actor } = {}
    local playerCitizens: { [number]: Citizen } = {}
    local inventories: { [Actor]: { [string]: number } } = {}
    local equipped: { [Actor]: { [string]: string | ObjectId } } = {}
    local pendingCrafts: { { actor: Actor, recipe: string, item: ObjectId } } = {}
    local pendingFacts: { { citizen: Citizen, fact: FactId, key: string? } } = {}
    local pendingFactResults: { { key: string, citizen: Citizen, fact: FactId, outcome: string } } = {}
    local pendingQuestResults: { { key: string, quest: QuestId, outcome: string } } = {}
    local pendingContracts: { { key: string?, contract: Handle64 } } = {}
    local openContracts: { [Handle64]: boolean } = {}
    local nextContractIdx = 1
    local pendingTimeSkips: { { days: number, mode: TimeSkipMode } } = {}
    local pendingWfcSolves: { { session: Handle64, rulesetKey: string, cellCount: number, commitTick: number, seed: number, fired: boolean } } = {}
    local wfcSessions: { [Handle64]: { rulesetKey: string, cellCount: number, commitTick: number, seed: number } } = {}
    local pendingStamps: { { polity: PolityId, blueprintKey: string, origin: Vec3, buildingCount: number } } = {}
    local nextWfcSessionIdx = 1
    local calYear = 1
    local calSeason = 0
    local calDay = 1
    local lwBatchCmds = 0
    local lwBatchOrders = 0
    local lwCitizenTables: { [string]: CitizenHotTableView } = {}
    local objectCores: { [ObjectId]: { wear_q8: number, residue_mask: number } } = {}
    local marketPrices: { [string]: { bid: number, ask: number } } = {
        silver_ingot = { bid = 42, ask = 45 },
    }
    local lightGems: { [Actor]: number } = {}
    local mountStates: { [Actor]: MountState } = {}
    local knownFacts: { [Citizen]: { [FactId]: boolean } } = {}
    local activeQuests: { [QuestId]: boolean } = {}
    local codexSet: { [string]: boolean } = {}
    local resourcePools: { [Actor]: { [string]: number } } = {}
    local rollbackAnchors: { [string]: number } = {}
    local incapacitatedUntil: { [Actor]: number } = {}
    local activeJoints: { [JointId]: boolean } = {}
    local charModes: { [Actor]: string } = {}
    local charGrounded: { [Actor]: boolean } = {}
    local charWalls: { [Actor]: { onWall: boolean, normal: Vec3, side: number, matId: number } } = {}
    local sensorOccupants: { [Handle64]: { NearActor } } = {}
    local platformPoses: { [Handle64]: { number } } = {}
    local vehicleWheelFlags: { [Handle64]: { [number]: number } } = {}
    local vehiclePinned: { [Handle64]: boolean } = {}
    local contactMonitors: { [Handle64]: { enabled: boolean, minImpulse: number } } = {}
    local waterLevel = 0.0
    local nextJointIdx = 1
    local nextFactIdx = 100
    local nextObjIdx = 500
    local nextBodyIdx = 1000
    local nextSensorIdx = 2000
    local currentTickConfirmed = true
    local voteActive = false
    local saveGen = 1
    local kvStore: { [string]: boolean } = { temp_vote_banner = true }
    local liveopsFlags: { [string]: boolean } = { solstice_festival = true, prepared_continue = true }
    local liveopsPatches: { [string]: boolean } = { ["patch:v56_balance"] = true }

    -- Fault injection knobs
    local faultOnMove = false
    local faultOnCmd: string? = nil

    -- HH-TW Timer wheel + deterministic zero-alloc Timer.define / Timer.arm
    type TimerRec = { id: number, fireAt: number, period: number?, fn: () -> (), active: boolean }
    type NamedTimerArm = { key: string, target: Handle64, payload: number, fireAt: number, active: boolean }
    local timers: { TimerRec } = {}
    local definedTimers: { [string]: (Handle64, number) -> () } = {}
    local armedTimers: { NamedTimerArm } = {}
    local nextTimerId = 1

    -- L4 job results: one reduction slot of each kind for each kernel, and the commands that kernels emitted.
    local jobReduceSum: { [string]: number } = {}
    local jobReduceExact: { [string]: number } = {}
    local jobReduceMin: { [string]: number } = {}
    local jobReduceMax: { [string]: number } = {}
    local emittedJobCmds: { { kind: number, target_id: number, v0: number, v1: number, pos: Vec3, flags: number } } = {}

    -- Transaction state (for Rule.on atomic-by-default and explicit Tx.run)
    type SnapState = {
        journalLen: number,
        pendingCraftsLen: number,
        pendingFactsLen: number,
        flags: { [string]: boolean | number },
        counters: { [string]: number },
        inventories: { [Actor]: { [string]: number } },
        equipped: { [Actor]: { [string]: string | ObjectId } },
        pools: { [Actor]: { [string]: number } },
        codex: { [string]: boolean },
        saved: { [string]: { entry: { ver: number, data: SavedData }, ver: number, data: SavedData } },
        -- Queues of later deliveries: an undone attempt must not deliver from them.
        factResultsLen: number,
        questResultsLen: number,
        contractsLen: number,
        timeSkipsLen: number,
        wfcSolvesLen: number,
        stampsLen: number,
        emittedJobCmdsLen: number,
        timersActive: { boolean },
        armedTimersActive: { boolean },
        -- Other state that a rule can change.
        activeQuests: { [QuestId]: boolean },
        activeJoints: { [JointId]: boolean },
        contactMonitors: { [Handle64]: { enabled: boolean, minImpulse: number } },
        charModes: { [Actor]: string },
        vehiclePinned: { [Handle64]: boolean },
        incapacitatedUntil: { [Actor]: number },
        rollbackAnchors: { [string]: number },
        kvStore: { [string]: boolean },
        pendingClaims: { [string]: boolean },
        wfcSessions: { [Handle64]: { rulesetKey: string, cellCount: number, commitTick: number, seed: number } },
        jobReduce: { { [string]: number } },
        voteActive: boolean,
        saveGen: number,
        calDay: number,
        lwBatchCmds: number,
        lwBatchOrders: number,
        -- Next handle index of each kind, so that a retry gets the same IDs.
        nextIds: { number },
    }
    -- Request keys of claims whose result host.settleClaim has not delivered.
    local pendingClaims: { [string]: boolean } = {}
    local activeTx: TxCtx? = nil
    local implicitTx: TxCtx? = nil

    local function cloneInv(): { [Actor]: { [string]: number } }
        local out: { [Actor]: { [string]: number } } = {}
        for a, bag in inventories do
            out[a] = table.clone(bag)
        end
        return out
    end

    local function cloneEq(): { [Actor]: { [string]: string | ObjectId } }
        local out: { [Actor]: { [string]: string | ObjectId } } = {}
        for a, eq in equipped do
            out[a] = table.clone(eq)
        end
        return out
    end

    local function clonePools(): { [Actor]: { [string]: number } }
        local out: { [Actor]: { [string]: number } } = {}
        for a, p in resourcePools do
            out[a] = table.clone(p)
        end
        return out
    end

    local function truncate<T>(list: { T }, len: number)
        while #list > len do
            table.remove(list)
        end
    end

    local function snapshotState(): SnapState
        local savedCopy: { [string]: { entry: { ver: number, data: SavedData }, ver: number, data: SavedData } } = {}
        for k, entry in savedStore do
            savedCopy[k] = { entry = entry, ver = entry.ver, data = table.clone(entry.data) }
        end
        local timersActive: { boolean } = {}
        for i, t in timers do timersActive[i] = t.active end
        local armedTimersActive: { boolean } = {}
        for i, a in armedTimers do armedTimersActive[i] = a.active end
        return {
            journalLen = #journal,
            pendingCraftsLen = #pendingCrafts,
            pendingFactsLen = #pendingFacts,
            flags = table.clone(flags),
            counters = table.clone(counters),
            inventories = cloneInv(),
            equipped = cloneEq(),
            pools = clonePools(),
            codex = table.clone(codexSet),
            saved = savedCopy,
            factResultsLen = #pendingFactResults,
            questResultsLen = #pendingQuestResults,
            contractsLen = #pendingContracts,
            timeSkipsLen = #pendingTimeSkips,
            wfcSolvesLen = #pendingWfcSolves,
            stampsLen = #pendingStamps,
            emittedJobCmdsLen = #emittedJobCmds,
            timersActive = timersActive,
            armedTimersActive = armedTimersActive,
            activeQuests = table.clone(activeQuests),
            activeJoints = table.clone(activeJoints),
            contactMonitors = table.clone(contactMonitors),
            charModes = table.clone(charModes),
            vehiclePinned = table.clone(vehiclePinned),
            incapacitatedUntil = table.clone(incapacitatedUntil),
            rollbackAnchors = table.clone(rollbackAnchors),
            kvStore = table.clone(kvStore),
            pendingClaims = table.clone(pendingClaims),
            wfcSessions = table.clone(wfcSessions),
            jobReduce = { table.clone(jobReduceSum), table.clone(jobReduceExact), table.clone(jobReduceMin), table.clone(jobReduceMax) },
            voteActive = voteActive,
            saveGen = saveGen,
            calDay = calDay,
            lwBatchCmds = lwBatchCmds,
            lwBatchOrders = lwBatchOrders,
            nextIds = { nextJointIdx, nextContractIdx, nextObjIdx, nextWfcSessionIdx, nextFactIdx, nextTimerId },
        }
    end

    local function restoreState(snap: SnapState)
        truncate(journal, snap.journalLen)
        truncate(pendingCrafts, snap.pendingCraftsLen)
        truncate(pendingFacts, snap.pendingFactsLen)
        truncate(pendingFactResults, snap.factResultsLen)
        truncate(pendingQuestResults, snap.questResultsLen)
        truncate(pendingContracts, snap.contractsLen)
        truncate(pendingTimeSkips, snap.timeSkipsLen)
        truncate(pendingWfcSolves, snap.wfcSolvesLen)
        truncate(pendingStamps, snap.stampsLen)
        truncate(emittedJobCmds, snap.emittedJobCmdsLen)
        truncate(timers, #snap.timersActive)
        truncate(armedTimers, #snap.armedTimersActive)
        for i, active in snap.timersActive do timers[i].active = active end
        for i, active in snap.armedTimersActive do armedTimers[i].active = active end
        flags = snap.flags
        counters = snap.counters
        inventories = snap.inventories
        equipped = snap.equipped
        resourcePools = snap.pools
        codexSet = snap.codex
        activeQuests = snap.activeQuests
        activeJoints = snap.activeJoints
        contactMonitors = snap.contactMonitors
        charModes = snap.charModes
        vehiclePinned = snap.vehiclePinned
        incapacitatedUntil = snap.incapacitatedUntil
        rollbackAnchors = snap.rollbackAnchors
        pendingClaims = snap.pendingClaims
        kvStore = snap.kvStore
        wfcSessions = snap.wfcSessions
        jobReduceSum, jobReduceExact = snap.jobReduce[1], snap.jobReduce[2]
        jobReduceMin, jobReduceMax = snap.jobReduce[3], snap.jobReduce[4]
        voteActive = snap.voteActive
        saveGen = snap.saveGen
        calDay = snap.calDay
        lwBatchCmds = snap.lwBatchCmds
        lwBatchOrders = snap.lwBatchOrders
        nextJointIdx, nextContractIdx, nextObjIdx = snap.nextIds[1], snap.nextIds[2], snap.nextIds[3]
        nextWfcSessionIdx, nextFactIdx, nextTimerId = snap.nextIds[4], snap.nextIds[5], snap.nextIds[6]
        for k in savedStore do
            if not snap.saved[k] then savedStore[k] = nil end
        end
        for k, old in snap.saved do
            -- The script holds a reference to the data table, so its fields are restored in place.
            local cur = old.entry.data
            table.clear(cur)
            for fk, fv in old.data do
                cur[fk] = fv
            end
            old.entry.ver = old.ver
            savedStore[k] = old.entry
        end
    end

    local function stageCmd(cmd: string, args: { unknown }): Fault?
        if faultOnCmd == cmd then
            if implicitTx then implicitTx:check("cmd_ring_full") end
            return "cmd_ring_full"
        end
        if #journal >= cmdCapacity then
            if implicitTx then implicitTx:check("cmd_ring_full") end
            return "cmd_ring_full"
        end
        table.insert(journal, { cmd = cmd, args = args })
        return nil
    end

    -- A LivingCmd32 batch of one domain, checked before any command runs, as the host does: more than 512 commands
    -- give batch_overflow, a sealed op (0x8000 and up) gives so6_denied, and an op outside `ops` or a FIELD_INJECT (7)
    -- with a delta that is not finite gives invalid_arg. So does a flags word other than 0, a SCHEDULE_EXC (4) activity
    -- outside 0..65535, and a subject that is null, outside the op's table or of a generation other than 1. Handles have
    -- no kind byte here, so a wrong kind is not seen.
    local function livingBatch(cmd: string, cmdBuf: buffer, count: number, ops: { number }): Fault?
        local fault = batchFault(cmdBuf, count, 32, 512)
        if fault then return fault end
        for i = 0, count - 1 do
            local op = buffer.readu16(cmdBuf, i * 32)
            if op >= 0x8000 then return "so6_denied" end
            if not table.find(ops, op) or buffer.readu16(cmdBuf, i * 32 + 2) ~= 0 then return "invalid_arg" end
            local slot, gen = buffer.readu32(cmdBuf, i * 32 + 8), buffer.readu32(cmdBuf, i * 32 + 12)
            if slot >= LIVING_OP_ROWS[op] or gen ~= 1 then return "invalid_arg" end
            if op == 7 and not finiteF32(cmdBuf, i * 32 + 24, 2) then return "invalid_arg" end
            if op == 4 and buffer.readu32(cmdBuf, i * 32 + 24) > 0xFFFF then return "invalid_arg" end
        end
        lwBatchCmds += count
        return stageCmd(cmd, { count })
    end

    local function runTx(body: (TxCtx) -> ()): Fault?
        if activeTx then
            if implicitTx then implicitTx:check("nested_tx") end
            return "nested_tx"
        end
        local snap = snapshotState()
        local reason: Fault? = nil
        local tx: TxCtx = {
            check = function(self: TxCtx, err: Fault?)
                assert(activeTx == self, "expired tx context")
                if err then
                    reason = err
                    error("__sapphire_tx_abort__")
                end
            end,
        }
        activeTx = tx
        local ok, failure = pcall(body, tx)
        activeTx = nil
        implicitTx = nil
        if not ok or reason then
            restoreState(snap)
            rollbacks += 1
            if not reason then
                error(failure)
            end
            return reason
        end
        return nil
    end

    -- Input barrier (D35 "Complete inputs"). On a predicted tick the attempt is undone instead of showing `false`.
    -- The engine retries it later; in this harness the test delivers the event again with confirmed = true.
    local barrierHit = false
    local function requireConfirmedInputs()
        if currentTickConfirmed then return end
        barrierHit = true
        if implicitTx then implicitTx:check("unconfirmed_tick") end
        error("__sapphire_input_barrier__")
    end

    -- Claim result continuations (Rule.on { key = ..., on_result = ... })
    local claimHandlers: { [string]: (ClaimResultPayload) -> () } = {}

    -- Rule registry. `whereFn` and `handler` read the payload from the token of their own signal.
    type RuleRec = {
        signal: unknown,
        filterKey: string?,
        minImpulseNs: number?,
        minSlip: number?,
        whereFn: (() -> boolean)?,
        cooldown: number,
        priority: number,
        confirmedOnly: boolean,
        atomic: boolean,
        coalesce: string,
        handler: () -> (),
        remaining: number,
        lastCoalescedTick: number,
        order: number,
    }
    local rules: { RuleRec } = {}

    local function parsePriority(p: (string | number)?): number
        if p == nil or p == "gameplay" or p == "normal" then return 1 end
        if p == "critical" or p == "early" then return 0 end
        if p == "flavor" or p == "late" then return 2 end
        assert(type(p) == "number" and p >= 0 and p <= 2 and p % 1 == 0, "invalid priority")
        return p
    end

    local function registerRule<T>(signal: Signal<T>, opts: RuleOpts<T>?, handler: (T) -> ())
        assert(type(handler) == "function", "Rule.on requires a handler function")
        local o: RuleOpts<T> = opts or {}
        local where = o.where
        local function payload(): T
            return assert(signal.current.ev, "a rule runs only while its event is delivered")
        end
        if o.key and o.on_result then
            claimHandlers[o.key] = o.on_result
        end
        local rec: RuleRec = {
            signal = signal,
            filterKey = if o.on_result then nil else o.key,
            minImpulseNs = o.min_impulse_ns,
            minSlip = o.min_slip,
            whereFn = if where then function() return where(payload()) end else nil,
            cooldown = o.cooldown or 0,
            priority = parsePriority(o.priority),
            confirmedOnly = o.confirmed_only == true,
            atomic = if o.atomic == nil then true else o.atomic == true,
            coalesce = o.coalesce or "none",
            handler = function() handler(payload()) end,
            remaining = 0,
            lastCoalescedTick = -1,
            order = #rules + 1,
        }
        table.insert(rules, rec)
        table.sort(rules, function(a: RuleRec, b: RuleRec): boolean
            if a.priority ~= b.priority then return a.priority < b.priority end
            return a.order < b.order
        end)
    end

    -- v4 compatibility Rule.when builder (for parity tests with migrated scripts!)
    type V4Builder<T> = {
        where: (self: V4Builder<T>, fn: (T) -> boolean) -> V4Builder<T>,
        cooldown: (self: V4Builder<T>, n: number) -> V4Builder<T>,
        priority: (self: V4Builder<T>, p: string | number) -> V4Builder<T>,
        confirmed_only: (self: V4Builder<T>) -> V4Builder<T>,
        atomic: (self: V4Builder<T>) -> V4Builder<T>,
        run: (self: V4Builder<T>, fn: (T) -> ()) -> (),
    }
    local function makeV4Builder<T>(signal: Signal<T>, filter: { key: string? }?): V4Builder<T>
        local st: RuleOpts<T> = {
            key = if filter then filter.key else nil,
            cooldown = 0,
            priority = 1,
            confirmed_only = false,
            atomic = false,
        }
        local b: V4Builder<T>
        b = {
            where = function(_self: V4Builder<T>, fn: (T) -> boolean) st.where = fn; return b end,
            cooldown = function(_self: V4Builder<T>, n: number) st.cooldown = n; return b end,
            priority = function(_self: V4Builder<T>, p: string | number) st.priority = parsePriority(p); return b end,
            confirmed_only = function(_self: V4Builder<T>) st.confirmed_only = true; return b end,
            atomic = function(_self: V4Builder<T>) st.atomic = true; return b end,
            run = function(_self: V4Builder<T>, fn: (T) -> ())
                registerRule(signal, st, fn)
            end,
        }
        return b
    end

    local Events = V5.makeEvents()
    local Math = V5.makeMath()
    local KernelMath = V5.makeKernelMath(function() return tick end)

    -- L4 SimJobs & Struct SoaTableView (dom=0, 0-based StructRef64, deterministic reductions & SimCmd32 slab).
    local simTables: { [string]: SeekerTableView } = {}

    local function getOrCreateSimTable(name: string): SeekerTableView
        local existing = simTables[name]
        if existing then return existing end
        local tbl: SeekerTableView = {
            dom = 0,
            name = name,
            _rows = {},
            _activeIdx = 0,
            len = function(self: SeekerTableView): number
                return #self._rows
            end,
            at = function(self: SeekerTableView, idx: number): SeekerRow?
                if idx < 0 or idx >= #self._rows then return nil end
                return self._rows[idx + 1]
            end,
            find_by_id = function(self: SeekerTableView, entityId: number): SeekerRow?
                for _, r in self._rows do
                    if r.entity_id == entityId then return r end
                end
                return nil
            end,
            lane = function(self: SeekerTableView): SeekerRow
                return self._rows[self._activeIdx + 1]
            end,
        }
        simTables[name] = tbl
        return tbl
    end

    -- The only world table of the host. Another name is an argument error there too.
    local function getOrCreateCitizenHotTable(name: string): CitizenHotTableView
        assert(name == "ws/citizens_hot", "unknown world table")
        local existing = lwCitizenTables[name]
        if existing then return existing end
        local tbl: CitizenHotTableView = {
            dom = 0,
            name = name,
            _rows = {},
            _activeIdx = 0,
            len = function(self: CitizenHotTableView): number
                return #self._rows
            end,
            at = function(self: CitizenHotTableView, idx: number): CitizenHotRow?
                if idx < 0 or idx >= #self._rows then return nil end
                return self._rows[idx + 1]
            end,
            find_by_id = function(self: CitizenHotTableView, entityId: number): CitizenHotRow?
                for _, r in self._rows do
                    if r.entity_id == entityId then return r end
                end
                return nil
            end,
            lane = function(self: CitizenHotTableView): CitizenHotRow
                return self._rows[self._activeIdx + 1]
            end,
        }
        lwCitizenTables[name] = tbl
        return tbl
    end

    local StructApi = table.freeze({
        table = getOrCreateSimTable,
        bind_world_table = getOrCreateCitizenHotTable,
        at = function(tbl: SeekerTableView, row: number): SeekerRow?
            return tbl:at(row)
        end,
        find_by_id = function(tbl: SeekerTableView, entityId: number): SeekerRow?
            return tbl:find_by_id(entityId)
        end,
        len = function(tbl: SeekerTableView): number
            return tbl:len()
        end,
        schema_info = function(tbl: SeekerTableView)
            return table.freeze({
                name = tbl.name,
                capacity = 64,
                live_rows = #tbl._rows,
                row_bytes = 48,
                rollback_tier = if tbl.name == "seekers_near" then "delta_stripe" else "confirmed_only",
                double_buffered = false,
            })
        end,
    })

    -- MobileCompact admits a job only if its chunks (64 rows each) times the per-chunk cap stay within 2,048 commands.
    local kernelMaxCmdsMc: { [string]: number } = {}
    local function checkMobileCmdFootprint<T, U>(kernel: SimKernelHandle<T, U>, rows: number)
        assert(math.ceil(rows / 64) * (kernelMaxCmdsMc[kernel.name] or 0) <= 2048, "SAP040: McCommandFootprint: more than 2,048 commands")
    end

    local function runSimJob(kernel: SimKernelHandle, uniforms: SimJobUniforms, tables: { [string]: SeekerTableView }, outBuf: buffer?): Fault?
        assert(kernel.dom == 0, "SAP042: L4 Jobs requires dom==0 kernel")
        for _, tbl in tables do
            checkMobileCmdFootprint(kernel, #tbl._rows)
        end
        local sumHp = 0.0
        local exactThreat = 0.0
        local minHp = math.huge
        local maxHp = -math.huge
        local cmds: SimCmdEmitter = {
            emit = function(_self: SimCmdEmitter, targetId: number, kind: number, v0: number, v1: number, pos: Vec3, flags: number?)
                table.insert(emittedJobCmds, {
                    kind = kind, target_id = targetId, v0 = v0, v1 = v1, pos = pos, flags = flags or 0,
                })
            end,
        }
        local totalRows = 0
        for _, tbl in tables do
            assert(tbl.dom == 0, "SAP042: L4 Jobs requires dom==0 table")
            for i = 0, #tbl._rows - 1 do
                tbl._activeIdx = i
                local row = tbl._rows[i + 1]
                kernel.fn(row, uniforms, cmds)
                sumHp += row.hp
                exactThreat += row.threat_acc
                if row.hp < minHp then minHp = row.hp end
                if row.hp > maxHp then maxHp = row.hp end
                totalRows += 1
            end
        end
        if outBuf then
            assert(buffer.len(outBuf) >= 32, "SimCmd32 out_buf too small")
        end
        jobReduceSum[kernel.name] = sumHp
        jobReduceExact[kernel.name] = exactThreat
        jobReduceMin[kernel.name] = if totalRows > 0 then minHp else 0.0
        jobReduceMax[kernel.name] = if totalRows > 0 then maxHp else 0.0
        return stageCmd("Jobs.enqueue_s2", { kernel.name, totalRows })
    end

    local Jobs = table.freeze({
        SIM_CMD_STRIDE = 32,
        SKERNEL_HEADER_STRIDE = 64,
        CMD_DAMAGE = 1,
        CMD_IMPULSE = 2,
        CMD_STATUS = 3,
        CMD_SPAWN_FX = 4,
        define = function<T, U>(name: string, opts: EventMap, fn: SimKernelFn<T, U>): SimKernelHandle<T, U>
            assert(name ~= "", "Jobs.define requires non-empty name")
            checkJobOptions(opts)
            assert(type(opts.max_cmds_per_chunk_mc) == "number" and type(opts.max_cmds_per_chunk_da) == "number",
                "SAP040: Jobs.define requires max_cmds_per_chunk_mc and max_cmds_per_chunk_da")
            kernelMaxCmdsMc[name] = opts.max_cmds_per_chunk_mc :: number
            return table.freeze({ kind = "KernelHandle64" :: "KernelHandle64", dom = 0, name = name, fn = fn })
        end,
        dispatch = runSimJob,
        enqueue_s2 = runSimJob,
        dispatch_living_batch = function(kernel: SimKernelHandle<CitizenHotRow, DistrictJobUniforms>, uniformsBuf: buffer, outCmdsBuf: buffer, maxCmds: number): (number, Fault?)
            assert(kernel.dom == 0, "SAP042: L4 Jobs requires dom==0 kernel")
            if uniformsBuf == outCmdsBuf or buffer.len(uniformsBuf) < 12 or not isWhole(maxCmds)
                or maxCmds <= 0 or buffer.len(outCmdsBuf) < maxCmds * 32 then
                return 0, "invalid_arg"
            end
            -- Bound world rows are read-only: the kernel gets a frozen copy, so a write to a lane raises an error.
            local u: DistrictJobUniforms = {
                tick_dt = buffer.readf32(uniformsBuf, 0),
                bread_price_q16 = buffer.readi32(uniformsBuf, 4),
                tax_bps = buffer.readu32(uniformsBuf, 8),
            }
            -- The interpreted teaching harness stages commands privately. The native
            -- district fixture uses four selection words instead of these tables.
            type Proposal = { kind: number, target_id: number, v0: number, v1: number, pos: Vec3, flags: number, order: number }
            local pending: { Proposal } = {}
            local overflow = false
            local cmds: SimCmdEmitter = {
                emit = function(_self: SimCmdEmitter, targetId: number, kind: number, v0: number, v1: number, pos: Vec3, flags: number?)
                    assert(isWhole(kind) and kind > 0 and kind <= 8 and (flags or 0) == 0, "invalid living command")
                    assert(rowCountOk(targetId, LIVING_OP_ROWS[kind] - 1), "invalid living subject")
                    assert((isWhole(v0) or v0 == -2147483648) and (isWhole(v1) or v1 == -2147483648), "invalid living payload")
                    if #pending >= maxCmds then
                        overflow = true
                        return
                    end
                    table.insert(pending, {
                        kind = kind, target_id = targetId, v0 = v0, v1 = v1, pos = pos, flags = 0, order = #pending,
                    })
                end,
            }
            local tbl = lwCitizenTables["ws/citizens_hot"]
            if tbl then
                checkMobileCmdFootprint(kernel, #tbl._rows)
                for i = 0, #tbl._rows - 1 do
                    tbl._activeIdx = i
                    kernel.fn(table.freeze(table.clone(tbl._rows[i + 1])), u, cmds)
                end
            end
            if overflow then return 0, "batch_overflow" end
            table.sort(pending, function(a: Proposal, b: Proposal)
                if a.target_id == b.target_id then return a.order < b.order end
                return a.target_id < b.target_id
            end)
            local fault = stageCmd("Jobs.dispatch_living_batch", { kernel.name, #pending })
            if fault then return 0, fault end
            for index, cmd in pending do
                local off = (index - 1) * 32
                buffer.fill(outCmdsBuf, off, 0, 32)
                buffer.writeu16(outCmdsBuf, off, cmd.kind)
                buffer.writeu32(outCmdsBuf, off + 8, cmd.target_id)
                buffer.writeu32(outCmdsBuf, off + 12, 1) -- this fixture encodes the generation alone
                buffer.writei32(outCmdsBuf, off + 24, cmd.v0)
                buffer.writei32(outCmdsBuf, off + 28, cmd.v1)
                table.insert(emittedJobCmds, cmd)
            end
            return #pending, nil
        end,
        reduce_sum_f32 = function(kernel: SimKernelHandle, _slot: number): number
            return jobReduceSum[kernel.name] or 0.0
        end,
        reduce_sum_exact_f32 = function(kernel: SimKernelHandle, _slot: number): number
            return jobReduceExact[kernel.name] or 0.0
        end,
        reduce_min_f32 = function(kernel: SimKernelHandle, _slot: number): number
            return jobReduceMin[kernel.name] or 0.0
        end,
        reduce_max_f32 = function(kernel: SimKernelHandle, _slot: number): number
            return jobReduceMax[kernel.name] or 0.0
        end,
        is_quarantined = function(_kernel: SimKernelHandle): boolean
            return false
        end,
        fuel_remaining = function(): number
            return 24000
        end,
    })

    local World = table.freeze({
        flag = function(key: string): boolean | number
            local v = flags[key]
            if compatNumericFlags then
                if v == nil then return 0 end
                if type(v) == "boolean" then return if v then 1 else 0 end
                return v
            end
            return v == true
        end,
        flag_bool = function(key: string): boolean
            return flags[key] == true
        end,
        flag_i32 = function(key: string): number
            local v = flags[key]
            return if type(v) == "number" then v else 0
        end,
        set_flag = function(key: string, val: boolean | number): Fault?
            if not compatNumericFlags then
                assert(type(val) == "boolean", "v5 World.set_flag expects boolean; use World.set_counter for numbers")
            end
            local err = stageCmd("World.set_flag", { key, val })
            if err then return err end
            flags[key] = val
            return nil
        end,
        counter = function(key: string): number
            return counters[key] or 0
        end,
        set_counter = function(key: string, val: number): Fault?
            assert(type(val) == "number" and val % 1 == 0 and val >= -2147483648 and val <= 2147483647, "i32 counter")
            local err = stageCmd("World.set_counter", { key, val })
            if err then return err end
            counters[key] = val
            return nil
        end,
        add_counter = function(key: string, delta: number): Fault?
            assert(type(delta) == "number" and delta % 1 == 0, "i32 counter delta")
            local nextVal = (counters[key] or 0) + delta
            assert(nextVal >= -2147483648 and nextVal <= 2147483647, "i32 counter overflow")
            local err = stageCmd("World.add_counter", { key, delta })
            if err then return err end
            counters[key] = nextVal
            return nil
        end,
        realm_hop = function(actor: Actor, realm: string, hopOpts: EventMap?): Fault?
            if not liveActors[actor] then
                if implicitTx then implicitTx:check("stale_handle") end
                return "stale_handle"
            end
            return stageCmd("World.realm_hop", { actor, realm, hopOpts or {} })
        end,
        calendar_fast = function(): (number, number, number, number, number, number)
            return calYear, calDay, 8, 30, calSeason, tick
        end,
        weather_fast = function(_pos: Vec3?): (number, number, number, number, number)
            return 1, 0.25, 16.0, 2.5, 0.0
        end,
        time_skip_checked = function(days: number, mode: TimeSkipMode?, key: string?): Fault?
            assert(days > 0 and days % 1 == 0, "SimDays must be positive integer")
            local m: TimeSkipMode = mode or "analytical_exact"
            if not TIME_SKIP_MODES[m] then return "invalid_arg" end
            local err = stageCmd("World.time_skip_checked", { days, m, key or "" })
            if err then return err end
            calDay += days
            table.insert(pendingTimeSkips, { days = days, mode = m })
            return nil
        end,
        pcg_seed_fast = function(): (number, number, number)
            return 20260507, 17, tick
        end,
    })

    local Ticks = table.freeze({
        sec = function(s: number): number return math.floor(s * 60) end,
        min = function(m: number): number return math.floor(m * 3600) end,
    })

    local Timer = table.freeze({
        define = function(key: string, handler: (Handle64, number) -> ())
            definedTimers[key] = handler
        end,
        arm = function(key: string, target: Handle64, delayTicks: number, payload: number?): Fault?
            assert(definedTimers[key] ~= nil, "Timer.arm unknown timer key: " .. key)
            assert(delayTicks >= 1, "Timer.arm delay >= 1")
            local err = stageCmd("Timer.arm", { key, target, delayTicks })
            if err then return err end
            table.insert(armedTimers, {
                key = key, target = target, payload = payload or 0,
                fireAt = tick + delayTicks, active = true,
            })
            return nil
        end,
        cancel_key = function(key: string, target: Handle64): Fault?
            local err = stageCmd("Timer.cancel_key", { key, target })
            if err then return err end
            for _, a in armedTimers do
                if a.key == key and a.target == target then a.active = false end
            end
            return nil
        end,
        after = function(delayTicks: number, fn: () -> ()): number
            assert(delayTicks >= 1, "Timer.after delay >= 1")
            fixedStepAllocs += 1 -- Deprecated closure timer allocates a closure in fixed-step!
            local id = nextTimerId
            nextTimerId += 1
            table.insert(timers, { id = id, fireAt = tick + delayTicks, period = nil, fn = fn, active = true })
            return id
        end,
        every = function(periodTicks: number, fn: () -> ()): number
            assert(periodTicks >= 1, "Timer.every period >= 1")
            fixedStepAllocs += 1
            local id = nextTimerId
            nextTimerId += 1
            table.insert(timers, { id = id, fireAt = tick + periodTicks, period = periodTicks, fn = fn, active = true })
            return id
        end,
        cancel = function(id: number)
            for _, t in timers do
                if t.id == id then t.active = false end
            end
        end,
        remaining = function(id: number): number
            for _, t in timers do
                if t.id == id and t.active then
                    return math.max(0, t.fireAt - tick)
                end
            end
            return 0
        end,
        is_active = function(id: number): boolean
            for _, t in timers do
                if t.id == id then return t.active end
            end
            return false
        end,
    })

    local Entity = table.freeze({
        pos = function(e: Handle64): Vec3
            return actorPos[e] or V5.vec3(0, 0, 0)
        end,
        forward = function(e: Handle64): Vec3
            return actorFwd[e] or V5.vec3(0, 0, 1)
        end,
        transform = function(e: Handle64)
            return table.freeze({
                pos = actorPos[e] or V5.vec3(0, 0, 0),
                forward = actorFwd[e] or V5.vec3(0, 0, 1),
            })
        end,
        object_core = function(obj: ObjectId)
            local core = objectCores[obj] or { wear_q8 = 0, residue_mask = 0 }
            return table.freeze({ wear_q8 = core.wear_q8, residue_mask = core.residue_mask })
        end,
    })

    local ActorApi = table.freeze({
        is_alive = function(a: Actor): boolean
            return liveActors[a] == true and (actorHp[a] or 0) > 0
        end,
        citizen = function(a: Actor): Citizen?
            return actorCitizens[a]
        end,
    })

    local Physics = table.freeze({
        RAY_REQ_STRIDE = 32,
        RAY_HIT_STRIDE = 32,
        RAY_REQ48_STRIDE = 48,
        RAY_HIT48_STRIDE = 48,
        SWEEP_REQ_STRIDE = 48,
        SWEEP_HIT_STRIDE = 48,
        PHYS_CMD_STRIDE = 32,
        BODY_STATE_STRIDE = 48,
        WHEEL_CONTACT_STRIDE = 32,
        CONTACT_EVENT_STRIDE = 48,
        CMD_IMPULSE = 1,
        CMD_APPLY_FORCE = 2,
        CMD_TORQUE = 3,
        CMD_SET_VEL = 4,
        CMD_SET_ANG_VEL = 5,
        CMD_IMPULSE_AT_PT = 6,
        CMD_MOVE_KINEMATIC_POS = 7,
        CMD_MOVE_KINEMATIC_ROT = 8,
        CMD_WAKE = 9,
        CMD_SLEEP = 10,
        CMD_SET_GRAVITY_FACTOR = 11,
        CMD_SET_DAMPING = 12,
        CMD_SET_LAYER_MASK_LO = 13,
        CMD_SET_JOINT_MOTOR = 14,
        CMD_SET_ACTUATOR = 15,
        CMD_CHAR_MOVE_WISH = 16,
        CMD_CHAR_JUMP = 17,
        CMD_CHAR_IMPULSE = 18,
        CMD_VEHICLE_CONTROLS = 19,
        CMD_DESTRUCTIBLE_DAMAGE = 20,

        pack_handle = function(buf: buffer, offset: number, h: Handle64)
            assert(offset >= 0 and offset + 8 <= buffer.len(buf), "pack_handle buffer bounds")
            buffer.writeu32(buf, offset + 0, h.idx)
            buffer.writeu32(buf, offset + 4, h.gen)
        end,
        pack_ray = function(buf: buffer, index: number, origin: Vec3, dir: Vec3, maxDist: number, mask: BitMask64)
            local off = index * 32
            assert(index >= 0 and off + 32 <= buffer.len(buf), "pack_ray RayReq32 bounds")
            assert(maxDist > 0, "pack_ray maxDist > 0")
            buffer.writef32(buf, off + 0, V5.canonF32(origin.x))
            buffer.writef32(buf, off + 4, V5.canonF32(origin.y))
            buffer.writef32(buf, off + 8, V5.canonF32(origin.z))
            buffer.writef32(buf, off + 12, V5.canonF32(dir.x * maxDist))
            buffer.writef32(buf, off + 16, V5.canonF32(dir.y * maxDist))
            buffer.writef32(buf, off + 20, V5.canonF32(dir.z * maxDist))
            buffer.writeu32(buf, off + 24, V5.maskLo(mask))
            buffer.writeu32(buf, off + 28, V5.maskHi(mask))
        end,
        unpack_ray_hit = function(buf: buffer, index: number): (boolean, Entity?, number, Vec3, number, number)
            local off = index * 32
            assert(index >= 0 and off + 32 <= buffer.len(buf), "unpack_ray_hit RayHit32 bounds")
            local idx = buffer.readu32(buf, off + 0)
            local gen = buffer.readu32(buf, off + 4)
            local distM = buffer.readf32(buf, off + 8)
            local nrm = V5.vec3(
                buffer.readf32(buf, off + 12),
                buffer.readf32(buf, off + 16),
                buffer.readf32(buf, off + 20)
            )
            local matId = buffer.readu16(buf, off + 28)
            local hitFlags = buffer.readu16(buf, off + 30)
            local hit = bit32.btest(hitFlags, 1) and distM >= 0
            local ent: Entity? = if hit and idx > 0 then V5.makeHandle("Entity", idx, gen) else nil
            return hit, ent, distM, nrm, matId, hitFlags
        end,
        pack_cmd = function(buf: buffer, index: number, op: number, target: Handle64, v0: Vec3, s0: number?, flags: number?)
            local off = index * 32
            assert(index >= 0 and off + 32 <= buffer.len(buf), "pack_cmd PhysCmd32 bounds")
            buffer.writeu16(buf, off + 0, op)
            buffer.writeu16(buf, off + 2, flags or 0)
            buffer.writeu32(buf, off + 4, 0)
            buffer.writeu32(buf, off + 8, target.idx)
            buffer.writeu32(buf, off + 12, target.gen)
            buffer.writef32(buf, off + 16, V5.canonF32(v0.x))
            buffer.writef32(buf, off + 20, V5.canonF32(v0.y))
            buffer.writef32(buf, off + 24, V5.canonF32(v0.z))
            buffer.writef32(buf, off + 28, V5.canonF32(s0 or 0))
        end,
        sweep_capsule = function(origin: Vec3, dir: Vec3, dist: number, radius: number, half_height: number, layer: BitMask64 | string)
            local validLayer = (type(layer) == "table" and (layer :: BitMask64).kind == "BitMask64")
                or (type(layer) == "string" and layer ~= "")
            assert(dist > 0 and radius > 0 and half_height > 0 and validLayer, "invalid sweep_capsule")
            local anchor = V5.makeHandle("Entity", 901, 1)
            local hitDist = math.min(dist, 8.0)
            return table.freeze({
                entity = anchor,
                distance = hitDist,
                point = V5.vec3(origin.x + dir.x * hitDist, origin.y + dir.y * hitDist, origin.z + dir.z * hitDist),
            })
        end,
        create_joint = function(kind: string, a: Handle64, b: Handle64, cfg: EventMap): JointId
            local j = V5.makeHandle("Joint", nextJointIdx, 1)
            nextJointIdx += 1
            activeJoints[j] = true
            stageCmd("Physics.create_joint", { kind, a, b, cfg })
            return j
        end,
        request_joint = function(kind: string, a: Handle64, b: Handle64, cfg: EventMap, key: string): Fault?
            assert(key ~= "", "Physics.request_joint requires a non-empty key")
            return stageCmd("Physics.request_joint", { kind, a, b, cfg, key })
        end,
        destroy_joint = function(j: JointId): Fault?
            activeJoints[j] = false
            return stageCmd("Physics.destroy_joint", { j })
        end,
        set_joint_drive = function(j: JointHandle, drive: EventMap): Fault?
            return stageCmd("Physics.set_joint_drive", { j, drive })
        end,
        set_joint_break_threshold = function(j: JointHandle, maxForce: number, maxTorque: number): Fault?
            assert(maxForce >= 0 and maxTorque >= 0, "joint break threshold >= 0")
            return stageCmd("Physics.set_joint_break_threshold", { j, maxForce, maxTorque })
        end,
        raycast_fast = function(origin: Vec3, dir: Vec3, maxDist: number, _mask: BitMask64?, _ignore: Entity?): (boolean, Entity?, Vec3, Vec3, number, number)
            assert(maxDist > 0, "raycast_fast maxDist > 0")
            local hitDist = math.min(maxDist, 6.0)
            local hitPt = V5.vec3(origin.x + dir.x * hitDist, origin.y + dir.y * hitDist, origin.z + dir.z * hitDist)
            return true, V5.makeHandle("Entity", 902, 1), hitPt, V5.vec3(0, 1, 0), hitDist, 1
        end,
        raycast_batch = function(reqBuf: buffer, outBuf: buffer, count: number): number
            assert(rowCountOk(count, 1024) and buffer.len(reqBuf) >= count * 32 and buffer.len(outBuf) >= count * 32, "raycast_batch requires 32 B RayReq32/RayHit32 strides")
            for i = 0, count - 1 do
                local off = i * 32
                local dx = buffer.readf32(reqBuf, off + 12)
                local dy = buffer.readf32(reqBuf, off + 16)
                local dz = buffer.readf32(reqBuf, off + 20)
                local rayLen = math.sqrt(dx * dx + dy * dy + dz * dz)
                -- A ray without a length hits nothing: its row is a miss, and later rows keep their place.
                local hit = rayLen > 0
                buffer.writeu32(outBuf, off + 0, if hit then 900 + i else 0) -- entity.idx
                buffer.writeu32(outBuf, off + 4, if hit then 1 else 0)       -- entity.gen
                buffer.writef32(outBuf, off + 8, if hit then V5.canonF32(math.min(rayLen, 2.5)) else -1)
                buffer.writef32(outBuf, off + 12, 0.0)                       -- normal.x
                buffer.writef32(outBuf, off + 16, if hit then 1.0 else 0.0)  -- normal.y
                buffer.writef32(outBuf, off + 20, 0.0)                       -- normal.z
                buffer.writeu32(outBuf, off + 24, 0)                         -- subshape_id
                buffer.writeu16(outBuf, off + 28, if hit then 1 else 0)      -- material_id
                buffer.writeu16(outBuf, off + 30, if hit then 1 else 0)      -- hit_flags (bit0 = HIT)
            end
            return count
        end,
        sweep_batch = function(reqBuf: buffer, outBuf: buffer, count: number): number
            assert(rowCountOk(count, 512) and buffer.len(reqBuf) >= count * 48 and buffer.len(outBuf) >= count * 48, "sweep_batch requires 48 B SweepReq48/SweepHit48 strides")
            for i = 0, count - 1 do
                local off = i * 48
                buffer.writeu32(outBuf, off + 0, 950 + i)
                buffer.writeu32(outBuf, off + 4, 1)
                buffer.writef32(outBuf, off + 32, 0.5)
                buffer.writeu16(outBuf, off + 46, 1)
            end
            return count
        end,
        submit_batch = function(cmdBuf: buffer, count: number): Fault?
            local fault = batchFault(cmdBuf, count, 32, 512)
            if fault then return fault end
            return stageCmd("Physics.submit_batch", { count })
        end,
        read_bodies_batch = function(handlesBuf: buffer, outBuf: buffer, count: number): number
            assert(handlesBuf ~= outBuf, "read_bodies_batch needs two buffers")
            assert(rowCountOk(count, 512) and buffer.len(handlesBuf) >= count * 8 and buffer.len(outBuf) >= count * 48, "read_bodies_batch requires 8 B handle / 48 B BodyState48 strides")
            for i = 0, count - 1 do
                local off = i * 48
                buffer.writeu32(outBuf, off + 0, buffer.readu32(handlesBuf, i * 8))
                buffer.writeu32(outBuf, off + 4, buffer.readu32(handlesBuf, i * 8 + 4))
                buffer.writeu16(outBuf, off + 44, 3) -- VALID | AWAKE
            end
            return count
        end,
        read_contacts_batch = function(outBuf: buffer, maxContacts: number, _filterMask: BitMask64?): number
            assert(buffer.len(outBuf) >= maxContacts * 48, "read_contacts_batch requires 48 B ContactEvent48 stride")
            return 0
        end,
        set_contact_monitor = function(body: Entity, enabled: boolean, minImpulseNs: number?, _layerMask: BitMask64?): Fault?
            contactMonitors[body] = { enabled = enabled, minImpulse = minImpulseNs or 0 }
            return stageCmd("Physics.set_contact_monitor", { body, enabled, minImpulseNs or 0 })
        end,
        request_sensor = function(desc: EventMap, key: string): Fault?
            assert(key ~= "", "Physics.request_sensor requires non-empty key")
            return stageCmd("Physics.request_sensor", { desc, key })
        end,
        sensor_occupants = function(sensor: SensorVolume, _mask: BitMask64?)
            return V5.makeQueryBuffer(sensorOccupants[sensor] or {})
        end,
        damage_destructible = function(entity: Entity, worldPos: Vec3, impulse: number, radius: number): Fault?
            assert(impulse >= 0 and radius > 0, "invalid damage_destructible")
            return stageCmd("Physics.damage_destructible", { entity, worldPos, impulse, radius })
        end,
        sample_water = function(worldPos: Vec3): (boolean, number, Vec3, Vec3, number, number)
            local depth = waterLevel - worldPos.y
            local inWater = depth > 0
            return inWater, waterLevel, V5.vec3(0, 1, 0), V5.vec3(0.5, 0, 0), if inWater then depth else 0, 0.0
        end,
        world_stats = function()
            return table.freeze({
                active_bodies = 42,
                sleeping_bodies = 128,
                contact_count = 64,
                island_count = 7,
                tier1_bodies = 42,
                tier2_bodies = 180,
                static_bp_epoch = 3,
            })
        end,
    })

    local Character = table.freeze({
        ground_state = function(actor: Actor)
            return table.freeze({
                grounded = charGrounded[actor] ~= false,
                normal = V5.vec3(0, 1, 0),
                slope_deg = 0,
                surface_mat = "stone",
                coyote_ticks = if charGrounded[actor] == false then 0 else 4,
            })
        end,
        ground_state_fast = function(actor: Actor): (boolean, Vec3, number, number, Entity?, Vec3)
            return charGrounded[actor] ~= false, V5.vec3(0, 1, 0), 0, 1, nil, V5.vec3(0, 0, 0)
        end,
        mantle_probe = function(actor: Actor, maxHeightM: number)
            assert(liveActors[actor] and maxHeightM > 0)
            return table.freeze({ hit = true, ledge_pos = V5.vec3(0, 1.8, 1.2), normal = V5.vec3(0, 1, 0), height_m = 1.8 })
        end,
        set_mode = function(actor: Actor, mode: string): Fault?
            charModes[actor] = mode
            return stageCmd("Character.set_mode", { actor, mode })
        end,
        set_capsule = function(actor: Actor, radius: number, height: number, checkClearance: boolean?): Fault?
            assert(radius > 0 and height > 0, "invalid set_capsule")
            return stageCmd("Character.set_capsule", { actor, radius, height, checkClearance == true })
        end,
        set_tuning = function(actor: Actor, tuningOpts: EventMap): Fault?
            return stageCmd("Character.set_tuning", { actor, tuningOpts })
        end,
        wall_state = function(actor: Actor): (boolean, Vec3, number, number)
            local w = charWalls[actor]
            if w then
                return w.onWall, w.normal, w.side, w.matId
            end
            return false, V5.vec3(0, 0, 0), 0, 0
        end,
        swing_attach = function(actor: Actor, anchor: Vec3, ropeLen: number, stiffness: number?): Fault?
            assert(ropeLen > 0, "invalid swing_attach")
            return stageCmd("Character.swing_attach", { actor, anchor, ropeLen, stiffness or 1.0 })
        end,
        swing_pump = function(actor: Actor, pumpDir: Vec3, thrustN: number): Fault?
            return stageCmd("Character.swing_pump", { actor, pumpDir, thrustN })
        end,
        swing_release = function(actor: Actor, boostVel: Vec3?): Fault?
            return stageCmd("Character.swing_release", { actor, boostVel or V5.vec3(0, 0, 0) })
        end,
        move_batch = function(cmdBuf: buffer, count: number): Fault?
            local fault = batchFault(cmdBuf, count, 32, 512)
            if fault then return fault end
            return stageCmd("Character.move_batch", { count })
        end,
        dash = function(actor: Actor, dir: Vec3, distM: number): Fault?
            charModes[actor] = "dash"
            return stageCmd("Character.dash", { actor, dir, distM })
        end,
        jump = function(actor: Actor, scale: number?): Fault?
            return stageCmd("Character.jump", { actor, scale or 1.0 })
        end,
        move_wish = function(actor: Actor, wishVel: Vec3): Fault?
            return stageCmd("Character.move_wish", { actor, wishVel })
        end,
        is_grounded = function(actor: Actor): boolean
            return charGrounded[actor] ~= false
        end,
    })

    local Vehicles = table.freeze({
        set_wheeled_controls = function(vehicle: Vehicle, ctrl: EventMap): Fault?
            return stageCmd("Vehicles.set_wheeled_controls", { vehicle, ctrl })
        end,
        wheel_contacts = function(vehicle: Vehicle, outBuf: buffer, maxWheels: number): number
            assert(maxWheels >= 0 and buffer.len(outBuf) >= maxWheels * 32, "wheel_contacts requires 32 B WheelContact32 stride")
            local count = math.min(maxWheels, 4)
            local wf = vehicleWheelFlags[vehicle]
            for w = 0, count - 1 do
                local off = w * 32
                local flags = if wf and wf[w] ~= nil then wf[w] else 1 -- bit0 = IN_CONTACT
                buffer.writef32(outBuf, off + 0, w * 0.8)
                buffer.writef32(outBuf, off + 4, 0.0)
                buffer.writef32(outBuf, off + 8, 1.2)
                buffer.writef32(outBuf, off + 12, 0.35)    -- compression
                buffer.writef32(outBuf, off + 16, 3800.0)  -- normal_load_n
                buffer.writef32(outBuf, off + 20, if bit32.btest(flags, 2) then 0.48 else 0.04) -- long_slip
                buffer.writef32(outBuf, off + 24, 0.02)    -- lat_slip_rad
                buffer.writeu16(outBuf, off + 28, 3)       -- surface_mat_id (asphalt)
                buffer.writeu16(outBuf, off + 30, flags)   -- wheel_flags
            end
            return count
        end,
        drivetrain_state = function(_vehicle: Vehicle): (boolean, number, number, number, number, boolean)
            return true, 24.5, 4200, 3, 0.85, true
        end,
        platform_pose_dvec3 = function(platform: MovingPlatform): (number?, number?, number?, number?, number?, number?, number?)
            local p = platformPoses[platform]
            if not p then return nil, nil, nil, nil, nil, nil, nil end
            return p[1], p[2], p[3], p[4], p[5], p[6], p[7]
        end,
        set_traffic_tier_pin = function(vehicle: Vehicle, pinTier1: boolean): Fault?
            vehiclePinned[vehicle] = pinTier1
            return stageCmd("Vehicles.set_traffic_tier_pin", { vehicle, pinTier1 })
        end,
        board_seat = function(vehicle: Vehicle, rider: Actor, seatIdx: number): Fault?
            return stageCmd("Vehicles.board_seat", { vehicle, rider, seatIdx })
        end,
        couple_hitch = function(lead: Vehicle, trailer: Vehicle, maxForce: number?): Fault?
            return stageCmd("Vehicles.couple_hitch", { lead, trailer, maxForce or 25000 })
        end,
    })

    local Ai = table.freeze({
        set_brain = function(actor: Actor, key: string): Fault?
            if not liveActors[actor] then
                if implicitTx then implicitTx:check("stale_handle") end
                return "stale_handle"
            end
            return stageCmd("Ai.set_brain", { actor, key })
        end,
        eqs_best_point = function(observer: Actor, queryKey: string, around: Vec3): Vec3?
            assert(observer.kind == "Actor" and queryKey ~= "", "invalid eqs_best_point")
            return V5.vec3(around.x + 3.0, around.y, around.z - 2.0)
        end,
    })

    local Combat = table.freeze({
        force_move = function(actor: Actor, moveKey: string): Fault?
            if not liveActors[actor] then
                if implicitTx then implicitTx:check("stale_handle") end
                return "stale_handle"
            end
            if faultOnMove then
                if implicitTx then implicitTx:check("move_denied") end
                return "move_denied"
            end
            return stageCmd("Combat.force_move", { actor, moveKey })
        end,
        aoe_damage_and_gauge = function(targets: BitMask64, packet: { amount: number, kind: string, gauge: string, gauge_amount: number }): Fault?
            local count = V5.maskPopcount(targets)
            assert(count > 0, "aoe_damage_and_gauge requires non-empty BitMask64")
            return stageCmd("Combat.aoe_damage_and_gauge", { count, V5.maskLo(targets), V5.maskHi(targets), packet })
        end,
        aoe_apply_batch = function(_view: QueryBuffer, targets: BitMask64, packet: { amount: number, kind: string, gauge: string?, gauge_amount: number? }): Fault?
            local count = V5.maskPopcount(targets)
            assert(count > 0, "aoe_apply_batch requires non-empty BitMask64")
            return stageCmd("Combat.aoe_apply_batch", { count, V5.maskLo(targets), V5.maskHi(targets), packet })
        end,
        apply_hitstop = function(actor: Actor, ticks: number): Fault?
            return stageCmd("Combat.apply_hitstop", { actor, ticks })
        end,
        command_squad = function(leader: Actor, order: string, payload: EventMap): Fault?
            if not liveActors[leader] then
                if implicitTx then implicitTx:check("stale_handle") end
                return "stale_handle"
            end
            return stageCmd("Combat.command_squad", { leader, order, payload })
        end,
    })

    local function _batchActorsNear(center: Vec3, radius: number, qopts: { max_hits: number?, hostile_only: boolean? }?)
        local maxHits = if qopts and qopts.max_hits then qopts.max_hits else 64
        local hostileOnly = if qopts and qopts.hostile_only then true else false
        local r2 = radius * radius
        local hits: { NearActor } = {}
        for a, alive in liveActors do
            if alive and (not hostileOnly or actorFaction[a] == "hostile") then
                local p = actorPos[a] or V5.vec3(0, 0, 0)
                local d2 = Math.dist_sq(center, p)
                if d2 <= r2 then
                    table.insert(hits, { actor = a, pos = p, hp = actorHp[a] or 100, dist_sq = d2 })
                end
            end
        end
        table.sort(hits, function(x: NearActor, y: NearActor): boolean
            if x.dist_sq ~= y.dist_sq then return x.dist_sq < y.dist_sq end
            return x.actor.idx < y.actor.idx
        end)
        while #hits > maxHits do
            table.remove(hits)
        end
        return V5.makeQueryBuffer(hits)
    end

    -- Query.actors_near builder with the two mask terminals. The bit of an actor is its slot, not its row.
    local function actorsNear(origin: Vec3, radius: number)
        local hits = _batchActorsNear(origin, radius)
        return table.freeze({
            count = function(_self: unknown): number return hits:count() end,
            to_mask64 = function(_self: unknown): BitMask64
                local lo, hi = 0, 0
                for i = 1, hits:count() do
                    local slot = actorSlots[assert(hits:actor_at(i))]
                    assert(slot < 64, "to_mask64 rejects an actor slot above 63; use to_actor_mask")
                    if slot < 32 then lo = bit32.bor(lo, bit32.lshift(1, slot)) else hi = bit32.bor(hi, bit32.lshift(1, slot - 32)) end
                end
                return V5.makeMask64(lo, hi)
            end,
            to_actor_mask = function(_self: unknown): ActorMask
                hookActorMasks += 1
                assert(hookActorMasks <= 8, "one hook makes at most 8 ActorMask values")
                local words = { 0, 0, 0, 0, 0, 0, 0, 0 }
                for i = 1, hits:count() do
                    local slot = actorSlots[assert(hits:actor_at(i))]
                    local w = math.floor(slot / 32) + 1
                    words[w] = bit32.bor(words[w], bit32.lshift(1, slot % 32))
                end
                return table.freeze({ kind = "ActorMask" :: "ActorMask", words = table.freeze(words), hook_serial = hookSerial })
            end,
        })
    end

    local Query = table.freeze({
        actors_near = actorsNear,
        batch_actors_near = _batchActorsNear,
        batch_view = _batchActorsNear,
        batch = function(spec: { origin: Vec3, radius_m: number, max_hits: number?, hostile_only: boolean? })
            return _batchActorsNear(spec.origin, spec.radius_m, spec)
        end,
        batch_citizens_in_district = function(_district: DistrictId, outBuf: buffer, maxCount: number): number
            assert(buffer.len(outBuf) >= maxCount * 48, "CitizenState48 buffer too small")
            local n = math.min(maxCount, 4)
            for i = 0, n - 1 do
                buffer.writeu32(outBuf, i * 48 + 0, i + 1)
                buffer.writeu32(outBuf, i * 48 + 4, 1)
            end
            return n
        end,
        batch_polities = function(outBuf: buffer, maxCount: number): number
            assert(buffer.len(outBuf) >= maxCount * 48, "PolityState48 buffer too small")
            local n = math.min(maxCount, 2)
            for i = 0, n - 1 do
                buffer.writeu32(outBuf, i * 48 + 0, i + 1)
                buffer.writeu32(outBuf, i * 48 + 4, 1)
            end
            return n
        end,
        batch_markets = function(district: DistrictId?, outBuf: buffer, maxCount: number): number
            assert(buffer.len(outBuf) >= maxCount * 32, "MarketRow32 buffer too small")
            local n = math.min(maxCount, 4)
            for i = 0, n - 1 do
                buffer.writeu16(outBuf, i * 32 + 16, if district then district.idx else 1)
                buffer.writeu16(outBuf, i * 32 + 18, i + 1)
            end
            return n
        end,
    })

    local function itemKey(item: string | ObjectId): string
        if type(item) == "table" then
            return "obj:" .. tostring(item.idx)
        end
        return item
    end

    local Inventory = table.freeze({
        has = function(actor: Actor, item: string | ObjectId, count: number?): boolean
            local need = count or 1
            local bag = inventories[actor]
            return bag ~= nil and (bag[itemKey(item)] or 0) >= need
        end,
        count = function(actor: Actor, item: string | ObjectId): number
            local bag = inventories[actor]
            return if bag then (bag[itemKey(item)] or 0) else 0
        end,
        add = function(actor: Actor, item: string | ObjectId, count: number): Fault?
            local err = stageCmd("Inventory.add", { actor, item, count })
            if err then return err end
            local bag = inventories[actor]
            if not bag then bag = {}; inventories[actor] = bag end
            local k = itemKey(item)
            bag[k] = (bag[k] or 0) + count
            return nil
        end,
        remove = function(actor: Actor, item: string | ObjectId, count: number): Fault?
            local bag = inventories[actor]
            local k = itemKey(item)
            if not bag or (bag[k] or 0) < count then
                if implicitTx then implicitTx:check("insufficient_items") end
                return "insufficient_items"
            end
            local err = stageCmd("Inventory.remove", { actor, item, count })
            if err then return err end
            bag[k] -= count
            return nil
        end,
        equip = function(actor: Actor, item: string | ObjectId, slot: string): Fault?
            local err = stageCmd("Inventory.equip", { actor, item, slot })
            if err then return err end
            local eq = equipped[actor]
            if not eq then eq = {}; equipped[actor] = eq end
            eq[slot] = item
            return nil
        end,
        equipment = function(actor: Actor, slot: string): (string | ObjectId)?
            local eq = equipped[actor]
            return if eq then eq[slot] else nil
        end,
    })

    -- The ID of a new contract arrives after the commit in the keyed Events.Economy.contract_result.
    local function stageContract(cmd: string, districtId: number, spec: EventMap, key: string?): Fault?
        if key == "" then return "invalid_arg" end
        local err = stageCmd(cmd, { districtId, spec, key or "" })
        if err then return err end
        local contract = V5.makeHandle("ContractId", nextContractIdx, 1)
        nextContractIdx += 1
        table.insert(pendingContracts, { key = key, contract = contract })
        return nil
    end

    local Economy = table.freeze({
        MARKET_ROW_STRIDE = 32,
        TRADE_ORDER_STRIDE = 32,
        market_price = function(item: string, _market: string)
            local p = marketPrices[item] or { bid = 10, ask = 12 }
            return table.freeze({ bid = p.bid, ask = p.ask })
        end,
        execute_trade = function(buyer: Actor, seller: Actor, item: string, qty: number, unitPrice: number): Fault?
            return stageCmd("Economy.execute_trade", { buyer, seller, item, qty, unitPrice })
        end,
        create_obligation = function(districtId: number, spec: EventMap, key: string?): Fault?
            return stageContract("Economy.create_obligation", districtId, spec, key)
        end,
        post_contract = function(districtId: number, spec: EventMap, key: string?): Fault?
            return stageContract("Economy.post_contract", districtId, spec, key)
        end,
        settle_debt = function(contract: Handle64, spec: EventMap): Fault?
            if not openContracts[contract] then return "stale_handle" end
            return stageCmd("Economy.settle_debt", { contract, spec })
        end,
        home_district = function(_citizen: CitizenId): DistrictId?
            return V5.makeHandle("DistrictId", 1, 1)
        end,
        market_quote_fast = function(_district: DistrictId, _commodityId: number, mintId: number?): (number, number, number, number, number)
            if (mintId or 0) > 1 then return 0, 0, 0, 0, 0 end -- harness markets use mint 1 only
            return 655360, 655360, 120, 140, 1
        end,
        read_markets_batch = function(keysBuf: buffer, outBuf: buffer, count: number): number
            assert(keysBuf ~= outBuf, "read_markets_batch needs two buffers")
            assert(rowCountOk(count, 1024) and buffer.len(keysBuf) >= count * 4 and buffer.len(outBuf) >= count * 32, "MarketRow32 out_buf too small")
            for i = 0, count - 1 do
                local off = i * 32
                -- As in the host: districts 0..7, commodities 0..7 and mints 0..1. Any other key gives a zero row.
                local districtId, commodityId = buffer.readu16(keysBuf, i * 4), buffer.readu8(keysBuf, i * 4 + 2)
                buffer.fill(outBuf, off, 0, 32)
                if districtId > 7 or commodityId > 7 or buffer.readu8(keysBuf, i * 4 + 3) > 1 then continue end
                buffer.writeu16(outBuf, off + 22, 1) -- mint 1
                buffer.writeu32(outBuf, off + 24, 1) -- last_gen
                buffer.writeu16(outBuf, off + 16, districtId)
                buffer.writeu16(outBuf, off + 18, commodityId)
                buffer.writei32(outBuf, off + 0, 655360 + i * 16384)
                buffer.writei32(outBuf, off + 4, 655360)
                buffer.writeu32(outBuf, off + 8, 100 + i * 10)
                buffer.writeu32(outBuf, off + 12, 120 + i * 5)
            end
            return count
        end,
        pack_trade_order = function(buf: buffer, idx: number, actor: Handle64, districtId: number, commodityId: number, sideFlags: number, qty: number, limitQ16: number, expectedGen: number, expiryRel: number, nonce: number, mintId: number?)
            local off = idx * 32
            assert(off + 32 <= buffer.len(buf), "TradeOrder32 buffer overflow")
            buffer.writeu32(buf, off + 0, actor.idx)
            buffer.writeu32(buf, off + 4, actor.gen)
            buffer.writeu16(buf, off + 8, districtId)
            buffer.writeu8(buf, off + 10, commodityId)
            buffer.writeu8(buf, off + 11, mintId or 0)
            buffer.writeu16(buf, off + 12, sideFlags)
            buffer.writeu16(buf, off + 14, qty)
            buffer.writei32(buf, off + 16, limitQ16)
            buffer.writeu32(buf, off + 20, expectedGen)
            buffer.writeu32(buf, off + 24, expiryRel)
            buffer.writeu32(buf, off + 28, nonce)
        end,
        submit_orders_batch = function(ordersBuf: buffer, count: number): Fault?
            local fault = batchFault(ordersBuf, count, 32, 512)
            if fault then return fault end
            for i = 0, count - 1 do
                local off = i * 32
                -- The harness markets of read_markets_batch, all of generation 1.
                local districtId, commodityId = buffer.readu16(ordersBuf, off + 8), buffer.readu8(ordersBuf, off + 10)
                if districtId > 7 or commodityId > 7 or buffer.readu8(ordersBuf, off + 11) > 1
                    or buffer.readu16(ordersBuf, off + 12) > 3 or buffer.readu32(ordersBuf, off + 4) == 0
                    or buffer.readu32(ordersBuf, off + 20) ~= 1 then
                    return "invalid_arg"
                end
            end
            lwBatchOrders += count
            return stageCmd("Economy.submit_orders_batch", { count })
        end,
        submit_batch = function(cmdBuf: buffer, count: number): Fault?
            return livingBatch("Economy.submit_batch", cmdBuf, count, { 8 })
        end,
    })

    local Craft = table.freeze({
        WFC_CELL_STRIDE = 16,
        synthesize = function(actor: Actor, recipe: string, optsTbl: EventMap?): ObjectId
            local obj = V5.makeHandle("ObjectId", nextObjIdx, 1)
            nextObjIdx += 1
            local err = stageCmd("Craft.synthesize", { actor, recipe, optsTbl or {} })
            if not err then
                table.insert(pendingCrafts, { actor = actor, recipe = recipe, item = obj })
            end
            return obj
        end,
        solve_wfc = function(rulesetKey: string, seed: number, dims: Vec3, leadTicks: number?): (Handle64?, Fault?)
            assert(rulesetKey ~= "", "Craft.solve_wfc requires ruleset_key")
            local lead = math.max(1, math.floor(leadTicks or 4))
            local cells = math.clamp(math.floor(dims.x * dims.y * dims.z), 1, 64)
            local sess = V5.makeHandle("WfcSessionHandle", nextWfcSessionIdx, 1)
            nextWfcSessionIdx += 1
            local commitTick = tick + lead
            local err = stageCmd("Craft.solve_wfc", { rulesetKey, seed, cells, commitTick })
            if err then return nil, err end
            wfcSessions[sess] = { rulesetKey = rulesetKey, cellCount = cells, commitTick = commitTick, seed = seed }
            table.insert(pendingWfcSolves, {
                session = sess, rulesetKey = rulesetKey, cellCount = cells,
                commitTick = commitTick, seed = seed, fired = false,
            })
            return sess, nil
        end,
        wfc_status_fast = function(session: Handle64): (string, number, number)
            local rec = wfcSessions[session]
            if not rec then return "stale", 0, 0 end
            if tick >= rec.commitTick then
                return "ready", rec.cellCount, rec.commitTick
            end
            return "pending", 0, rec.commitTick
        end,
        wfc_result_buf = function(session: Handle64, outBuf: buffer, maxCells: number): number
            local rec = wfcSessions[session]
            if not rec or tick < rec.commitTick then return 0 end
            local n = math.min(rec.cellCount, maxCells)
            assert(buffer.len(outBuf) >= n * 16, "WfcCellOut16 buffer too small")
            for i = 0, n - 1 do
                local off = i * 16
                buffer.writeu16(outBuf, off + 0, i % 8)
                buffer.writeu16(outBuf, off + 2, 0)
                buffer.writeu16(outBuf, off + 4, math.floor(i / 8))
                buffer.writeu16(outBuf, off + 6, (i + rec.seed) % 4)
                buffer.writeu8(outBuf, off + 8, i % 4)
                buffer.writeu8(outBuf, off + 9, 1)
                buffer.writeu16(outBuf, off + 10, 1)
                buffer.writeu32(outBuf, off + 12, rec.commitTick)
            end
            return n
        end,
    })

    local Stealth = table.freeze({
        light_gem = function(actor: Actor): number
            return lightGems[actor] or 0.0
        end,
        incapacitate = function(actor: Actor, kind: string, durTicks: number): Fault?
            assert(kind == "unconscious" and durTicks > 0)
            local err = stageCmd("Stealth.incapacitate", { actor, kind, durTicks })
            if err then return err end
            incapacitatedUntil[actor] = tick + durTicks
            return nil
        end,
    })

    local Arcane = table.freeze({
        time_volume = function(caster: Actor, center: Vec3, radius: number, scale: number, exempt: (ActorMask | BitMask64)?, durTicks: number): Fault?
            assert(liveActors[caster], "Arcane.time_volume requires live caster")
            assert(type(durTicks) == "number" and durTicks >= 1, "Arcane.time_volume requires ticks as arg 6")
            if exempt and exempt.kind == "ActorMask" then
                assert(exempt.hook_serial == hookSerial, "stale ActorMask: a mask is valid only in the hook that made it")
            end
            return stageCmd("Arcane.time_volume", { caster, center, radius, scale, exempt or false, durTicks })
        end,
    })

    local Mounts = table.freeze({
        mount = function(rider: Actor, mount: Actor, seat: number, key: string): Fault?
            if key == "" or #key > 96 or seat % 1 ~= 0 or seat < 0 or seat > 65535 then return "invalid_arg" end
            if pendingClaims[key] then return "cooldown" end
            local err = stageCmd("Mounts.mount", { rider, mount, seat, key })
            if err == nil then pendingClaims[key] = true end
            return err
        end,
        mount_state = function(rider: Actor): MountState?
            return mountStates[rider]
        end,
    })

    local Social = table.freeze({
        CITIZEN_STATE_STRIDE = 48,
        SOCIAL_EDGE_STRIDE = 32,
        LIVING_CMD_STRIDE = 32,
        LW_OP_NEED_DELTA = 1,
        LW_OP_SFDB_DELTA = 2,
        LW_OP_RUMOR_QUEUE = 3,
        LW_OP_SCHEDULE_EXC = 4,
        LW_OP_POLITY_STRAIN = 5,
        LW_OP_HABITAT_DELTA = 6,
        LW_OP_FIELD_INJECT = 7,
        LW_OP_ECON_TARIFF = 8,
        actor = function(c: Citizen): Actor?
            return citizenActors[c]
        end,
        knows_fact = function(c: Citizen, f: FactId): boolean
            local known = knownFacts[c]
            return known ~= nil and known[f] == true
        end,
        record_fact = function(c: Citizen, factSpec: string | EventMap): FactId
            local f = V5.makeHandle("FactId", nextFactIdx, 1)
            nextFactIdx += 1
            local err = stageCmd("Social.record_fact", { c, factSpec, f })
            if not err then
                local fkey: string? = if type(factSpec) == "table" and type((factSpec :: EventMap).key) == "string" then (factSpec :: EventMap).key :: string else nil
                table.insert(pendingFacts, { citizen = c, fact = f, key = fkey })
            end
            return f
        end,
        request_record_fact = function(speaker: CitizenId, kindId: number, subject: Handle64, valueI32: number, key: string): Fault?
            local f = V5.makeHandle("FactId", nextFactIdx, 1)
            nextFactIdx += 1
            local err = stageCmd("Social.request_record_fact", { speaker, kindId, subject, valueI32, key })
            if err then return err end
            table.insert(pendingFactResults, { key = key, citizen = speaker, fact = f, outcome = "accepted" })
            return nil
        end,
        dyadic_axes_fast = function(_a: CitizenId, _b: CitizenId): (number, number, number, number, number, number)
            return 12000, 9600, 8000, 0, 14000, 2
        end,
        read_citizens_batch = function(idsBuf: buffer, outBuf: buffer, count: number): number
            assert(idsBuf ~= outBuf, "read_citizens_batch needs two buffers")
            assert(rowCountOk(count, 1024) and buffer.len(outBuf) >= count * 48, "CitizenState48 buffer too small")
            return count
        end,
        read_edges_batch = function(_owner: CitizenId, outBuf: buffer, maxEdges: number): number
            assert(buffer.len(outBuf) >= maxEdges * 32, "SocialEdge32 buffer too small")
            return math.min(maxEdges, 2)
        end,
        pack_cmd = function(buf: buffer, idx: number, op: number, flagsVal: number, auxU32: number, subject: Handle64, target: Handle64, val0: number, val1: number)
            local off = idx * 32
            assert(off + 32 <= buffer.len(buf), "LivingCmd32 buffer overflow")
            buffer.writeu16(buf, off + 0, op)
            buffer.writeu16(buf, off + 2, flagsVal)
            buffer.writeu32(buf, off + 4, auxU32)
            buffer.writeu32(buf, off + 8, subject.idx)
            buffer.writeu32(buf, off + 12, subject.gen)
            buffer.writeu32(buf, off + 16, target.idx)
            buffer.writeu32(buf, off + 20, target.gen)
            buffer.writei32(buf, off + 24, val0)
            buffer.writei32(buf, off + 28, val1)
        end,
        submit_batch = function(cmdBuf: buffer, count: number): Fault?
            return livingBatch("Social.submit_batch", cmdBuf, count, { 1, 2, 3 })
        end,
        propose_offer_sheet = function(source: Citizen, target: Citizen, kind: string): Fault?
            local targetActor = citizenActors[target]
            if targetActor and (incapacitatedUntil[targetActor] or -1) > tick then
                return "so6_denied"
            end
            return stageCmd("Social.propose_offer_sheet", { source, target, kind })
        end,
    })

    local Politics = table.freeze({
        POLITY_STATE_STRIDE = 48,
        jurisdiction_at_fast = function(_district: DistrictId): (PolityId?, number, number, number)
            return V5.makeHandle("PolityId", 1, 1), 1, 500, 1
        end,
        read_polities_batch = function(idsBuf: buffer, outBuf: buffer, count: number): number
            assert(idsBuf ~= outBuf, "read_polities_batch needs two buffers")
            assert(rowCountOk(count, 1024) and buffer.len(idsBuf) >= count * 8 and buffer.len(outBuf) >= count * 48, "PolityState48 buffer too small")
            for i = 0, count - 1 do
                assert(buffer.readu32(idsBuf, i * 8 + 4) ~= 0, "read_polities_batch got a null polity handle")
                buffer.copy(outBuf, i * 48, idsBuf, i * 8, 8)
            end
            return count
        end,
        eval_deontic_law = function(_polity: PolityId, _ruleId: number, _citizen: CitizenId): (number, number)
            return 2, 2
        end,
        submit_batch = function(cmdBuf: buffer, count: number): Fault?
            return livingBatch("Politics.submit_batch", cmdBuf, count, { 5 })
        end,
        stamp_modular_settlement = function(polityId: PolityId, blueprintKey: string, origin: Vec3, seed: number): Fault?
            assert(blueprintKey ~= "", "stamp_modular_settlement requires blueprint_key")
            local err = stageCmd("Politics.stamp_modular_settlement", { polityId, blueprintKey, origin, seed })
            if err then return err end
            table.insert(pendingStamps, {
                polity = polityId,
                blueprintKey = blueprintKey,
                origin = origin,
                buildingCount = 12,
            })
            return nil
        end,
    })

    local Living = table.freeze({
        SCHEDULE_SLOT_STRIDE = 32,
        HABITAT_ROW_STRIDE = 32,
        citizen_activity_fast = function(_citizen: CitizenId): (number, VenueId?, number)
            return 2, V5.makeHandle("VenueId", 10, 1), 3600
        end,
        read_schedules_batch = function(idsBuf: buffer, outBuf: buffer, count: number): number
            assert(idsBuf ~= outBuf, "read_schedules_batch needs two buffers")
            assert(rowCountOk(count, 1024) and buffer.len(outBuf) >= count * 32, "ScheduleSlot32 buffer too small")
            return count
        end,
        read_habitats_batch = function(zonesBuf: buffer, outBuf: buffer, count: number): number
            assert(zonesBuf ~= outBuf, "read_habitats_batch needs two buffers")
            assert(rowCountOk(count, 1024) and buffer.len(zonesBuf) >= count * 8 and buffer.len(outBuf) >= count * 32, "HabitatRow32 buffer too small")
            for i = 0, count - 1 do
                assert(buffer.readu32(zonesBuf, i * 8 + 4) ~= 0, "read_habitats_batch got a null zone handle")
                buffer.copy(outBuf, i * 32, zonesBuf, i * 8, 8)
            end
            return count
        end,
        submit_batch = function(cmdBuf: buffer, count: number): Fault?
            return livingBatch("Living.submit_batch", cmdBuf, count, { 4, 6 })
        end,
    })

    local Fields = table.freeze({
        FIELD_SAMPLE_STRIDE = 32,
        sample_batch = function(reqOutBuf: buffer, count: number): number
            assert(rowCountOk(count, 1024) and buffer.len(reqOutBuf) >= count * 32, "FieldSample32 buffer too small")
            -- Check every row first: a malformed request writes no row.
            local usedSlots: { [number]: number } = {}
            for i = 0, count - 1 do
                -- vals@16 holds the lowest four set bits in ascending order, so a mask has 1..4 bits of channels 0..7.
                local mask = buffer.readu32(reqOutBuf, i * 32 + 12)
                assert(mask ~= 0 and mask <= 0xFF, "FieldSample32 channel_mask needs a channel in bits 0..7")
                local used = 0
                for channel = 0, 7 do
                    if bit32.btest(mask, bit32.lshift(1, channel)) then used += 1 end
                end
                assert(used <= 4, "FieldSample32 channel_mask selects more than four channels")
                usedSlots[i] = used
            end
            for i = 0, count - 1 do
                -- The window is 8 x 8 cells of 32 m, the first with its centre at 0. A value outside it is the
                -- canonical quiet NaN. Inside it the harness keeps the values that the caller wrote.
                local off = i * 32
                local x, y, z = buffer.readf32(reqOutBuf, off), buffer.readf32(reqOutBuf, off + 4), buffer.readf32(reqOutBuf, off + 8)
                local inside = x >= -16 and x < 240 and z >= -16 and z < 240 and math.abs(y) < math.huge
                for slot = 0, 3 do
                    if slot >= usedSlots[i] then
                        buffer.writeu32(reqOutBuf, off + 16 + slot * 4, 0)
                    elseif not inside then
                        buffer.writeu32(reqOutBuf, off + 16 + slot * 4, 0x7FC00000)
                    end
                end
            end
            return count
        end,
        inject_batch = function(cmdBuf: buffer, count: number): Fault?
            return livingBatch("Fields.inject_batch", cmdBuf, count, { 7 })
        end,
    })

    local Quest = table.freeze({
        is_active = function(q: QuestId): boolean
            return activeQuests[q] == true
        end,
        advance = function(q: QuestId, obj: string, delta: number): Fault?
            return stageCmd("Quest.advance", { q, obj, delta })
        end,
        spawn_emergent = function(templateKey: string, bindingsBuf: buffer, bindCount: number, key: string): Fault?
            if templateKey == "" or key == "" or not rowCountOk(bindCount, 64) or buffer.len(bindingsBuf) < bindCount * 16 then
                return "invalid_arg"
            end
            -- One row for each role. The harness has no cooked template, so it takes `bindCount` as the number of roles.
            local seenRoles: { [number]: boolean } = {}
            for i = 0, bindCount - 1 do
                local off = i * 16
                local role = buffer.readu16(bindingsBuf, off + 8)
                local reservedZero = buffer.readu16(bindingsBuf, off + 10) == 0 and buffer.readu32(bindingsBuf, off + 12) == 0
                if buffer.readu32(bindingsBuf, off + 4) == 0 or role >= bindCount or seenRoles[role] or not reservedZero then
                    return "invalid_arg"
                end
                seenRoles[role] = true
            end
            local err = stageCmd("Quest.spawn_emergent", { templateKey, bindCount, key })
            if err then return err end
            local q = V5.makeHandle("QuestId", 900 + tick, 1)
            activeQuests[q] = true
            table.insert(pendingQuestResults, { key = key, quest = q, outcome = "accepted" })
            return nil
        end,
    })

    local Codex = table.freeze({
        discover = function(key: string): Fault?
            local err = stageCmd("Codex.discover", { key })
            if err then return err end
            codexSet[key] = true
            return nil
        end,
        is_discovered = function(key: string): boolean
            return codexSet[key] == true
        end,
    })

    local Coop = table.freeze({
        COOP_PEER_ROW_STRIDE = 32,
        player_actor = function(slot: number): Actor?
            return playerSlots[slot]
        end,
        active_player_count = function(): number
            local n = 0
            for _ in playerSlots do n += 1 end
            return n
        end,
        is_confirmed_tick = function(): boolean
            requireConfirmedInputs()
            return true
        end,
        profile_fast = function(): (number, number, number, number)
            local n = 0
            for _ in playerSlots do n += 1 end
            return 1, 4, n, 1
        end,
        session_limits_fast = function(): (number, number, number, number)
            return 8, 4, 2, 300
        end,
        read_peers_batch = function(outBuf: buffer, maxPeers: number): number
            assert(maxPeers >= 0 and buffer.len(outBuf) >= maxPeers * 32, "CoopPeerRow32 buffer too small")
            local written = 0
            for slot = 0, maxPeers - 1 do
                if playerSlots[slot] then
                    local off = written * 32
                    buffer.writeu32(outBuf, off + 0, slot + 1)
                    buffer.writeu32(outBuf, off + 4, 1)
                    buffer.writeu16(outBuf, off + 16, slot)
                    buffer.writeu16(outBuf, off + 18, if slot == 0 then 7 else 5)
                    buffer.writeu32(outBuf, off + 20, 1)
                    buffer.writeu32(outBuf, off + 24, 1)
                    buffer.writeu32(outBuf, off + 28, 0)
                    written += 1
                end
            end
            return written
        end,
        request_calendar_vote = function(days: number, mode: string): Fault?
            if not currentTickConfirmed then return "unconfirmed_tick" end
            if not TIME_SKIP_MODES[mode] then return "invalid_arg" end
            local err = stageCmd("Coop.request_calendar_vote", { days, mode })
            if err then return err end
            voteActive = true
            return nil
        end,
        cancel_time_vote = function(): Fault?
            if not currentTickConfirmed then return "unconfirmed_tick" end
            local err = stageCmd("Coop.cancel_time_vote", {})
            if err then return err end
            voteActive = false
            return nil
        end,
        time_vote_state_fast = function(): (boolean, number, number, number, number)
            return voteActive, if voteActive then 1 else 0, 0, 2, if voteActive then 120 else 0
        end,
    })

    local LiveOps = table.freeze({
        content_revision_fast = function(): (number, number, number)
            return 56, 1, 3
        end,
        has_patch = function(patchKey: string): boolean
            return liveopsPatches[patchKey] == true
        end,
        feature_flag = function(flagKey: string): boolean
            return liveopsFlags[flagKey] == true
        end,
        event_schedule_active = function(eventKey: string): (boolean, number)
            if eventKey == "ev:solstice_market" then
                return true, 14
            end
            return false, 0
        end,
        ugc_quota_fast = function(): (number, number, number)
            return 2, 16, 14
        end,
    })

    local Progression = table.freeze({
        resource_pool = function(actor: Actor, key: string)
            local pools = resourcePools[actor]
            local cur = if pools then (pools[key] or 0) else 0
            return table.freeze({ current = cur, cap = 281474976710655 }) -- exact u48 max 2^48 - 1
        end,
        delta_resource_pool = function(actor: Actor, key: string, delta: number): Fault?
            assert(delta % 1 == 0, "u48 exact integer delta")
            local err = stageCmd("Progression.delta_resource_pool", { actor, key, delta })
            if err then return err end
            local pools = resourcePools[actor]
            if not pools then pools = {}; resourcePools[actor] = pools end
            local nextVal = (pools[key] or 0) + delta
            assert(nextVal >= 0 and nextVal <= 281474976710655, "u48 pool bounds")
            pools[key] = nextVal
            return nil
        end,
        create_rollback_anchor = function(key: string, anchorOpts: EventMap?): (Handle64?, Fault?)
            local err = stageCmd("Progression.create_rollback_anchor", { key, anchorOpts or {} })
            if err then return nil, err end
            rollbackAnchors[key] = tick
            return V5.makeHandle("AnchorId", tick + 1, 1), nil
        end,
    })

    -- Save state crosses an untyped store: the script's own schema type goes in here and comes out of state and state_v2.
    local function savedCopy(data: unknown): SavedData
        assert(type(data) == "table", "Save state must be a table")
        return table.clone(data :: SavedData)
    end

    local Save = table.freeze({
        state = function<T>(key: string, defaults: T): T
            if not savedStore[key] then
                savedStore[key] = { ver = 1, data = savedCopy(defaults) }
            end
            return (savedStore[key].data :: unknown) :: T
        end,
        state_v2 = function<T, P>(key: string, schemaVer: number, defaults: T, migrateFn: ((P) -> T)?): T
            assert(schemaVer >= 1 and schemaVer % 1 == 0, "Save.state_v2 requires schemaVer >= 1")
            local existing = savedStore[key]
            if existing then
                if existing.ver < schemaVer and migrateFn then
                    savedStore[key] = { ver = schemaVer, data = savedCopy(migrateFn((existing.data :: unknown) :: P)) }
                else
                    existing.ver = schemaVer
                end
            else
                savedStore[key] = { ver = schemaVer, data = savedCopy(defaults) }
            end
            return (savedStore[key].data :: unknown) :: T
        end,
        snapshot_meta_fast = function(): (number, number, number, number)
            return saveGen, 6, tick, 2
        end,
        dirty_stripes_fast = function(): (number, number, number)
            return 3, 12288, 1024
        end,
        request_checkpoint = function(reason: string): Fault?
            if not currentTickConfirmed then return "unconfirmed_tick" end
            local err = stageCmd("Save.request_checkpoint", { reason })
            if err then return err end
            saveGen += 1
            return nil
        end,
        kv_has = function(key: string): boolean
            return kvStore[key] == true
        end,
        kv_delete = function(key: string): Fault?
            if not currentTickConfirmed then return "unconfirmed_tick" end
            local err = stageCmd("Save.kv_delete", { key })
            if err then return err end
            kvStore[key] = nil
            return nil
        end,
    })

    local Rule = table.freeze({
        on = registerRule,
        when = makeV4Builder,
    })

    local Tx = table.freeze({
        run = runTx,
    })

    local host = {}
    host.env = table.freeze({
        Rule = Rule,
        Events = Events,
        Tx = Tx,
        World = World,
        Ticks = Ticks,
        Math = Math,
        KernelMath = KernelMath,
        Jobs = Jobs,
        Struct = StructApi,
        Timer = Timer,
        Entity = Entity,
        Actor = ActorApi,
        Physics = Physics,
        Character = Character,
        Vehicles = Vehicles,
        CollisionLayer = V5.CollisionLayer,
        Handle64 = V5.Handle64,
        Ai = Ai,
        Combat = Combat,
        Query = Query,
        Inventory = Inventory,
        Economy = Economy,
        Craft = Craft,
        Stealth = Stealth,
        Arcane = Arcane,
        Mounts = Mounts,
        Social = Social,
        Politics = Politics,
        Living = Living,
        Fields = Fields,
        Quest = Quest,
        Codex = Codex,
        Coop = Coop,
        LiveOps = LiveOps,
        Progression = Progression,
        Save = Save,
    })

    function host.spawnActor(idx: number, pos: Vec3, hp: number, faction: string): Actor
        local a = V5.makeHandle("Actor", idx, 1)
        liveActors[a] = true
        if not actorSlots[a] then
            assert(nextActorSlot < 256, "the harness has 256 actor slots")
            actorSlots[a] = nextActorSlot
            nextActorSlot += 1
        end
        actorPos[a] = pos
        actorFwd[a] = V5.vec3(0, 0, 1)
        actorHp[a] = hp
        actorFaction[a] = faction
        return a
    end

    function host.bindCitizen(a: Actor, cid: number): Citizen
        local c = V5.makeHandle("Citizen", cid, 1)
        actorCitizens[a] = c
        citizenActors[c] = a
        return c
    end

    function host.bindPlayer(slot: number, a: Actor, c: Citizen?)
        playerSlots[slot] = a
        if c then playerCitizens[slot] = c end
    end

    function host.setLightGem(a: Actor, val: number)
        lightGems[a] = val
    end

    function host.addInventory(a: Actor, item: string, count: number)
        if not inventories[a] then inventories[a] = {} end
        inventories[a][item] = (inventories[a][item] or 0) + count
    end

    function host.makeObject(wearQ8: number, residueMask: number): ObjectId
        local o = V5.makeHandle("ObjectId", nextObjIdx, 1)
        nextObjIdx += 1
        objectCores[o] = { wear_q8 = wearQ8, residue_mask = residueMask }
        return o
    end

    function host.setPool(a: Actor, key: string, val: number)
        if not resourcePools[a] then resourcePools[a] = {} end
        resourcePools[a][key] = val
    end

    function host.setActiveQuest(q: QuestId, active: boolean)
        activeQuests[q] = active
    end

    function host.grantKnownFact(c: Citizen, f: FactId)
        if not knownFacts[c] then knownFacts[c] = {} end
        knownFacts[c][f] = true
    end

    function host.setMountState(rider: Actor, mount: Actor, seat: number)
        mountStates[rider] = table.freeze({ mount = mount, seat = seat })
    end

    function host.setFaultOnMove(v: boolean) faultOnMove = v end
    function host.setFaultOnCmd(cmd: string?) faultOnCmd = cmd end
    function host.setGrounded(a: Actor, grounded: boolean) charGrounded[a] = grounded end
    function host.setWaterLevel(y: number) waterLevel = y end
    function host.setWallState(a: Actor, onWall: boolean, normal: Vec3?, side: number?)
        charWalls[a] = { onWall = onWall, normal = normal or V5.vec3(1, 0, 0), side = side or 1, matId = 2 }
    end
    function host.setPlatformPose(platform: MovingPlatform, px: number, py: number, pz: number, qx: number?, qy: number?, qz: number?, qw: number?)
        platformPoses[platform] = { px, py, pz, qx or 0, qy or 0, qz or 0, qw or 1 }
    end
    function host.setVehicleWheelFlags(vehicle: Vehicle, wheelIdx: number, wFlags: number)
        if not vehicleWheelFlags[vehicle] then vehicleWheelFlags[vehicle] = {} end
        vehicleWheelFlags[vehicle][wheelIdx] = wFlags
    end
    function host.isVehiclePinned(vehicle: Vehicle): boolean return vehiclePinned[vehicle] == true end
    function host.seedSeekerTable(name: string, rows: { SeekerRow })
        local tbl = getOrCreateSimTable(name)
        table.clear(tbl._rows)
        for _, r in rows do
            table.insert(tbl._rows, table.clone(r))
        end
    end
    function host.emittedJobCmds() return emittedJobCmds end
    function host.charMode(a: Actor): string return charModes[a] or "walk" end
    function host.rollbackAnchorTick(key: string): number? return rollbackAnchors[key] end
    function host.fixedStepAllocs(): number return fixedStepAllocs end
    function host.recordFixedStepAlloc() fixedStepAllocs += 1 end
    function host.resetFixedStepAllocs() fixedStepAllocs = 0 end

    -- A field of a payload that a rule option filters on, or nil when the payload has no such field.
    local function payloadField(payload: unknown, field: string): unknown
        return if type(payload) == "table" then (payload :: { [string]: unknown })[field] else nil
    end

    function host.deliver<T>(signal: Signal<T>, ev: T, confirmed: boolean?)
        local isConfirmed = if confirmed == nil then true else confirmed
        local evKey, impulseNs, slip = payloadField(ev, "key"), payloadField(ev, "impulse_ns"), payloadField(ev, "slip_ratio")
        signal.current.ev = ev
        local prevConfirmed = currentTickConfirmed
        currentTickConfirmed = isConfirmed
        for _, r in rules do
            if rawequal(r.signal, signal) then
                if r.filterKey and evKey ~= r.filterKey then
                    continue
                end
                if r.minImpulseNs and (type(impulseNs) ~= "number" or impulseNs < r.minImpulseNs) then
                    continue
                end
                if r.minSlip and (type(slip) ~= "number" or slip < r.minSlip) then
                    continue
                end
                if r.confirmedOnly and not isConfirmed then
                    continue
                end
                if r.remaining > 0 then
                    continue
                end
                if r.coalesce == "per_tick" and r.lastCoalescedTick == tick then
                    continue
                end
                barrierHit = false
                beginHook()
                if r.whereFn then
                    local ok, pass = pcall(r.whereFn)
                    if not ok and not barrierHit then error(pass, 0) end
                    if not ok or not pass then continue end
                end
                local prevCoalescedTick = r.lastCoalescedTick
                if r.coalesce == "per_tick" then
                    r.lastCoalescedTick = tick
                end
                local failed = false
                if r.atomic then
                    local err = runTx(function(tx)
                        implicitTx = tx
                        r.handler()
                    end)
                    if err then failed = true end
                else
                    local snap = if isConfirmed then nil else snapshotState()
                    local ok, failure = pcall(r.handler)
                    if not ok then
                        if not snap or not barrierHit then error(failure, 0) end
                        restoreState(snap)
                        failed = true
                    end
                end
                if barrierHit then
                    r.lastCoalescedTick = prevCoalescedTick
                end
                if not failed and r.cooldown > 0 then
                    r.remaining = r.cooldown
                end
            end
        end
        signal.current.ev = nil
        currentTickConfirmed = prevConfirmed
    end

    function host.settleClaim(key: string, result: ClaimResultPayload)
        pendingClaims[key] = nil
        local fn = claimHandlers[key]
        if fn then
            beginHook()
            runTx(function(tx)
                implicitTx = tx
                fn(result)
            end)
        end
    end

    function host.settleJoint(key: string, accepted: boolean): JointId?
        local j: JointId? = nil
        if accepted then
            j = V5.makeHandle("Joint", nextJointIdx, 1)
            nextJointIdx += 1
            activeJoints[j] = true
        end
        host.deliver(Events.Physics.joint_result, {
            key = key,
            outcome = if accepted then "accepted" else "rejected",
            joint = j,
            tick = tick,
        }, true)
        return j
    end

    function host.settleBody(key: string, accepted: boolean): RigidBody?
        local b: RigidBody? = nil
        if accepted then
            b = V5.makeHandle("RigidBody", nextBodyIdx, 1)
            nextBodyIdx += 1
            actorPos[b] = V5.vec3(0, 0, 0)
        end
        host.deliver(Events.Physics.body_result, {
            key = key,
            outcome = if accepted then "accepted" else "rejected",
            body = b,
            tick = tick,
        }, true)
        return b
    end

    function host.settleSensor(key: string, accepted: boolean, occupants: { Actor }?): SensorVolume?
        local s: SensorVolume? = nil
        if accepted then
            s = V5.makeHandle("SensorVolume", nextSensorIdx, 1)
            nextSensorIdx += 1
            local entries: { NearActor } = {}
            for _, a in (occupants or {}) do
                table.insert(entries, { actor = a, pos = actorPos[a] or V5.vec3(0, 0, 0), hp = actorHp[a] or 100, dist_sq = 1.0 })
            end
            sensorOccupants[s] = entries
        end
        host.deliver(Events.Physics.sensor_result, {
            key = key,
            outcome = if accepted then "accepted" else "rejected",
            sensor = s,
            tick = tick,
        }, true)
        return s
    end

    function host.stepTicks(n: number)
        for _ = 1, n do
            tick += 1
            for _, r in rules do
                if r.remaining > 0 then r.remaining -= 1 end
            end
            for _, c in journal do
                table.insert(committed, c)
            end
            table.clear(journal)
            -- S3 post-commit continuations for staged crafts & facts.
            if #pendingCrafts > 0 then
                local batch = table.clone(pendingCrafts)
                table.clear(pendingCrafts)
                for _, item in batch do
                    host.deliver(Events.Craft.item_synthesized, {
                        actor = item.actor,
                        item = item.item,
                        recipe_key = item.recipe,
                    }, true)
                end
            end
            if #pendingFacts > 0 then
                local batch = table.clone(pendingFacts)
                table.clear(pendingFacts)
                for _, rec in batch do
                    if not knownFacts[rec.citizen] then knownFacts[rec.citizen] = {} end
                    knownFacts[rec.citizen][rec.fact] = true
                    host.deliver(Events.Social.fact_learned, {
                        fact = rec.fact,
                        citizen = rec.citizen,
                        key = rec.key,
                        kind_id = 1,
                    }, true)
                end
            end
            if #pendingFactResults > 0 then
                local batch = table.clone(pendingFactResults)
                table.clear(pendingFactResults)
                for _, rec in batch do
                    if not knownFacts[rec.citizen] then knownFacts[rec.citizen] = {} end
                    knownFacts[rec.citizen][rec.fact] = true
                    host.deliver(Events.Social.fact_result, {
                        key = rec.key,
                        outcome = rec.outcome,
                        fact = rec.fact,
                        tick = tick,
                    }, true)
                end
            end
            if #pendingQuestResults > 0 then
                local batch = table.clone(pendingQuestResults)
                table.clear(pendingQuestResults)
                for _, rec in batch do
                    host.deliver(Events.Quest.emergent_result, {
                        key = rec.key,
                        outcome = rec.outcome,
                        quest = rec.quest,
                        tick = tick,
                    }, true)
                end
            end
            if #pendingContracts > 0 then
                local batch = table.clone(pendingContracts)
                table.clear(pendingContracts)
                for _, rec in batch do
                    openContracts[rec.contract] = true
                    if rec.key then
                        host.deliver(Events.Economy.contract_result, {
                            key = rec.key,
                            outcome = "accepted",
                            contract = rec.contract,
                            tick = tick,
                        }, true)
                    end
                end
            end
            if #pendingTimeSkips > 0 then
                local batch = table.clone(pendingTimeSkips)
                table.clear(pendingTimeSkips)
                for _, rec in batch do
                    host.deliver(Events.World.time_skip_complete, {
                        delta_ticks = rec.days * 5184000,
                        cuts_run = rec.days,
                        days_elapsed = rec.days,
                        mode = rec.mode,
                    }, true)
                end
            end
            for _, rec in pendingWfcSolves do
                if not rec.fired and rec.commitTick <= tick then
                    rec.fired = true
                    host.deliver(Events.Craft.wfc_solve_ready, {
                        session = rec.session,
                        ruleset_key = rec.rulesetKey,
                        cell_count = rec.cellCount,
                        commit_tick = rec.commitTick,
                        solvable = true,
                    }, true)
                end
            end
            if #pendingStamps > 0 then
                local batch = table.clone(pendingStamps)
                table.clear(pendingStamps)
                for _, rec in batch do
                    host.deliver(Events.Politics.settlement_stamped, {
                        polity_id = rec.polity,
                        blueprint_key = rec.blueprintKey,
                        origin = rec.origin,
                        building_count = rec.buildingCount,
                        commit_tick = tick,
                    }, true)
                end
            end
            for _, a in armedTimers do
                if a.active and a.fireAt <= tick then
                    a.active = false
                    local fn = definedTimers[a.key]
                    if fn then
                        beginHook()
                        fn(a.target, a.payload)
                    end
                end
            end
            for _, t in timers do
                if t.active and t.fireAt <= tick then
                    beginHook()
                    t.fn()
                    if t.period then
                        t.fireAt = tick + t.period
                    else
                        t.active = false
                    end
                end
            end
        end
    end

    function host.tick(): number return tick end
    function host.journal() return journal end
    function host.committed() return committed end
    function host.rollbacks(): number return rollbacks end
    function host.saved(key: string) return savedStore[key] end
    function host.activeJointCount(): number
        local n = 0
        for _, on in activeJoints do
            if on then n += 1 end
        end
        return n
    end
    function host.codexHas(key: string): boolean return codexSet[key] == true end
    function host.ruleCount(): number return #rules end
    function host.seedCitizenHotTable(name: string, rows: { CitizenHotRow })
        local tbl = getOrCreateCitizenHotTable(name)
        table.clear(tbl._rows)
        for _, r in rows do
            table.insert(tbl._rows, table.clone(r))
        end
    end
    function host.lwBatchStats(): (number, number) return lwBatchCmds, lwBatchOrders end

    return host
end

-- Create a Stage 24-domain host (including Stage.anim v5.3, Stage.jobs L5 SC11, Stage.profiler bit 19 + IS_DEV gating).
local function stageSignal<T>(name: string): StageSignal<T>
    local listeners: { (T) -> () } = {}
    return table.freeze({ kind = "StageSignal" :: "StageSignal", name = name, listeners = listeners })
end

type StageHostOpts = {
    isDev: boolean?,
    thermalTier: number?,
    hookAllocs: number?,
    localPlayer: Actor?,
    reducedFlashes: boolean?,
    activeTier: string?,
    hapticsSealed: boolean?, -- the clamp refuses the class of the released cue
}

function V5.createStageHost(opts: StageHostOpts?)
    local cfg: StageHostOpts = opts or {}
    local isDev = cfg.isDev == true
    local thermalTier = cfg.thermalTier or 0
    local hookAllocs = cfg.hookAllocs or 0
    local localPlayer = cfg.localPlayer
    local reducedFlashes = cfg.reducedFlashes == true
    local activeTier = cfg.activeTier or "DH"
    local hapticsSealed = cfg.hapticsSealed == true
    local nextDynMeshIdx = 1
    local nextDynTexIdx = 1
    local nextMatInstIdx = 1
    local activeDynMeshes: { [Handle64]: number } = {}
    local activeDynTexs: { [Handle64]: number } = {}
    local dynMeshBytes = 0
    local dynTexBytes = 0
    local dynMeshUploads = 0
    local customDispatches = 0
    local customFallbacks = 0

    local dynMeshSizes: { [Handle64]: { verts: number, indices: number } } = {}
    local dynTexSizes: { [Handle64]: { w: number, h: number, fmt: number } } = {}
    local TEX_FORMAT_BYTES = { [0] = 1, [1] = 4, [2] = 8 } -- r8_unorm, rgba8_unorm, rgba16_float

    -- The live handle of `live` that the packed Handle64 at `off` names, or nil.
    local function liveHandleAt(live: { [Handle64]: number }, buf: buffer, off: number): Handle64?
        for h in live do
            if h.idx == buffer.readu32(buf, off) and h.gen == buffer.readu32(buf, off + 4) then return h end
        end
        return nil
    end

    -- The largest of `count` indices of 2 or 4 bytes from index `first`; -1 for no index. Every index must name a vertex.
    local function largestIndex(idxBuf: buffer, first: number, count: number, bytes: number): number
        local largest = -1
        for i = first, first + count - 1 do
            largest = math.max(largest, if bytes == 4 then buffer.readu32(idxBuf, i * 4) else buffer.readu16(idxBuf, i * 2))
        end
        return largest
    end

    -- The CustomDispatchCmd32 of a compute dispatch (pass kind 0) or a custom pass (1 = surface, 2 = post). `words` is
    -- what the arguments say: the three group counts, or the mesh slot and two zeros. A word of the record is 0 or the
    -- same value. A target has a generation. Flag bits 0 (tier_checked) and 1 (fallback_ok) are the only ones, and
    -- bind_crc32 is 0: the bindings belong to the sealed kernel or pass.
    local function customRecordFault(bindBuf: buffer, paramBuf: buffer, compute: boolean, words: { number }): Fault?
        if buffer.len(bindBuf) < 32 then return "invalid_arg" end
        if bit32.btest(buffer.readu16(bindBuf, 26), 0xC000) then return "so6_denied" end
        local passKind, paramBytes = buffer.readu16(bindBuf, 24), buffer.readu32(bindBuf, 28)
        if (if compute then passKind ~= 0 else passKind ~= 1 and passKind ~= 2) or paramBytes > 256
            or paramBytes ~= buffer.len(paramBuf) or buffer.readu32(bindBuf, 20) ~= 0
            or bit32.btest(buffer.readu16(bindBuf, 26), 0x3FFC)
            or (buffer.readu32(bindBuf, 0) ~= 0 and buffer.readu32(bindBuf, 4) == 0) then
            return "invalid_arg"
        end
        for i, word in words do
            local field = buffer.readu32(bindBuf, 4 + i * 4)
            if field ~= 0 and field ~= word then return "invalid_arg" end
        end
        return nil
    end

    -- Check of one DynMeshUploadCmd32. Offsets and counts are in vertices and indices, not bytes. Also returns both counts.
    local function checkMeshUpload(cmdBuf: buffer, off: number, vtxBuf: buffer, idxBuf: buffer): (Fault?, number, number)
        local flags = buffer.readu16(cmdBuf, off + 24)
        if flags >= 0x8000 then return "so6_denied", 0, 0 end
        local mesh = liveHandleAt(activeDynMeshes, cmdBuf, off)
        if not mesh then return "stale_handle", 0, 0 end
        local vtxOff, vtxCount = buffer.readu32(cmdBuf, off + 8), buffer.readu32(cmdBuf, off + 12)
        local idxOff, idxCount = buffer.readu32(cmdBuf, off + 16), buffer.readu32(cmdBuf, off + 20)
        local idxBytes = if bit32.btest(flags, 1) then 4 else 2
        local size = dynMeshSizes[mesh]
        if bit32.btest(flags, 0x7FF0) or vtxCount > size.verts or idxCount > size.indices
            or vtxCount == 0 or (vtxOff + vtxCount) * 16 > buffer.len(vtxBuf) or (idxOff + idxCount) * idxBytes > buffer.len(idxBuf)
            or largestIndex(idxBuf, idxOff, idxCount, idxBytes) >= vtxCount then
            return "invalid_arg", 0, 0
        end
        return nil, vtxCount, idxCount
    end

    -- Check of one DynTexUploadCmd32: the rectangle lies in the texture and its rows lie in the pixel buffer.
    -- Also returns the number of texel bytes.
    local function checkTexUpload(cmdBuf: buffer, off: number, pxBuf: buffer): (Fault?, number)
        if buffer.readu16(cmdBuf, off + 26) >= 0x8000 then return "so6_denied", 0 end
        local tex = liveHandleAt(activeDynTexs, cmdBuf, off)
        if not tex then return "stale_handle", 0 end
        local size = dynTexSizes[tex]
        local x, y = buffer.readu16(cmdBuf, off + 8), buffer.readu16(cmdBuf, off + 10)
        local w, h = buffer.readu16(cmdBuf, off + 12), buffer.readu16(cmdBuf, off + 14)
        local format = buffer.readu16(cmdBuf, off + 24)
        local pxBytes = TEX_FORMAT_BYTES[format]
        -- The record's pixels are in the format of the texture: an upload does not convert.
        -- An upload writes level 0, and flag bits 2..14 are not defined.
        if buffer.readu32(cmdBuf, off + 28) ~= 0 or bit32.btest(buffer.readu16(cmdBuf, off + 26), 0x7FFC) then return "invalid_arg", 0 end
        if format ~= size.fmt or w == 0 or h == 0 or x + w > size.w or y + h > size.h then return "invalid_arg", 0 end
        local stride = buffer.readu32(cmdBuf, off + 20)
        if stride == 0 then stride = w * pxBytes end -- 0 = tight rows
        if stride < w * pxBytes or buffer.readu32(cmdBuf, off + 16) + stride * (h - 1) + w * pxBytes > buffer.len(pxBuf) then
            return "invalid_arg", 0
        end
        return nil, w * h * pxBytes
    end

    -- Contacts of one control. Only the batch of the running tick_receipts callback is valid.
    local liveReceipts: ReceiptBatch? = nil
    local function controlContactCount(batch: ReceiptBatch, ctrlIdx: number): number
        assert(liveReceipts ~= nil and rawequal(batch, liveReceipts), "expired or foreign receipt batch")
        local count = if batch.controls then batch.controls[ctrlIdx] elseif ctrlIdx == 1 then batch.count else nil
        return assert(count, "control_index out of range")
    end

    -- One CoreVertexMl16 position axis: 0..1 to u16, and 0 for a value that is not finite.
    local function unorm16(p: number): number
        if p ~= p or math.abs(p) == math.huge then return 0 end
        return math.floor(math.clamp(p, 0, 1) * 65535 + 0.5)
    end

    local binds: { { kind: string, key: string, spec: EventMap } } = {}
    local log: { { op: string, args: { unknown } } } = {}
    local zoneStack: { string } = {}
    local scopeStack: { number } = {}
    local counters: { [string]: number } = {}
    local counterIds: { [number]: number } = {}
    local locIds: { [string]: number } = {}
    local nextLocId = 100
    local nextStudioTxId = 1
    local openStudioTxs: { [Handle64]: boolean } = {}

    local function rec(op: string, args: { unknown })
        table.insert(log, { op = op, args = args })
    end

    -- The Stage events. Payload types are those of the generated v5_stage types; test_m7_luau_v5.py compares them.
    local tickReceipts = stageSignal("tick_receipts") :: StageSignal<StageTickReceipts>
    local frameUi = stageSignal("frame_ui") :: StageSignal<StageUiFrame>
    local frameRender = stageSignal("frame_render") :: StageSignal<StageFrameRenderView>
    local stageEvents = {
        tick_receipts = function(fn: (StageTickReceipts) -> ())
            table.insert(tickReceipts.listeners, function(ev: StageTickReceipts)
                liveReceipts = ev.batch
                fn(ev)
            end)
        end,
        frame_ui = function(fn: (StageUiFrame) -> ())
            table.insert(frameUi.listeners, fn)
        end,
        frame_render = function(fn: (StageFrameRenderView) -> ())
            table.insert(frameRender.listeners, fn)
        end,
        anim_notify = stageSignal("anim_notify") :: StageSignal<StageAnimNotify>,
        display_changed = stageSignal("display_changed") :: StageSignal<StageDisplayChangedView>,
        physics_contact_fx = stageSignal("physics_contact_fx") :: StageSignal<{ read contacts_buf: buffer, read count: number }>,
        cloth_response = stageSignal("cloth_response") :: StageSignal<{ read actor: Actor, read kind: string, read pin_id: number, read stress: Norm01 }>,
        living_world_receipts = stageSignal("living_world_receipts") :: StageSignal<{ read tick: Ticks, read citizen_deltas_buf: buffer, read market_deltas_buf: buffer, read polity_deltas_buf: buffer, read counts_packed: number }>,
        market_ticker = stageSignal("market_ticker") :: StageSignal<{ read tick: Ticks, read rows_buf: buffer, read count: number }>,
        polity_border_changed = stageSignal("polity_border_changed") :: StageSignal<{ read tick: Ticks, read district_id: DistrictId, read prev_polity: PolityId, read new_polity: PolityId }>,
        time_skip_progress = stageSignal("time_skip_progress") :: StageSignal<{ read cuts_done: number, read cuts_total: number, read current_year: SimYears, read current_day: SimDays, read done: boolean }>,
        ui_focus_changed = stageSignal("ui_focus_changed") :: StageSignal<{ read prev_widget_id: number, read widget_id: number, read by_gamepad: boolean }>,
        audio_beat_bar = stageSignal("audio_beat_bar") :: StageSignal<{ read bar: number, read beat: number, read bpm_mbpm: number, read cue_hash: number }>,
        locale_swapped = stageSignal("locale_swapped") :: StageSignal<{ read locale_hash: number, read direction: "ltr" | "rtl", read writing_mode: TextWritingMode, read slab_gen: number }>,
        a11y_prefs_changed = stageSignal("a11y_prefs_changed") :: StageSignal<{ read flags: BitMask64<A11yFlag>, read daltonize: DaltonizeMode, read ui_scale_pct: number, read reduce_motion: boolean }>,
        ime_composition = stageSignal("ime_composition") :: StageSignal<{ read active: boolean, read cursor_byte: number, read sel_len: number, read inset_bottom: Pixels }>,
        studio_selection_changed = stageSignal("studio_selection_changed") :: StageSignal<{ read count: number, read primary_lo: number, read primary_hi: number, read tx_epoch: number }>,
        studio_hot_reload = stageSignal("studio_hot_reload") :: StageSignal<{ read reload_epoch: number, read prep_us: number, read tier: number, read migrated: boolean }>,
        pack_delivery_progress = stageSignal("pack_delivery_progress") :: StageSignal<{ read pack_hash: number, read state: PackDeliveryState, read progress_bps: Bps }>,
        procgen_ready = stageSignal("procgen_ready") :: StageSignal<{ read session: WfcSessionHandle, read cell_count: number, read commit_tick: Ticks, read dirty_chunks: number }>,
        when = function<T>(sig: StageSignal<T>, fn: (T) -> ())
            table.insert(sig.listeners, fn)
        end,
    }

    -- L5 Stage.jobs visual-only parallel flock/VFX tables & StageCmd32 closed 8-op allowlist (dom=1).
    local stageTables: { [string]: FlockTableView } = {}
    local stageJobCmds: { { op: number, target_id: number, pos: Vec3, aux0: number, aux1: number } } = {}

    local function getOrCreateStageTable(name: string): FlockTableView
        local existing = stageTables[name]
        if existing then return existing end
        local tbl: FlockTableView = {
            dom = 1,
            name = name,
            _rows = {},
            _activeIdx = 0,
            len = function(self: FlockTableView): number
                return #self._rows
            end,
            at = function(self: FlockTableView, idx: number): FlockRow?
                if idx < 0 or idx >= #self._rows then return nil end
                return self._rows[idx + 1]
            end,
            lane = function(self: FlockTableView): FlockRow
                return self._rows[self._activeIdx + 1]
            end,
        }
        stageTables[name] = tbl
        return tbl
    end

    local Stage = table.freeze({
        IS_DEV = isDev,
        events = table.freeze(stageEvents),
        ui = table.freeze({
            UI_PATCH_STRIDE = 32,
            UI_SPRING_STRIDE = 32,
            UI_OP_RECT = 1,
            UI_OP_OPACITY = 2,
            UI_OP_SCALE = 3,
            UI_OP_ROT = 4,
            UI_OP_TEXT_ID = 5,
            UI_OP_COLOR = 6,
            UI_OP_VISIBLE = 7,
            UI_OP_ANCHOR_PILL = 8,
            bind_target = function(key: string, spec: EventMap)
                table.insert(binds, { kind = "ui.target", key = key, spec = spec })
            end,
            bind_panel = function(key: string, spec: EventMap)
                table.insert(binds, { kind = "ui.panel", key = key, spec = spec })
            end,
            bind_viewmodel = function(panel: string, schemaKey: string, binding: EventMap)
                table.insert(binds, { kind = "ui.viewmodel", key = panel .. ":" .. schemaKey, spec = binding })
            end,
            show_toast = function(key: string, text: string, dur: number)
                rec("ui.show_toast", { key, text, dur })
            end,
            show_toast_id = function(key: string, locId: number, dur: number, a0: number?, a1: number?)
                rec("ui.show_toast_id", { key, locId, dur, a0 or 0, a1 or 0 })
            end,
            show_caption_id = function(speakerLocId: number, textLocId: number, dur: number, a0: number?)
                rec("ui.show_caption_id", { speakerLocId, textLocId, dur, a0 or 0 })
            end,
            push_screen = function(key: string)
                rec("ui.push_screen", { key })
            end,
            focus_widget = function(widgetId: string): Fault?
                rec("ui.focus_widget", { widgetId })
                return nil
            end,
            set_layout_isolated = function(widgetId: number, isolated: boolean)
                rec("ui.set_layout_isolated", { widgetId, isolated })
            end,
            set_theme_lens = function(lens: string, blendS: number?)
                rec("ui.set_theme_lens", { lens, blendS or 0 })
            end,
            set_paper_white_nits = function(nits: number)
                rec("ui.set_paper_white_nits", { nits })
            end,
            set_diegetic_dissolve = function(hudGroup: string, weight: number, fadeS: number?)
                rec("ui.set_diegetic_dissolve", { hudGroup, weight, fadeS or 0 })
            end,
            set_conlang_fluency = function(scriptId: number, fluency: number)
                rec("ui.set_conlang_fluency", { scriptId, fluency })
            end,
            set_ime_rect = function(x: number, y: number, w: number, h: number)
                rec("ui.set_ime_rect", { x, y, w, h })
            end,
            pack_patch_cmd = function(buf: buffer, idx: number, widgetId: number, op: number, x: number, y: number, w: number, h: number, val0: number?, val1: number?, flags: number?)
                local off = idx * 32
                buffer.writeu32(buf, off + 0, widgetId)
                buffer.writeu16(buf, off + 4, op)
                buffer.writeu16(buf, off + 6, flags or 0)
                buffer.writei32(buf, off + 8, math.floor(x * 4))
                buffer.writei32(buf, off + 12, math.floor(y * 4))
                buffer.writei32(buf, off + 16, math.floor(w * 4))
                buffer.writei32(buf, off + 20, math.floor(h * 4))
                buffer.writef32(buf, off + 24, val0 or 0)
                buffer.writeu32(buf, off + 28, val1 or 0)
            end,
            submit_patch_batch = function(buf: buffer, count: number): Fault?
                local fault = batchFault(buf, count, 32, 1024)
                if fault then return fault end
                for i = 0, count - 1 do
                    local op = buffer.readu16(buf, i * 32 + 4)
                    if op >= 0x8000 then return "so6_denied" end
                    if op < 1 or op > 8 or buffer.readu16(buf, i * 32 + 6) ~= 0 or buffer.readu32(buf, i * 32) >= 128 then
                        return "invalid_arg"
                    end
                    -- val0 of opacity, scale and rotation is a finite f32. Op 5 has a LocId there.
                    if op >= 2 and op <= 4 and not finiteF32(buf, i * 32 + 24, 1) then return "invalid_arg" end
                end
                rec("ui.submit_patch_batch", { count })
                return nil
            end,
            pack_spring_cmd = function(buf: buffer, idx: number, widgetId: number, propId: number, target: number, vel: number, stiffness: number, damping: number, flags: number?)
                local off = idx * 32
                buffer.writeu32(buf, off + 0, widgetId)
                buffer.writeu16(buf, off + 4, propId)
                buffer.writeu16(buf, off + 6, flags or 0)
                buffer.writef32(buf, off + 8, target)
                buffer.writef32(buf, off + 12, vel)
                buffer.writef32(buf, off + 16, stiffness)
                buffer.writef32(buf, off + 20, damping)
                buffer.writef32(buf, off + 24, 1.0)
                buffer.writeu32(buf, off + 28, 0)
            end,
            submit_spring_batch = function(buf: buffer, count: number): Fault?
                local fault = batchFault(buf, count, 32, 1024)
                if fault then return fault end
                for i = 0, count - 1 do
                    local off = i * 32
                    local flags = buffer.readu16(buf, off + 6)
                    if flags >= 0x8000 then return "strobe_clamped" end
                    if buffer.readu32(buf, off) >= 128 or buffer.readu16(buf, off + 4) > 6 or bit32.btest(flags, 0x7FFC)
                        or not finiteF32(buf, off + 8, 5) or buffer.readf32(buf, off + 24) <= 0 then
                        return "invalid_arg"
                    end
                end
                rec("ui.submit_spring_batch", { count })
                return nil
            end,
            ime_state_fast = function(): (boolean, number, number, number, number)
                return false, 0, 0, 0, 0
            end,
            hud_layout_fast = function(_widgetId: number): (number, number, number, number, number, number)
                return 24, 32, 240, 48, 1.0, 1
            end,
            theme_metrics_fast = function(): (number, number, number, number)
                return 220, 7.0, 2, 1.0
            end,
        }),
        vfx = table.freeze({
            bind_receipt = function(key: string, spec: EventMap)
                table.insert(binds, { kind = "vfx.receipt", key = key, spec = spec })
            end,
            spawn_beam = function(fx: string, a: Vec3, b: Vec3, dur: number)
                rec("vfx.spawn_beam", { fx, a, b, dur })
            end,
        }),
        camera = table.freeze({
            add_trauma = function(amount: number)
                rec("camera.add_trauma", { amount })
            end,
            set_fov_kick = function(deg: number, dur: number)
                rec("camera.set_fov_kick", { deg, dur })
            end,
        }),
        audio = table.freeze({
            AUDIO_CMD_STRIDE = 32,
            AUDIO_RTPC_STRIDE = 16,
            AUD_OP_POST = 1,
            AUD_OP_STOP = 2,
            AUD_OP_POS_VEL = 3,
            AUD_OP_BUS_GAIN = 4,
            AUD_OP_STEM_GAIN = 5,
            AUD_OP_DUCK = 6,
            AUD_OP_PORTAL_OCCL = 7,
            AUD_OP_PATCH_PARAM = 8,
            AUD_OP_QUANT_CUE = 9,
            AUD_OP_FOLEY_TRIGGER = 10,
            post_event = function(key: string, pos: Vec3)
                rec("audio.post_event", { key, pos })
            end,
            music_cue = function(key: string, blend: number)
                rec("audio.music_cue", { key, blend })
            end,
            set_music_stem = function(stem: string, gain: number, fadeS: number)
                rec("audio.set_music_stem", { stem, gain, fadeS })
            end,
            pack_cmd = function(buf: buffer, idx: number, op: number, idOrBus: number, target: Handle64?, pos: Vec3?, param: number?, flags: number?)
                local off = idx * 32
                buffer.writeu16(buf, off + 0, op)
                buffer.writeu16(buf, off + 2, flags or 0)
                buffer.writeu32(buf, off + 4, idOrBus)
                buffer.writeu32(buf, off + 8, if target then target.idx else 0)
                buffer.writeu32(buf, off + 12, if target then target.gen else 0)
                buffer.writef32(buf, off + 16, if pos then pos.x else 0)
                buffer.writef32(buf, off + 20, if pos then pos.y else 0)
                buffer.writef32(buf, off + 24, if pos then pos.z else 0)
                buffer.writef32(buf, off + 28, param or 0)
            end,
            submit_batch = function(buf: buffer, count: number): Fault?
                local fault = batchFault(buf, count, 32, 1024)
                if fault then return fault end
                for i = 0, count - 1 do
                    local op = buffer.readu16(buf, i * 32)
                    -- The ops with a kernel; op 4 (BUS_GAIN) names one of 16 buses.
                    if not table.find({ 1, 2, 3, 4, 7, 10 }, op) or (op == 4 and buffer.readu32(buf, i * 32 + 4) >= 16)
                        or buffer.readu16(buf, i * 32 + 2) ~= 0 or not audioTargetOk(buf, i) or not finiteF32(buf, i * 32 + 16, 4) then
                        return "invalid_arg"
                    end
                end
                rec("audio.submit_batch", { count })
                return nil
            end,
            pack_rtpc = function(buf: buffer, idx: number, rtpcId: number, targetId: number, val: number, slewMs: number?)
                local off = idx * 16
                buffer.writeu32(buf, off + 0, rtpcId)
                buffer.writeu32(buf, off + 4, targetId)
                buffer.writef32(buf, off + 8, val)
                buffer.writeu16(buf, off + 12, slewMs or 0)
                buffer.writeu16(buf, off + 14, 0)
            end,
            submit_rtpc_batch = function(buf: buffer, count: number): Fault?
                local fault = batchFault(buf, count, 16, 1024)
                if fault then return fault end
                for i = 0, count - 1 do
                    if buffer.readu32(buf, i * 16) >= 64 or not finiteF32(buf, i * 16 + 8, 1) then return "invalid_arg" end
                end
                rec("audio.submit_rtpc_batch", { count })
                return nil
            end,
            beat_info_fast = function(): (number, number, number, number, number, number)
                return 128, 2, 4, 0.25, 42, 4800
            end,
            mixer_stats_fast = function(): (number, number, number, number, number)
                return 18, 64, 14, -18, 0
            end,
            post_event_handle = function(eventKey: string, pos: Vec3?): Handle64?
                rec("audio.post_event_handle", { eventKey, pos or V5.vec3(0, 0, 0) })
                return V5.makeHandle("AudioHandle", 1, 1)
            end,
            stop_voice = function(handle: Handle64, fadeS: number?)
                rec("audio.stop_voice", { handle, fadeS or 0 })
            end,
            quantize_cue = function(cueKey: string, grid: string, fadeS: number?): Fault?
                rec("audio.quantize_cue", { cueKey, grid, fadeS or 0 })
                return nil
            end,
            set_portal_occlusion = function(portal: Handle64, aperture: number, lpfHz: number)
                rec("audio.set_portal_occlusion", { portal, aperture, lpfHz })
            end,
            set_listener_hrtf = function(enabled: boolean)
                rec("audio.set_listener_hrtf", { enabled })
            end,
            set_drc_profile = function(profile: string)
                rec("audio.set_drc_profile", { profile })
            end,
            spawn_sound_patch = function(patchKey: string, pos: Vec3?): Handle64?
                rec("audio.spawn_sound_patch", { patchKey, pos or V5.vec3(0, 0, 0) })
                return V5.makeHandle("SoundPatchHandle", 1, 1)
            end,
            set_sound_patch_param = function(handle: Handle64, paramId: number, val: number): Fault?
                rec("audio.set_sound_patch_param", { handle, paramId, val })
                return nil
            end,
        }),
        input = table.freeze({
            play_local_haptic_curve = function(curveBuf: buffer): Fault?
                assert(buffer.len(curveBuf) > 0, "haptic curve buffer empty")
                if hapticsSealed then return "so6_denied" end
                rec("input.play_local_haptic_curve", { buffer.len(curveBuf) })
                return nil
            end,
            set_local_trigger_effect = function(side: string, mode: string, startPos: number, force: number): Fault?
                assert(mode == "off" or mode == "feedback" or mode == "weapon" or mode == "vibration", "invalid trigger effect mode: " .. mode)
                if hapticsSealed then return "so6_denied" end
                rec("input.set_local_trigger_effect", { side, mode, startPos, force })
                return nil
            end,
        }),
        a11y = table.freeze({
            A11Y_NODE_STRIDE = 32,
            SDH_CUE_STRIDE = 32,
            pack_node_cmd = function(buf: buffer, idx: number, nodeId: number, parentId: number, nameLocId: number, role: number, stateFlags: number, x: number, y: number, w: number, h: number, val: number?, actionMask: number?)
                local off = idx * 32
                buffer.writeu32(buf, off + 0, nodeId)
                buffer.writeu32(buf, off + 4, parentId)
                buffer.writeu32(buf, off + 8, nameLocId)
                buffer.writeu16(buf, off + 12, role)
                buffer.writeu16(buf, off + 14, stateFlags)
                buffer.writei16(buf, off + 16, math.floor(x * 4))
                buffer.writei16(buf, off + 18, math.floor(y * 4))
                buffer.writei16(buf, off + 20, math.floor(w * 4))
                buffer.writei16(buf, off + 22, math.floor(h * 4))
                buffer.writef32(buf, off + 24, val or 0)
                buffer.writeu32(buf, off + 28, actionMask or 0)
            end,
            submit_nodes_batch = function(buf: buffer, count: number): Fault?
                local fault = batchFault(buf, count, 32, 1024)
                if fault then return fault end
                for i = 0, count - 1 do
                    local off = i * 32
                    local stateFlags = buffer.readu16(buf, off + 14)
                    if stateFlags >= 0x8000 then return "so6_denied" end
                    -- 128 node ids and the 13 roles of A11yRole.
                    if buffer.readu32(buf, off) >= 128 or buffer.readu32(buf, off + 4) >= 128 or buffer.readu16(buf, off + 12) > 12
                        or bit32.btest(stateFlags, 0x7FC0) or not finiteF32(buf, off + 24, 1) then
                        return "invalid_arg"
                    end
                end
                rec("a11y.submit_nodes_batch", { count })
                return nil
            end,
            submit_sdh_batch = function(buf: buffer, count: number): Fault?
                local fault = batchFault(buf, count, 32, 1024)
                if fault then return fault end
                for i = 0, count - 1 do
                    if buffer.readu16(buf, i * 32 + 16) > 3 or not finiteF32(buf, i * 32 + 24, 1) or buffer.readf32(buf, i * 32 + 24) < 0 then
                        return "invalid_arg"
                    end
                end
                rec("a11y.submit_sdh_batch", { count })
                return nil
            end,
            announce_loc = function(locId: number, assertive: boolean, a0: number?): Fault?
                rec("a11y.announce_loc", { locId, assertive, a0 or 0 })
                return nil
            end,
            speak_menu = function(locId: number, priority: number?, interrupt: boolean?): Fault?
                rec("a11y.speak_menu", { locId, priority or 0, interrupt == true })
                return nil
            end,
            flush_tts = function()
                rec("a11y.flush_tts", {})
            end,
            prefs_fast = function(): (BitMask64, number, number, number, number, number)
                return V5.A11yFlag.mask(V5.A11yFlag.MENU_TTS, V5.A11yFlag.SDH_CAPTIONS), 100, 0.2, 0.1, 0.0, 0.25
            end,
            strobe_budget_fast = function(): (number, number, boolean, number)
                return 0, 3, reducedFlashes, 0
            end,
            set_daltonize = function(mode: string, severity: number)
                rec("a11y.set_daltonize", { mode, severity })
            end,
            set_comfort_sliders = function(shake: number, bob: number, blur: number, speedlines: number, reduceMotion: boolean)
                rec("a11y.set_comfort_sliders", { shake, bob, blur, speedlines, reduceMotion })
            end,
            remap_conflict_count = function(_context: string): number
                return 0
            end,
            apply_remap_preset = function(presetKey: string): Fault?
                rec("a11y.apply_remap_preset", { presetKey })
                return nil
            end,
        }),
        anim = table.freeze({
            play_combat_contact = function(target: Handle64, zone: string, impulse: number)
                rec("anim.play_combat_contact", { target, zone, impulse })
            end,
            set_motion_db = function(target: Handle64, dbKey: string)
                rec("anim.set_motion_db", { target, dbKey })
            end,
            set_chooser_tags = function(target: Handle64, mask: BitMask64)
                rec("anim.set_chooser_tags", { target, mask })
            end,
            set_trajectory_hint = function(target: Handle64, vel: Vec3, yawRad: number)
                rec("anim.set_trajectory_hint", { target, vel, yawRad })
            end,
            force_pose_search = function(target: Handle64, setMask: BitMask64?)
                rec("anim.force_pose_search", { target, setMask or false })
            end,
            set_warp_target = function(target: Handle64, warpName: string, pos: Vec3, yawRad: number?)
                rec("anim.set_warp_target", { target, warpName, pos, yawRad or 0 })
            end,
            play_montage = function(target: Handle64, montage: string, mOpts: EventMap?): Handle64
                rec("anim.play_montage", { target, montage, mOpts or {} })
                return V5.makeHandle("MontageHandle", 1, 1)
            end,
            crossfade_inertial = function(target: Handle64, stateKey: string, halfLifeS: number)
                rec("anim.crossfade_inertial", { target, stateKey, halfLifeS })
            end,
            set_ik_target = function(target: Handle64, effector: string, pos: Vec3, ikOpts: EventMap?)
                rec("anim.set_ik_target", { target, effector, pos, ikOpts or {} })
            end,
            set_foot_lock = function(target: Handle64, enabled: boolean)
                rec("anim.set_foot_lock", { target, enabled })
            end,
            set_facial_weights_buf = function(target: Handle64, buf: buffer, count: number)
                assert(rowCountOk(count, 64) and buffer.len(buf) >= count * 4, "facial weights buffer too small")
                rec("anim.set_facial_weights_buf", { target, count, buffer.readf32(buf, 0) })
            end,
            set_cadence = function(target: Handle64, mode: string, keepSmooth: boolean?)
                rec("anim.set_cadence", { target, mode, keepSmooth == true })
            end,
            trigger_smear = function(target: Handle64, limbMask: BitMask64, strength: number, durTicks: number)
                rec("anim.trigger_smear", { target, limbMask, strength, durTicks })
            end,
            set_physics_profile = function(target: Handle64, profile: string, bodyMask: BitMask64?, blendTicks: number?)
                rec("anim.set_physics_profile", { target, profile, bodyMask or false, blendTicks or 0 })
            end,
            ANIM_CMD_STRIDE = 32,
            pack_cmd = function(buf: buffer, idx: number, target: Handle64, op: number, param: number, v0: Vec3, aux: number?, blendTicks: number?)
                local off = idx * 32
                assert(off + 32 <= buffer.len(buf), "AnimCmd32 buffer overflow")
                buffer.writeu32(buf, off + 0, target.idx)
                buffer.writeu32(buf, off + 4, target.gen)
                buffer.writeu16(buf, off + 8, op)
                buffer.writeu16(buf, off + 10, param)
                buffer.writeu32(buf, off + 12, blendTicks or 0)
                buffer.writef32(buf, off + 16, v0.x)
                buffer.writef32(buf, off + 20, v0.y)
                buffer.writef32(buf, off + 24, v0.z)
                buffer.writef32(buf, off + 28, aux or 0)
            end,
            batch_submit = function(cmdBuf: buffer, count: number): Fault?
                if batchFault(cmdBuf, count, 32, 64) then return "invalid_arg" end
                for i = 0, count - 1 do
                    -- flags_blend_ticks@12 has the flags in the high half: only the seal has a bit. The ops are 1 (IK
                    -- target), 2 (parameter), 3 (layer weight) and 4 (rig parameter). vec3 and aux follow.
                    local op, flags = buffer.readu16(cmdBuf, i * 32 + 8), buffer.readu16(cmdBuf, i * 32 + 14)
                    if bit32.btest(flags, 0x4000) then return "so6_denied" end
                    if op < 1 or op > 4 or flags ~= 0 or buffer.readu32(cmdBuf, i * 32 + 4) == 0
                        or not finiteF32(cmdBuf, i * 32 + 16, 4) then
                        return "invalid_arg"
                    end
                end
                rec("anim.batch_submit", { count })
                return nil
            end,
            set_response_level = function(actor: Handle64, level: string)
                assert(level == "off" or level == "springs" or level == "bodies", "invalid response level: " .. level)
                rec("anim.set_response_level", { actor, level })
            end,
            scale_response_strength = function(actor: Handle64, region: string, scale: number, rampTicks: number)
                rec("anim.scale_response_strength", { actor, region, scale, rampTicks })
            end,
            set_cloth_pin_mask = function(actor: Handle64, pinMask: BitMask64, rampTicks: number?)
                assert(type(pinMask) == "table" and pinMask.kind == "BitMask64", "expected BitMask64 pinMask")
                rec("anim.set_cloth_pin_mask", { actor, V5.maskLo(pinMask), rampTicks or 0 })
            end,
            apply_soft_tissue_impulse = function(actor: Handle64, boneId: number, impulse: Vec3, radiusM: number)
                rec("anim.apply_soft_tissue_impulse", { actor, boneId, impulse, radiusM })
            end,
            spawn_fluid_strand = function(a: Handle64, anchorA: string, b: Handle64, anchorB: string, styleKey: string)
                rec("anim.spawn_fluid_strand", { a, anchorA, b, anchorB, styleKey })
            end,
            spawn_fluid_drip = function(actor: Handle64, anchor: string, styleKey: string, volumeMl: number)
                rec("anim.spawn_fluid_drip", { actor, anchor, styleKey, volumeMl })
            end,
        }),
        sim_read = table.freeze({
            WFC_CELL_STRIDE = 16,
            local_player = function(): Actor?
                return localPlayer
            end,
            physics_stats = function()
                return table.freeze({
                    active_bodies = 42,
                    sleeping_bodies = 128,
                    contact_count = 64,
                    island_count = 7,
                    tier1_bodies = 42,
                    tier2_bodies = 180,
                    static_bp_epoch = 3,
                })
            end,
            calendar_fast = function(): (number, number, number, number, number, number)
                return 3, 42, 10, 15, 1, 1200
            end,
            worldsim_stats_fast = function(): (number, number, number, number, number, number)
                return 256, 64, 32, 64, 16, 4
            end,
            market_ticker_buf = function(_district: DistrictId, outBuf: buffer, maxRows: number): number
                assert(buffer.len(outBuf) >= maxRows * 32, "MarketRow32 buffer too small")
                return math.min(maxRows, 4)
            end,
            polity_summary_buf = function(outBuf: buffer, maxRows: number): number
                assert(buffer.len(outBuf) >= maxRows * 48, "PolityState48 buffer too small")
                return math.min(maxRows, 2)
            end,
            citizen_card_fast = function(_citizen: CitizenId): (number, number, number, number, number)
                return 1, 2, 180, 9125, 655360
            end,
            coop_net_telemetry_fast = function(): (number, number, number, number, number, number)
                return 24, 3, 12, 100, 2, 128
            end,
            physics_stats_fast = function(): (number, number, number, number, number)
                return 42, 128, 64, 7, 3
            end,
            wfc_result_buf = function(_session: Handle64, outBuf: buffer, maxCells: number): number
                local n = math.min(maxCells, 16)
                assert(buffer.len(outBuf) >= n * 16, "WfcCellOut16 buffer too small")
                for i = 0, n - 1 do
                    local off = i * 16
                    buffer.writeu16(outBuf, off + 0, i % 4)
                    buffer.writeu16(outBuf, off + 2, 0)
                    buffer.writeu16(outBuf, off + 4, math.floor(i / 4))
                    buffer.writeu16(outBuf, off + 6, i % 4)
                    buffer.writeu8(outBuf, off + 8, i % 4)
                    buffer.writeu8(outBuf, off + 9, 1)
                    buffer.writeu16(outBuf, off + 10, 1)
                    buffer.writeu32(outBuf, off + 12, 4)
                end
                return n
            end,
        }),
        foley = table.freeze({
            -- Per-control summary. Single contacts come from contact_count_fast and contact_at_fast; no raw buffer is exposed.
            contacts = function(batch: ReceiptBatch, ctrlIdx: number?)
                local count = controlContactCount(batch, ctrlIdx or 1)
                return table.freeze({
                    count = count,
                    total_impulse_ns = count * 48.0,
                    max_speed_mps = if count > 0 then 6.0 else 0.0,
                    dominant_mat_id = if count > 0 then 1 else 0,
                    surface_flags = 0,
                })
            end,
            submit_batch = function(buf: buffer, count: number): Fault?
                local fault = batchFault(buf, count, 32, 1024)
                if fault then return fault end
                for i = 0, count - 1 do
                    -- Only AUD_OP_FOLEY_TRIGGER (10) records.
                    if buffer.readu16(buf, i * 32) ~= 10 or buffer.readu16(buf, i * 32 + 2) ~= 0 or not audioTargetOk(buf, i)
                        or not finiteF32(buf, i * 32 + 16, 4) then
                        return "invalid_arg"
                    end
                end
                rec("foley.submit_batch", { count })
                return nil
            end,
            contact_count_fast = function(batch: ReceiptBatch, ctrlIdx: number): number
                return controlContactCount(batch, ctrlIdx)
            end,
            contact_at_fast = function(batch: ReceiptBatch, ctrlIdx: number, ordinal: number): (string?, string?, string?, number)
                local count = controlContactCount(batch, ctrlIdx)
                assert(ordinal >= 1 and ordinal <= count, "contact ordinal out of range")
                return "steel", "stone", "sfx:foley/clash", 48.0
            end,
        }),
        material = table.freeze({
            set_wetness = function(target: Handle64, val: number)
                rec("material.set_wetness", { target, val })
            end,
            set_emissive = function(target: Handle64, slot: number, rgb: Vec3, intensity: number)
                rec("material.set_emissive", { target, slot, rgb, intensity })
            end,
            set_batch = function(buf: buffer, count: number): Fault?
                local fault = batchFault(buf, count, 16, 1024)
                if fault then return fault end
                rec("material.set_batch", { count })
                return nil
            end,
            create_instance = function(baseKey: string): Handle64
                local h = V5.makeHandle("MaterialInstHandle", nextMatInstIdx, 1)
                nextMatInstIdx += 1
                rec("material.create_instance", { baseKey })
                return h
            end,
            set_texture_override = function(inst: Handle64, slot: number, texHandle: Handle64): Fault?
                rec("material.set_texture_override", { inst, slot, texHandle })
                return nil
            end,
            clear_texture_override = function(inst: Handle64, slot: number): Fault?
                rec("material.clear_texture_override", { inst, slot })
                return nil
            end,
        }),
        render = table.freeze({
            DYN_TEX_UPLOAD_STRIDE = 32,
            CUSTOM_DISPATCH_STRIDE = 32,
            active_tier = function(): string
                return activeTier
            end,
            set_style_preset = function(key: string)
                rec("render.set_style_preset", { key })
            end,
            set_meshlet_lod_bias = function(sseErrorPx: number, lodBias: number?)
                rec("render.set_meshlet_lod_bias", { sseErrorPx, lodBias or 0 })
            end,
            capabilities = function()
                return table.freeze({
                    max_local_lights = 64,
                    max_decals = 128,
                    supports_kuwahara = true,
                    supports_volumetric_clouds = true,
                    supports_bokeh_dof = true,
                    supports_hdr10 = true,
                    supports_radiance_cascades = true,
                    supports_transmission = true,
                })
            end,
            set_workflow_defaults = function(wf: string)
                rec("render.set_workflow_defaults", { wf })
            end,
            set_gi_params = function(spec: EventMap)
                rec("render.set_gi_params", { spec })
            end,
            set_shadow_params = function(spec: EventMap)
                rec("render.set_shadow_params", { spec })
            end,
            pack_handle = function(buf: buffer, byteOff: number, handle: Handle64)
                buffer.writeu32(buf, byteOff, handle.idx)
                buffer.writeu32(buf, byteOff + 4, handle.gen)
            end,
            create_dynamic_texture = function(w: number, h: number, fmt: string): (Handle64?, Fault?)
                if w < 1 or h < 1 or not (fmt == "r8_unorm" or fmt == "rgba8_unorm" or fmt == "rgba16_float") then return nil, "invalid_arg" end
                local bpp = if fmt == "r8_unorm" then 1 elseif fmt == "rgba16_float" then 8 else 4
                local need = w * h * bpp
                local cap = if activeTier == "ML" then 1048576 elseif activeTier == "MH" then 4194304 elseif activeTier == "DL" then 8388608 else 16777216
                if dynTexBytes + need > cap then
                    return nil, "pool_exhausted"
                end
                local handle = V5.makeHandle("DynamicTexHandle", nextDynTexIdx, 1)
                nextDynTexIdx += 1
                activeDynTexs[handle] = need
                dynTexSizes[handle] = { w = w, h = h, fmt = if fmt == "r8_unorm" then 0 elseif fmt == "rgba16_float" then 2 else 1 }
                dynTexBytes += need
                rec("render.create_dynamic_texture", { w, h, fmt })
                return handle, nil
            end,
            upload_texture_rect = function(tex: Handle64, x: number, y: number, w: number, h: number, pxBuf: buffer): Fault?
                if not (isWhole(x) and isWhole(y) and isWhole(w) and isWhole(h)) or x < 0 or y < 0 or w < 1 or h < 1 then return "invalid_arg" end
                local size = dynTexSizes[tex]
                if not size then return "stale_handle" end
                if x + w > size.w or y + h > size.h
                    or w * h * TEX_FORMAT_BYTES[size.fmt] > buffer.len(pxBuf) then
                    return "invalid_arg"
                end
                rec("render.upload_texture_rect", { tex, x, y, w, h })
                return nil
            end,
            submit_texture_uploads_batch = function(cmdBuf: buffer, pxBuf: buffer, count: number): Fault?
                local fault = batchFault(cmdBuf, count, 32, 256)
                if fault then return fault end
                local totalBytes = 0
                for i = 0, count - 1 do
                    local err, texelBytes = checkTexUpload(cmdBuf, i * 32, pxBuf)
                    if err then return err end
                    totalBytes += texelBytes
                end
                rec("render.submit_texture_uploads_batch", { count, totalBytes })
                return nil
            end,
            generate_texture_mips = function(tex: Handle64): Fault?
                rec("render.generate_texture_mips", { tex })
                return nil
            end,
            release_dynamic_texture = function(tex: Handle64): Fault?
                local sz = activeDynTexs[tex]
                if not sz then return "stale_handle" end
                dynTexBytes = math.max(0, dynTexBytes - sz)
                activeDynTexs[tex] = nil
                dynTexSizes[tex] = nil
                rec("render.release_dynamic_texture", { tex })
                return nil
            end,
            dispatch_compute = function(kernelKey: string, gx: number, gy: number, gz: number, bindBuf: buffer, paramBuf: buffer): Fault?
                if not (isWhole(gx) and isWhole(gy) and isWhole(gz)) or math.min(gx, gy, gz) < 1 then return "invalid_arg" end
                if string.find(kernelKey, "@compute", 1, true) or string.find(kernelKey, "@workgroup_size", 1, true) then
                    return "so6_denied"
                end
                local fault = customRecordFault(bindBuf, paramBuf, true, { gx, gy, gz })
                if fault then return fault end
                if activeTier == "ML" or activeTier == "MH" then
                    customFallbacks += 1
                    return "tier_fallback_required"
                end
                -- Each axis is 1..65535, and a dispatch has at most 65536 groups.
                if math.max(gx, gy, gz) > 65535 or gx * gy * gz > 65536 then return "invalid_arg" end
                customDispatches += 1
                rec("render.dispatch_compute", { kernelKey, gx, gy, gz })
                return nil
            end,
            submit_custom_pass = function(passKey: string, meshHandle: Handle64, bindBuf: buffer, paramBuf: buffer): Fault?
                if string.find(passKey, "@fragment", 1, true) or string.find(passKey, "@vertex", 1, true) then
                    return "so6_denied"
                end
                local fault = customRecordFault(bindBuf, paramBuf, false, { meshHandle.idx, 0, 0 })
                if fault then return fault end
                if activeTier == "ML" or activeTier == "MH" then
                    customFallbacks += 1
                    return "tier_fallback_required"
                end
                if not activeDynMeshes[meshHandle] then return "stale_handle" end
                customDispatches += 1
                rec("render.submit_custom_pass", { passKey, meshHandle })
                return nil
            end,
            procgen_gpu_stats_fast = function(): (number, number, number, number, number, number)
                local slotCap = if activeTier == "DH" then 8 elseif activeTier == "DL" then 4 else 0
                return dynMeshBytes, dynTexBytes, math.min(customDispatches, slotCap), slotCap, customDispatches, customFallbacks
            end,
        }),
        light = table.freeze({
            set_sky_atmo = function(spec: EventMap)
                rec("light.set_sky_atmo", { spec })
            end,
            set_clouds = function(spec: EventMap)
                rec("light.set_clouds", { spec })
            end,
            set_fog = function(spec: EventMap)
                rec("light.set_fog", { spec })
            end,
            HERO_LIGHT_RIG_STRIDE = 16,
            set_hero_rig = function(target: Handle64, rig: HeroLightRigSpec): Fault?
                rec("light.set_hero_rig", { target, rig })
                return nil
            end,
            -- The harness keeps the direction, the intensity and the catchlight bits of HeroLightRig16, not its packed colors.
            pack_hero_rig = function(buf: buffer, idx: number, keyDir: Vec3, _keyColor: Vec3, keyIntensity: number, _rimColor: Vec3, _rimIntensity: number, catchlight: boolean, flags: number?)
                local off = idx * 16
                assert(isWhole(idx) and idx >= 0 and off + 16 <= buffer.len(buf), "HeroLightRig16 buffer overflow")
                assert((flags or 0) == 0, "flags is reserved and must be 0")
                buffer.writei8(buf, off, math.floor(math.clamp(keyDir.x, -1, 1) * 127))
                buffer.writei8(buf, off + 1, math.floor(math.clamp(keyDir.y, -1, 1) * 127))
                buffer.writei8(buf, off + 2, math.floor(math.clamp(keyDir.z, -1, 1) * 127))
                buffer.writef32(buf, off + 4, math.max(0, keyIntensity))
                buffer.writeu32(buf, off + 12, bit32.bor(0x80000000, if catchlight then bit32.lshift(102, 24) else 0))
            end,
            submit_hero_rigs_batch = function(actorsBuf: buffer, rigsBuf: buffer, count: number): Fault?
                local fault = batchFault(rigsBuf, count, 16, 64)
                if fault then return fault end
                if buffer.len(actorsBuf) < count * 8 then return "invalid_arg" end
                rec("light.submit_hero_rigs_batch", { count })
                return nil
            end,
        }),
        mesh = table.freeze({
            CORE_VERTEX_ML16_STRIDE = 16,
            DYN_MESH_UPLOAD_STRIDE = 32,
            submit_instances_buf = function(meshKey: string, instBuf: buffer, count: number): Fault?
                local fault = batchFault(instBuf, count, 48, 1024)
                if fault then return fault end
                rec("mesh.submit_instances_buf", { meshKey, count })
                return nil
            end,
            create_dynamic_mesh = function(maxVerts: number, maxIndices: number, materialKey: string?): (Handle64?, Fault?)
                local need = maxVerts * 16 + maxIndices * 2
                local cap = if activeTier == "ML" then 262144 elseif activeTier == "MH" then 524288 elseif activeTier == "DL" then 2097152 else 4194304
                if dynMeshBytes + need > cap then
                    return nil, "pool_exhausted"
                end
                local handle = V5.makeHandle("DynamicMeshHandle", nextDynMeshIdx, 1)
                nextDynMeshIdx += 1
                activeDynMeshes[handle] = need
                dynMeshSizes[handle] = { verts = maxVerts, indices = maxIndices }
                dynMeshBytes += need
                rec("mesh.create_dynamic_mesh", { maxVerts, maxIndices, materialKey or "" })
                return handle, nil
            end,
            upload_dynamic_mesh = function(handle: Handle64, vtxBuf: buffer, vtxCount: number, idxBuf: buffer, idxCount: number, bmin: Vec3, bmax: Vec3): Fault?
                if not activeDynMeshes[handle] then return "stale_handle" end
                for _, pair in { { bmin.x, bmax.x }, { bmin.y, bmax.y }, { bmin.z, bmax.z } } do
                    if math.abs(pair[1]) == math.huge or math.abs(pair[2]) == math.huge or not (pair[1] <= pair[2]) then
                        return "invalid_arg"
                    end
                end
                local size = dynMeshSizes[handle]
                if not isWhole(vtxCount) or not isWhole(idxCount) or vtxCount < 1 or idxCount < 0 or vtxCount > size.verts or idxCount > size.indices
                    or buffer.len(vtxBuf) < vtxCount * 16 or buffer.len(idxBuf) < idxCount * 2 then
                    return "invalid_arg"
                end
                local maxIndex = math.max(0, largestIndex(idxBuf, 0, idxCount, 2))
                if idxCount > 0 and maxIndex >= vtxCount then return "invalid_arg" end
                dynMeshUploads += 1
                -- Largest packed u16 position of each axis.
                local maxPos = { 0, 0, 0 }
                for i = 0, vtxCount - 1 do
                    for axis = 1, 3 do
                        maxPos[axis] = math.max(maxPos[axis], buffer.readu16(vtxBuf, i * 16 + (axis - 1) * 2))
                    end
                end
                rec("mesh.upload_dynamic_mesh", { handle, vtxCount, idxCount, maxIndex, maxPos[1], maxPos[2], maxPos[3] })
                return nil
            end,
            pack_vertex_ml16 = function(buf: buffer, idx: number, pos: Vec3, octNrm: number, uvU32: number, rgba32: number)
                local off = idx * 16
                assert(off + 16 <= buffer.len(buf), "CoreVertexMl16 buffer overflow")
                -- `pos` is 0..1 inside the bounds given to upload_dynamic_mesh.
                buffer.writeu16(buf, off + 0, unorm16(pos.x))
                buffer.writeu16(buf, off + 2, unorm16(pos.y))
                buffer.writeu16(buf, off + 4, unorm16(pos.z))
                buffer.writeu16(buf, off + 6, bit32.band(octNrm, 0xFFFF))
                buffer.writeu32(buf, off + 8, uvU32)
                buffer.writeu32(buf, off + 12, rgba32)
            end,
            extrude_spline_mesh = function(handle: Handle64, ptsBuf: buffer, count: number, radiusM: number, segments: number): Fault?
                if not activeDynMeshes[handle] then return "stale_handle" end
                if count < 2 or not isWhole(segments) or segments < 3 or segments > 32 or not (radiusM > 0 and radiusM < math.huge) then
                    return "invalid_arg"
                end
                local fault = batchFault(ptsBuf, count, 12, 1024)
                if fault then return fault end
                rec("mesh.extrude_spline_mesh", { handle, count, radiusM, segments })
                return nil
            end,
            release_dynamic_mesh = function(handle: Handle64): Fault?
                local sz = activeDynMeshes[handle]
                if not sz then return "stale_handle" end
                dynMeshBytes = math.max(0, dynMeshBytes - sz)
                activeDynMeshes[handle] = nil
                dynMeshSizes[handle] = nil
                rec("mesh.release_dynamic_mesh", { handle })
                return nil
            end,
            dynamic_mesh_stats_fast = function(): (number, number, number, number)
                local n = 0
                for _ in activeDynMeshes do n += 1 end
                local cap = if activeTier == "ML" then 262144 elseif activeTier == "MH" then 524288 elseif activeTier == "DL" then 2097152 else 4194304
                return n, dynMeshBytes, cap, dynMeshUploads
            end,
            submit_dynamic_uploads_batch = function(cmdBuf: buffer, vtxBuf: buffer, idxBuf: buffer, count: number): Fault?
                local fault = batchFault(cmdBuf, count, 32, 256)
                if fault then return fault end
                local totalVtx, totalIdx = 0, 0
                for i = 0, count - 1 do
                    local err, vtxCount, idxCount = checkMeshUpload(cmdBuf, i * 32, vtxBuf, idxBuf)
                    if err then return err end
                    totalVtx += vtxCount
                    totalIdx += idxCount
                end
                dynMeshUploads += count
                rec("mesh.submit_dynamic_uploads_batch", { count, totalVtx, totalIdx })
                return nil
            end,
        }),
        decal = table.freeze({
            spawn_batch = function(decalBuf: buffer, count: number): Fault?
                local fault = batchFault(decalBuf, count, 48, 256)
                if fault then return fault end
                rec("decal.spawn_batch", { count })
                return nil
            end,
        }),
        post = table.freeze({
            strobe_budget = function()
                return table.freeze({
                    flashes_in_last_sec = 0,
                    max_flashes_per_sec = 3,
                    reduced_flashes_active = reducedFlashes,
                    daltonize_mode = "off",
                })
            end,
            strobe_budget_fast = function(): (number, number, boolean, number)
                return 0, 3, reducedFlashes, 0
            end,
            set_tonemap = function(mode: string, contrast: number?, sat: number?)
                rec("post.set_tonemap", { mode, contrast or 1, sat or 1 })
            end,
            set_bloom = function(spec: EventMap)
                rec("post.set_bloom", { spec })
            end,
            set_upscaler = function(mode: string, scale: number, sharp: number?)
                rec("post.set_upscaler", { mode, scale, sharp or 0 })
            end,
            set_hdr_output = function(paperWhite: number, uiNits: number)
                rec("post.set_hdr_output", { paperWhite, uiNits })
            end,
            set_bokeh_dof = function(spec: EventMap)
                rec("post.set_bokeh_dof", { spec })
            end,
            trigger_impact_frame = function(kind: string, frames: number, darkRgb: Vec3?, lightRgb: Vec3?)
                rec("post.trigger_impact_frame", { kind, frames, darkRgb or V5.vec3(0, 0, 0), lightRgb or V5.vec3(1, 1, 1) })
            end,
        }),
        jobs = table.freeze({
            STAGE_CMD_STRIDE = 32,
            STG_MESH_INSTANCE = 1,
            STG_MESH_VIS_LOD = 2,
            STG_VFX_SPAWN_PARTICLE = 3,
            STG_VFX_PARAM_SET = 4,
            STG_DECAL_SPAWN = 5,
            STG_LIGHT_UPDATE = 6,
            STG_MAT_PARAM = 7,
            STG_DEBUG_PRIM = 8,
            table = getOrCreateStageTable,
            at = function(tbl: FlockTableView, row: number): FlockRow?
                return tbl:at(row)
            end,
            len = function(tbl: FlockTableView): number
                return tbl:len()
            end,
            define = function(name: string, opts: EventMap, fn: StageKernelFn): StageKernelHandle
                assert(name ~= "", "Stage.jobs.define requires non-empty name")
                checkJobOptions(opts)
                assert(type(opts.max_cmds_per_chunk_mc) == "number" and type(opts.max_cmds_per_chunk_da) == "number",
                    "SAP040: Stage.jobs.define requires max_cmds_per_chunk_mc and max_cmds_per_chunk_da")
                assert((opts.max_cmds_per_chunk_mc :: number) <= 64 and (opts.max_cmds_per_chunk_da :: number) <= 64,
                    "SAP040: a Stage job admits at most 64 commands for each chunk")
                return table.freeze({ kind = "KernelHandle64" :: "KernelHandle64", dom = 1, name = name, fn = fn })
            end,
            enqueue = function(kernel: StageKernelHandle, u: StageJobUniforms, tables: { [string]: FlockTableView }, outBuf: buffer?)
                assert(kernel.dom == 1, "SAP041: L5 Stage.jobs.enqueue requires dom==1 kernel")
                if outBuf then
                    assert(buffer.len(outBuf) >= 32, "StageCmd32 out_buf too small")
                end
                local maxChunks = u.max_chunks or 128
                local cmds: StageCmdEmitter = {
                    emit = function(_self: StageCmdEmitter, op: number, targetId: number, pos: Vec3, aux0: number?, aux1: number?, _flags: number?)
                        assert(op >= 1 and op <= 8, "SAP041: StageCmd32 opcode must be in closed 8-op allowlist 1..8")
                        if op == 6 then
                            assert(not reducedFlashes, "ST8/SAP042: STG_LIGHT_UPDATE forbidden when reduced_flashes_active")
                        end
                        table.insert(stageJobCmds, { op = op, target_id = targetId, pos = pos, aux0 = aux0 or 0, aux1 = aux1 or 0 })
                    end,
                }
                local total = 0
                for _, tbl in tables do
                    assert(tbl.dom == 1, "SAP041: L5 Stage.jobs.enqueue requires dom==1 table")
                    local limit = math.min(#tbl._rows, maxChunks * 64)
                    for i = 0, limit - 1 do
                        tbl._activeIdx = i
                        kernel.fn(tbl._rows[i + 1], u, cmds)
                        total += 1
                    end
                end
                rec("jobs.enqueue", { kernel.name, total, #stageJobCmds })
            end,
        }),
        loc = table.freeze({
            LOC_FORMAT_REQ_STRIDE = 32,
            format = function(key: string, params: EventMap): string
                return key .. ":" .. tostring(params.count or 0)
            end,
            format_args = function(key: string, a0: (string | number | boolean)?): string
                return key .. ":" .. tostring(a0 or 0)
            end,
            resolve_id = function(key: string): number
                local id = locIds[key]
                if not id then
                    id = nextLocId
                    nextLocId += 1
                    locIds[key] = id
                end
                return id
            end,
            format_id_buf = function(locId: number, outBuf: buffer, offset: number, cap: number): number
                assert(offset >= 0 and offset + cap <= buffer.len(outBuf), "loc outBuf bounds")
                buffer.writeu32(outBuf, offset, locId)
                return math.min(4, cap)
            end,
            format_batch_buf = function(reqsBuf: buffer, count: number, outTextBuf: buffer): number
                assert(rowCountOk(count, 1024) and buffer.len(reqsBuf) >= count * 32, "LocFormatReq32 buffer too small")
                assert(reqsBuf ~= outTextBuf, "format_batch_buf needs two buffers")
                local last = 0
                for i = 0, count - 1 do
                    local outOff = buffer.readu32(reqsBuf, i * 32 + 8)
                    assert(outOff >= last, "text range before the end of the last one")
                    last = outOff + buffer.readu16(reqsBuf, i * 32 + 6)
                    assert(last <= buffer.len(outTextBuf), "text range outside the buffer")
                end
                -- The text here is the locale id as 4 bytes, cut at out_cap_bytes.
                local id, written = buffer.create(4), 0
                for i = 0, count - 1 do
                    local bytes = math.min(4, buffer.readu16(reqsBuf, i * 32 + 6))
                    buffer.copy(id, 0, reqsBuf, i * 32, 4)
                    buffer.copy(outTextBuf, buffer.readu32(reqsBuf, i * 32 + 8), id, 0, bytes)
                    buffer.writeu32(reqsBuf, i * 32 + 28, bytes)
                    written += bytes
                end
                rec("loc.format_batch_buf", { count })
                return written
            end,
            active_chain_fast = function(): (number, number, number)
                return 1, 0, 1
            end,
            writing_mode = function(): string
                return "horizontal_tb"
            end,
            format_currency_q16_buf = function(amountQ16: number, _currencyKey: string, outBuf: buffer, offset: number, cap: number): number
                assert(offset >= 0 and offset + cap <= buffer.len(outBuf), "currency outBuf bounds")
                buffer.writei32(outBuf, offset, amountQ16)
                return math.min(4, cap)
            end,
            plural_category = function(val: number): string
                if val == 0 then return "zero" elseif val == 1 then return "one" else return "other" end
            end,
            swap_status_fast = function(): (boolean, number, number)
                return false, 1, 1
            end,
            request_locale_swap = function(bcp47: string): Fault?
                rec("loc.request_locale_swap", { bcp47 })
                return nil
            end,
        }),
        platform = table.freeze({
            thermal_tier = function(): number
                return thermalTier
            end,
            safe_area_insets_fast = function(): (number, number, number, number)
                return 16, 16, 24, 24
            end,
            display_metrics_fast = function(): (number, number, number, number, boolean, number)
                return 1920, 1080, 120, 220, true, 100
            end,
            delivery_pack_status = function(_packKey: string): (string, number)
                return "installed", 10000
            end,
            request_pack_download = function(packKey: string): Fault?
                rec("platform.request_pack_download", { packKey })
                return nil
            end,
        }),
        map = table.freeze({
            MAP_PIN_STRIDE = 32,
            world_to_screen = function(pos: Vec3): Vec3
                return V5.vec3(pos.x * 10 + 960, pos.z * 10 + 540, 0)
            end,
            set_territory_overlay = function(colorsBuf: buffer, districtCount: number)
                assert(rowCountOk(districtCount, 256) and buffer.len(colorsBuf) >= districtCount * 4, "territory colorsBuf too small")
                rec("map.set_territory_overlay", { districtCount })
            end,
            submit_pins_batch = function(pinsBuf: buffer, count: number): Fault?
                local fault = mapPinsFault(pinsBuf, count)
                if fault then return fault end
                rec("map.submit_pins_batch", { count })
                return nil
            end,
        }),
        debug = table.freeze({
            DEBUG_TRACE_STRIDE = 32,
            draw_capsule = function(pos: Vec3, r: number, h: number, color: string)
                assert(isDev, "SAP007: Stage.debug forbidden outside IS_DEV")
                rec("debug.draw_capsule", { pos, r, h, color })
            end,
            draw_nav_path = function(pts: { Vec3 }, color: string)
                assert(isDev, "SAP007: Stage.debug forbidden outside IS_DEV")
                rec("debug.draw_nav_path", { #pts, color })
            end,
            draw_text = function(screenPos: Vec3, text: string)
                assert(isDev, "SAP007: Stage.debug forbidden outside IS_DEV")
                rec("debug.draw_text", { screenPos, text })
            end,
            draw_text_id = function(screenPos: Vec3, fmtId: number, a0: number?, a1: number?)
                assert(isDev, "SAP007: Stage.debug forbidden outside IS_DEV")
                rec("debug.draw_text_id", { screenPos, fmtId, a0 or 0, a1 or 0 })
            end,
            set_physics_overlay = function(flags: BitMask64)
                assert(isDev, "SAP007/SAP028: Stage.debug.set_physics_overlay forbidden outside IS_DEV")
                assert(type(flags) == "table" and flags.kind == "BitMask64", "expected BitMask64<PhysicsDebugFlag>")
                rec("debug.set_physics_overlay", { V5.maskLo(flags), V5.maskHi(flags) })
            end,
            draw_physics_body = function(entity: Handle64, color: number?)
                assert(isDev, "SAP007/SAP028: Stage.debug.draw_physics_body forbidden outside IS_DEV")
                rec("debug.draw_physics_body", { entity, color or 0xFFFFFFFF })
            end,
            draw_polyline_buf = function(ptsBuf: buffer, count: number, color: number?)
                assert(isDev, "SAP007: Stage.debug.draw_polyline_buf forbidden outside IS_DEV")
                assert(rowCountOk(count, 1024) and buffer.len(ptsBuf) >= count * 12, "draw_polyline_buf requires 12 B f32x3 stride")
                rec("debug.draw_polyline_buf", { count, color or 0xFFFFFFFF })
            end,
            set_living_world_overlay = function(flags: BitMask64)
                assert(isDev, "SAP007/SAP048: Stage.debug.set_living_world_overlay forbidden outside IS_DEV")
                assert(type(flags) == "table" and flags.kind == "BitMask64", "expected BitMask64<LivingDebugFlag>")
                rec("debug.set_living_world_overlay", { V5.maskLo(flags), V5.maskHi(flags) })
            end,
            draw_living_batch = function(cmdBuf: buffer, count: number): Fault?
                assert(isDev, "SAP007/SAP048: Stage.debug.draw_living_batch forbidden outside IS_DEV")
                local fault = mapPinsFault(cmdBuf, count)
                if fault then return fault end
                rec("debug.draw_living_batch", { count })
                return nil
            end,
            pack_trace_cmd = function(buf: buffer, idx: number, op: number, idOrFmt: number, pos: Vec3, a0: number?, a1: number?, color: number?)
                assert(isDev, "SAP007: Stage.debug forbidden outside IS_DEV")
                local off = idx * 32
                buffer.writeu16(buf, off + 0, op)
                buffer.writeu16(buf, off + 2, 0)
                buffer.writeu32(buf, off + 4, idOrFmt)
                buffer.writef32(buf, off + 8, pos.x)
                buffer.writef32(buf, off + 12, pos.y)
                buffer.writef32(buf, off + 16, pos.z)
                buffer.writef32(buf, off + 20, a0 or 0)
                buffer.writef32(buf, off + 24, a1 or 0)
                buffer.writeu32(buf, off + 28, color or 0xFFFFFFFF)
            end,
            submit_trace_batch = function(buf: buffer, count: number): Fault?
                assert(isDev, "SAP007: Stage.debug forbidden outside IS_DEV")
                local fault = batchFault(buf, count, 32, 1024)
                if fault then return fault end
                rec("debug.submit_trace_batch", { count })
                return nil
            end,
            causal_trace_buf = function(subject: Handle64, maxHops: number, outBuf: buffer): number
                assert(isDev, "SAP007/SAP055: Stage.debug.causal_trace_buf forbidden outside IS_DEV")
                assert(buffer.len(outBuf) >= 32, "causal outBuf too small")
                rec("debug.causal_trace_buf", { subject, maxHops })
                return math.min(maxHops, 3)
            end,
            causal_mark_event = function(tagId: number, subject: Handle64, valI32: number)
                assert(isDev, "SAP007/SAP055: Stage.debug.causal_mark_event forbidden outside IS_DEV")
                rec("debug.causal_mark_event", { tagId, subject, valI32 })
            end,
            digest_diff_fast = function(_lo: number, _hi: number): (boolean, number, number, number)
                assert(isDev, "SAP007/SAP055: Stage.debug.digest_diff_fast forbidden outside IS_DEV")
                return false, 0, 0x1234, 0x1234
            end,
            flight_crumb_id = function(crumbId: number, a0: number?, a1: number?)
                assert(isDev, "SAP007/SAP055: Stage.debug.flight_crumb_id forbidden outside IS_DEV")
                rec("debug.flight_crumb_id", { crumbId, a0 or 0, a1 or 0 })
            end,
            request_srepro_capture = function(reasonTag: string): Fault?
                assert(isDev, "SAP007/SAP055: Stage.debug.request_srepro_capture forbidden outside IS_DEV")
                rec("debug.request_srepro_capture", { reasonTag })
                return nil
            end,
            mcp_emit_event = function(topicId: number, code: number, _payloadBuf: buffer?, len: number?)
                assert(isDev, "SAP007/SAP055: Stage.debug.mcp_emit_event forbidden outside IS_DEV")
                rec("debug.mcp_emit_event", { topicId, code, len or 0 })
            end,
            mcp_query_ccs_buf = function(domainMask: number, outBuf: buffer, maxBytes: number): number
                assert(isDev, "SAP007/SAP055: Stage.debug.mcp_query_ccs_buf forbidden outside IS_DEV")
                assert(maxBytes <= buffer.len(outBuf), "CCS buffer too small")
                rec("debug.mcp_query_ccs_buf", { domainMask, maxBytes })
                return math.min(maxBytes, 128)
            end,
            mcp_speculative_diff = function(patchBuf: buffer, patchCount: number, ticks: number, outDiffBuf: buffer): (number, Fault?)
                assert(isDev, "SAP007/SAP055: Stage.debug.mcp_speculative_diff forbidden outside IS_DEV")
                if buffer.len(outDiffBuf) < 64 or batchFault(patchBuf, patchCount, 32, 1024) or ticks < 1 or ticks > 600 then
                    return 0, "invalid_arg"
                end
                buffer.fill(outDiffBuf, 0, 0, 64) -- SpeculativeDiffReceipt64 of a run with no difference
                buffer.writeu32(outDiffBuf, 60, 1) -- rollback_clean
                rec("debug.mcp_speculative_diff", { patchCount, ticks })
                return 64, nil
            end,
        }),
        studio = table.freeze({
            STUDIO_PATCH_STRIDE = 32,
            begin_tx = function(labelKey: string): Handle64?
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                local tx = V5.makeHandle("StudioTxHandle", nextStudioTxId, 1)
                nextStudioTxId += 1
                openStudioTxs[tx] = true
                rec("studio.begin_tx", { labelKey })
                return tx
            end,
            commit_tx = function(tx: Handle64): Fault?
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                if not openStudioTxs[tx] then return "stale_handle" end
                openStudioTxs[tx] = nil
                rec("studio.commit_tx", { tx })
                return nil
            end,
            abort_tx = function(tx: Handle64)
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                openStudioTxs[tx] = nil
                rec("studio.abort_tx", { tx })
            end,
            pack_field_patch = function(buf: buffer, idx: number, nodeLo: number, nodeHi: number, fieldHash: number, patchOp: number, v0: number, v1: number?, v2: number?, v3: number?)
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                local off = idx * 32
                buffer.writeu32(buf, off + 0, nodeLo)
                buffer.writeu32(buf, off + 4, nodeHi)
                buffer.writeu32(buf, off + 8, fieldHash)
                buffer.writeu16(buf, off + 12, patchOp)
                buffer.writeu16(buf, off + 14, 0)
                buffer.writef32(buf, off + 16, v0)
                buffer.writef32(buf, off + 20, v1 or 0)
                buffer.writef32(buf, off + 24, v2 or 0)
                buffer.writef32(buf, off + 28, v3 or 0)
            end,
            submit_field_patch_batch = function(tx: Handle64, buf: buffer, count: number): Fault?
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                if not openStudioTxs[tx] then return "stale_handle" end
                local fault = batchFault(buf, count, 32, 1024)
                if fault then return fault end
                rec("studio.submit_field_patch_batch", { count })
                return nil
            end,
            selection_buf = function(outIdsBuf: buffer, maxCount: number): number
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                assert(buffer.len(outIdsBuf) >= maxCount * 8, "selection_buf too small")
                if maxCount >= 1 then
                    buffer.writeu32(outIdsBuf, 0, 101)
                    buffer.writeu32(outIdsBuf, 4, 0)
                    return 1
                end
                return 0
            end,
            ofpa_cell_lock_fast = function(_cx: number, _cz: number): (boolean, number, number)
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                return true, 1, 7
            end,
            pie_state_fast = function(): (boolean, boolean, number)
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                return true, false, 42
            end,
            hot_reload_stats_fast = function(): (number, number, number, number)
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                return 3, 180, 1, 1
            end,
            set_lookdev_mode = function(mode: string, evOffset: number?)
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                rec("studio.set_lookdev_mode", { mode, evOffset or 0 })
            end,
            set_studio_overlay = function(flags: BitMask64)
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                assert(type(flags) == "table" and flags.kind == "BitMask64", "expected BitMask64<StudioOverlayFlag>")
                rec("studio.set_studio_overlay", { V5.maskLo(flags), V5.maskHi(flags) })
            end,
            trigger_gpu_capture = function(labelKey: string): Fault?
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                rec("studio.trigger_gpu_capture", { labelKey })
                return nil
            end,
            mcp_invoke_tool = function(toolKey: string, _argsBuf: buffer, len: number, outBuf: buffer): (number, Fault?)
                assert(isDev, "SAP007/SAP055: Stage.studio forbidden outside IS_DEV")
                assert(buffer.len(outBuf) >= 16, "mcp outBuf too small")
                rec("studio.mcp_invoke_tool", { toolKey, len })
                return 32, nil
            end,
        }),
        profiler = table.freeze({
            begin_zone = function(name: string)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                table.insert(zoneStack, name)
                rec("profiler.begin_zone", { name })
            end,
            end_zone = function(name: string)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                local top = table.remove(zoneStack)
                assert(top == name, "unbalanced profiler zone")
                rec("profiler.end_zone", { name })
            end,
            scope_begin = function(scopeId: number)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                table.insert(scopeStack, scopeId)
            end,
            scope_end = function(scopeId: number)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                local top = table.remove(scopeStack)
                assert(top == scopeId, "unbalanced profiler scope_id")
            end,
            counter = function(name: string, val: number)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                counters[name] = val
            end,
            counter_id = function(id: number, val: number)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                counterIds[id] = val
            end,
            vm_stats = function()
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                return table.freeze({ live_bytes = 14336, hook_allocs = hookAllocs })
            end,
            vm_stats_fast = function(): (number, number, number, number)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                return 14336, hookAllocs, 180, 65536
            end,
            frame_budget_fast = function(): (number, number, number, number)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                return 420, 1500, 96, 12
            end,
            render_graph_stats_fast = function(): (number, number, number, number, number)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                return 3800, 14, 16777216, 8388608, 42
            end,
            job_fuel_stats_fast = function(): (number, number, number, number)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                return 4, 24, 1200, 0
            end,
            audio_ui_stats_fast = function(): (number, number, number, number)
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                return 14, 38, 18, 12
            end,
            worldsim_stats_fast = function(): (number, number, number, number, number)
                assert(isDev, "SAP007/SAP048: Stage.profiler.worldsim_stats_fast forbidden outside IS_DEV")
                return 256, 3200, 32, 224, 18
            end,
            assert_zero_allocs = function()
                assert(isDev, "SAP007: Stage.profiler forbidden outside IS_DEV")
                assert(hookAllocs == 0, "Stage.profiler.assert_zero_allocs detected hook allocations")
            end,
        }),
    })

    return {
        Stage = Stage,
        KernelMath = V5.makeKernelMath(),
        PhysicsDebugFlag = V5.PhysicsDebugFlag,
        LivingDebugFlag = V5.LivingDebugFlag,
        A11yFlag = V5.A11yFlag,
        StudioOverlayFlag = V5.StudioOverlayFlag,
        MaterialParam = V5.MaterialParam,
        BitMask = V5.BitMask,
        binds = binds,
        log = log,
        counters = counters,
        counterIds = counterIds,
        setThermalTier = function(t: number) thermalTier = t end,
        setActiveTier = function(t: string) activeTier = t end,
        setHookAllocs = function(n: number) hookAllocs = n end,
        setReducedFlashes = function(v: boolean) reducedFlashes = v end,
        seedFlockTable = function(name: string, rows: { FlockRow })
            local tbl = getOrCreateStageTable(name)
            table.clear(tbl._rows)
            for _, r in rows do
                table.insert(tbl._rows, table.clone(r))
            end
        end,
        stageJobCmds = function() return stageJobCmds end,
        -- The three events that scripts register by a direct call.
        tickReceipts = tickReceipts,
        frameUi = frameUi,
        frameRender = frameRender,
        emit = function<T>(sig: StageSignal<T>, ev: T)
            for _, fn in sig.listeners do
                fn(ev)
            end
            liveReceipts = nil
            assert(#zoneStack == 0, "leaked profiler zone")
            assert(#scopeStack == 0, "leaked profiler scope")
        end,
        listenerCount = function<T>(sig: StageSignal<T>): number
            return #sig.listeners
        end,
    }
end

-- Create Cook host (Define.action + Define.experience_dials Seal #4 + Define.event + Ref.actor + Stage.define.ui).
function V5.createCookHost()
    local actions: { EventMap } = {}
    local quests: { EventMap } = {}
    local bosses: { EventMap } = {}
    local dials: { EventMap } = {}
    local customEvents: { { key: string, spec: EventMap } } = {}
    local uis: { { key: string, spec: EventMap } } = {}
    local refs: { string } = {}
    local lwDefs: { [string]: { EventMap } } = {
        societies = {}, deontic_rules = {}, routines = {}, commodities = {},
        markets = {}, treaty_templates = {}, biomes = {}, species = {},
        field_channels = {}, worldforge_presets = {}, emergent_quests = {},
    }
    local p5Defs: { [string]: { EventMap } } = {
        ui_themes = {}, motion_graphs = {}, audio_buses = {}, mix_snapshots = {},
        music_graphs = {}, sound_patches = {}, a11y_presets = {}, studio_panels = {},
        liveops_schedules = {}, save_schemas = {}, coop_policies = {},
    }
    local pgDefs: { [string]: { EventMap } } = {
        terrain_graphs = {}, erosion_passes = {}, scatter_rules = {},
        wfc_rulesets = {}, grammar_rules = {}, material_graphs = {},
        vfx_graphs = {}, custom_shaders = {}, compute_kernels = {},
    }

    local function recPgKeyed(bucket: string, key: string, spec: EventMap)
        assert(key ~= "" and type(spec) == "table", "invalid v5.7 procgen cook " .. bucket)
        local def: EventMap = { key = key, spec = spec }
        table.insert(pgDefs[bucket], def)
    end

    local function recLwDef(bucket: string, spec: EventMap)
        assert(type(spec.key) == "string" and (spec.key :: string) ~= "", "invalid v5.5 Define." .. bucket)
        table.insert(lwDefs[bucket], spec)
    end

    local function recP5Keyed(bucket: string, key: string, spec: EventMap)
        assert(key ~= "" and type(spec) == "table", "invalid v5.6 Stage.define." .. bucket)
        local def: EventMap = { key = key, spec = spec }
        table.insert(p5Defs[bucket], def)
    end

    local function recP5Spec(bucket: string, spec: EventMap)
        assert(type(spec.key) == "string" and (spec.key :: string) ~= "", "invalid v5.6 Define." .. bucket)
        table.insert(p5Defs[bucket], spec)
    end

    local Define = table.freeze({
        action = function(keyOrSpec: string | EventMap, actionSpec: EventMap?)
            local spec: EventMap
            if type(keyOrSpec) == "string" then
                spec = table.clone(assert(actionSpec, "invalid Define.action"))
                spec.key = keyOrSpec
            else
                spec = keyOrSpec
            end
            local context, route, op = spec.context, spec.route, spec.op
            assert(type(spec.key) == "string" and context and route and op, "invalid Define.action")
            local inputMap: EventMap = { key = spec.key, context = context, route = route }
            local stageBind: EventMap = { key = spec.key, op = op }
            local action: EventMap = {
                key = spec.key,
                input_map = table.freeze(inputMap),
                stage_bind = table.freeze(stageBind),
                sim_signal = spec.sim_signal,
                on_press_flag = spec.on_press_flag,
            }
            table.insert(actions, table.freeze(action))
        end,
        quest = function(spec: EventMap)
            assert(type(spec.key) == "string" and type(spec.objectives) == "table", "invalid Define.quest")
            table.insert(quests, spec)
        end,
        boss = function(spec: EventMap)
            assert(type(spec.key) == "string" and type(spec.actor) == "table" and (spec.actor :: EventMap).kind == "ActorRef", "invalid Define.boss")
            table.insert(bosses, spec)
        end,
        experience_dials = function(spec: EventMap)
            assert(spec.intimacy_presentation == "fade_to_black", "SO6 Seal #4 requires intimacy_presentation = 'fade_to_black'")
            table.insert(dials, spec)
        end,
        event = function(key: string, spec: EventMap)
            assert(key ~= "" and type(spec.fields) == "table", "invalid Define.event")
            table.insert(customEvents, { key = key, spec = spec })
        end,
        society = function(spec: EventMap) recLwDef("societies", spec) end,
        deontic_rule = function(spec: EventMap) recLwDef("deontic_rules", spec) end,
        routine = function(spec: EventMap) recLwDef("routines", spec) end,
        commodity = function(spec: EventMap) recLwDef("commodities", spec) end,
        market = function(spec: EventMap) recLwDef("markets", spec) end,
        treaty_template = function(spec: EventMap) recLwDef("treaty_templates", spec) end,
        biome = function(spec: EventMap) recLwDef("biomes", spec) end,
        species = function(spec: EventMap) recLwDef("species", spec) end,
        field_channel = function(spec: EventMap) recLwDef("field_channels", spec) end,
        worldforge_preset = function(spec: EventMap) recLwDef("worldforge_presets", spec) end,
        emergent_quest = function(spec: EventMap) recLwDef("emergent_quests", spec) end,
        liveops_schedule = function(spec: EventMap) recP5Spec("liveops_schedules", spec) end,
        save_schema = function(spec: EventMap) recP5Spec("save_schemas", spec) end,
        coop_policy = function(spec: EventMap) recP5Spec("coop_policies", spec) end,
        terrain_graph = function(key: string, spec: EventMap) recPgKeyed("terrain_graphs", key, spec) end,
        erosion_pass = function(key: string, spec: EventMap) recPgKeyed("erosion_passes", key, spec) end,
        scatter_rule = function(key: string, spec: EventMap) recPgKeyed("scatter_rules", key, spec) end,
        wfc_ruleset = function(key: string, spec: EventMap) recPgKeyed("wfc_rulesets", key, spec) end,
        grammar_rule = function(key: string, spec: EventMap) recPgKeyed("grammar_rules", key, spec) end,
    })

    local Ref = table.freeze({
        actor = function(id: string)
            assert(string.find(id, ":", 1, true) ~= nil, "Ref.actor expects namespaced key 'pack:name'")
            table.insert(refs, id)
            return table.freeze({ kind = "ActorRef", id = id })
        end,
    })

    local Stage = table.freeze({
        define = table.freeze({
            ui = function(key: string, spec: EventMap)
                assert(key ~= "" and spec.anchor and spec.theme_token, "invalid Stage.define.ui")
                table.insert(uis, { key = key, spec = spec })
            end,
            ui_theme = function(key: string, spec: EventMap) recP5Keyed("ui_themes", key, spec) end,
            motion_graph = function(key: string, spec: EventMap) recP5Keyed("motion_graphs", key, spec) end,
            audio_bus = function(key: string, spec: EventMap) recP5Keyed("audio_buses", key, spec) end,
            mix_snapshot = function(key: string, spec: EventMap) recP5Keyed("mix_snapshots", key, spec) end,
            music_graph = function(key: string, spec: EventMap) recP5Keyed("music_graphs", key, spec) end,
            sound_patch = function(key: string, spec: EventMap) recP5Keyed("sound_patches", key, spec) end,
            a11y_preset = function(key: string, spec: EventMap) recP5Keyed("a11y_presets", key, spec) end,
            studio_panel = function(key: string, spec: EventMap) recP5Keyed("studio_panels", key, spec) end,
            material_graph = function(key: string, spec: EventMap) recPgKeyed("material_graphs", key, spec) end,
            vfx_graph = function(key: string, spec: EventMap) recPgKeyed("vfx_graphs", key, spec) end,
            custom_shader = function(key: string, spec: EventMap) recPgKeyed("custom_shaders", key, spec) end,
            compute_kernel = function(key: string, spec: EventMap) recPgKeyed("compute_kernels", key, spec) end,
        }),
    })

    return {
        Define = Define,
        Ref = Ref,
        Stage = Stage,
        KernelMath = V5.makeKernelMath(),
        actions = actions,
        quests = quests,
        bosses = bosses,
        dials = dials,
        customEvents = customEvents,
        uis = uis,
        refs = refs,
        lwDefs = lwDefs,
        p5Defs = p5Defs,
        pgDefs = pgDefs,
    }
end

-- Harness self-test (runs cleanly both standalone and before suites).
do
    -- 1. Verify single-value BitMask64<T> preserves BOTH lo and hi across multi-arg calls!
    local function acceptMaskAndOpt(mask: BitMask64, extra: string): (number, number, string)
        return V5.maskLo(mask), V5.maskHi(mask), extra
    end
    local lo, hi, tag = acceptMaskAndOpt(V5.makeMask64(0xCAFEBABE, 0x0000BEEF), "preserved")
    assert(lo == 0xCAFEBABE and hi == 0x0000BEEF and tag == "preserved", "BitMask64 must never truncate in multi-arg call")

    -- 2. Verify Events.<Domain>.<sig> == Events.<sig> identity.
    local evs = V5.makeEvents()
    assert(rawequal(evs.Combat.phase, evs.phase), "Events.Combat.phase identity")
    assert(rawequal(evs.Mounts.tame_complete, evs.tame_complete), "Events.Mounts.tame_complete identity")
    assert(rawequal(evs.Coop.action_pressed, evs.action_pressed), "Events.Coop.action_pressed identity")

    -- 3. Verify QueryBuffer64/BatchView SoA buffer layout & 64-bit mask round-trip.
    local actors: { NearActor } = {}
    for i = 1, 40 do
        table.insert(actors, {
            actor = V5.makeHandle("Actor", i, 1),
            pos = V5.vec3(i, 0, i * 2),
            hp = 100 - i,
            dist_sq = i * i,
        })
    end
    local qb = V5.makeQueryBuffer(actors)
    assert(qb:count() == 40 and qb:hp_at(1) == 99 and qb:pos_at(40).z == 80)
    assert(buffer.readi32(qb.hp_buf, 0) == 99 and qb:actor_at(99) == nil)
    local m64 = qb:to_mask64()
    assert(V5.maskLo(m64) == 0xFFFFFFFF and V5.maskHi(m64) == 0x000000FF and V5.maskPopcount(m64) == 40)

    -- 4. Verify World.flag (bool) rejects numeric writes while World.counter handles i32.
    local sim = V5.createSimHost()
    assert(sim.env.World.flag("unset") == false)
    assert(sim.env.World.counter("unset") == 0)
    local badFlag = pcall(function()
        sim.env.World.set_flag("bad", 1)
    end)
    assert(not badFlag, "v5 World.set_flag must reject non-boolean")
    assert(sim.env.World.add_counter("kills", 3) == nil and sim.env.World.counter("kills") == 3)

    -- 5. Verify v5.3 CollisionLayer BitMask64, 32 B RayReq32/RayHit32 pack/unpack, and f64 platform pose.
    local mask = V5.CollisionLayer.mask(V5.CollisionLayer.WORLD_STATIC, V5.CollisionLayer.GRAPPLE_ANCHOR)
    assert(V5.maskLo(mask) == bit32.bor(1, bit32.lshift(1, 13)) and V5.maskHi(mask) == 0)
    local reqBuf = buffer.create(32)
    local hitBuf = buffer.create(32)
    sim.env.Physics.pack_ray(reqBuf, 0, V5.vec3(0, 2, 0), V5.vec3(0, -1, 0), 10.0, mask)
    assert(sim.env.Physics.raycast_batch(reqBuf, hitBuf, 1) == 1)
    local okHit, hitEnt, hitDist, hitNrm, hitMat = sim.env.Physics.unpack_ray_hit(hitBuf, 0)
    assert(okHit and hitEnt ~= nil and hitDist == 2.5 and hitNrm.y == 1.0 and hitMat == 1)
    local plat = V5.makeHandle("MovingPlatform", 77, 1)
    sim.setPlatformPose(plat, 49500.123456, 12.5, -48200.654321)
    local px, py, pz = sim.env.Vehicles.platform_pose_dvec3(plat)
    assert(px == 49500.123456 and py == 12.5 and pz == -48200.654321, "platform_pose_dvec3 must preserve f64 precision")
end

-- <suite>
