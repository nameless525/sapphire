"""D19 empty receipts. Run directly for tests or with --replay CLEAN_M6 [--measure].

One extra tag byte per control. The parent receipt already owns its run, epoch,
tick, first sequence, joined occurrence count, intervals, closing digest and
lease generation. Keep those fields for both profiles. The canonical checksum
below is a test oracle. It does not add a second runtime hash or replace the
parent's confirmation, authentication or reader protocol.
"""
from collections import Counter
from dataclasses import dataclass, replace
from hashlib import sha256
from pathlib import Path
from struct import pack
import sys
import unittest

if __package__:
    from . import test_m7_cues_dense as dense
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_cues_dense as dense

cue = dense.cue
EMPTY, PAGES = b"\x01", b"\x02"  # zero is an uninitialized slot
BASE = (11, 5)


def check(valid):
    if not valid:
        raise ValueError("invalid cue receipt")


@dataclass(frozen=True)
class Control:
    key: tuple
    start: int
    end: int
    closing: int
    count: int

    def validate(self):
        cue._span(self.key, 0)
        check(type(self.count) is int and 0 <= self.count <= 2 * cue.LIMIT and
              self.key[3] + self.count <= 2**32 and all(type(n) is int and 0 <= n < 2**64
              for n in (self.start, self.end, self.closing)) and self.start <= self.end)

    def digest(self, events):
        # Canonical fields omit private layout choices, padding and stale tails.
        head = pack("<QQQIQQQH", *self.key, self.start, self.end, self.closing, self.count)
        state = sha256(head)
        for i in range(0, len(events), cue.LIMIT):
            state.update(cue._flat(events[i:i + cue.LIMIT], self.key)[cue.HEADER.size:])
        return state.digest()


@dataclass(frozen=True, eq=False)
class Proof:
    # Identity stands for a new sealed execution. The hash tests logical
    # equality but never by itself authorizes release.
    logical: bytes
    tag: bytes


@dataclass(frozen=True, eq=False)
class Receipt:
    control: Control
    proof: Proof  # no references back into a freed slot
    tag: bytes
    pages: tuple

    def read(self, sparse):
        c = self.control
        c.validate()
        check(type(sparse) is bool)
        expected = (PAGES if c.count else EMPTY) if sparse else b""
        check(type(self.tag) is bytes and self.tag == self.proof.tag == expected and type(self.pages) is tuple)
        n = (c.count + cue.LIMIT - 1) // cue.LIMIT
        check(len(self.pages) == (n if sparse else max(1, n)))
        events = []
        for data in self.pages:
            check(type(data) is bytes)
            key = (*c.key[:3], c.key[3] + len(events))
            events.extend(cue._read(data, key, min(cue.LIMIT, c.count - len(events))))
        check(len(events) == c.count and c.digest(events) == self.proof.logical)
        return events


def seal(c, events, sparse, *, joined=True, dropped=0):
    """Model two prepaid pages. No writer may still append after this point."""
    c.validate()
    check(joined is True and type(dropped) is int and dropped == 0 and
          type(events) in (list, tuple) and len(events) == c.count and type(sparse) is bool)
    tag = (PAGES if c.count else EMPTY) if sparse else b""
    pages, active = [], len(tag)
    for i in range(0, c.count if sparse else max(1, c.count), cue.LIMIT):
        key = (*c.key[:3], c.key[3] + i)
        slab, used = cue._encode(events[i:i + cue.LIMIT], key)
        pages.append(bytes(slab))
        active += used
    return Receipt(c, Proof(c.digest(events), tag), tag, tuple(pages)), active


