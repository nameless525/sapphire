"""Replay engineering and production calendars and corrupt individual witness fields."""
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_delivery, m7_production, m7_staffing, m7_work
    from .m7_acceleration_audit import audit
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_delivery
    import m7_production
    import m7_staffing
    import m7_work
    from m7_acceleration_audit import audit


class AccelerationAuditTests(unittest.TestCase):
    five = dict.fromkeys("ABH", ("12345",) * 5)
    helpers = dict(five, A=five["A"] + ("15", "1"))

    @classmethod
    def setUpClass(cls):
        index = cls.index = m7_work.WorkIndex()

        def witness(priced):
            _, schedule = m7_staffing.compare(index.packages, index._edges, index.phase, priced=priced)
            return {k: (j.owner or 0, j.start, j.end, 0, 0)
                    for k, j in schedule.items() if k in index.phase}

        cls.jobs = witness(True)
        cls.free = witness(False)

    def test_production_rejects_partial_batches_and_conflicting_bookings(self):
        for days in (34, 40, 59):
            plan = m7_production.production(days, full=True)
            rows = plan["bookings"]
            for batch in range(1, 5):
                for role in ("writing", "art", "translation", "studio"):
                    with self.subTest(days=days, batch=batch, role=role):
                        partial = rows.copy()
                        partial.remove(next(b for b in rows if b[0] == role and b[2] == batch))
                        with self.assertRaises(ValueError):
                            m7_production.audit(days, partial)
            with self.assertRaisesRegex(ValueError, "Review coverage"):
                m7_production.audit(days, rows[:-1])
            with self.assertRaisesRegex(ValueError, "Production overlap"):
                m7_production.audit(days, rows + [rows[0]])
            with self.assertRaisesRegex(ValueError, "Incomplete locale review"):
                m7_production.audit(days, rows[:-1] + [["review", 9, 0, days - 10, days]])
            with self.assertRaisesRegex(ValueError, "downstream window"):
                m7_production.audit(days, [["studio", 1, 1, 0, 4]])
            # Preserve total words and every occupied slot but change the batch
            # on one translation day. A total-effort check alone misses this.
            changed = rows.copy()
            i = next(i for i, b in enumerate(rows) if b[0] == "translation" and b[2] == 4)
            changed[i] = [*rows[i][:2], 3, *rows[i][3:]]
            with self.assertRaisesRegex(ValueError, "translation batch"):
                m7_production.audit(days, changed)

    def test_production_and_h_gate_replay(self):
        live = m7_delivery.build(self.index)
        m7_delivery.validate(self.index.packages, live)
        for key in ("LC8", "L32"):
            job = live["jobs"][key]
            changed = {**live["jobs"], key: dict(job, start=job["start"] - .5)}
            with self.assertRaisesRegex(ValueError, "LC8" if key == "LC8" else "H precedes"):
                m7_delivery.validate(self.index.packages, dict(live, jobs=changed))
        for field in ("bookings", "evidence_required"):
            incomplete = dict(live["production"])
            del incomplete[field]
            with self.assertRaisesRegex(ValueError, "S107.Q"):
                m7_delivery.validate(self.index.packages, dict(live, production=incomplete))

    def test_five_owner_models_and_interface_accounting(self):
        self.assertEqual((len(self.jobs), len(self.jobs.keys() - self.index.packages.keys())), (486, 75))
        audit(self.index, self.jobs, {}, self.five, 1)
        audit(self.index, self.free, {}, self.five, 1, priced=False)
        for key in ("I20", "I20.capture", "R3.mobile", "D7.interface"):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "duration"):
                audit(self.index, {**self.jobs, key: self.free[key]}, {}, self.five, 1)
        missing = self.jobs.copy()
        del missing["D7.interface"]
        with self.assertRaisesRegex(ValueError, "exactly"):
            audit(self.index, missing, {}, self.five, 1)
        for row in ((0, 108, 108, 0, 0), (1, 107, 107, 0, 0)):
            with self.assertRaises(ValueError):
                audit(self.index, {**self.free, "M3.vehicle": row}, {}, self.five, 1, priced=False)
        for key, priced in (("I20.capture", True), ("D3", False)):
            with self.assertRaisesRegex(ValueError, "Only priced"):
                audit(self.index, self.jobs, {key: (1, 14, 7, 5, 8)}, self.five, 1, priced=priced)

    def test_dependencies_releases_and_merge(self):
        # D5 needs ED12 and not D3. Move it and whatever comes after it behind D3's end.
        later = {k: (slot, *((a + 13, b + 13) if a >= 50 else (a, b)), *helpers)
                 for k, (slot, a, b, *helpers) in self.jobs.items()}
        # ED12 may finish during D3, but its final half-day must remain clear.
        audit(self.index, dict(later, ED12=(6, 45, 62, 0, 0)), {}, self.helpers, 1)
        for key, start, message in (("ED12", 46, "finish join"), ("D2", 27, "ready"),
                                    ("O0", later["O0"][1] - 1, "ready"), ("L32", later["L32"][1] - 1, "ready"),
                                    ("LC2", later["GK0"][2] - 1, "S107.Q")):
            slot, old, end, *_ = later[key]
            row = (6 if key == "ED12" else slot, start, start + end - old, 0, 0)
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, message):
                audit(self.index, {**later, key: row}, {}, self.helpers, 1)

    def test_split_work_and_worker_intervals(self):
        split = {"D3": (1, 14, 7, 5, 8)}
        # Any of the five can do any job, so the one who has D3 becomes slot 1, which every row below names.
        swap = {1: self.jobs["D3"][0], self.jobs["D3"][0]: 1}
        jobs = {k: (swap.get(slot, slot), *row) for k, (slot, *row) in self.jobs.items()}
        # ED12 and ED14 a day earlier, so that D3's shortest case keeps its last half-day after them.
        early = {k: (slot, a - 2, b - 2, *row) for k, (slot, a, b, *row) in jobs.items() if k in ("ED12", "ED14")}
        jobs = dict(jobs, D3=(1, 28, 53, 6, 7), **early)
        audit(self.index, jobs, split, self.helpers, 1)
        # Slot 6 is free at the end of the side work, before D3 finishes.
        audit(self.index, dict(jobs, ED13=(6, 36, 47, 0, 0)), split, self.helpers, 1)
        with self.assertRaisesRegex(ValueError, "overlaps"):
            audit(self.index, dict(jobs, ED13=(6, 35, 46, 0, 0)), split, self.helpers, 1)
        audit(self.index, dict(jobs, D3=(1, 28, 51, 6, 7)), split, self.helpers, 0)
        audit(self.index, dict(jobs, D3=(1, 28, 57, 6, 0)), {"D3": (1, 19, 7, 0, 8)}, self.helpers, 1)
        for pieces in ((1, 15, 7, 5, 7), (1, 14, 6, 5, 8), (0, 15, 7, 5, 8),
                       (1, 14, 5, 7, 8), (1, 10, 12, 4, 8), (True, 14, 7, 5, 8)):
            with self.subTest(pieces=pieces), self.assertRaises(ValueError):
                audit(self.index, jobs, {"D3": pieces}, self.helpers, 1)
        for row in ((1, 28, 52, 6, 7), (1, 28, 53, 6, 0), (1, 28, 53, 6, 6),
                    (1, 28, 53, 1, 7), (1, 28, 53, 3, 7), (1, 28, 53, 6, 8),
                    (True, 28, 53, 6, 7), (1, 28.0, 53, 6, 7)):
            with self.subTest(row=row), self.assertRaises(ValueError):
                audit(self.index, dict(jobs, D3=row), split, self.helpers, 1)
        with self.assertRaisesRegex(ValueError, "Unqualified"):
            audit(self.index, jobs, split, dict(self.helpers, A=self.five["A"] + ("1", "2")), 1)


if __name__ == "__main__":
    unittest.main()
