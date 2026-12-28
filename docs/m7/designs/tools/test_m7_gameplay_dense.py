"""Rerun the original CB1, NV1 and IS3 inputs with explicit producer costs.

These are logical operations on isolated snapshots. The six historical
measurements still run through experiments.gameplay.run without these paths.
"""
from itertools import product
from pathlib import Path
from statistics import median
from struct import calcsize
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


def placement_trials():
    for label, masks, targets, probes in game.combat_cases():
        owner = tuple(map(game.Placement, targets))
        # Charge even the 28 untouched targets in the shared case. Fixed
        # stride (16 zones), two u64 references per admitted target.
        setup = sum(len(p.packed) + calcsize("<QQ") for p in owner)
        for groups in (1, 8):
            # Additional query ordinals against the same movement snapshot.
            args = masks * groups, targets, probes * groups
            stream, previous = game._batches(*args)
            same, writes = game._batches(*args, placements=owner)
            assert same == stream
            yield label, groups, stream, previous, setup, writes


def volume_trials():
    for label, points, volumes in game.volume_cases():
        for hit in (True, False):
            poses = points if hit else [(x, 32, z) for x, _, z in points]
            expected, full, old = game._scales(poses, volumes)
            first = first_minimum(volumes)
            mask = (1 << len(volumes)) - 1
            values, counts = zip(*(sample_rate(volumes, mask, i, p, first)
                                   for i, p in enumerate(poses)))
            assert list(values) == expected
            assert sample_rate(volumes, 0, 0, points[0], first) == (256, 0)
            yield label, hit, full, old, len(volumes), sum(counts)


def lazy_placement_trials():
    """D36: Lazy on-demand dirty-pose SoA placement + register u64 masks.

    Builds Placement entries lazily ONLY for targets referenced >=2 times across
    the snapshot (0 B for untouched targets, 0 B mask scratch in u64 registers).
    Single-use targets stream directly via register u64 evaluation (4 B/pair).
    """
    ref_bytes = calcsize("<QQ")
    for label, masks, targets, probes in game.combat_cases():
        for groups in (1, 8):
            all_masks = masks * groups
            all_probes = probes * groups
            stream, previous = game._batches(all_masks, targets, all_probes)
            # Track repeated targets in two u64 register bitmasks (0 B scratch array).
            seen = repeated = 0
            for mask in all_masks:
                repeated |= seen & mask
                seen |= mask
            cache = {}
            lazy_bytes = 0
            actual = []
            for start in range(0, len(all_masks), 8):
                group = all_masks[start:start + 8]
                union = 0
                for mask in group:
                    union |= mask
                while union:
                    bit = union & -union
                    target = bit.bit_length() - 1
                    union ^= bit
                    if (repeated >> target) & 1:
                        placed = cache.get(target)
                        if placed is None or placed.zones is not targets[target]:
                            placed = game.Placement(targets[target])
                            cache[target] = placed
                            lazy_bytes += len(placed.packed) + ref_bytes
                        zones_iter = list(game._SPHERE.iter_unpack(placed.packed))
                        for i, mask in enumerate(group):
                            if mask & bit:
                                source = start + i
                                probe = all_probes[source]
                                for z_idx, (x, y, z, r) in enumerate(zones_iter):
                                    actual.append((target, z_idx, source, game._inside((x, y, z), probe, r)))
                    else:
                        zones = targets[target]
                        for i, mask in enumerate(group):
                            if mask & bit:
                                source = start + i
                                probe = all_probes[source]
                                for z_idx, (x, y, z, r) in enumerate(zones):
                                    actual.append((target, z_idx, source, game._inside((x, y, z), probe, r)))
                                lazy_bytes += game._HIT_REC.size
            # Oracle check against scalar pair rebuild.
            expected = []
            for source, mask in enumerate(all_masks):
                for target, zones in enumerate(targets):
                    if mask & (1 << target):
                        for z_idx, (x, y, z, r) in enumerate(zones):
                            expected.append((target, z_idx, source, game._inside((x, y, z), all_probes[source], r)))
            assert sorted(actual) == sorted(expected)
            yield label, groups, stream, previous, lazy_bytes


