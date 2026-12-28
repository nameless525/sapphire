"""D22 destination-relative sculpt uploads on synthetic integer basis records.

The byte oracle uses split shading and sparse outline words as sentinels. This
is a transfer/invalidation trial, not a mesh cooker. One test measures the angular
error of the dense oct16 outline normal.
"""
from dataclasses import dataclass, replace
from fractions import Fraction
import math
from random import Random
from struct import Struct, pack, pack_into
from typing import NamedTuple
import unittest

DNA = Struct("<HHIQ16s16s16s64h48s16s")
ASSETS = (b"m"*16, b"r"*16, b"a"*16)
N = 18_400
# ML Pool 1 at its adversarial peak with the RomFacialMorphSlab v2 of D4.
ML_SPARE = 8_388_608 - 7_854_400


def dna(*controls, seed=7):
    """Four declared signed lanes. This authoring fixture takes exact numbers."""
    if len(controls) > 4 or type(seed) is not int or not 0 <= seed < 2**64:
        raise ValueError("creator fields")
    words = [0]*64
    for i, x in enumerate(controls):
        if type(x) not in (Fraction, int) or not -1 <= x <= 1:
            raise ValueError("normalized control")
        words[i] = round(32767*x)
    return DNA.pack(1, 1, 0, seed, *ASSETS, *words, bytes(range(48)), bytes(16))


@dataclass(frozen=True, init=False)
class Recipe:
    # A frozen dataclass still allows re-initializing an already pinned token.
    # Use fresh, slotted instances only, including under dataclasses.replace.
    __slots__ = ("blob", "mobile", "cook", "rig", "wardrobe", "device")
    blob: bytes
    mobile: bool
    # Pinned identities from the dependency root. Re-cooking the same asset
    # IDs, retiring a device, or changing a wardrobe can leave DNA untouched.
    cook: int
    rig: int
    wardrobe: int
    device: int

    def __new__(cls, blob, mobile=True, cook=0, rig=0, wardrobe=0, device=0):
        self = object.__new__(cls)
        for field, value in zip(Recipe.__slots__, (blob, mobile, cook, rig, wardrobe, device)):
            object.__setattr__(self, field, value)
        self.__post_init__()
        return self

    def __post_init__(self):
        if type(self.blob) is not bytes or len(self.blob) != DNA.size:
            raise ValueError("immutable DNA required")
        fields = DNA.unpack(self.blob)
        if (fields[:3] != (1, 1, 0) or fields[4:7] != ASSETS or -32768 in fields[7:11]
                or any(fields[11:71]) or any(fields[-1])):
            raise ValueError("unsupported DNA")
        if type(self.mobile) is not bool or any(
            type(g) is not int or not 0 <= g < 2**64
            for g in (self.cook, self.rig, self.wardrobe, self.device)
        ):
            raise ValueError("stale dependency")

    @property
    def controls(self):
        return DNA.unpack(self.blob)[7:11]

    @property
    def fixed(self):
        return self.mobile, self.cook, self.rig, self.wardrobe, self.device, self.blob[:64], self.blob[192:]

    @property
    def size(self):
        # One sparse outline per two corners on ML.
        return (17 if self.mobile else 24)*N


def weighted(a, b, numerator, seed):
    """One authored blend fixture for the four sculpt lanes only. The
    generator supplies a numerator in [0,65536], including both endpoints."""
    if (type(a) is not Recipe or type(b) is not Recipe or a.cook != b.cook
            or type(numerator) is not int or not 0 <= numerator <= 65536):
        raise ValueError("generator binding or weight")
    result = bytearray(dna(seed=seed))
    for i, (left, right) in enumerate(zip(a.controls, b.controls)):
        # Round the combined signed sum once. Rounding the terms separately
        # can lose one unit, even when both parents have the same control.
        value = (65536-numerator)*left + numerator*right
        q, remainder = divmod(value, 65536)
        q += remainder > 32768 or (remainder == 32768 and q & 1)
        pack_into("<h", result, 64+2*i, q)
    return bytes(result)


