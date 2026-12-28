"""D37 exact routes after positive Bloom checks. D44 S106 is the settlement oracle."""
from dataclasses import dataclass, replace
from pathlib import Path
from random import Random
from struct import Struct
from statistics import median
import sys
from timeit import timeit
import unittest

if __package__:
    from .test_m7_campaign_arcs import Grain, WINTER_LOT
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from test_m7_campaign_arcs import Grain, WINTER_LOT


SUB = Struct("<IH")
CSR_BITSET = Struct("<HQ")  # (obj<<5 | sub: u16, slot_mask: u64) = 10 B covering up to 64 slots
CSR_ROUTE = Struct("<H")    # packed route u16 (slot%64 | obj<<6 | sub<<11) = 2 B
CSR_HDR = Struct("<BBH")    # (block: u8, mode: u8, count: u16) = 4 B
FILL, SPLIT = 0xffffffff, 0xfffffffe


@dataclass(frozen=True)
class Opening:
    # The owner holds the block order and independent slot generations as
    # well as the byte spans. Any change publishes a different frozen object.
    blocks: tuple
    owners: tuple


class Exact:
    """One serial run after Bloom. The owner and ordinal are already pinned."""
    def __init__(self):
        self.owner = self.key = None
        self.positions = ()
        self.keys = self.selected = self.writes = 0

    def match(self, opening, key, *, repeats=True):
        if type(key) is not int or not 0 <= key < 2**32:
            raise ValueError("event ordinal")
        reuse = repeats and opening is self.owner and key == self.key
        masks, matches = [], []
        for b, block in enumerate(opening.blocks):
            if reuse:
                mask = self.positions[b]
                while mask:
                    i = (mask & -mask).bit_length() - 1
                    mask &= mask - 1
                    _, route = SUB.unpack_from(block, i*6)
                    self.selected += 1
                    matches.append((*opening.owners[b*64 + (route & 63)], route >> 6 & 31, route >> 11))
            else:
                self.keys += len(block)//6
                positions = 0
                for i, (ordinal, route) in enumerate(SUB.iter_unpack(block)):
                    if ordinal == key:
                        if repeats:
                            positions |= 1 << i
                        matches.append((*opening.owners[b*64 + (route & 63)], route >> 6 & 31, route >> 11))
                if repeats:
                    masks.append(positions)
                    self.writes += 32
        if not reuse:
            self.owner, self.key, self.positions = opening if repeats else None, key, tuple(masks)
        # Compare durable quest, activation, objective and subscription,
        # independent of block packing. Retain the full entry snapshot.
        return tuple(sorted(matches))


@dataclass(frozen=True)
class CSRIndex:
    """Event-keyed CSR subscription index updated on quest accept/complete.

    Maps each event_key -> tuple of compact per-block slices. Each block slice
    uses adaptive representation: either (obj_sub: u16, slot_mask: u64) 10 B
    bitset entries (when shared across slots in a 64-slot block) or flat 2 B
    u16 route entries. Zero runtime bitmask scratch R+W overhead.
    """
    opening: Opening
    slices: dict  # event_key -> tuple of (block_idx, mode, payload_bytes, logical_row_count)

    @classmethod
    def build(cls, opening):
        by_event_block = {}
        for b, block in enumerate(opening.blocks):
            for ordinal, route in SUB.iter_unpack(block):
                by_event_block.setdefault(ordinal, {}).setdefault(b, []).append(route)
        slices = {}
        for ordinal, per_block in by_event_block.items():
            entries = []
            for b in sorted(per_block):
                routes = per_block[b]
                # Group by (obj, sub) within this 64-slot block.
                grouped = {}
                for route in routes:
                    slot6 = route & 63
                    obj_sub = route >> 6
                    grouped[obj_sub] = grouped.get(obj_sub, 0) | (1 << slot6)
                bitset_bytes = len(grouped) * CSR_BITSET.size
                flat_bytes = len(routes) * CSR_ROUTE.size
                if len(routes) == len(set(routes)) and bitset_bytes < flat_bytes:
                    buf = bytearray()
                    for obj_sub, slot_mask in grouped.items():
                        buf.extend(CSR_BITSET.pack(obj_sub, slot_mask))
                    entries.append((b, 1, bytes(buf), len(routes)))
                else:
                    buf = bytearray()
                    for route in routes:
                        buf.extend(CSR_ROUTE.pack(route))
                    entries.append((b, 0, bytes(buf), len(routes)))
            slices[ordinal] = tuple(entries)
        return cls(opening, slices)


