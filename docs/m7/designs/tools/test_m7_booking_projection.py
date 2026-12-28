"""D24 read-only opening and successor pinned for one serialized regional publication.

Three paths use the normal calendar, settlement, service, installation,
and independent FIFO oracle. Count checkpoint encodes and direct reads. No discount
on rights, cuts, whole operators, work units, storage or elapsed time.
"""
from itertools import product
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_booking_regions as region
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_booking_regions as region


c = region.c


def direct_opening(queue, image):
    """Verify the writer's complete canonical bytes without encoding a second copy."""
    if type(queue) is not c._Appointments:
        raise ValueError("unverified opening")
    pin = queue._pin()
    header, run, rider = queue._header, queue._run, queue._rider
    counts = len(queue.runs), len(queue.riders), len(queue.individuals)
    stop = header.size + counts[0]*run.size
    extent = stop + (counts[1]+counts[2])*rider.size
    if (type(image) is not bytes or len(image) != extent
            or header.unpack_from(image) != (queue.cursor, *counts, queue.individual_limit)):
        raise ValueError("unverified opening")
    wire = memoryview(image)
    for row, fields in zip(queue.by_id, run.iter_unpack(wire[header.size:stop])):
        first, size, venue, lo, hi, holes = fields
        if row != (first, size, (hi << 32) | lo, venue, int.from_bytes(holes, "little")):
            raise ValueError("unverified opening")
    for group in (queue.riders, queue.individuals):
        # Every row in each owner class appears once in increasing ID order.
        # The pin already established strict types and unique directory keys.
        previous, start = 0, stop
        stop += len(group)*rider.size
        for fields in rider.iter_unpack(wire[start:stop]):
            if fields[0] <= previous or group.get(fields[0]) != fields:
                raise ValueError("unverified opening")
            previous = fields[0]
    return pin


def encoded_opening(queue, image, checkpoint=None):
    if checkpoint is None:
        checkpoint = c._Appointments.checkpoint
    if checkpoint(queue) != image:
        raise ValueError("unverified opening")
    return queue._validated


def pinned_publish(queue, old, quoted, live):
    return _with_pin(queue, old, quoted, live, direct=False)


def direct_publish(queue, old, quoted, live):
    return _with_pin(queue, old, quoted, live, direct=True)


def _with_pin(queue, old, quoted, live, *, direct):
    """Only reuse the existing owner image after full validation at entry.

    This test substitutes the read method only within a synchronous call.
    Encode the staged successor once at proposal. At installation verify
    its identity and every mutable projection against that same snapshot.
    Keep journal, cut, approval and payment checks on every call path.
    """
    checkpoint = c._Appointments.checkpoint
    writer = cut = image = pin = None
    successor = staged = candidate = None

    def read(view):
        nonlocal writer, cut, image, pin, successor, staged, candidate
        if pin is None:
            writer = old.journal.owner  # Validated by _journal before the first read.
            if view is not queue or type(writer) is not c.Calendar:
                raise ValueError("unverified opening")
            cut, image = writer._cut, writer.image
            pin = direct_opening(view, image) if direct else encoded_opening(view, image, checkpoint)
            return image
        if writer._cut is not cut or writer.image is not image:
            raise ValueError("changed writer")
        if view is queue:
            if not view._unchanged(pin):
                raise ValueError("changed opening")
            return image
        if successor is None:
            candidate = checkpoint(view)
            successor, staged = view, view._validated
        if view is not successor or not view._unchanged(staged):
            raise ValueError("changed successor")
        return candidate

    with patch.object(c._Appointments, "checkpoint", read):
        return _publish(queue, old, quoted, live)


_publish = region.publish


def replay(publish):
    """Observe each actual encoding and every posted cut, including refusals."""
    encoded = []
    history = []
    refusals = []
    checkpoint = c._Appointments.checkpoint

    def encode(queue):
        data = checkpoint(queue)
        encoded.append(len(data))
        return data

    def observe(queue, old, quoted, live):
        writer = old.journal.owner
        start = len(encoded)
        try:
            fresh, receipt = publish(queue, old, quoted, live)
        except ValueError as exc:
            refusals.extend(encoded[start:])
            history.append((str(exc), writer._cut))
            raise
        journal = receipt.journal
        history.append((receipt[:-1], journal.paid[1], journal.template, writer._cut))
        return fresh, receipt

    with patch.object(c._Appointments, "checkpoint", encode), patch.object(region, "publish", observe):
        result = region.regional()
    return result, history, (len(encoded), sum(encoded), max(encoded), len(refusals), sum(refusals))


