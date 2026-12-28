--!strict
-- Trusted offline probe. Production Sim does not expose raw float buffers.
local bytes = buffer.create(8)
local handles = 0
local function check(kind: number, gen: number, id: number)
    local value = 2^52 + kind * 2^44 + gen * 2^32 + id
    buffer.writef64(bytes, 0, value)
    assert(buffer.readu32(bytes, 0) == id)
    assert(buffer.readu32(bytes, 4) == 0x43300000 + kind * 4096 + gen)
    assert(buffer.readf64(bytes, 0) == value)
    handles += 1
end

for gen = 0, 4095 do
    check(2, gen, 0xfffffffe)
end
for district = 0, 255 do
    check(196, 0, district + 1)
end
check(210, 0, 0xffffffff)

-- Layout F spans both words. Test only the wire and generation checks here.
-- Authority, live ownership and root revocation belong to the host.
local function matchesFact(cap: number, current: number, slot: number): boolean
    local low = buffer.readu32(bytes, 0)
    local high = buffer.readu32(bytes, 4)
    if bit32.rshift(high, 12) ~= 0x433cb then return false end
    local index = bit32.band(low, 0x1fff)
    local generation = bit32.band(high, 0xfff) * 2^19 + bit32.rshift(low, 13)
    return generation ~= 0 and generation == current and index < cap and index == slot
end

local facts = 0
for _, generation in {1, 65535, 65536, 524287, 524288, 524289, 2^30, 2^31 - 1} do
    for _, slot in {0, 4095, 4096, 8191} do
        local value = 8074813394386944 + generation * 8192 + slot
        buffer.writef64(bytes, 0, value)
        assert(matchesFact(8192, generation, slot))
        assert(matchesFact(4096, generation, slot) == (slot < 4096))
        assert(not matchesFact(8192, bit32.bxor(generation, 2^19), slot))
        if generation == 524288 and slot == 0 then
            assert(buffer.readu32(bytes, 0) == 0)
        end
        -- Flip a kind bit, leaving both the generation and slot intact.
        local high = buffer.readu32(bytes, 4)
        buffer.writeu32(bytes, 4, bit32.bxor(high, 0x1000))
        assert(not matchesFact(8192, generation, slot))
        facts += 1
    end
end
buffer.writef64(bytes, 0, 8074813394386944 + 1)
assert(not matchesFact(8192, 0, 1))

-- Each of the four DA words must preserve its high bit.
local wide = buffer.create(32)
for slot = 0, 255 do
    local offset = math.floor(slot / 32) * 4
    local word = bit32.bor(buffer.readu32(wide, offset), bit32.lshift(1, slot % 32))
    buffer.writeu32(wide, offset, word)
end
for offset = 0, 28, 4 do
    assert(buffer.readu32(wide, offset) == 0xffffffff)
end

-- A multiple return in the middle of an argument list loses the high limb.
local function readMask(): (number, number)
    return 1, 0x80000000
end
local function arity(...: number): number
    return select("#", ...)
end
assert(arity(readMask(), 3) == 2)
local lo, hi = readMask()
assert(arity(lo, hi, 3) == 3 and hi == 0x80000000)

-- With contraction, (-1) + (1 + b) * (1 - b) gives -2^-54 instead of 0.
-- Keep b dynamic and use an indirect call to exercise the ordinary path too.
local function checkLerp(lerp: (number, number, number) -> number, b: number)
    assert(math.lerp(-1, b, 1 - b) == 0, "contracted direct interpolation")
    assert(lerp(-1, b, 1 - b) == 0, "contracted indirect interpolation")
end
buffer.writef64(bytes, 0, 2^-27)
checkLerp(math.lerp, buffer.readf64(bytes, 0))
print("pilot handles", handles)
print("pilot facts", facts)
