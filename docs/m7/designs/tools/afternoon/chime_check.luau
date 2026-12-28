--!strict
-- Exercise every in-window transition of chime.luau and all read states.
local receiver = require("./chime")
local bases = {516, 792, 1380}
local limits = {696, 228, 84}
local omit = {{2, 0, 4, 1}, {1, 2, 4, 1}, {1, 2, 4, 0}}
local tests = 0

for e = 0, 2 do
    for lag = 0, limits[e + 1] do
        local endTick = bases[e + 1] + lag
        assert(receiver.deadline(e, lag) == endTick)
        for state = 0, 3 do
            assert(receiver.read(state, e, lag, endTick) == omit[e + 1][state + 1])
            assert(receiver.read(state, e, lag, endTick - 1) == 0)
            assert(receiver.read(state, e, lag, endTick + 1) == 0)
            assert(receiver.push(state, e, lag, "D", 0) == -1)
            assert(receiver.push(state, e, lag, "A", endTick + 1) == -1)
            for t = 0, endTick do
                local a = if e < 2 then 3 elseif t < 1213 then 0 elseif t < 1381 then 1 else 2
                local b = if e == 1 and endTick - t >= 84 then 1 else 0
                local c = if e < 2 or t < 877 then 2 else 0
                assert(receiver.push(state, e, lag, "A", t) == math.max(state, a))
                assert(receiver.push(state, e, lag, "B", t) == math.max(state, b))
                assert(receiver.push(state, e, lag, "C", t) == math.max(state, c))
                tests += 3
            end
        end
    end
    assert(receiver.deadline(e, limits[e + 1] + 1) == -1)
    assert(receiver.read(2, e, limits[e + 1] + 1, -1) == 0)
end
for _, bad in {-1, 1.5, math.huge, 0/0} do
    assert(receiver.push(bad, 0, 0, "A", 0) == -1)
    assert(receiver.push(0, 0, 0, "A", bad) == -1)
    assert(receiver.push(0, bad, 0, "B", 0) == -1)
    assert(receiver.push(0, 0, bad, "C", 0) == -1)
end
-- Reordering a batch or replaying a duplicate score changes no register.
local step = receiver.push
local a = step(step(0, 2, 84, "C", 876), 2, 84, "A", 1380)
local b = step(step(0, 2, 84, "A", 1380), 2, 84, "C", 876)
assert(a == b and b == step(b, 2, 84, "C", 876))
print(tests)
