--!strict
-- Run with luau -O2 keeper_check.luau. Add -a bench to time the same queries.
local serve = require("./keeper")

-- Independent scan over the distinct launch rows in interrupt.md.
local rows: {{number}} = {}
local function add(a: number, b: number, c: number, d: number)
    local stock = (if a <= 1212 then 1 else 0)
        + (if c <= 1380 then 2 else 0) + (if d <= 792 then 4 else 0)
    table.insert(rows, {a, b, c, d, stock})
end
for x = 180, 708 do
    if x <= 299 or x >= 517 then
        add(x + 588, x, x + 672, x + 84)
    elseif x <= 432 then
        local v = math.max(x + 84, 480)
        add(x, v + 504, v, v + 588)
    else
        add(x, x + 504, x + 1092, x + 588)
    end
end
for h = 1, 528 do
    add(684 + h, 180, 768 + h, 1272 + h)
    add(768 + h, 180, 852 + h, 264)
    add(768, 180, 1272 + h, 264)
end
assert(#rows == 2113)
for _, row in rows do
    assert(serve(1800, 0, 0, row[1], row[2], row[3], row[4]) == row[5])
end

local function scan(t: number, L: number, e: number, a: number, b: number, c: number, d: number): number
    local mask = -1
    for _, row in rows do
        if (a < 0 or (row[1] <= a and a <= row[1] + L))
            and (b < 0 or (row[2] <= b and b <= row[2] + L))
            and (c < 0 or (row[3] <= c and c <= row[3] + L))
            and (d < 0 or (row[4] <= d and d <= row[4] + L)) then
            local lost = 0
            if a < 0 and row[1] + L <= t then lost += 1 end
            if b < 0 and row[2] + L <= t then lost += 1 end
            if c < 0 and row[3] + L <= t then lost += 1 end
            if d < 0 and row[4] + L <= t then lost += 1 end
            if lost <= e then
                mask = bit32.band(mask, row[5])
                if mask == 0 then break end
            end
        end
    end
    return mask
end

assert(serve(515, 0, 0, -1, -1, -1, -1) == 0)
assert(serve(516, 0, 0, -1, -1, -1, -1) == 6)
assert(serve(516, 217, 0, -1, 516, -1, -1) == 7) -- N stops at 299
assert(serve(1068, 0, 0, 300, 984, 479, 1068) == -1) -- R floor
assert(serve(1315, 545, 0, 1231, 643, 1315, 1273) == -1)
assert(serve(1315, 546, 0, 1231, 643, 1315, 1273) == 2)
assert(serve(1800, 0, 0, 768, 180, 1381, -1) == -1)
assert(serve(1800, 0, 1, 768, 180, 1381, -1) == 5)
assert(serve(1800, 0, 3, -1, -1, -1, -1) == -1)
assert(serve(1800, 0, 4, -1, -1, -1, -1) == 0)
assert(serve(2400, 2400, 0, 2400, 2400, 2400, 2400) == 0)

local unchecked: any = serve
assert(unchecked(0, 0, 0, -1, -1, -1) == -1)
assert(unchecked(0, false, 0, -1, -1, -1, -1) == -1)
assert(serve(2401, 0, 0, -1, -1, -1, -1) == -1)
assert(serve(0, 0, 5, -1, -1, -1, -1) == -1)
assert(serve(0, 0, 0, 1, -1, -1, -1) == -1)
assert(serve(0, 0, 0, -1, -2, -1, -1) == -1)
assert(serve(0, 0, 0, -1, -1, -0.5, -1) == -1)
assert(serve(0, 0, 0, -1, -1, -1, 0/0) == -1)

local queries: {{number}} = {}
local lags = {0, 1, 83, 217, 400, 545, 546, 2400}
for i = 1, 512 do
    local row = rows[1 + 97*i % #rows]
    local t, L = 73*i % 2401, lags[1 + i % #lags]
    local q = {t, L, i % 5}
    for k = 1, 4 do
        local r = row[k] + (31*i*(k + 1) + 11*k) % (L + 1)
        q[3 + k] = if r > t or (i + k) % 7 == 0 then -1 else r
    end
    if i % 11 == 0 then q[4 + i % 4] = t end
    local actual = serve(q[1], q[2], q[3], q[4], q[5], q[6], q[7])
    local expected = scan(q[1], q[2], q[3], q[4], q[5], q[6], q[7])
    assert(actual == expected, string.format("query %d returned %d, expected %d", i, actual, expected))
    table.insert(queries, q)
end
print(#rows, "exact rows and", #queries, "mixed queries passed")

local function time(fn: typeof(serve), rounds: number): (number, number)
    local samples: {number} = {}
    local count = 0
    for _ = 1, 5 do
        count = 0
        local start = os.clock()
        for _ = 1, rounds do
            for _, q in queries do
                count += fn(q[1], q[2], q[3], q[4], q[5], q[6], q[7])
            end
        end
        table.insert(samples, (os.clock() - start) * 1e6 / (rounds * #queries))
    end
    table.sort(samples)
    return samples[3], count / rounds
end
if ... == "bench" then
    local fast, check = time(serve, 100)
    local slow, ref = time(scan, 2)
    assert(check == ref)
    print(string.format("median of 5, us/query  keeper %.3f  scan %.3f  ratio %.1fx  sum %d",
        fast, slow, slow / fast, check))
end
