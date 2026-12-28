"""Conditional ML texture controls, without a production duplicate-rate assumption.

Quote a synthetic saturation test separately from the source census. The R8
shape uses one pinned M5 standalone allocation as a stress input. Require
actual cooked bytes, allocator increments and reader/fence traces on device.
"""
from functools import lru_cache
from itertools import islice
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import m7_headroom as headroom, m7_metal as metal, test_m7_asset_epoch as assets, test_m7_campaign_peak as ml
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_headroom as headroom
    import m7_metal as metal
    import test_m7_asset_epoch as assets
    import test_m7_campaign_peak as ml


MIB, PAGE = ml.MIB, ml.PAGE
COUNT, PIXELS, HEADER = 798, 1024 * 512, 1024
POOL = 400 * MIB
REST = POOL - COUNT * PIXELS  # all KTX2 headers plus the other texture payload
META = ml.pages(3 * COUNT * 256) * PAGE
# Three jobs can each retain both verified sources. One serial comparison.
# Require mapped inputs within 33 pages each. Larger or copied inputs need
# separate credit including alignment, verification and the decoded mirror.
SOURCES = 3 * 2 * ml.pages(PIXELS + HEADER) * PAGE
WORK = 2 * 65536
R8, ASTC = "R8Unorm", "ASTC_6x6_sRGB"


@lru_cache(maxsize=1)
def allocated():
    name = "apple_m5.csv"
    sample = metal.survey(metal.checked(metal.HERE / name, metal.PINS[name]))["ui_pages"]
    # Borrow the descriptor only. The assets here are immutable single-channel
    # threshold maps, not UI pages or writable atlas ranges.
    if (sample.descriptor != ("2D", R8, "1024", "512", "1", "1", "1", "1", "ShaderRead", "Private")
            or sample.logical != PIXELS or sample.allocated < PIXELS):
        raise ValueError("wrong texture receipt")
    return sample.allocated


class Quote(NamedTuple):
    physical: int
    live: int

    @property
    def delta(self):
        return self.physical - POOL

    @property
    def layout_ok(self):
        return self.physical * 100 < self.live * 108


