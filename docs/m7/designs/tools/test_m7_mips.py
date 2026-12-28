"""CPU oracles for D12/D14/D39 chains. Backend sizes and GPU parity need device traces."""

from pathlib import Path
from struct import pack, pack_into
from typing import NamedTuple
import unittest


def spec(number):
    folder = Path(__file__).resolve().parents[1] / "subsystems"
    path, = folder.glob(f"*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8")


def levels(w, h, count=None):
    limit = max(w, h).bit_length()
    if count is None:
        count = limit
    if min(w, h, count) < 1 or count > limit:
        raise ValueError("invalid chain")
    result = []
    for _ in range(count):
        result.append((w, h))
        w, h = max(w // 2, 1), max(h // 2, 1)
    return result


def ceil_div(n, d):
    return (n + d - 1) // d


def payload(chain, block=1, size=4):
    return sum(ceil_div(w, block) * ceil_div(h, block) * size for w, h in chain)


def layout(chain):
    offset = 0
    for width, height in chain:
        pitch = ((width * 2 + 255) // 256) * 256
        yield offset, pitch
        offset += pitch * height


class ChainSizes(unittest.TestCase):
    def test_split_upscale_keeps_focus_internal_and_blooms_completed_display(self):
        def compact(source):
            w, h = source
            return levels(ceil_div(w, 2), ceil_div(h, 2), 4)

        internal, output = (2560, 1440), (3840, 2160)
        resolve = compact(internal)
        focus = resolve[:1]
        bloom = compact(output)
        self.assertEqual(focus, [(1280, 720)])
        self.assertEqual(bloom, [(1920, 1080), (960, 540), (480, 270), (240, 135)])
        self.assertNotEqual(resolve[0], bloom[0])  # internal soft color cannot borrow M0
        soft = payload(resolve[:1])
        delta = soft + payload(bloom) - payload(resolve)
        display = payload([output], size=8)
        self.assertEqual(display, payload([output, output]))  # paired 4 B histories
        costs = (payload(focus, size=8), payload(bloom), soft, payload(resolve), delta, display)
        self.assertEqual(costs, (7372800, 11016000, 3686400, 4896000, 9806400, 66355200))
        control = spec(39).split('id="post-extents"', 1)[1].split("## 4.", 1)[0]
        self.assertIn(" → ".join(f"{w}×{h}" for w, h in bloom), control)
        for amount in costs:
            self.assertIn(f"`{amount:,} B`", control)

    def test_post_one_texture_versus_independent_ceil_levels(self):
        for tier, width, height in (("DH", 2560, 1440), ("DL", 1920, 1080),
                                    ("MH", 1600, 740), ("ML", 1280, 590)):
            independent = [(ceil_div(width, s), ceil_div(height, s)) for s in (2, 4, 8, 16)]
            native = levels(*independent[0], 4)
            charged = payload(native)
            self.assertIn(f"| {tier} {width}×{height} | {payload(independent):,} | "
                          f"{payload(native[:1]):,} | {charged:,} |", spec(12))
            self.assertGreater(charged, payload(native[:1]))
            self.assertEqual(2 * charged, payload(native, size=8))
        self.assertEqual(levels(9, 1, 4), [(9, 1), (4, 1), (2, 1), (1, 1)])
        for invalid in ((7, 3, 4), (8, 0, 4), (1, 1, 0)):
            with self.assertRaises(ValueError):
                levels(*invalid)

    def test_desktop_staging_and_visibility(self):
        for w, h in ((1280, 720), (960, 540)):
            linear = levels(w, h, 4)
            rows = list(layout(linear))
            charged = rows[-1][0] + rows[-1][1] * linear[-1][1]
            hiz = levels(w // 2, h // 2)
            self.assertGreater(charged, payload(linear, size=2))
            self.assertIn("/".join(str(p) for _, p in rows), spec(14))
            for amount in (charged, payload(hiz), 2 * payload(hiz)):
                self.assertIn(f"{amount:,}", spec(14))

    def test_ml_crowd_page_admission(self):
        def pages(total):
            return (total + 16383) // 16384

        fixed = pages(256**2 * 6) + pages(240 * 32 * 8) + pages(3 * 300 * 64)
        full, small = levels(240, 240), levels(80, 80)
        astc = payload(full, block=6, size=16)
        cases = [(astc, 35), (4 * astc, 41), (payload(full[:1]), 47),
                 (payload(full), 51), (payload(small), 35), (4 * payload(small), 41)]
        for amount, total in cases:
            self.assertIn(f"{amount:,} B", spec(14))
            self.assertEqual(fixed + pages(amount), total)


class PackedRows(unittest.TestCase):
    def test_repair_pairs_match_fresh_copy_without_touching_neighbours(self):
        for width in (1, 2, 3, 127, 128, 129, 255, 257):
            chain = levels(width, 9, 4)
            last, pitch = list(layout(chain))[-1]
            scratch = bytearray([0xA5]) * (last + chain[-1][1] * pitch)
            for (w, h), (offset, pitch) in zip(chain, layout(chain)):
                self.assertEqual(offset % 256, 0)
                self.assertEqual(pitch % 256, 0)
                self.assertTrue(0 <= pitch - w * 2 < 256)
                for x in sorted({0, w // 2, w - 1}):
                    y = h - 1
                    data = [float(i % 997) for i in range(w * h)]
                    image = bytearray(pack(f"<{len(data)}e", *data))
                    data[y * w + x] = -1.5
                    before = scratch[:]
                    first = x & ~1
                    start = offset + pitch * y + first * 2
                    low = data[y * w + first]
                    high = data[y * w + first + 1] if first + 1 < w else 0.
                    pack_into("<ee", scratch, start, low, high)
                    self.assertEqual(scratch[:start], before[:start])
                    self.assertEqual(scratch[start+4:], before[start+4:])
                    if first + 1 == w:
                        self.assertEqual(scratch[start+2:start+4], bytes(2))
                    count = 2 * min(2, w - first)
                    dest = 2 * (w * y + first)
                    image[dest:dest+count] = scratch[start:start+count]
                    self.assertEqual(image, pack(f"<{len(data)}e", *data))


class Pass(NamedTuple):
    # (generation, mip) on the default backing, or (backing, generation, mip).
    name: str
    sample: tuple = ()
    store: tuple = ()
    load: tuple = ()
    discard: tuple = ()
    side_effect: bool = False
    partial: tuple = ()  # affected levels from the actual scissor/copy footprint


def compile_passes(passes, exports, *, initialized=()):
    """Track per-mip dependencies and whole-backing lease transitions."""
    def slices(refs):
        return tuple((None, *ref) if len(ref) == 2 else ref for ref in refs)

    exports, initialized = slices(exports), slices(initialized)
    needed, kept = set(exports), []
    for step in reversed(passes):
        step = Pass(step.name, *map(slices, step[1:5]), step.side_effect, slices(step.partial))
        writes = set(step.store + step.discard)
        if not set(step.partial) <= set(step.load) & set(step.store):
            raise ValueError("partial update must preserve destination")
        if needed & writes or step.side_effect:
            needed.difference_update(writes)
            needed.update(step.sample + step.load)
            kept.append(step)
    valid, active, retired = set(initialized), {}, set()
    for backing, generation, _ in initialized:
        if active.setdefault(backing, generation) != generation:
            raise ValueError("mixed initial leases")
    for step in reversed(kept):
        writes = {(b, level) for b, _, level in step.store + step.discard}
        if any((b, level) in writes for b, _, level in step.sample):
            raise ValueError("attachment feedback")
        leases = {}
        for b, gen, _ in step.sample + step.load + step.store + step.discard:
            if leases.setdefault(b, gen) != gen:
                raise ValueError("uninitialized: mixed leases on one backing")
            if (b, gen) in retired:
                raise ValueError("uninitialized: retired lease")
        for b, gen in leases.items():
            if b in active and active[b] != gen:
                retired.add((b, active[b]))
                valid = {ref for ref in valid if ref[0] != b}
            active[b] = gen
        if not valid.issuperset(step.sample + step.load):
            raise ValueError("uninitialized")
        valid.difference_update(step.discard)
        valid.update(step.store)
    if not valid.issuperset(exports):
        raise ValueError("invalid export")
    return [step.name for step in reversed(kept)]


class Graph(unittest.TestCase):
    chain = tuple((2, i) for i in range(4))

    def test_fresh_lease_invalidates_entire_backing_only(self):
        old, fresh = (1, 3), (2, 0)
        handoff = [Pass("old", store=(old,)), Pass("fresh", store=(fresh,))]
        with self.assertRaisesRegex(ValueError, "mixed"):
            compile_passes(handoff + [Pass("grade", (fresh, old), side_effect=True)], ())
        with self.assertRaisesRegex(ValueError, "retired"):
            compile_passes(handoff + [Pass("grade", (fresh,), side_effect=True),
                                      Pass("late", (old,), side_effect=True)], ())
        with self.assertRaisesRegex(ValueError, "invalid export"):
            compile_passes(handoff, (old, fresh))

        # A different backing can keep its old tail and even use the same mip as fresh.
        other = (("depth", 1, 0), ("depth", 1, 3))
        graph = [Pass("depth", store=other), handoff[0], Pass("consume", (old,), side_effect=True),
                 Pass("fresh", sample=other[:1], store=(fresh,)),
                 Pass("grade", (fresh,) + other, side_effect=True)]
        self.assertEqual(compile_passes(graph, other),
                         ["depth", "old", "consume", "fresh", "grade"])

    def test_range_retains_all_writers_and_blend_keeps_prior_value(self):
        levels = self.chain
        independent = [Pass(str(i), store=(m,)) for i, m in enumerate(levels)]
        graph = [Pass("unused", store=levels[:1])] + independent
        grade = Pass("grade", levels, side_effect=True)
        self.assertEqual(compile_passes(graph + [grade], ()),
                         ["0", "1", "2", "3", "grade"])
        up = Pass("blend", levels[1:2], levels[:1], load=levels[:1])
        self.assertEqual(compile_passes(graph + [up], levels[:1]), ["0", "1", "blend"])

    def test_no_missing_discarded_or_previous_lease_read(self):
        first = Pass("first", store=self.chain[:3])
        tail = self.chain[3:]
        grade = Pass("grade", self.chain, side_effect=True)
        for late in ([], [Pass("old", store=((1, 3),))],
                     [Pass("partial", store=tail, load=tail)],
                     [Pass("full", store=tail), Pass("discard", load=tail, discard=tail)]):
            with self.assertRaisesRegex(ValueError, "uninitialized"):
                compile_passes([first] + late + [grade], ())
        with self.assertRaisesRegex(ValueError, "feedback"):
            compile_passes([Pass("overlap", self.chain, self.chain[1:2])],
                           self.chain[1:2])


if __name__ == "__main__":
    unittest.main()
