"""Reserve the 105-date ledger inside the paid W7 source budget before issue.

Three independent mandatory sources remain resident. Only the original one
is read on each date. This offline trial cannot establish live ownership.
"""
import json
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_transfer_sources as src
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_transfer_sources as src


lead, m, s, w = src.lead, src.m, src.s, src.w
PAGE = w.PAGE
GUARD = m.r.ml.GUARD
# Most hot 1x floor banks beside three mandatory sources in WR01, WC01, WD01 and
# WG01. The shipping policy holds none. A third bank is the refusing control.
HOT_BANKS = 2
HEADER = Struct("<4sI3Q")  # tag, epoch, generation, first and last covered us
SPAN = Struct("<4Q")       # owner, first byte, exclusive end, CPU write permission


class Grant(NamedTuple):
    sources: src.Grant
    record: bytes


def permit():
    """An independently approved synthetic page assignment, including its lifetime.

    Offsets are in a physical budget inventory. The ledger is a separate
    writable host allocation, never a subview of the read-only map.
    """
    sources = src.permit()
    mapped = w.BOOKS + 257*PAGE
    start = w.SOURCE - lead.BOOK
    spans = [(801, 0, w.BOOKS, 1), (802, w.BOOKS, mapped, 0),
             (803, mapped, start, 0), (804, start, w.SOURCE, 1)]
    for i in range(3):
        lo = w.SOURCE+i*s.MANDATORY
        spans.append((701+i, lo, lo+s.MANDATORY, 0))
    record = HEADER.pack(b"WR01", 1, 11, 0, lead.END)
    return Grant(sources, record+b"".join(SPAN.pack(*row) for row in spans))


def _inventory(g):
    if not s._same(g, permit()):
        raise ValueError("foreign reservation, dates or sources")
    if src.BOOK+len(g.record) != lead.BOOK:
        raise BufferError("reservation exceeds unused ledger tail")
    rows = tuple(SPAN.iter_unpack(g.record[HEADER.size:]))
    owners = {row[0] for row in rows}
    if (len(owners) != 7 or owners.intersection(i for i, _ in g.sources.route.buffers)
            or any(a[2] != b[1] for a, b in zip(rows, rows[1:]))
            or any(lo >= hi or lo % PAGE or hi % PAGE for _, lo, hi, _ in rows)):
        raise BufferError("overlap or invalid backing")
    sizes = tuple(hi-lo for _, lo, hi, _ in rows)
    if (sum(sizes[:4]) != w.SOURCE or sizes[0] != w.BOOKS or sizes[3] != lead.BOOK
            or sizes[4:] != (s.MANDATORY,)*3 or rows[4][0] != g.sources.mandatory[0]):
        raise BufferError("changed source inventory")
    return sizes


def _rounded(extents):
    # Each retained object and cache allocation rounds independently.
    if type(extents) is not tuple or any(type(n) is not int or not 0 < n < 2**64 for n in extents):
        raise ValueError("invalid external extents")
    return sum(w.ceil_div(n, PAGE)*PAGE for n in extents)


def _service(q, sizes, cache, retained):
    packets, cuts, service, pins = m.stream_fixture()
    if (service.mapped != sizes[1] or service.cache or service.retained
            or any(p.pages*PAGE != sizes[1] for p in pins)):
        raise BufferError("unexpected W7 resident set")
    paid = service._replace(read=176*s.MIB, cache=_rounded(cache),
                            retained=sizes[3]+_rounded(retained))
    # Include the ledger in every source window, even as maps retire.
    times = m.qualify_stream(packets, cuts, paid, pins,
                             releases=tuple(job.source for job in q.trace.groups))
    left = sizes[2]-paid.cache-(paid.retained-sizes[3])
    if left < 0:
        raise BufferError("competing W7 claims")
    return max(times), left


def _admit_banks(n):
    if type(n) is not int or not 1 <= n <= lead.grid.floor.SLOTS:
        raise ValueError("invalid bank count")
    if n > HOT_BANKS:
        raise BufferError("too many hot banks for three mandatory sources")


