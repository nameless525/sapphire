"""Optional D25 MC placement trial for one fully verified DEN1 clock.

Authenticate the private layout and hot grant externally at startup. The
same bytes can be valid under two different hot phases with different rows.
Keep D27's canonical images, wakes, logical overflow checks and scalar
result. Only the four-page, no-fold cut
is priced here. Other edits, readers, repacks and migration need independent
qualification before admitting this profile.

The immutable opening, private draft, original owner sources, grant checks,
reader fences, D40 companion credits and PR2 capture are prerequisites. Python
images, tuples and restore oracles are offline comparisons. Count the extra
gather, guard and independent full save shadows. No timing or service credit.
"""
from pathlib import Path
from random import Random
from struct import pack, pack_into, unpack_from
import sys
import unittest

if __package__:
    from . import test_m7_den_install as d, test_m7_life_ecosystems as life
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_den_install as d
    import test_m7_life_ecosystems as life


market, undo = d.market, d.undo
GATHER = 112 + 240 * 4
HEADERS = 4 * market.PAYLOAD


def _offset(hot):
    if type(hot) is not int or hot % 64 or not d.r.START[3] <= hot <= d.HOT:
        raise ValueError("invalid hot grant")
    # Put the 64 B of targets first only if the 112 B block would straddle.
    return 64 if hot % 512 == 448 else 0


def _rows(image, lease):
    if (type(image) is not bytes or len(image) != 6272 or image[32:36] != b"DEN1"
            or type(lease) is not market.Lease or lease.slots != (0, 1, 2, 3)):
        raise ValueError("four-page DEN1 grant required")
    rows, _ = market.restore(image, lease)
    return rows


def _segments(image, shift):
    """Stream a validated image to the physical layout, hot followed by tail."""
    src = memoryview(image)
    yield shift, src[32:80]
    yield 176, src[:32]
    yield 336, src[336:1024]
    # The first three payloads share the 240 cold values. The fourth keeps
    # the exception suffix. Each slot retains its own 32 B lease header.
    yield 1024+3840, src[4992:]
    for page in range(4):
        at = 1024 + page*market.PAGE_STRIDE
        yield 1024+HEADERS+32*page, src[at:at+32]
    count = market.CONTROL.unpack_from(src, 32)[4]
    common_last, = market.LAST_DUE.unpack_from(src, 72)
    i = 0
    for district in range(256):
        last = common_last
        if i < count and src[market._rule_at(i)] == district:
            last = market.RULE.unpack_from(src, market._rule_at(i))[-1]
            i += 1
        if district < 16:
            price = shift + 48 + 4*district
            target = (0 if shift else 112) + 4*district
            residual = 208 + 8*district
        else:
            row = district - 16
            price = 1024 + 384 + 4*row
            target = 1024 + 4*row + (960 if row >= 96 else 0)
            residual = 1024 + 1920 + 8*row
        at = market._value_at(district)
        generation, = unpack_from("<Q", src, at+8)
        yield price, src[at:at+4]
        yield target, src[at+4:at+8]
        yield residual, pack("<Q", (generation-last) & market.LAST)


def encode(image, lease, hot):
    """Map the canonical grant to the startup layout. No resident index."""
    shift = _offset(hot)
    _rows(image, lease)
    private = bytearray(6272)
    for at, value in _segments(image, shift):
        private[at:at+len(value)] = value
    return bytes(private[:1024]), bytes(private[1024:])


def _matches(live, old, hot):
    """Check the entire pinned opening without staging a third market image."""
    src = memoryview(live)
    if len(src) != d.r.ARENA or src[d.META:d.META+8] != pack("<Q", 15):
        return False
    for at, value in _segments(old, _offset(hot)):
        dest = hot+at if at < 1024 else d.TAIL+at-1024
        if src[dest:dest+len(value)] != value:
            return False
    return True


