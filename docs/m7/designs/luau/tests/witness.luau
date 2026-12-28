--!strict
-- Public evidence only. The host owns identities, slot generations and grants.
type FactId = {read kind: "FactId"}
type CitizenId = {read kind: "CitizenId"}
type Learned = {read citizen: CitizenId, read fact: FactId}
type Callback = (Learned) -> ()
type Rule = {read run: (Rule, Callback) -> ()}
type SaveApi = {read state: <T>("witness", T) -> T}
type RuleApi = {read when: ("fact_learned") -> Rule}
type EventsApi = {read fact_learned: "fact_learned"}
type SocialApi = {read knows_fact: (CitizenId, FactId) -> boolean?}
type WorldApi = {read set_flag: ("shared_witness", boolean) -> "cmd_ring_full"?}

local function install(Save: SaveApi, Rule: RuleApi, Events: EventsApi, Social: SocialApi, World: WorldApi)
    -- <author>
    return state :: {fact: FactId?}
end

local citizen: CitizenId = table.freeze({kind = "CitizenId" :: "CitizenId"})
-- Each slot has its own grant history. Only the first changes in this trace.
type Owner = {generation: number, granted: boolean, interval: number}
type Mapping = {token: FactId, payload: number, native: number, interval: number}
local owners: {[number]: Owner} = {
    [0] = {generation = 524288, granted = true, interval = 1},
    [1] = {generation = 1048576, granted = true, interval = 1},
}
local function updateOwner(owner: Owner, generation: number, revoked: boolean)
    if generation ~= owner.generation or (owner.granted and revoked) then
        owner.interval += 1
    end
    owner.generation = generation
    owner.granted = not revoked
end

local mappings: {Mapping} = {}
local nextPayload = 8192
local function authorizedOwner(native: number): Owner?
    local owner = owners[native % 8192]
    if owner and owner.granted and math.floor(native / 8192) == owner.generation then
        return owner
    end
    return nil
end
local function live(row: Mapping): boolean
    local owner = authorizedOwner(row.native)
    return owner ~= nil and owner.interval == row.interval
end
local function resolve(id: FactId): Mapping?
    for _, row in mappings do
        if row.token == id and live(row) then return row end
    end
    return nil
end
local function project(native: number): FactId?
    local row = mappings[1 + native % 8192]
    return if row and row.native == native and live(row) then row.token else nil
end
local function issue(native: number): FactId
    local owner = assert(authorizedOwner(native))
    local current = project(native)
    if current then return current end
    local token: FactId = table.freeze({kind = "FactId" :: "FactId"})
    -- One row per native slot in this two-fact pilot.
    mappings[1 + native % 8192] = {token = token, payload = nextPayload, native = native, interval = owner.interval}
    nextPayload += 1
    return token
end

-- The live slot and the serialized snapshot share one encoding. Reject a
-- stale or foreign token before changing either word of the destination.
local function writeFact(target: buffer, id: FactId?): boolean
    if id == nil then
        buffer.fill(target, 0, 0)
        return true
    end
    local row = resolve(id)
    if not row then return false end
    buffer.writeu32(target, 0, row.native % 2^32)
    buffer.writeu32(target, 4, math.floor(row.native / 2^32))
    return true
end
local witness = buffer.create(8)
-- The guest reads its own replacement. Only the host can publish it.
local replacement = buffer.create(8)
local cell = witness
local stagedFlag = false
local listener: Callback? = nil
local available, membershipVisible, known = true, true, true
local membershipInterval = 1
local function disclose(allowed: boolean)
    if membershipVisible and not allowed then membershipInterval += 1 end
    membershipVisible = allowed
end
local queried: FactId? = nil
local queries, attempts, commands = 0, 0, 0
local installing, declared = true, false
local state = install({
    state = function<T>(name: "witness", defaults: T): T
        assert(installing and not declared, "declare witness once during installation")
        assert(name == "witness" and type(defaults) == "table" and next(defaults) == nil)
        declared = true
        -- A userdata proxy cannot accumulate raw fields that bypass projection.
        local proxy = newproxy(true)
        local mt = getmetatable(proxy)
        mt.__metatable = "witness"
        mt.__index = function(_, key: string): FactId?
            assert(not installing, "witness read during installation")
            assert(key == "fact")
            local native = buffer.readu32(cell, 0) + buffer.readu32(cell, 4) * 2^32
            return if authorizedOwner(native) then issue(native) else nil
        end
        mt.__newindex = function(_, key: string, id: FactId?)
            assert(not installing, "witness write during installation")
            assert(key == "fact" and writeFact(cell, id), "invalid witness write")
        end
        return (proxy :: unknown) :: T
    end,
}, {
    when = function(event: "fact_learned"): Rule
        assert(installing and event == "fact_learned")
        return {run = function(_self: Rule, fn: Callback)
            assert(installing and listener == nil)
            listener = fn
        end}
    end,
}, {fact_learned = "fact_learned"}, {
    knows_fact = function(who: CitizenId, id: FactId): boolean?
        assert(who == citizen)
        queried = id
        queries += 1
        return if membershipVisible and resolve(id) then known else nil
    end,
}, {
    set_flag = function(key: "shared_witness", value: boolean): "cmd_ring_full"?
        assert(key == "shared_witness" and value)
        attempts += 1
        if not available then return "cmd_ring_full" end
        assert(cell == replacement and not stagedFlag)
        stagedFlag = true
        return nil
    end,
})
installing = false
assert(declared, "missing witness declaration at installation")

