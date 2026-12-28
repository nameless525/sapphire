"""Optional ML worker calendars. Use --report for the offline display ledger.

These synthetic permits assume measured simultaneous floors and signed,
unchanged dependencies. They authorize no live work. Require the separate
GVP1, source, floor, allocation and admission proofs for this same roster.
"""
import json
from pathlib import Path
import sys
from typing import NamedTuple, Optional
import unittest

if __package__:
    from . import test_m7_gpu_traffic as traffic, test_m7_grid_source as writer
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_gpu_traffic as traffic
    import test_m7_grid_source as writer


s, m, w = writer.s, writer.m, writer.w
# An adversarial *input* fixed before admission, never chosen after a miss.
FIRST_HIGH = (3, 15, 18, 21, 30, 33, 36, 39, 42)
SECOND_HIGH = (1, 7, 10, 13, 25, 28, 46)
RESUME = 33_334     # first integer microsecond of display B
BOOK = w.PAGE       # hold inside the charged 20-page W7 descriptor pool


class Permit(NamedTuple):
    name: str
    epoch: int
    generation: int
    cold: int
    worker: int
    overhead: int
    gather: int
    leaves: tuple
    unrelated: tuple


def permit(name):
    """One uniform cut and one cut for a known, nonuniform external load."""
    if type(name) is not str or name not in ("uniform", "mixed"):
        raise ValueError("unknown shaping permit")
    mixed = name == "mixed"
    leaves = tuple(1 if 3*i in FIRST_HIGH else 38 for i in range(w.GROUPS)) if mixed else (34,)*w.GROUPS
    spill = traffic.pixel_cases()["color_spill"]
    extra = traffic.gpu.ml_pixel_payloads()["prefilter_read"]
    other = tuple(s.HI0 if f in FIRST_HIGH else spill + (extra if f in SECOND_HIGH else 0)
                  for f in range(m.FRAMES))
    return Permit(name, 1, 11, 176*s.MIB, (300 if mixed else 256)*s.MIB, 20, 65, leaves, other)


class Workers(NamedTuple):
    proof: s.Proof
    split: int
    first_done: int
    resume: int
    reread_bytes: tuple
    digest_bytes: tuple


def _workers(packet, ordinal, grant):
    """Two banks. Gate both consumers of external bytes at a display cut.

    The prefix ends after k rereads and k-1 decodes. Bank k-1 stays live.
    Early service never gives permission to start the suffix ahead of time.
    """
    k = grant.leaves[ordinal]
    origin = ordinal*w.PERIOD
    resume = origin+RESUME
    pinned = origin+1_000+s._us(packet.stored, grant.cold)
    read = decode = first_done = pinned
    free = [pinned, pinned]
    fetched, digested = [0, 0], [0, 0]
    for i, (size, n) in enumerate(packet.sizes):
        leaf = min(w.LEAF, packet.stored-i*w.LEAF)
        r, d = int(i >= k), int(i >= k-1)
        read = max(read, free[i % 2], resume if r else pinned)
        read += s._us(max(leaf, size), grant.worker)+grant.overhead
        decode = max(read, decode, resume if d else pinned)
        decode += s._us(n, grant.worker)+grant.overhead
        free[i % 2] = decode
        fetched[r] += leaf
        digested[d] += n
        if not r:
            first_done = max(first_done, read)
        if not d:
            first_done = max(first_done, decode)
    if sum(fetched) != packet.stored or sum(digested) != w.GROUP:
        raise ValueError("incomplete second pass")
    if first_done >= resume:
        raise BufferError(f"prefix slack {resume-1-first_done} us")
    if decode > origin+48_250:
        raise BufferError(f"verification slack {origin+48_250-decode} us")
    proof = s.Proof(ordinal, packet.stored_hash, packet.output_hash, pinned, read, decode)
    return Workers(proof, k, first_done, resume, tuple(fetched), tuple(digested))


class Display(NamedTuple):
    row: s.Frame
    workers: Optional[Workers]
    direct: int
    reread: int


