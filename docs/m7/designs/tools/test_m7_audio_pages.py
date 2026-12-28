"""Page and lifetime controls for D19 and D37, independent of device timings."""
from array import array
import heapq
import struct
import unittest

if __package__:
    from .test_m7_memory import KIB, PAGE, numbers, subsystem, table
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_memory import KIB, PAGE, numbers, subsystem, table


D19 = subsystem(19)


def align(size, granule=PAGE):
    return (size + granule - 1) // granule * granule


def queue_trial(count, code):
    """One complete transfer per slot. Start both full-depth rings near wrap."""
    width = array(code).itemsize
    if count <= 0 or count > 1 << (8 * width):
        raise ValueError("index does not fit")
    ready, heap, returned = (array(code, [0]) * count for _ in range(3))
    free = array(code, range(count))
    # Monotone cursors are independent of the stored element width.
    start = ((1 << 32) // count + 1) * count - 3
    for i in range(count):
        ready[(start + i) % count] = free[count - 1 - i]
    # Synthetic command keys sorted by index. Hold the first record until
    # every later record (including the urgent zero) has entered the heap.
    for i in range(count):
        index = ready[(start + i) % count]
        while i and heap[(i - 1) // 2] > index:
            heap[i] = heap[(i - 1) // 2]
            i = (i - 1) // 2
        heap[i] = index
    for i in range(count):
        returned[(start + i) % count] = heap[0]
        n, parent = count - i - 1, 0
        last = heap[n]
        while 2 * parent + 1 < n:
            j = 2 * parent + 1
            if j + 1 < n and heap[j + 1] < heap[j]:
                j += 1
            if last <= heap[j]:
                break
            heap[parent] = heap[j]
            parent = j
        heap[parent] = last
    for i in range(count):
        free[i] = returned[(start + i) % count]
    size = count * 128 + 4 * align(count * width, 128) + 8 * 128
    return list(free), size, align(size) // PAGE


class AudioPageTests(unittest.TestCase):
    def test_packed_control_and_independent_locale_banks(self):
        caption = 64 * 32 + 14_336
        control = 2304 + 1792
        self.assertEqual(caption, PAGE)
        for slots, limits in ((10, (60, 104, 116)), (7, (48, 80, 92))):
            bank = slots * 4096 + control
            logical = [caption + bank, caption + 2 * bank, caption + 2 * bank + 12 * KIB]
            self.assertEqual(logical, [n * KIB for n in limits])
            packed = [align(n) // KIB for n in logical]
            self.assertIn("/".join(map(str, packed)) + " KiB", D19)
            d37 = subsystem(37)
            self.assertIn(".sloc v3.1", d37)
            self.assertIn("40–48 KiB", d37)
            self.assertIn("60/104/116 KiB", d37)
            independent = [caption + banks * align(bank) + align(scratch)
                           for banks, scratch in ((1, 0), (2, 0), (2, 12 * KIB))]
            caps = (60, 104, 116)
            for used, minimum, cap in zip(independent, packed, caps):
                self.assertEqual(used, minimum * KIB)
                self.assertEqual(used <= cap * KIB, slots == 7)
            if slots == 7:
                # Additional source mappings with and without the fallback page.
                self.assertEqual([(cap * KIB - used) // PAGE
                                  for used, cap in zip(independent, caps)], [0, 1, 1])

    def test_fallback_pages_and_retirement(self):
        # Full-key verification, text and a term cannot evict three live tables.
        pending = {"table1", "table2", "table3", "index", "key", "line", "term"}
        old = {"pinned": 2}

        def fits():
            return len(pending | old.keys()) <= 7

        for _ in range(2):
            self.assertFalse(fits())
            old["pinned"] -= 1
            if not old["pinned"]:
                del old["pinned"]
        self.assertTrue(fits())
        pending.add("fill")
        self.assertFalse(fits())
        # Keep both banks charged after publication until the OS releases one.
        for retiring, fallback, steady in ((True, True, False), (True, False, False),
                                            (False, False, True)):
            resident = PAGE * (3 + 2 * retiring + fallback)
            self.assertEqual(resident <= 60 * KIB, steady)
            self.assertLessEqual(resident, (116 if fallback else 104) * KIB)

    def test_callback_layout_and_growth(self):
        start = 4480 + 6 * 128 + 768 + 24 * 128 + 2048 + 6 * 32
        self.assertEqual(PAGE - start, 5056)
        # Canonical 3-row M=7 Ord-15 Elliptic HIIR callback table (8 lanes x 10 f32 = 320 B).
        extents = [8 * 128 * 4, 8 * 10 * 4, 256 * 2 * 4]
        rows = table(D19, "Callback array")
        self.assertEqual(len(rows), len(extents))
        for (_, offset, length), count, boundary in zip(rows, extents, (64, 64, 128)):
            start = align(start, boundary)
            self.assertEqual(numbers(offset) + numbers(length), [start, count])
            start += count
        self.assertEqual(start, 17_792)
        self.assertEqual(18_688 - start, 896)  # +896 B reclaimed vs retired 4-row FIR+M=2 layout.
        aux = [256 * 8, 4 * 128 * 8, 2 * 128 * 8, 2 * 64 * 8, 1280, 2048, 1536]
        self.assertLessEqual(align(385 * 2, 64) + align(49 * 4, 64), aux[4])
        self.assertEqual(start + sum(aux), 2 * PAGE - 896)
        # Separate two-page processor option repartitions 7,424 B -> 7,384 B, leaving 936 B spare.
        sync_total = start + sum(aux) - (7424 - 7384)
        self.assertEqual(sync_total, 31_832)
        self.assertEqual(2 * PAGE - sync_total, 936)
        # Splitting 744 B immutable Tables into .rodata shrinks aux[4] 1,280 -> 536 B,
        # yielding 31,088 B sync total and 1,680 B spare inside 2 x 16,384 B.
        rodata_tables = 744
        self.assertEqual(aux[4] - rodata_tables, 536)
        sync_rodata = sync_total - rodata_tables
        self.assertEqual(sync_rodata, 31_088)
        self.assertEqual(2 * PAGE - sync_rodata, 1_680)
        self.assertGreater(sync_total + 2048, 2 * PAGE)
        self.assertEqual(align(sync_total + 2048), 3 * PAGE)
        self.assertIn("17,792 B", D19)
        self.assertIn("936 B", D19)
        self.assertIn("31,832 B", D19)

    def test_receipt_alignment_and_separate_mixer_pool(self):
        page = 32 + 192 * (16 + 16 + 40)
        slot = 10_240 + page + 480
        stride = slot + align(page, 64) + 12_288
        self.assertEqual(stride, 50_752)
        self.assertEqual((40 * stride, align(40 * stride)), (2_030_080, 2_031_616))
        count = (4 + 2) * 2 * 192 + 200 + 4 * 24
        pool = count * struct.calcsize("<7Q4Q3Q16s") + 4 * align(count * 4, 128) + 8 * 128
        self.assertEqual(align(pool), 23 * PAGE)
        for n in (page, align(page, 64), pool, align(pool)):
            self.assertIn(f"{n:,} B", D19)

    def test_stop_behind_future_work_survives_hold(self):
        # The ready queue drains without generating gameplay or refunding records.
        pending, returned = [], []
        normal = list(range(4 * 384))
        stops = [len(normal)]
        ready = [(801, normal.pop()) for _ in range(len(normal))]
        ready.append((800, stops.pop()))
        for record in ready:
            heapq.heappush(pending, record)
        ready.clear()
        self.assertFalse(normal or stops or returned)
        cursor = 800 // 256 * 256
        for end in (800, 800, 1600):
            if cursor + 256 <= end:
                while pending and pending[0][0] < cursor + 256:
                    returned.append(heapq.heappop(pending))
                cursor += 256
            else:
                self.assertEqual((cursor, len(pending), returned), (768, 1537, []))
        self.assertEqual(returned[0], (800, 1536))
        self.assertEqual(len({i for _, i in returned}), 1537)
        self.assertFalse(normal or stops)  # Producer has not acquired returns yet.
        for _, index in returned:
            (stops if index == 1536 else normal).append(index)
        self.assertEqual((len(normal), stops), (1536, [1536]))

    def test_full_depth_index_widths_and_wrap(self):
        rows = table(D19, "Mixer records")
        self.assertEqual(len(rows), 2)
        for row, count in zip(rows, (2600, 4136)):
            baseline, before, pages = queue_trial(count, "I")
            candidate, after, compact = queue_trial(count, "H")
            self.assertEqual(candidate, baseline)
            self.assertEqual(candidate, list(range(count)))
            self.assertEqual([numbers(cell)[0] for cell in row],
                             [count, before, pages, after, compact])
        # All 16 bits are usable. No invalid sentinel or narrow cursor.
        self.assertEqual(queue_trial(65536, "H")[0], list(range(65536)))
        with self.assertRaises(ValueError):
            queue_trial(65537, "H")


if __name__ == "__main__":
    unittest.main()
