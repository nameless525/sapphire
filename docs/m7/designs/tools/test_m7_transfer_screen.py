"""WD01. Load D19 from a separate file after the W7 mapping budget retires.

One fresh authorization only. Modeled service, callbacks, page ownership
and runtime evidence. Python fixtures and independent replays are offline.
"""
from functools import lru_cache
from hashlib import sha256
import json
import os
from pathlib import Path
import stat
from struct import Struct
import sys
from tempfile import TemporaryDirectory
from threading import Thread
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_transfer_slab as wc
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_transfer_slab as wc


wr, src, ui, s, lead = wc.wr, wc.src, wc.ui, wc.s, wc.lead
PAGE, w, cap, N = wc.PAGE, wr.w, wc.cap, ui.N
HEADER = Struct("<4sI7Q32s32s")
FILE = Struct("<5Q")  # device, inode, extent, mtime_ns, ctime_ns
# Epoch, generation, lease, role, date, start, finish, successful callback,
# hash of predecessor and applicable evidence. This occupies one record.
EVENT = Struct("<8Q32s32s128x")
# Independent appointment limits. The service calculation must match.
DATES = ((58, 1940341, 1945432), (59, 1973674, 1982548), (60, 2007007, 2020580),
         (61, 2040341, 2046773), (74, 2473674, 2477664))
# These are budget offsets, not subviews. No owner may spend the remainder.
# The last flag is application write permission. Only the OS clears and
# fills its private cache. The application clears its own separate copy.
CHILDREN = ((805, 20*PAGE, 70*PAGE, 0), (806, 70*PAGE, 120*PAGE, 1),
            (807, 120*PAGE, 121*PAGE, 1), (808, 121*PAGE, 122*PAGE, 1))


class Package(NamedTuple):
    path: Path
    identity: tuple


class Grant(NamedTuple):
    sources: src.Grant
    ledger: bytes
    work: bytes
    record: bytes
    package: Package


def _identity(values):
    if (type(values) is not tuple or len(values) != 5
            or any(type(v) is not int or not 0 <= v < 2**64 for v in values)
            or values[2] != N):
        raise ValueError("invalid file identity")
    return values


def _stamp(package):
    """Validate the trusted cook's descriptor without touching the file."""
    if (type(package) is not Package or type(package.path) is not type(Path())
            or not package.path.is_absolute()):
        raise ValueError("invalid package path")
    path = os.fsencode(package.path)
    if b"\0" in path or len(path)+FILE.size > PAGE:
        raise ValueError("invalid package metadata")
    return FILE.pack(*_identity(package.identity))+path


@lru_cache(maxsize=None)
def _wc_permit_cached():
    return wc.permit()


@lru_cache(maxsize=None)
def _wc_plan_default_cached():
    return wc.plan(_wc_permit_cached())


@lru_cache(maxsize=None)
def _cold_window_cached():
    return ui._window(wc.cold.plan(wc.cold.permit()))


@lru_cache(maxsize=None)
def _source_examples_cached():
    return wc.m.source_examples()


@lru_cache(maxsize=None)
def _wc_receipts_cached():
    return wc.receipts()


@lru_cache(maxsize=None)
def _cooked_image_cached():
    return ui.hud.compact.cook(0)[-1]


@lru_cache(maxsize=None)
def _hud_display_cached():
    return ui.hud.display()


@lru_cache(maxsize=None)
def _hud_trial_cached():
    return ui.hud.ui.trial()


@lru_cache(maxsize=None)
def _permit_constants():
    old = _wc_permit_cached()
    ledger = b"WR02"+old.base.record[4:]
    work = wc.HEADER.pack(b"WC02", *wc.HEADER.unpack(old.record)[1:-1], sha256(ledger).digest())
    screen = old.base.sources.route.screen
    children_bytes = b"".join(wr.SPAN.pack(*r) for r in CHILDREN)
    work_digest = sha256(work).digest()
    return old.base.sources, ledger, work, screen, work_digest, children_bytes


def permit(package):
    """Synthetic pre-issue approval. Never derive this from the later I/O."""
    sources, ledger, work, screen, work_digest, children_bytes = _permit_constants()
    h = HEADER.pack(b"WD01", 1, 11, 802, 59, 61, lead.END, screen.lease, N,
                    work_digest, sha256(screen.control+_stamp(package)).digest())
    record = h+children_bytes
    return Grant(sources, ledger, work, record, package)


def _check(g):
    if type(g) is not Grant or not s._same(g, permit(g.package)):
        raise ValueError("foreign, issued or changed screen authority")


