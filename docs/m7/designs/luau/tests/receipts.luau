--!strict
-- D35 presentation fixture. Tokens are opaque, local to this installation.
type Receipts = {read kind: "Receipts"}
type Slot = {read kind: "Slot"}
type Mandate = {read kind: "Mandate"}
type Party = {read kind: "Party"}
type Prompt = {read kind: "hierarchical_mandate", read player_slot: Slot, read mandate: Mandate, read subject: Party}
type Cue = {read is_shatter: boolean, read material: "ceramic_glass", read cue: "tavern_mug_shatter",
    read max_dist_m: number, read chatter_ms: number}
type Callback = (Receipts) -> ()
type StageApi = {
    read ui: {
        read bind_target: ("hud_target", {read hp: "hp_ratio", read name: "name_loc_id"}) -> (),
        read request_consent_dialog: (Prompt) -> "stale_handle"?,
    },
    read foley: {read bind_receipt: ("mug_shatter", Cue) -> ()},
    read events: {read tick_receipts: (Callback) -> ()},
    read sim_read: {
        read local_slot: () -> Slot?,
        read pending_mandate_for_slot: (Receipts, Slot) -> Mandate?,
        read mandate_info: (Mandate) -> {read external_party: Party}?,
    },
}
local function install(Stage: StageApi)
    -- <author>
end

-- Structural typing permits extra keys. Require plain records at the host boundary.
local function checkKeys(record: unknown, label: string, keys: {[string]: boolean})
    assert(typeof(record) == "table" and getmetatable(record) == nil)
    for key in next, record :: {[unknown]: unknown} do
        assert(type(key) == "string" and keys[key], "unexpected " .. label .. " key " .. tostring(key))
    end
end

-- Fresh token identities stand in for the slot, mandate generation and parties.
-- Only the host can see the participant, terms revision and disclosure interval.
type View = {
    slot: Slot, mandate: Mandate, participant: Party, subject: Party,
    terms: number, interval: number, epoch: number, spectator: boolean, pending: boolean, disclosed: boolean,
}
local function newView(): View
    return {
        slot = table.freeze({kind = "Slot" :: "Slot"}),
        mandate = table.freeze({kind = "Mandate" :: "Mandate"}),
        participant = table.freeze({kind = "Party" :: "Party"}),
        subject = table.freeze({kind = "Party" :: "Party"}),
        terms = 1, interval = 1, epoch = 1, spectator = false, pending = true, disclosed = true,
    }
end
local listenerMask = 0x221 -- events, sim_read and ui for the listener alone.
local function authorized(grants: number): boolean
    return bit32.band(grants, listenerMask) == listenerMask
end
local function valid(saved: View, live: View, grants: number): boolean
    return authorized(grants) and not live.spectator and live.pending and live.disclosed
        and saved.slot == live.slot and saved.mandate == live.mandate
        and saved.participant == live.participant and saved.subject == live.subject
        and saved.terms == live.terms and saved.interval == live.interval and saved.epoch == live.epoch
end

local listener: Callback? = nil
local hud = false
local foley: Cue? = nil
local batch: Receipts? = nil
local view = newView()
local queued: View? = nil
local loseDisclosure = false
local calls, denials, prompts = 0, 0, 0
-- Assert the published listener's exact path, including every early return.
type Step = "install" | "slot" | "pending" | "info" | "prompt" | "done"
local step: Step = "install"
install({
    ui = {
        bind_target = function(target, fields)
            assert(step == "install" and not hud, "duplicate HUD binding")
            assert(target == "hud_target", "invalid HUD target")
            checkKeys(fields, "HUD", {hp = true, name = true})
            assert(fields.hp == "hp_ratio" and fields.name == "name_loc_id", "invalid HUD descriptor")
            hud = true
        end,
        request_consent_dialog = function(prompt): "stale_handle"?
            assert(batch ~= nil and step == "prompt", "unexpected prompt request")
            checkKeys(prompt, "prompt", {kind = true, player_slot = true, subject = true, mandate = true})
            assert(prompt.kind == "hierarchical_mandate", "invalid prompt kind")
            assert(rawequal(prompt.player_slot, view.slot), "invalid player slot")
            assert(rawequal(prompt.subject, view.subject), "invalid mandate subject")
            assert(rawequal(prompt.mandate, view.mandate), "invalid mandate token")
            step = "done"
            -- Disclosure can lapse between the last read and this command.
            if loseDisclosure then view.disclosed = false end
            if not view.disclosed then
                denials += 1
                return "stale_handle"
            end
            queued = table.clone(view)
            return nil
        end,
    },
    foley = {bind_receipt = function(target, fields)
        assert(step == "install" and not foley, "duplicate foley binding")
        assert(target == "mug_shatter", "invalid foley target")
        checkKeys(fields, "foley", {is_shatter = true, material = true, cue = true,
            max_dist_m = true, chatter_ms = true})
        assert(fields.is_shatter == true and fields.material == "ceramic_glass"
            and fields.cue == "tavern_mug_shatter" and fields.max_dist_m == 20
            and fields.chatter_ms == 60, "invalid foley descriptor")
        foley = table.freeze(table.clone(fields))
    end},
    events = {tick_receipts = function(callback)
        assert(step == "install" and listener == nil, "duplicate receipt listener")
        listener = callback
    end},
    sim_read = {
        local_slot = function(): Slot?
            assert(batch ~= nil and step == "slot", "unexpected local slot read")
            step = if view.spectator then "done" else "pending"
            return if view.spectator then nil else view.slot
        end,
        pending_mandate_for_slot = function(receipts, player): Mandate?
            assert(step == "pending" and rawequal(receipts, batch), "invalid receipt batch")
            assert(rawequal(player, view.slot), "invalid player slot")
            step = if view.pending then "info" else "done"
            return if view.pending then view.mandate else nil
        end,
        mandate_info = function(token)
            assert(step == "info" and rawequal(token, view.mandate), "invalid mandate lookup")
            step = if view.disclosed then "prompt" else "done"
            return if view.disclosed then table.freeze({external_party = view.subject}) else nil
        end,
    },
})
assert(hud and foley ~= nil and listener ~= nil, "incomplete receipt installation")

