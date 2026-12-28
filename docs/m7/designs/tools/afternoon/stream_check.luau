--!strict
-- End-to-end replay for the four launch plates. Reconstruct the departures
-- directly from the piecewise timetable in interrupt.md. Keep the passive
-- and local-sender channels separate. This samples delays, not losses.
local serve = require("./keeper")
local lights = require("./chime")
local station = require("./dispatch")

local maxLag = {696, 228, 84}
local labels = {"A", "B", "A", "C"}
local weights = {1, 2, 4, 8}
-- Original tickets suppressed at the link. Suppressing a silent plate is
-- harmless, so some active codes get checked more than once.
local masks = {
    {0},
    {0, 1, 2, 4, 8},
    {0, 1, 2, 4, 8, 3, 5, 9, 6, 10, 12},
}
local pulse = table.create(4, -1)
local seed = 924755
local count, examples, received, traffic, replays, outcome = 0, 0, 0, 0, 0, 0

local function rand(n: number): number
    seed = (48271 * seed) % 2147483647
    return seed % n
end

local function opening(a: number, b: number, c: number, d: number)
    local starts = {a, b, c, d}
    local stock = (if a + 540 <= 1752 then 1 else 0)
        + (if c + 504 <= 1884 then 2 else 0)
        + (if d + 504 <= 1296 then 4 else 0)
    count += 1
    for e = 0, 2 do
        for _, missing in masks[e+1] do
            examples += 1
            local worst = examples % 7 == 0
            local cap = maxLag[e+1]
            local lag = if worst then cap else rand(cap+1)
            local gate = lights.deadline(e, lag)
            local slow = 2400 - station.deadline(e, 0)
            local limit = if worst then slow else rand(slow+1)
            local decision = station.deadline(e, limit)
            local lamp, folded, left, right, branch1, branch2 = 0, 0, 0, 0, 0, 0
            local offset = rand(4)
            for part = 1, 4 do
                -- Vary processing order without changing the local arrival tick.
                local i = ((part+offset) % 4) + 1
                local x = starts[i]
                local erased = bit32.btest(missing, weights[i])
                local r = x + (if worst then lag else rand(lag+1))
                pulse[i] = -1
                if not erased and r <= gate then
                    pulse[i] = r
                    lamp = lights.push(lamp, e, lag, labels[i], r)
                    assert(lamp >= 0)
                    received += 1
                end

                -- Partition the ordinary pulses between disjoint workers.
                -- Only the relay must tolerate overlapping results.
                local s = station.send(e, i, x)
                assert(s >= 0)
                if not erased and s > 0 then
                    traffic += 1
                    local t = x + (if worst then limit else rand(limit+1))
                    assert(t <= decision)
                    local safe = station.relay(e, i, x)
                    assert(safe > 0)
                    folded = station.combine(folded, s)
                    if rand(2) == 0 then
                        left = station.combine(left, s)
                        branch1 = math.max(branch1, safe)
                    else
                        right = station.combine(right, s)
                        branch2 = math.max(branch2, safe)
                    end
                    if rand(2) == 0 then
                        branch1 = math.max(branch1, safe)
                        branch2 = math.max(branch2, safe)
                        replays += 1
                    end
                end
            end
            -- The coarser passive reader may lose choices but never produce
            -- an answer that the named reader or the actual landing rejects.
            local allowed = serve(gate, lag, e, pulse[1], pulse[2], pulse[3], pulse[4])
            assert(allowed > 0)
            local passive = lights.read(lamp, e, lag, gate)
            assert(bit32.btest(allowed, passive) and bit32.btest(stock, passive))
            local merged = station.combine(right, left)
            assert(merged == folded)
            local exact = station.read(merged, e, limit, decision)
            local robust = station.readRelay(math.max(branch1, branch2), e, limit, decision)
            assert(bit32.btest(stock, exact) and bit32.btest(stock, robust))
            outcome = (outcome*113 + passive*25 + exact*5 + robust) % 2147483647
        end
    end
end

for q = 0, 852 do
    for h = 1, 528 do
        if q <= 180 then
            local x = q+h
            if x <= 299 or x >= 517 then
                local y = math.max(x, 180)
                opening(y+588, y, y+672, y+84)
            elseif x <= 432 then
                local v = math.max(480, x+84)
                opening(x, v+504, v, v+588)
            else
                opening(x, x+504, x+1092, x+588)
            end
        elseif q <= 264 then
            opening(684+h, 180, 768+h, 1272+h)
        elseif q <= 768 then
            opening(768+h, 180, 852+h, 264)
        else
            opening(768, 180, 1272+h, 264)
        end
    end
end
opening(768, 180, 852, 264)
assert(count == 450385 and examples == 7656545)
assert(received == 16859837 and traffic == 6409226 and replays == 3204492)
assert(outcome == 1049827005)
print(count, examples, received, traffic, replays, outcome)
