"""D36, D37, D42 selection controls on complete immutable openings."""
from itertools import islice, product
from pathlib import Path
from random import Random
from statistics import median
import sys
from timeit import timeit
import unittest

if __package__:
    from .experiments import gameplay as game
    from .test_m7_simulation import first_minimum, sample_rate
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from experiments import gameplay as game
    from test_m7_simulation import first_minimum, sample_rate


def incidents(start, end, lanes):
    for base in range(start, end, 8):
        incident = lanes
        while incident:
            yield base + (incident & -incident).bit_length() - 1
            incident &= incident-1


def batches(masks, targets, probes, join=True, *, tile=False, traffic=False):
    """Stage 1a hands off each mask once. Compare a new block against one retained block."""
    if len(masks) != len(probes) or len(targets) > 256:
        raise ValueError("unbound source or target")
    count = len(masks)
    width = 8 if len(targets) <= 64 else 32
    writes = compares = 0
    row_reads = probe_reads = 0
    results = []
    incoming = iter(masks)
    block = []
    prefix = 0
    start = 0
    while start < count:
        end = min(start + 8, count)
        for _ in range(prefix, end-start):
            block.append(next(incoming))
        union = 0
        for mask in block:
            if type(mask) is not int or not 0 <= mask < 1 << len(targets):
                raise ValueError("invalid mask")
            union |= mask
        writes += (len(block) + 1) * width
        # On mismatch the equal prefix is already in block. Keep the current
        # failing word in the producer until this run drains, then resume.
        prefix = 0
        while join and end - start < 64 and end + 8 <= count:
            for index, old in enumerate(block):
                compares += 1
                new = next(incoming)
                if type(new) is not int or old != new:
                    prefix = index+1
                    break
            else:
                end += 8
                continue
            break
        while union:
            bit = union & -union
            target = bit.bit_length()-1
            union ^= bit
            packed = game._place(targets[target])
            writes += len(packed)
            lanes = 0
            for lane, mask in enumerate(block):
                if mask & bit:
                    lanes |= 1 << lane
            sources = incidents(start, end, lanes)
            if tile and (end-start > 8 or lanes & (lanes-1)):
                while group := tuple((i, probes[i]) for i in islice(sources, 8)):
                    row_reads += len(packed)
                    probe_reads += len(group)
                    for zone, (x, y, z, r) in enumerate(game._SPHERE.iter_unpack(packed)):
                        for source, probe in group:
                            hit = game._inside((x, y, z), probe, r)
                            results.append((target, zone, source, hit))
            else:
                for source in sources:
                    probe = probes[source]
                    row_reads += len(packed)
                    probe_reads += 1
                    for zone, (x, y, z, r) in enumerate(game._SPHERE.iter_unpack(packed)):
                        hit = game._inside((x, y, z), probe, r)
                        results.append((target, zone, source, hit))
        del block[prefix:]
        if prefix:
            block[-1] = new
        start = end
    costs = (row_reads, probe_reads) if traffic else ()
    return (sorted(results), writes, compares) + costs


def panel(choices, fields):
    """V5 pure-view subset. Integer IDs are interned complete guard bindings."""
    if len(choices) > 4 or any(g is not None and (type(g) is not int or not 0 <= g < len(fields))
                               for _, g in choices):
        raise ValueError("unverified guard reference")
    seen = 0
    result = []
    calls = 0
    for i, (choice, guard) in enumerate(choices):
        if guard is None:
            result.append(choice)
            continue
        for j in range(i):
            if choices[j][1] == guard:
                visible = bool(seen & (1 << j))
                break
        else:
            calls += 1
            visible = fields[guard]
        if visible:
            seen |= 1 << i
            result.append(choice)
    return result, calls