-- D43 static descriptor. Use public candidates with centimetre offsets from
-- the pinned listener. Matching never advances the sample gate.
local cue = assert(foley)
local function matches(shatter: boolean, a: string, b: string, x: number, y: number, z: number): boolean
    local radius = cue.max_dist_m * 100
    return shatter == cue.is_shatter and (a == cue.material or b == cue.material)
        and x*x + y*y + z*z <= radius*radius
end
assert(matches(true, "ceramic_glass", "stone", 1200, 1600, 0))
assert(matches(true, "stone", "ceramic_glass", 0, 0, -2000))
assert(not matches(true, "ceramic_glass", "stone", 2000, 1, 0))
assert(not matches(false, "ceramic_glass", "stone", 0, 0, 0))
assert(not matches(true, "wood", "stone", 0, 0, 0))

-- Step 12 eligibility only. Each probe is a different, still authorized break
-- for this one cue. No voice allocation or playback occurs in the fixture.
local lastSample: {[number]: number} = {}
local function eligible(emitter: number, control: number): boolean
    local sample = 800 * control
    local prior = lastSample[emitter]
    if prior and sample - prior < cue.chatter_ms * 48 then return false end
    lastSample[emitter] = sample
    return true
end
assert(eligible(1, 0) and not eligible(1, 3))
assert(eligible(2, 3) and eligible(1, 4))
assert(calls == 0)

local function dispatch(grants: number, released: boolean, eventMask: number)
    if not released or bit32.band(eventMask, 1) == 0 or not authorized(grants) then return end
    assert(batch == nil and queued == nil)
    batch = table.freeze({kind = "Receipts" :: "Receipts"})
    calls += 1
    step = "slot"
    local fn = assert(listener)
    fn(assert(batch))
    batch = nil
    assert(step == "done", "incomplete receipt callback")
end
local function drain(grants: number)
    local saved = queued
    queued = nil
    if saved and valid(saved, view, grants) then
        prompts += 1 -- Local display only. No decision is submitted.
    end
end

dispatch(listenerMask, false, 1) -- Redraw.
dispatch(listenerMask, true, 2) -- Subscribed only to frame_ui.
for _, bit in {0, 5, 9} do
    dispatch(bit32.bxor(listenerMask, 2 ^ bit), true, 1)
end
assert(calls == 0 and queued == nil)
view.spectator = true
dispatch(listenerMask, true, 1)
view.spectator, view.pending = false, false
dispatch(listenerMask, true, 1)
view.pending, view.disclosed = true, false
dispatch(listenerMask, true, 1)
assert(queued == nil and denials == 0)

view = newView()
dispatch(listenerMask, true, 1)
-- Compare the same queued request against one change at a time.
local saved = assert(queued)
local other = newView()
assert(valid(saved, view, listenerMask))
for _, bit in {0, 5, 9} do
    assert(not valid(saved, view, bit32.bxor(listenerMask, 2 ^ bit)))
end
local function rejectChange(key: string, edit: (View) -> ())
    local changed = table.clone(view)
    edit(changed)
    assert(not valid(saved, changed, listenerMask), "stale prompt after change to " .. key)
end
rejectChange("slot", function(v) v.slot = other.slot end)
rejectChange("mandate", function(v) v.mandate = other.mandate end)
rejectChange("participant", function(v) v.participant = other.participant end)
rejectChange("subject", function(v) v.subject = other.subject end)
rejectChange("terms", function(v) v.terms += 1 end)
rejectChange("interval", function(v) v.interval += 1 end)
rejectChange("epoch", function(v) v.epoch += 1 end)
rejectChange("spectator", function(v) v.spectator = true end)
rejectChange("pending", function(v) v.pending = false end)
rejectChange("disclosure", function(v) v.disclosed = false end)
drain(bit32.bxor(listenerMask, 2 ^ 5))
drain(listenerMask) -- Regrant cannot revive the discarded request.
assert(prompts == 0 and queued == nil)

view = newView()
loseDisclosure = true
dispatch(listenerMask, true, 1)
assert(denials == 1 and queued == nil)
drain(listenerMask)
assert(prompts == 0)
view = newView()
loseDisclosure = false
dispatch(listenerMask, true, 1)
drain(listenerMask)
drain(listenerMask)
assert(calls == 6 and denials == 1 and prompts == 1 and queued == nil)
print("pilot receipts", calls, prompts)
