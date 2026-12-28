--!strict
-- D35 B2. Table identities stand in for recipient-scoped host tokens.
type Actor = {read kind: "Actor"}
type Stream = {read kind: "Stream"}
type Field = {read caster: Actor, read origin: vector, read reaction: "arcane_overload"}
type Filter = {reaction: "arcane_overload"}
type Handler = (Field) -> ()
type Predicate = (Field) -> boolean
type Atomic = {read run: (Atomic, Handler) -> ()}
type Filtered = {read atomic: (Filtered) -> Atomic, read run: (Filtered, Handler) -> ()}
type Builder = {
    read where: (Builder, Predicate) -> Filtered,
    read atomic: (Builder) -> Atomic,
    read run: (Builder, Handler) -> (),
}
type Hit = {read actor: Actor}
type Actors = {
    read filter_hostile: (Actors, Actor) -> Actors,
    read filter_alive: (Actors) -> Actors,
    read each: (Actors, (Hit) -> ()) -> (),
}
type Fault = "stale_handle" | "cmd_ring_full"
type Board = {charges: number}

local function install(
    Save: {read state: ("rift_surge", Board) -> Board},
    Rng: {read fork: ("rift_surge_arc") -> Stream, read int: (Stream, number, number) -> number},
    Events: {read field_reaction: "field_reaction"},
    Rule: {read when: ("field_reaction", Filter?) -> Builder},
    Query: {read actors_near: (vector, number, {max_hits: number}) -> Actors},
    Combat: {read damage: (Actor, number, "arcane") -> Fault?},
    Fields: {read apply_gauge: (Actor, "arcane", number) -> Fault?}
)
    -- <author>
end

local function actor(): Actor
    return table.freeze({kind = "Actor" :: "Actor"})
end
local caster = actor()
local origin = vector.create(40, 10, 2)
-- Public keys are unique in this fixture. A hidden relation has no projection.
type Row = {
    read actor: Actor, read key: number, read pos: vector,
    read visible: boolean, read hostile: boolean?, read alive: boolean,
}
local function row(key: number, offset: number, visible: boolean, hostile: boolean?, alive: boolean): Row
    return table.freeze({actor = actor(), key = key, pos = origin + vector.create(offset, 0, 0),
        visible = visible, hostile = hostile, alive = alive})