def _calendar(grant, frames, releases):
    """Derive every charge from actual pieces. Change only the worker proof and ready time."""
    packets, cuts, service, pins = m.stream_fixture()
    m.qualify_stream(packets, cuts, service._replace(read=grant.cold, decode=grant.worker),
                     pins, releases=releases)
    jobs = tuple(_workers(p, i, grant) for i, p in enumerate(packets))
    for row in frames:
        j, phase = divmod(row.frame, 3)
        job = jobs[j] if j < len(jobs) else None
        direct = (3*(s.MANDATORY+row.mapping)+row.ui
                  + row.count*(writer.source.SLOT_BYTES+32))
        again = row.count*writer.source.SLOT_BYTES
        if row.piece:
            direct += row.piece.end-row.piece.start
        if job:
            proof = job.proof
            if proof.reread > releases[j].io or proof.verified > releases[j].worker:
                raise BufferError("late worker")
            if not phase:
                direct += packets[j].stored
            if phase < 2:
                direct += job.reread_bytes[phase]
                again += job.digest_bytes[phase]
            # Only the second display starts its writers at verification.
            # Shift its old lower bound, then reconstruct each writer
            # acquisition, stage and join at the new cut independently.
            shift = row.proof.verified-proof.verified if phase == 1 else 0
            row = row._replace(proof=proof, ready=row.ready-shift)
        _, joined = writer._windows(row, grant.gather)
        yield Display(row._replace(ready=joined), job, direct, direct+again)


def plan(grant, releases):
    if type(grant) is not Permit or not grant or not s._same(grant, permit(grant.name)):
        raise ValueError("unapproved worker calendar")
    if not s._same(releases, m.source_examples()):
        raise BufferError("changed terminal evidence")
    # Preserve every original slab, UI, mesh and group cut. The initial
    # replay also checks the original service, scratch loans and partitions.
    frames = traffic.replay("early", True)
    if (w.GROUPS*(w.MAX_FRAMES*(256+32)+512)+BOOK > w.BOOKS
            or w.GROUPS*256+m.FRAMES*128 > BOOK):
        raise BufferError("unfunded schedule records")
    return tuple(_calendar(grant, frames, releases))


def _exposure(loads, unrelated):
    combined = tuple(x+y for x, y in zip(loads, unrelated))
    return dict(total=sum(loads), peak=max(loads), worst_display=loads.index(max(loads)),
                max_equal_other=s.LIMIT-max(loads),
                misses_52_7=sum(n+s.HI0 > s.LIMIT for n in loads),
                mixed_peak=max(combined), mixed_display=combined.index(max(combined)),
                mixed_misses=sum(n > s.LIMIT for n in combined),
                mixed_with_book=max(combined)+2*BOOK)


def assess(grant, receipts, releases):
    expected = plan(grant, releases)
    if not s._same(receipts, expected):
        raise BufferError("unverified display or worker")
    return dict(direct=_exposure(tuple(d.direct for d in receipts), grant.unrelated),
                reread=_exposure(tuple(d.reread for d in receipts), grant.unrelated),
                min_writer_slack_us=min(d.row.submitted-d.row.ready for d in receipts),
                min_prefix_slack_us=min(d.workers.resume-1-d.workers.first_done
                                        for d in receipts if d.workers))


def _display(d, other):
    f = d.row
    result = dict(frame=f.frame, first=f.first, count=f.count, ready=f.ready,
                  submitted=f.submitted, fence=f.fence, remapped=f.remapped,
                  mapped=f.mapping, decoded=f.decoded, unrelated=other,
                  direct=d.direct, reread=d.reread)
    if f.proof:
        result.update(pinned=f.proof.pinned, prefix_done=d.workers.first_done,
                      resume=d.workers.resume, reread_done=f.proof.reread,
                      verified=f.proof.verified)
    return result


def report():
    releases = m.source_examples()
    result = {}
    for kind in ("uniform", "mixed"):
        grant = permit(kind)
        rows = plan(grant, releases)
        result[kind] = dict(assess(grant, rows, releases), permit=grant._asdict(),
                            book_bytes=BOOK, displays=[_display(d, n)
                                                       for d, n in zip(rows, grant.unrelated)])
    return result


