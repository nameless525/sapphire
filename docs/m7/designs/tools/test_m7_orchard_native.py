"""Independent D44 checks. Use --native BINARY for C++ and --reader BINARY to add Rust."""
import argparse
from dataclasses import dataclass, replace
from io import BytesIO
from itertools import islice
from pathlib import Path
from random import Random
from struct import Struct, pack
import subprocess
import sys
import unittest

if __package__:
    from . import test_m7_regional_ecology as eco
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_regional_ecology as eco


Q, CAP, FA = eco.Q, eco.CAP, eco.FA
LAST = 2**64 - 1
STAMP = Struct("<QQQIHBB")
POINT = Struct("<4I44s")
NCUTS, NQUERIES = 1024, 4096


@dataclass(frozen=True)
class Event:
    opening: eco.Habitat
    harvest: tuple = ()
    veto: int = 0
    stock: int = 0
    disturbed: bool = False


@dataclass(frozen=True)
class Case:
    events: tuple
    selected: tuple = ()
    staged: tuple = ()
    crossing: bool = True
    generation: int = 0
    bank: int = 0
    balance: int = 0

    @property
    def keys(self):
        return tuple(e.opening.key for e in self.events)

    @property
    def ready(self):
        return tuple(k for k in self.keys if k < 128) + self.staged

    def mask(self, keys):
        return sum(1 << self.keys.index(key) for key in keys)

    def stamp(self, finished=False, paid=0):
        first = self.events[0].opening
        tick = finished and self.crossing
        return STAMP.pack(self.generation + finished, 817, first.due + 100 * tick, self.balance - paid,
                          first.season + tick, self.bank ^ finished, len(self.events))

    def wire(self):
        yield self.stamp()
        yield pack("<HHB", self.mask(self.selected), self.mask(self.ready), self.crossing)
        for i, e in enumerate(self.events):
            h = e.opening
            yield pack("<HB", h.realm, h.key)
            yield point(h, i)
            yield planes(h)
            yield pack("<IBBB", e.stock, len(e.harvest), e.disturbed, e.veto)
            for order, lane, adult, amount in e.harvest:
                yield pack("<QIBB", order, amount, lane, adult)


def point(h, slot):
    totals, packet = eco.pack_detail_v2(h, hhtw_slot=slot)
    return POINT.pack(*totals, packet)


def planes(h):
    total = tuple(map(sum, h.lanes))
    juvenile = tuple(lane[eco.OY] + lane[eco.FY] for lane in h.lanes)
    return b"".join(x.to_bytes(3, "little") for x in total + juvenile)


def census(c, finished):
    """Recompute the authorized final result directly from the opening, including late vetoes."""
    ready = c.keys if finished else c.ready
    rows, effects, stock = {}, {}, {}
    for e in c.events:
        h = e.opening
        if h.key not in ready:
            continue
        bloom = h.season % 2 == 0 if c.crossing else None
        veto = [order[0] for j, order in enumerate(e.harvest) if finished and e.veto & (1 << j)]
        step = eco.prepare if not finished and h.key in c.staged else eco.sweep
        rows[h.key], receipts, ceiling = step(h, bloom, e.harvest, e.disturbed, veto)
        effects[h.key] = (receipts, ceiling)
        if finished and e.stock:
            stock[h.key] = e.stock
    if stock:
        rows, _, stock = eco.migrate(rows, (), stock, (CAP,) * 3)
    return rows, effects, stock


def check_bytes(stream, expected, field):
    if stream.read(len(expected)) != expected:
        raise ValueError(f"mismatched {field}")


class Readback:
    """Bind the W15 decoder to the exact C++ bytes, including the live phase-4 wheel."""
    def __init__(self):
        self.data = bytearray()
        self.expected = bytearray()
        self.n = 0

    def compare_point(self, stream, c, slot, h, due, wheel):
        raw = stream.read(POINT.size)
        if raw != point(h, slot):
            raise ValueError(f"mismatched BS1 or LC5 row at slot {slot}")
        roster = b"".join(pack("<HB", e.opening.realm, e.opening.key) for e in c.events)
        self.data.extend(pack("<BBHQ30s", len(c.events), slot, h.season, due, roster))
        self.data.extend(wheel[8:88])
        self.data.extend(raw)
        self.expected.extend(raw[16:])
        self.expected.extend(pack("<16I", *(x for lane in h.lanes for x in lane)))
        self.n += 1