def _inventory(g, f):
    spans = tuple(wr.SPAN.iter_unpack(g.ledger[wr.HEADER.size:]))
    if f < 59:
        return spans
    children = list(wr.SPAN.iter_unpack(g.record[HEADER.size:]))
    # Reserve before the clear. At the end of date 60 the host copy is
    # immutable. The cache and the host allocation never share backing.
    if f >= 61:
        children[1] = (*children[1][:3], 0)
    spare = (802, children[-1][2], spans[1][2], 0)
    return (spans[0], *children, spare, *spans[2:])


def evidence(g):
    """Synthetic successful observations, never a source of runtime authority."""
    _check(g)
    samples = tuple((f, g.ledger, _inventory(g, f)) for f in range(105))
    releases = _source_examples_cached()
    stamp = Struct("<QQ32s7Q")
    audit = sha256(g.ledger+b"".join(stamp.pack(*r) for r in releases)).digest()
    wc_rcpts = _wc_receipts_cached()
    work, chain = [], g.work
    for event in wc_rcpts[:2]:
        chain = wc.EVENT.pack(*wc.EVENT.unpack(event)[:-1], sha256(chain).digest())
        work.append(chain)
    # Bind the two WC02 handoffs into the audit, the seal into first use
    # and the final WC02 closure into retirement. Never prewrite receipts.
    screen = g.sources.route.screen
    prior = g.record+work[1]
    events = []
    proofs = (audit, sha256(g.record).digest(),
              sha256(wr.SPAN.pack(*CHILDREN[1])+_stamp(g.package)).digest(),
              screen.control, screen.final)
    for i, (f, start, end) in enumerate(DATES):
        if f == 74:
            chain += prior
            for event in wc_rcpts[2:]:
                chain = wc.EVENT.pack(*wc.EVENT.unpack(event)[:-1], sha256(chain).digest())
                work.append(chain)
            prior += work[-1]
        prior = EVENT.pack(1, 11, screen.lease, i, f, start, end, 1,
                           sha256(prior).digest(), proofs[i])
        events.append(prior)
    return samples, releases, tuple(work), tuple(events)


def _fund(g, q, competing):
    if (type(competing) is not int or not 0 <= competing < 2**64
            or len(g.record) != EVENT.size or EVENT.size != 256
            or len(g.ledger)+src.BOOK != lead.BOOK):
        raise ValueError("invalid records")
    used = wc.ROUTING+len(g.work)+5*wc.EVENT.size+len(g.record)+len(DATES)*EVENT.size
    if used+competing > wc.META:
        raise BufferError("routing tail")
    private = {901, 902, g.sources.route.screen.lease, *(i for i, _ in g.sources.route.buffers)}
    for f in (0, 59, 61):
        spans = _inventory(g, f)
        owners = {i for i, *_ in spans}
        if (len(owners) != len(spans) or owners & private or spans[0][1]
                or spans[-1][2] != w.SOURCE+3*s.MANDATORY
                or any(a[2] != b[1] for a, b in zip(spans, spans[1:]))
                or any(lo >= hi or lo % PAGE or hi % PAGE for _, lo, hi, _ in spans)):
            raise BufferError("overlapping allocations")
    if (tuple(b-a for _, a, b, _ in CHILDREN) != (N, N, PAGE, PAGE)
            or _inventory(g, 61)[5][2]-CHILDREN[-1][2] != 155*PAGE
            or N+2*w.LEAF >= s.MIB or cap.pending):
        raise BufferError("unfunded file, queue or pending reads")
    # All 16 cuts must have independent I/O, worker, cache, reader, unmap
    # and source retirement evidence. The private commit is not visibility.
    releases = tuple(job.source for job in q.trace.groups)
    if (not s._same(releases, _source_examples_cached())
            or not max(x.released for x in releases) < q.trace.groups[-1].private_commit
            < wc.EVENT.unpack(_wc_receipts_cached()[1])[5] < q.polls[58].ready):
        raise BufferError("unretired map or late handoff")
    return used


