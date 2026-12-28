--!strict
--@sim
--@grants sapphire.world, sapphire.social, sapphire.save, sapphire.events, sapphire.narrative, sapphire.quest, sapphire.mounts, sapphire.codex, sapphire.flow

-- Inline on_result claim continuation (-48% LOC vs v4 saddle) + S3-safe witness-gated quest advance.
local state = Save.state_v2("harbor_oath", 2, {
    witness = nil :: CitizenId?,
    witness_fact = nil :: FactId?,
    oaths_kept = 0,
})

Rule.on(Events.Mounts.tame_complete, {
    key = "take_saddle",
    on_result = function(res)
        if res.operation ~= "mount" or res.outcome ~= "accepted" or not res.current or res.seat ~= 1 or not res.rider then return end
        local st = Mounts.mount_state(res.rider)
        if st and st.mount == res.mount and st.seat == res.seat then
            World.set_flag("first_ride", true)
        end
    end,
}, function(ev)
    Mounts.mount(ev.rider, ev.mount, 1, "take_saddle")
end)

local OATH_FACT_KIND = 1

-- The cooked `speak_oath` objective is linked to this dialogue choice, so the engine commits its progress.
-- A dialogue event cannot authorize a quest update (D37). This rule only stages the fact.
Rule.on(Events.Narrative.dialogue_choice, {
    where = function(ev)
        return ev.node == "harbor_oath"
    end,
    confirmed_only = true,
}, function(ev: { read speaker: CitizenId, read node: string, read choice: string, read quest: QuestId? })
    -- S3-safe: the committed FactId arrives in the keyed Events.Social.fact_result.
    state.witness = ev.speaker
    Social.request_record_fact(ev.speaker, OATH_FACT_KIND, ev.speaker, 1, "harbor_oath_spoken")
end)

Rule.on(Events.Quest.objective_changed, {
    key = "harbor_oath",
    confirmed_only = true,
}, function(ev)
    local witness = state.witness
    local fact = state.witness_fact
    if ev.objective == "speak_oath" and witness and fact and Social.knows_fact(witness, fact) and Quest.is_active(ev.quest) then
        Quest.advance(ev.quest, "sworn_witness", 1)
        Codex.discover("harbor_charter")
        state.oaths_kept += 1
        World.set_flag("oath_verified", true)
    end
end)

Rule.on(Events.Social.fact_result, {
    key = "harbor_oath_spoken",
    confirmed_only = true,
}, function(ev: { read key: string, read outcome: string, read fact: FactId?, read tick: Ticks })
    if ev.fact then state.witness_fact = ev.fact end
end)
