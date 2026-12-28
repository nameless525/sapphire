"""ML legacy triangle-list conversion. Synthetic byte and lifetime controls, no GPU timings.

The original M6 mesh pool binds one Uint32 buffer. A saving here requires new
independently backed final buffers, not freed space in that retained buffer.
Each row keeps both the full logical asset charge and the original draw order.
"""
from array import array
import sys
import unittest
from pathlib import Path

if __package__:
    from . import test_m7_campaign_peak as campaign
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_campaign_peak as campaign

MIB, PAGE = campaign.MIB, campaign.PAGE
SLOTS = 80
VERTICES = 1 << 15
LOD0, LOD1, LOD2 = 6 * VERTICES, 3 * VERTICES, 6 * 4096
WIDE = (LOD0 + LOD1 + LOD2) * 4
NARROW = (LOD0 + LOD1 + LOD2) * 2
SLOT = VERTICES * (8 + 8 + 8) + WIDE + 32 * 1024
# Extra charges independent of the campaign's bounded queue and staging ring.
# One serial conversion, two full touched page-aligned source extents, 64 KiB
# scratch, and 3 generations x 80 x 256 B of routing and retirement metadata.
SOURCE = 2 * SLOT
WORK = 4 * PAGE
META = 4 * PAGE


def topology(columns):
    """Closed 256 x 128 grid. Use 128- and 32-column prefixes."""
    if type(columns) is not int or columns not in (32, 128, 256):
        raise ValueError("unsupported grid")

    def vertex(x, y):
        x = (x % columns) * (256 // columns)
        y %= 128
        if x % 2:
            return VERTICES // 2 + y * 128 + x // 2
        if x % 8:
            return 4096 + y * 96 + 3 * (x // 8) + (x % 8) // 2 - 1
        return y * 32 + x // 8

    indices = array("I")
    for y in range(128):
        for x in range(columns):
            a, b = vertex(x, y), vertex(x + 1, y)
            c, d = vertex(x, y + 1), vertex(x + 1, y + 1)
            indices.extend((a, b, c, b, d, c))
    return indices


def upload(source, prefix, topology_name="TriangleList"):
    """Oracle for one verified contiguous LOD. No index rebasing or vertex changes."""
    if (topology_name != "TriangleList" or not isinstance(source, array)
            or source.typecode != "I" or source.itemsize != 4
            or len(source) % 3 or not source or type(prefix) is not int or not 0 < prefix <= 1 << 24
            or max(source) >= min(prefix, 65535)):
        raise ValueError("use original route or reject invalid input")
    # The bytearray stands for the committed destination. Copy only initialized
    # words. For odd triangle counts the last half-word is outside the draw.
    result = bytearray((len(source) + 1) // 2 * 4)
    destination = memoryview(result)
    chunk = array("H", [0]) * (WORK // 2)
    if chunk.itemsize != 2:
        raise ValueError("unsupported width")
    raw = memoryview(chunk).cast("B")
    for start in range(0, len(source), len(chunk)):
        count = min(len(source) - start, len(chunk))
        for i in range(count):
            chunk[i] = source[start + i]
        if sys.byteorder == "big":
            chunk.byteswap()
        destination[2*start:2*(start + count)] = raw[:2*count]
    return result


def peak(*, converted=SLOTS, old_lists=0, old_targets=0, shared=False,
         clips=False, extra_pins=0, queue="bounded"):
    """Retain the backed main pass, 45 MiB of WL4a and the 400/603 charge.

    old_lists counts live wide IBs for already converted slots. Unconverted
    slots are paid at full width. Unchanged vertices stay in the same allocation.
    extra_pins retains both source extents of each delayed job in addition to
    the active one. Other changing resources require their own separate charge.
    """
    if (any(type(n) is not int for n in (converted, old_lists, old_targets, extra_pins))
            or not 0 <= old_lists <= converted <= SLOTS or not 0 <= old_targets <= 2
            or not 0 <= extra_pins <= 2):
        raise ValueError("invalid generation count")
    if (type(shared) is not bool or type(clips) is not bool
            or type(queue) is not str or queue not in ("bounded", "full", "both")):
        raise ValueError("invalid placement")
    row, = (r for r in campaign.placements() if r.old == old_targets and not r.memoryless
            and r.geometry == 45 and r.queue == queue and r.textures == 400
            and r.shared == shared and r.clip_copy == clips)
    # The campaign placement has already reconciled the distinct 32 MiB
    # stream against WL4a. Change only the other 160 MiB of the mesh budget.
    views = []

    def add(name, length, generation=1):
        if length:
            views.append(campaign.View(name, generation, 0, campaign.pages(length)))

    add("unchanged vertices and all other payload", SLOTS * (SLOT - WIDE))
    add("wide", (SLOTS - converted) * WIDE)
    add("narrow", converted * NARROW)
    add("wide", old_lists * WIDE, 0)
    add("conversion", WORK)
    add("manifest and retirements", META)
    for generation in range(extra_pins + 1):
        add("stored source", SLOT, generation)
        add("checked archive", SLOT, generation)
    return row.peak - SLOTS * SLOT + campaign.backing(views)


class GeometryCapacity(unittest.TestCase):
    def test_index_fetch_identity_at_all_levels(self):
        # Verify every index, winding, order, prefix and submesh boundary.
        levels = [topology(c) for c in (256, 128, 32)]
        self.assertEqual(tuple(map(len, levels)), (LOD0, LOD1, LOD2))
        data = bytearray()
        original = array("I")
        for level, prefix in zip(levels, (VERTICES, VERTICES // 2, 4096)):
            self.assertEqual(set(level), set(range(prefix)))
            data.extend(upload(level, prefix))
            original.extend(level)
        self.assertEqual(len(data), NARROW)
        restored = array("H")
        restored.frombytes(data)
        if sys.byteorder == "big":
            restored.byteswap()
        self.assertEqual(array("I", restored), original)
        for first, count in ((0, 3), (3, LOD0-3), (LOD0, LOD1), (LOD0 + LOD1, LOD2)):
            self.assertEqual(original[first:first+count], restored[first:first+count])

    def test_partial_word_and_ineligible_lists(self):
        self.assertEqual(upload(array("I", (1, 2, 65534)), 65535),
                         b"\x01\0\x02\0\xfe\xff\0\0")
        for data, prefix, mode in (((0, 1, 2), 3, "TriangleStrip"),
                                   ((0, 1, 2), 2, "TriangleList"),
                                   ((0, 1, 65535), 65536, "TriangleList"),
                                   ((0, 1, 65536), 65537, "TriangleList"),
                                   ((0, 1), 2, "TriangleList")):
            with self.assertRaises(ValueError):
                upload(array("I", data), prefix, mode)

    def test_verified_counts_and_receipt_flags(self):
        self.assertRaises(ValueError, topology, 32.0)
        for prefix in (True, 1.5, 3.0, None, 0, (1 << 24) + 1):
            self.assertRaises(ValueError, upload, array("I", (0, 0, 0)), prefix)
        for source in ((0, 1, 2), array("H", (0, 1, 2)), array("I")):
            self.assertRaises(ValueError, upload, source, 3)
        for options in (dict(shared=1), dict(clips=0.0), dict(queue="other")):
            self.assertRaises(ValueError, peak, **options)

    def test_queue_overlap_keeps_the_shared_boot_lease(self):
        # An undrained backlog still owns 64 MiB. Once the bounded host
        # drains, its four boot pages remain charged in the full route.
        both = peak(queue="both")
        self.assertEqual(both - peak(), 64 * MIB)
        self.assertEqual(both - peak(queue="full"), (63 - 4) * PAGE)
        self.assertGreater(both, campaign.COMFORT)

    def test_disjoint_legacy_ranges_and_hidden_charges(self):
        self.assertEqual((WIDE, NARROW, SLOT), (1277952, 638976, 2 * MIB))
        self.assertEqual(SLOTS * SLOT + 32 * MIB, 192 * MIB)
        self.assertEqual(SLOTS * (WIDE - NARROW), 48 * MIB + 3 * MIB // 4)
        self.assertGreaterEqual(META, 3 * SLOTS * 256)
        self.assertEqual(WORK + META + SOURCE, 4325376)
        self.assertEqual(peak(converted=0), 1479190810 + 4325376)
        self.assertEqual(peak(), 1432398106)
        self.assertEqual(peak() - peak(shared=True), 32 * MIB)
        self.assertEqual(peak(clips=True) - peak(), 32 * MIB)
        self.assertGreater(peak(clips=True), campaign.COMFORT)
        self.assertLess(peak(shared=True, clips=True), campaign.COMFORT)

    def test_peak_during_conversion_and_retirement(self):
        # Count the whole new IB while a single old IB and both sources live.
        # Demand an actual release before counting a reclaimed range.
        baseline = peak(converted=0)
        serial = [peak(converted=n, old_lists=1) for n in range(1, SLOTS+1)]
        self.assertEqual(max(serial), baseline + NARROW)
        self.assertEqual(peak(old_lists=SLOTS), baseline + SLOTS * NARROW)
        for old in range(3):
            delta = old * 56885248
            self.assertEqual(peak(old_targets=old), peak() + delta)
            self.assertEqual(peak(old_targets=old, old_lists=old, extra_pins=old),
                             peak() + delta + old * (WIDE + SOURCE))
        self.assertGreater(peak(old_targets=2, old_lists=SLOTS), campaign.GUARD)
        self.assertLess(peak(old_targets=2, old_lists=2, extra_pins=2), campaign.GUARD)
        # One predecessor fits comfort only once its wide list or extra pair retires.
        self.assertGreater(peak(old_targets=1, old_lists=1, extra_pins=1, shared=True), campaign.COMFORT)
        self.assertLess(peak(old_targets=1, old_lists=1, shared=True), campaign.COMFORT)
        self.assertGreater(peak(old_targets=2, old_lists=2, extra_pins=2, shared=True), campaign.COMFORT)
        with self.assertRaises(ValueError):
            peak(converted=1, old_lists=2)

    def test_conversion_thresholds_and_delayed_sources(self):
        # Count certified slots, not just the nominal number of assets.
        self.assertGreater(peak(converted=36), campaign.COMFORT)
        self.assertLess(peak(converted=37), campaign.COMFORT)
        self.assertEqual(peak(converted=1, old_lists=1), 1484155162)
        for old, independent, shared in ((0, 1432398106, 1398843674),
                                         (1, 1494755610, 1461201178),
                                         (2, 1557113114, 1523558682)):
            options = dict(old_targets=old, old_lists=old, extra_pins=old)
            self.assertEqual(peak(**options), independent)
            self.assertEqual(peak(shared=True, **options), shared)
        one = dict(old_targets=1, extra_pins=1, shared=True)
        self.assertGreater(peak(converted=79, **one), campaign.COMFORT)
        self.assertEqual(campaign.COMFORT - peak(**one), 9138)
        self.assertEqual(peak(old_lists=1, **one) - campaign.COMFORT, 1268814)
        unsplit = dict(old_targets=2, old_lists=SLOTS, extra_pins=2)
        self.assertEqual(peak(**unsplit) - campaign.GUARD, 46180634)
        self.assertEqual(peak(shared=True, **unsplit) - campaign.GUARD, 12626202)


if __name__ == "__main__":
    unittest.main()