def opening():
    writer = c.Calendar(c.follow.separate_opening(4, 12), join_at_issue=True)
    queue, old = c.service(writer, region.FIRST, 1, 2, period=c.EIGHT_HOURS)
    rows = region.bookings.changed_prefix(old, 118)
    return queue, old, region.inputs(old, 2, ("DH", "ML"), 3, rows)


class OpeningTests(unittest.TestCase):
    def test_identical_calendar_operators_and_decisions(self):
        expected, trace, baseline = replay(_publish)
        result, actual, trial = replay(pinned_publish)
        self.assertEqual(baseline, (2527, 27216045, 11043, 184, 2020248))
        self.assertEqual(len(trace), 332+184)
        self.assertEqual(result, expected)
        self.assertTrue(c.exact(tuple(actual), tuple(trace)))
        # Initial snapshot, four founding installs, every attempted
        # opening including denials, and each successful successor.
        self.assertEqual(trial, (1+4+516+332, 9211167, 11043, 184, 2020248))
        reads = []
        verify = direct_opening

        def observed(queue, image):
            pin = verify(queue, image)
            reads.append(len(image))
            return pin

        with patch.object(sys.modules[__name__], "direct_opening", observed):
            result, actual, streamed = replay(direct_publish)
        self.assertEqual(result, expected)
        self.assertTrue(c.exact(tuple(actual), tuple(trace)))
        self.assertEqual(streamed, (1+4+332, 3618243, 11043, 0, 0))
        self.assertEqual((len(reads), sum(reads)), (516, 5592924))
        self.assertEqual(sum(reads)+streamed[1], trial[1])
        self.assertEqual(sum(n for n, event in zip(reads, trace) if len(event) == 2), 2020248)

    def test_local_witness_cannot_reassign_idle_owners(self):
        # Dispatch copies the idle venues while the checkpoint writes ID
        # order. Replace the reader's own witness along with the bad view.
        for publish in (_publish, pinned_publish, direct_publish):
            queue, old, job = opening()
            journal = old.journal
            writer = journal.owner
            pins, cut = writer._journals[journal], writer._cut
            self.assertEqual(queue.venue(802), 2)
            run = queue.runs[0]
            for swapped in (run._replace(venue=4), run._replace(), queue.runs[1],
                            tuple(run), run._replace(holes=True)):
                queue.runs = (swapped, *queue.runs[1:])
                queue._validated = (queue.runs, *queue._validated[1:])
                with self.assertRaises(ValueError):
                    queue.checkpoint()
                with self.assertRaises(ValueError):
                    publish(queue, old, job, job)
                self.assertIs(writer._cut, cut)
                self.assertIs(writer._journals[journal], pins)
            fresh, _ = publish(c._Appointments.restore(writer.image), old, job, job)
            self.assertEqual(fresh.venue(802), 2)

    def test_pin_rejects_duplicate_or_wrongly_typed_rows_in_both_views(self):
        for field in ("run", "rider", "detached"):
            for fault in ("duplicate", "boolean", "mutable"):
                runs = (c._Run(1, 1, 0, holes=1), c._Run(2, 1, 1, holes=1))
                riders = (c._Rider(1, 0), c._Rider(2, 1))
                detached = (c._Rider(3, 2), c._Rider(4, 3))
                queue = c._Appointments(runs, riders, 4, individuals=detached)
                image = queue.checkpoint()
                pin = list(queue._validated)
                at = {"run": 0, "rider": 2, "detached": 3}[field]
                first, last = pin[at]
                if fault == "duplicate":
                    pin[at] = (first, first)
                elif fault == "boolean":
                    pin[at] = (first._replace(venue=True), last)
                else:
                    pin[at] = [first, last]
                if field == "run":
                    queue.runs = pin[1] = pin[0]
                    queue.by_id = list(queue.runs)
                    queue.starts = [r.first for r in queue.runs]
                else:
                    directory = queue.riders if field == "rider" else queue.individuals
                    directory[first.cit] = pin[at][0]
                queue._validated = tuple(pin)
                with self.assertRaises(ValueError):
                    queue.checkpoint()
                with self.assertRaises(ValueError):
                    direct_opening(queue, image)

    def test_direct_read_checks_every_byte_and_both_individual_directories(self):
        base = (1 << 32)-1
        queue = c._Appointments(
            (c._Run(1025, 1, base+1024, holes=1), c._Run(1, 1024, base, holes=1 << 1023)),
            (c._Rider(1025, base+1024), c._Rider(1024, base+1023, pending=False)),
            base+1027, individuals=(c._Rider(1027, base+1026), c._Rider(1026, base+1025)))
        image = queue.checkpoint()
        for view in (queue, c._Appointments.restore(image)):
            self.assertIs(direct_opening(view, image), view._validated)
            for bad in (image[:-1], image+b"0", bytearray(image)):
                with self.assertRaises(ValueError):
                    direct_opening(view, bad)
            for i, byte in enumerate(image):
                bad = image[:i]+bytes([byte ^ 1])+image[i+1:]
                with self.assertRaises(ValueError):
                    direct_opening(view, bad)
            # A duplicate or transposition of otherwise valid records must
            # fail even if each individual ID still resolves in the lookup.
            n = view._rider.size
            for pos in (len(image)-4*n, len(image)-2*n):
                a, b = image[pos:pos+n], image[pos+n:pos+2*n]
                for replacement in (b+a, a+a):
                    with self.assertRaises(ValueError):
                        direct_opening(view, image[:pos]+replacement+image[pos+2*n:])

    def test_mutation_before_install_restores_prior_approval(self):
        # Fail *after* settlement, permanent refinement and private issue.
        # Reload the queue and retry against the original intact calendar.
        def swap_rider(q):
            key = next(iter(q.riders))
            q.riders[key] = q.riders[key]._replace(pending=False)

        def swap_index(q):
            q.by_id[0] = q.by_id[0]._replace()

        changes = (
            lambda q: setattr(q, "cursor", q.cursor+1),
            lambda q: setattr(q, "individual_limit", q.individual_limit-1),
            lambda q: setattr(q, "runs", q.runs[::-1]),
            lambda q: q.starts.__setitem__(0, True),
            lambda q: setattr(q, "_validated", tuple(list(q._validated))),
            lambda q: q.individuals.update({1: c._Rider(1, 0)}),
            swap_index, swap_rider,
            *(lambda q, field=name: delattr(q, field) for name in c._Appointments.__slots__))
        for publish, phase, change in product((pinned_publish, direct_publish),
                                              ("opening", "successor"), changes):
            queue, old, job = opening()
            journal = old.journal
            writer = journal.owner
            proof = c.approved(old, queue, settled=job.rows)
            pins, cut = writer._journals[journal], writer._cut
            commit = c.commit

            def interrupt(*args, **kwargs):
                change(queue if phase == "opening" else args[0])
                return commit(*args, **kwargs)

            with patch.object(c, "commit", interrupt), self.assertRaisesRegex(ValueError, "changed "+phase):
                publish(queue, old, job, job)
            self.assertIs(writer._cut, cut)
            self.assertIs(writer._journals[journal], pins)
            self.assertIs(journal.release[0], proof)
            restored = c._Appointments.restore(writer.image)
            fresh, new = publish(restored, old, job, job)
            self.assertEqual((new.seats, new.step, fresh.cursor), (3, region.FIRST+c.EIGHT_HOURS, 2848))
            self.assertEqual(new.owners[0][1].residual, 118)

    def test_equal_values_cannot_replace_pinned_cut_or_successor(self):
        commit = c.commit
        for publish, target in product((pinned_publish, direct_publish), ("writer", "successor")):
            queue, old, job = opening()
            journal = old.journal
            writer = journal.owner
            pins, cut = writer._journals[journal], writer._cut

            def interrupt(staged, *args, **kwargs):
                if target == "writer":
                    writer._cut = writer._snapshot()
                    self.assertIsNot(writer._cut, cut)
                else:
                    staged = c._Appointments.restore(journal.proposal[2])
                return commit(staged, *args, **kwargs)

            with patch.object(c, "commit", interrupt), self.assertRaisesRegex(ValueError, "changed "+target):
                publish(queue, old, job, job)
            self.assertEqual(writer._cut, cut)
            self.assertIs(writer._journals[journal], pins)
            self.assertIsNone(journal.release)
            self.assertIsNone(journal.proposal)
            self.assertIs(journal.paid[0], old)

    def test_journal_interruption_restores_only_the_original_writer(self):
        fields = ("owner", "template", "period", "paid", "release", "proposal")
        for publish, phase, fault in product((_publish, pinned_publish, direct_publish),
                                            ("approved", "refine", "plan"), ("swap", *fields)):
            with self.subTest(path=publish.__name__, phase=phase, fault=fault):
                queue, old, job = opening()
                journal = old.journal
                writer = journal.owner
                proof = c.approved(old, queue, settled=job.rows)
                pins, cut = writer._journals[journal], writer._cut
                _, other, _ = opening()
                foreign = other.journal.owner
                other_pins, other_cut = foreign._journals[other.journal], foreign._cut
                stage = getattr(c, phase)

                def interrupt(*args, **kwargs):
                    result = stage(*args, **kwargs)
                    if fault == "swap":
                        journal.owner = foreign
                    else:
                        delattr(journal, fault)
                    return result

                with patch.object(c, phase, interrupt), self.assertRaises(ValueError):
                    publish(queue, old, job, job)
                self.assertIs(writer._cut, cut)
                self.assertIs(writer._journals[journal], pins)
                self.assertIs(journal.owner, writer)
                self.assertIs(journal.release[0], proof)
                self.assertIs(foreign._cut, other_cut)
                self.assertEqual(tuple(foreign._journals), (other.journal,))
                self.assertIs(foreign._journals[other.journal], other_pins)
                fresh, new = publish(c._Appointments.restore(writer.image), old, job, job)
                self.assertEqual((fresh.cursor, new.seats, new.owners[0][1].residual),
                                 (2848, 3, 118))

    def test_late_refusal_cannot_undo_an_installed_successor(self):
        commit = c.commit
        for publish in (_publish, pinned_publish, direct_publish):
            queue, old, job = opening()
            writer = old.journal.owner
            installed = []

            def duplicate(*args, **kwargs):
                # The first call wins. The stale second call must fail without
                # reviving the earlier payment or its pending approval.
                installed.append(commit(*args, **kwargs))
                return commit(*args, **kwargs)

            with patch.object(c, "commit", duplicate), self.assertRaises(ValueError):
                publish(queue, old, job, job)
            fresh, new = installed[0]
            self.assertEqual((writer.image, writer.through), (fresh.checkpoint(), new.step))
            journal = c._journal(new, c._Appointments.restore(writer.image))
            self.assertIs(journal.paid[0], new)
            self.assertIsNone(journal.release)
            self.assertIsNone(journal.proposal)

    def test_rights_and_rider_changes_before_acknowledgement(self):
        for publish in (pinned_publish, direct_publish):
            self.check_changes(publish)

    def check_changes(self, publish):
        queue, old, job = opening()
        journal = old.journal
        writer = journal.owner
        pins, cut = writer._journals[journal], writer._cut
        run, state = job.rows[0]
        for invalid in ((run, state._replace(rights=0)), (run, state._replace(rights=2.0)),
                        (run, state._replace(route=1)), (run, state._replace(rate=0)),
                        (run, state._replace(revision=21)), (run._replace(holes=0), state)):
            bad = job._replace(rows=(invalid, *job.rows[1:]))
            with self.assertRaisesRegex(ValueError, "unverified settlement"):
                publish(queue, old, bad, bad)
            self.assertIs(writer._cut, cut)
            self.assertIs(writer._journals[journal], pins)
        fresh, new = publish(queue, old, job, job)
        self.assertEqual(fresh.cursor, 2848)
        with self.assertRaises(ValueError):
            publish(fresh, old, job, job)
        self.assertIs(journal.paid[0], new)