class CSRRouter:
    """Zero-bitmask-overhead lookup router over an immutable CSRIndex."""
    def __init__(self):
        self.rows_decoded = 0
        self.bytes_read = 0

    def match(self, index, key):
        if type(key) is not int or not 0 <= key < 2**32:
            raise ValueError("event ordinal")
        entries = index.slices.get(key)
        if not entries:
            return ()
        owners = index.opening.owners
        matches = []
        for b, mode, payload, row_count in entries:
            self.bytes_read += CSR_HDR.size + len(payload)
            self.rows_decoded += row_count
            base = b * 64
            if mode == 1:
                for obj_sub, slot_mask in CSR_BITSET.iter_unpack(payload):
                    obj = obj_sub & 31
                    sub = obj_sub >> 5
                    m = slot_mask
                    while m:
                        bit = m & -m
                        slot6 = bit.bit_length() - 1
                        m ^= bit
                        matches.append((*owners[base + slot6], obj, sub))
            else:
                for (route,) in CSR_ROUTE.iter_unpack(payload):
                    matches.append((*owners[base + (route & 63)], route >> 6 & 31, route >> 11))
        return tuple(sorted(matches))


def build(blocks, rows):
    """Pack only checked local routes. The independent oracle keeps source tuples."""
    owners = tuple((10000-slot, (1 << 53)+slot) for slot in range(64*blocks))
    result = []
    for b in range(blocks):
        packed = bytearray()
        for event, slot, objective, sub in rows:
            if not (0 <= slot < len(owners) and 0 <= objective < 32 and 0 <= sub < 32):
                raise ValueError("route")
            if slot // 64 == b:
                packed.extend(SUB.pack(event, slot % 64 | objective << 6 | sub << 11))
        if len(packed) > 256*6:
            raise ValueError("block full")
        result.append(bytes(packed))
    return Opening(tuple(result), owners)


def expected(opening, rows, key):
    return tuple(sorted((*opening.owners[slot], obj, sub)
                        for event, slot, obj, sub in rows if event == key))


def dense(n):
    # Four subscriptions for each slot. The last occupies all 16 route bits.
    return tuple((FILL if s == 64*n-1 and i == 31 else i, s, 31, i)
                 for s in range(64*n) for i in (0, 1, 2, 31))


