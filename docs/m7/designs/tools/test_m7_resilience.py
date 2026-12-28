"""Cross-check the allocation schedule and the last physical campaign step."""
from itertools import accumulate, product
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_resilience as m, test_m7_prefix_resume as prefix
    from . import test_m7_booking_cycle as book
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_resilience as m
    import test_m7_prefix_resume as prefix
    import test_m7_booking_cycle as book


def independently(batches, lag):
    # 80 complete 2 MiB predecessors at entry. Destinations live together.
    built = [0] + list(accumulate(batches))
    return max((80-built[max(0, j-1-lag)])*2097152 + (2*n+j)*262144 + n*32768
               for j, n in enumerate(built[1:], 1))


class Resilience(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = m.report()
        cls.matrix = cls.data["joint"]

    def test_local_rejections_and_same_process_owners(self):
        self.assertEqual(self.data["original_without_joint"]["fit"], 55)
        self.assertEqual(self.data["work"]["loads"], dict.fromkeys(("MLA","MLB","MHA","MHB"),48))
        self.assertEqual(m.fixed_increment(), 27_312_128)
        self.assertEqual(self.data["keys"]["compact"], 45)
        for name, row in self.matrix.items():
            self.assertEqual((row["controls"], row["eligible"]), (288, 72), name)
        for name, fit, comfortable, peak in (
                ("extended", 72, 21, 1550543130), ("window_only", 72, 53, 1493920026),
                ("pooled", 72, 72, 1444096282), ("pooled_late", 72, 72, 1449568538),
                ("stress", 68, 0, 1611901210), ("fixed_private_surface", 72, 62, 1470769434),
                ("fixed_late", 72, 72, 1455843610), ("split_late", 72, 72, 1456892186),
                ("one_allocation", 62, 0, 1626532122), ("split_migration", 72, 0, 1609230618),
                ("split_delayed", 68, 0, 1618405658), ("split_hot", 40, 0, 1676339482),
                ("staged", 72, 0, 1600317722), ("staged_delayed", 68, 0, 1613949210),
                ("six", 72, 0, 1600579866), ("six_late", 72, 72, 1457154330)):
            r = self.matrix[name]
            self.assertEqual((r["fit"], r["comfortable"], r["peak"]), (fit, comfortable, peak), name)
        plan = m.Route("grid", m.SPLIT, "window", "fixed", 1, 1)
        for base, new in zip(m.ml.placements(), m.placements(plan, extra=m.JOINT)):
            self.assertEqual(new[:7], base[:7])
            self.assertEqual(new.comfortable, base.textures == 400 and base.geometry == 45)
            # Geometry is distinct from WL4. A charged clip copy stays live.
            with self.assertRaises(ValueError):
                m.h.assess(new)

    def test_minimum_independent_of_planner(self):
        # All complete monotone partitions. Different batch sizes, immediate
        # releases, late receipts and the fully retained case.
        for count, cap in ((3, 40), (4, 28), (5, 18)):
            def covers(left, n):
                if not n:
                    if not left:
                        yield ()
                    return
                for x in range(max(1, left-(n-1)*cap), min(cap, left-n+1)+1):
                    for rest in covers(left-x, n-1):
                        yield (x,)+rest
            plans = tuple(covers(80, count))
            for lag in range(count):
                goal = min(independently(p, lag) for p in plans)
                chosen = m.stages(count, cap, lag)
                self.assertIn(chosen, plans)
                self.assertEqual(independently(chosen, lag), goal)
        self.assertEqual(m.stages(5, 24, 2), (7, 6, 19, 24, 24))
        self.assertEqual(m.stages(6, 24, 3), (7, 6, 1, 18, 24, 24))
        self.assertLess(self.matrix["staged"]["peak"], self.matrix["split_migration"]["peak"])

    def test_disjoint_slab_addresses_wide_and_narrow(self):
        v, f = m.vertex, m.fixed
        pool = v.plan(v.grid())
        programs = f.programs(compact=True)
        for sizes in (m.stages(5, 24, 2), m.stages(6, 24, 3)):
            start = total = 0
            for n in sizes:
                rows = pool.rows[start:start+n]
                planes = [row.streams[i].data for i in (0, 1) for row in rows]
                slab = b"".join(planes + [rows[0].streams[2].data])
                total += len(slab)
                for i, row in enumerate(rows):
                    v.bind(pool, start+i, row, epoch=1, generation=11)
                    offsets = i*v.IMAGE, (i+n)*v.IMAGE, 2*n*v.IMAGE
                    for begin, image in zip(offsets, row.streams):
                        self.assertEqual(slab[begin:begin+v.IMAGE], image.data)
                    for level, width in product(range(3), (2, 4)):
                        _, _, limit = f.route_list(programs, start+i, level, width)
                        for index in (0, limit-1):
                            self.assertEqual(f.legacy_vertex(slab, index, limit, offsets=offsets),
                                             f.legacy_vertex(b"".join(s.data for s in row.streams),
                                                             index, limit))
                start += n
            self.assertEqual((start, total), (80, (160+len(sizes))*262144))

    def test_pressure_one_byte_earlier_and_retained_owners(self):
        late = m.Route("grid", m.SURFACE, "window", "fixed", 1, 1)
        peak = self.matrix["fixed_late"]["peak"]
        def totals(route, **kw):
            return m.summary(m.placements(route, extra=m.JOINT, **kw))
        for i in (0, 1):
            quote = totals(late, pressure=peak-i)
            self.assertEqual(quote["effective_comfort_margin"], -i)
            self.assertEqual(quote["comfortable"] == 72, i == 0)
            self.assertEqual(totals(late._replace(streams=(80,80,16+i)))["comfortable"] == 72, i == 0)
            self.assertEqual(totals(late._replace(wide=4+i))["comfortable"] == 72, i == 0)
            case = m.migration(block=24, lag=3, batches=m.stages(6,24,3),
                               extra=m.JOINT+10032870+i)
            self.assertEqual(case["margin"], -i)
            self.assertEqual(case["fit"] == 72, i == 0)
        self.assertEqual(totals(late._replace(prior_streams=161))["peak"], peak+42205184)
        self.assertEqual(totals(late._replace(prior_lists=2))["peak"], peak+2*638976)
        self.assertEqual(totals(late._replace(queue="overlap"))["peak"], peak+64*m.ml.MIB)

    def test_forged_or_unfunded_physical_inputs(self):
        for v in (True, -1, 0.0):
            with self.assertRaises(ValueError):
                m.report(extra=v)
            with self.assertRaises(ValueError):
                m.migration(lag=v)
        for bad in ((79,), (True,79), (40,40), (0,16,16,16,16,16), [16]*5):
            with self.assertRaises(ValueError):
                m.migration(batches=bad)
        for bad in ((4,19,0), (81,1,1), (True,80,0)):
            with self.assertRaises(ValueError):
                m.stages(*bad)
        for keys in (dict(queue="late"), dict(thermal=False), dict(topology_classes=True),
                     dict(wide=81), dict(pins=3), dict(streams=(1,0,1)), dict(prior_lists=-1)):
            with self.assertRaises(ValueError):
                m.placements(m.Route(**keys))

    def test_recovered_appointment_with_the_full_successor_cut(self):
        # The live occurrence is due at J, so its previous service was 41.
        # This is a *confirmed* sensitivity. No speculative dirty allowance
        # for bookings can be inferred from the seven undo ranges.
        opening = book.follow.separate_opening(4,22)
        queue, prior = book.service(book.Calendar(opening), 41, 1, 2)
        proposal = book.plan(book.due(opening,1), queue, prior, book.approved(prior,queue), 42, 3)
        work = proposal[2]
        self.assertEqual(work[:4], (10,2,8,10))
        self.assertTrue(book.fits(work, True, 2))
        self.assertFalse(book.fits(work, True, 3))
        j = prefix.j
        cut = j.limits.FUNDED._replace(other=j.limits.Load(sum(work[:4])+2,0,0),
                commands=32, held=14, retiring=tuple(range(14)), last_use=(41,)*34+(42,)*15)
        seal = j.Seal()
        evidence = prefix.attestation(seal, True)
        for denied in (cut._replace(last_use=(41,)*33+(42,)*16),
                       cut._replace(retiring=tuple(range(13))), cut._replace(commands=33),
                       cut._replace(other=j.limits.Load(33,0,0))):
            bad = prefix.Compatible(care=True, service_cut=denied)
            self.assertFalse(bad.resume(evidence=evidence, switch=prefix.replacement(seal)))
            self.assertEqual(bad.spent, 2)
        hold = prefix.Compatible(care=True, service_cut=cut)
        self.assertTrue(hold.resume(evidence=evidence, switch=prefix.replacement(seal)))
        self.assertEqual((hold.spent, hold.installed.clock.steps), (48, 42))
        visits = prefix.bind_visits(seal, (v.item for v in prefix.owners.LOCKED))
        offer = prefix.owners.primary(visits, ("seam",)).offer
        _, _, (_, receipt) = hold.projection(True, offer)
        self.assertEqual(receipt.paid, 4)
        closed, successor = book.commit(*proposal, current=queue, extra=2)
        self.assertEqual((closed.cursor, successor.step), (2848,42))
        self.assertEqual(self.matrix["six_late"]["comfortable"], 72)


if __name__ == "__main__":
    unittest.main()