def _loading(q, sizes, extra=0, pressure=GUARD, banks=HOT_BANKS):
    # The original _price adds a separate 32 KiB ledger. Here every queue
    # already buys the full 10 MiB window, including all 320 source pages.
    # D19 needs a single working page and a separately funded immutable
    # source. Any additional backing in extra stays charged at every cut.
    result = lead.grid.quote(floor_banks=banks, releases=q.trace.old, pressure=pressure,
                             extra=src.ui.PAGE+sum(sizes[4:])+extra)
    if result["old_at_end"] != 80 or any(result["released"]) or result["source_credit"]:
        raise BufferError("unexpected release")
    return result["loading"]


def _screen_terms(q):
    """Check the two scratch appointments. Actual reader retirement is external."""
    ui = src.ui
    window = ui._window(src.cold.plan(src.cold.permit()))
    first_close = q.polls[ui.AT-1].ready
    reopen = lead.LIVE+s.UI.ready
    if not (window.pin < window.checked <= window.closed == first_close
            < reopen < window.mapped <= q.screen[0].started
            < window.release == q.screen[-1].finished <= q.trace.valid_through):
        raise BufferError("unproved D19 scratch reuse or source lifetime")
    return dict(working_bytes=ui.PAGE, first_close_us=first_close, reopen_us=reopen,
                prefunded_source_bytes=ui.N, pin_us=window.pin, through_us=window.release)