def decode(head, tail, lease, hot):
    """Reconstruct the logical bytes and apply the original canonical verifier."""
    shift = _offset(hot)
    if type(head) is not bytes or len(head) != 1024 or type(tail) is not bytes or len(tail) != 5248:
        raise ValueError("invalid private extent")
    block = head[shift:shift+112]
    count = market.CONTROL.unpack_from(block)[4]
    if not 44 <= count <= 123:
        raise ValueError("invalid exception count")
    common_last = market.RULE.unpack_from(block, 32)[-1]
    prices = block[48:] + tail[384:1344]
    targets = (head[:64] if shift else head[112:176]) + tail[:384] + tail[1344:1920]
    residuals = head[208:336] + tail[1920:3840]
    rules = head[336:] + tail[3840:HEADERS]
    values = bytearray(4096)
    i = 0
    for district in range(256):
        last = common_last
        if i < count and rules[16*i] == district:
            last = market.RULE.unpack_from(rules, 16*i)[-1]
            i += 1
        residual, = unpack_from("<Q", residuals, 8*district)
        generation = (residual + last) & market.LAST
        at = district * 4
        values[4*at:4*at+16] = prices[at:at+4] + targets[at:at+4] + pack("<Q", generation)
    if i != count:
        raise ValueError("unordered exceptions")
    payloads = values[256:] + rules[688:]
    image = head[176:208] + block[:48] + values[:256] + rules[:688]
    for page in range(4):
        at = HEADERS + 32*page
        image += tail[at:at+32] + payloads[1280*page:1280*(page+1)]
    _rows(image, lease)
    return image


def prepare(old, draft, hot, *, scratch=GATHER):
    """Verify a completed D27 result again before gathering its changed columns.

    Both leases are fixed by this fixture. The caller verifies all wakes and
    their order. An equal extent alone cannot exclude a fold or stale draft.
    """
    _offset(hot)
    if type(scratch) is not int or scratch < GATHER:
        raise BufferError("missing gather")
    opening, closing = _rows(old, d.OLD), _rows(draft, d.NEW)
    if old[:32] != draft[:32] or old[336:1024] != draft[336:1024] or old[4992:] != draft[4992:]:
        raise ValueError("mask or exception change requires repack")
    common = market.RULE.unpack_from(old, 64)[1:]
    weight = market.WEIGHT[common[3]]
    if common[-1] == market.LAST:
        raise ValueError("common clock overflow")
    for row, result in zip(opening, closing):
        expected = row
        if row.rule() == common:
            if row.generation == market.LAST:
                raise ValueError("generation overflow")
            price = ((market.Q-weight)*row.price + weight*row.target) // market.Q
            expected = row._replace(price=price, generation=row.generation+1, last=row.last+1)
        if result != expected:
            raise ValueError("incomplete or different clock")
    # Only private residual arithmetic wraps. The scalar checks above prove
    # unchanged targets and residuals for common and exceptional rows alike.
    return draft[32:80] + b"".join(pack("<i", r.price) for r in closing)