class Stream:
    """One cue destination. Other readers can keep a slot alive beyond its ACK."""
    def __init__(self, base=BASE, start=0, slots=4):
        check(type(base) is tuple and len(base) == 2 and type(start) is int and 0 <= start < 2**64)
        cue._span((*base, 1, 0), 0)
        check(type(slots) is int and slots in (4, 8))
        self.base, self.end, self.slots = base, start, slots
        self.cursor = 0
        self.pending, self.pins = {}, {}

    def stage(self, c, events):
        c.validate()
        tick = c.key[2]
        check(c.key[:2] == self.base and self.cursor < tick <= self.cursor + len(self.pending) + 1)
        opening = self.end if tick == self.cursor + 1 else self.pending[tick - 1].control.end
        check(c.start == opening)
        # Replacing a prediction invalidates its *whole* suffix, even on a byte tie.
        keep = {t: r for t, r in self.pending.items() if t < tick}
        if len(set(keep.values()) | set(self.pins.values())) >= self.slots:
            raise BufferError("reader still owns the last slot")
        receipt, _ = seal(c, events, True)
        keep[tick] = receipt
        self.pending = keep
        return receipt.proof

    def pin(self, tick):
        check(type(tick) is int and tick in self.pending)
        lease = object()
        self.pins[lease] = self.pending[tick]
        return lease

    def retire(self, lease):
        check(lease in self.pins)
        del self.pins[lease]

    def release(self, confirmed, proofs, credit=0, *, silent=False):
        check(all(type(v) is int and 0 <= v < 2**64 for v in (confirmed, credit)))
        check(type(silent) is bool and type(proofs) is dict and all(
              type(k) is int and 0 < k < 2**64 for k in proofs))
        accepted = []
        if silent:
            return accepted
        end = self.end
        for t in range(self.cursor + 1, min(self.cursor + 4, confirmed) + 1):
            r = self.pending.get(t)
            if r is None or proofs.get(t) is not r.proof or r.control.count > credit:
                break
            c = r.control
            check(c.key[:3] == (*self.base, t) and c.start == end)
            events = r.read(True)  # check all pages before delivering this control
            accepted.append((c, events))
            credit -= c.count
            end = c.end
        for c, _ in accepted:
            self.end, self.cursor = c.end, c.key[2]
            del self.pending[self.cursor]
        return accepted


def control(tick, n=0, first=0):
    return Control((*BASE, tick, first), tick-1, tick, 100+tick, n)


class EmptyReceipts(unittest.TestCase):
    def test_break_even_tag_is_paid_on_every_control(self):
        one = dense.fixture(1)[1]
        for empty, difference in ((0, 32), (1, 0), (2, -32), (32, -992)):
            delta = 0
            for tick in range(1, 33):
                events = [] if tick <= empty else one
                c = control(tick, len(events))
                delta += seal(c, events, True)[1] - seal(c, events, False)[1]
            self.assertEqual(delta, difference)

    def test_same_duration_hash_and_occurrences_at_both_page_edges(self):
        rows, full = dense.fixture()
        for n in (0, 1, 191, 192, 193, 384):
            events = (full*2)[:n]
            c = control(1, n, 2**32 - max(1, n))
            normal, before = seal(c, events, False)
            sparse, after = seal(c, events, True)
            self.assertEqual((normal.proof.logical, normal.read(False)), (sparse.proof.logical, events))
            self.assertEqual(sparse.read(True), events)
            self.assertEqual(after - before, 1 if n else -31)
            self.assertEqual(sparse.pages, normal.pages if n else ())
            self.assertRaises(ValueError, sparse.read, False)
            self.assertRaises(ValueError, normal.read, True)
            self.assertEqual(len(dense.route(events, c.key, dense.choices(rows)[0])[0]), n)
        self.assertRaises(ValueError, seal, control(1, 385), full*2+full[:1], True)
        self.assertRaises(ValueError, seal, control(1, 2, 2**32-1), full[:2], True)

    def test_unsealed_dropped_truncated_or_changed_is_never_empty(self):
        c = control(1)
        self.assertRaises(ValueError, seal, c, [], True, joined=False)
        self.assertRaises(ValueError, seal, c, [], True, dropped=1)
        self.assertRaises(ValueError, seal, control(1, 1), [], True)
        empty, _ = seal(c, [], True)
        page, _ = seal(c, [], False)
        for tag in (b"", b"\x00", PAGES, b"\x01\x00", bytearray(EMPTY)):
            self.assertRaises(ValueError, replace(empty, tag=tag).read, True)
        self.assertRaises(ValueError, replace(empty, pages=page.pages).read, True)
        for bad in (replace(c, count=True), replace(c, end=1.0), replace(c, start=2),
                    replace(c, closing=0), replace(c, end=0), replace(c, count=1),
                    *(replace(c, key=c.key[:i]+(99,)+c.key[i+1:]) for i in range(4))):
            self.assertRaises(ValueError, replace(empty, control=bad).read, True)
        full = dense.fixture()[1]
        two, _ = seal(control(1, 193), full+full[:1], True)
        for corrupt in (replace(two, tag=EMPTY, pages=()), replace(two, pages=two.pages[:1]),
                        replace(two, pages=two.pages[::-1]), replace(two, pages=(two.pages[0], page.pages[0]))):
            self.assertRaises(ValueError, corrupt.read, True)

    def test_empty_counts_toward_four_and_waits_for_prefix(self):
        s = Stream(slots=8)
        proofs = {t: s.stage(control(t), []) for t in range(1, 9)}
        self.assertRaises(ValueError, s.release, 1, {True: proofs[1]})
        self.assertRaises(ValueError, s.pin, 1.)
        self.assertRaises(ValueError, s.release, True, proofs)
        self.assertFalse(s.release(8, proofs, silent=True))
        self.assertFalse(s.release(0, proofs))
        self.assertEqual(len(s.release(8, {**proofs, 3: None})), 2)
        self.assertEqual(len(s.release(8, proofs)), 4)
        self.assertEqual((s.cursor, s.end), (6, 6))
        self.assertEqual(len(s.release(8, proofs)), 2)
        self.assertFalse(s.release(8, proofs))

    def test_stale_fields_and_bad_final_page_cannot_commit_a_prefix(self):
        s = Stream()
        events = dense.fixture()[1]
        c = control(2, 193)
        proofs = {1: s.stage(control(1), []), 2: s.stage(c, events+events[:1])}
        r = s.pending[2]
        foreign, _ = seal(c, events+events[1:2], True)
        # The tail is individually valid, with the same key and same length.
        s.pending[2] = replace(r, pages=(r.pages[0], foreign.pages[1]))
        self.assertRaises(ValueError, s.release, 2, proofs, 193)
        self.assertEqual((s.cursor, s.end, len(s.pending)), (0, 0, 2))
        s.pending[2] = r
        self.assertEqual(len(s.release(2, proofs, 192)), 1)
        self.assertEqual(s.release(2, proofs, 193), [(c, events+events[:1])])

    def test_equal_key_correction_replaces_entire_suffix_and_preserves_clock(self):
        s = Stream()
        events = dense.fixture()[1][:1]
        still = replace(control(1), end=0)
        future = replace(control(2), start=0)
        p, q = s.stage(still, []), s.stage(future, [])
        p2, q2 = s.stage(still, []), s.stage(future, [])
        self.assertFalse(s.release(2, {1: p, 2: q}))
        self.assertEqual(s.release(2, {1: p2, 2: q}), [(still, [])])
        self.assertRaises(ValueError, s.stage, control(2), [])
        changed = replace(future, count=1)
        p3 = s.stage(changed, events)
        self.assertFalse(s.release(2, {2: q2}, 1))
        self.assertFalse(s.release(2, {2: p3}, 0))
        p4 = s.stage(future, [])
        self.assertFalse(s.release(2, {2: p3}, 1))
        self.assertEqual(s.release(2, {2: p4}), [(future, [])])
        self.assertRaises(ValueError, s.stage, future, [])

    def test_blocked_occurrence_and_held_readers_prevent_reuse(self):
        s = Stream()
        first = dense.fixture()[1][:1]
        proofs = {1: s.stage(control(1, 1), first), 2: s.stage(control(2), [])}
        self.assertFalse(s.release(2, proofs))
        a, b = s.pin(2), s.pin(2)
        self.assertEqual(s.release(2, proofs, 1), [(control(1, 1), first), (control(2), [])])
        for t in range(3, 6):
            s.stage(control(t), [])
        old = s.pin(5)
        s.retire(a)
        self.assertRaises(ValueError, s.retire, a)
        self.assertRaises(BufferError, s.stage, control(5), [])
        self.assertRaises(BufferError, s.stage, control(6), [])
        s.retire(b)
        new = s.stage(control(5), [])
        self.assertRaises(BufferError, s.stage, control(6), [])
        s.retire(old)
        s.stage(control(6), [])
        self.assertIs(s.pending[5].proof, new)