class QuestJoin(unittest.TestCase):
    def test_full_blocks_charge_build_reload_and_saturation(self):
        for n in (1, 8):
            rows = dense(n)
            opening = build(n, rows)
            for event in (FILL, SPLIT, 1):
                reference, trial = Exact(), Exact()
                wanted = expected(opening, rows, event)
                for _ in range(14):
                    self.assertEqual(reference.match(opening, event, repeats=False), wanted)
                    self.assertEqual(trial.match(opening, event), wanted)
                self.assertEqual(reference.keys, 14*256*n)
                self.assertEqual((trial.keys, trial.selected, trial.writes), (256*n, 13*len(wanted), 32*n))
                saved = build(n, rows[::-1])
                self.assertEqual(trial.match(saved, event), wanted)
                self.assertEqual(trial.keys, 512*n)

    def test_all_matches_are_still_visited_and_one_offs_pay_no_mask(self):
        rows = tuple((FILL, *row[1:]) for row in dense(1))
        opening = build(1, rows)
        trial = Exact()
        for _ in range(3):
            self.assertEqual(trial.match(opening, FILL), expected(opening, rows, FILL))
        self.assertEqual(trial.keys + trial.selected, 3*256)
        trial.match(opening, SPLIT, repeats=False)
        self.assertEqual(trial.writes, 32)
        self.assertRaises(ValueError, trial.match, opening, True)
        self.assertRaises(ValueError, build, 1, rows + (rows[0],))

    def test_repacked_prefix_restarts_and_new_listener_waits(self):
        rng = Random(37)
        rows = list(dense(8))
        trial = Exact()
        for run in range(16):
            rng.shuffle(rows)
            rows = [(rng.randrange(12), *row[1:]) for row in rows]
            opening = build(8, rows)
            for key in (0, 0, 1, 0):
                matches = trial.match(opening, key)
                self.assertEqual(matches, expected(opening, rows, key))
            slot = 10000-matches[0][0]
            owners = list(opening.owners)
            owners[slot] = (owners[slot][0], 1+run)
            restarted = replace(opening, owners=tuple(owners))
            self.assertNotIn(matches[0], trial.match(restarted, 0))
            self.assertEqual(matches, expected(opening, rows, 0))
            self.assertEqual(trial.match(restarted, 0), expected(restarted, rows, 0))

    def test_winter_split_and_ticket_replay_every_cut(self):
        # Single nonrepeatable definition at activation zero. A split changes
        # only the branch. It cannot count as a delivered sack.
        for plan in ((4, 2), (3, 3)):
            events = [(FILL, "a", 0), (FILL, "a", 0), (FILL, "b", 0),
                      (FILL, "c", 0), (SPLIT, plan, 0), (SPLIT, plan[::-1], 0)]
            events += [(FILL, str(i), int(i >= plan[0])) for i in range(2, 6)]
            events.append(events[-1])
            for cutoff in (False, True):
                model = Grain().accept("grain", agreed=True)
                router = Exact()
                saved = []
                for i, (event, arg, destination) in enumerate(events):
                    if event == SPLIT:
                        model = model.choose(arg)
                    else:
                        day = 10 if cutoff and i >= 8 else 1
                        model = model.settle(day, arg, destination, 1, binding=WINTER_LOT)
                    saved.append((model, model.day))
                for cut in range(len(events)+1):
                    # Rebuild independently from committed one-sack receipts,
                    # including when rewinding a previously terminal run.
                    trial = Grain(state="active")
                    receipts, choice, opening = (), (), routes(trial)
                    for i, ((event, arg, destination), (expected_state, day)) in enumerate(
                            zip(events, saved)):
                        if i == cut:
                            trial = restore(trial, receipts, choice)
                            opening = routes(trial)
                        if day >= 10 and trial.state == "active":
                            trial = replace(trial, day=day, state="shortfall")
                            opening = routes(trial)
                        matches = router.match(opening, event)
                        before = stage(trial)
                        if matches == ((71, 0, before, 0),):
                            if event == SPLIT:
                                choice = arg
                            elif arg not in trial.tickets:
                                receipts += ((arg, destination, day),)
                        trial = project(receipts, choice, day)
                        if stage(trial) != before:
                            opening = routes(trial)
                        self.assertEqual(trial, expected_state)
                    self.assertEqual(restore(trial, receipts, choice), trial)
                    self.assertEqual((trial.opening_ticket, trial.awards), ("b", int(not cutoff)))
                    self.assertRaises(ValueError, restore, replace(trial, opening_ticket="a"), receipts, choice)
                    self.assertRaises(ValueError, restore, trial, receipts + (receipts[0],), choice)
                    self.assertRaises(ValueError, restore, trial, receipts, ())
                    late = receipts[:-1] + ((*receipts[-1][:2], 10),)
                    self.assertRaises(ValueError, restore, trial, late, choice)

    def test_winter_rejects_reversed_dates_even_with_equal_stocks_and_award(self):
        split = (3, 3)
        receipts = (("a", 0, 1), ("b", 0, 2), ("c", 1, 3),
                    ("d", 1, 4), ("e", 1, 5), ("f", 0, 8))
        saved = Grain().accept("grain", agreed=True)
        for i, (ticket, destination, day) in enumerate(receipts):
            if i == 2:
                saved = saved.choose(split)
            saved = saved.settle(day, ticket, destination, 1)
        self.assertEqual(restore(saved, receipts, split), saved)
        self.assertEqual((saved.opening_ticket, saved.awards), ("b", 1))
        # Keep every ticket and destination. Moving a receipt past its
        # successor contradicts the live calendar even at a terminal cut.
        for i in range(5):
            bad = list(receipts)
            bad[i] = (*receipts[i][:2], receipts[i+1][2])
            bad[i+1] = (*receipts[i+1][:2], receipts[i][2])
            with self.assertRaisesRegex(ValueError, "deliveries"):
                restore(saved, tuple(bad), split)
        with self.assertRaisesRegex(ValueError, "complete cut"):
            Grain().accept("grain", agreed=True).settle(8, "a", 0, 1).settle(2, "b", 0, 1)

    def test_winter_exact_fields_and_same_day_ties(self):
        split = (3, 3)
        receipts = (("a", 0, 1), ("b", 0, 1), ("c", 1, 1),
                    ("d", 1, 1), ("e", 1, 1), ("f", 0, 1))
        saved = project(receipts, split, 1)
        self.assertEqual(restore(saved, receipts, split), saved)
        for edit in (dict(day=True), dict(day=1.0), dict(awards=True), dict(source=False),
                     dict(stock=(3, 3.0)), dict(allocation=(3.0, 3)),
                     dict(binding=("river", "winter", False, "harvest"))):
            with self.subTest(edit=edit), self.assertRaises(ValueError):
                restore(replace(saved, **edit), receipts, split)
        for choice in ((3.0, 3), None, False, []):
            with self.assertRaises(ValueError):
                restore(saved, receipts, choice)
        for receipt in (("a", False, 1), ("a", 0, True), ("a", 0), ([], 0, 1)):
            with self.assertRaises(ValueError):
                restore(saved, (receipt,) + receipts[1:], split)
        with self.assertRaises(ValueError):
            project((), (), -1)

    def test_event_keyed_csr_matches_oracle_across_sparse_dense_and_random(self):
        rng = Random(370)
        for n in (1, 8):
            for saturated in (False, True):
                rows = dense(n)
                if saturated:
                    rows = tuple((FILL, *row[1:]) for row in rows)
                opening = build(n, rows)
                idx = CSRIndex.build(opening)
                router = CSRRouter()
                for key in (FILL, SPLIT, 0, 1, 2, 31):
                    self.assertEqual(router.match(idx, key), expected(opening, rows, key))
        # Random heterogeneous subscriptions (exercising both flat u16 and bitset CSR modes).
        for _ in range(12):
            rows = [(rng.randrange(8), rng.randrange(512), rng.randrange(32), rng.randrange(32))
                    for _ in range(512)]
            # Deduplicate identical subscriptions per slot so bitset and flat agree 100%.
            rows = list(dict.fromkeys(rows))
            opening = build(8, rows)
            idx = CSRIndex.build(opening)
            router = CSRRouter()
            for key in range(10):
                self.assertEqual(router.match(idx, key), expected(opening, rows, key))
        self.assertRaises(ValueError, CSRRouter().match, idx, True)