def stores(hot, census=True, extra=3):
    """Physical owner intervals in issue order. Split at each grant boundary."""
    offset = hot + _offset(hot)
    if (type(census) is not bool or type(extra) is not int
            or not 0 <= extra <= (d.r.BASE+d.r.SIZES[4]-d.r.END)//512):
        raise ValueError("invalid companion grants")
    ranges = [(d.COHORT-128, d.COHORT)] if census else []
    ranges.extend(d.OTHER[:4])
    if extra:
        ranges.append((d.r.END, d.r.END+512*extra))
    ranges.extend(((d.TAIL+384, d.TAIL+1280), (d.TAIL+1280, d.TAIL+1344)))
    for page in range(4):
        at = d.TAIL + HEADERS + page*32
        ranges.append((at, at+32))
    ranges.extend((d.OTHER[-1], (offset, offset+112)))
    return tuple(ranges)


class _Writer(undo.PlannedWriter):
    """Private writer for the fixed census + three-stripe fixture only.

    Regenerate the exact owner intervals from the frozen manifest. The merged
    guard cannot itself authorize a write across two neighboring owners.
    """
    def __init__(self, live, ring, old, draft, hot, *, scratch=GATHER, guard=40,
                 held=0, free=undo.RESERVE):
        plan = stores(hot)
        d._preflight(plan, held=held, free=free, guard=guard)
        self.stage = prepare(old, draft, hot, scratch=scratch)
        if not _matches(live, old, hot):
            raise ValueError("stale opening")
        super().__init__(live, ring, len(ring)-13, free, plan, guard_budget=guard)
        self.pending = iter(plan)
        self.hot, self.draft = hot, draft

    def _reserve(self, start, stop):
        if next(self.pending, None) != (start, stop):
            self.undo()
            raise BufferError("out of order or cross-grant store")
        super()._reserve(start, stop)

    def store(self, start, data):
        """Only install may select sources, even for an exact destination."""
        if self.phase != "open":
            raise RuntimeError("closed writer")
        self.undo()
        raise BufferError("raw store denied")

    def seal(self, fail_after=None):
        if self.phase == "open":
            if next(self.pending, None) is not None:
                self.undo()
                raise BufferError("incomplete plan")
            if not _matches(self.image, self.draft, self.hot):
                self.undo()
                raise ValueError("different market installation")
        return super().seal(fail_after)

    def install(self, companions):
        """Other owners supply only their own independently verified sources."""
        if self.phase != "open":
            raise RuntimeError("closed writer")
        if (type(companions) is not bytes or len(companions) != d.r.ARENA
                or companions[d.META:d.META+8] != pack("<Q", 15)):
            self.undo()
            raise ValueError("missing or incompatible companion sources")
        for lo, hi in stores(self.hot):
            if lo == self.hot + _offset(self.hot):
                src = memoryview(self.stage)[:112]
            elif d.TAIL <= lo < d.TAIL + HEADERS:
                at = 112 + lo - (d.TAIL+384)
                src = memoryview(self.stage)[at:at+hi-lo]
            elif d.TAIL + HEADERS <= lo < d.META:
                page = (lo-d.TAIL-HEADERS)//32
                at = 1024 + page*market.PAGE_STRIDE
                src = memoryview(self.draft)[at:at+32]
            else:
                src = memoryview(companions)[lo:hi]
            super().store(lo, src)


def _images(old, draft, hot):
    """Independent whole-arena controls including every original nonmarket owner."""
    before, target = map(bytearray, d._images(old, draft, hot))
    for live, image, lease in ((before, old, d.OLD), (target, draft, d.NEW)):
        live[hot:hot+1024], live[d.TAIL:d.META] = encode(image, lease, hot)
    target[d.r.END:d.r.END+1536] = b"X"*1536
    target[life.START:d.COHORT] = life.freeze(life.CUT, life.opening())
    return bytes(before), bytes(target)


def _clock(rows, mask):
    """The test rows mark exactly the exceptional districts with flags=1."""
    old = market.pack(rows, mask, d.OLD)
    wakes = tuple((r.key(), r.generation, r.last+1) for r in rows if not r.flags)
    return old, market.clock_slice(old, d.OLD, d.NEW, wakes, 256)


def _changed(before, after):
    """Market alone, aligned hot grant. Count actual changes, including leases."""
    return {(base+i)//512 for base, a, b in zip((d.HOT, d.TAIL), before, after)
            for i, (x, y) in enumerate(zip(a, b)) if x != y}


class DenResidual(unittest.TestCase):
    def test_all_four_page_counts_and_phases(self):
        rng = Random(25025)
        last = market.LAST - 1
        for n in range(44, 124):
            exceptions = set(rng.sample(range(256), n))
            rows = tuple(market.Row(i, flags=int(i in exceptions), policy=1,
                                    last=rng.randrange(1 << 64) if i in exceptions else last,
                                    generation=1 if i % 2 else last,
                                    price=rng.randrange(-(1 << 31), 1 << 31),
                                    target=rng.randrange(-(1 << 31), 1 << 31)) for i in range(256))
            old, draft = _clock(rows, rng.randrange(1 << 256))
            self.assertEqual(market.LAST_DUE.unpack_from(draft, 72), (market.LAST,))
            for phase in range(0, 512, 64):
                hot = d.HOT-512+phase
                a, b = encode(old, d.OLD, hot)
                x, y = encode(draft, d.NEW, hot)
                self.assertEqual(decode(a, b, d.OLD, hot), old)
                self.assertEqual(decode(x, y, d.NEW, hot), draft)
                shift = 64 if phase == 448 else 0
                stage = prepare(old, draft, hot)
                self.assertEqual(len(stage), 1072)
                self.assertEqual(a[:shift] + stage[:112] + a[shift+112:], x)
                self.assertEqual(b[:384] + stage[112:] + b[1344:HEADERS], y[:HEADERS])
                plan = stores(hot)
                self.assertEqual(len(plan), 14)
                self.assertEqual(d._quote(plan), (6992, 15, 7242, 40))

    def test_steady_prices_extreme_residuals_and_malformed_private_input(self):
        hot = d.HOT-64
        rows = tuple(market.Row(i, flags=int(i < 44), generation=1, last=i if i < 44 else 10,
                                price=-123, target=-123) for i in range(256))
        old, draft = _clock(rows, 0)
        a, b = encode(old, d.OLD, hot)
        x, y = encode(draft, d.NEW, hot)
        self.assertEqual(unpack_from("<QQ", a, 216), (0, market.LAST))
        self.assertEqual(prepare(old, draft, hot)[48:], pack("<i", -123)*256)
        self.assertEqual((a[208:], b[:HEADERS]), (x[208:], y[:HEADERS]))
        restored, _ = market.restore(decode(x, y, d.NEW, hot), d.NEW)
        for i, row in enumerate(rows):
            expected = row if i < 44 else row._replace(last=11, generation=2)
            self.assertEqual(restored[i], expected)
        fresh = market.Lease(generation=99)
        rebound = market.pack(restored, 0, fresh)
        self.assertEqual(decode(*encode(rebound, fresh, hot), fresh, hot), rebound)
        self.assertRaises(ValueError, decode, a, b, fresh, hot)
        self.assertRaises(ValueError, decode, a, b, d.OLD, d.HOT)
        self.assertRaises(ValueError, decode, a, b[:-1], d.OLD, hot)
        self.assertRaises(ValueError, decode, a[:208]+bytes(8)+a[216:], b, d.OLD, hot)
        for at in (3856, HEADERS, HEADERS+32*3+8):
            bad = b[:at] + bytes([b[at] ^ 1]) + b[at+1:]
            self.assertRaises(ValueError, decode, a, bad, d.OLD, hot)

    def test_joined_install_independent_save_and_all_wrapped_cuts(self):
        self.assertEqual(life.START, d.COHORT-128)
        old, draft = d._clock(set(range(0, 246, 2)))
        for hot in (d.HOT, d.HOT-64):
            before, target = _images(old, draft, hot)
            row = d._row_guard(old, draft, hot, True, 3)
            shift = int(hot != d.HOT)
            self.assertEqual(d._row_quote(row), (8096, 21+shift, 8494+22*shift, 40))
            self.assertEqual(len(tuple(d._row_stores(row))), 132)
            plan = stores(hot)
            keys = [s for s, _, _ in undo.windows(plan, d.r.ARENA)]
            # +32 KiB OB Slice 3 rebalance shifts d.HOT from 491,520 (stripe 960) to 524,288 (stripe 1024).
            self.assertEqual((d.HOT, d.HOT // 512), (524288, 1024))
            self.assertEqual(keys, [*range(248, 259), 438, 439, 447, 1024])
            self.assertEqual({i//512 for i in range(d.r.ARENA) if before[i] != target[i]}, set(keys))
            # No market source may come from the offline replacement oracle.
            companions = bytearray(target)
            companions[hot:hot+1024] = bytes(1024)
            companions[d.TAIL:d.META] = bytes(5248)
            companions = bytes(companions)
            expected = undo.reference(before, target)
            self.assertEqual(len(expected), 6291)
            for cut in (None, *range(16)):
                live = bytearray(before)
                w = _Writer(live, bytearray(undo.RING), old, draft, hot)
                self.assertEqual((w.peak, w.count, len(w.guard)), (7242, 15, 40))
                shadows = bytearray(8192)
                pack_into("<Q", shadows, 0, d.OLD.generation)
                for i, key in enumerate(keys):
                    pack_into("<II", shadows, 8+8*i, key, 1)
                    shadows[512*(1+i):512*(2+i)] = live[512*key:512*(key+1)]
                w.install(companions)
                self.assertEqual(live, target)
                self.assertEqual(decode(bytes(live[hot:hot+1024]), bytes(live[d.TAIL:d.META]),
                                        d.NEW, hot), draft)
                if cut is None:
                    size = w.seal()
                    self.assertEqual(bytes(w.get(i) for i in range(size)), expected)
                    self.assertRaisesRegex(RuntimeError, "closed", w.install, b"")
                    self.assertRaisesRegex(RuntimeError, "closed", w.store, d.COHORT, b"")
                    self.assertEqual((w.phase, live), ("sealed", target))
                    w.undo()
                else:
                    self.assertRaises(BufferError, w.seal, cut)
                    self.assertEqual(w.done, cut)
                self.assertEqual(live, before)
                # The original save remains usable after the network writer retires.
                recovered = bytearray(target)
                for i in range(15):
                    key, state = unpack_from("<II", shadows, 8+8*i)
                    self.assertEqual(state, 1)
                    recovered[512*key:512*(key+1)] = shadows[512*(1+i):512*(2+i)]
                self.assertEqual(recovered, before)

    def test_refusal_before_mutation_and_owner_boundaries(self):
        hot = d.HOT-64
        old, draft = d._clock(d._clustered(123))
        before, target = _images(old, draft, hot)
        live, ring = bytearray(before), bytearray(undo.RING)
        args = live, ring, old, draft, hot
        for short in (dict(held=1), dict(free=10239), dict(guard=39), dict(scratch=1071)):
            self.assertRaises(BufferError, _Writer, *args, **short)
            self.assertEqual((live, any(ring)), (before, False))
        self.assertRaisesRegex(BufferError, "fence", d._preflight, stores(hot, extra=4))
        for at in (d.META, d.TAIL, d.TAIL+384, d.TAIL+1344, d.TAIL+1920, d.TAIL+3840,
                   d.TAIL+HEADERS, hot, hot+64, hot+112, hot+176, hot+208, hot+336):
            live[at] ^= 1
            self.assertRaisesRegex(ValueError, "stale", _Writer, *args)
            self.assertFalse(any(ring))
            live[at] ^= 1
        vacant = target[:d.META] + bytes(8) + target[d.META+8:]
        w = _Writer(*args)
        self.assertRaisesRegex(ValueError, "companion", w.install, vacant)
        self.assertEqual(live, before)
        w = _Writer(*args)
        self.assertRaisesRegex(BufferError, "raw store", w.store, life.START, target[life.START:d.COHORT])
        self.assertEqual((w.phase, live), ("retired", before))
        self.assertRaisesRegex(RuntimeError, "closed", w.install, target)
        # Inject faults below the typed writer to test the independent guards.
        inject = undo.PlannedWriter.store
        # A complete set of authorized destinations cannot prove source identity.
        for bad in (vacant, target[:d.TAIL+384]+bytes(4)+target[d.TAIL+388:]):
            w = _Writer(*args)
            for lo, hi in stores(hot):
                inject(w, lo, bad[lo:hi])
            self.assertRaisesRegex(ValueError, "different market", w.seal)
            self.assertEqual(live, before)
        for fault in ("missing", "partial", "skip", "cross", "sources"):
            w = _Writer(*args)
            inject(w, life.START, target[life.START:d.COHORT])
            if fault == "missing":
                self.assertRaisesRegex(BufferError, "incomplete", w.seal)
            elif fault == "sources":
                self.assertRaises(ValueError, w.install, b"")
            else:
                lo, hi = dict(partial=(d.COHORT, d.COHORT+1311), skip=d.OTHER[1],
                              cross=(d.COHORT, d.COHORT+1313))[fault]
                self.assertRaisesRegex(BufferError, "grant", inject, w, lo, target[lo:hi])
            self.assertEqual(live, before)
        # Contiguous page payloads and the detached headers remain separate grants.
        for index in (6, 8, 11):
            w = _Writer(*args)
            for i, (lo, hi) in enumerate(stores(hot)):
                if i == index:
                    self.assertRaisesRegex(BufferError, "grant", inject, w, lo, target[lo:hi+1])
                    break
                inject(w, lo, target[lo:hi])
            self.assertEqual(live, before)

    def test_reject_incomplete_or_inconsistent_clocks(self):
        hot = d.HOT
        old, draft = d._clock(set(range(0, 246, 2)))
        rows, mask = market.restore(old, d.OLD)
        wakes = tuple((r.key(), r.generation, 1) for r in rows if not r.flags)
        partial = market.clock_slice(old, d.OLD, d.NEW, wakes, 1)
        merged = (rows[1]._replace(district=0, last=1), *rows[1:])
        folded = market.pack(merged, mask, d.OLD)
        self.assertRaises(ValueError, prepare, folded,
                          market.clock_slice(folded, d.OLD, d.NEW, wakes, 256), hot)
        for bad in (old, partial, draft[:-1], market.pack(rows, mask, d.NEW)):
            self.assertRaises(ValueError, prepare, old, bad, hot)
        for at in (0, 56, 72, market._value_at(1), market._value_at(255)+4,
                   market._value_at(244)+8, 4992, 1024+3*market.PAGE_STRIDE+8):
            bad = draft[:at] + bytes([draft[at] ^ 1]) + draft[at+1:]
            self.assertRaises(ValueError, prepare, old, bad, hot)
        for changes in (dict(last=market.LAST), dict(generation=market.LAST)):
            limit = tuple(r if r.flags else r._replace(**changes) for r in rows)
            self.assertRaisesRegex(ValueError, "overflow", prepare,
                                   market.pack(limit, mask, d.OLD), draft, hot)
        for invalid in (d.HOT+64, d.HOT-1, False):
            self.assertRaises(ValueError, stores, invalid)

    def test_unrelated_edit_can_double_market_stripes(self):
        old, _ = d._clock(set(range(0, 246, 2)))
        rows, mask = market.restore(old, d.OLD)
        edited = tuple(r._replace(price=3, target=5, generation=r.generation+1)
                       if r.district in (16, 96, 176, 255) else r for r in rows)
        draft = market.pack(edited, mask, d.NEW)
        self.assertEqual(len(_changed((old[:1024], old[1024:]), (draft[:1024], draft[1024:]))), 5)
        a, b = encode(old, d.OLD, d.HOT), encode(draft, d.NEW, d.HOT)
        self.assertEqual(len(_changed(a, b)), 10)
        self.assertEqual(decode(*b, d.NEW, d.HOT), draft)
        self.assertRaises(ValueError, prepare, old, draft, d.HOT)

    def test_private_bytes_cannot_identify_the_grant(self):
        # The last 12 hot prices can look exactly like the control and
        # shared rule. Shape, lease checks and round-trip alone cannot prove
        # the physical phase. Never probe for a matching startup layout.
        rows, _ = market.clock_case(123)
        header = unpack_from("<12i", market.pack(rows, market.ALL, d.OLD), 32)
        altered = tuple(r._replace(price=header[i-4]) if 4 <= i < 16 else r
                        for i, r in enumerate(rows))
        image = market.pack(altered, market.ALL, d.OLD)
        private = encode(image, d.OLD, d.HOT)
        self.assertEqual(decode(*private, d.OLD, d.HOT), image)
        other = decode(*private, d.OLD, d.HOT-64)
        self.assertEqual(encode(other, d.OLD, d.HOT-64), private)
        decoded, _ = market.restore(other, d.OLD)
        self.assertEqual(sum(a != b for a, b in zip(altered, decoded)), 16)


if __name__ == "__main__":
    unittest.main()