class GridShaping(unittest.TestCase):
    def test_keep_all_original_dates_and_charges(self):
        original = traffic.replay("early", True)
        for kind in ("uniform", "mixed"):
            grant = permit(kind)
            rows = plan(grant, m.source_examples())
            self.assertEqual(len(rows), 57)
            for old, d in zip(original, rows):
                f = d.row
                self.assertEqual(old, f._replace(ready=old.ready, proof=old.proof))
                self.assertLessEqual(f.ready, f.submitted)
                if f.proof:
                    self.assertLessEqual(f.proof.verified, old.proof.verified)
                    self.assertLess(d.workers.first_done, d.workers.resume)
                    if f.frame % 3 == 0:
                        self.assertLessEqual(f.ready, f.proof.pinned)
            self.assertEqual(sum(d.direct for d in rows), 561_185_728)
            self.assertEqual(sum(d.reread for d in rows), 633_537_472)
            self.assertEqual(rows[-1].row.remapped, 1_899_067)

    def test_peak_and_disjoint_stress(self):
        data = report()
        a, b = data["uniform"], data["mixed"]
        self.assertEqual((a["min_prefix_slack_us"], a["min_writer_slack_us"]), (590, 3277))
        self.assertEqual((a["direct"]["peak"], a["reread"]["peak"]), (12_930_734, 15_149_454))
        self.assertEqual((a["direct"]["mixed_misses"], b["direct"]["mixed_misses"]), (9, 0))
        self.assertEqual((a["reread"]["mixed_misses"], b["reread"]["mixed_misses"]), (16, 0))
        self.assertEqual(b["reread"]["mixed_peak"], 59_780_398)
        self.assertEqual(b["reread"]["mixed_with_book"], 59_813_166)
        self.assertEqual((b["min_prefix_slack_us"], b["min_writer_slack_us"]), (898, 210))
        for arm in ("direct", "reread"):
            self.assertEqual((a[arm]["misses_52_7"], b[arm]["misses_52_7"]), (48, 39))

    def test_mixed_bound_and_irreducible_misses(self):
        # Strip *all* second-pass work, digest reads and additional
        # sidecar reads. The 32 stream displays and seven carrier/UI
        # displays still fail against a constant 52.7 MB on this roster.
        frames = traffic.replay("early", True)
        def base(f):
            cold = 4_195_214 if f.frame < 48 and f.frame % 3 == 0 else 0
            stage_source = 2_097_152 if f.piece else 0
            return cold+stage_source+f.ui+65_568*f.count+3*(f.mapping+786_432)
        forced = [f.frame for f in frames if base(f)+52_700_000 > 60_000_000]
        self.assertEqual(forced, [i for i in range(48) if i not in FIRST_HIGH])
        # With both extra reads and the fixed 300 MiB/s services, even
        # the shortest feasible prefix must charge a leaf to display 3.
        first = base(frames[3])+2*65_536+65_536+52_700_000
        self.assertEqual(first, 59_780_398)
        second = base(frames[1])+65_536+4_195_214+4_194_304+45_312_000
        for k, expected in ((37, 59_905_838), (38, 59_775_054)):
            self.assertEqual(second-k*65_536-(k-1)*65_248, expected)

    def test_cut_costs_and_whole_leaf_bounds(self):
        packet = m.stream_fixture()[0][0]
        uniform, mixed = permit("uniform"), permit("mixed")
        j = _workers(packet, 0, uniform)
        self.assertEqual(j.proof[3:], (23_733, 41_373, 41_637))
        self.assertEqual(j.reread_bytes, (34*65_536, 4_195_214-34*65_536))
        self.assertEqual(j.digest_bytes, (33*65_248, 4_194_304-33*65_248))
        self.assertEqual(_workers(packet, 0, uniform._replace(overhead=37)).first_done, 33_321)
        self.assertRaisesRegex(BufferError, "prefix slack -22", _workers, packet, 0,
                               uniform._replace(overhead=38))
        self.assertRaisesRegex(BufferError, "verification slack -47", _workers, packet, 0,
                               mixed._replace(leaves=(0,)*16))
        original = traffic.replay("early", True)
        rows = tuple(_calendar(uniform._replace(gather=164), original, m.source_examples()))
        self.assertEqual(rows[2].row.submitted-rows[2].row.ready, 10)
        self.assertRaisesRegex(BufferError, "slack -23", tuple,
                               _calendar(uniform._replace(gather=165), original, m.source_examples()))
        # Date 24 has the fresh UI. Date 25 has one slot plus the first
        # half. Even free choice of whole leaves cannot improve this pair.
        pair = min((max(10_702_510+k*w.LEAF, 10_912_544+packet.stored-k*w.LEAF), k)
                   for k in range(65))
        self.assertEqual(pair, (12_930_734, 34))

    def test_refuse_shifted_work_and_unsigned_receipts(self):
        p, releases = permit("mixed"), m.source_examples()
        rows = plan(p, releases)
        for change in (dict(epoch=True), dict(worker=256*s.MIB), dict(unrelated=p.unrelated[::-1]),
                       dict(leaves=(34,)*16), dict(gather=0)):
            self.assertRaises(ValueError, plan, p._replace(**change), releases)
        self.assertRaises(BufferError, plan, p, releases[:-1])
        self.assertRaises(BufferError, plan, p, (*releases[:-1], releases[-1]._replace(released=1_600_000)))
        first = rows[0]
        for altered in (first._replace(workers=first.workers._replace(resume=33_333)),
                        first._replace(row=first.row._replace(ready=first.row.ready-1)),
                        first._replace(row=first.row._replace(success=1)),
                        first._replace(reread=first.direct)):
            self.assertRaises(BufferError, assess, p, (altered, *rows[1:]), releases)
        self.assertRaises(BufferError, assess, p, rows[:-1], releases)


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        print(json.dumps(report(), indent=2, sort_keys=True))
    else:
        unittest.main()