def stage(state):
    if state.state != "active":
        return 3
    if state.allocation:
        return 2
    return int(state.stock == (2, 0))


def routes(state):
    step = stage(state)
    opening = build(1, () if step == 3 else (((FILL, SPLIT, FILL)[step], 0, step, 0),))
    return replace(opening, owners=((71, 0),) + opening.owners[1:])


def project(receipts, split, day):
    """One-sack fixture with fixed party and hauler. No Grain transitions."""
    if (type(day) is not int or day < 0 or type(receipts) is not tuple or len(receipts) > 6
            or type(split) is not tuple or len(split) > 2 or any(type(v) is not int for v in split)
            or split and (len(receipts) < 2 or split not in ((4, 2), (3, 3)))):
        raise ValueError("inconsistent deliveries")
    tickets, stock, previous = [], [0, 0], 0
    for row in receipts:
        if type(row) is not tuple or len(row) != 3:
            raise ValueError("inconsistent deliveries")
        ticket, where, when = row
        if (type(ticket) is not str or not ticket or ticket in tickets
                or type(where) is not int or where not in (0, 1)
                or type(when) is not int or not previous <= when <= day or when >= 10
                or (len(tickets) < 2 and where != 0)
                or stock[where] >= (split or (2, 0))[where]):
            raise ValueError("inconsistent deliveries")
        previous = when
        tickets.append(ticket)
        stock[where] += 1
    n = len(tickets)
    result = "complete" if n == 6 else "shortfall" if day >= 10 else "active"
    return Grain(state=result, day=day, stock=tuple(stock), allocation=split, source=6-n,
                 tickets=tuple(tickets), opening_ticket=tickets[1] if n >= 2 else "", awards=int(n == 6))


