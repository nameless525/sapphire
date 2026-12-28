-- Linked behavior only. Each module gets its own strict check in m7_api.
-- Keep the installers above the host so they only see their own bindings.
local function cook(Stage)
-- <whistle_map>
end
local function bind(Stage)
-- <whistle_input>
end
local function whistle(Rule, Events, World)
-- <whistle>
end
local function patrol(Rule, Events, StateMachine)
-- <quest>
end
local function beacon(Rule, Events, Save, Quest, Codex, World)
-- <beacon>
end

-- <setup>
local mapped, bound
cook({define = {input_map = function(spec)
    assert(not mapped and spec.key == action.key and spec.context == action.context and spec.route == action.route)
    mapped = table.freeze(spec)
end}})
bind({input = {bind_action = function(key, route)
    assert(not bound and key == mapped.key and route.op == mapped.route and action.owner == "whistle_input")
    bound = key
end}})
assert(bound and action.listener == "whistle")

-- One public repeatable quest, a single pending notice and tiny activation
-- ordinals. An image contains only scalars and an immutable pending notice.
local id = table.freeze({kind = "QuestId"})
local state = {revision = 0, rewards = 0, watches = 0, diagram = false, signal_heard = false}
local function queue(image, event, objective, outcome)
    assert(not image.pending)
    image.pending = table.freeze({event = event, revision = image.revision,
        payload = table.freeze({quest = id, objective = objective, outcome = outcome})})
end
local function start()
    assert(not state.objective and not state.patrol and not state.pending)
    assert(state.revision == 0 or quest.repeatable)
    state.revision += 1
    state.objective, state.lights = quest.initial, 0
    queue(state, "quest_started")
end
local function missLens()
    assert(state.objective == quest.initial)
    queue(state, "objective_changed", state.objective, "failed")
    state.objective = quest.on_fail
end
local function light(image)
    assert(image.objective == quest.on_fail and image.lights < quest.lights and not image.pending)
    image.lights += 1
    if image.lights == quest.lights then
        image.objective = nil
        image.rewards += quest.reward_per_completion
        queue(image, "quest_completed")
    else
        queue(image, "objective_changed", image.objective, "progress")
    end
end

-- The Stage route supplies the action key. Only the project condition reads
-- the previous commit's flag to open a watch. Subsequent watches are explicit.
local handlers, snapshot, draft, denyVeteran
local function rules(owner)
    return {when = function(event, filter)
        if owner == action.listener then
            assert(event == "action_pressed" and not filter)
        else
            assert(filter.key == quest.key)
        end
        local rule = {owner = owner}
        function rule:where(test) self.test = test return self end
        function rule:confirmed_only() self.confirmed = true return self end
        function rule:atomic() self.group = true return self end
        function rule:run(fn)
            assert((self.group == true) == (owner ~= action.listener))
            assert((self.confirmed == true) == (owner == "beacon"))
            self.fn = fn
            table.insert(handlers[event], self)
        end
        return rule
    end}
