"""Fresh prefetch batches on the original timeline, including failure controls."""
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_admission as model
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_admission as model


m = model.m
MIB = 1 << 20
LIMITS = m.Capacity(frames=120)


def ceil(n, d):
    return (n+d-1)//d


class FreshBatches(unittest.TestCase):
    def test_exact_original_order_and_per_job_ceiling_with_both_texture_charges(self):
        # Rebuild the original bank order and each mesh from physical planes.
        keys = [14]*20 + [15]*10 + [8]*10
        probes = [(65536 + n*49152 + (524288 if i < 30 else 87954), n*49152)
                  for i, n in enumerate(keys)]
        mesh = 3*32768*8 + 638976 + 32768
        scalar = probes + [(2*MIB, mesh)]*80
        self.assertEqual(model.prefetch(), (1332400, 3999067))
        for key_only, widths in ((False, [1]*29+[2]+[3]*3),
                                 (True, [3]*6+[2]+[2]*4+[3]+[3]*3)):
            batches = model.fresh_batches(key_only=key_only)
            self.assertEqual([b.frame for b in batches], [*range(len(widths)), *range(40, 80)])
            self.assertEqual([len(b.ready) for b in batches], widths+[2]*40)
            ordinal = 0
            for batch in batches:
                self.assertEqual(batch.first, ordinal)
                source = copy = 0
                now = start = ceil(batch.frame*1000000, 30)
                for ready in batch.ready:
                    size, payload = scalar[ordinal]
                    now += 1500 + ceil(size*1000000, 320*MIB) + ceil(payload*1000000, 512*MIB)
                    self.assertEqual(now, ready)
                    self.assertLess(batch.remapped, (ordinal+1)*1000000//30)
                    source += size
                    copy += payload
                    ordinal += 1
                self.assertEqual((batch.source, batch.copied), (source, copy))
                self.assertEqual(batch.texture, (copy if key_only else source) if ordinal <= 40 else 0)
                self.assertLessEqual(source, 4*MIB)
                self.assertLessEqual(copy+3*640*1024+128*1024, 6*MIB)
                self.assertLessEqual(batch.texture, 2*MIB)
                self.assertEqual((batch.submitted, batch.fence, batch.remapped),
                                 (start+25000, start+30400, start+32400))
            self.assertEqual(ordinal, 120)
            self.assertEqual(sum(j.source for j in batches), 212069300)
            self.assertEqual(sum(j.copied for j in batches), 141721600)
            self.assertEqual(sum(j.copied for j in batches[:-40]), 510*49152)
            self.assertEqual((batches[-1].source, batches[-1].copied), (4194304, 2916352))
            self.assertEqual(min(b.submitted-b.ready[-1] for b in batches[:-40]),
                             5227 if key_only else 13411)

    def test_default_calendar_and_earlier_private_completion(self):
        for key_only in (False, True):
            self.assertEqual(model.fresh_summary(key_only=key_only), dict(
                probe_dates=15 if key_only else 33, mesh_dates=40,
                unoccupied=65 if key_only else 47, source_bytes=212069300, copy_bytes=141721600,
                max_probe_input=3833856 if key_only else 1873810,
                max_texture=2064384 if key_only else 1873810, ready_margin_us=4066,
                last_probe_us=499067 if key_only else 1099067, last_mesh_us=2665734,
                handoff_us=1333333, stream_start_us=4000000, d19_fresh_margin_us=711,
                disjoint_sensitivity=dict(limit=60000000, render=52700000, mesh=59855712,
                                          mesh_ui_only=60524384, mesh_ui_mandatory=61847392,
                                          stream=62411616)))
        # More efficient uploads alone cannot advance the mapping credit.
        paid = model.finished()
        stale = tuple(x._replace(last=1100000) for x in paid)
        with self.assertRaises(ValueError):
            model.cold(batched=True, key_only=True, receipts=stale)
        for receipts in ((), paid[:-1], paid, paid[:-1]+(paid[-1]._replace(released=model.HANDOFF),)):
            control = model.cold(receipts=receipts)
            self.assertEqual((control["last_remap_us"], control["frames_before_stream"]), (3999067, 120))
            for key_only in (False, True):
                result = model.cold(receipts=receipts, batched=True, key_only=key_only)
                self.assertEqual(result, dict(control, last_remap_us=2665734))
        with self.assertRaises(ValueError):
            model.cold(key_only=True)
        with self.assertRaises(ValueError):
            model.cold(batched=1)
        with self.assertRaises(BufferError):
            model.cold(batched=True, unused=10248)

    def test_required_cold_read_and_copy_rates_each_rounded_per_mesh(self):
        # Two identical jobs. Each has 12,500 us for setup and both copies.
        source = ceil(2097152*1000000, 12500-1500-2717)
        stage = ceil(1458176*1000000, 12500-1500-6250)
        for key_only in (False, True):
            # Three large probes hit their setup limit before two meshes.
            setup = 1500 + (5227//3 if key_only else 4066//2)
            for field, limit in (("source", source), ("stage", stage), ("setup", setup), ("fence", 5931)):
                model.fresh_batches(key_only=key_only, capacity=LIMITS._replace(**{field: limit}))
                first_bad = limit + (1 if field in ("setup", "fence") else -1)
                with self.assertRaises(BufferError):
                    model.fresh_batches(key_only=key_only, capacity=LIMITS._replace(**{field: first_bad}))
        for kw in (dict(pending=1), dict(frames=119), dict(setup=1499), dict(submit=401)):
            with self.assertRaises(BufferError):
                model.fresh_batches(capacity=LIMITS._replace(**kw))
        for kw in (dict(key_only=1), dict(capacity=LIMITS._replace(source=True)),
                   dict(capacity=LIMITS._replace(stage=0))):
            with self.assertRaises(ValueError):
                model.fresh_batches(**kw)
        for reserved in (m.MANDATORY[:-1], (*m.MANDATORY[:-1], 128*1024+1)):
            with self.assertRaises(BufferError):
                model.fresh_batches(reserved=reserved)

    def test_one_pair_handoff_and_per_job_publication_denials(self):
        batches = model.fresh_batches(key_only=True)
        evidence = model.fresh_leases(batches)
        self.assertEqual(model.fresh_batches(key_only=True, leases=evidence), batches)
        # Last worker may finish exactly at submit. The first must release
        # before the same source pair is reused inside this mapping.
        def change(index, **updates):
            return evidence[:index]+(evidence[index]._replace(**updates),)+evidence[index+1:]
        self.assertEqual(model.fresh_batches(key_only=True, leases=change(
            41, drained=batches[15].submitted)), batches)
        for denied in (change(40, drained=evidence[40].drained+1),
                       change(41, available=evidence[40].drained+1),
                       change(119, drained=batches[-1].submitted+1),
                       change(0, remapped=evidence[0].remapped+1),
                       change(41, fence=evidence[41].fence-1)):
            with self.assertRaises(BufferError):
                model.fresh_batches(key_only=True, leases=denied)
        for denied in (evidence[:-1], evidence[::-1], change(0, epoch=True), change(16, success=False),
                       change(1, publish=evidence[0].publish), change(119, publish=4000001)):
            with self.assertRaises(ValueError):
                model.fresh_batches(key_only=True, leases=denied)

    def test_stream_still_needs_decoder_and_all_sixteen_drains(self):
        packets, cuts, stream, pins = m.stream_fixture()
        self.assertEqual([4000000+c.publish for c in cuts], list(range(4100000, 5600001, 100000)))
        for change in (dict(other_decoders=1), dict(other_leaf_jobs=1), dict(os_pending=1),
                       dict(read=64*MIB), dict(stage=4*MIB-1), dict(upload=4*MIB-1)):
            with self.assertRaises(BufferError):
                model.fresh_batches(transfer=(packets, cuts, stream._replace(**change), pins))
        late = cuts[-1]._replace(remapped=cuts[-1].publish)
        last = pins[-1]._replace(receipt=late)
        for receipts, proofs in ((cuts, pins[:-1]), ((*cuts[:-1], late), (*pins[:-1], last))):
            with self.assertRaises(BufferError):
                model.fresh_batches(transfer=(packets, receipts, stream, proofs))

    def test_separate_fresh_ui_staging_on_mesh_pair(self):
        job = model.fresh_batches(key_only=True)[15]
        request = m.Screen(40, "fresh", job.ready[-1], job.fence)
        placement = model.fresh_screen(request)
        self.assertEqual(placement, m.Slice(40, 2916352, 3912192, 711, job.remapped))
        self.assertEqual(model.fresh_screen(request._replace(ready=request.ready+711)).slack, 0)
        for kw in (dict(ready=request.ready+712), dict(last_reader=job.fence+1),
                   dict(last_reader=job.submitted+399), dict(extra=4*MIB-placement.end+1),
                   dict(frame=0), dict(frame=80), dict(frame=122)):
            with self.assertRaises(BufferError):
                model.fresh_screen(request._replace(**kw))
        with self.assertRaises(ValueError):
            model.fresh_screen(request._replace(epoch=True))


if __name__ == "__main__":
    unittest.main()