def rates(volumes, queries, optimize=True):
    """Keep one untested/equal/different geometry flag local to this frozen opening."""
    first = first_minimum(volumes)
    same = None
    checks = tests = 0
    results = []
    if first is not None:
        index = first.index
        seed = 1 << index
        center, radius, rate, exempt, _ = volumes[index]
    for mask, slot, point in queries:
        if (optimize and first is not None and same is not False and mask & seed
                and not exempt & 1 << slot):
            if type(mask) is not int or mask < 0 or mask >> len(volumes):
                raise ValueError("invalid mask")
            tests += 1
            x, y, z = (a - b for a, b in zip(point, center))
            if max(abs(x), abs(y), abs(z)) <= radius and x*x+y*y+z*z <= radius*radius:
                results.append(rate)
                continue
            if same is None:
                same = True
                for j, (c, r, _, _, ttl) in enumerate(volumes):
                    if j != index and ttl:
                        checks += 1
                        if center != c or radius != r:
                            same = False
                            break
            if same:
                results.append(256)
                continue
            mask ^= seed  # Already tested the minimum. Do not issue it twice.
        value, cost = sample_rate(volumes, mask, slot, point, first)
        results.append(value)
        tests += cost
    return results, len(volumes), checks, tests


class Selection(unittest.TestCase):
    def test_zone_reads_and_probe_loads_cross_block_without_skipping_misses(self):
        for label, masks, targets, probes in game.combat_cases():
            for copies in (1, 3, 8):
                args = masks*copies, targets, [(x+q, y, z) for q in range(copies)
                                                for x, y, z in probes]
                ordinary = batches(*args, traffic=True)
                grouped = batches(*args, tile=True, traffic=True)
                self.assertEqual(grouped[:3], ordinary[:3])
                self.assertEqual(ordinary[3:], (4096*copies, 32*copies))
                expected = 512*copies if label == "same four" else 4096
                self.assertEqual(grouped[3:], (expected, 32*copies))
                self.assertEqual(len(grouped[0]), 512*copies)
                self.assertEqual({row[-1] for row in grouped[0]}, {True, False})

    def test_frozen_repeated_masks_with_distinct_source_probes(self):
        for label, masks, targets, probes in game.combat_cases():
            for copies in (1, 8):
                inputs = (masks * copies, targets, [(x+q, y, z) for q in range(copies)
                                                   for x, y, z in probes])
                reference, original, _ = batches(*inputs, join=False)
                self.assertEqual(original, game._batches(*inputs)[1])
                actual, writes, compares = batches(*inputs)
                self.assertEqual(actual, reference)
                self.assertEqual(len(actual), 512 * copies)
                self.assertEqual(writes, 584 if label == "same four" else 4168)
                self.assertEqual(compares, 8*(copies-1))

    def test_changes_at_every_lane_sparse_wide_and_tail(self):
        rng = Random(36)
        _, writes, compares = batches([1]*72, (((0, 0, 0, 1),),), [(0, 0, 0)]*72)
        self.assertEqual((writes, compares), (2*(72+8), 56))
        for size in (32, 256):
            targets = tuple(((i, 0, 0, 1),) for i in range(size))
            for lane in range(8):
                block = [1 << rng.randrange(size) for _ in range(8)]
                masks = block*3 + [0, 1 << (size-1)]
                masks[8+lane] = 0
                probes = [(i, 0, 0) for i in range(len(masks))]
                actual, writes, compares = batches(masks, targets, probes)
                expected = [(t, 0, i, abs(i-t) <= 1) for t in range(size)
                            for i, mask in enumerate(masks) if mask & (1 << t)]
                self.assertEqual(actual, expected)
                self.assertEqual(batches(masks, targets, probes, tile=True)[0], expected)
                self.assertEqual(compares, 2*(lane+1))
                self.assertEqual(writes, batches(masks, targets, probes, False)[1])
                masks[8] = True
                self.assertRaises(ValueError, batches, masks, targets, probes)

    def test_interned_repeats_and_unconditional_choices(self):
        for guard in (True, -1, 3):
            self.assertRaises(ValueError, panel, ((1, 1), (2, guard)), (True, False, True))
        for bindings in product((None, 0, 1, 2), repeat=4):
            choices = tuple(zip((9, 4, 7, 1), bindings))
            for fields in product((False, True), repeat=3):
                visible, count = panel(choices, fields)
                self.assertEqual(visible, [c for c, g in choices if g is None or fields[g]])
                self.assertEqual(count, len(set(bindings) - {None}))

    def test_miss_only_probe_and_refresh(self):
        for _, points, volumes in game.volume_cases():
            for y in (0, 32):
                asks = [(65535, i, (x, y, z)) for i, (x, _, z) in enumerate(points)]
                old = rates(volumes, asks, False)
                actual, scan, checks, tests = rates(volumes, asks)
                self.assertEqual(actual, old[0])
                self.assertEqual((scan, checks, tests), (16, 15 if y else 0, 32))
                self.assertEqual(old[-1], 512 if y else 32)
            # Change only a non-minimum row. Its containment must still count.
            index = next(i for i, v in enumerate(volumes) if v[2] == 512)
            new = list(volumes)
            new[index] = ((0, 0, 0), 32, 512, 0, 1)
            values, _, checks, tests = rates(tuple(new), asks)
            self.assertEqual(values[0], 512)
            self.assertGreater(checks, 0)
            self.assertEqual(tests, rates(tuple(new), asks, False)[-1])

    def test_sparse_exempt_expired_ties_and_coincident_misses(self):
        rng = Random(42)
        for n in (0, 1, 16, 64):
            for same in (False, True):
                for _ in range(40):
                    volumes = tuple((((0 if same else rng.randrange(5)), 0, 0),
                                     5, rng.choice((0, 256, 256, 512)), rng.getrandbits(256),
                                     rng.randrange(2)) for _ in range(n))
                    asks = [(rng.getrandbits(n), slot, (x, 4, 0))
                            for x in (5, 3, 0) for slot in (0, 31, 63, 255)]
                    old = rates(volumes, asks, False)
                    actual, _, checks, tests = rates(volumes, asks)
                    self.assertEqual(actual, old[0])
                    self.assertEqual(actual, [
                        min((q for i, ((cx, _, _), r, q, e, ttl) in enumerate(volumes)
                             if mask >> i & 1 and ttl and not e >> slot & 1
                             and (x-cx)**2 + y*y <= r*r), default=256)
                        for mask, slot, (x, y, _) in asks])
                    self.assertLessEqual(tests, old[-1])
                    self.assertLessEqual(checks, max(0, n-1))