def _service(q):
    # Each invocation waits for mandatory close, then pays a fresh setup,
    # an extra ledger and routing pair and a separate 2 ms completion poll.
    # No overlap with another callback or use of idle time on another date.
    page = s._us(PAGE, cap.source)
    common = cap.setup+cap.remap+wc.cold.RECORD+2*page
    image = s._us(N, cap.source)
    io = s._us(N, ui.COLD)+2*image+w.ceil_div(N, w.LEAF)*20
    # After audit, charge a metadata and scratch pair each time, even
    # on release. Cold input pays cache fill, cache read and host write.
    pairs = 4*page
    work = ((w.BOOKS, s._us(w.BOOKS, cap.source)+len(q.trace.groups)*20),
            (4*PAGE+2*N, pairs+2*image), (4*PAGE+3*N, pairs+io),
            (4*PAGE+N, pairs+image), (4*PAGE, pairs))
    delta, margins = {}, []
    for (f, begin, end), (extra, duration) in zip(DATES, work):
        p = q.polls[f]
        if (q.trace.displays[f].asset or begin != p.ready or begin+common+duration != end
                or not q.polls[f-1].retired < begin < end <= p.submit < p.retired
                or p.retired > (f+1)*1000000//30):
            raise BufferError("late service, tied receipt or busy lane")
        delta[f] = 2*(PAGE+lead.BOOK)+extra
        margins.append(p.submit-end)
    window = _cold_window_cached()
    if not (DATES[3][2] < window.pin < window.release == q.screen[-1].finished
            < wc.EVENT.unpack(_wc_receipts_cached()[-1])[5] < DATES[-1][1] < DATES[-1][2]
            < q.trace.valid_through):
        raise BufferError("missing source coverage")
    return delta, tuple(margins)


def plan(g, *, competing=0, **charges):
    _check(g)
    # Reference arithmetic only. Keep all WC01 service, physical charges,
    # the full 10 MiB window and 41-page limit on other cache and retention.
    base, out = wc.plan(_wc_permit_cached(), **charges) if charges else _wc_plan_default_cached()
    used = _fund(g, base, competing)
    delta, margins = _service(base)
    rows = tuple(d._replace(charged=d.charged+delta.get(d.frame, 0))
                 for d in base.trace.displays)
    q = base._replace(trace=base.trace._replace(displays=rows))
    metrics = wc.cold._margins(g.sources.route, q)
    loads = tuple(d.charged+n for d, n in zip(rows, g.sources.route.lead.other))
    stressed = tuple(v+2*lead.BOOK*(f in (*src.EARLY, *range(48, 57), 71, 72))
                     for f, v in enumerate(loads))
    if (max(stressed) > s.LIMIT or metrics["total"] != out["traffic"]+sum(delta.values())
            or metrics["writer"] != out["margin"]):
        raise BufferError("changed costs or invalid control")
    return q, dict(price=out["price"], calendar=metrics, used=used,
                   free_w7_pages=out["free_w7_pages"], margins=margins,
                   added=tuple(delta.values()), loads=tuple(loads[f] for f in delta),
                   peak=max(loads), stress=max(stressed),
                   stress_total=sum(stressed)-sum(g.sources.route.lead.other))


def _label(info):
    if (type(info) is not os.stat_result or type(info.st_mode) is not int
            or type(info.st_nlink) is not int
            or not stat.S_ISREG(info.st_mode) or info.st_mode & 0o222
            or info.st_nlink != 1 or info.st_size != N):
        raise ValueError("not the sealed file")
    return _identity((info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns))


def _file(package):
    """Exact unbuffered full read from the privately cooked, closed file."""
    _stamp(package)
    if not s._same(package.identity, _label(package.path.lstat())):
        raise ValueError("changed package")
    before = package.identity
    with package.path.open("rb", buffering=0) as stream:
        if _label(os.fstat(stream.fileno())) != before:
            raise ValueError("different source")
        buf = bytearray(N)
        view = memoryview(buf)
        got = 0
        while got < N:
            chunk = stream.readinto(view[got:])
            if type(chunk) is not int or chunk <= 0:
                raise ValueError("partial or changed source")
            got += chunk
        extra = stream.read(1)
        if (type(extra) is not bytes or extra
                or _label(os.fstat(stream.fileno())) != before):
            raise ValueError("partial or changed source")
        data = bytes(buf)
    if _label(package.path.lstat()) != before:
        raise ValueError("replaced source")
    return data


class _Load:
    """Single-use source actor. Any fault spends the attempt, including I/O."""
    def __init__(self, g, q, observed, **charges):
        if not s._same(observed, evidence(g)) or not s._same(q, plan(g, **charges)[0]):
            raise ValueError("changed schedule, reservation or callback")
        self.g, self.q = g, q
        self.screen = g.sources.route.screen
        self.owner = wc._Owner(0, ValueError)
        self.work = wc._Work(observed[2])

    def load(self, package, *, live):
        # Require the WC02 handoff and exclude screen work until the bytes
        # are verified. No additional access to the conversion slab.
        with self.owner.step(0, 1), self.work.owner.step(2, 2):
            if not s._same(live, self.g) or not s._same(package, self.g.package):
                raise ValueError("withdrawn or substituted before I/O")
            data = _file(package)
            self.owner.check()
            self.work.owner.check()
            if sha256(data).digest() != self.screen.control:
                raise ValueError("discard mismatched source")
            self.data = self.bound = data

    def finish(self, work, ring, *, live, events):
        with self.owner.step(1, 2):
            return self._finish(work, ring, live, events)

    def _finish(self, work, ring, live, events):
        if self.bound is not self.data or work is not self.work:
            raise ValueError("no verified source")
        if not s._same(live, self.g) or not s._same(events, self.q.screen):
            raise ValueError("withdrawn reader or stale callbacks")
        screen = self.screen
        window = _cold_window_cached()
        with work.screen(3) as page:
            pin = ui._Pin(0, screen, window, self.data, live=screen)
            page[:ui.CHECKPOINT.size] = pin.state
            if page[:ui.CHECKPOINT.size] != ui._checkpoint(screen, window):
                raise ValueError("wrong first checkpoint")
        self.owner.check()
        work.scrub(4)
        ring.frame = ui.AT
        row = self.q.trace.displays[ui.AT].asset
        book = ui.paid._Receipts(screen, _hud_display_cached(), ui.hud.SIZE)
        with work.screen(5) as page:
            with ring.write(row, 0, ui.hud.SIZE, lead.LIVE+s.UI.ready, row.ready) as dst:
                page[:32] = pin.write(self.data, dst, live=screen)
            self.owner.check()
            work.owner.check()
            with ring.seal(row, row.ready) as sealed:
                if page[:32] != screen.source:
                    raise ValueError("wrong mapping")
                for event in events[:3]:
                    book.append(event, live=screen)
                    # A callback can invalidate either lease. Stop before
                    # accepting the next receipt or replaying the draws.
                    self.owner.check()
                    work.owner.check()
                # Independent offline oracle of all three draws and refill.
                _, expanded, masks, _ = _hud_trial_cached()
                final = ui.hud.replay(sealed, expanded, masks)
        with work.owner.step(5, "retired"):
            self.owner.check()
            book.append(events[3], live=screen)
            self.owner.check()
            work.owner.check()
            if (final != book.published(live=screen) or pin.source is not self.data
                    or ring.mapped != 72844288 or ring.joined != 2432400):
                raise ValueError("changed digest, remap or reader")
        return final.hex()


def _verify_sources_oracle(sources):
    return src.verify(sources, src.plan(sources)[0])


def verify(g, q, observed, package, **charges):
    load = _Load(g, q, observed, **charges)
    work, ring = load.work, lead.ring._Ring()
    # Run the independent unmodified byte oracle concurrently when not nested.
    use_fork = (
        not os.environ.get("SAPPHIRE_WORKER_NESTED")
        and os.name == "posix"
        and hasattr(os, "fork")
        and (os.cpu_count() or 1) >= 2
    )
    if use_fork:
        import threading
        use_fork = threading.active_count() == 1
    expected_proof = None
    if use_fork:
        import pickle
        r_fd, w_fd = os.pipe()
        try:
            pid = os.fork()
        except BaseException:
            os.close(r_fd)
            os.close(w_fd)
            raise
        if pid == 0:
            os.close(r_fd)
            try:
                try:
                    payload = pickle.dumps((True, _verify_sources_oracle(g.sources)),
                                           protocol=pickle.HIGHEST_PROTOCOL)
                except BaseException as exc:
                    payload = pickle.dumps((False, exc), protocol=pickle.HIGHEST_PROTOCOL)
                view = memoryview(payload)
                while view:
                    written = os.write(w_fd, view)
                    view = view[written:]
            except BaseException:
                pass
            finally:
                os.close(w_fd)
                os._exit(0)
        os.close(w_fd)
        parent_exc = None
        chunks = []
        try:
            split = wc._mesh(q, ring, work)
            work.scrub(2)
            load.load(package, live=g)
            final = load.finish(work, ring, live=g, events=q.screen)
            proof = ring.digest.hexdigest(), split
        except BaseException as exc:
            parent_exc = exc
        finally:
            try:
                while True:
                    part = os.read(r_fd, 65536)
                    if not part:
                        break
                    chunks.append(part)
            finally:
                os.close(r_fd)
                os.waitpid(pid, 0)
        if parent_exc is not None:
            raise parent_exc
        raw = b"".join(chunks)
        if not raw:
            raise RuntimeError(f"Source oracle worker {pid} exited without output")
        ok, val = pickle.loads(raw)
        if not ok:
            raise val
        expected_proof = val
    else:
        split = wc._mesh(q, ring, work)
        work.scrub(2)
        load.load(package, live=g)
        final = load.finish(work, ring, live=g, events=q.screen)
        proof = ring.digest.hexdigest(), split
        expected_proof = _verify_sources_oracle(g.sources)
    # Byte oracle of the unmodified W7, mandatory, raw and screen controls.
    # It is not an additional source or permission for this attempt.
    if proof != expected_proof:
        raise ValueError("changed mapped bytes")
    return proof, final


def _cook(directory, image=None):
    """Prepare a real file outside the replay, closing every writable handle."""
    path = Path(directory).absolute()/"screen.bin"
    with path.open("xb") as f:
        f.write(_cooked_image_cached() if image is None else image)
        f.flush()
        os.fsync(f.fileno())
    path.chmod(0o400)
    return Package(path, _label(path.lstat()))


def report():
    with TemporaryDirectory() as folder:
        package = _cook(folder)
        g = permit(package)
        q, out = plan(g)
        proof, final = verify(g, q, evidence(g), package)
    return dict(out, proof=proof, final=final, dates=DATES, held=wc._price(q, N),
                third_bank=tuple(wc._price(q, n, banks=wr.HOT_BANKS+1) for n in (0, N)))


class ColdScreen(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = TemporaryDirectory()
        cls.addClassCleanup(directory.cleanup)
        cls.g = permit(_cook(directory.name))
        cls.observed = evidence(cls.g)
        cls.q, cls.out = plan(cls.g)

    @staticmethod
    def _at_read(g, q, observed):
        """Unit tests start at the observed handoff. verify() replays the mesh."""
        load = _Load(g, q, observed)
        load.work.close_mesh(q.trace.displays[56].asset.remapped)
        load.work.scrub(2)
        return load

    def test_file_to_final_atlas(self):
        out = report()
        self.assertEqual(out["proof"], (
            "65a90b83e6a9a6dec8c6e691b5295b446a8ea9e98138915ffecd5defe60778ab",
            "b7c2ba3a8b504c1afa7024779824ef13b645dd81092a3cf6b3538a1da0a76345"))
        self.assertEqual(out["final"], "1c50547949a03f246c9c374e3eeb4b51a6c92ad05cb9e2e1c8f34fd245b6c74f")
        self.assertEqual(out["calendar"], dict(
            lead=59904782, live=59910496, total=1006933024, first=59904782,
            mapped=72844288, decoded=235876864, prefix=1650, mandatory=1437, writer=1304))
        self.assertEqual((out["peak"], out["stress"], out["stress_total"]),
                         (59910496, 59976032, 1007784992))
        self.assertEqual((out["price"]["controls"], out["price"]["eligible"],
                          out["price"]["fit"], out["price"]["comfortable"]), (288, 72, 72, 0))
        self.assertEqual((out["price"]["peak"], out["price"]["margin"]), (1604380954, 6231782))
        held = out["held"]
        self.assertEqual((held["peak"], held["margin"], held["fit"]), (1605200154, 5412582, 72))
        self.assertEqual([(r["peak"], r["margin"], r["fit"]) for r in out["third_bank"]],
                         [(1611442458, -829722, 68), (1612261658, -1648922, 66)])

    def test_conserved_budget_and_separate_record_tail(self):
        g = self.g
        self.assertEqual((len(g.ledger), len(g.record), self.out["used"]), (256, 256, 64512))
        for f in (0, 58, 59, 60, 61, 71, 72, 74, 104):
            spans = _inventory(g, f)
            pages = tuple((hi-lo)//PAGE for _, lo, hi, _ in spans)
            middle = (257,) if f < 59 else (50, 50, 1, 1, 155)
            self.assertEqual(pages, (20, *middle, 41, 2, 48, 48, 48))
            if f >= 59:
                self.assertEqual(spans[2][-1], int(f < 61))
        _, out = plan(g, competing=1024, cache=(40*PAGE,), retained=(1,), extra=6231782)
        self.assertEqual((out["price"]["margin"], out["free_w7_pages"]), (0, 0))
        self.assertEqual((wr._rounded((N+1,)), N+2*w.LEAF), (51*PAGE, 950272))
        for changes in (dict(competing=1025), dict(banks=3), dict(extra=6231783),
                        dict(pressure=1604380953), dict(cache=(41*PAGE+1,)),
                        dict(cache=(N,)), dict(retained=(40*PAGE, 1, 1))):
            self.assertRaises(BufferError, plan, g, **changes)
        for changes in (dict(competing=True), dict(pressure=wr.GUARD+1)):
            self.assertRaises(ValueError, plan, g, **changes)
        for raw in (g.record[:-1], bytearray(g.record), g.record+b"\0"):
            self.assertRaises(ValueError, plan, g._replace(record=raw))
        for pos in (*range(0, len(g.record), 8), 255):
            bad = g.record[:pos]+bytes([g.record[pos]^1])+g.record[pos+1:]
            self.assertRaises(ValueError, plan, g._replace(record=bad))
        self.assertRaises(ValueError, plan, g._replace(ledger=wc.permit().base.record))
        self.assertRaises(ValueError, plan, g._replace(work=wc.permit().record))
        self.assertRaises(ValueError, wr.plan, wr.permit()._replace(record=g.ledger))
        self.assertRaises(ValueError, wc.plan, wc.permit()._replace(record=g.work))

    def test_five_quiet_dates_only(self):
        q, out = self.q, self.out
        base, _ = _wc_plan_default_cached()
        self.assertEqual(q._replace(trace=base.trace), base)
        self.assertEqual(q.trace._replace(displays=base.trace.displays), base.trace)
        self.assertEqual((sum(out["added"]), out["margins"]),
                         (5996544, (9902, 6119, 1420, 8561, 11003)))
        self.assertEqual(out["loads"], (56337248, 57713504, 58532704, 56894304, 56075104))
        for f, (now, before) in enumerate(zip(q.trace.displays, base.trace.displays)):
            pages = {58: 26, 59: 110, 60: 160, 61: 60, 74: 10}.get(f, 0)
            self.assertEqual(now, before._replace(charged=before.charged+pages*PAGE))
        self.assertEqual(q.trace.groups[-1].source.released, 1599500)
        self.assertLess(min(out["margins"]), cap.setup)
        for f, start, end in DATES:
            polls = list(q.polls)
            polls[f] = polls[f]._replace(submit=end-1)
            self.assertRaises(BufferError, _service, q._replace(polls=tuple(polls)))
            polls[f-1] = polls[f-1]._replace(retired=start)
            polls[f] = q.polls[f]
            self.assertRaises(BufferError, _service, q._replace(polls=tuple(polls)))
        self.assertRaises(ValueError, _Load, self.g, base, self.observed)
        self.assertRaises(ValueError, _Load, self.g, q._replace(screen=q.screen[:-1]), self.observed)

    def test_no_work_after_missing_or_changed_retirements(self):
        g, q = self.g, self.q
        samples, releases, work, events = self.observed
        bad = [samples[:-1], samples[:59]+samples[58:59]+samples[60:]]
        for f in (58, 59, 61, 74, 104):
            changed = (f, g.ledger, _inventory(g, 0 if f >= 59 else 59))
            bad.append((*samples[:f], changed, *samples[f+1:]))
        refused = [(x, releases, work, events) for x in bad]
        for field in ("io", "worker", "last_reader", "cache", "unmapped", "released"):
            wrong = releases[-1]._replace(**{field: 1600000})
            refused.append((samples, (*releases[:-1], wrong), work, events))
        refused.extend(((samples, releases[:-1], work, events),
                        (samples, releases, wc.receipts(), events),
                        (samples, releases, work[:-1], events),
                        (samples, releases, work, events[::-1])))
        for i, event in enumerate(events):
            for pos in (*range(0, 96, 8), 127, 255):
                wrong = event[:pos]+bytes([event[pos]^1])+event[pos+1:]
                refused.append((samples, releases, work, (*events[:i], wrong, *events[i+1:])))
        with patch.object(wc, "_mesh") as mesh, patch.object(sys.modules[__name__], "_file") as read:
            for records in refused:
                self.assertRaises(ValueError, verify, g, q, records, None)
            mesh.assert_not_called()
            read.assert_not_called()

    def test_approval_binds_file_before_presentation(self):
        with TemporaryDirectory() as folder:
            first = _cook(folder)
            g = permit(first)
            q, observed = plan(g)[0], evidence(g)
            first.path.rename(first.path.with_suffix(".old"))
            second = _cook(folder)
            self.assertEqual(first.path, second.path)
            self.assertNotEqual(first.identity, second.identity)
            self.assertEqual(_file(second), _cooked_image_cached())
            self.assertNotEqual(g.record, permit(second).record)
            self.assertRaises(ValueError, plan, g._replace(package=second))
            self.assertRaises(ValueError, _Load, permit(second), q, observed)
            self.assertRaises(ValueError, _Load, g, q, evidence(permit(second)))
            # A freshly self-labelled replacement cannot reach the read.
            load = self._at_read(g, q, observed)
            with patch.object(sys.modules[__name__], "_file") as read:
                self.assertRaises(ValueError, load.load, second, live=g)
                self.assertRaises(ValueError, load.load, first, live=g)
                read.assert_not_called()
            # Replaying the old label with the replaced path also fails.
            load = self._at_read(g, q, observed)
            self.assertRaises(ValueError, load.load, first, live=g)
            self.assertRaises(ValueError, load.finish, None, None, live=g, events=q.screen)

    def test_exact_metadata_before_filesystem_access(self):
        p = self.g.package
        bad = [None, tuple(p), p._replace(path=None), p._replace(path=str(p.path)),
               p._replace(path=Path("screen.bin")), p._replace(path=Path("/bad\0name")),
               p._replace(identity=None), p._replace(identity=list(p.identity)),
               p._replace(identity=p.identity[:-1]), p._replace(identity=(*p.identity, 0))]
        for i, field in enumerate(p.identity):
            for value in (True, float(field), -1, 2**64):
                bad.append(p._replace(identity=(*p.identity[:i], value, *p.identity[i+1:])))
        with patch.object(type(p.path), "lstat") as lookup:
            for wrong in bad:
                self.assertRaises(ValueError, permit, wrong)
                self.assertRaises(ValueError, _file, wrong)
                self.assertRaises(ValueError, plan, self.g._replace(package=wrong))
            lookup.assert_not_called()

    def test_file_identity_size_permissions_and_padding(self):
        source = _cooked_image_cached()
        with TemporaryDirectory() as directory:
            package = _cook(directory, source)
            path = package.path
            self.assertEqual(_file(package), source)
            path.chmod(0o600)
            self.assertRaises(ValueError, _file, package)
            path.write_bytes(source[:-1])
            path.chmod(0o400)
            self.assertRaises(ValueError, _file, package)
            path.rename(path.with_suffix(".old"))
            self.assertEqual(_file(_cook(directory, source)), source)
            self.assertRaises(ValueError, _file, package)
        for pos in (0, ui.hud.SIZE-1, ui.hud.SIZE, N-1):
            with TemporaryDirectory() as folder:
                package = _cook(folder, source[:pos]+bytes([source[pos]^1])+source[pos+1:])
                g = permit(package)
                q = plan(g)[0]
                load = self._at_read(g, q, evidence(g))
                self.assertRaisesRegex(ValueError, "discard mismatched source", load.load, package, live=g)
                self.assertRaises(ValueError, load.load, package, live=g)
                self.assertRaises(ValueError, load.finish, None, None, live=g, events=q.screen)

    def test_spent_source_and_no_replacement_before_writer(self):
        g, q = self.g, self.q
        prior = g._replace(ledger=wc.permit().base.record)
        package = g.package
        load = self._at_read(g, q, self.observed)
        self.assertRaises(ValueError, load.load, package, live=prior)
        self.assertRaises(ValueError, load.load, package, live=g)
        load = self._at_read(g, q, self.observed)
        with patch.object(sys.modules[__name__], "_file", side_effect=OSError):
            self.assertRaises(OSError, load.load, package, live=g)
        self.assertRaises(ValueError, load.load, package, live=g)
        stale = (*q.screen[:-1], q.screen[-1]._replace(current=False))
        for events, live, swap in ((stale, g, False), (q.screen, prior, False), (q.screen, g, True)):
            load = self._at_read(g, q, self.observed)
            load.load(package, live=g)
            if swap:
                load.data = bytes(bytearray(load.data))
            self.assertRaises(ValueError, load.finish, load.work, None, live=live, events=events)
            self.assertRaises(ValueError, load.finish, None, None, live=g, events=q.screen)
            self.assertRaises(ValueError, load.load, package, live=g)

    def test_no_file_read_before_handoff(self):
        g, q = self.g, self.q
        with patch.object(sys.modules[__name__], "_file") as read:
            for closed in (False, True):
                load = _Load(g, q, self.observed)
                if closed:
                    load.work.close_mesh(1899067)
                self.assertRaises(BufferError, load.load, g.package, live=g)
                self.assertRaises(ValueError, load.load, g.package, live=g)
                self.assertRaises(BufferError, load.work.scrub, 2)
            read.assert_not_called()

    def test_duplicate_during_io_cannot_revive_attempt(self):
        g, q = self.g, self.q
        for concurrent in (False, True):
            load = self._at_read(g, q, self.observed)
            refused = []

            def duplicate():
                try:
                    load.load(g.package, live=g)
                except ValueError as exc:
                    refused.append(str(exc))

            def reading(package):
                if concurrent:
                    thread = Thread(target=duplicate)
                    thread.start()
                    thread.join(timeout=2)
                    self.assertFalse(thread.is_alive(), "lock held across external work")
                else:
                    duplicate()
                return _cooked_image_cached()

            with patch.object(sys.modules[__name__], "_file", side_effect=reading) as read:
                self.assertRaisesRegex(ValueError, "invalidated", load.load, g.package, live=g)
                self.assertEqual(refused, ["spent or concurrent operation"])
                self.assertRaises(ValueError, load.finish, load.work, None, live=g, events=q.screen)
                self.assertRaises(ValueError, load.load, g.package, live=g)
                read.assert_called_once_with(g.package)

    def test_reentrant_writer_cannot_seal_or_publish(self):
        g, q = self.g, self.q
        load = self._at_read(g, q, self.observed)
        work, ring = load.work, lead.ring._Ring()
        load.load(g.package, live=g)
        original = ui._Pin.write

        def interrupted(pin, *args, **kwargs):
            self.assertRaises(ValueError, load.finish, work, ring, live=g, events=q.screen)
            return original(pin, *args, **kwargs)

        with patch.object(ui._Pin, "write", interrupted), patch.object(ring, "seal") as seal, \
                patch.object(ui.paid._Receipts, "published") as publish:
            self.assertRaisesRegex(ValueError, "invalidated", load.finish,
                                   work, ring, live=g, events=q.screen)
            self.assertRaises(ValueError, load.finish, work, ring, live=g, events=q.screen)
            seal.assert_not_called()
            publish.assert_not_called()

    def test_duplicate_on_early_reader_stops_further_issue(self):
        g, q = self.g, self.q
        original = ui.paid._Receipts.append
        for stage in range(3):
            for owner, error in (("source", ValueError), ("slab", BufferError)):
                with self.subTest(stage=stage, owner=owner):
                    load = self._at_read(g, q, self.observed)
                    load.load(g.package, live=g)
                    work, ring = load.work, lead.ring._Ring()
                    seen = []

                    def interrupted(book, event, *, live):
                        original(book, event, live=live)
                        seen.append(event)
                        if event.stage == stage:
                            if owner == "source":
                                self.assertRaises(ValueError, load.load, g.package, live=g)
                            else:
                                self.assertRaises(BufferError, work.scrub, 4)

                    with patch.object(ui.paid._Receipts, "append", interrupted), \
                            patch.object(ui.hud, "replay") as draw, \
                            patch.object(ui.paid._Receipts, "published") as publish:
                        self.assertRaisesRegex(error, "invalidated", load.finish,
                                               work, ring, live=g, events=q.screen)
                        self.assertEqual(tuple(seen), q.screen[:stage+1])
                        draw.assert_not_called()
                        publish.assert_not_called()
                        self.assertRaises(ValueError, load.finish, work, ring, live=g, events=q.screen)
                        self.assertRaises(BufferError, work.scrub, 4)

    def test_duplicate_on_last_reader_prevents_publication(self):
        g, q = self.g, self.q
        load = self._at_read(g, q, self.observed)
        load.load(g.package, live=g)
        ring = lead.ring._Ring()
        ring.mapped = sum(d.asset.mapping for d in q.trace.displays[:57])
        ring.joined = q.trace.displays[56].asset.remapped
        original = ui.paid._Receipts.append

        def interrupted(book, event, *, live):
            original(book, event, live=live)
            if event == q.screen[-1]:
                self.assertRaises(ValueError, load.load, g.package, live=g)

        with patch.object(ui.paid._Receipts, "append", interrupted), \
                patch.object(ui.paid._Receipts, "published") as publish:
            self.assertRaisesRegex(ValueError, "invalidated", load.finish,
                                   load.work, ring, live=g, events=q.screen)
            self.assertEqual((ring.mapped, ring.joined), (72844288, 2432400))
            self.assertRaises(ValueError, load.finish, load.work, ring, live=g, events=q.screen)
            publish.assert_not_called()

    def test_short_unbuffered_reads_reassemble_and_reject_truncation_or_growth(self):
        """RT-07: unbuffered FileIO short reads loop to N and reject EOF or extra bytes."""
        source = _cooked_image_cached()
        package = self.g.package
        real_open = Path.open

        class ShortReadWrapper:
            def __init__(self, inner, max_chunk, extra_byte=b"", truncate_at=None):
                self._inner = inner
                self._max_chunk = max_chunk
                self._extra = extra_byte
                self._truncate_at = truncate_at
                self._pos = 0
                self.reads = 0

            def __enter__(self):
                self._inner.__enter__()
                return self

            def __exit__(self, *args):
                return self._inner.__exit__(*args)

            def fileno(self):
                return self._inner.fileno()

            def readinto(self, view):
                self.reads += 1
                limit = min(len(view), self._max_chunk)
                if self._truncate_at is not None:
                    limit = min(limit, max(0, self._truncate_at - self._pos))
                if limit <= 0:
                    return 0
                got = self._inner.readinto(view[:limit])
                self._pos += got
                return got

            def read(self, n=-1):
                if self._extra:
                    out, self._extra = self._extra[:n], self._extra[n:]
                    return out
                return self._inner.read(n)

        # 65,536 B short reads reassemble exact 819,200 B payload across 13 syscalls.
        wrappers = []

        def open_chunked(path_self, *args, **kwargs):
            w_obj = ShortReadWrapper(real_open(path_self, *args, **kwargs), 65536)
            wrappers.append(w_obj)
            return w_obj

        with patch.object(type(package.path), "open", open_chunked):
            self.assertEqual(_file(package), source)
        self.assertGreaterEqual(wrappers[-1].reads, 13)

        # Truncated short-read stream returning 0 early must be rejected.
        with patch.object(type(package.path), "open",
                          lambda p, *a, **kw: ShortReadWrapper(real_open(p, *a, **kw), 65536, truncate_at=N - 1)):
            self.assertRaisesRegex(ValueError, "partial or changed source", _file, package)

        # Stream reporting a trailing byte beyond N must be rejected.
        with patch.object(type(package.path), "open",
                          lambda p, *a, **kw: ShortReadWrapper(real_open(p, *a, **kw), 65536, extra_byte=b"\x00")):
            self.assertRaisesRegex(ValueError, "partial or changed source", _file, package)


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        print(json.dumps(report(), indent=2, sort_keys=True))
    else:
        unittest.main()