def soa_volume_trials():
    """D42: Rate-sorted SpatialTimeVolumeSoA + union AABB quick-reject."""
    for label, points, volumes in game.volume_cases():
        for hit in (True, False):
            poses = points if hit else [(x, 32, z) for x, _, z in points]
            expected, full, old = game._scales(poses, volumes)
            soa = game.SpatialTimeVolumeSoA.build(volumes)
            actual, tests = soa.query(poses)
            assert actual == expected
            yield label, hit, full, old, tests


class GameplayDense(unittest.TestCase):
    def test_disjoint_repeated_queries_pay_for_all_target_placements(self):
        for label, groups, stream, previous, setup, writes in placement_trials():
            shared = label == "same four"
            self.assertEqual(setup, 4608)
            self.assertEqual(stream, 4096 * groups)
            self.assertEqual(previous, (584 if shared else 4168) * groups)
            self.assertEqual(writes, 72 * groups)
            self.assertEqual(setup + writes, 4680 if groups == 1 else 5184)
            self.assertEqual(setup + writes < previous, not shared and groups == 8)

    def test_stale_or_missing_placement_rebuilds_only_that_target(self):
        for _, masks, targets, probes in game.combat_cases():
            rows = tuple(map(game.Placement, targets))
            changed = (((32767, -32768, 0, 0),),) + targets[1:]
            self.assertEqual(game._batches(masks, changed, probes, rows)[1], 72 + 8)
            self.assertEqual(game._batches(masks, targets, probes, (None,) + rows[1:])[1], 72 + 128)
            self.assertEqual(game._batches(masks, targets, probes, rows[::-1])[1],
                             game._batches(masks, targets, probes)[1])
            self.assertRaises(ValueError, game._batches, masks, targets, probes, rows[:-1])
            self.assertRaises(ValueError, game.Placement, list(targets[0]))
            self.assertRaises(ValueError, game.Placement, (list(targets[0][0]),))

    def test_distinct_subjects_share_decoding_only(self):
        shared, distinct = game.panel_cases()
        self.assertIsNone(game.lane_program(shared[1]))
        _, choices, fields = distinct
        expected, baseline, ordinary = game._panel(choices, fields)
        self.assertEqual((baseline, ordinary), (4, 4))
        program = game.lane_program(choices)
        self.assertEqual(game.walk_lanes(program, fields), (expected, 3))
        for alternate in (None, (0, game.TERMS), (3, game.TERMS[::-1]),
                          (-1, game.TERMS), (3, ((0, True),) + game.TERMS[1:])):
            self.assertIsNone(game.lane_program(choices[:3] + [(1, alternate)]))

        class Reads:
            def __init__(self, fail):
                self.fail = fail
                self.keys = []

            def __getitem__(self, key):
                self.keys.append(key)
                return 0 if key == self.fail else 4

        # Fail at any comparison, or pass. Verify every actual field access
        # and ordered durable choice, even after changing all four subjects.
        for status in product(range(4), repeat=4):
            original = [Reads(fail) for fail in status]
            visible, _, _ = game._panel(choices, original)
            trial = [Reads(fail) for fail in status]
            result, decodes = game.walk_lanes(program, trial)
            self.assertEqual(result, visible)
            for before, after in zip(original, trial):
                # _panel evaluates its independent and optimized walks.
                self.assertEqual(before.keys, after.keys * 2)
            lengths = [len(row.keys) for row in trial]
            self.assertEqual(decodes, max(lengths))
            if status == (3, 3, 3, 3):
                self.assertEqual((sum(lengths), decodes), (12, 3))

    def test_minimum_includes_opening_scan_and_adverse_misses(self):
        for label, hit, full, old, scans, tests in volume_trials():
            self.assertEqual((full, old), (512, 32 if hit and label == "ascending" else 512))
            # Each visited candidate needs an exact check in these
            # fixtures, either one immediate minimum or every miss.
            self.assertEqual((scans, tests), (16, 32 if hit else 512))

    def test_lazy_on_demand_placement_and_soa_volumes(self):
        results = {(label, groups): lazy for label, groups, _, _, lazy in lazy_placement_trials()}
        self.assertEqual(results[("same four", 8)], 576)
        self.assertEqual(results[("disjoint", 1)], 128)
        self.assertEqual(results[("disjoint", 8)], 4608)
        for label, hit, full, old, tests in soa_volume_trials():
            self.assertEqual(full, 512)
            self.assertEqual(tests, 32)