def samples(key, i, controls):
    """Three overlapping basis lanes and a global stature term. Corner
    18200..18239 mirrors 101..140. A one-corner halo drives the shading.
    Integer weights keep a single tie-to-even position quantizer."""
    a, b, c, d = controls
    j = i-18200+101 if 18200 <= i < 18240 else i
    local = (a if 101 <= j < 1101 else 0) - (b if 501 <= j < 1501 else 0)
    local += 2*c if 1499 <= j < 1999 else 0
    total = local + 3*d
    q, r = divmod(total, 16)
    x = 32768 + q + (r > 8 or (r == 8 and q & 1))
    edge = (a if j == 1101 else 0) + (b if j == 1501 else 0) + (c if j == 1999 else 0)
    shade = (i+total+edge+key.cook) & 65535
    outline = (j+total+key.rig) & 65535
    return x, shade, outline


def immutable_planes(key):
    # Two independently addressed planes. Explicit palette bytes on Desktop,
    # one external four-byte tuple at index zero on ML. q3 = 511-200-160-100.
    aux = pack("<I", key.wardrobe & 0xffffffff) if key.mobile else bytes((3, 5, 7, 11))
    weight = pack("<I", 200 | (160 << 9) | (100 << 18))
    return aux*N + weight*N


def full(key):
    """Dense reference always walks all corners, without the dependency map."""
    controls = key.controls
    main, second = bytearray(), bytearray()
    for i in range(N):
        x, shade, outline = samples(key, i, controls)
        if key.mobile:
            main += pack("<4H", x, 11, 22, shade)
            if i % 2 == 0:
                second += pack("<H", outline)
        else:
            main += pack("<3HBB", x, 11, 22, i & 255, 0)
            second += pack("<II", shade, outline)
    static = immutable_planes(key)
    return bytes(main + static + second if key.mobile else main + second + static)


# Inverse dependencies include the shading halo and remote weld.
SUPPORT = (((101, 1102), (18200, 18240)), ((501, 1502),), ((1499, 2000),), ((0, N),))


def union(ranges):
    merged = []
    for a, b in sorted(ranges):
        if merged and merged[-1][1] >= a:
            merged[-1] = merged[-1][0], max(b, merged[-1][1])
        else:
            merged.append((a, b))
    return merged


