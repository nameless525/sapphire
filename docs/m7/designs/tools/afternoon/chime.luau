--!strict
-- A fixed-deadline loan recommendation. See channels.md for the model.
-- At launch send A,B,A,C in ticket order. A receipt carries no launch time.
-- Filter by the LOCAL receipt tick. The only accumulated value is max(score).
-- The trusted host owns the time, channel, loss budget, cut and reset.

local function integer(n: number, lo: number, hi: number): boolean
    return type(n) == "number" and n >= lo and n <= hi and math.floor(n) == n
end

local function deadline(e: number, lag: number): number
    if not integer(e, 0, 2)
        or not integer(lag, 0, if e == 0 then 696 elseif e == 1 then 228 else 84) then
        return -1
    end
    return lag + (if e == 0 then 516 elseif e == 1 then 792 else 1380)
end

-- Zero at opening. Combine only states from the same opening and budget.
-- A negative answer is a host error. Reject the batch before reduction.
local function push(state: number, e: number, lag: number, label: string, t: number): number
    local cutoff = deadline(e, lag)
    if not integer(state, 0, 3) or not integer(t, 0, cutoff)
        or (label ~= "A" and label ~= "B" and label ~= "C") then
        return -1
    end
    local rank = 0
    if e < 2 then
        if label == "A" then
            rank = 3
        elseif label == "C" then
            rank = 2
        elseif e == 1 and t <= 708 + lag then
            rank = 1
        end
    elseif label == "A" and t >= 1213 then
        rank = if t <= 1380 then 1 else 2
    elseif label == "C" and t <= 876 then
        rank = 2
    end
    return math.max(state, rank)
end

-- Process the entire final tick first. Return the ONE tool to omit, or zero
-- to decline. Unlike keeper.luau this does not validate the observation.
local function read(state: number, e: number, lag: number, t: number): number
    local cutoff = deadline(e, lag)
    if cutoff < 0 or t ~= cutoff or not integer(state, 0, 3)
        or (e == 0 and state == 1) or (e == 2 and state == 3) then
        return 0
    end
    if state == 2 then
        return 4
    elseif state == 1 or (state == 0 and e == 0) then
        return 2
    end
    return 1
end

return { deadline = deadline, push = push, read = read }
