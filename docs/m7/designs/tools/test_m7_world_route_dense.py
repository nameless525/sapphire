"""WS2 dense-row controls. Pass --report for optional Python CPU medians."""
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import world
    from .test_m7_frontier_mask import cases
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import world
    from test_m7_frontier_mask import cases


N = 4096


def fan():
    graph = [[] for _ in range(N)]
    graph[0] = [(j, 1, j) for j in range(1, N)]
    return graph


def attempt(csr, goal, *, blocked=(), checkpoint=None):
    work = world._OrderWork()
    slices = list(world._route_slices(csr, goal, True, blocked=blocked,
                                      checkpoint=checkpoint, mask_work=work))
    return slices, work


class OrderedRows(unittest.TestCase):
    def compare(self, csr, goal, *, blocked=(), checkpoint=None, flat=False):
        """Check every charged slice, with closure filtering only on the heap side."""
        opened = [[arc for arc in row if arc[2] not in blocked] for row in csr.graph]
        ordered, work = attempt(csr, goal, blocked=blocked, checkpoint=checkpoint)
        self.assertEqual([k for step in ordered for k in step.extracted], world._heap_order(opened, goal))
        costs = []
        for indexed, counters in ((True, None), (True, world._MaskWork()), (False, None)):
            if not indexed and not flat:
                break
            steps = list(world._route_slices(csr, goal, indexed, blocked=blocked,
                                              checkpoint=checkpoint, mask_work=counters))
            self.assertEqual([step[:2] for step in ordered], [step[:2] for step in steps])
            for step, ref in zip(ordered, steps):
                self.assertLessEqual(max(len(step.extracted), step.inspections), world.QUOTA)
                self.assertLessEqual(step.comparisons, 63_992 if checkpoint else 61_695)
                if indexed:
                    self.assertLessEqual(step.comparisons, ref.comparisons + (N - 1) * work.fallbacks)
            costs.append(sum(step.comparisons for step in steps))
        self.assertLessEqual(work.admissions, 1)
        self.assertLessEqual(work.fallbacks, work.admissions)
        self.assertLessEqual(work.cursor_probes, N + 3)
        return ordered, work, costs

    def test_dense_reuse_keeps_repairs_and_charges_cold_checks(self):
        csr = world._RouteOrder(fan())
        self.assertEqual(csr.sources, (0,))
        self.assertEqual((csr.target_checks, csr.rank_checks), (4094, 4094))
        first, work, costs = self.compare(csr, 1, flat=True)
        self.assertEqual(costs, [4127, 4102, 4095])
        self.assertEqual([(s.inspections, s.comparisons) for s in first], [(1800, 0), (1800, 0), (495, 0)])
        self.assertEqual((work.cursor_updates, work.cursor_probes, work.leaf_reads,
                          work.internal_pairs, work.directory_probes, work.lane_visits),
                         (4095, 4, 0, 0, 1, 0))
        # Eight distinct closure cuts reuse the same immutable order, never
        # a previous winner. Include both cold predicates in the comparison.
        costs = [0, 0, 0]
        for i in range(8):
            steps, counts, control = self.compare(csr, 1, blocked={N - 1 - i}, flat=True)
            costs = [a + b for a, b in zip(costs, control)]
            self.assertEqual(steps[-1].extracted, [(1, 1, 1, 1)])
            self.assertEqual(sum(s.comparisons for s in steps), 0)
            self.assertEqual(counts.cursor_updates, 4094)
        self.assertEqual(costs, [33_016, 32_808, 32_760])
        last, work, costs = self.compare(csr, N - 1)
        self.assertEqual(costs, [69_631, 32_760])
        self.assertEqual(sum(s.comparisons for s in last), 0)
        self.assertEqual((work.cursor_updates, work.cursor_probes, work.internal_pairs), (8189, 4098, 0))

    def test_checkpoint_forgets_mode_and_rebuilds_before_next_inspection(self):
        csr = world._RouteOrder(fan())
        for cut in (1799, 1800, 1801, 3600, 4095):
            with self.subTest(cut=cut):
                steps, work, _ = self.compare(csr, 1, checkpoint=cut)
                self.assertEqual(work.restore_probes, N)
                self.assertEqual(work.admissions, 1)
                if cut == 1800:
                    self.assertEqual([s.comparisons for s in steps], [1799, 1804, 499])

    def test_empty_prefix_and_one_arc_left_before_admission(self):
        graph = fan()
        for stop in (1800, 3600, 4095):
            steps, work, _ = self.compare(world._RouteOrder(graph), min(stop + 1, N - 1),
                                           blocked=set(range(1, stop + 1)))
            expected = [] if stop == N - 1 else [(1, 1, stop + 1, stop + 1)]
            self.assertEqual(steps[-1].extracted, expected)
            self.assertEqual(work.admissions, 1)
        # Leave just one inspection for the next hop, spanning four slices.
        graph[0] = [(N - 1, 2, i) for i in range(1799)]
        graph[-1] = [(i, 1, 5000 + i) for i in range(1, N - 1)]
        steps, work, _ = self.compare(world._RouteOrder(graph), N - 2)
        self.assertEqual([s.inspections for s in steps[:4]], [1800, 1800, 1800, 493])
        self.assertEqual(work.cursor_probes, N + 2)

    def test_mixed_route_retains_the_joint_selector_bound(self):
        # Accounting includes an off-step rebuild in the same trace as a
        # switch back to the tree. The root is visited only once per batch.
        touches = 2 * world.QUOTA
        batches = world.QUOTA + 2
        self.assertEqual(15 * touches + batches + 2 * (N - 1), 63_992)
        self.assertLess(63_992, 65_536)
        graph = fan()
        graph[1] = [(N - 1, 0, N)]  # the blocked direct destination is new
        csr = world._RouteOrder(graph)
        steps, work, _ = self.compare(csr, N - 1, blocked={N - 1}, checkpoint=N)
        self.assertEqual(steps[-1].extracted[-1], (1, 2, 1, N - 1))
        self.assertEqual((work.fallbacks, work.promotion_probes, work.restore_probes), (1, N, N))

    def test_equal_scores_on_second_hop_and_cancellation_across_cuts(self):
        graph = [[] for _ in range(N)]
        # Reverse outgoing edge IDs lose to inherited first-edge and node order.
        high = (1 << 32) - 1
        graph[0] = [(N - 1, high, 0)]
        graph[-1] = [(i, high, N - 1 - i) for i in range(1, N - 1)]
        csr = world._RouteOrder(graph)
        self.assertEqual(csr.sources, (N - 1,))
        steps, work, _ = self.compare(csr, 1)
        self.assertEqual(steps[-1].extracted, [(2 * high, 2, 0, 1)])
        self.assertEqual(work.admissions, 1)
        # A closure arrives while the high-degree second hop is in progress.
        for cuts in (1, 2):
            pending = world._route_slices(csr, 1, True, mask_work=world._OrderWork())
            paid = [next(pending) for _ in range(cuts)]
            self.assertEqual(paid, steps[:cuts])
            self.assertEqual(sum(s.inspections for s in paid), cuts * 1800)
            pending.close()
            self.assertEqual(list(pending), [])
            closed, work, _ = self.compare(csr, 1, blocked={N - 2})
            self.assertEqual(closed[-1].extracted[-1][3], N - 2)
            self.assertNotIn(1, [k[3] for s in closed for k in s.extracted])
            self.assertEqual(work.cursor_updates + work.updates, 2 * (N - 2))
        closed, work, _ = self.compare(csr, 1, blocked={0})
        self.assertEqual([s.inspections for s in closed], [1])
        self.assertEqual(work.admissions, 0)

    def test_mixing_hops_repairs_unchanged_winner_index_after_decrease(self):
        graph = fan()
        graph[0] = [(i, i, i) for i in range(1, N)]
        graph[1] = [(16, 0, N)]
        csr = world._RouteOrder(graph)
        self.assertEqual(csr.sources, (0,))
        # Node 16 is still the best of 16..23, but must now beat node 2.
        mixed, work, _ = self.compare(csr, 16, flat=True)
        self.assertEqual(mixed[-1].extracted[-1], (1, 2, 1, 16))
        self.assertEqual(work.fallbacks, 1)
        self.assertEqual(work.promotion_probes, N)
        self.assertEqual(mixed[-1].comparisons, 4093)
        restored, work, _ = self.compare(csr, 16, checkpoint=N)
        self.assertEqual((work.promotion_probes, work.restore_probes), (N, N))
        self.assertEqual(restored[-1].comparisons, 2 * 4093)
        closed, work, _ = self.compare(csr, 16, blocked={N})
        self.assertEqual(closed[-1].extracted[-1], (16, 1, 16, 16))
        self.assertEqual(work.fallbacks, 0)
        self.assertEqual(sum(s.comparisons for s in closed), 0)

    def test_overlapping_sources_cannot_join_ordered_frontier(self):
        graph = [[] for _ in range(N)]
        graph[0] = [(1, 0, 1), (2, 3, 2)]
        graph[1] = [(i, 1, i) for i in range(3, N)]
        csr = world._RouteOrder(graph)
        self.assertEqual(csr.sources, (1,))
        mixed, work, _ = self.compare(csr, 3)
        self.assertEqual(work.admissions, 0)
        self.assertGreater(sum(s.comparisons for s in mixed), 0)
        _, work, _ = self.compare(csr, 3, blocked={2})
        self.assertEqual(work.admissions, 1)

    def test_unsorted_duplicate_or_reweighted_row_does_not_reuse_proof(self):
        graph = fan()
        old = world._RouteOrder(graph)
        for change in ((N - 1, 0, N - 1), (N - 1, 1, 0), (1, 1, N - 1)):
            graph[0][-1] = change
            edited = world._RouteOrder(graph)
            self.assertEqual(edited.sources, ())
            steps, work, costs = self.compare(edited, 1)
            self.assertEqual(work.admissions, 0)
            self.assertEqual(sum(s.comparisons for s in steps), costs[1])
        self.assertEqual(old.graph[0][-1], (N - 1, 1, N - 1))
        with self.assertRaises(TypeError):
            old.graph[0][-1] = (1, 1, N - 1)
        with self.assertRaises(ValueError):
            world._RouteOrder([[(1, False, 4)]] + [[] for _ in range(7)])
        for invalid in (True, 0, 1.5, 16385):
            with self.assertRaises(ValueError):
                attempt(old, 1, checkpoint=invalid)

    def test_full_directory_and_interleaved_closures(self):
        rng = Random(92357)
        graph = [[] for _ in range(2048)]
        # At most nine rows can exceed 1,800 arcs. A strict subset of
        # destinations survives the closure cut. Some rows compete later.
        for i in range(9):
            graph[i] = [(j, j // 700, i * 1801 + j) for j in range(1, 1802)]
        graph[-1] = [(0, 0, k) for k in range(16_210, 16_385)]
        csr = world._RouteOrder(graph)
        self.assertEqual(csr.sources, tuple(range(9)))
        self.assertEqual(csr.rank_checks, 9 * 1800)
        for goal in (0, 1, 700, 1800, 2047):
            blocked = {k for k in range(1, 16_385) if rng.randrange(10) == 0}
            self.compare(csr, goal, blocked=blocked)
        graph[-1].append((0, 0, 0))
        with self.assertRaisesRegex(ValueError, "capacity"):
            world._RouteOrder(graph)

    def test_unqualified_corridor_retains_packed_cost(self):
        _, graph, goal = next(cases())
        csr = world._RouteOrder(graph)
        self.assertEqual(csr.sources, ())
        _, work, costs = self.compare(csr, goal)
        self.assertEqual(costs, [98_647, 29_132])
        self.assertEqual((work.admissions, work.cursor_probes), (0, 0))


def report():
    """Rotate warm calls on the same validated CSR. Count cold preparation separately."""
    import gc
    from statistics import median
    from time import process_time_ns

    print("Python process CPU ms, including counter updates, excluding graph construction")
    for name, graph, goal in cases():
        csr = world._RouteOrder(graph)

        def solve(indexed=True, counter=None):
            work = counter() if counter else None
            return list(world._route_slices(csr, goal, indexed, mask_work=work))

        methods = [("tree", solve), ("packed", lambda: solve(True, world._MaskWork)),
                   ("cursor trial", lambda: solve(True, world._OrderWork))]
        if name == "fan-first":
            methods[:0] = [("validate only", lambda: world._validate_arcs(graph)),
                           ("freeze, validate, certify", lambda: world._RouteOrder(graph)),
                           ("flat", lambda: solve(False))]
        samples = {label: [] for label, _ in methods}
        for i in range(21 if name == "fan-first" else 11):
            offset = i % len(methods)
            for label, measure in methods[offset:] + methods[:offset]:
                gc.collect()
                start = process_time_ns()
                measure()
                samples[label].append((process_time_ns() - start) / 1e6)
        for label, values in samples.items():
            print(f"{name:10} {label:27} n={len(values)} median {median(values):7.3f}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        report()
    else:
        unittest.main()
