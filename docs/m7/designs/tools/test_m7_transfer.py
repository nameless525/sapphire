"""Full service trajectory. Keep every local and process control."""
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_transfer as m
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_transfer as m


class Transfers(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.jobs = m.timeline()
        cls.receipts = m.example_releases(cls.jobs)

    def test_upload_caps_and_common_backing(self):
        result = m.run()
        self.assertEqual((result["transfer_us"], result["transfer_slack_us"],
                          result["shared_mapping_slack_us"]), (63511, 16489, 6453))
        self.assertEqual((result["mesh_frames"], result["minimum_worker_slack_us"],
                          result["last_remap_us"]), (41, 7246, 1899067))
        self.assertEqual(result["released"], (0, 0, 0, 0, 7, 13))
        self.assertEqual((result["decoded_bytes"], result["copy_bytes"]), (167772160, 46776320))
        self.assertEqual(result["loading"]["peak"], 1601267994)
        # Comfort needs both extra source pairs to retire, not only the old slots.
        self.assertEqual([(result[k]["comfort_margin"], result[k]["comfortable"])
                          for k in ("settled", "after_receipts")], [(-826446, 68), (7594930, 72)])
        self.assertEqual(result["loading"]["comfortable"], 0)
        for name in ("loading", "settled", "after_receipts"):
            row = result[name]
            self.assertEqual((row["eligible"], row["controls"]-row["eligible"], row["fit"]),
                             (72, 216, 72))
        self.assertEqual({j.frame for j in self.jobs}, set(range(57))-set(range(2, 48, 3)))
        done = 0
        for j in self.jobs:
            self.assertEqual(j.first, done)
            self.assertLessEqual(j.decoded, 4*m.MIB)
            self.assertLessEqual(j.size, j.decoded)
            done += j.count
            self.assertLessEqual(done, sum(m.BATCHES[:j.slab+1]))
        self.assertEqual(done, 80)

    def test_source_handoff_needs_its_own_terminal_evidence(self):
        packets, cuts, service, pins = m.stream_fixture()
        ends = m.source_examples()
        self.assertEqual(m.timeline(source_releases=ends), self.jobs)
        self.assertEqual(min(c.publish-e.released for c, e in zip(cuts, ends)), 500)
        self.assertEqual((2*257*m.w.PAGE+m.w.BOOKS)-m.w.SOURCE, 3506176)
        for i, end in enumerate(ends):
            limit = cuts[i].publish
            for changes in (dict(epoch=True), dict(ordinal=float(i)), dict(pages=256),
                            dict(stored_hash=packets[(i+1)%16].stored_hash), dict(worker=0),
                            dict(cache=end.unmapped), dict(unmapped=end.last_reader),
                            dict(released=limit), dict(last_reader=end.last_reader-1)):
                invalid = (*ends[:i], end._replace(**changes), *ends[i+1:])
                with self.assertRaises(BufferError):
                    m.timeline(source_releases=invalid)
        for invalid in (ends[:-1], ends[::-1], [*ends], (ends[0], *ends)):
            with self.assertRaises(BufferError):
                m.timeline(source_releases=invalid)
        # A clean remap one microsecond before the source handoff cannot
        # possibly fund the two subsequent ordered source receipts.
        late = cuts[0]._replace(last_reader=cuts[0].publish-1)
        renewed = pins[0]._replace(receipt=late, through=late.last_reader)
        replacement = (packets, (late, *cuts[1:]), service, (renewed, *pins[1:]))
        with self.assertRaises(BufferError):
            m.timeline(transfer=replacement)
        with self.assertRaises(BufferError):
            m.timeline(transfer=replacement, source_releases=(
                ends[0]._replace(last_reader=late.last_reader, unmapped=late.publish, released=late.publish+1),
                *ends[1:]))

    def test_even_slabs_free_exactly_one_frame_and_keep_every_slot(self):
        packets = set(range(2, 48, 3))
        for layout, idle, ends in (
                ("reserve", 24, (165734, 332400, 365734, 765734, 1432400, 1899067)),
                ("early", 56, (165734, 332400, 365734, 765734, 1365734, 1865734))):
            jobs = m.timeline(layout=layout)
            self.assertEqual(len(jobs), 40)
            self.assertEqual([j.frame for j in jobs], sorted(set(range(57))-packets-{idle}))
            self.assertEqual(m.boundaries(jobs, layout=layout)[1], ends)
            self.assertEqual([(j.first, j.count) for j in jobs], [(i, 2) for i in range(0, 80, 2)])
            self.assertEqual([sum(j.count for j in jobs if j.slab == i) for i in range(6)],
                             [8, 6, 2, 16, 24, 24])
            self.assertEqual(sum(j.size for j in jobs), 46776320)
            self.assertTrue(all(j.decoded == 4*m.MIB for j in jobs))
            self.assertEqual(min(j.submitted-j.ready for j in jobs), 7246)
            with self.assertRaises(ValueError):
                m.assess(jobs, self.receipts)
            with self.assertRaises(ValueError):
                m.assess(self.jobs, self.receipts, layout=layout)
        for name in ("", "even", None, 1, [], ("early",)):
            with self.assertRaises(ValueError):
                m.timeline(layout=name)
        for name, frames in (("original", 56), ("reserve", 56), ("early", 55)):
            with self.assertRaises(BufferError):
                m.timeline(m.Capacity(frames=frames), layout=name)
        self.assertEqual(len(m.timeline(m.Capacity(frames=56), layout="early")), 40)

    def test_even_reserves_do_not_infer_or_spend_early_releases(self):
        a = m.compare_layouts()
        reserved = a["original_dates"]
        early = a["early_with_earlier_releases"]
        late = a["early_with_original_releases"]
        for row in (reserved, early):
            self.assertEqual((row["loading"]["fit"], row["loading"]["eligible"],
                              row["settled"]["comfortable"]), (72, 72, 68))
            self.assertEqual(row["loading"]["peak"], 1601267994)
            self.assertEqual(row["settled"]["comfort_margin"], -826446)
        self.assertEqual((reserved["released"], early["released"], late["released"]),
                         ((0, 0, 0, 0, 7, 13), (0, 0, 0, 0, 8, 14), (0, 0, 0, 0, 0, 7)))
        self.assertEqual((late["loading"]["fit"], late["loading"]["margin"]), (66, -4286746))
        self.assertEqual(m.FINISH-early["last_remap_us"], 34266)
        self.assertEqual(m.FINISH-reserved["last_remap_us"], 933)
        jobs = m.timeline(layout="early")
        timely = m.example_releases(jobs, layout="early")
        tied = tuple(r._replace(released=r.released+1) for r in timely)
        self.assertLess(m.assess(jobs, tied, layout="early")["loading"]["fit"], 72)
        # The early dates keep the original 1.9 s final obligation. Neither
        # plan is a receipt for an earlier source drain.
        with self.assertRaisesRegex(ValueError, "source retirement"):
            m.assess(jobs, timely, layout="early", drains=(m.example_drains()[0]._replace(io=0),))

    def test_external_traffic_sensitivity_and_restricted_frame(self):
        ui = m.Screen(24, "fresh", 800000, 830400)
        actual = m.screen_plan((ui,), layout="reserve")[0]
        self.assertEqual((actual.frame, actual.start, actual.end, actual.remapped),
                         (24, 0, 995840, 832400))
        for wrong in (ui._replace(ready=ui.ready+actual.slack+1),
                      ui._replace(last_reader=830401), ui._replace(frame=23)):
            with self.assertRaises(BufferError):
                m.screen_plan((wrong,), layout="reserve")
        control = m.traffic_sensitivity(layout="reserve")
        self.assertEqual([i for i,n in enumerate(control) if n > 60000000], list(range(2,48,3)))
        self.assertEqual(max(control), 61088608)
        self.assertEqual(max(m.traffic_sensitivity(layout="reserve", render_bytes=51611392)), 60000000)
        initial = m.Screen(0, "fresh", 0, 30400)
        first, delayed = (m.traffic_sensitivity(layout="reserve", screens=(s,), mandatory=661504)
                          for s in (initial, ui))
        self.assertEqual((first[0], delayed[0], delayed[24]), (60045152, 58053472, 56014688))
        self.assertEqual(sum(first), sum(delayed))
        self.assertEqual(first[2::3], delayed[2::3])
        for bad in (-1, True, 1.0, 2**64):
            with self.assertRaises(ValueError):
                m.traffic_sensitivity(layout="reserve", mandatory=bad)

    def test_last_draw_and_grid_are_checked_before_publication(self):
        indices, draws = m.roster()
        bad = indices[-1]._replace(wide=indices[-1].wide[:-1]+b"\xff")
        with self.assertRaises(ValueError):
            m.preflight(indices[:-1]+(bad,), draws)
        fields = list(m.v.DRAW.unpack(draws[-1].record))
        fields[2] += 100
        position, *other = draws[-1].streams
        vertices = bytearray(position.data)
        vertices[123*8] ^= 1
        for change in (dict(record=draws[2].record), dict(generation=True),
                       dict(record=m.v.DRAW.pack(*fields)),
                       dict(streams=(position._replace(data=bytes(vertices)), *other)),
                       dict(relocatable=(True, False, True))):
            with self.assertRaises(ValueError):
                m.preflight(indices, draws[:-1]+(draws[-1]._replace(**change),))

    def test_reissued_receipts_cannot_redefine_work_or_destination(self):
        packets, cuts, service, pins = m.stream_fixture()
        for changed in (packets[::-1], (packets[0],)*16,
                        packets[:-1]+(packets[-1]._replace(stored_hash=bytes(32)),),
                        packets[:-1]+(packets[-1]._replace(output_hash=bytearray(packets[-1].output_hash)),)):
            schedule = m.w.schedule(changed)
            renewed = tuple(m.codec.Pin(c, 257, c.last_reader) for c in schedule)
            with self.assertRaises(ValueError):
                m.timeline(transfer=(changed, schedule, service, renewed))
        expected = m.destinations()
        self.assertEqual(m.timeline(ranges=expected), self.jobs)
        self.assertEqual([(d.start, d.end) for d in expected],
                         [(i << 22, (i+1) << 22) for i in range(16)])
        for wrong in (expected[::-1], expected[:-1], expected+(expected[-1],),
                      *(expected[:-1]+(expected[-1]._replace(**kw),)
                        for kw in (dict(epoch=True), dict(ordinal=15.0), dict(start=0),
                                   dict(end=m.w.LOGICAL+1), dict(output_hash=bytes(32)),
                                   dict(output_hash=bytearray(expected[-1].output_hash))))):
            with self.assertRaises(ValueError):
                m.timeline(ranges=wrong)
        tied = cuts[0]._replace(last_reader=cuts[0].publish)
        renewal = pins[0]._replace(receipt=tied, through=tied.last_reader)
        with self.assertRaises(BufferError):
            m.timeline(transfer=(packets, (tied, *cuts[1:]), service, (renewal, *pins[1:])))

    def test_complete_d19_screen_on_mesh_frames_only(self):
        for mode, size, slack in (("cold", 739840, 4367), ("warm", 663808, 4509),
                                  ("fresh", 995840, 3891)):
            screens = tuple(m.Screen(j.frame, mode, j.ready, j.remapped-2000) for j in self.jobs)
            spans = m.screen_plan(screens)
            self.assertEqual(len(spans), 41)
            self.assertEqual(min(s.slack for s in spans), slack)
            for span, job in zip(spans, self.jobs):
                self.assertEqual((span.start, span.end, span.remapped),
                                 (job.size, job.size+size, job.remapped))
                self.assertLessEqual(span.end, m.STAGE)
            first = screens[0]
            self.assertEqual(m.screen_plan((first._replace(ready=first.ready+slack),))[0].slack, 0)
            for bad in (dict(ready=first.ready+slack+1), dict(last_reader=30401),
                        dict(last_reader=25399), dict(extra=m.STAGE-spans[0].end+1)):
                with self.assertRaises(BufferError):
                    m.screen_plan((first._replace(**bad),))
            for frame in range(2, 48, 3):
                with self.assertRaisesRegex(BufferError, "entire mapping"):
                    m.screen_plan((first, first._replace(frame=frame)))
            for bad in ((first, first), screens[::-1], (first._replace(epoch=True),),
                        (first._replace(mode="mixed"),), (first._replace(extra=-1),)):
                with self.assertRaises(ValueError):
                    m.screen_plan(bad)

    def test_stale_or_unfunded_trajectory(self):
        for kw in (dict(frames=56), dict(pending=1), dict(fence=6000),
                   dict(source=160*m.MIB), dict(submit=401), dict(stage=256*m.MIB)):
            with self.assertRaises(BufferError):
                m.timeline(m.Capacity(**kw))
        for bad in (True, -1, 1.0):
            with self.assertRaises(ValueError):
                m.timeline(m.Capacity(frames=bad))
        for change in (-1, 1):
            with self.assertRaises(BufferError):
                m.timeline(reserved=m.MANDATORY[:-1]+(m.MANDATORY[-1]+change*m.w.PAGE,))
        packets, cuts, service, pins = m.stream_fixture()
        for changed in (service._replace(other_leaf_jobs=1), service._replace(os_pending=1),
                        service._replace(stage=6*m.MIB)):
            with self.assertRaises(BufferError):
                m.timeline(transfer=(packets, cuts, changed, pins))
        with self.assertRaises(ValueError):
            m.assess(self.jobs[:-1]+(self.jobs[-1]._replace(frame=55),), self.receipts)

    def test_retirement_equality_never_spends_credit(self):
        def assess(rows, **kw):
            return m.assess(self.jobs, rows, **kw)
        old = self.receipts
        self.assertLess(assess(old, pressure=1601267993)["loading"]["fit"], 72)
        both = m.example_drains()
        self.assertEqual(assess(old, drains=both, extra=7594930)["settled"]["comfortable"], 72)
        self.assertLess(assess(old, drains=both, extra=7594931)["settled"]["comfortable"], 72)
        # Each retained pair costs its two sources again.
        held = assess(old, drains=both[:1])
        self.assertEqual(held["settled"]["comfort_margin"], 7594930-4210688)
        tied = tuple(d._replace(released=d.released+1) for d in old)
        denied = assess(tied)
        self.assertEqual(denied["released"], (0, 0, 0, 0, 0, 7))
        self.assertEqual(denied["old_at_end"], 67)
        self.assertLess(denied["loading"]["fit"], 72)
        for bad in (dict(slot=1), dict(epoch=True), dict(fence=old[0].released),
                    dict(last_reader=0), dict(released=-1)):
            with self.assertRaises(ValueError):
                assess((old[0]._replace(**bad),)+old[1:])
        a, b = m.example_drains()
        for ds in ((a, a), (a._replace(epoch=2),), (a._replace(worker=a.unmapped),),
                   (a._replace(io=0),), (b._replace(pair=False),)):
            with self.assertRaises(ValueError):
                assess(old, drains=ds)
        self.assertEqual(assess(old, drains=(a._replace(released=m.FINISH),))["source_credit"], 0)
        for n in (3, 4):
            late = tuple(d._replace(released=m.FINISH) for d in old[-n:])
            q = assess(old[:-n]+late, drains=(a,b))
            self.assertEqual(q["settled"]["comfortable"] == 72, n == 3)


if __name__ == "__main__":
    unittest.main()