def capture(root, *, axes=False):
    """Build the pinned, local M6 observer outside the checkout. No downloads."""
    import subprocess
    from tempfile import TemporaryDirectory

    def run(*cmd):
        return subprocess.check_output(cmd, cwd=root, text=True)

    pin = "185b06b484655979c4fe93ca5cab5c281037c3d1"
    check(run("git", "--no-replace-objects", "rev-parse", "HEAD").strip() == pin)
    check(not run("git", "--no-optional-locks", "status", "--porcelain"))
    with TemporaryDirectory(prefix="m7-cue-") as scratch:
        crates = ("sapphire_replay", "sapphire_gameplay", "sapphire_core", "sapphire_ecs")
        run("cargo", "+1.99.0", "build", "--frozen", "--target-dir", scratch, "--lib",
            *(arg for name in crates for arg in ("-p", name)))
        d = Path(scratch) / "debug"
        driver = Path(__file__).resolve().parent / "experiments" / "cue_capture.rs"
        run("rustc", "+1.99.0", "--edition", "2024", "-L", f"dependency={d}/deps",
            *(arg for name in crates for arg in ("--extern", f"{name}={d}/lib{name}.rlib")),
            str(driver), "-o", str(d / "capture"))
        return iter(run(str(d / "capture"), *(["--axes"] if axes else [])).splitlines())


