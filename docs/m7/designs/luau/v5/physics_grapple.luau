--!strict
--@sim
--@grants world, entity, actor, physics, events, coop, flow, save

-- S3-safe, co-op-safe physics grapple (SapphireHostApi v5.3):
-- typed CollisionLayer.mask, Save.state_v2 per-slot handles (zero mutable Sim upvalues),
-- per-slot keyed Physics.request_joint -> Events.Physics.joint_result, deterministic Math & Timer.define/arm.
local GRAPPLE_MASK = CollisionLayer.mask(CollisionLayer.WORLD_STATIC, CollisionLayer.GRAPPLE_ANCHOR)
local SLOT_KEYS = table.freeze({ "grapple_s0", "grapple_s1", "grapple_s2", "grapple_s3" })

local state = Save.state_v2("physics_grapple", 2, {
    s0 = nil :: JointHandle?,
    s1 = nil :: JointHandle?,
    s2 = nil :: JointHandle?,
    s3 = nil :: JointHandle?,
    active_count = 0,
})

local function getSlotJoint(slot: number): JointHandle?
    if slot == 0 then return state.s0 end
    if slot == 1 then return state.s1 end
    if slot == 2 then return state.s2 end
    if slot == 3 then return state.s3 end
    return nil
end

local function setSlotJoint(slot: number, joint: JointHandle?)
    if slot == 0 then
        state.s0 = joint
    elseif slot == 1 then
        state.s1 = joint
    elseif slot == 2 then
        state.s2 = joint
    elseif slot == 3 then
        state.s3 = joint
    end
end

local function releaseSlot(slot: number)
    local joint = getSlotJoint(slot)
    if joint then
        setSlotJoint(slot, nil)
        local fault = Physics.destroy_joint(joint)
        if fault and fault ~= "stale_handle" then
            World.add_counter("grapple_release_faults", 1)
        end
        state.active_count = Math.max(0, state.active_count - 1)
    end
    if state.active_count == 0 then
        World.set_flag("grapple_active", false)
    end
end

Timer.define("grapple_release", function(_target, slot)
    if type(slot) == "number" then
        releaseSlot(slot)
    end
end)

Rule.on(Events.Coop.action_pressed, {
    where = function(ev)
        return ev.key == "grapple"
    end,
    cooldown = 15,
}, function(ev: { read key: string, read slot: PlayerSlotId, read charge: number? })
    local slotKey = SLOT_KEYS[ev.slot + 1]
    if not slotKey then return end

    local actor = Coop.player_actor(ev.slot)
    if not actor or not Actor.is_alive(actor) then return end

    local xform = Entity.transform(actor)
    if not xform then return end
    local dir = Math.normalize(Entity.forward(actor))
    local reach = Math.lerp(6.0, 14.0, Math.clamp(ev.charge or 0.5, 0.0, 1.0))

    local hit = Physics.sweep_capsule(xform.pos, dir, reach, 0.35, 1.4, GRAPPLE_MASK)
    if not hit then return end

    local length = Math.max(1.5, hit.distance * 0.85)
    Physics.request_joint("distance", actor, hit.entity, {
        anchor_b = hit.point,
        max_length = length,
    }, slotKey)
    World.add_counter("grapple_casts", 1)
end)

local function bindSlotResult(slot: number)
    Rule.on(Events.Physics.joint_result, {
        key = SLOT_KEYS[slot + 1],
    }, function(ev: { read key: string, read outcome: string, read joint: JointHandle?, read tick: Ticks })
        if ev.outcome ~= "accepted" or not ev.joint then return end
        local actor = Coop.player_actor(slot)
        if not actor or not Actor.is_alive(actor) then
            Physics.destroy_joint(ev.joint)
            return
        end
        local prev = getSlotJoint(slot)
        if prev then
            Physics.destroy_joint(prev)
        else
            state.active_count += 1
        end
        setSlotJoint(slot, ev.joint)
        World.set_flag("grapple_active", true)
        Timer.arm("grapple_release", actor, Ticks.sec(2), slot)
    end)
end

for slot = 0, 3 do
    bindSlotResult(slot)
end