def timings():
    """Optional host comparison. No timing threshold in qualification."""
    if not __debug__:
        raise RuntimeError("Require assertions for reference parity")

    def compare(label, ordinary, trial, n):
        samples = [[], []]
        for i in range(9):
            for j in (i % 2, 1 - i % 2):
                samples[j].append(timeit((ordinary, trial)[j], number=n) * 1e6 / n)
        before, after = map(median, samples)
        print(f"{label:38} {before:10.3f} {after:10.3f} {after / before - 1:+7.1%}")

    print("Median microseconds, nine alternating samples. Ordinary, trial, relative change.")
    for label, masks, targets, probes in game.combat_cases():
        for groups in (1, 8):
            args = masks * groups, targets, probes * groups
            compare(f"CB1 {label} x{groups} incl. oracle + sort",
                    lambda: game._batches(*args),
                    lambda: game._batches(*args, placements=tuple(map(game.Placement, targets))), 3)

    _, choices, fields = tuple(game.panel_cases())[1]
    program = game.lane_program(choices)

    def scalar(choices, fields):
        result = []
        for choice, (subject, terms) in choices:
            bound = fields[subject]
            for key, threshold in terms:
                if bound[key] < threshold:
                    break
            else:
                result.append(choice)
        return result

    assert scalar(choices, fields) == game.walk_lanes(program, fields)[0]
    compare("NV1 distinct, cooked tuples", lambda: scalar(choices, fields),
            lambda: game.walk_lanes(program, fields), 10000)

    for label, points, volumes in game.volume_cases():
        mask = (1 << len(volumes)) - 1
        for hit in (True, False):
            poses = points if hit else [(x, 32, z) for x, _, z in points]

            def sample(seed):
                first = first_minimum(volumes) if seed else None
                return [sample_rate(volumes, mask, i, p, first) for i, p in enumerate(poses)]

            compare(f"IS3 {label} {'covering' if hit else 'all miss'}",
                    lambda: sample(False), lambda: sample(True), 50)


def comparison_rows():
    for label, groups, stream, batched, lazy_bytes in lazy_placement_trials():
        if groups == 1 and label == "same four":
            continue
        name = "shared targets" if label == "same four" else "disjoint targets"
        scope = ("Cheaper of streaming and eight-lane batching vs lazy on-demand SoA placement + "
                 "register u64 masks. Builds placements only for repeated targets (0 B mask scratch).")
        yield (f"D36 {name} ×{groups}", "bytes written", min(stream, batched), lazy_bytes, scope)
    for label, hit, _, old, tests in soa_volume_trials():
        if not hit and label == "ascending":
            continue
        name = label + (" coverage" if hit else " misses")
        scope = ("Ordered scale pruning vs rate-sorted SpatialTimeVolumeSoA + union AABB quick-reject "
                 "for 32 actors (sorted once at volume publish).")
        yield (f"D42 {name}", "containment tests", old, tests, scope)


if __name__ == "__main__":
    if sys.argv[1:] == ["--timings"]:
        timings()
    else:
        unittest.main()