def timings(tiles=False):
    def compare(name, fn, args, repeat):
        samples = [[], []]
        for i in range(9):
            for j in (i % 2, 1 - i % 2):
                samples[j].append(timeit(lambda: fn(*args, bool(j)), number=repeat)*1e6/repeat)
        print(name, *(round(median(row), 2) for row in samples))

    if tiles:
        def run(args, tiled):
            return batches(*args, tile=tiled, traffic=True)

        for label, masks, targets, probes in game.combat_cases():
            for copies in (1, 8):
                args = masks*copies, targets, probes*copies
                a, b = run(args, False), run(args, True)
                if a[:3] != b[:3] or a[4] != b[4]:
                    raise AssertionError("unequal incidents")
                print("writes / probe loads / prior and tiled zone bytes", a[1], a[4], a[3], b[3])
                compare(f"CB1 {label} blocks={copies} us", run, (args,), 3)
        return
    for label, masks, targets, probes in game.combat_cases():
        for repeat in (True, False):
            rows = masks*8
            if not repeat:
                for i in range(8):
                    rows[i*8+7] ^= i
            compare(f"CB1 {label} repeated={repeat}", batches, (rows, targets, probes*8), 3)
    for label, points, volumes in game.volume_cases():
        for y in (0, 32):
            asks = [(65535, i, (x, y, z)) for i, (x, _, z) in enumerate(points)]
            compare(f"IS3 {label} y={y}", rates, (volumes, asks), 50)
        index = next(i for i, v in enumerate(volumes) if v[2] == 512)
        mixed = list(volumes)
        mixed[index] = ((0, 1, 0), 30, 512, 0, 1)
        compare(f"IS3 {label} unequal misses", rates, (tuple(mixed), asks), 50)


if __name__ == "__main__":
    if sys.argv[1:] == ["--tiles"]:
        timings(True)
    elif sys.argv[1:] == ["--timings"]:
        timings()
    else:
        unittest.main()
