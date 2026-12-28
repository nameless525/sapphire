"""A conditional physical reconciliation of the inherited ML reflection pool.

M6 185b06b48, crates/sapphire_assets/src/reflections.rs:143–185 (cube_at)
and sapphire_render/src/ambient/reflection_probes.rs:490–565,668–848.
Preserve the M6 ML output beside the independent RF1 stress charges. No
credit for another tier, a transferred renderer, or a smaller visible set.

Compile the exact 32-side outputs into *additional* signed .sreflect v1
assets. Keep the 64-side originals for MH. Select the ML assets before
loading. In particular, these costs cannot finance a live conversion of
the full 64-side bank. The model prices an admission ceiling rather than
claiming native allocation sizes.
"""
from math import isfinite
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_campaign_peak as ml
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_campaign_peak as ml


MIB, PAGE = ml.MIB, ml.PAGE
LOGICAL = 96*MIB
ENVELOPE = 4*PAGE
KEY = 6*32*32*8                  # six RGBA16Float faces
BAKED = 4*KEY
COMPOSED = 6*(32**2 + 16**2 + 8**2)*8
CELL_MAX = 1 << 18


class Bank(NamedTuple):
    name: str
    generation: int
    probes: int
    keys: int
    dims: tuple

    @property
    def count(self):
        return self.probes*self.keys

    @property
    def cells(self):
        x, y, z = self.dims
        return 2*x*y*z

    @property
    def pitch_bytes(self):
        x, y, z = self.dims
        return ((2*x + 255)//256)*256*y*z


# The three first rows are synthetic independent zones. The two W20 rows
# are a second, distinct pair of revisions of the five-probe nature zone.
# Its boxes plus half-metre fades span 1089 x 21 x 853 m. M6 doubles the
# initial one-metre side until the cell count fits in 2^18.
BANKS = tuple(Bank(name, 1, 10, keys, (128, 64, 32))
              for name, keys in (("A", 14), ("B", 14), ("C", 15))) + (
    Bank("W20", 1, 5, 8, (137, 3, 107)),
    Bank("W20", 2, 5, 8, (137, 3, 107)),
)
W20 = sum(b.count*KEY for b in BANKS if b.name == "W20")
# Five-output stress requires actual live older readers of the composed
# images and grids. M6 shows one set. A retained allocation alone does not
# establish a reader or pay for a legacy composition or draw pipeline.
LIVE = sum(b.count*KEY + b.probes*COMPOSED + 2*b.cells for b in BANKS)
RESIDENT = (LIVE*108 - 1)//(100*PAGE)*PAGE
# Pre-show archive only. Each probe's key texture occupies a whole number
# of pages. Round each CPU cell vector separately and reserve one extra
# host page per set for boxes, hours, view handles and generation records.
# All remaining native allocator and driver costs must fit under the cap.
KEYS_LIVE = sum(b.count*KEY + b.cells for b in BANKS)
KEYS_FLOOR = sum(b.count*KEY + (ml.pages(b.cells) + 1)*PAGE for b in BANKS)
KEYS_RESIDENT = (KEYS_LIVE*108 - 1)//(100*PAGE)*PAGE
SOURCES = sum(b.count*KEY + ENVELOPE for b in BANKS)
# Separate from the existing streaming host, mapped staging and queues.
# Three independent jobs each own a full key array for one probe, a
# pitched cell copy and four pages of proof/command/worker controls.
WORK = 3*(15*KEY + 2*CELL_MAX + 4*PAGE)


class Quote(NamedTuple):
    resident: int
    sources: int
    work: int
    retained: int

    @property
    def physical(self):
        return self.resident + self.sources + self.work + self.retained

    @property
    def delta(self):
        # Only against campaign pressure rows that explicitly booked BOTH.
        return self.physical - (LOGICAL + W20)


def quote(*, retained=0):
    """Signed delta to the independent campaign control, in bytes.

    Conditional on full measured residency <= RESIDENT, including all
    padding, views, bindings, uniforms, boxes and host state. Each signed
    uncompressed ML mapping, header and alignment must fit its SOURCES
    share. Any copies, old mappings, OS cache and previous-device backing
    outside these extents stay in retained until terminal release.
    """
    if type(retained) is not int or retained < 0:
        raise ValueError("invalid additional backing")
    return Quote(RESIDENT, SOURCES, WORK, retained)


def _lineup(banks, ml_fresh):
    if type(banks) is not tuple or len(banks) != len(BANKS) or ml_fresh is not True:
        raise ValueError("wrong route")
    for b in banks:
        if (type(b) is not Bank or len(b) != 5 or type(b.name) is not str
                or type(b.dims) is not tuple or len(b.dims) != 3
                or any(type(x) is not int for x in (b.generation, b.probes, b.keys, *b.dims))):
            raise ValueError("invalid receipt")
    if set(banks) != set(BANKS):
        raise ValueError("missing or stale receipt")
    if sum(b.count*BAKED + ENVELOPE for b in banks) > LOGICAL:
        raise BufferError("logical pool")


def keys_only(banks, *, resident, ml_fresh, unused=0):
    """Price only the uploaded keys and CPU cell vectors before any show.

    Require a fresh ML archive with no legacy output, GPU grid or draw.
    Keep all sources, upload workspace and logical charges. Check the
    transfer calendar separately. Supply the measured complete resident
    footprint and exclude stale/unobserved bytes from the payload peak.
    Hold the entire upper reservation even if the measurement is smaller.
    """
    _lineup(banks, ml_fresh)
    if any(type(n) is not int or n < 0 for n in (resident, unused)):
        raise ValueError("unpriced owner")
    if not KEYS_FLOOR <= resident <= KEYS_RESIDENT or resident*100 >= (KEYS_LIVE - unused)*108:
        raise BufferError("unknown or excessive archive placement")
    return Quote(KEYS_RESIDENT, SOURCES, WORK, 0)


def admit(banks, *, resident, backlog, uploads, ml_fresh, unused=0):
    """Upper bound for this exact fixture. No offline asset or timing proof.

    Retain all logical charges at the original 64-side size. Reserve the
    billing size of all five smaller delivered files for the read phase.
    Background work must already leave room for this batch. Each frame
    prices at most one probe and a grid per job before another admission.
    Unused bytes include any stale or unobserved bank payload. All physical
    owners must stay charged even where they cannot count as live payload.
    """
    _lineup(banks, ml_fresh)
    if any(type(n) is not int or n < 0 for n in (resident, backlog, uploads, unused)):
        raise ValueError("unpriced owner")
    if any(b.pitch_bytes > 2*CELL_MAX for b in banks):
        raise BufferError("cell staging")
    # At minimum each probe has a separate texture for all its keys,
    # each set a composed array and two cell tables. Keep controls inside
    # the upper bound, never claim a release from a hole in any array.
    floor = sum(b.count*KEY + (ml.pages(b.probes*COMPOSED) + 2*ml.pages(b.cells))*PAGE
                for b in banks)
    if not floor <= resident <= RESIDENT or resident*100 >= (LIVE - unused)*108:
        raise BufferError("unknown or excessive placement")
    if backlog + SOURCES > 64*MIB or uploads + WORK > 4*MIB:
        raise BufferError("transfer capacity")
    return quote()


F32 = Struct("<f")
HALF = Struct("<e")
PIXEL = Struct("<4e")


def project(cube):
    """Generate the exact existing ML key in face, row, column, RGBA order."""
    if type(cube) is not bytes or len(cube) != BAKED:
        raise ValueError("invalid cube")
    dst = bytearray(KEY)
    for face in range(6):
        for y in range(32):
            for x in range(32):
                first = ((face*64 + 2*y)*64 + 2*x)*8
                sums = [0.0]*4
                for offset in (0, 8, 64*8, 65*8):
                    rgba = PIXEL.unpack_from(cube, first + offset)
                    if rgba[3] > 1 or any(v < 0 or not isfinite(v) for v in rgba):
                        raise ValueError("invalid texel")
                    for channel, value in enumerate(rgba):
                        sums[channel] = F32.unpack(F32.pack(sums[channel] + value))[0]
                PIXEL.pack_into(dst, ((face*32 + y)*32 + x)*8, *(s*0.25 for s in sums))
    return bytes(dst)


class LiveAssets(unittest.TestCase):
    def test_pre_show_archive_only(self):
        self.assertEqual(KEYS_LIVE, 510*49152 + 3*524288 + 2*87954)
        self.assertEqual((KEYS_FLOOR, KEYS_RESIDENT), (26918912, 28950528))
        self.assertEqual(KEYS_RESIDENT, 1767*PAGE)
        self.assertLess(KEYS_RESIDENT*100, KEYS_LIVE*108)
        self.assertGreaterEqual((KEYS_RESIDENT + PAGE)*100, KEYS_LIVE*108)
        quote_at_cap = keys_only(BANKS, resident=KEYS_RESIDENT, ml_fresh=True)
        self.assertEqual(quote_at_cap, Quote(KEYS_RESIDENT, SOURCES, WORK, 0))
        self.assertEqual((quote_at_cap.physical, quote_at_cap.delta), (58327040, -46268416))
        self.assertEqual(keys_only(BANKS[::-1], resident=KEYS_FLOOR, ml_fresh=True), quote_at_cap)
        self.assertEqual(keys_only(BANKS, resident=KEYS_RESIDENT, ml_fresh=True, unused=10247),
                         quote_at_cap)
        # A stale CPU cell table remains committed even when unobserved.
        for unused in (10248, BANKS[-1].cells, KEY):
            with self.assertRaises(BufferError):
                keys_only(BANKS, resident=KEYS_RESIDENT, ml_fresh=True, unused=unused)
        for size in (KEYS_FLOOR - 1, KEYS_RESIDENT + 1, RESIDENT):
            with self.assertRaises(BufferError):
                keys_only(BANKS, resident=size, ml_fresh=True)

    def test_archive_receipt_required(self):
        options = dict(resident=KEYS_RESIDENT, ml_fresh=True)
        for bad in (-1, False, True, None, 1.0, float("nan")):
            for key in ("resident", "unused"):
                with self.assertRaises(ValueError):
                    keys_only(BANKS, **{**options, key: bad})
        for bad in (False, 1, "yes"):
            with self.assertRaises(ValueError):
                keys_only(BANKS, resident=KEYS_RESIDENT, ml_fresh=bad)
        for banks in (list(BANKS), BANKS[:-1], BANKS + (BANKS[0],),
                      BANKS[:-1] + (BANKS[-2],), BANKS[:-1] + (BANKS[-1]._replace(keys=8.0),)):
            with self.assertRaises(ValueError):
                keys_only(banks, **options)

    def test_charge_original_and_replacement_owners_once(self):
        self.assertEqual(sum(b.count for b in BANKS), 510)
        self.assertEqual(sum(b.probes for b in BANKS), 40)
        self.assertEqual(sum(b.count*BAKED + ENVELOPE for b in BANKS), LOGICAL - ENVELOPE)
        self.assertEqual((KEY, W20, COMPOSED), (49152, 3932160, 64512))
        self.assertEqual((BANKS[-1].cells, BANKS[-1].pitch_bytes), (87954, 164352))
        self.assertEqual((LIVE, RESIDENT, SOURCES, WORK), (31145544, 33636352, 25395200, 3981312))
        self.assertLess(RESIDENT*100, LIVE*108)
        self.assertGreaterEqual((RESIDENT + PAGE)*100, LIVE*108)
        trial = quote()
        self.assertEqual((trial.physical, trial.delta), (63012864, -41582592))
        self.assertEqual(quote(retained=trial.physical - trial.delta).delta, trial.physical)
        for bad in (-1, True, 1.0):
            with self.assertRaises(ValueError):
                quote(retained=bad)
        # All eligible pressure controls carry the original 96 MiB plus
        # exactly two W20 terms, independent of the queue and render proof.
        base = ml.placements()[0]
        self.assertEqual(base.peak + trial.delta, 1437608218)
        self.assertEqual(ml.COMFORT - (base.peak + trial.delta), 22324146)
        self.assertGreater(base.peak + quote(retained=SOURCES).delta, ml.COMFORT)
        self.assertGreater(base.peak + trial.delta + 64*MIB, ml.COMFORT)

    def test_missing_or_changed_receipts_and_transfer_limits(self):
        kw = dict(resident=RESIDENT, backlog=64*MIB - SOURCES, uploads=4*MIB - WORK, ml_fresh=True)
        self.assertEqual(admit(BANKS[::-1], **kw), quote())
        self.assertEqual(admit(BANKS, unused=773, **kw), quote())
        for lost in (774, KEY, BANKS[-1].cells):
            with self.assertRaises(BufferError):
                admit(BANKS, unused=lost, **kw)
        # Keeping four old grids and composed arrays without actual users
        # fails even at the minimum allocation with the largest set active.
        single_show = sum(b.probes*COMPOSED + b.cells for b in BANKS[1:])
        self.assertEqual(single_show, 3159844)
        with self.assertRaises(BufferError):
            admit(BANKS, unused=single_show, **{**kw, "resident": 31227904})
        for k in ("resident", "backlog", "uploads"):
            with self.assertRaises(BufferError):
                admit(BANKS, **{**kw, k: kw[k]+1})
        for bad in (False, 1):
            with self.assertRaises(ValueError):
                admit(BANKS, **{**kw, "ml_fresh": bad})
        last = BANKS[-1]
        for b in (BANKS[-2], last._replace(generation=True), last._replace(probes=5.0),
                  last._replace(dims=(1, 512, 512)), last._replace(keys=9)):
            with self.assertRaises(ValueError):
                admit(BANKS[:-1]+(b,), **kw)

    def test_bitwise_half_keys_and_rounding_order(self):
        # Every texel varies across the six faces. Multiples of 1/256 up
        # to 2 are exact in half, and these four-value sums are exact in f32.
        raw = b"".join(PIXEL.pack(f, x/256, y/256, (x+y)/256)
                       for f in range(6) for y in range(64) for x in range(64))
        expected = b"".join(PIXEL.pack(f, (2*x+0.5)/256, (2*y+0.5)/256, (2*x+2*y+1)/256)
                            for f in range(6) for y in range(32) for x in range(32))
        self.assertEqual(project(raw), expected)
        samples = (1729.0, 125.5, 5.894899368286133e-05, 4.947185516357422e-06)
        altered = bytearray(raw)
        for i, value in zip((0, 8, 512, 520), samples):
            HALF.pack_into(altered, i, value)
        self.assertEqual(HALF.unpack_from(project(bytes(altered)))[0], 463.5)
        self.assertEqual(HALF.unpack(HALF.pack(sum(samples)/4))[0], 463.75)
        for bad in (-1.0, 1.5, float("inf"), float("nan")):
            with self.assertRaises(ValueError):
                project(raw[:6] + HALF.pack(bad) + raw[8:])


if __name__ == "__main__":
    unittest.main()