local delivered = 0
local function invoke(id: FactId, beforeCommit: (() -> ())?): boolean
    assert(cell == witness and resolve(id))
    local fn = assert(listener)
    local interval = membershipInterval
    buffer.copy(replacement, 0, witness)
    cell, stagedFlag, queried = replacement, false, nil
    local ok, err = pcall(fn, table.freeze({citizen = citizen, fact = id}))
    cell = witness
    if not ok then error(err, 0) end
    if beforeCommit then beforeCommit() end
    -- Both the newly learned fact and any prior disclosure used to write
    -- the public flag must still belong to their original grant intervals.
    if not resolve(id) then return false end
    if stagedFlag and not (membershipVisible and interval == membershipInterval and queried and resolve(queried)) then
        return false
    end
    buffer.copy(witness, 0, replacement)
    if stagedFlag then commands += 1 end
    return true
end
local function deliver(id: FactId)
    assert(invoke(id, nil))
    delivered += 1
end
local function current(): FactId?
    return state.fact
end
assert(current() == nil)
local firstNative = 524288 * 8192
local first = issue(firstNative)
deliver(first)
assert(current() == first and queries == 0 and attempts == 0)

-- The first native key has a zero low word even though its public payload is 8192.
local entry = assert(resolve(first))
local bytes = buffer.create(8)
buffer.writef64(bytes, 0, 8074813394386944 + entry.payload)
assert(buffer.readu32(bytes, 0) == 8192 and buffer.readu32(bytes, 4) == 0x433cb000)
local function save(id: FactId?): boolean
    return writeFact(bytes, id)
end
local function restore(generation: number, revoked: boolean): boolean
    local lo, hi = buffer.readu32(bytes, 0), buffer.readu32(bytes, 4)
    if hi == 0 and lo == 0 then
        state.fact = nil
        return true
    end
    local slot = bit32.band(lo, 0x1fff)
    if hi > 0xfff or slot >= 4096 then return false end
    local gen = hi * 2^19 + bit32.rshift(lo, 13)
    if gen == 0 then return false end
    local owner = owners[slot]
    if owner then updateOwner(owner, generation, revoked) end
    -- Preserve a well-formed key even while this reader has no projection.
    buffer.copy(witness, 0, bytes)
    return true
end

local learned = assert(current())
assert(save(nil))
assert(buffer.readu32(bytes, 0) == 0 and buffer.readu32(bytes, 4) == 0)
assert(restore(524288, false) and current() == nil)
assert(save(learned) and entry.payload ~= entry.native)
assert(buffer.readu32(bytes, 0) == 0 and buffer.readu32(bytes, 4) == 1)
assert(restore(524288, false) and current() == first)
for bit = 12, 31 do
    buffer.writeu32(bytes, 4, 1 + 2^bit)
    assert(not restore(524288, false) and current() == first)
end
buffer.writeu32(bytes, 4, 0)
buffer.writeu32(bytes, 0, 1)
assert(not restore(524288, false) and current() == first)
buffer.writeu32(bytes, 4, 1)
buffer.writeu32(bytes, 0, 4096)
assert(not restore(524288, false) and current() == first)
buffer.writeu32(bytes, 0, 0)

-- A failed preflight preserves the previous witness. A later delivery may succeed.
available = false
local secondNative = 1048576 * 8192 + 1
local second = issue(secondNative)
local secondRow = assert(resolve(second))
assert(secondRow.payload == 8193)
deliver(second)
assert(queries == 1 and attempts == 1 and commands == 0)
assert(current() == first, "witness advanced after command rejection")
available = true
deliver(second)
assert(queried == first and queries == 2 and attempts == 2 and commands == 1 and current() == second)

