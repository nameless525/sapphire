--!strict
-- Four-ticket keeper for the original variable hold in interrupt.md.
-- Inputs are inclusive ticks. A receipt is its arrival tick, or -1 if absent.
-- Return the guaranteed stock bits (shuttle 1, lap 2, awl 4). Zero means
-- no two-slot guarantee. Minus one means malformed input or no possible row.

local function integer(n: number, lo: number, hi: number): boolean
    return type(n) == "number" and n >= lo and n <= hi and n == math.floor(n)
end

-- Check all coordinates, including constants and the flat part of R.
local function include(
    mask: number, due: number, L: number, e: number,
    a: number, b: number, c: number, d: number,
    s1: number, s2: number, s3: number, s4: number
): number
    if (a >= 0 and (s1 > a or s1 + L < a))
        or (b >= 0 and (s2 > b or s2 + L < b))
        or (c >= 0 and (s3 > c or s3 + L < c))
        or (d >= 0 and (s4 > d or s4 + L < d)) then
        return mask
    end
    -- An absent receipt can still arrive after this tick iff s > t - L.
    local lost = (if a < 0 and s1 <= due then 1 else 0)
        + (if b < 0 and s2 <= due then 1 else 0)
        + (if c < 0 and s3 <= due then 1 else 0)
        + (if d < 0 and s4 <= due then 1 else 0)
    if lost > e then
        return mask
    end
    local stock = (if s1 + 540 <= 1752 then 1 else 0)
        + (if s3 + 504 <= 1884 then 2 else 0)
        + (if s4 + 504 <= 1296 then 4 else 0)
    return if mask == -1 then stock else bit32.band(mask, stock)
end

local function serve(
    t: number, L: number, e: number,
    a: number, b: number, c: number, d: number
): number
    if not integer(t, 0, 2400) or not integer(L, 0, 2400) or not integer(e, 0, 4)
        or not integer(a, -1, t) or not integer(b, -1, t)
        or not integer(c, -1, t) or not integer(d, -1, t) then
        return -1
    end
    -- All launches precede 2400. Silence places no upper bound, even at t=0.
    local u1 = if a < 0 then 2400 else a
    local u2 = if b < 0 then 2400 else b
    local u3 = if c < 0 then 2400 else c
    local u4 = if d < 0 then 2400 else d
    local due = t - L
    local mask = -1

    -- Within each chain launches never decrease. Take the last index allowed
    -- by the rising coordinates' upper bounds. Lower bounds and loss count
    -- only get easier, and this row's stock is a subset of every earlier one.
    local y = math.min(708, u1 - 588, u2, u3 - 672, u4 - 84) -- N
    if y >= 300 and y < 517 then
        y = 299
    end
    if y >= 180 then
        mask = include(mask, due, L, e, a, b, c, d, y + 588, y, y + 672, y + 84)
    end

    local x = math.min(432, u1, u2 - 588, u3 - 84, u4 - 672) -- R
    if x >= 300 then
        local v = math.max(x + 84, 480)
        mask = include(mask, due, L, e, a, b, c, d, x, v + 504, v, v + 588)
    end

    local f = math.min(516, u1, u2 - 504, u3 - 1092, u4 - 588) -- F
    if f >= 433 then
        mask = include(mask, due, L, e, a, b, c, d, f, f + 504, f + 1092, f + 588)
    end

    local z = math.min(1212, u1, u3 - 84, u4 - 588) -- D
    if z >= 685 then
        mask = include(mask, due, L, e, a, b, c, d, z, 180, z + 84, z + 588)
    end

    local p = math.min(1296, u1, u3 - 84) -- P
    if p >= 769 then
        mask = include(mask, due, L, e, a, b, c, d, p, 180, p + 84, 264)
    end

    local q = math.min(1800, u3) -- C
    if q >= 1273 then
        mask = include(mask, due, L, e, a, b, c, d, 768, 180, q, 264)
    end
    return mask
end

return serve
