--!strict
type Beat = {read tick: number}
type Signal = {read kind: "beat"}
type Handler = (Beat) -> ()
type Builder = {read run: (Builder, Handler) -> ()}
type RuleApi = {read when: (Signal) -> Builder}
type EventsApi = {read beat: Signal}
type SignedFlagValue = number
type WorldApi = {
    read flag: ("ward_lit" | "ward_answered") -> SignedFlagValue,
    read set_flag: ("ward_answered", SignedFlagValue) -> "cmd_ring_full"?,
}
local function install(Rule: RuleApi, Events: EventsApi, World: WorldApi)
    -- <author>
end

local signal: Signal = table.freeze({kind = "beat" :: "beat"})
local listener: Handler? = nil
local loading = true
local function when(event: Signal, ...: unknown): Builder
    assert(loading and rawequal(event, signal) and select("#", ...) == 0, "invalid beat subscription")
    return {run = function(_builder: Builder, run: Handler)
        assert(loading and listener == nil, "duplicate beat handler")
        listener = run
    end}
end

local lit, answered = 0, 0
local active, full = false, false
local pending: SignedFlagValue? = nil
local attempts, commits = 0, 0
local function flag(key: "ward_lit" | "ward_answered", ...: unknown): SignedFlagValue
    assert(active and select("#", ...) == 0, "invalid flag read")
    if key == "ward_lit" then return lit end
    assert(key == "ward_answered", "unknown ward flag")
    return answered
end
local function setFlag(key: "ward_answered", value: SignedFlagValue, ...: unknown): "cmd_ring_full"?
    assert(active and select("#", ...) == 0 and key == "ward_answered", "invalid ward write")
    assert(type(value) == "number" and value >= -2147483648 and value <= 2147483647
        and math.floor(value) == value, "invalid signed flag value")
    attempts += 1
    if full then return "cmd_ring_full" end
    assert(pending == nil, "duplicate ward write")
    pending = value
    return nil
end
install(table.freeze({when = when}), table.freeze({beat = signal}),
    table.freeze({flag = flag, set_flag = setFlag}))
loading = false

-- The original dialogue-flag scenario supplies a beat every 30 gameplay steps.
-- Commit against the same registry only after the handler finishes.
local function beat(tick: number, expected: number, bindingMatches: boolean)
    local run = assert(listener, "missing beat handler")
    local opening = answered
    active = true
    run(table.freeze({tick = tick}))
    assert(flag("ward_answered") == opening, "staged flag escaped into snapshot")
    active = false
    assert(attempts == expected, "unexpected ward write count")
    local staged = pending
    pending = nil
    if staged ~= nil then
        assert(staged == 1 and not full, "unexpected staged ward value")
        if bindingMatches then
            answered = staged
            commits += 1
        end
    end
end

beat(30, 0, true)
lit = -2147483648
beat(60, 0, true)
lit, answered = 1, -4
beat(90, 0, true)
answered, full = 0, true
beat(120, 1, true)
assert(answered == 0 and commits == 0, "denied ward write")
full = false
beat(150, 2, false)
assert(answered == 0 and commits == 0, "stale ward write")
lit = 2147483647
beat(180, 3, true)
assert(answered == 1 and commits == 1, "missing ward answer")
beat(210, 3, true)
assert(answered == 1 and commits == 1, "repeated ward answer")
print("pilot ward", attempts, commits)