-- Save B, then use it as the previous witness on A's return without a restore.
assert(save(current()))
assert(buffer.readu32(bytes, 0) == 1 and buffer.readu32(bytes, 4) == 2)
deliver(first)
assert(queried == second and queries == 3 and attempts == 3 and commands == 2 and current() == first)
assert(restore(1048576, false) and current() == second)
assert(save(first))

-- Without knowledge or disclosure, the host must never stage the public flag.
known = false
assert(restore(524288, false))
deliver(second)
assert(queries == 4 and attempts == 3 and current() == second)
known = true
disclose(false)
assert(restore(524288, false))
deliver(second)
assert(queries == 5 and attempts == 3 and current() == second)

-- A rejected write must preserve the live cell and an unrelated snapshot.
local function rejectWrite(token: FactId)
    local liveBefore = buffer.tostring(witness)
    local ok, err = pcall(function() state.fact = token end)
    assert(not ok and string.find(tostring(err), "invalid witness write", 1, true))
    assert(buffer.tostring(witness) == liveBefore)
    local previous = buffer.tostring(bytes)
    assert(save(second))
    assert(not save(token))
    assert(buffer.readu32(bytes, 0) == 1 and buffer.readu32(bytes, 4) == 2)
    buffer.writestring(bytes, 0, previous)
end

-- Revoke between callbacks. The next guest read must suppress the prior
-- witness without a restore, including the read inside the actual rule.
disclose(true)
assert(restore(524288, false) and current() == first)
updateOwner(owners[0], 524288, true)
assert(current() == nil)
rejectWrite(learned)
deliver(second)
assert(queries == 5 and attempts == 3 and current() == second)
rejectWrite(learned)
rejectWrite({kind = "FactId"})
assert(current() == second)

-- Only the first authorized read issues a replacement. Neither restore
-- nor changes to the grant ledger disclose the stored evidence.
local function readFresh(previous: FactId, payload: number): FactId
    assert(resolve(previous) == nil and project(firstNative) == nil and nextPayload == payload)
    local token = assert(current())
    local row = assert(resolve(token))
    assert(token ~= previous and row.native == firstNative and row.payload == payload)
    assert(current() == token and issue(secondNative) == second and nextPayload == payload + 1)
    assert(buffer.tostring(witness) == buffer.tostring(bytes))
    rejectWrite(previous)
    return token
end

-- A revoked restore retains the native key through a denied read.
assert(restore(524288, true) and current() == nil)
assert(buffer.tostring(witness) == buffer.tostring(bytes))
updateOwner(owners[0], 524288, false)
rejectWrite(learned)
local fresh = readFresh(learned, 8194)
assert(restore(524288, false) and current() == fresh)
assert(save(fresh))
assert(buffer.readu32(bytes, 0) == 0 and buffer.readu32(bytes, 4) == 1)

-- Replacement changes only the high word. Returning to the original
-- generation cannot revive a mapping retired by the intervening owner.
updateOwner(owners[0], 1048576, false)
assert(current() == nil)
rejectWrite(fresh)
deliver(second)
assert(queries == 5 and attempts == 3 and commands == 2 and current() == second)
rejectWrite(fresh)
assert(restore(1048576, false) and current() == nil)
assert(buffer.tostring(witness) == buffer.tostring(bytes))
assert(restore(524288, false))
local prior = readFresh(fresh, 8195)
assert(save(prior))

-- The owner can revoke and regrant between two guest operations.
updateOwner(owners[0], 524288, true)
updateOwner(owners[0], 524288, false)
rejectWrite(prior)
local reissued = readFresh(prior, 8196)
state.fact = nil
assert(current() == nil and buffer.tostring(witness) == string.rep("\0", 8))
assert(restore(524288, false) and current() == reissued)

-- A preflight success cannot publish just the flag or just the new fact.
-- The committed cell must still contain A until both writes are accepted.
local before = buffer.tostring(witness)
local function revokePrior()
    assert(stagedFlag and buffer.tostring(witness) == before)
    assert(buffer.readu32(replacement, 0) == 1 and buffer.readu32(replacement, 4) == 2)
    updateOwner(owners[0], 524288, true)
    updateOwner(owners[0], 524288, false)
end
assert(not invoke(second, revokePrior))
assert(commands == 2 and buffer.tostring(witness) == before and current() ~= reissued)
assert(not invoke(second, function() disclose(false) end))
assert(commands == 2 and buffer.tostring(witness) == before)
disclose(true)
assert(not invoke(second, function()
    disclose(false)
    disclose(true)
end))
assert(commands == 2 and buffer.tostring(witness) == before)
assert(not invoke(second, function() updateOwner(owners[1], 1048576, true) end))
assert(commands == 2 and buffer.tostring(witness) == before)
print("pilot witnesses", delivered)
