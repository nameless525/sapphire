--!strict
-- Tests supply independent expected send tables, launch rows and stock masks.
local d = require("./dispatch")
local bases = {516,792,1380}
local visits = 0
local function check(e: number, i: number, expected: string)
    for t = 0, 1800 do
        local v = string.byte(expected, t+1) - 48
        assert(v == d.send(e, i, t))
        assert(d.relay(e, i, t) == (if i == 1 and e == 1 and v == 1 then 3 else v))
        local valid = bases[e+1]+t <= 2400
        assert(d.deadline(e, t) == (if valid then bases[e+1]+t else -1))
    end
end

local function walk(a: number, b: number, c: number, f: number, stock: number)
    local launches = {a,b,c,f}
    for e = 0, 2 do
        for erased = 0, 15 do
            local cost, left, right, deliveries, replay = 0, 0, 0, 0, 0
            for i, t in launches do
                local value = d.send(e, i, t)
                local pulse = d.relay(e, i, t)
                if bit32.btest(erased, bit32.lshift(1, i-1)) then
                    cost += if value == 0 then 4 else 1
                else
                    if i % 2 == 1 then
                        left = d.combine(left, value)
                    else
                        right = d.combine(right, value)
                    end
                    deliveries = d.combine(deliveries, value)
                    replay = math.max(replay, pulse, pulse)
                end
            end
            if cost <= e then
                local lag = 2400-bases[e+1]
                assert(d.deadline(e, lag) == 2400 and d.deadline(e, lag+1) == -1)
                assert(d.combine(right, left) == deliveries)
                assert(bit32.btest(d.read(deliveries, e, lag, 2400), stock))
                assert(bit32.btest(d.readRelay(replay, e, lag, 2400), stock))
                assert(d.read(deliveries, e, lag, 2399) == 0)
                assert(d.readRelay(replay, e, lag+1, 2400) == 0)
                visits += 1
            end
        end
    end
end

for x = 0, 2 do
    for y = 0, 2 do
        assert(d.combine(x, y) == d.combine(y, x))
        for z = 0, 2 do
            assert(d.combine(x, d.combine(y, z)) == d.combine(d.combine(x, y), z))
        end
    end
end
for _, bad in {-1, 0/0, 1.5, math.huge} do
    assert(d.send(0, 1, bad) == -1 and d.send(0, bad, 1) == -1)
    assert(d.relay(bad, 2, 180) == -1 and d.deadline(1, bad) == -1)
    assert(d.combine(1, bad) == -1 and d.read(1, 0, bad, 516) == 0)
end
return {check, walk, function(): number return visits end}
