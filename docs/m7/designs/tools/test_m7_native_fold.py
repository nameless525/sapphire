"""Packed BS1 placement with a guarded LC5 fold. Host oracle, no timing or WU credit."""
from contextlib import contextmanager
from dataclasses import replace
from itertools import islice
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_campaign_capacity as capacity, test_m7_locked_service as service
    from . import test_m7_market_dense as market, test_m7_regional_ecology as eco
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_campaign_capacity as capacity
    import test_m7_locked_service as service
    import test_m7_market_dense as market
    import test_m7_regional_ecology as eco


Q, KEYS = eco.Q, service.kernel.KEYS
WORD = Struct("<i")
ROUTE = ((9, 128, 129, 5*Q),)
# Aggregate rows have nonzero interactions. Each term reads the same
# four pre-growth masses, including when a previous lane has changed.
RATES = (Q//2, -Q//4, Q//8, -Q//16)
MATRIX = ((0, -971, 0, 0), (243, 0, -333, 0), (0, 147, 0, -129), (0, 0, 151, 0))


def totals(bank, key):
    return tuple(WORD.unpack_from(bank, 4*(256*i+key))[0] for i in range(4))


def write(bank, key, values):
    for i, value in enumerate(values):
        WORD.pack_into(bank, 4*(256*i+key), value)


def span(key):
    start = (key-128)*eco.DETAIL.size
    return slice(start, start+eco.DETAIL.size)


def ordinary(key):
    return tuple(1 + (key*17011 + lane*39119) % (5*Q) for lane in range(4))


def capacities(key):
    return (6*Q, 4*Q, 3*Q, 2*Q if key % 11 else 0)


class Inputs(NamedTuple):
    generation: int = 19
    calendar: tuple = (0, 100)
    capacity: int = eco.CAP
    interactions: tuple = eco.ZERO
    claims: tuple = ()
    disturbed: bool = False
    route_growth: bool = False
    override: tuple = ()


class Banks:
    """Two physical BS1 generations and the two bodies of one cohort page.

    As in the reserve fixture, owner 5 and the page lease are local trial IDs.
    The masks occupy the first four bytes of the separate seasonal bank.
    Python reader and trace objects are test instrumentation outside the image.
    The owner freezes published bytes and guarantees exclusive private writes
    under the lease. Identity checks catch remaps, not in-place edits by callers.
    """
    def __init__(self, rows):
        rows = tuple(islice(rows, len(KEYS)+1))
        if len(rows) != len(KEYS):
            raise ValueError("expected exactly ten detailed rows")
        self.mass = [bytearray(4096), bytearray(b'\xff'*4096)]
        self.page = bytearray(b'\xff'*capacity.PAGE_SPAN)
        market.PAGE.pack_into(self.page, 0, 5, 7, 0, 0, market.END, market.PAYLOAD, 0)
        self.seasonal = bytearray(1024)
        self.current = 0
        self.readers = [0, 0]
        self.active = False
        self.inputs = Inputs()
        for k in range(256):
            write(self.mass[0], k, ordinary(k))
        for key, row in zip(KEYS, rows):
            values, record = row.save()
            write(self.mass[0], key, values)
            self.detail(0)[span(key)] = record

    def detail(self, index):
        start = market.PAGE.size + index * (market.PAYLOAD//2)
        return memoryview(self.page)[start:start+market.PAYLOAD//2]

    @contextmanager
    def read(self):
        index = self.current
        self.readers[index] += 1
        try:
            with memoryview(self.mass[index]).toreadonly() as mass, self.detail(index).toreadonly() as detail:
                yield mass, detail
        finally:
            self.readers[index] -= 1

    def reserve(self):
        # Only distinct owning allocations are admitted. A sliced view can
        # have the right size and still overlap another owner's live bytes.
        if (type(self.mass) is not list or len(self.mass) != 2
                or type(self.current) is not int or self.current not in (0, 1)):
            raise ValueError("invalid census banks")
        buffers = (*self.mass, self.page, self.seasonal)
        if (len({id(b) for b in buffers}) != len(buffers)
                or any(type(b) is not bytearray or len(b) != n
                       for b, n in zip(buffers, (4096, 4096, capacity.PAGE_SPAN, 1024)))):
            raise ValueError("invalid or overlapping census banks")
        if self.active or self.readers[1-self.current]:
            raise ValueError("private generation still held")
        return self.mass[1-self.current], self.detail(1-self.current)


def schedule(jobs):
    """Validate both native halves and both disjoint LC5 passes before writing."""
    phases = ("BS1a", "prepare", "BS1b", "fold")
    parts, ordered = [], []
    chunks = {"BS1a": 0, "BS1b": 0}
    for job in jobs:
        occurrences, ids = job.occurrences, job.habitats
        if (type(occurrences) is not tuple or not occurrences or type(ids) is not tuple
                or any(type(o) is not tuple or len(o) != 2 or type(o[0]) is not str or type(o[1]) is not int
                       for o in occurrences)):
            raise ValueError("invalid visit descriptor")
        name = occurrences[0][0]
        if name not in phases:
            if ids or any(o[0] in phases for o in occurrences):
                raise ValueError("misplaced census visit")
            continue
        if (not ids or any(type(k) is not int for k in ids)
                or (name in ("prepare", "fold") and len(ids) not in (1, 2, 3, 4, 8))):
            raise ValueError("invalid job")
        if name in chunks:
            expected = ((name, chunks[name]),)
            chunks[name] += 1
        else:
            expected = tuple((name, key-128) for key in ids)
        if occurrences != expected:
            raise ValueError("visit occurrence does not match census job")
        parts.append((name, ids))
        ordered.extend((name, k) for k in ids)
    if ordered != [(name, k) for name, keys in zip(phases, (range(128), KEYS, range(128, 256), KEYS))
                   for k in keys]:
        raise ValueError("missing, repeated or reordered visit")
    return parts


def run(banks, jobs, permit, *, observe=lambda phase: None):
    """Execute the two physical sweeps, retaining the original bank through settlement."""
    parts = schedule(jobs)
    dst, records = banks.reserve()
    token = banks.inputs
    if not service.journal.exact(token, Inputs()) or type(permit) is not bool:
        raise ValueError("unsupported bloom inputs")
    with banks.read() as (source, opening), memoryview(banks.seasonal) as seasonal:
        def check_lease():
            if (banks.inputs is not token or banks.seasonal is not seasonal.obj
                    or banks.current != 0 or banks.mass[0] is not source.obj
                    or banks.mass[1] is not dst or banks.page is not opening.obj):
                raise ValueError("stale input lease")

        check_lease()
        published = {k: eco.restore(k, totals(source, k), opening[span(k)], clock=token.calendar)
                     for k in KEYS}
        if any(oa or oy for h in published.values() for oa, oy, _, _ in h.lanes):
            raise ValueError("ordinary cohorts")
        pins = eco.pin_routes(published, ROUTE, True)
        banks.active = True
        try:
            ceilings = {}
            visits = []
            # This locked layout prepares all ten at phase 12. None cross
            # from phase 4. The phase-4 cut has empty selected and ready masks.
            capacity.MASKS.pack_into(seasonal, 0, 0, 0)
            for phase, keys in parts:
                check_lease()
                if phase == "BS1b" and keys[0] == 128:
                    if capacity.MASKS.unpack_from(seasonal) != (0, 1023):
                        raise ValueError("incomplete preparation")
                    # No private pair may be read between native growth and
                    # the corresponding cohort fold. Re-arm in folded order.
                    capacity.MASKS.pack_into(seasonal, 0, 0, 0)
                for key in keys:
                    if phase == "prepare":
                        staged, _, ceilings[key] = eco.prepare(published[key], True)
                        x, records[span(key)] = staged.save()
                        write(dst, key, x)
                        capacity.MASKS.pack_into(seasonal, 0, 0, (1 << (key-127))-1)
                    elif phase == "fold":
                        # Deliberately no growth equation here. Consume the
                        # pinned opening and the actual output of BS1b.
                        x, y = totals(source, key), totals(dst, key)
                        staged = eco.restore(key, x, records[span(key)], clock=(1, 200))
                        lanes = tuple((0, 0, min(a, b), max(0, b-a)) for a, b in zip(x, y))
                        check, records[span(key)] = replace(staged, lanes=lanes).save()
                        if check != y:
                            raise ValueError("fold changed native totals")
                        capacity.MASKS.pack_into(seasonal, 0, 0, (1 << (key-127))-1)
                    else:
                        visits.append(key)
                        if key in published:
                            x = totals(dst, key)
                            row = eco.restore(key, x, records[span(key)], clock=(1, 200))
                            if x != totals(source, key) or any(lane != (0, 0, n, 0)
                                                              for n, lane in zip(x, row.lanes)):
                                raise ValueError("stale pre-growth row")
                            p, m = x[:2]
                            rates = (Q if row.pollinated else 0, -Q if p < 4*Q else Q if m < 3*Q else 0, 0, 0)
                            caps, matrix = (token.capacity,)*4, token.interactions
                        else:
                            x = totals(source, key)
                            rates, caps, matrix = RATES, capacities(key), MATRIX
                        y = tuple(eco.step(x[i], rates[i], caps[i], matrix[i], x) for i in range(4))
                        write(dst, key, y)
                # Observe published bytes and instrument private work. No
                # external reader may use a mixed post-growth/pre-fold image.
                observe(phase)
            check_lease()
            if capacity.MASKS.unpack_from(seasonal) != (0, 1023):
                raise ValueError("incomplete fold")
            grown = {k: eco.restore(k, totals(dst, k), records[span(k)], clock=(1, 200)) for k in KEYS}
            closed, moved, stocked = eco.migrate(grown, [(9, 128, 129, permit)], {}, (Q, 4*Q, eco.CAP),
                                                 frozen=pins)
            for key, row in closed.items():
                values, records[span(key)] = row.save()
                write(dst, key, values)
            check_lease()
            banks.current = 1 - banks.current
            banks.inputs = token._replace(generation=token.generation+1, calendar=(1, 200))
            return visits, moved, stocked, ceilings
        except Exception:
            capacity.MASKS.pack_into(seasonal, 0, 0, 0)
            raise
        finally:
            banks.active = False


class NativeFold(unittest.TestCase):
    def test_exact_row_count_and_disjoint_owning_buffers_before_any_write(self):
        rows = tuple(service.rows())
        for wrong in (rows[:-1], rows + (rows[0],)):
            with self.assertRaisesRegex(ValueError, "exactly ten"):
                Banks(iter(wrong))
        jobs = service.issued_jobs(service.READ, service.kernel.PACKET)
        for target in ("mass", "seasonal", "view", "detail", "short"):
            banks = Banks(rows)
            if target == "mass":
                banks.mass[1] = banks.mass[0]
            elif target == "seasonal":
                banks.seasonal = banks.mass[0]
            elif target == "view":
                banks.seasonal = memoryview(banks.mass[1])[64:1088]
            elif target == "detail":
                banks.page = memoryview(banks.mass[0])[:capacity.PAGE_SPAN]
            else:
                banks.mass[1].pop()
            buffers = (*banks.mass, banks.seasonal, banks.page)
            before = tuple(map(bytes, buffers))
            with self.assertRaisesRegex(ValueError, "census banks"):
                run(banks, jobs, False)
            self.assertEqual(tuple(map(bytes, buffers)), before)
            self.assertEqual((banks.current, banks.readers), (0, [0, 0]))

    def test_seasonal_rebind_never_clears_another_generation(self):
        jobs = service.issued_jobs(service.READ, service.kernel.PACKET)
        for alias in (False, True):
            banks = Banks(service.rows())
            masks = banks.seasonal
            opening = bytes(banks.mass[0])
            replacement = banks.mass[0] if alias else bytearray(b'S'*1024)
            before = bytes(replacement)

            def rebind(phase):
                if phase == "fold" and capacity.MASKS.unpack_from(masks)[1] == 1023:
                    banks.seasonal = replacement

            with self.assertRaisesRegex(ValueError, "stale"):
                run(banks, jobs, False, observe=rebind)
            self.assertEqual((banks.current, banks.readers), (0, [0, 0]))
            self.assertEqual((banks.mass[0], replacement), (opening, before))
            self.assertEqual(capacity.MASKS.unpack_from(masks), (0, 0))

    def test_job_occurrences_are_bound_to_native_ordinals_and_detail_keys(self):
        jobs = service.issued_jobs(service.READ, service.kernel.PACKET)
        for name in ("BS1a", "BS1b", "prepare", "fold"):
            hit = next(i for i, job in enumerate(jobs) if job.occurrences[0][0] == name)
            job = jobs[hit]
            for wrong in ((), ((name, False),), ((name, 1),) + job.occurrences[1:],
                          job.occurrences + ((name, 0),), tuple(reversed(job.occurrences))):
                if service.journal.exact(wrong, job.occurrences):
                    continue
                changed = jobs[:hit] + (job._replace(occurrences=wrong),) + jobs[hit+1:]
                with self.assertRaisesRegex(ValueError, "visit"):
                    schedule(changed)

    def test_mixed_chunks_match_scalar_once_per_lane_and_keep_both_banks(self):
        rows = list(service.rows())
        # Include a one-raw mortality tail and a producer that would grow
        # from 4Q to 6Q to 7.5Q if recomputed at the later detail fold.
        rows[2] = replace(rows[2], lanes=((0, 0, 3*Q, Q), (0, 0, 2*Q, Q), *rows[2].lanes[2:]))
        rows[3] = replace(rows[3], lanes=(rows[3].lanes[0], (0, 0, 0, 1), *rows[3].lanes[2:]))
        scalar = tuple(eco.sweep(h, True) for h in rows)
        pins = eco.pin_routes({h.key:h for h in rows}, ROUTE, True)
        expected = bytearray(4096)
        for k in range(256):
            if k not in KEYS:
                x = ordinary(k)
                # Direct D28 fixed-point reference independent of eco.step.
                for i, (rate, cap) in enumerate(zip(RATES, capacities(k))):
                    u = rate - (rate*(x[i]*(Q*Q//cap)//Q)//Q) if cap else 0
                    u += sum(a*b//Q for a, b in zip(MATRIX[i], x))
                    y = max(0, min(cap, x[i]+x[i]*u//Q))
                    WORD.pack_into(expected, 4*(256*i+k), y)
        for permit in (False, True):
            final, moved, stocked, effects = service.settlement(pins, scalar, permit)
            for k, (values, _) in final:
                write(expected, k, values)
            for widths, breaks in (((32, 32), ((), ())), ((23, 5), ((127,), (1, 9, 10, 11, 127)))):
                jobs = service.issued_jobs(service.READ, service.kernel.PACKET, widths=widths, breaks=breaks,
                                           pre_cuts=1, fold_cuts=4)
                banks = Banks(rows)
                with banks.read() as (old, details):
                    before = bytes(old), bytes(details)

                    def observe(phase):
                        self.assertEqual(banks.readers, [2, 0])
                        with self.assertRaisesRegex(ValueError, "held"):
                            banks.reserve()
                        with banks.read() as now:
                            self.assertEqual(now, before)
                        if phase == "BS1a":
                            self.assertEqual(capacity.staged_keys(KEYS, 0, banks.seasonal[:4]), ())
                        if phase == "BS1b":
                            self.assertEqual(capacity.MASKS.unpack_from(banks.seasonal), (0, 0))
                        if phase == "prepare":
                            _, ready = capacity.MASKS.unpack_from(banks.seasonal)
                            for key in KEYS:
                                if ready & (1 << (key-128)):
                                    staged = eco.prepare(rows[key-128], True)[0]
                                    self.assertEqual((totals(banks.mass[1], key), banks.detail(1)[span(key)]),
                                                     staged.save())

                    with patch.object(eco, "step", wraps=eco.step) as step:
                        visits, transfers, paid, ceilings = run(banks, jobs, permit, observe=observe)
                    self.assertEqual(step.call_count, 4*256)
                    self.assertEqual(visits, list(range(256)))
                    self.assertEqual((transfers, paid), (moved, stocked))
                    self.assertEqual(ceilings, {k:c for k, _, c in effects})
                    self.assertEqual((old, details), before)
                    self.assertEqual(banks.readers, [1, 0])
                    with self.assertRaisesRegex(ValueError, "held"):
                        banks.reserve()
                    with banks.read() as (mass, detail):
                        self.assertEqual(mass, expected)
                        self.assertEqual(detail, b"".join(record for _, (_, record) in final))
                        self.assertEqual((totals(mass, 130)[0], totals(mass, 131)[1]), (6*Q, 0))
                self.assertEqual(banks.readers, [0, 0])
                self.assertIs(banks.reserve()[0], banks.mass[0])
                self.assertEqual((len(banks.page), len(banks.seasonal)), (1312, 1024))
                with self.assertRaises(ValueError):
                    bytes(old)

    def test_fail_closed_before_any_write_and_on_stale_cut(self):
        jobs = service.issued_jobs(service.READ, service.kernel.PACKET)
        rows = list(service.rows())
        for change in (dict(capacity=eco.CAP-1), dict(capacity=float(eco.CAP)), dict(calendar=(0, 101)),
                       dict(generation=18), dict(interactions=((1, 0, 0, 0), *eco.ZERO[1:])),
                       dict(disturbed=True), dict(claims=(9,)), dict(route_growth=True), dict(override=(1,))):
            banks = Banks(rows)
            banks.inputs = Inputs(**change)
            with self.assertRaisesRegex(ValueError, "unsupported"):
                run(banks, jobs, True)
            self.assertEqual(banks.mass[1], b'\xff'*4096)
        last = rows[-1]
        for bad in (replace(last, realm=9), replace(last, key=138), replace(last, due=101),
                    replace(last, lanes=((1, 0, 1, 0), *last.lanes[1:]))):
            banks = Banks([*rows[:-1], bad])
            with self.assertRaises(ValueError):
                run(banks, jobs, True)
            self.assertEqual(banks.mass[1], b'\xff'*4096)
            self.assertEqual(banks.readers, [0, 0])
        for phase in ("BS1a", "prepare", "BS1b", "fold"):
            banks = Banks(rows)
            before = bytes(banks.mass[0]), bytes(banks.detail(0))

            def invalidate(name):
                if phase == name:
                    banks.inputs = Inputs()  # An equal-valued replacement is still a new lease.

            with self.assertRaisesRegex(ValueError, "stale"):
                run(banks, jobs, True, observe=invalidate)
            self.assertEqual((banks.current, banks.readers, banks.active), (0, [0, 0], False))
            self.assertEqual((banks.mass[0], banks.detail(0)), before)
            self.assertEqual(capacity.MASKS.unpack_from(banks.seasonal), (0, 0))

    def test_torn_or_rebound_private_results_cannot_publish(self):
        jobs = service.issued_jobs(service.READ, service.kernel.PACKET)
        for damage in ("ready", "pair", "remap"):
            banks = Banks(service.rows())

            def damage_last(phase):
                if phase == "prepare" and capacity.MASKS.unpack_from(banks.seasonal)[1] == 1023:
                    if damage == "ready":
                        banks.seasonal[3] ^= 2
                    elif damage == "pair":
                        write(banks.mass[1], 137, (eco.CAP,)*4)
                    else:
                        banks.mass[1] = banks.mass[1].copy()

            with self.assertRaises(ValueError):
                run(banks, jobs, False, observe=damage_last)
            self.assertEqual((banks.current, banks.readers, banks.active), (0, [0, 0], False))
            self.assertEqual(capacity.MASKS.unpack_from(banks.seasonal), (0, 0))

    def test_pricing_remains_separate_from_arithmetic(self):
        for tariff in (None, service.kernel.PACKET, service.model.Tariff((1, 1, 2, 2), (1, 1, 2, 2))):
            jobs = service.issued_jobs(service.READ, tariff)
            work, _, _ = service.quote(service.READ, tariff)
            parts = schedule(jobs)
            self.assertEqual(sum(job.price for job in jobs), work.total)
            self.assertEqual(sum(name.startswith("BS1") for name, _ in parts), work.background-4)
            self.assertEqual(sum(job.price for job in jobs if job.occurrences[0][0] == "fold"), work.fold)
            self.assertEqual(sum(job.price for job in jobs if job.occurrences[0][0] == "prepare"), work.prepare)
            hit = next(i for i, j in enumerate(jobs) if j.occurrences[0][0] == "BS1b")
            for altered in (jobs[:hit]+jobs[hit+1:], jobs[:hit]+(jobs[hit],)+jobs[hit:],
                            jobs[:hit]+(jobs[hit+1], jobs[hit])+jobs[hit+2:]):
                with self.assertRaisesRegex(ValueError, "visit"):
                    schedule(altered)


if __name__ == "__main__":
    unittest.main()
