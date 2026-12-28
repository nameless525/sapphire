"""Same work, clock and remap cuts for both ML split-copy experiments."""
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_split_transfer as s, test_m7_split_mesh as mesh
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_split_transfer as s
    import test_m7_split_mesh as mesh


m, w = s.m, s.w
EARLY, FIXED = "early", "fixed"


def altered(xs, i, **changes):
    return xs[:i]+(xs[i]._replace(**changes),)+xs[i+1:]


class SplitTransfer(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.inputs = m.stream_fixture()
        cls.sources = m.source_examples()
        cls.old = m.example_releases(m.timeline())
        cls.early = s.permit(EARLY)
        cls.rows = s.plan(cls.early)

    def quote(self, **overrides):
        params = dict(grant=self.early, receipts=self.rows, releases=self.old,
                      source_releases=self.sources)
        return s.assess(**dict(params, **overrides))

    def test_complete_payloads_and_shifts(self):
        for name, free, first, ui in ((EARLY, (10,), 2*s.MIB, 995_840),
                                      (FIXED, (5, 11), 1_966_080, 0)):
            contract = s.permit(name)
            rows = s.plan(contract)
            stat = self.quote(grant=contract, receipts=rows)
            self.assertEqual([x.frame for x in rows], list(range(57)))
            self.assertEqual(tuple(f.frame for f in rows if not f.count), free)
            self.assertEqual(sum(f.decoded for f in rows), 224*s.MIB+ui)
            self.assertEqual(stat['asset_debit'], 224*s.MIB+ui)
            self.assertEqual(stat['mapped'], 114_881_024)
            self.assertEqual(mesh.verify(name, tuple((f.first, f.count, f.mesh) for f in rows)),
                             stat["copy_bytes"])
            self.assertEqual(rows[24].ui, 995_840)
            self.assertEqual(rows[24].remapped, 832_400)
            self.assertEqual(sum(x.ui for x in rows), 995_840)
            self.assertEqual(rows[-1].remapped, 1_899_067)
            for row in rows:
                self.assertLessEqual(row.decoded, w.GROUP)
                self.assertLessEqual(row.mapping, m.STAGE)
                self.assertLessEqual(row.ready, row.submitted)
                self.assertLessEqual(row.remapped*30, (row.frame+1)*1_000_000)
            for i, (packet, cut, destination) in enumerate(zip(
                    self.inputs[0], self.inputs[1], m.destinations())):
                a, b, c = rows[3*i:3*i+3]
                self.assertIsNone(a.piece)
                self.assertEqual(a.proof, b.proof)
                self.assertEqual(b.proof, c.proof)
                self.assertEqual((a.proof.stored_hash, a.proof.output_hash),
                                 (packet.stored_hash, destination.output_hash))
                self.assertEqual(tuple(t-cut.first for t in a.proof[3:]), (32_257, 48_006, 48_250))
                self.assertEqual((b.piece.start, b.piece.end, c.piece.start, c.piece.end),
                                 (destination.start, destination.start+(first if i == 3 else 2*s.MIB),
                                  b.piece.end, destination.end))
                self.assertLessEqual(a.ready, b.proof.pinned)
                self.assertLess(b.proof.verified, b.ready)
                self.assertLess(b.remapped, c.submitted)
                self.assertEqual((c.submitted, c.fence, c.remapped), cut[2:5])
                self.assertLess(c.remapped, cut.last_reader)
                self.assertLess(self.sources[i].released, cut.publish)

    def test_preexisting_slabs_and_releases(self):
        base = m.assess(m.timeline(), self.old)
        for stat in s.compare().values():
            for key in ('loading', 'settled', 'released', 'last_remap_us', 'copy_bytes'):
                self.assertEqual(stat[key], base[key])
        self.assertEqual(self.quote()['settled']['comfort_margin'], -826_446)
        self.assertEqual(self.quote(drains=m.example_drains())['settled']['comfort_margin'], 7_594_930)
        self.assertLess(self.quote(extra=9_344_743)['loading']['fit'], 72)
        self.assertLess(self.quote(pressure=1_601_267_993)['loading']['fit'], 72)
        self.assertEqual(self.quote(releases=altered(self.old, 0, released=833_334))['released'][4], 6)
        # C completes physically on 9, but the signed switch is still 365734.
        with self.assertRaises(ValueError):
            self.quote(releases=altered(self.old, 13, last_reader=332_400, fence=332_400))
        with self.assertRaises(ValueError):
            self.quote(releases=altered(self.old, 79, epoch=2))
        with self.assertRaises(ValueError):
            self.quote(releases=self.old[:-1])

    def test_payload_and_external_lower_bounds(self):
        # >=62 of the 80 whole slots in 16 periods. At least one has four.
        self.assertEqual(80-2*(m.FRAMES-3*w.GROUPS), 62)
        self.assertGreater(62, 3*w.GROUPS)
        self.assertEqual(sum(x.count for x in self.rows[:48]), 62)
        # First display at most two slots and no decoded group submission.
        # Last two must carry the whole group plus at least two full strides.
        floor = (w.GROUP+2*m.STRIDE)//2
        self.assertEqual(self.quote()['peak_mapping'], floor)
        self.assertEqual(self.quote()['minimum_writer_slack_us'], 1_296)
        self.assertEqual(s.HI0+2*(s.MANDATORY+floor), 59_581_280)
        control = m.traffic_sensitivity(layout="original", mandatory=s.MANDATORY, screens=(s.UI,))
        self.assertEqual((sum(x > s.LIMIT for x in control), max(control)), (16, 62_661_472))
        self.assertEqual(sum(control), 3_323_315_296)
        for name, peak in ((EARLY, 59_581_280), (FIXED, 59_843_424)):
            permit = s.permit(name)
            rows = s.plan(permit)
            stat = s.traffic(rows)
            self.assertEqual(stat["copies"], dict(peak=peak, total=sum(control), missed=0))
            extra = s.LIMIT-peak
            self.quote(grant=permit, receipts=rows, other=s.HI0+extra)
            with self.assertRaises(BufferError):
                self.quote(grant=permit, receipts=rows, other=s.HI0+extra+1)
        more = self.quote()["traffic"]
        self.assertEqual([v['missed'] for v in more.values()], [0, 16, 55, 56, 33, 57])
        self.assertEqual(more["plus_all_sources_and_fills"],
                         dict(peak=69_494_510, total=3_718_914_368, missed=57))
        for kw in (dict(mandatory=661_503), dict(mandatory=786_433), dict(other=False)):
            with self.assertRaises(ValueError):
                self.quote(**kw)

    def test_fixed_no_room_for_ui(self):
        fixed = s.permit(FIXED)
        jobs = s.plan(fixed)
        self.assertEqual(sum(x.decoded for x in jobs[12:25]), 13*w.GROUP)
        self.assertEqual(13*w.GROUP, 18*m.g.SLOT+4*w.GROUP)
        self.assertEqual(jobs[24].decoded+jobs[24].ui, 5_190_144)
        self.assertEqual(self.rows[24].decoded, 3_092_992)
        with self.assertRaises(ValueError):
            s.plan(fixed._replace(charge_ui=True))
        with self.assertRaises(ValueError):
            s.plan(self.early._replace(charge_ui=False))

    def test_overhead_and_concurrency(self):
        for name, limit, remaining, lost in ((EARLY, 19, 42, 24), (FIXED, 12, 16, 50)):
            grant = s.permit(name)
            rows = s.plan(grant, penalty=limit)
            quote = self.quote(grant=grant, receipts=rows, penalty=limit)
            self.assertEqual(quote["minimum_writer_slack_us"], remaining)
            with self.assertRaisesRegex(BufferError, f"slack -{lost} us"):
                s.plan(grant, penalty=limit+1)
        for bad in (False, -1, 0., 2**64):
            with self.assertRaises(ValueError):
                s.plan(self.early, penalty=bad)
        for key in ("concurrent_floors", "source_access", "private_writes"):
            with self.assertRaises(ValueError):
                s.plan(self.early._replace(**{key: False}))

    def test_failed_or_reordered_copy_denies_all_credit(self):
        for i in range(57):
            with self.assertRaises(BufferError):
                self.quote(receipts=altered(self.rows, i, success=False), drains=m.example_drains())
        for i in (1, 2, 46, 47):
            row = self.rows[i]
            for change in (dict(epoch=True), dict(generation=12),
                           dict(ready=row.ready-1), dict(submitted=row.submitted+1),
                           dict(fence=row.remapped+1), dict(remapped=row.remapped-1),
                           dict(proof=row.proof._replace(verified=row.submitted)),
                           dict(piece=row.piece._replace(end=row.piece.end+1)),
                           dict(piece=row.piece._replace(start=float(row.piece.start))),
                           dict(proof=row.proof._replace(output_hash=bytearray(row.proof.output_hash)))):
                with self.assertRaises(BufferError):
                    self.quote(receipts=altered(self.rows, i, **change))
        for items in (self.rows[:-1], self.rows[::-1], list(self.rows), self.rows+(self.rows[1],)):
            with self.assertRaises(BufferError):
                self.quote(receipts=items)

    def test_source_and_destination_binding(self):
        for source in (None, self.sources[1:], altered(self.sources, 15, epoch=2),
                       altered(self.sources, 3, io=348_005), altered(self.sources, 2, released=300_000)):
            with self.assertRaises(BufferError):
                self.quote(source_releases=source)
        packets, cuts, service, pins = self.inputs
        for changed in (dict(other_decoders=1), dict(os_pending=1), dict(read=service.read+1)):
            with self.assertRaises((BufferError, ValueError)):
                self.quote(transfer=(packets, cuts, service._replace(**changed), pins))
        original = self.early
        for fields in (dict(starts=s.permit(FIXED).starts),
                       dict(screen=s.UI._replace(ready=800_001)), dict(banks=original.banks[::-1]),
                       dict(portions=s.permit(FIXED).portions),
                       dict(carriers=(False, *original.carriers[1:]))):
            with self.assertRaises(ValueError):
                self.quote(grant=original._replace(**fields))


if __name__ == "__main__":
    unittest.main()