end
-- Deliberately unsorted, including a reverse-key tie across the eighth place.
local rows: {Row} = {
    row(1, 0, false, true, true), row(2, 0, true, nil, true),
    row(3, 0, true, false, true), row(4, 0, true, true, false),
    row(5, 13, true, true, true), row(10, 9, true, true, true),
    row(7, 5, true, true, true), row(8, -3, true, true, true),
    row(9, 7, true, true, true), row(6, -9, true, true, true),
    row(11, 6, true, true, true), row(12, 4, true, true, true),
    row(13, 1, true, true, true), row(14, -2, true, true, true),
}
table.freeze(rows)
local ordered = {13, 14, 8, 12, 7, 11, 9, 10} -- Source indices in expected delivery order.
local HIT_LIMIT, STEP_RECORDS = 8, 32
local GROUP_RECORDS = 2 * HIT_LIMIT
local active = false
local queries = 0
local function near(center: vector, radius: number, options: {max_hits: number}): Actors
    assert(active and radius == 12)
    assert(options.max_hits == HIT_LIMIT, "surge hit limit changed")
    queries += 1
    local hostile, alive = false, false
    local function distance2(item: Row): number
        local delta = item.pos - center
        return vector.dot(delta, delta)
    end
    return {
        filter_hostile = function(self: Actors, who: Actor): Actors
            assert(who == caster)
            hostile = true
            return self
        end,
        filter_alive = function(self: Actors): Actors
            alive = true
            return self
        end,
        each = function(_self: Actors, visit: (Hit) -> ())
            local matches: {Row} = {}
            for _, item in rows do
                if item.visible and (not hostile or item.hostile == true)
                    and (not alive or item.alive) and distance2(item) <= radius * radius then
                    table.insert(matches, item)
                end
            end
            table.sort(matches, function(a: Row, b: Row)
                local x, y = distance2(a), distance2(b)
                return if x == y then a.key < b.key else x < y
            end)
            for i = 1, math.min(#matches, HIT_LIMIT) do
                visit(table.freeze({actor = matches[i].actor}))
            end
        end,
    }
end

-- An actor can be visible while its relationship to the caster is unknown.
-- A query that never asks for that relationship must not observe its absence.
do
    active = true
    local function check(selected: Actors, expected: {number})
        local count = 0
        selected:each(function(hit)
            count += 1
            assert(count <= #expected and hit.actor == rows[expected[count]].actor,
                "query projection, filter or order changed")
        end)
        assert(count == #expected, "missing visible actor")
    end
    local function query(): Actors
        return near(origin, 12, {max_hits = 8})
    end
    check(query(), {2, 3, 4, 13, 14, 8, 12, 7})
    check(query():filter_alive(), {2, 3, 13, 14, 8, 12, 7, 11})
    check(query():filter_hostile(caster), {4, 13, 14, 8, 12, 7, 11, 9})
    check(query():filter_alive():filter_hostile(caster), ordered)
    check(query():filter_hostile(caster):filter_alive(), ordered)
    active, queries = false, 0
end

-- Reference host only. Keep 64-bit keys and products out of a single double.
local U32 = 2^32
local function multiply(a: number, b: number): (number, number)
    local a0, a1 = bit32.band(a, 0xffff), bit32.rshift(a, 16)
    local b0, b1 = bit32.band(b, 0xffff), bit32.rshift(b, 16)
    local low = a0 * b0
    local middle = a0 * b1 + a1 * b0 + bit32.rshift(low, 16)
    -- The middle sum can need 33 bits. Do not narrow before taking its carry.
    return a1 * b1 + math.floor(middle / 65536), bit32.lshift(middle, 16) + bit32.band(low, 0xffff)
end

local function philox(x: number, y: number, z: number, w: number, k0: number, k1: number): {number}
    for _ = 1, 10 do
        local hi0, lo0 = multiply(0xd2511f53, x)
        local hi1, lo1 = multiply(0xcd9e8d57, z)
        x, y, z, w = bit32.bxor(hi1, y, k0), lo1, bit32.bxor(hi0, w, k1), lo0
        k0, k1 = (k0 + 0x9e3779b9) % U32, (k1 + 0xbb67ae85) % U32
    end
    return {x, y, z, w}
end

-- One bound (scope, stream) for one gameplay step. Refill by absolute cursor
-- so rewinding across a block after an abort also restores the correct lanes.
local stepLo, stepHi, streamId = 0x243f6a88, 0x85a308d3, 0x13198a2e
local seedLo, seedHi = 0xa4093822, 0x299f31d0
local cachedBlock = -1
local lanes: {number} = {}
local function philoxWord(position: number): number
    assert(position >= 0 and position < 4 * U32 and position % 1 == 0, "invalid stream cursor")
    local block = math.floor(position / 4)
    if cachedBlock ~= block then
        lanes = philox(stepLo, stepHi, streamId, block, seedLo, seedHi)
        cachedBlock = block
    end
    return lanes[position % 4 + 1]
end

-- Scripted faults and Philox share the sampler and transaction accounting.
local stream: Stream = table.freeze({kind = "Stream" :: "Stream"})
local words = {0, 6, 12, 4, 10, 2, 1, 7, 0xffffffff, 13, 3, 0, 5, 2, 8, 4, 6}
local wordAt = function(position: number): number
    return assert(words[position + 1])
end
local maxAttempts = 2
local cursor, work, quota = 0, 0, 48
local function take(): number
    assert(work < quota, "word quota exceeded")
    local value = wordAt(cursor)
    cursor += 1
    work += 1
    return value
end
local function unit(): number
    return take() * 2^-32
end
local function sample(n: number): number
    local limit = U32 - U32 % n
    for _ = 1, maxAttempts do
        local word = take()
        if word < limit then return word % n end
    end
    error("draw_exhausted", 0)
end
local function inclusive(lo: number, hi: number): number
    assert(lo % 1 == 0 and hi % 1 == 0 and lo >= -2^31 and lo <= hi and hi < 2^31)
    return lo + sample(hi - lo + 1)
end
local function chance(numerator: number, denominator: number): boolean
    assert(denominator % 1 == 0 and denominator >= 1 and denominator <= U32)
    assert(numerator % 1 == 0 and numerator >= 0 and numerator <= denominator)
    return sample(denominator) < numerator
end
local function weighted(weights: {number}): number
    assert(table.isfrozen(weights) and #weights <= 5) -- Fixture bound on dense input arrays.
    for key in weights do
        assert(key % 1 == 0 and key >= 1 and key <= #weights)
    end
    local total = 0
    for i = 1, #weights do
        local weight = weights[i]
        assert(weight >= 0 and weight % 1 == 0 and weight <= U32 - total)
        total += weight
    end
    assert(total > 0)
    local target, cumulative = sample(total), 0
    for i = 1, #weights do
        cumulative += weights[i]
        if cumulative > target then return i end
    end
    error("invalid cumulative weight")
end
local drawsLeft = 0
local function draw(token: Stream, lo: number, hi: number): number
    assert(active, "surge RNG outside action")
    assert(token == stream and lo == 0 and hi == 6)
    assert(drawsLeft > 0, "surge exceeded reserved draws")
    drawsLeft -= 1
    return inclusive(lo, hi)
end

local installing, declared = true, false
local handler: Handler? = nil
local predicate: Predicate? = nil
local function when(name: "field_reaction", filter: Filter?): Builder
    assert(installing and name == "field_reaction")
    -- The catalogue allows an unfiltered subscription. B2 tests this one route.
    assert(filter and filter.reaction == "arcane_overload", "B2 surge fixture requires the arcane_overload filter")
    local function atomic(matches: Predicate?): Atomic
        return {
            run = function(_self: Atomic, fn: Handler)
                assert(installing and handler == nil)
                predicate, handler = matches, fn
            end,
        }
    end
    local function requiresAtomic(_self: Builder | Filtered, _fn: Handler): ()
        error("surge requires atomic scope")
    end
    return {
        atomic = function(_self: Builder) return atomic(nil) end,
        run = requiresAtomic,
        where = function(_self: Builder, matches: Predicate): Filtered
            return {
                atomic = function(_filtered: Filtered) return atomic(matches) end,
                run = requiresAtomic,
            }
        end,
    }
end

type Operation = "damage" | "gauge"
type Command = {actor: Actor, op: Operation, amount: number}
local journal: {Command} = {}
local reservedEnd = 0
local attempts = 0
local stale: Actor? = nil
local rejectGauge: Actor? = nil
-- The fixture emulates the inserted atomic checks by aborting on preflight.
local function stage(who: Actor, op: Operation, amount: number): Fault?
    assert(active, "surge command outside action")
    assert(#journal < reservedEnd, "surge exceeded reserved commands")
    attempts += 1
    if who == stale then error("stale_handle", 0) end
    if who == rejectGauge and op == "gauge" then error("cmd_ring_full", 0) end
    table.insert(journal, {actor = who, op = op, amount = amount})
    return nil
end
local board: Board = {charges = 0}
install({
    state = function(name: "rift_surge", defaults: Board): Board
        assert(installing and not declared, "declare rift_surge once during installation")
        assert(name == "rift_surge" and defaults.charges == 0)
        for field in defaults do assert(field == "charges") end
        declared = true
        -- Keep raw fields off the guest object so even a transient write
        -- during installation or a predicate is caught at the write site.
        local proxy = newproxy(true)
        local mt = getmetatable(proxy)
        mt.__metatable = "rift_surge"
        mt.__index = function(_, key: string): number
            assert(not installing, "rift_surge read during installation")
            assert(key == "charges")
            return board.charges
        end
        mt.__newindex = function(_, key: string, value: number)
            assert(active, "rift_surge write outside action")
            assert(key == "charges" and type(value) == "number" and math.abs(value) < math.huge, "invalid surge write")
            board.charges = if value == 0 then 0 else value
        end
        return (proxy :: unknown) :: Board
    end,
}, {
    fork = function(tag: "rift_surge_arc"): Stream
        assert(installing, "bind surge stream during installation")
        assert(tag == "rift_surge_arc")
        return stream
    end,
    int = draw,
}, {field_reaction = "field_reaction"}, {when = when}, {actors_near = near}, {
    damage = function(who: Actor, amount: number, kind: "arcane"): Fault?
        assert(kind == "arcane")
        return stage(who, "damage", amount)
    end,
}, {
    apply_gauge = function(who: Actor, kind: "arcane", amount: number): Fault?
        assert(kind == "arcane")
        return stage(who, "gauge", amount)
    end,
})
installing = false
assert(declared, "missing rift_surge declaration at installation")

local function deliver(center: vector, reaction: string): string
    if caster == stale or reaction ~= "arcane_overload" then return "ignored" end
    local ev: Field = table.freeze({origin = center, caster = caster, reaction = "arcane_overload" :: "arcane_overload"})
    local base, charges, position = #journal, board.charges, cursor
    local test = predicate
    if test then
        local matched = test(ev)
        assert(board.charges == charges, "surge predicate wrote state")
        if not matched then return "ignored" end
    end
    -- Quota wins if both budgets are short. Reserve the whole group even
    -- for an empty query. Only actual words and committed records stay spent.
    if quota - work < HIT_LIMIT * maxAttempts then return "quota_exhausted" end
    if STEP_RECORDS - base < GROUP_RECORDS then return "cmd_ring_full" end
    reservedEnd, drawsLeft = base + GROUP_RECORDS, HIT_LIMIT
    active = true
    local ok, failure = pcall(assert(handler), ev)
    active = false
    reservedEnd, drawsLeft = 0, 0
    if not ok then
        while #journal > base do table.remove(journal) end
        board.charges, cursor = charges, position
        if failure ~= "cmd_ring_full" and failure ~= "stale_handle" and failure ~= "draw_exhausted" then
            error(failure, 0)
        end
        return tostring(failure)
    end
    return "committed"
end

local function checkBatch(base: number, damage: {number})
    assert(#journal >= base + 16, "surge omitted a command")
    for i, index in ordered do
        local first, second = journal[base + 2 * i - 1], journal[base + 2 * i]
        assert(first.actor == rows[index].actor, "surge selected the wrong target or order")
        assert(first.op == "damage" and first.amount == damage[i], "surge damage changed")
        assert(second.actor == first.actor and second.op == "gauge" and second.amount == 128, "surge gauge changed")
    end
end
local reaction = "arcane_overload"
assert(deliver(origin, "other") == "ignored")
stale = caster
assert(deliver(origin, reaction) == "ignored" and queries == 0)
stale = nil
assert(deliver(vector.zero, reaction) == "committed" and queries == 1)
assert(#journal == 0 and attempts == 0 and cursor == 0 and work == 0 and board.charges == 0)

assert(deliver(origin, reaction) == "committed")
local function checkFirst()
    checkBatch(0, {18, 24, 23, 22, 21, 20, 19, 18})
    assert(#journal == 16 and board.charges == 8 and cursor == 8, "surge changed the committed group")
end
checkFirst()
assert(attempts == 16 and work == 8)
-- Stale target at row three. No gauge or later command may run.
stale = rows[8].actor
assert(deliver(origin, reaction) == "stale_handle")
assert(attempts == 21 and work == 12)
checkFirst()
stale = nil
-- The sixteenth command fails after seven complete pairs and one damage.
rejectGauge = rows[10].actor
assert(deliver(origin, reaction) == "cmd_ring_full")
assert(attempts == 37 and work == 21)
checkFirst()
rejectGauge = nil
assert(deliver(origin, reaction) == "committed")
assert(attempts == 53 and work == 30)
-- There are still 18 words left, but both committed groups fill the step.
assert(deliver(origin, reaction) == "cmd_ring_full")
assert(queries == 5 and attempts == 53 and work == 30)
assert(#journal == 32 and board.charges == 16 and cursor == 17)
checkBatch(0, {18, 24, 23, 22, 21, 20, 19, 18})
checkBatch(16, {24, 21, 18, 23, 20, 19, 22, 24})

-- Next step. Exhaust the second draw after staging one complete pair.
table.clear(journal)
cursor, work, attempts, queries = 0, 0, 0, 0
words = {0, 0xffffffff, 0xffffffff}
assert(deliver(origin, reaction) == "draw_exhausted")
assert(queries == 1 and attempts == 2 and work == 3)
assert(#journal == 0 and board.charges == 16 and cursor == 0)

-- Force interval endpoints, exact rejection threshold and cumulative ties.
cursor, work = 0, 0
local min, max = -2^31, 2^31 - 1
words = {0, 0xffffffff, 0, 0xffffffff, 0x80000001, 0x80000000, 0, 0x80000000, 0xffffffff,
    0, 0xffffffff, 0xfffffffe, 0xffffffff, 0xffffffff, 8, 0}
assert(unit() == 0 and unit() == 1 - 1 / U32)
assert(inclusive(min, max) == min and inclusive(min, max) == max)
assert(inclusive(min, 0) == 0 and work == 6)
local weights = table.freeze({0, 2^31, 0, 2^31, 0})
assert(weighted(weights) == 2)
assert(weighted(weights) == 4)
assert(weighted(weights) == 4)
assert(not chance(0, 1) and cursor == 10)
assert(chance(U32, U32) and cursor == 11)
assert(chance(U32 - 1, U32))
assert(not chance(U32 - 1, U32))
assert(chance(2, 7) and cursor == 15) -- Reject 0xffffffff, then 8 mod 7 = 1.
-- Leave a readable sentinel so missing input checks cannot pass on source exhaustion.
assert(not pcall(chance, 0, 0) and not pcall(chance, 1, U32 + 1))
assert(not pcall(chance, 3, 2) and not pcall(chance, 0.5, 1))
assert(not pcall(inclusive, min - 1, max) and not pcall(inclusive, min, max + 1))
assert(not pcall(inclusive, 1, 0) and not pcall(inclusive, 0.5, 1))
assert(not pcall(weighted, table.freeze({0, 0})) and not pcall(weighted, table.freeze({U32, 1})))
assert(not pcall(weighted, table.freeze({-1, 2})) and not pcall(weighted, table.freeze({0.5, 0.5})))
assert(not pcall(weighted, {1, 2}) and not pcall(weighted, table.freeze({[1] = 1, [3] = 2})))
assert(cursor == 15 and work == 15)

-- Random123 tests/kat_vectors, philox4x32 10. Zero is a primitive input only.
local function checkWords(actual: {number}, expected: {number})
    for i = 1, 4 do assert(actual[i] == expected[i], "Philox lane mismatch") end
end
local f = 0xffffffff
checkWords(philox(0, 0, 0, 0, 0, 0), {0x6627e8d5, 0xe169c58d, 0xbc57ac4c, 0x9b00dbd8})
checkWords(philox(f, f, f, f, f, f), {0x408f276d, 0x41c83b0e, 0xa20bc7c6, 0x6d5451fd})
local function checkBlock(block: number, expected: {number})
    for lane = 0, 3 do assert(philoxWord(4 * block + lane) == expected[lane + 1], "stream lane mismatch") end
end
checkBlock(0x03707344, {0xd16cfe09, 0x94fdcceb, 0x5001e420, 0x24126ea1})
-- Additional stream values computed independently with full-width integer products.
checkBlock(0, {0xae120e9d, 0xa08a4cab, 0xd28ec6a2, 0x42d73c1f})
checkBlock(1, {0x701c97f7, 0x34f5e4b8, 0xcd8e583f, 0xb066b088})
checkBlock(f, {0x94f40ea5, 0x13dd3c50, 0xb7511a23, 0x2c6e6ede})
assert(not pcall(philoxWord, 4 * U32))

-- At n = 2^31 + 1 the first three words reject. Exhaust two attempts,
-- then check a two-word success for each sampler from lane 2 in isolation.
wordAt = philoxWord
cursor, work = 0, 0
local ok, failure = pcall(inclusive, min, 0)
assert(not ok and tostring(failure) == "draw_exhausted" and cursor == 2 and work == 2)
assert(inclusive(min, 0) == min + 0x42d73c1f and cursor == 4 and work == 4)
cursor = 2
assert(weighted(table.freeze({0x42d73c1f, 0, 0x80000001 - 0x42d73c1f})) == 3 and cursor == 4 and work == 6)
assert(unit() == 0x701c97f7 / U32 and cursor == 5 and work == 7)

-- Fresh B2 run through the registered author handler. The rejected group
-- spends eight words even though retry starts back at block 2.
table.clear(journal)
board.charges, queries, attempts = 0, 0, 0
cursor, work, quota = 0, 0, 32
assert(deliver(origin, reaction) == "committed")
local firstDamage = {21, 19, 24, 22, 22, 18, 19, 20}
checkBatch(0, firstDamage)
assert(cursor == 8 and work == 8 and board.charges == 8)
rejectGauge = rows[10].actor
assert(deliver(origin, reaction) == "cmd_ring_full")
assert(#journal == 16 and attempts == 32 and cursor == 8 and work == 16 and board.charges == 8)
rejectGauge = nil
assert(deliver(origin, reaction) == "committed")
assert(deliver(origin, reaction) == "quota_exhausted")
assert(queries == 3 and attempts == 48 and #journal == 32 and board.charges == 16)
assert(cursor == 16 and work == 24)
checkBatch(0, firstDamage)
checkBatch(16, {24, 18, 21, 22, 21, 20, 20, 23})
print("pilot surge", board.charges)