def check_cuts(stream, c, readback):
    for finished in (False, True):
        rows, effects, stock = census(c, finished)
        check_bytes(stream, c.stamp(finished, sum(stock.values())), "stamp or account")
        due = c.events[0].opening.due + 100 * (finished and c.crossing)
        wheel = stream.read(eco.SEASONAL_PREFIX.size)
        if wheel != eco.seasonal_prefix(c.keys, () if finished else c.ready, due, () if finished else c.selected):
            raise ValueError("mismatched live wheel or masks")
        for i, key in enumerate(c.keys):
            if key in rows:
                readback.compare_point(stream, c, i, rows[key], due, wheel)
                check_bytes(stream, planes(rows[key]), "MC total or juvenile plane")
                receipts, cap = effects[key]
                taken = [amount for _, amount in receipts] + [0] * (2 - len(receipts))
                check_bytes(stream, pack("<IIIB", *taken, stock.get(key, 0), 255 if cap is None else cap),
                            "claim, stock or ceiling")


def random_habitat(rng, key, season, due, shape):
    lanes = []
    for i in range(4):
        threshold = (4 if i == 0 else 3) * Q
        if shape == 0:
            x = rng.choice((1, CAP - 1, CAP, threshold - 1, threshold, threshold + 1))
            lane = (0, 0, x, 0)
        elif shape == 1:
            x = rng.randrange(CAP + 1)
            lane = (x // 2, 0, x - x // 2, 0)
        elif shape == 2:
            lane = (0, 0, 0, rng.choice((0, 1, threshold, CAP)))
        elif shape == 3:
            lane = (0, 0, threshold, rng.randrange(CAP - threshold + 1))
        else:
            x = rng.randrange(CAP + 1)
            a, b, d = sorted(rng.randrange(x + 1) for _ in range(3))
            lane = (a, b - a, d - b, x - d)
        lanes.append(lane)
    return eco.Habitat(key, tuple(lanes), cover=rng.randrange(3), season=season, due=due,
                       pollinated=bool(rng.getrandbits(1)))


def masks():
    for n in range(1, 11):
        for first in range(n + 1):
            for selected in range(n - first + 1):
                for staged in range(selected + 1):
                    yield n, first, selected, staged


def cases():
    for restore in (False, True):
        # The treatment enters after the first bloom. Check each actual orchard cut.
        opening = {k: eco.Habitat(k) for k in (127, 128)}
        for t, (closed, _, _) in enumerate(eco.orchard((900,), opening, restock=restore)):
            events = tuple(Event(opening[k], ((1, 0, FA, 6 * Q),) if t == 0 else (),
                                 stock=2 * Q if restore and t == 1 else 0) for k in opening)
            yield Case(events, (128,), (128,) if t % 2 == 0 else (), True, t, t & 1, 4 * Q)
            opening = closed
    # First claim winning makes the second impossible. Its veto reverses that outcome.
    yield Case((Event(eco.Habitat(127), ((1, 0, FA, 6 * Q), (LAST, 0, FA, 3 * Q)), 1),))
    # W15 slot-nine row has a terminal ordinal and wheel instant. No calendar change.
    terminal = eco.Habitat(255, ((1, 1, 0x012345, 2), (0, 0, 1, 0), (1, 256, 0, 3), (0, 0, 0, CAP)),
                           cover=2, pollinated=True, season=65535, due=LAST)
    yield Case(tuple(Event(replace(terminal, key=i, realm=65534)) for i in range(9)) + (Event(terminal),),
               (255,), (255,), False, LAST - 1, 1)
    # Both banks, all four veto subsets, exact account near the u32 limit.
    keys = tuple(range(128, 138))
    for veto, season in enumerate((0, 1, 65534, 65535)):
        orders = ((1, 0, FA, 6 * Q), (LAST, 0, FA, 3 * Q))
        due = LAST if season == 65535 else LAST - 100
        events = tuple(Event(eco.Habitat(k, season=season, due=due), orders, veto,
                             2**31 - 1 if k < 130 else 0) for k in keys)
        yield Case(events, keys, keys, season != 65535, LAST - 1, veto & 1, 2**32 - 1)
    rng = Random(817275)
    for t, (n, first, chosen, early) in enumerate(masks(), 24):
        keys = sorted(rng.sample(range(128), first) + rng.sample(range(128, 256), n - first))
        selected = tuple(keys[first:first + chosen])
        staged = selected[:early]
        season = rng.choice((0, 1, 2, 3, 65534, 65535, rng.randrange(65535)))
        crossing = season != 65535 and t % 7 != 0
        due = rng.choice((1, (season + 1) * 100, 2**32 + 19, LAST - 100 * crossing))
        events = []
        for k in keys:
            h = random_habitat(rng, k, season, due, rng.randrange(7))
            harvest = tuple((order, rng.randrange(4), rng.choice((eco.OA, FA)),
                             rng.choice((1, Q, 4 * Q, 2**31 - 1))) for order in (1, LAST)[:rng.randrange(3)])
            stock = rng.choice((0, 0, 1, Q, CAP + 1))
            events.append(Event(h, harvest, rng.randrange(1 << len(harvest)), stock, rng.randrange(4) == 0))
        yield Case(tuple(events), selected, staged, crossing, t, t & 1, sum(e.stock for e in events))


def queries():
    """64 starting states, each at 64 horizons. The long case uses every original Python step."""
    rng = Random(75180)
    for i in range(64):
        season = 65535 - 63 if i == 63 else i % 4
        h = random_habitat(rng, i + 128, season, 100, i % 7)
        if i in (0, 1, 2, 3):
            # Single founding moth, slow decline just below K, or exact K equilibrium.
            p, m = ((4 * Q, 1), (1, CAP - 1), (1, CAP), (4 * Q, 1))[i]
            h = replace(h, lanes=((0, 0, p, 0), (0, 0, m, 0), eco.EMPTY, eco.EMPTY))
        c = Case((Event(h),), generation=i, bank=i & 1)
        total = first_success = first_extinction = successes = previous = 0
        for length in range(64):
            steps = 65535 if i == 0 and length == 63 else length
            for tick in range(previous + 1, steps + 1):
                before = sum(h.lanes[1])
                h, _, crates = eco.sweep(h, h.season % 2 == 0)
                if before and not sum(h.lanes[1]):
                    first_extinction = tick
                if h.pollinated:
                    first_success = first_success or tick
                    successes += 1
                    total += crates
            previous = steps
            yield c, steps, h, (total, first_success, first_extinction, successes)


def run(binary, mode, data=b"", denied=False):
    child = subprocess.run([binary, mode], input=data, capture_output=True, timeout=120)
    if child.returncode != int(denied) or (denied and child.stdout):
        raise ValueError(f"{mode} exit {child.returncode} {child.stderr[-1024:]!r}")
    return child.stdout


def check(native, reader=None):
    if run(native, "--check") != b"D44 checked 1572867 growth cases and both banks. Bounds 20 23 6.\n":
        raise ValueError("native controls missing")
    trials = list(cases())
    surveys = list(queries())
    if (len(trials), len(surveys)) != (NCUTS, NQUERIES):
        raise ValueError("incomplete cases")
    readback = Readback()
    data = pack("<I", NCUTS) + b"".join(chunk for c in trials for chunk in c.wire())
    cuts = BytesIO(run(native, "--cuts", data))
    for c in trials:
        check_cuts(cuts, c, readback)
    if cuts.read(1):
        raise ValueError("extra native cut")
    data = pack("<I", NQUERIES) + b"".join(b"".join(c.wire()) + pack("<IQ", steps, h.due - 99)
                                          for c, steps, h, _ in surveys)
    projected = BytesIO(run(native, "--forecasts", data))
    for c, steps, h, stats in surveys:
        check_bytes(projected, pack("<QQH", c.generation + steps, h.due, h.season), "forecast clock")
        visits = int.from_bytes(projected.read(4), "little")
        leading = int(steps > 0 and c.events[0].opening.season % 2 == 1)
        if not int(steps > 0) <= visits <= leading + min(26, (steps - leading + 1) // 2):
            raise ValueError("forecast bound")
        wheel = eco.seasonal_prefix(c.keys, (), h.due, ())
        readback.compare_point(projected, c, 0, h, h.due, wheel)
        check_bytes(projected, pack("<IHHH", *stats), "forecast events")
    if projected.read(1):
        raise ValueError("extra forecast")
    # Independently supplied physical planes, including a young-only corruption.
    bad = pack("<I", 1) + b"".join(surveys[0][0].wire())
    row = 4 + STAMP.size + 5 + 3 + 16
    for i in (row + 44, row + 56):
        run(native, "--cuts", bad[:i] + bytes([bad[i] ^ 1]) + bad[i+1:], denied=True)
    for malformed in (bad[:row], bad[:row+43], bad[:-1], bad + b"X"):
        run(native, "--cuts", malformed, denied=True)
    run(native, "--forecasts", bad + pack("<IQ", 2, 200), denied=True)
    if reader:
        raw = run(native, "--growth")
        if len(raw) != (CAP + 1) * 12 or raw != run(reader, "--growth"):
            raise ValueError("Rust signed growth mismatch")
        if readback.n != 16274 or run(reader, "--rows", pack("<I", readback.n) + readback.data) != readback.expected:
            raise ValueError("Rust row or decoded masses mismatch")
        print(f"Rust W15 read back {readback.n} rows and W9 agreed on every authored lane.")
    print("D44 matched 1024 orchard cuts, 4096 forecasts and 1572867 raw growth cases.")


class OrchardNative(unittest.TestCase):
    def test_every_legal_split(self):
        combinations = {(len(c.events), sum(k < 128 for k in c.keys), len(c.selected), len(c.staged))
                        for c in islice(cases(), 24, None)}
        self.assertEqual(len(combinations), 1000)
        self.assertTrue(all(1 <= n <= 10 and 0 <= first <= n and 0 <= staged <= selected <= n - first
                            for n, first, selected, staged in combinations))

    def test_golden_and_ordinary_terminal(self):
        c = next(islice(cases(), 19, 20))
        rows, effects, _ = census(c, True)
        self.assertEqual(rows[255], c.events[9].opening)
        self.assertEqual(effects[255], ((), None))
        self.assertEqual(point(rows[255], 9)[16:].hex(),
                         "0100000200004523010000000000000100000001000300000000000000000000080000000700ff82ffff0900")

    def test_restore_with_selected_but_unfinished_work_and_late_veto(self):
        examples = list(islice(cases(), 19))
        c = examples[1]
        private, effects, _ = census(c, False)
        opening = {e.opening.key: e.opening for e in c.events}
        data = eco.checkpoint(opening, private, (), effects, {}, {}, selected=c.selected)
        self.assertEqual(eco.resume(data, c.keys, 1, selected=c.selected)[1], private)
        with self.assertRaises(ValueError):
            eco.resume(data, c.keys, 1)
        before, staged, _ = census(examples[18], False)
        after, closed, _ = census(examples[18], True)
        self.assertEqual((staged[127], closed[127]),
                         ((((1, 6 * Q), (LAST, 0)), 0), (((1, 0), (LAST, 3 * Q)), 2)))
        self.assertFalse(before[127].pollinated)
        self.assertTrue(after[127].pollinated)

    def test_finite_growth_depth_and_nonzero_equilibrium(self):
        depth = bytearray(CAP + 1)
        for x in range(1, CAP):
            depth[x] = 1 + depth[x * (x // 8) // Q]
        self.assertEqual((max(depth), depth[CAP - 1]), (20, 20))
        self.assertEqual(eco.step(CAP, -Q, CAP), CAP)
        for x in range(CAP - 1, 0, -1):
            depth[x] = 1 + depth[min(CAP, x + x * (Q - x // 8) // Q)]
        self.assertEqual((max(depth), depth[1], max(depth[4 * Q:])), (23, 23, 6))
        slow = [x for x, d in enumerate(depth) if d > 19]
        self.assertEqual(slow, [*range(1, 13), 20])
        switches = []
        for x in slow:
            for featured in range(x + 1):
                total, fa = x, featured
                for tick in range(1, depth[x] + 1):
                    y = eco.step(total, Q, CAP)
                    fa += eco.apportion_hamilton(y - total, (total - fa, fa), census=2 * tick)[1]
                    total = y
                    if fa >= 3 * Q:
                        switches.append(tick)
                        break
        self.assertEqual(max(switches), 19)

    def test_readback_rejects_each_changed_byte_and_truncation(self):
        c = next(cases())
        h = c.events[0].opening
        row = point(h, 0)
        wheel = eco.seasonal_prefix(c.keys, (), h.due, ())
        for i, byte in enumerate(row):
            for bad in (row[:i], row[:i] + bytes([byte ^ 1]) + row[i + 1:]):
                with self.assertRaises(ValueError):
                    Readback().compare_point(BytesIO(bad), c, 0, h, h.due, wheel)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--native"]:
        parser = argparse.ArgumentParser(allow_abbrev=False)
        parser.add_argument("--native", type=Path, required=True)
        parser.add_argument("--reader", type=Path)
        args = parser.parse_args()
        check(args.native.resolve(strict=True), args.reader.resolve(strict=True) if args.reader else None)
    else:
        unittest.main()
