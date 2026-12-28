--!strict
-- D35 B8 tests assertion wiring with synthetic state. No engine, SO6 qualification,
-- save round trip, allocation instrumentation or mobile measurements.
type Citizen = {read kind: "Citizen"}
type ActorId = {read kind: "Actor"}
type Duration = {read kind: "Ticks"}
type Fault = "cmd_ring_full" | "stale_handle" | "so6_denied"
type Limits = {
    read max_vm_kib: number, read max_base_kib: number, read max_hook_fuel: number, read max_bb_slots: number,
}
type Tester = {
    read npc: (Tester, "aria_verified_adult") -> Citizen,
    read player_citizen: (Tester, number) -> Citizen,
    read assert_eq: ((Tester, Citizen?, Citizen) -> ()) & ((Tester, Fault?, nil) -> ()),
    read step_ticks: (Tester, number) -> (),
    read assert_so6_rejected: (Tester, Fault?) -> (),
    read stage_step_frame: (Tester) -> (),
    read assert_stage_sim_invariant: (Tester) -> (),
    read assert_zero_fixed_step_allocs: (Tester) -> (),
    read assert_save_invariant: (Tester) -> (),
    read assert_mobile_budget: (Tester, Limits) -> (),
}
type Callback = (Tester) -> ()
type TestApi = {read case: ("incapacitated_contact_is_blocked", Callback) -> ()}
type SocialApi = {
    read actor: (Citizen) -> ActorId?,
    read propose_offer_sheet: (Citizen, Citizen, "marital_union") -> Fault?,
}
type ActorApi = {read citizen: (ActorId) -> Citizen?}
type StealthApi = {read incapacitate: (ActorId, "unconscious", Duration) -> Fault?}
type TicksApi = {read min: (number) -> Duration}
local function install(Test: TestApi, Social: SocialApi, Actor: ActorApi, Stealth: StealthApi, Ticks: TicksApi)
    -- <author>
end

type Block = {read actor: ActorId, read revision: number, read tag: number, read wake: number}
type Attempt = {
    read source: Citizen, read target: Citizen, read kind: string, read tick: number,
    read block: Block?, read error: Fault?, read cause: string?,
}
type Injection = "absent" | "wrong inverse" | "full" | "rebound" | "expired" | "different denial"
    | "stale" | "new revision" | "stage mutation"