def benchmark():
    """Compare 516 opening checks and the complete replay on the same inputs."""
    from statistics import median
    from time import process_time_ns
    import tracemalloc

    openings = []

    def capture(queue, old, quoted, live):
        openings.append((queue, old.journal.owner.image))
        return _publish(queue, old, quoted, live)

    expected, trace, _ = replay(capture)
    if len(openings) != 516:
        raise AssertionError("missing opening")

    def check_all(verify):
        for queue, image in openings:
            if verify(queue, image) is not queue._validated:
                raise AssertionError("wrong pin")

    arms = ((encoded_opening, pinned_publish), (direct_opening, direct_publish))
    checks, runs = ([], []), ([], [])
    for trial in range(12):
        for arm in (trial % 2, 1-trial % 2):
            verify, publish = arms[arm]
            start = process_time_ns()
            check_all(verify)
            mid = process_time_ns()
            result, actual, _ = replay(publish)
            end = process_time_ns()
            if result != expected or not c.exact(tuple(actual), tuple(trace)):
                raise AssertionError("changed regional result")
            if trial:
                checks[arm].append((mid-start)/1e6)
                runs[arm].append((end-mid)/1e6)
    for arm, (verify, publish) in enumerate(arms):
        tracemalloc.start()
        try:
            check_all(verify)
            peak = tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()
        print(publish.__name__, round(median(checks[arm]), 3), "ms opening checks",
              peak, "peak B during checks", round(median(runs[arm]), 3), "ms replay")


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        unittest.main()