def time_batch(batch, lookups, totals):
    # Bound retained slabs. Each sample visits this chunk once. Rotate order.
    from time import process_time_ns
    def whole(pair, i):
        r = pair[i]
        return dense.route(r.read(bool(i)), r.control.key, lookups[1])

    def payload(r, j):
        c = r.control
        return dense.route(cue._read(r.pages[0], c.key, c.count), c.key, lookups[j])

    nonempty = [old for old, _ in batch if old.control.count]
    for fn, data, offset, width in ((whole, batch, 0, 2), (payload, nonempty, 2, len(lookups))):
        if not data:
            continue
        for trial in range(-1, len(totals)):
            for col in range(width):
                i = (trial + col) % width
                start = process_time_ns()
                for item in data:
                    fn(item, i)
                if trial >= 0:
                    totals[trial][i+offset] += process_time_ns() - start


def replay(lines, measure=False, *, directory=False):
    """Project one simulation step per control. No downstream dispatch or timing inference."""
    # Historical simulation capture. CueMarks' supplemental presentation
    # occurrences are outside sim.cues(), even when the table names them.
    rows, names, batch = dense.ROWS_185B06B4, set(), []
    weights = {"-": None, "Light": 0, "Medium": 1, "Heavy": 2}
    for selector in rows:
        kind, name, weight = next(lines).split()
        check(kind == "row" and weight in weights and (int(name), weights[weight], None) == selector)
    lookups = dense.choices(rows)
    counts = Counter(index_bytes=len(cue.Routes(object(), rows).data))
    if directory:
        if __package__:
            from .test_m7_cue_directory import Directory
        else:
            from test_m7_cue_directory import Directory
        generation, reads = object(), [0]
        index = Directory(generation, rows, 1600)
        counts["directory_bytes"] = index.size
        lookups += (lambda n, w, s: index.find(generation, n, w, s),)
    totals = [[0]*(len(lookups)+2) for _ in range(9)]
    for run in range(1, 53):
        kind, name, ticks = next(lines).split()
        check(kind == "run" and name not in names)
        names.add(name)
        end = 0
        for t in range(1, int(ticks)+1):
            tick, opening, closing, digest, n = map(int, next(lines).split())
            check(t == tick and opening == end and 0 <= n <= cue.LIMIT)
            end = closing
            c = Control((run, 1, t, 0), opening, closing, digest, n)
            events = []
            for _ in range(n):
                actor, name_id, local, move, *hit = map(int, next(lines).split())
                payload = (hit[0], cue.HIT.pack(*hit[1:])) if hit else None
                events.append((actor, name_id, local, move, payload))
            full, before = seal(c, events, False)
            guarded, after = seal(c, events, True)
            check(full.read(False) == guarded.read(True) == events)
            check(full.proof.logical == guarded.proof.logical)
            check(after - before == (1 if n else -31))
            _, clocks, hits, _ = cue.HEADER.unpack_from(full.pages[0])[-4:]
            counts.update(ticks=1, empty=int(not n), events=n, clocks=clocks, hits=hits,
                          flat=len(cue._flat(events, c.key)), split=before, guarded=after)
            counts["peak"] = max(n, counts["peak"])
            if n:
                a, b, d = (dense.route(events, c.key, fn) for fn in lookups[:3])
                check(a[0] == b[0] == d[0])
                if directory:
                    routed, cost = dense.route(events, c.key,
                                               lambda n, w, s: index.find(generation, n, w, s, reads))
                    check(routed == a[0])
                    counts["directory"] += cost
                    counts["slot_reads"] = reads[0]
                counts.update(direct=a[1], scan=b[1], index=d[1],
                              misses=sum(r is None for _, r, _ in a[0]))
            if measure:
                batch.append((full, guarded))
                if len(batch) == 256:
                    time_batch(batch, lookups, totals)
                    batch.clear()
    check(next(lines, None) is None and counts["ticks"] == 90558)
    print("recordings", len(names), dict(counts))
    if measure:
        from statistics import median
        time_batch(batch, lookups, totals)
        print("Median ms per corpus, 9 rotating CPU samples over 256-control chunks")
        print("All controls with test checksum and scan (split, guarded), then nonempty")
        print("decode and route only (direct, scan, warm index" + (", directory)" if directory else ")"))
        print([round(median(series)/1e6, 2) for series in zip(*totals)])
    return counts


def main():
    from argparse import ArgumentParser
    parser = ArgumentParser()
    parser.add_argument("--replay", required=True, type=Path,
                        help="clean pinned M6 checkout with cached crates and Rust 1.99.0")
    parser.add_argument("--measure", action="store_true")
    parser.add_argument("--directory", action="store_true", help="also check the D19 bounded directory")
    args = parser.parse_args()
    replay(capture(args.replay), args.measure, directory=args.directory)


if __name__ == "__main__":
    if "--replay" in sys.argv:
        main()
    else:
        unittest.main()