def quote(pairs, retained=0):
    """Signed byte change to the 400 MiB physical row. Never reduce logical caps.

    Each verified disjoint pair replaces two *independent* GPU allocations
    by one. Retained is the number of superseded physical owners still live.
    Count no stale copy, duplicate or metadata in the useful-payload floor.
    """
    if (type(pairs) is not int or type(retained) is not int
            or not 0 <= retained <= pairs <= COUNT // 2):
        raise ValueError("unproved pair or retention count")
    owners = COUNT - pairs + retained
    return Quote(owners * allocated() + REST + META + SOURCES + WORK, (COUNT - pairs) * PIXELS)


class Mip(NamedTuple):
    parent: str
    generation: int
    level: int
    data: bytes


class Image(NamedTuple):
    # Verified signed fixture subresources. Immutable ownership and frozen
    # bindings must hold through the last host reader AND submission fence.
    key: str
    generation: int
    epoch: int
    fmt: str
    width: int
    height: int
    mips: tuple
    swizzle: str
    orientation: str = "top-left"
    immutable: bool = True


def validate(image):
    if (type(image) is not Image or len(image) != len(Image._fields)
            or type(image.key) is not str or not image.key
            or any(type(n) is not int or not 0 < n < 1 << 64
                   for n in (image.generation, image.epoch, image.width, image.height))
            or type(image.fmt) is not str or image.fmt not in (R8, ASTC)
            or type(image.swizzle) is not str or type(image.orientation) is not str
            or image.orientation != "top-left" or image.immutable is not True
            or type(image.mips) is not tuple):
        raise ValueError("unverified texture")
    w, h = image.width, image.height
    if image.fmt == R8:
        if (w, h, image.swizzle, len(image.mips)) != (1024, 512, "R101", 1):
            raise ValueError("mask shape")
    elif (w != h or w not in (132, 264, 528, 1056) or image.swizzle != "RGBA"
          or len(image.mips) != w.bit_length()):
        raise ValueError("unsupported J4 shape")
    for level, mip in enumerate(image.mips):
        n = w*h if image.fmt == R8 else 16 * ((w+5)//6) * ((h+5)//6)
        if (type(mip) is not Mip or len(mip) != 4
                or type(mip.parent) is not str or type(mip.generation) is not int
                or type(mip.level) is not int or mip[:3] != (image.key, image.generation, level)
                or type(mip.data) is not bytes or len(mip.data) != n):
            raise ValueError("wrong parent, level or extent")
        w, h = max(1, w//2), max(1, h//2)


def matching_view(owner, guest):
    """Base mip of a complete native view, or None. No partial physical cuts."""
    validate(owner)
    validate(guest)
    if (owner.key == guest.key or owner.epoch != guest.epoch
            or owner.fmt != guest.fmt or owner.swizzle != guest.swizzle):
        return None
    first = len(owner.mips) - len(guest.mips)
    if first < 0 or (owner.width >> first, owner.height >> first) != (guest.width, guest.height):
        return None
    for left, right in zip(owner.mips[first:], guest.mips):
        if left.data != right.data:
            return None
    return first


def mask(index, data):
    key = f"mask-{index}"
    return Image(key, 1, 1, R8, 1024, 512, (Mip(key, 1, 0, data),), "R101")


def mask_pairs(matches):
    """Generate one fully checked pair at a time. No retained image catalogue."""
    quote(matches)
    # Three pairs of source leases are budgeted even with synchronous reads.
    for i in range(COUNT // 2):
        row = bytes(range(256))*4
        first = i.to_bytes(2, "little") + row[2:]
        a = first + row*511
        b = first + row*510 + (row if i < matches else row[:-1] + b'\0')
        yield mask(2*i, a), mask(2*i+1, b)


def price_pairs(groups):
    """Assign backing before upload. Only byte-verified pairs share a handle."""
    records = []
    groups = iter(groups)
    for i, pair in enumerate(islice(groups, COUNT // 2 + 1)):
        if i >= COUNT // 2 or type(pair) is not tuple or len(pair) != 2:
            raise ValueError("invalid pair manifest")
        a, b = pair
        matched = matching_view(a, b) == 0
        if (a.fmt, b.fmt, a.epoch, b.epoch, a.generation, b.generation) != (R8, R8, 1, 1, 1, 1):
            raise ValueError("wrong mask population")
        for image, physical in ((a, a), (b, a if matched else b)):
            identity = f"{image.key}:{image.generation}"
            owner = f"{physical.key}:{physical.generation}"
            records.append(assets.Asset(identity, assets.TEXTURE, PIXELS + HEADER,
                                        ((owner, allocated()),)))
    if len(records) != COUNT or len({r.key for r in records}) != COUNT:
        raise ValueError("missing or repeated binding")
    return records


def chain(key, side):
    # Synthetic packed bytes, no ASTC encoder or GPU sampling claim.
    mips = []
    for level in range(side.bit_length()):
        width = side >> level
        body = bytes([width % 251]) * (16 * ((width+5)//6)**2)
        mips.append(Mip(key, 1, level, body))
    return Image(key, 1, 1, ASTC, side, side, tuple(mips), "RGBA")


def over(peak):
    """Bytes above the comfort line of one memory case."""
    return peak - ml.COMFORT


class TextureCapacity(unittest.TestCase):
    def test_gaps_belong_to_named_memory_cases(self):
        routes = headroom.matrix()
        self.assertEqual(over(routes["extended"]["worst"]), 89562190)
        self.assertEqual(over(routes["extended_one_delayed"]["worst"]), 95034446)
        backed = [r.peak for r in ml.placements() if r.tier_ok and r.geometry_ok and not r.memoryless
                  and not r.shared and not r.clip_copy and r.old == 0 and r.queue == "bounded"]
        self.assertEqual([over(p) for p in backed], [19258446])

        def extended(pages, lists=None):
            extra = pages*ml.PAGE
            row = max((r for r in ml.placements(extra=extra) if r.tier_ok and r.geometry_ok),
                      key=lambda r: r.peak)
            return headroom.assess(row, trace=headroom.ordered(row, extended=True), extended=True,
                                   lists=lists, extra=extra).peak

        # All 80 wide lists and two extra source pairs, then the joint opening
        # trial of m7-headroom.md with its three control pages.
        self.assertEqual(over(extended(0, headroom.Lists(80, 80, 2))), 200186958)
        self.assertEqual((over(extended(3)), ml.GUARD - extended(3)), (136404046, 14276326))

    def test_thresholds_against_original_charge(self):
        self.assertEqual(allocated(), 540672)
        self.assertEqual((REST, META, SOURCES, WORK), (MIB, 622592, 3244032, 131072))
        self.assertEqual(quote(0).delta, 17072128)
        for gap, minimum in ((0, 32), (19258446, 68), (89562190, 198),
                             (95034446, 208), (136404046, 284)):
            self.assertGreater(quote(minimum-1).delta + gap, 0)
            self.assertLessEqual(quote(minimum).delta + gap, 0)
            self.assertEqual(quote(minimum, 1).delta, quote(minimum-1).delta)
        self.assertEqual(quote(399).delta + 200186958, 1530958)
        for pairs in range(400):
            self.assertTrue(quote(pairs).layout_ok)
            self.assertEqual(quote(pairs, pairs).delta, quote(0).delta)
        for pair in ((1, 2), (True, 0), (3, False), (1.0, 0), (400, 0), (0, -1)):
            with self.assertRaises(ValueError):
                quote(*pair)

    def test_logical_cap_and_physical_assignment_are_independent(self):
        records = price_pairs(mask_pairs(208))
        server = assets.Server()
        # Each batch fits the backlog. Uploads still need frame credit.
        for i in range(0, COUNT, 2):
            ticket = server.apply(server.budget, *records[i:i+2], tier="ML" if not i else None)
            self.assertTrue(server.event(ticket, "complete"))
        rest = POOL - COUNT*(PIXELS + HEADER)
        self.assertEqual(rest, 231424)
        ticket = server.apply(server.budget, assets.Asset("other", assets.TEXTURE, rest, (("rest", REST),)))
        self.assertTrue(server.event(ticket, "complete"))
        pools, backlog, physical = assets.account(server.leases)
        self.assertEqual((pools, backlog), ({assets.TEXTURE: POOL}, 0))
        self.assertEqual(physical + META + SOURCES + WORK, quote(208).physical)
        # Even another byte on the same backing would exceed the logical cap.
        with self.assertRaisesRegex(ValueError, "pool"):
            server.apply(server.budget, assets.Asset("next", assets.TEXTURE, 1, records[0].allocations))
        self.assertEqual(quote(208).delta, -95387648)
        self.assertFalse(quote(208, 208).layout_ok)

    def test_pairs_cannot_fund_a_transition_before_retirement(self):
        # Keeping an old, independent physical copy of the same logical
        # generation consumes one additional receipt until its last fence.
        self.assertTrue(quote(208, 18).layout_ok)
        self.assertFalse(quote(208, 19).layout_ok)
        self.assertEqual(quote(208, 208).physical, quote(0).physical)
        self.assertEqual(quote(208, 1).physical - quote(208).physical, 540672)
        self.assertGreater(quote(208, 1).delta + 95034446, 0)
        self.assertLessEqual(quote(208).delta + 95034446, 0)
        # At a full logical cap a new logical generation still needs independent
        # admission even if its bytes happen to match. Release no physical
        # credit merely because a new handle exists.
        for pairs in (0, 399):
            rows = price_pairs(mask_pairs(pairs))
            physical = assets.unique(entry for row in rows for entry in row.allocations)
            self.assertEqual(len(physical), COUNT - pairs)
            self.assertEqual(sum(physical.values()) + REST + META + SOURCES + WORK,
                             quote(pairs).physical)
        pair = next(mask_pairs(1))
        with self.assertRaises(ValueError):
            price_pairs([pair] * (COUNT // 2))
        with self.assertRaises(ValueError):
            price_pairs([pair])

    def test_mip_view_and_failed_equivalence(self):
        tail = chain("tail", 132)
        for side in (132, 264, 528, 1056):
            parent = chain("parent", side)
            self.assertEqual(matching_view(parent, tail), len(parent.mips)-8)
            if side > 132:
                self.assertIsNone(matching_view(tail, parent))
            self.assertIsNone(matching_view(tail, tail))
            self.assertIsNone(matching_view(parent, tail._replace(epoch=2)))
            for i, mip in enumerate(tail.mips):
                changed = mip._replace(data=mip.data[:-1] + bytes([mip.data[-1]^1]))
                self.assertIsNone(matching_view(parent, tail._replace(
                    mips=tail.mips[:i]+(changed,)+tail.mips[i+1:])))
        for side in (258, 516, 1026):
            with self.assertRaisesRegex(ValueError, "J4"):
                matching_view(chain("legacy", side), tail)
        for bad in (tail._replace(immutable=False), tail._replace(orientation="flipped"),
                    tail._replace(swizzle="BGRA"), tail._replace(generation=True),
                    tail._replace(mips=tail.mips[1:]),
                    tail._replace(mips=(tail.mips[0]._replace(parent="wrong"),)+tail.mips[1:]),
                    tail._replace(mips=(tail.mips[0]._replace(level=False),)+tail.mips[1:]),
                    tail._replace(mips=(tail.mips[0]._replace(data=bytearray(7744)),)+tail.mips[1:])):
            with self.assertRaises(ValueError):
                matching_view(parent, bad)

    def test_whole_native_chain_stays_charged_until_last_lease(self):
        # No measured mobile receipt for this J4 shape. Use page-rounded
        # payload as a synthetic object only, never in the R8 savings.
        parent, tail = chain("full", 1056), chain("small", 132)
        self.assertEqual(matching_view(parent, tail), 3)
        size = sum(len(m.data) for m in parent.mips)
        small = sum(len(m.data) for m in tail.mips)
        receipt = (("GPU:1", ml.pages(size)*PAGE),)
        server = assets.Server()
        root = assets.Asset("full", assets.TEXTURE, small, receipt)
        levels = [assets.Asset(f"full:{m.level}", assets.LEVEL, len(m.data), receipt, (root,))
                  for m in parent.mips[:3]]
        wide = server.apply(None, *levels, tier="ML", pins=("reader", "fence"))
        self.assertTrue(server.event(wide, "complete"))
        narrow = server.apply(server.budget, assets.Asset("small", assets.TEXTURE, small, receipt),
                              pins=("reader", "fence"))
        self.assertTrue(server.event(narrow, "complete"))
        self.assertEqual(assets.account(server.leases), ({assets.TEXTURE: size + small}, 0,
                                                        receipt[0][1]))
        for event in ("retire", "reader", "fence"):
            server.event(wide, event)
        self.assertEqual(assets.account(server.leases), ({assets.TEXTURE: small}, 0, receipt[0][1]))
        # New generation receives fresh backing. It cannot overwrite a shared
        # tail in place. A failed publication keeps the old reader intact.
        replacement = assets.Asset("small:2", assets.TEXTURE, small, (("GPU:2", ml.pages(small)*PAGE),))
        union = receipt[0][1] + ml.pages(small)*PAGE
        server.pressure = union - 1
        with self.assertRaisesRegex(ValueError, "physical"):
            server.apply(server.budget, replacement)
        server.pressure = union
        next_ticket = server.apply(server.budget, replacement)
        self.assertTrue(server.event(next_ticket, "complete"))
        for event in ("retire", "fence", "fence"):
            server.event(narrow, event)
            self.assertEqual(assets.account(server.leases)[2], union)
        server.event(narrow, "reader")
        self.assertEqual(assets.account(server.leases)[2], ml.pages(small)*PAGE)


if __name__ == "__main__":
    unittest.main()