end
local function install()
    local events = {quest_started = "quest_started", quest_completed = "quest_completed",
        quest_failed = "quest_failed", objective_changed = "objective_changed"}
    handlers = {action_pressed = {}}
    for key in events do handlers[key] = {} end
    whistle(rules(action.listener), {action_pressed = "action_pressed"}, {set_flag = function(key, value)
        assert(key == quest.start_on_first_rise and value == true)
        draft[key] = value
    end})
    patrol(rules("quest"), events, {
        define = function(key, spec)
            assert(key == "harbor_patrol" and spec.max_instances == 1)
            return spec
        end,
        start = function(machine, subject)
            assert(subject == id and not state.patrol)
            draft.patrol = machine.initial
        end,
        is = function(_, subject, name) return subject == id and snapshot.patrol == name end,
        transition = function(machine, subject, target)
            assert(subject == id and machine.states[state.patrol].next == target and machine.states[target].terminal)
            draft.patrol = target
        end,
    })
    -- Save.state follows this handler's private image even across reload.
    local save = {state = function(key, default)
        assert(key == "beacon_log" and default.watches == 0)
        return setmetatable({}, {
            __index = function(_, field) assert(field == "watches") return draft.watches end,
            __newindex = function(_, field, value) assert(field == "watches") draft.watches = value end,
        })
    end}
    beacon(rules("beacon"), events, save, {
        is_active = function(subject) return subject == id and snapshot.objective ~= nil end,
        advance = function(subject, objective, delta)
            assert(subject == id and objective == state.objective and delta == 1)
            light(draft)
        end,
    }, {
        is_discovered = function(key) assert(key == diagram) return snapshot.diagram end,
        discover = function(key) assert(key == diagram) draft.diagram = true end,
    }, {
        set_flag = function(key, value)
            assert((key == "used_diagram" or key == "harbor_veteran") and value == true)
            if denyVeteran and key == "harbor_veteran" then error("denied", 0) end
            draft[key] = value
        end,
    })
    assert(#handlers.quest_completed == 2)
end

-- All deliveries here are confirmed. An atomic preflight refusal stops
-- the handler. A late veto sees every staged effect, including notices.
local function deliver(event, payload, veto)
    for _, rule in handlers[event] do
        if not rule.test or rule.test(payload) then
            draft = table.clone(state)
            local ok, err = pcall(rule.fn, payload)
            local denied = veto and veto[rule.owner]
            if not ok then
                assert(denyVeteran and err == "denied" and state.patrol == "done" and draft.watches == 2, tostring(err))
                denyVeteran = false
            elseif denied then
                denied(draft)
                veto[rule.owner] = nil
            else
                state = draft
            end
            draft = nil
        end
    end
end
local function step(press, veto)
    local notice = state.pending
    state.pending = nil
    if state[quest.start_on_first_rise] and not state.opened then
        state.opened = true
        start()
    end
    snapshot = table.freeze(table.clone(state))
    if press == bound then
        deliver("action_pressed", table.freeze({slot = table.freeze({kind = "PlayerSlotId"}), key = bound}), veto)
    end
    if notice then
        assert(notice.revision == state.revision)
        deliver(notice.event, notice.payload, veto)
        if notice.event == "quest_completed" then
            -- Native retirement follows the last reader even if the final
            -- transition failed. A reward was paid before this notification.
            state.patrol = nil
        end
    end
    assert(not veto or next(veto) == nil, "expected a staged group to veto")
end
local function reload(saved)
    state = table.clone(saved)
    install()
end

install()
step(bound, {whistle = function(group) assert(group.signal_heard) end})
step()
assert(not state.signal_heard and not state.opened and state.revision == 0)
step(bound)
assert(state.signal_heard and state.revision == 0)
step()
assert(state.revision == 1 and state.objective == quest.initial)
step()
assert(state.patrol == "watching")
print("Harbor Watch | " .. bound .. " -> " .. quest.start_on_first_rise .. " -> " .. quest.key)
missLens()
step()
assert(state.lights == 0 and state.patrol == "watching" and not state.used_diagram)
light(state)
step()
assert(state.lights == 1 and state.rewards == 0)
light(state)
step()
assert(state.rewards == 1 and state.watches == 1 and state.diagram and not state.harbor_veteran)
print("Watch 1 | missed lens, 2 manual lights, 1 reward, learned " .. diagram)

reload(state)
step(bound)
step()
assert(state.revision == 1 and not state.patrol and not state.pending)
start()
step()
missLens()
local missed = table.freeze(table.clone(state))
step(nil, {beacon = function(group)
    assert(group.lights == 1 and group.used_diagram and group.pending.event == "objective_changed")
end})
assert(state.lights == 0 and not state.used_diagram and not state.pending and state.patrol == "watching")
reload(missed)
step()
assert(state.lights == 1 and state.used_diagram and state.patrol == "watching")
step()
light(state)
-- Save after native payout with both completion handlers still owed.
local saved = table.freeze(table.clone(state))
denyVeteran = true
step()
assert(not denyVeteran and state.watches == 1 and not state.harbor_veteran and not state.patrol and state.rewards == 2)
-- Each listener can succeed or fail independently. Restore the same cut
-- for all four combinations, with the normal playthrough last.
for _, rejectPatrol in {true, false} do
    for _, rejectJournal in {true, false} do
        reload(saved)
        local veto = {}
        if rejectPatrol then
            veto.quest = function(group) assert(group.patrol == "done") end
        end
        if rejectJournal then
            veto.beacon = function(group)
                assert(group.watches == 2 and group.harbor_veteran)
                assert(group.patrol == (if rejectPatrol then "watching" else "done"))
            end
        end
        step(nil, veto)
        assert(state.watches == (if rejectJournal then 1 else 2))
        assert((state.harbor_veteran == true) == not rejectJournal)
        assert(not state.patrol and not state.pending and state.rewards == 2)
        reload(state)
        step()
        assert(not state.patrol and not state.pending and state.rewards == 2)
        assert(state.watches == (if rejectJournal then 1 else 2))
    end
end
assert(state.watches == 2 and state.harbor_veteran and state.rewards == 2 and not state.patrol)
print("Watch 2 | missed lens, 1 diagram light + 1 manual light, 1 reward, harbor_veteran")
reload(state)
step()
assert(state.revision == 2 and not state.pending and not state.objective and not state.patrol)
assert(state.watches == 2 and state.rewards == 2 and state.diagram and state.used_diagram and state.harbor_veteran)
print(string.format("Reloaded %d watches, %d rewards, patrol released", state.watches, state.rewards))
