--!strict
-- Optional alternative to passive launch reports. Only the sender needs the
-- launch time. The host provides an authorized opening with a known budget,
-- a common decision after all survivors arrive and either disjoint batches
-- or the replay-safe relay below. Never combine the two encodings.
-- A zero send result means silence. On error abort the reduction.

local function integer(n: number, lo: number, hi: number): boolean
    return type(n) == "number" and lo <= n and n <= hi and math.floor(n) == n
end

local function deadline(e: number, lag: number): number
    if not integer(e, 0, 2) or not integer(lag, 0, 2400) then
        return -1
    end
    local t = (if e == 0 then 516 elseif e == 1 then 792 else 1380) + lag
    -- This example requires a decision by noon.
    return if t <= 2400 then t else -1
end

local function send(e: number, ticket: number, t: number): number
    if not integer(ticket, 1, 4) or not integer(t, 0, 1800) then
        return -1
    end
    local fourth = ticket == 4 and (t == 264 or (709 <= t and t <= 792))
    if e == 0 then
        if ticket == 1 and 433 <= t and t <= 516 then return 1 end
        if ticket == 4 and t == 264 then return 2 end
    elseif e == 1 then
        if (ticket == 1 and t == 768)
            or (ticket == 2 and (t == 180 or (625 <= t and t <= 708))) then
            return 1
        end
        if fourth then return 2 end
    elseif e == 2 then
        if (ticket == 1 and t >= 1213 and t <= 1296)
            or (ticket == 3 and t >= 1297 and t <= 1380)
            or fourth then
            return 2
        end
    else
        return -1
    end
    return 0
end

-- Start each partition at 0. 1 flips parity and 2 absorbs. Merge disjoint
-- partitions only. A duplicated flip is not a harmless retransmission.
local function combine(a: number, b: number): number
    if not integer(a, 0, 2) or not integer(b, 0, 2) then return -1 end
    if a == 2 or b == 2 then return 2 end
    return if a == b then 0 else 1
end

-- Apply the initial parity once, after merging. Output the single tool to
-- omit (1 shuttle, 2 lap, 4 awl). Return zero to withhold the guarantee.
local function read(state: number, e: number, lag: number, tick: number): number
    local t = deadline(e, lag)
    if t < 0 or tick ~= t or not integer(state, 0, 2) or (e == 2 and state == 1) then
        return 0
    end
    local value = if e == 0 then combine(state, 1) else state
    return if value == 0 then 1 elseif value == 1 then 2 else 4
end

-- When replicas may overlap, give the two flip sources distinct codes.
-- Now max is sufficient. This costs one extra symbol with a single loss.
local function relay(e: number, ticket: number, t: number): number
    local symbol = send(e, ticket, t)
    return if e == 1 and ticket == 1 and symbol == 1 then 3 else symbol
end

local function readRelay(state: number, e: number, lag: number, tick: number): number
    if state == 3 and e == 1 then
        state = 0
    end
    return read(state, e, lag, tick)
end

return { deadline = deadline, send = send, combine = combine, read = read,
         relay = relay, readRelay = readRelay }
