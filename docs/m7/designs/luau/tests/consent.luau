--!strict
type Kind = "hierarchical_mandate"
type StageApi = {read ui: {read bind_consent_prompt: (Kind) -> ()}}
local function install(Stage: StageApi)
    -- <author>
end

-- The module supplies one literal. All subsequent work is private to the host.
local loading, binds = true, 0
local function bind(kind: Kind, ...: unknown)
    assert(loading, "late consent prompt binding")
    assert(binds == 0, "duplicate consent prompt binding")
    assert(select("#", ...) == 0, "unexpected consent prompt argument")
    assert(kind == "hierarchical_mandate", "invalid consent prompt kind")
    binds += 1
end
install(table.freeze({ui = table.freeze({bind_consent_prompt = bind})}))
loading = false
assert(binds == 1, "missing consent prompt binding")
local ok, err = pcall(bind, "hierarchical_mandate")
assert(not ok and string.find(tostring(err), "late consent prompt binding", 1, true))

-- Small fixture numbers stand in for exact identities including generations.
-- The host resolves B and C and owns the immutable terms and consequences.
local A, B, C = 10, 20, 30
local required = 0x221 -- sim_read, ui, events
type Source = {grants: number, revision: number}
type View = {
    run: number, branch: number, roster: number, permission: number,
    slot: number, owner: number, actor: number, personal: boolean,
    birth: number, b: number, c: number, terms: number, expiry: number,
    pending: boolean, eligible: boolean, disclosed: boolean, interval: number, clamp: boolean,
    focused: boolean, focusGeneration: number,
}
local function view(): View
    return {
        run = 1, branch = 1, roster = 1, permission = 1,
        slot = 0, owner = 0, actor = B, personal = true,
        birth = 7, b = B, c = C, terms = 1, expiry = 20,
        pending = true, eligible = true, disclosed = true, interval = 1, clamp = true,
        focused = true, focusGeneration = 1,
    }
end
local control = 10
type Snapshot = typeof(table.freeze(view()))
local function counterpart(v: Snapshot): number?
    if v.slot < 0 or v.slot > 3 or v.slot ~= v.owner or not v.personal
        or not v.focused or not v.pending or not v.eligible or not v.disclosed or not v.clamp
        or v.b == v.c or control >= v.expiry then return nil end
    if v.actor == v.b then return v.c end
    if v.actor == v.c then return v.b end
    return nil
end

-- One host row per original (run, branch, control, sequence, endpoint,
-- mandate occurrence). A receipt copy shares this row across both routes.
type Row = {origin: Snapshot, live: View, seen: {[Source]: boolean}, shown: boolean}
type Request = {read row: Row, read source: Source, read revision: number, read subject: number}
local function receipt(v: View): Row
    return {origin = table.freeze(table.clone(v)), live = v, seen = {}, shown = false}
end
local function valid(r: Request): boolean
    local source, saved, live = r.source, r.row.origin, r.row.live
    return bit32.band(source.grants, required) == required and source.revision == r.revision
        and counterpart(saved) == r.subject and counterpart(live) == r.subject
        and saved.run == live.run and saved.branch == live.branch
        and saved.roster == live.roster and saved.permission == live.permission
        and saved.slot == live.slot and saved.actor == live.actor
        and saved.birth == live.birth and saved.b == live.b and saved.c == live.c
        and saved.terms == live.terms and saved.expiry == live.expiry
        and saved.interval == live.interval and saved.focusGeneration == live.focusGeneration
end