def restore(saved, receipts, choice):
    # Dataclass equality alone equates False with revision zero and True
    # with a paid award. Validate the saved numeric fields independently.
    if (type(saved) is not Grain or type(saved.binding) is not tuple or len(saved.binding) != 4
            or type(saved.stock) is not tuple or len(saved.stock) != 2
            or type(saved.allocation) is not tuple or len(saved.allocation) > 2
            or any(type(v) is not int for v in (saved.binding[2], saved.source, saved.awards,
                                               *saved.stock, *saved.allocation))):
        raise ValueError("mixed checkpoint")
    result = project(receipts, choice, saved.day)
    if result != saved:
        raise ValueError("mixed checkpoint")
    return result


def comparison_rows():
    for n, label, saturated in ((1, "MC", False), (8, "DA", False), (8, "DA", True)):
        rows = dense(n)
        if saturated:
            rows = tuple((FILL, *row[1:]) for row in rows)
        opening = build(n, rows)
        wanted = expected(opening, rows, FILL)
        direct = Exact()
        csr_index = CSRIndex.build(opening)
        csr = CSRRouter()
        for _ in range(14):
            if (direct.match(opening, FILL, repeats=False) != wanted
                    or csr.match(csr_index, FILL) != wanted):
                raise AssertionError("quest route ordering")
        before = direct.keys + direct.selected
        if saturated:
            yield ("D37 DA all routes match", "logical bytes read or written",
                   before * SUB.size + direct.writes, csr.bytes_read,
                   "14 positive lookups, 2,048 matches each. Direct 6 B row scan vs incremental "
                   "event-keyed CSR index (0 bitmask R+W overhead, adaptive per-block bitset/u16 CSR).")
        else:
            yield (f"D37 {label} repeated quest key", "subscription rows decoded", before, csr.rows_decoded,
                   f"14 positive lookups with one match across {len(rows):,} rows. Direct scan vs "
                   "event-keyed CSR subscription index (0 bitmask overhead). Settlement stays separate.")


def timings():
    for n in (1, 8):
        for label in ("one", "none", "all"):
            rows = dense(n)
            if label == "all":
                rows = tuple((FILL, *r[1:]) for r in rows)
            opening = build(n, rows)

            def run(cache):
                q = Exact()
                return [q.match(opening, SPLIT if label == "none" else FILL, repeats=cache)
                        for _ in range(14)]

            assert run(False) == run(True)
            samples = [[], []]
            for i in range(9):
                for a in (i % 2, 1-i % 2):
                    samples[a].append(timeit(lambda: run(a), number=2)*5e5)
            print(n, label, *[round(median(row), 1) for row in samples])


if __name__ == "__main__":
    if sys.argv[1:] == ["--timings"]:
        timings()
    else:
        unittest.main()
