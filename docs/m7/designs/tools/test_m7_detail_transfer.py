"""L31 mixed slab quotes and replay against the existing two source packers."""
from collections import Counter
from itertools import groupby, product
from math import gcd, prod
from pathlib import Path
import random
import sys
import unittest

if __package__:
    from . import test_m7_deform_upload as strips
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_deform_upload as strips

atlas = strips.atlas


def options(count, slots, stack_z):
    """Controls first for stable ties. Slots must be an immutable sorted snapshot."""
    if type(slots) is not tuple or type(stack_z) is not bool:
        raise ValueError("expected frozen slots and orientation")
    strips.strips(count, slots)
    if not slots or len(slots) == count:
        return {"ordinary": atlas.plan(count, slots, stack_z, "dense")}
    plans = {name: atlas.plan(count, slots, stack_z, name)
             for name in ("runs", "whole", "dense")}
    plans["grouped"] = strips.grouped(count, slots, stack_z)

    # Join only source and destination neighbors on the same physical rows.
    # The native planner instead splits the sorted slots into slabs first.
    whole, reserved = plans["whole"]
    joined = []
    for c in whole:
        if (joined and joined[-1].src + joined[-1].width == c.src
                and joined[-1].dst + joined[-1].width == c.dst
                and c.src % 256 and c.dst % 256):
            prev = joined[-1]
            joined[-1] = prev._replace(width=prev.width + c.width)
        else:
            joined.append(c)
    plans["joined"] = joined, reserved
    cut = len(slots) // 8 * 8
    if cut and cut < len(slots):
        tail, total = strips.grouped(count, slots[cut:], stack_z)
        base = cut * 32768
        rows = [c for c in joined if c.src < base]
        rows.extend(c._replace(src=base + c.src) for c in tail)
        plans["compact"] = rows, base + total
    return plans


def select(count, slots, stack_z, credit, commands, *, pinned=(), calls=False):
    if (any(type(v) is not int or not 0 <= v < 1 << 64 for v in (credit, commands))
            or type(calls) is not bool):
        raise ValueError("invalid credits or priority")
    plans = options(count, slots, stack_z)
    if any(type(s) is not int or not 0 <= s < count or s in slots for s in pinned):
        raise ValueError("ineligible slot")
    feasible = []
    for name, (rows, size) in plans.items():
        if size <= credit and len(rows) <= commands:
            cost = (len(rows), size) if calls else (size, len(rows))
            feasible.append((cost, name))
    if not feasible:
        raise BufferError("L31 upload exceeds credits")
    return min(feasible, key=lambda pair: pair[0])[1]