def plan(g, *, cache=(), retained=(), extra=0, pressure=GUARD, banks=HOT_BANKS):
    if (type(extra) is not int or not 0 <= extra < 2**64
            or type(pressure) is not int or not 0 <= pressure <= GUARD):
        raise ValueError("invalid additional backing or guard")
    _admit_banks(banks)
    sizes = _inventory(g)
    q, metrics = src.plan(g.sources)
    screen = _screen_terms(q)
    service, left = _service(q, sizes, cache, retained)
    loading = _loading(q, sizes, extra, pressure, banks)
    if loading["fit"] != loading["eligible"] or loading["eligible"] != 72:
        raise BufferError("unfunded placement")
    # Keep the original one-source price separate from the new triple.
    original = metrics.pop("peak")
    return q, dict(calendar=metrics, separate_one=original, reserved_three=loading, screen=screen,
                   ledger=lead.BOOK, pages=tuple(n//PAGE for n in sizes),
                   unused_source_pages=left//PAGE, serial_check_us=service)


def _holds(g, q, observed):
    """Compare the approved WR01 tail with the allocation inventory at each cut.

    Samples are offline evidence. A runtime must prove uninterrupted leases
    between the cuts, including while the W7 source mapping is replaced.
    """
    tag, epoch, generation, start, through = HEADER.unpack_from(g.record)
    t = q.trace
    if ((tag, epoch, generation, start, through) !=
            (b"WR01", t.epoch, t.generation, 0, t.valid_through)
            or type(observed) is not tuple or len(observed) != len(t.displays)):
        raise ValueError("missing reservation coverage")
    for d, receipt in zip(t.displays, observed):
        if not d.current or not s._same(receipt, (d.frame, g.record)):
            raise ValueError("stale or reassigned owner")


def verify(g, q, observed, **charges):
    if not s._same(q, plan(g, **charges)[0]):
        raise BufferError("changed calendar or backing")
    _holds(g, q, observed)
    return src.verify(g.sources, q)


def report():
    g = permit()
    q, result = plan(g)
    samples = tuple((f, g.record) for f in range(105))
    sizes = _inventory(g)
    independent = lead._price(q.trace.old, HOT_BANKS, src.ui.PAGE+3*s.MANDATORY)
    screen = _loading(q, sizes, extra=src.ui.N)
    third = tuple(_loading(q, sizes, extra=n, banks=HOT_BANKS+1) for n in (0, PAGE, src.ui.N))
    return dict(result, separate_three=independent, extra_screen_source=screen, third_bank=third,
                proof=verify(g, q, samples))


class Reservation(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.g = permit()
        cls.q, _ = plan(cls.g)

    def test_same_cold_route_and_three_separate_sources(self):
        results = report()
        self.assertTrue(s._same(self.q, src.plan(src.permit())[0]))
        self.assertEqual(results["proof"], (
            "65a90b83e6a9a6dec8c6e691b5295b446a8ea9e98138915ffecd5defe60778ab",
            "b7c2ba3a8b504c1afa7024779824ef13b645dd81092a3cf6b3538a1da0a76345"))
        self.assertEqual(results["separate_one"], 1609984282)
        self.assertEqual(results["pages"], (20, 257, 41, 2, 48, 48, 48))
        self.assertEqual((results["serial_check_us"], results["ledger"]), (54987, 32768))
        prior, revised = results["separate_three"], results["reserved_three"]
        self.assertEqual((prior["peak"], prior["margin"], prior["fit"]), (1604495642, 6117094, 72))
        self.assertEqual((revised["peak"], revised["margin"], revised["fit"]), (1604462874, 6149862, 72))
        self.assertEqual((revised["controls"], revised["comfortable"]), (288, 0))
        self.assertEqual(prior["peak"]-revised["peak"], lead.BOOK)
        # A third hot bank does not fund the same reservation.
        third = results["third_bank"]
        self.assertEqual([(r["peak"], r["margin"], r["fit"]) for r in third],
                         [(1611524378, -911642, 68), (1611540762, -928026, 68),
                          (1612343578, -1730842, 66)])
        self.assertEqual(third[0]["peak"]-revised["peak"], lead.grid.floor.charges(1)["bank"])
        dates = self.q.trace.displays
        self.assertEqual((len(dates), sum(d.charged for d in dates)), (105, 1000641568))
        peak = max(d.charged+n for d, n in zip(dates, self.g.sources.route.lead.other))
        self.assertEqual((peak, peak+s.MANDATORY), (59910496, 60696928))

    def test_source_and_process_limits_are_independent(self):
        sizes = _inventory(self.g)
        self.assertEqual(_service(self.q, sizes, (40*PAGE,), (1,)), (54987, 0))
        for cache, retained in (((41*PAGE+1,), ()), ((40*PAGE,), (1, 1)), ((), (42*PAGE,))):
            self.assertRaises(w.FullRequired, _service, self.q, sizes, cache, retained)
        self.assertRaises(ValueError, _service, self.q, sizes, (True,), ())
        self.assertEqual(plan(self.g, extra=6149862)[1]["reserved_three"]["margin"], 0)
        self.assertRaises(BufferError, plan, self.g, extra=6149863)
        self.assertRaises(BufferError, plan, self.g, pressure=1604462873)
        self.assertRaisesRegex(BufferError, "hot banks", plan, self.g, banks=3)
        for banks in (0, 4, True, 2.0):
            self.assertRaises(ValueError, plan, self.g, banks=banks)
        self.assertRaises(ValueError, plan, self.g, pressure=GUARD+1)
        self.assertRaises(ValueError, plan, self.g, extra=-1)
        for pages, row in ((375, (72, 5862)), (376, (68, -10522))):
            spill = _loading(self.q, sizes, pages*PAGE)
            self.assertEqual((spill["fit"], spill["margin"]), row)

    def test_map_includes_part_origin_and_every_frame_header(self):
        packets, _, _, pins = m.stream_fixture()
        sizes = _inventory(self.g)
        self.assertEqual((w.stream.BODY_ORIGIN, m.codec.HEADER), (256, 14))
        for packet, pin in zip(packets, pins):
            self.assertEqual((packet.decoded, len(packet.sizes)), (4*s.MIB, 65))
            self.assertTrue(all(z == n+m.codec.HEADER for z, n in packet.sizes))
            extent = w.stream.BODY_ORIGIN+sum(z for z, _ in packet.sizes)
            self.assertEqual((extent, sizes[1]-extent), (4195470, 15218))
            self.assertEqual(_rounded((extent,)), pin.pages*PAGE)
        # A second physical mapping cannot share the first mapping's tail.
        self.assertEqual(sizes[1]-sizes[2], 3538944)
        self.assertRaises(w.FullRequired, _service, self.q, sizes, (sizes[1],), ())

    def test_screen_scratch_reuse_and_separate_immutable_input(self):
        q, ui = self.q, src.ui
        self.assertEqual(_screen_terms(q), dict(
            working_bytes=16384, first_close_us=2382153, reopen_us=2400000,
            prefunded_source_bytes=819200, pin_us=2373478, through_us=2432420))
        self.assertEqual(_rounded((q.trace.displays[ui.AT].asset.ui,)), ui.N)
        self.assertEqual((_rounded((ui.N,)), _rounded((ui.N+1,))), (50*PAGE, 51*PAGE))
        polls = list(q.polls)
        polls[ui.AT-1] = polls[ui.AT-1]._replace(ready=lead.LIVE+s.UI.ready)
        self.assertRaises(BufferError, _screen_terms, q._replace(polls=tuple(polls)))
        early = q.screen[-1]._replace(finished=q.screen[-1].finished-1)
        self.assertRaises(BufferError, _screen_terms, q._replace(screen=(*q.screen[:-1], early)))
        # Price the full 50-page owner throughout all 105 dates. This changes
        # residency only. The two complete source reads are already charged.
        spill = _loading(q, _inventory(self.g), extra=ui.N)
        self.assertEqual((spill["peak"], spill["margin"], spill["fit"]), (1605282074, 5330662, 72))
        self.assertEqual(plan(self.g, extra=ui.N)[1]["reserved_three"], spill)

    def test_window_is_funded_once_on_every_queue(self):
        base = m.r.Route("grid", (80, 80, 6), "original", "fixed", pins=2)
        prior = m.r.placements(base)
        charged = m.priced_rows(base._replace(queue="window"), pressure=GUARD, extra=0)
        self.assertEqual((len(prior), len(charged), w.WINDOW), (288, 288, 10*s.MIB))
        self.assertEqual({row.queue for row in prior}, {"full", "bounded", "both"})
        for old, new in zip(prior, charged):
            replaced = w.LOGICAL if old.queue in ("full", "both") else 0
            self.assertEqual(new, old._replace(peak=old.peak-replaced+w.WINDOW))

    def test_reservation_identity_and_live_cuts(self):
        g = self.g
        self.assertEqual((len(g.record), src.BOOK), (256, 32512))
        self.assertEqual(HEADER.unpack_from(g.record), (b"WR01", 1, 11, 0, 3500000))
        # All seven owner IDs, page addresses, permissions and the full
        # lifetime are covered by the approval, including unused capacity.
        for i in range(len(g.record)):
            bad = g.record[:i]+bytes([g.record[i]^1])+g.record[i+1:]
            self.assertRaises(ValueError, plan, g._replace(record=bad))
        for bad in (g.record[:-1], g.record+b"\0", bytearray(g.record)):
            self.assertRaises(ValueError, plan, g._replace(record=bad))
        late = self.q.trace.groups[-1]
        late = late._replace(source=late.source._replace(released=late.private_commit))
        trace = self.q.trace._replace(groups=(*self.q.trace.groups[:-1], late))
        self.assertRaises(BufferError, _service, self.q._replace(trace=trace), _inventory(g), (), ())
        self.assertRaises(ValueError, plan, g._replace(sources=g.sources._replace(parallel_poll=False)))

    def test_reject_reassignment_after_stream_retirement(self):
        g, q = self.g, self.q
        samples = tuple((f, g.record) for f in range(105))
        self.assertRaises(BufferError, verify, g, q._replace(polls=q.polls[:-1]), samples)
        self.assertRaises(w.FullRequired, verify, g, q, samples, retained=(42*PAGE,))
        self.assertRaises(ValueError, _holds, g, q, samples[:-1])
        self.assertRaises(ValueError, _holds, g, q, samples[:71]+samples[70:71]+samples[72:])
        for owner, field, value in ((3, 0, 802), (3, 1, w.SOURCE-3*PAGE), (3, 3, 0),
                                    (6, 0, 701), (6, 2, w.SOURCE+3*s.MANDATORY-PAGE)):
            changed = bytearray(g.record)
            offset = HEADER.size+owner*SPAN.size
            row = list(SPAN.unpack_from(changed, offset))
            row[field] = value
            SPAN.pack_into(changed, offset, *row)
            for f in (0, 48, 71, 72, 104):
                wrong = (*samples[:f], (f, bytes(changed)), *samples[f+1:])
                self.assertRaises(ValueError, _holds, g, q, wrong)


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        print(json.dumps(report(), indent=2, sort_keys=True))
    else:
        unittest.main()