-- A shared prompt can have several independently charged proofs. A fault or
-- revocation drops only that proof. Never adopt a replacement's authority.
local descriptor: Source = {grants = required, revision = 1}
local listener: Source = {grants = required, revision = 1}
local issued: {[Request]: boolean} = {}
local queued: {Request} = {}
local usedCues = 0 -- Other bindings share the same 128 slots.
local modal: Request? = nil
local prompts = 0
local function selectPending(source: Source, rows: {Row}, released: boolean): Request?
    assert(#rows <= 4)
    if not released then return nil end
    local chosen: Request? = nil
    for _, row in rows do
        if not row.seen[source] then
            row.seen[source] = true
            if not chosen and bit32.band(source.grants, required) == required then
                local subject = counterpart(row.origin)
                if subject then
                    local candidate = table.freeze({row = row, source = source, revision = source.revision, subject = subject})
                    if valid(candidate) then chosen = candidate end
                end
            end
        end
    end
    if chosen then issued[chosen] = true end
    return chosen
end
local function enqueue(candidate: Request?, normal: boolean)
    if not candidate or not issued[candidate] then return end
    issued[candidate] = nil
    if not valid(candidate) or not normal or candidate.row.shown then return end
    if usedCues + #queued < 128 then table.insert(queued, candidate) end
end
local function drain()
    local active = modal
    if active and not valid(active) then modal = nil end
    for _, request in queued do
        if not request.row.shown and valid(request) and not modal then
            request.row.shown = true
            modal = request
            prompts += 1
        end
    end
    table.clear(queued)
    table.clear(issued)
end

-- Exercise invalidation both before enqueue and between enqueue and display.
local function reject(change: (View) -> ())
    local v = view()
    local row = receipt(v)
    local request = assert(selectPending(descriptor, {row}, true))
    local late = assert(selectPending(listener, {row}, true))
    enqueue(request, true)
    assert(#queued == 1)
    change(v)
    enqueue(late, true)
    assert(#queued == 1)
    drain()
    assert(#queued == 0 and not modal and prompts == 0)
end
reject(function(v) v.run += 1 end)
reject(function(v) v.branch += 1 end)
reject(function(v) v.roster += 1 end)
reject(function(v) v.permission += 1 end)
reject(function(v) v.slot, v.owner = 1, 1 end)
reject(function(v) v.owner = 1 end)
reject(function(v) v.actor = A end)
reject(function(v) v.personal = false end)
reject(function(v) v.birth += 1 end)
reject(function(v) v.b, v.actor = 21, 21 end)
reject(function(v) v.c += 1 end)
reject(function(v) v.terms += 1 end)
reject(function(v) v.pending = false end)
reject(function(v) v.eligible = false end)
reject(function(v) v.clamp = false end)
reject(function(v) v.disclosed = false end)
reject(function(v) v.interval += 1 end)
reject(function(v) v.focused = false end)
reject(function(v) v.focusGeneration += 1 end)
reject(function(v) control = v.expiry end)
control = 10
for _, bit in {0, 5, 9} do
    local row, missed = receipt(view()), receipt(view())
    local request = assert(selectPending(descriptor, {row}, true))
    enqueue(request, true)
    descriptor.grants = bit32.bxor(required, 2 ^ bit)
    assert(not valid(request))
    descriptor.revision += 1
    assert(not selectPending(descriptor, {missed}, true))
    descriptor.grants = required
    drain()
    enqueue(request, true)
    assert(not selectPending(descriptor, {row, missed}, true))
    assert(#queued == 0 and prompts == 0)
end

-- Spectators, reserved slots, issuer A and office-only views have no prompt.
local excluded = view()
for _, slot in {-1, 4, 7} do
    excluded.slot, excluded.owner = slot, slot
    assert(not selectPending(descriptor, {receipt(excluded)}, true))
end
excluded.slot, excluded.owner, excluded.actor = 0, 0, A
assert(not selectPending(descriptor, {receipt(excluded)}, true))
excluded.actor, excluded.personal = B, false
assert(not selectPending(descriptor, {receipt(excluded)}, true))

-- Empty redraws, predictions and failed callbacks never present a modal.
local first = receipt(view())
assert(not selectPending(descriptor, {}, true))
assert(not selectPending(descriptor, {first}, false))
local failed = assert(selectPending(listener, {receipt(view())}, true))
enqueue(failed, false)
enqueue(failed, true)
usedCues = 128
enqueue(selectPending(descriptor, {receipt(view())}, true), true)
usedCues = 0
drain()
assert(prompts == 0)

-- Filter before choosing the first visible row. A second visible proposal
-- remains pending in native UI. Neither route exposes a choice or a decision.
local hidden, stale, later = view(), receipt(view()), view()
hidden.disclosed, stale.live.pending, later.birth = false, false, 8
local second = receipt(later)
local batch = {receipt(hidden), stale, first, second}
local a = assert(selectPending(descriptor, batch, true))
local b = assert(selectPending(listener, {first, first, second}, true))
assert(a.row == first and b.row == first and a.subject == C and b.subject == C)
enqueue(table.clone(b), true)
assert(#queued == 0)
enqueue(a, true)
enqueue(a, true)
enqueue(b, true)
assert(#queued == 2)
drain()
assert(prompts == 1 and first.shown and first.live.pending and later.pending and not second.shown)
assert(not selectPending(descriptor, batch, true))
first.live.focused = false
drain()
first.live.focused = true
first.live.focusGeneration += 1
enqueue(b, true)
drain()
assert(not modal and prompts == 1)

-- C has a separate local endpoint. Losing one origin leaves the other valid.
local other = view()
other.slot, other.owner, other.actor = 1, 1, C
local endpoint = receipt(other)
enqueue(selectPending(listener, {endpoint}, true), true)
enqueue(selectPending(descriptor, {endpoint}, true), true)
listener.revision += 1
drain()
local visible = assert(modal)
assert(visible.source == descriptor and visible.subject == B and other.pending)
descriptor.revision += 1
drain()
assert(not modal and #queued == 0 and prompts == 2)
print("pilot consent", binds, prompts)