class DetailTransfer(unittest.TestCase):
    def test_command_counts_by_ordered_run_lengths(self):
        # Positions within each band affect addressing, but the number of
        # copies depends only on the ordered run lengths. Count every gap
        # placement with its actual multiplicity, including empty bands.
        profiles = Counter(tuple(len(tuple(run)) for bit, run in groupby(f"{mask:08b}")
                                 if bit == "1") for mask in range(256))
        self.assertEqual(len(profiles), 55)
        for bands, result in [(2, (38966, 858656, 691107)),
                              (3, (16086126, 295774105, 229848230))]:
            seen = improved = before = after = 0
            for blocks in product(profiles, repeat=bands):
                runs = sum(blocks, ())
                n = sum(runs)
                if n == 0 or n == 8*bands:
                    continue
                weight = prod(profiles[b] for b in blocks)
                old = (n + 8 - gcd(8, n)) // gcd(8, *runs)
                # Consume complete slabs by cutting each run at the next
                # multiple of eight. Only the suffix uses the strip formula.
                remaining = n // 8 * 8
                calls, tail = 0, []
                for width in runs:
                    while width and remaining:
                        take = min(width, remaining % 8 or 8)
                        calls += 1
                        remaining -= take
                        width -= take
                    if width:
                        tail.append(width)
                r = sum(tail)
                calls += (r + 8 - gcd(8, r)) // gcd(8, *tail)
                self.assertLessEqual(calls, old)
                seen += weight
                improved += weight * (calls < old)
                before += weight * old
                after += weight * calls
            self.assertEqual(seen, (1 << (8 * bands))-2)
            self.assertEqual((improved, before, after), result)

    def test_competing_credits_and_exact_boundary(self):
        for stack_z in (False, True):
            slots = (*range(7), 8, *range(16, 24))
            for n, calls in [(8, 2), (12, 4), (16, 3)]:
                key = 24, slots[:n], stack_z
                plans = options(*key)
                size = 32768 * n
                self.assertEqual(len(plans["grouped"][0]), 16 if n == 12 else n)
                self.assertEqual(select(*key, size, calls),
                                 "compact" if n == 12 else "joined")
                for short in [(size-1, calls), (size, calls-1)]:
                    with self.assertRaises(BufferError):
                        select(*key, *short)
                with self.assertRaises(ValueError):
                    select(*key, size, calls, pinned=(slots[n-1],))
            key = 24, slots[:12], stack_z
            self.assertEqual(select(*key, 524288, 3), "joined")
            self.assertEqual(select(*key, 524288, 4), "compact")
            self.assertEqual(select(*key, 524288, 4, calls=True), "joined")
            with self.assertRaises(BufferError):
                select(*key, 524287, 3)

    def test_controls_survive_ties_and_slab_cuts(self):
        split = (*range(5), *range(8, 15))
        self.assertEqual([r.width for r in options(16, split, True)["joined"][0]],
                         [160, 96, 128])
        self.assertEqual(select(16, split, True, 524288, 3), "runs")
        self.assertEqual(select(16, split, True, 393216, 4), "compact")
        self.assertEqual(select(16, tuple(range(0, 16, 2)), True, 262144, 8), "whole")
        self.assertEqual(select(24, (), True, 0, 0), "ordinary")
        self.assertEqual(select(24, tuple(range(24)), True, 786432, 1), "ordinary")
        for bad in [(1, 0), (1, 1), (-1,), (24,), (True,), iter([1, 2])]:
            with self.assertRaises(ValueError):
                select(24, bad, True, 786432, 24)

    def test_reverse_copies_match_every_byte_of_both_packers(self):
        rng = random.Random(317)
        for count in (16, 24):
            payloads = atlas.bricks(count, count)
            for stack_z in (False, True):
                height = 32 if stack_z else 4 * count
                for n in range(1, count):
                    slots = tuple(sorted(rng.sample(range(count), n)))
                    plans = options(count, slots, stack_z)
                    for name in ("joined", "compact"):
                        if name not in plans:
                            continue
                        rows, size = plans[name]
                        cut = n if name == "joined" else n // 8 * 8
                        before = bytearray([0x41]) * (32768 * count)
                        expected = before.copy()
                        # Materialize an independent byte oracle. These two
                        # reference leases model one contiguous runtime source.
                        prefix, tail = atlas.Lease(1), atlas.Lease(1)
                        atlas.upload(expected, {s: payloads[s] for s in slots[:cut]},
                                     stack_z=stack_z, route="whole", lease=prefix)
                        if cut < n:
                            strips.apply_grouped(expected, {s: payloads[s] for s in slots[cut:]},
                                                 stack_z, credit=(n-cut)*32768,
                                                 commands=16, lease=tail)
                        buf = prefix.pending + (tail.pending or b"")
                        self.assertEqual(len(buf), size)
                        for c in reversed(rows):
                            self.assertLessEqual(c.src % 256 + c.width, 256)
                            self.assertLessEqual(c.dst % 256 + c.width, 256)
                            for z in range(c.depth):
                                for y in range(c.height):
                                    a = c.src + (32*z + y) * 256
                                    b = c.dst + (height*z + y) * 256
                                    before[b:b+c.width] = buf[a:a+c.width]
                        self.assertEqual(before, expected)


if __name__ == "__main__":
    unittest.main()