def ranges(key, before):
    changes = union(span for a, b, group in zip(key.controls, before.controls, SUPPORT)
                    if a != b for span in group)
    payload = [(8*a, 8*b) for a, b in changes]
    if key.mobile:
        for a, b in changes:
            # Sparse even-corner ordinals [ceil(a/2),ceil(b/2)).
            lo, hi = (a+1)//2, (b+1)//2
            if lo < hi:
                payload.append((16*N+4*(lo//2), 16*N+4*((hi+1)//2)))
    else:
        payload.extend((8*N+8*a, 8*N+8*b) for a, b in changes)
    return changes, union(payload)


@dataclass(frozen=True, init=False)
class Resident:
    __slots__ = ("key", "image", "readers", "shared")
    key: Recipe
    image: bytes
    readers: int
    shared: bool

    def __new__(cls, key, image, readers=0, shared=False):
        self = object.__new__(cls)
        for field, value in zip(Resident.__slots__, (key, image, readers, shared)):
            object.__setattr__(self, field, value)
        return self


def admitted(key, target, credit, descriptors):
    # Resident is a pinned allocation with trusted provenance, not imported
    # bytes. No current visual can appear as the retired target.
    if type(key) is not Recipe or any(type(v) is not int or v < 0 for v in (credit, descriptors)):
        raise ValueError("admission")
    if target is not None and (type(target) is not Resident or type(target.key) is not Recipe
                               or type(target.readers) is not int
                               or target.readers != 0 or target.shared is not False
                               or type(target.image) is not bytes or len(target.image) != key.size
                               or target.key.device != key.device):
        raise ValueError("destination lease")
    if credit < key.size or not descriptors:
        raise ValueError("private bank")
    if target is not None and target.key.fixed == key.fixed:
        changes, copies = ranges(key, target.key)
        if len(copies) <= descriptors:
            return changes, copies
    return None, [(0, key.size)]


def replay(key, target=None, credit=24*N, descriptors=8):
    changes, copies = admitted(key, target, credit, descriptors)
    if changes is None:
        result = full(key)
        count = N
    else:
        # Deliberately poison every unfilled byte. The harness uses a flat
        # array for indexing. A real lease packs only the measured spans.
        image = bytearray([0xa5])*key.size
        count = 0
        controls = key.controls
        for a, b in changes:
            for i in range(a, b):
                count += 1
                x, shade, outline = samples(key, i, controls)
                if key.mobile:
                    pack_into("<4H", image, 8*i, x, 11, 22, shade)
                    if i % 2 == 0:
                        pack_into("<H", image, 16*N+i, outline)
                else:
                    pack_into("<3HBB", image, 8*i, x, 11, 22, i & 255, 0)
                    pack_into("<II", image, 8*N+8*i, shade, outline)
        # Do not depend on a host mirror or read back the retired image.
        # The aligned outline range may include an extra half on either end.
        if key.mobile:
            for lo, hi in copies:
                if lo >= 16*N:
                    for i in (lo-16*N, hi-16*N-2):
                        if not any(a <= i < b for a, b in changes):
                            count += 1
                            pack_into("<H", image, 16*N+i, samples(key, i, controls)[2])
        # Only the device emulation sees prior bytes when applying copies.
        dest = bytearray(target.image)
        for lo, hi in copies:
            dest[lo:hi] = image[lo:hi]
        result = bytes(dest)
    return Resident(key, result), (count, sum(b-a for a, b in copies), len(copies))


# Optional layout trial. Four independently addressable planes in a
# pre-funded arena. The active source starts at byte zero. Directory offsets
# and strides are in words, including the two-outline packed word.
DIRECTORY_ROW = Struct("<4I")


def split(key, active, credit, independent=False):
    if (independent is not True or type(active) is not Resident or type(key) is not Recipe
            or type(active.key) is not Recipe
            or type(active.image) is not bytes or len(active.image) != key.size
            or not key.mobile or key.fixed != active.key.fixed
            or key.controls[3] != active.key.controls[3]):
        raise ValueError("cannot borrow immutable ML planes")
    header = 4*DIRECTORY_ROW.size
    if type(credit) is not int or credit < header+9*N:
        raise ValueError("split bank")
    first = (key.size+header)//4
    rows = ((1, first, N, 2), (2, 2*N, N, 1), (3, 3*N, N, 1),
            (4, first+2*N, N//4, 1))
    # Return only new bytes. Even an actively-read bank is safe as a pinned
    # immutable source. The current bank must remain unmodified.
    staged = bytearray(header+9*N)
    for j, row in enumerate(rows):
        DIRECTORY_ROW.pack_into(staged, j*DIRECTORY_ROW.size, *row)
    controls = key.controls
    for i in range(N):
        x, shade, outline = samples(key, i, controls)
        pack_into("<4H", staged, header+8*i, x, 11, 22, shade)
        if i % 2 == 0:
            pack_into("<H", staged, header+8*N+i, outline)
    return bytes(staged)


@dataclass(frozen=True, init=False)
class Request:
    __slots__ = ("current", "retired", "goal", "_result")
    current: Resident
    retired: Resident
    goal: Recipe

    def __new__(cls, current, retired, goal):
        if (type(current) is not Resident or type(retired) is not Resident or current is retired
                or type(goal) is not Recipe or type(current.key) is not Recipe
                or type(retired.key) is not Recipe or current.key.device != goal.device
                or retired.key.device != goal.device):
            raise ValueError("invalid preview banks")
        self = object.__new__(cls)
        for field, value in zip(Request.__slots__, (current, retired, goal, None)):
            object.__setattr__(self, field, value)
        return self


class Completion(NamedTuple):
    request: Request
    destination: Resident
    produced: Resident


def bake(ticket):
    # Capture the actual destination lease at submission. A completion
    # cannot obtain a different lease from the current UI when it returns.
    if type(ticket) is not Request or ticket._result is not None:
        raise ValueError("obsolete request")
    target = ticket.retired
    output, _ = replay(ticket.goal, target)
    object.__setattr__(ticket, "_result", output)
    return Completion(ticket, target, output)


class Preview:
    def __init__(self, current):
        self.current = current
        self.pending = None

    def prepare(self, retired, goal):
        self.pending = Request(self.current, retired, goal)
        return self.pending

    def publish(self, result):
        # Tickets and destination residents stand for pinned, non-recycled
        # identities. Equal DNA or equal prior bank bytes cannot replace them.
        ticket = self.pending
        if (ticket is None or type(result) is not Completion or result.request is not ticket
                or result.destination is not ticket.retired or self.current is not ticket.current
                or type(result.produced) is not Resident or result.produced is not ticket._result
                or result.produced.key != ticket.goal):
            raise ValueError("obsolete preview")
        self.current, self.pending = result.produced, None
        return self.current


class Creator(unittest.TestCase):
    def test_exact_canonical_lanes_and_corruption(self):
        half = Fraction(1, 2*32767)
        self.assertEqual(DNA.size, 256)
        self.assertEqual(Recipe(dna(half, 3*half, -half, -3*half)).controls, (0, 2, 0, -2))
        self.assertEqual(Recipe(dna(-1, 1)).controls, (-32767, 32767, 0, 0))
        for invalid in (True, float("nan"), float("inf"), 2, Fraction(-32768, 32767)):
            self.assertRaises(ValueError, dna, invalid)
        for offset in (0, 2, 4, 16, 32, 48, 72, 191, 240, 255):
            bad = bytearray(dna())
            bad[offset] ^= 1
            self.assertRaises(ValueError, Recipe, bytes(bad))
        self.assertRaises(ValueError, Recipe, dna()[:64]+b"\x00\x80"+dna()[66:])
        self.assertRaises(ValueError, Recipe, bytearray(dna()))
        self.assertRaises(ValueError, Recipe, dna()[:-1])
        self.assertRaises(ValueError, Recipe, dna(), rig=True)

    def test_weighted_canonical_parent_edits(self):
        # Identical parent seeds with different saved edits must remain distinct.
        lane = Fraction(1, 32767)
        left = Recipe(dna(-1, -lane, lane, 1))
        right = Recipe(dna(1, -2*lane, lane, -1))
        for w in (0, 1, 32767, 32768, 32769, 65535, 65536):
            expected = dna(*(Fraction((65536-w)*x + w*y, 65536*32767)
                             for x, y in zip(left.controls, right.controls)), seed=31)
            self.assertEqual(weighted(left, right, w, 31), expected)
            self.assertEqual(weighted(right, left, 65536-w, 31), expected)
        self.assertEqual(Recipe(weighted(left, right, 32768, 31)).controls, (0, -2, 1, 0))
        self.assertRaises(ValueError, weighted, left, replace(right, cook=1 << 32), 0, 31)
        for bad in (-1, 65537, False, 0.5):
            self.assertRaises(ValueError, weighted, left, right, bad, 31)

    def test_two_alternating_banks(self):
        for ml in (True, False):
            base = Recipe(dna(), ml)
            old, first = replay(base)
            recent, second = replay(replace(base, blob=dna(1)))
            new = replace(base, blob=dna(1, -1))
            self.assertEqual(first, second)
            self.assertEqual(first, (18400, 312800 if ml else 441600, 1))
            # Wrong base: a current-relative patch to a retired bank fails.
            wrong = bytearray(old.image)
            oracle = full(new)
            for a, b in ranges(new, recent.key)[1]:
                wrong[a:b] = oracle[a:b]
            self.assertNotEqual(bytes(wrong), oracle)
            patched, paid = replay(new, old)
            self.assertEqual(patched.image, oracle)
            self.assertEqual(paid, (1443 if ml else 1441, 12972 if ml else 23056, 4))
            self.assertEqual(replay(old.key, old)[1], (0, 0, 0))
            # Structural/descriptors, even at unchanged DNA, can force a full bake.
            self.assertEqual(replay(new, old, descriptors=3)[1], first)
            self.assertEqual(replay(replace(base, cook=1), old)[1], first)
            self.assertEqual(replay(replace(base, rig=1), old)[1], first)
            self.assertEqual(replay(replace(base, wardrobe=1), old)[1], first)
            self.assertEqual(replay(replace(base, blob=dna(seed=8)), old)[1], first)
            self.assertEqual(recent.image, full(recent.key))

    def test_publication_identity(self):
        active, _ = replay(Recipe(dna()))
        previous, _ = replay(Recipe(dna(-1)))
        goal = Recipe(dna(1))
        self.assertRaises(ValueError, Request, active, active, goal)
        self.assertRaises(ValueError, Request, active, previous, replace(goal, device=1))
        preview = Preview(active)
        request = preview.prepare(previous, goal)
        output = bake(request)
        self.assertRaises(ValueError, preview.publish, output._replace(request=replace(request)))
        self.assertRaises(ValueError, preview.publish, output._replace(produced=previous))
        self.assertIs(preview.publish(output), output.produced)
        self.assertRaises(ValueError, preview.publish, output)
        self.assertEqual(active.image, full(active.key))

    def test_undo_and_identical_retired_banks_do_not_authorize_an_old_completion(self):
        active, _ = replay(Recipe(dna()))
        prior, _ = replay(Recipe(dna(-1)))
        other = replace(prior)
        goal = Recipe(dna(1))
        preview = Preview(active)
        old = bake(preview.prepare(prior, goal))
        preview.prepare(other, active.key)
        latest = preview.prepare(other, goal)
        fresh = bake(latest)
        self.assertEqual(old, fresh)
        for bad in (old, old._replace(request=latest), fresh._replace(destination=active)):
            self.assertRaises(ValueError, preview.publish, bad)
            self.assertIs(preview.current, active)
            self.assertIs(preview.pending, latest)
        self.assertIs(preview.publish(fresh), fresh.produced)

    def test_price_and_order(self):
        old, _ = replay(Recipe(dna()))
        new = replace(old.key, blob=dna(-1))
        # A second full bank fits, before other charges. The split bank is the
        # ML default because it needs 47% less memory and upload.
        self.assertEqual((ML_SPARE, ML_SPARE - old.key.size), (534_208, 221_408))
        self.assertEqual(replay(new, old, ML_SPARE)[0].image, full(new))
        self.assertEqual(100 - round(100 * (4*DIRECTORY_ROW.size + 9*N) / old.key.size), 47)
        self.assertRaises(ValueError, replay, new, old, old.key.size-1)
        self.assertRaises(ValueError, replay, new, old, descriptors=0)
        for invalid in (replace(old, readers=1), replace(old, shared=True),
                        replace(old, image=old.image[:-4])):
            self.assertRaises(ValueError, replay, new, invalid)
        self.assertRaises(ValueError, replay, replace(new, device=1), old)
        patched, paid = replay(new, old, old.key.size)
        self.assertEqual(patched.image, full(new))
        self.assertEqual(paid, (1043, 9372, 4))
        self.assertEqual(old.image, full(old.key))

    def test_independently_pinned_planes(self):
        active, _ = replay(Recipe(dna()))
        active = replace(active, readers=2, shared=True)
        key = replace(active.key, blob=dna(1, -1, 1))
        self.assertRaises(ValueError, split, key, active, ML_SPARE)
        self.assertRaises(ValueError, split, key, active, 165663, True)
        for change in (dict(cook=1), dict(rig=1), dict(wardrobe=1), dict(device=1),
                       dict(blob=dna(1, 0, 0, 1)), dict(mobile=False)):
            self.assertRaises(ValueError, split, replace(key, **change), active, ML_SPARE, True)
        added = split(key, active, ML_SPARE, True)
        self.assertEqual((len(added), ML_SPARE-len(added)), (165664, 368544))
        # Read the logical image through all four absolute plane addresses.
        arena = active.image+added
        projected = bytearray()
        for k, (plane, base, count, stride) in enumerate(DIRECTORY_ROW.iter_unpack(added[:64])):
            self.assertEqual(plane, k+1)
            self.assertEqual((4*base) % 16, 0)
            end = 4*(base+count*stride)
            self.assertLessEqual(end, len(arena))
            if k in (1, 2):
                self.assertLessEqual(end, len(active.image))
            else:
                self.assertGreaterEqual(4*base, len(active.image)+64)
            projected += arena[4*base:end]
        self.assertEqual(bytes(projected), full(key))
        self.assertEqual(active.image, full(active.key))

    def test_signed_overlap_outline_and_dense(self):
        for ml in (True, False):
            resident, _ = replay(Recipe(dna(1, 1), ml))
            for controls in [(-1, -1, 1), (1, 0, -1), (0, 0, 0, 1),
                             (Fraction(8, 32767), Fraction(-24, 32767), 0, 1)]:
                key = Recipe(dna(*controls), ml)
                resident, cost = replay(key, resident)
                self.assertEqual(resident.image, full(key))
                if controls == (0, 0, 0, 1):
                    self.assertEqual(cost, (N, 165600 if ml else 294400, 2 if ml else 1))

    def test_character_uniform_and_dense_outline_banks(self):
        # The 128 B row at @binding(26) carries appearance fields only. Stature and limb
        # controls rebuild the rest pose and palette on the CPU. 96 DA heroes fit 16 KiB.
        from pathlib import Path
        d22 = (Path(__file__).resolve().parents[1] / "subsystems" / "03-living-world"
               / "m7-d22-character-studio-ruri-mascot.md").read_text(encoding="utf-8")
        self.assertEqual(128 + 96 * 128, 12_416)
        self.assertLess(12_416, 16 * 1024)
        self.assertIn("12,416 B", d22)
        self.assertIn("L6_SKINNING", d22)
        # Sparse <=50% crease-capped default, dense oct16 mode, and the retired dense oct12 control.
        header = 4 * DIRECTORY_ROW.size
        sparse_ml = header + N * 8 + (N // 2) * 2
        dense_oct12_ml = header + N * 8 + (N * 3) // 2
        dense_oct16_ml = header + N * 8 + N * 2
        self.assertEqual((sparse_ml, dense_oct12_ml, dense_oct16_ml), (165_664, 174_864, 184_064))
        self.assertEqual((N * 8, N * 2, header), (147_200, 36_800, 64))
        self.assertEqual(dense_oct16_ml % 4, 0)
        self.assertEqual((ML_SPARE - dense_oct12_ml, ML_SPARE - dense_oct16_ml), (359_344, 350_144))
        # The v1 morph slab left 192,704 B. The dense bank fits there as well.
        self.assertEqual(192_704 - dense_oct16_ml, 8_640)
        self.assertIn("165,664 B", d22)
        self.assertIn("174,864 B", d22)
        # Exact bit-packed 12-bit octahedral (oct12) roundtrip: 2 corners -> 3 bytes.
        for a, b in ((0, 0), (4095, 0), (0, 4095), (0xABC, 0xDEF), (2048, 1365)):
            packed = (a | (b << 12)).to_bytes(3, "little")
            word = int.from_bytes(packed, "little")
            self.assertEqual((word & 0xFFF, (word >> 12) & 0xFFF), (a, b))

    def test_dense_oct16_normals_stay_within_one_degree(self):
        def fold(x, y):
            return ((1 - abs(y)) * math.copysign(1, x), (1 - abs(x)) * math.copysign(1, y))

        def encode(v):
            total = sum(map(abs, v))
            x, y = v[0] / total, v[1] / total
            if v[2] < 0:
                x, y = fold(x, y)
            return Struct("<2b").pack(round(x * 127), round(y * 127))

        def decode(data):
            x, y = (q / 127 for q in Struct("<2b").unpack(data))
            z = 1 - abs(x) - abs(y)
            if z < 0:
                x, y = fold(x, y)
            return unit((x, y, z))

        def unit(v):
            length = math.sqrt(sum(c * c for c in v))
            return tuple(c / length for c in v)

        rng, worst = Random(5024), 0.0
        for _ in range(100_000):
            normal = unit([rng.gauss(0, 1) for _ in range(3)])
            chord = math.dist(normal, decode(encode(normal)))
            worst = max(worst, math.degrees(2 * math.asin(min(1.0, chord / 2))))
        self.assertLess(worst, 1.0)
        for axis in range(3):
            for sign in (1, -1):
                normal = tuple(float(sign * (i == axis)) for i in range(3))
                self.assertEqual(tuple(map(abs, decode(encode(normal)))), tuple(map(abs, normal)))


if __name__ == "__main__":
    unittest.main()