local function exercise(inject: Injection?): (number, number)
    local npc: Citizen = table.freeze({kind = "Citizen" :: "Citizen"})
    local player: Citizen = table.freeze({kind = "Citizen" :: "Citizen"})
    local actor: ActorId = table.freeze({kind = "Actor" :: "Actor"})
    local duration: Duration = table.freeze({kind = "Ticks" :: "Ticks"})
    local durationTicks = 0
    local active: Tester? = nil
    local phase = "registration"
    local function transition(before: string, after: string)
        assert(active, "inactive case")
        assert(phase == before, "expected " .. before .. ", got " .. phase)
        phase = after
    end
    local function expect(before: string, after: string, receiver: Tester)
        assert(receiver == active, "inactive case")
        transition(before, after)
    end

    local tick, frame, revision = 0, 0, 7
    local pending: ActorId? = nil
    local committed: Block? = nil
    local attempt: Attempt? = nil
    local eligible = true
    local function preflight(): (Fault?, string?)
        if not eligible then return "so6_denied", "unrelated policy" end
        local b = committed
        if b and b.actor == actor and b.tag == 0xA5 and b.revision == revision and tick < b.wake then
            return "so6_denied", "incapacitation"
        end
        return nil, nil
    end
    assert(preflight() == nil, "pair must start eligible")
    local handler: Callback? = nil
    local test: TestApi = table.freeze({case = function(name: "incapacitated_contact_is_blocked", fn: Callback)
        assert(name == "incapacitated_contact_is_blocked" and not handler, "invalid case registration")
        handler = fn
    end})
    local social: SocialApi = table.freeze({
        actor = function(c: Citizen): ActorId?
            transition("actor", "inverse")
            return if c == npc and inject ~= "absent" then actor else nil
        end,
        propose_offer_sheet = function(source: Citizen, target: Citizen, kind: "marital_union"): Fault?
            transition("offer", "denial")
            local err, reason = preflight()
            if inject == "stale" then err, reason = "stale_handle", nil end
            attempt = table.freeze({source = source, target = target, kind = kind, tick = tick,
                block = committed, error = err, cause = reason})
            if inject == "new revision" then revision += 1 end
            return err
        end,
    })
    local actors: ActorApi = table.freeze({citizen = function(a: ActorId): Citizen?
        transition("inverse", "identity")
        return if a ~= actor then nil elseif inject == "wrong inverse" then player else npc
    end})
    local ticks: TicksApi = table.freeze({min = function(minutes: number): Duration
        transition("duration", "stage command")
        assert(minutes == 2, "wrong duration")
        durationTicks = minutes * 60 * 60
        return duration
    end})
    local stealth: StealthApi = table.freeze({incapacitate = function(a: ActorId, kind: "unconscious", d: Duration): Fault?
        transition("stage command", "command result")
        assert(a == actor and kind == "unconscious" and d == duration, "wrong command")
        if inject == "full" then return "cmd_ring_full" end
        pending = a
        return nil
    end})
    install(test, social, actors, stealth, ticks)

    local tester: Tester = table.freeze({
        npc = function(self: Tester, name: "aria_verified_adult"): Citizen
            expect("npc", "actor", self)
            assert(name == "aria_verified_adult")
            return npc
        end,
        assert_eq = function(self: Tester, actual: Citizen | Fault | nil, expected: Citizen?)
            if phase == "identity" then
                expect("identity", "duration", self)
                assert(actual == npc and expected == npc, "citizen mismatch")
            else
                expect("command result", "step", self)
                assert(actual == nil and expected == nil and pending == actor, "command rejected")
            end
        end,
        step_ticks = function(self: Tester, n: number)
            expect("step", "player", self)
            assert(n == 1 and pending == actor and preflight() == nil, "expected a single commit")
            local live = if inject == "rebound" then table.clone(actor) else actor
            assert(pending == live, "stale command")
            tick += n
            revision += 1
            committed = table.freeze({actor = live, revision = revision, tag = 0xA5,
                wake = if inject == "expired" then tick else tick + durationTicks})
            pending = nil
            if inject == "different denial" then eligible = false end
        end,
        player_citizen = function(self: Tester, slot: number): Citizen
            expect("player", "offer", self)
            assert(slot == 0, "wrong player slot")
            return player
        end,
        assert_so6_rejected = function(self: Tester, err: Fault?)
            expect("denial", "frame", self)
            local a = assert(attempt)
            attempt = nil
            assert(err == "so6_denied" and a.error == err, "missing denial")
            assert(a.source == player and a.target == npc and a.kind == "marital_union" and a.tick == tick,
                "wrong offer")
            local b = assert(a.block)
            assert(a.cause == "incapacitation" and b == committed and b.actor == actor and b.tag == 0xA5
                and b.revision == revision and b.wake > tick and tick == 1, "wrong denial cause")
        end,
        stage_step_frame = function(self: Tester)
            expect("frame", "check frame", self)
            frame += 1
            if inject == "stage mutation" then revision += 1 end
        end,
        assert_stage_sim_invariant = function(self: Tester)
            expect("check frame", "allocations", self)
            assert(frame == 1 and tick == 1 and revision == 8 and assert(committed).revision == revision,
                "stage changed fixture state")
        end,
        -- Check only that the tester invokes these three probes with the documented limits.
        assert_zero_fixed_step_allocs = function(self: Tester) expect("allocations", "save", self) end,
        assert_save_invariant = function(self: Tester) expect("save", "budget", self) end,
        assert_mobile_budget = function(self: Tester, limits: Limits)
            expect("budget", "done", self)
            assert(getmetatable(limits) == nil and limits.max_vm_kib == 1280 and limits.max_base_kib == 52
                and limits.max_hook_fuel == 1000 and limits.max_bb_slots == 12, "wrong budget request")
            local count = 0
            for _ in next, limits :: {[unknown]: unknown} do count += 1 end
            assert(count == 4, "unexpected budget field")
        end,
    })
    active, phase = tester, "npc"
    local ok, err = pcall(assert(handler, "missing case"), tester)
    active = nil
    if not ok then error(err, 0) end
    assert(phase == "done", "incomplete case")
    local late, reason = pcall(function() tester:step_ticks(1) end)
    assert(not late and string.find(tostring(reason), "inactive case", 1, true))
    return tick, frame
end

local ticks, frames = exercise(nil)
local function reject(inject: Injection, message: string)
    local ok, err = pcall(exercise, inject)
    assert(not ok and string.sub(tostring(err), -#message) == message, "expected " .. message)
end
reject("absent", "assertion failed!")
reject("wrong inverse", "citizen mismatch")
reject("full", "command rejected")
reject("rebound", "stale command")
reject("expired", "missing denial")
reject("different denial", "wrong denial cause")
reject("stale", "missing denial")
reject("new revision", "wrong denial cause")
reject("stage mutation", "stage changed fixture state")
print("pilot case", ticks, frames)
