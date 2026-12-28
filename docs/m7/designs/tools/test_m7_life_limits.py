"""Independent WS1, causal and hook checks for §9.5. No WU or device verdict."""

from collections import Counter
from collections.abc import Mapping
from itertools import product
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from .experiments.world import _Appointments, _Occurrence, _Rider, _Run, _cut
    from .test_m7_memory import CAPACITY, numbers, subsystem, table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments.world import _Appointments, _Occurrence, _Rider, _Run, _cut
    from test_m7_memory import CAPACITY, numbers, subsystem, table


class Load(NamedTuple):
    ws1: int
    causal: int
    hooks: int


class Cut(NamedTuple):
    other: Load         # other operators this tick, concurrent events, mandatory reserve
    last_use: tuple     # one final consumer cut per opening causal entry
    held: int           # includes unsettled and reserved hook credits
    retiring: tuple     # distinct opening indices guaranteed to retire at this commit
    transient: int      # simultaneous temporary slots
    drained: int        # discharged before the control/save fence
    staging: int        # private bytes paid for this group's D36 successors
    commands: int       # step total across all issuers, including continuations


# One cap per simulation profile. Both desktop tiers save DA.
WS1 = {"DH": 96, "DL": 96, "MH": 64, "ML": 48}
DEFAULTS = {"DH": ("DA", 96), "DL": ("DA", 96), "MH": ("MC", 64), "ML": ("MC", 48)}
NEW = object()
DURABLE, TRANSIENT = 14, 2
ZERO = Load(0, 0, 0)
# Positive control pays for full staging even when prior rows are still in use.
FUNDED = Cut(ZERO, (), 0, (), 0, 0, 14 * 128, 0)


def fits(peers, at, group, cut, *, frozen=NEW):
    """Check one ordered publication cut. Evaluate every reachable cut separately."""
    if (type(peers) is not tuple or not 1 <= len(peers) <= 4
            or any(type(p) is not str or p not in WS1 for p in peers)
            or type(group) is not Load or len(group) != len(Load._fields)
            or type(cut) is not Cut or len(cut) != len(Cut._fields)
            or type(cut.other) is not Load or len(cut.other) != len(Load._fields)
            or type(cut.last_use) is not tuple or type(cut.retiring) is not tuple):
        return False
    counts = (at, *group, *cut.other, *cut.last_use, cut.held, *cut.retiring,
              cut.transient, cut.drained, cut.staging, cut.commands)
    if any(type(n) is not int or n < 0 for n in counts):
        return False
    if (len(set(cut.retiring)) != len(cut.retiring)
            or any(i >= cut.held for i in cut.retiring)):
        return False

    # One tuple entry per participant including the host (one for solo).
    # Model the four validated projections only. A retained profile can be
    # stricter than the current roster even with only desktops remaining.
    weakest = min(peers, key=WS1.get)
    if frozen is NEW:
        frozen = DEFAULTS[weakest]
    if (type(frozen) is not tuple or len(frozen) != 2
            or type(frozen[0]) is not str or type(frozen[1]) is not int
            or frozen not in DEFAULTS.values() or frozen[1] > WS1[weakest]
            or (frozen[0] == "DA" and weakest in ("ML", "MH"))):
        return False
    profile, operators = frozen
    ring = (512 if profile == "MC" else 2048) // 8
    # A final reader coincident with this cut still needs its slot. Closing a
    # slot never refunds WS1 work already performed in the same gameplay step.
    live = sum(end >= at for end in cut.last_use)
    return (group.ws1 + cut.other.ws1 <= operators
            and max(len(cut.last_use), live + cut.other.causal + group.causal) <= ring
            and cut.held <= DURABLE
            and cut.held - len(cut.retiring) + cut.other.hooks + group.hooks <= DURABLE
            and cut.drained == cut.transient <= TRANSIENT
            and cut.commands <= 32
            and group.hooks * 128 <= cut.staging)


def total(rows):
    """Validate each contribution before sums can conceal a bad charge."""
    charges = []
    for row in rows:
        if (type(row) not in (Load, tuple, list) or len(row) != 3
                or any(type(n) is not int or n < 0 for n in row)):
            raise ValueError("invalid service load")
        charges.append(tuple(row))
    if not charges:
        raise ValueError("missing service loads")
    return Load(*map(sum, zip(*charges)))


def _wave(offset, due=25):
    runs = [_Run(1 + 32*i, 32, 32*i, 1 if i < due else 2,
                 1 | (1 << offset) if i == due - 1 else 1) for i in range(64)]
    riders = [_Rider(r.first+d, r.ticket+d, r.venue)
              for r in runs for d in range(32) if r.holes >> d & 1]
    return _Appointments(runs, riders, 64*32)


class SeatQuote(NamedTuple):
    staged: _Appointments
    decisions: list
    left: int
    current: int
    pairs: int

    def trial(self, pair_price, guard):
        """Sensitivity only. D24 charges two runs until the pair is qualified."""
        if any(type(n) is not int or n < 1 for n in (pair_price, guard)):
            raise ValueError("unpriced seat kernel")
        return self.current + guard + self.pairs * (pair_price - 2)


def paired_wave(queue, seats, bindings):
    """Independent rank kernel for the 25 × 32 opening. Nothing is published.

    Each opaque binding models a checked occurrence, due instant, revision,
    pattern and reservation predicates. None means an intervening observer
    or a revocable operation. A mismatch uses the ordinary charged service.
    """
    if type(seats) is not int or seats < 0:
        raise ValueError("seats")
    # Use the same occurrence rows as quote(). A stale lookup index must
    # never substitute its own participants for the current opening.
    if (not isinstance(queue, _Appointments) or not isinstance(bindings, Mapping)
            or any(type(key) is not int for key in bindings)):
        raise ValueError("unsupported seat wave")
    due = sorted((r for r in queue.runs if r.venue == 1), key=lambda r: r.first)
    idle = [r for r in queue.runs if r.venue != 1]
    if (len(due) != 25 or queue.individuals or
            any(r.size != 32 or not r.holes & 1 or
                r.first != due[0].first + 32*i or r.ticket != due[0].ticket + 32*i
                for i, r in enumerate(due)) or
            any(r.holes != 1 for r in due[:-1]) or
            sum(r.venue == 1 for r in queue.riders.values()) != 24 + bin(due[-1].holes).count("1") or
            any(bindings.get(r.first) is None or bindings[r.first] != bindings.get(due[0].first)
                for r in due)):
        raise ValueError("unsupported seat wave")

    # The rider at each masked position is live on the original ticket.
    # Thus the FIFO winner set is exactly one prefix, including promotions.
    # Keep original per-run fragments, rider ownership and decision order.
    decisions = []

    def owner(run):
        # A shuffled index can have exactly the right population and
        # valid rows while pointing the first seat at a later ticket.
        rider = queue.riders.get(run.first)
        if (rider is None or rider.cit != run.first or rider.ticket != run.ticket
                or rider.venue != 1 or not rider.pending):
            raise ValueError("unsupported seat wave")
        return rider

    def emit(run, winners):
        rider = owner(run)
        decisions.append((rider, bool(winners & 1)))
        ordinary = ((1 << run.size) - 1) & ~1
        accepted = winners & ordinary
        if accepted and accepted != ordinary:
            prefix, suffix = _cut(run, accepted.bit_length())
            decisions.extend(((prefix, True), (suffix, False)))
        else:
            decisions.append((run, bool(accepted)))

    # Only the boundary pair needs a 64-bit mask. A pair spanning the cutoff can
    # still split one run and must retain its additional operator.
    pairs = 0
    for i in range(0, 24, 2):
        left, right = due[i], due[i+1]
        available = seats - 32*i
        if 0 < available < 64:
            winners = (1 << available) - 1
            emit(left, winners & 0xffffffff)
            emit(right, winners >> 32)
        else:
            grant = available >= 64
            decisions.extend(((owner(left), grant), (left, grant),
                              (owner(right), grant), (right, grant)))
        pairs += 1
    tail = due[-1]
    winners = (1 << min(32, max(0, seats - 768))) - 1
    while tail.holes != 1:
        rest = tail.holes & ~1
        cut = (rest & -rest).bit_length() - 1
        prefix, tail = _cut(tail, cut)
        emit(prefix, winners & ((1 << cut) - 1))
        winners >>= cut
    emit(tail, winners)
    # Apply the unchanged spill and backing rules and keep the legacy
    # charge even for an empty unlink. Never rescue a rejected transition.
    staged, output, charge = queue._stage(idle, decisions)
    return SeatQuote(staged, output, max(0, seats - 800), charge, pairs)


class LifeLimitsTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        original = table(CAPACITY, "Campaign probe")[:-1]
        extra = table(CAPACITY, "Additional simultaneous action")[:-2]
        cls.probes = {int(row[0].split()[0][2:]): Load(*map(int, row[start:start+3]))
                      for rows, start in ((original, 3), (extra, 2)) for row in rows}
        cls.joint = total(cls.probes.values())

    def test_owner_contracts_and_two_independent_tables(self):
        self.assertEqual(sorted(self.probes), [*range(1, 7), *range(10, 17)])
        self.assertEqual(self.joint, Load(16, 49, 14))
        line, = (s for s in subsystem(24).splitlines() if "Exact Service Operator cap (" in s)
        self.assertEqual(numbers(line.split("operators/tick")[0]), list(dict.fromkeys(WS1.values())))
        gov = table(subsystem(25), "Canonical Pool 5 Slice")[0]
        self.assertEqual(numbers(gov[-1].split("CausalDeltaRing")[-1]), [512, 2048])
        self.assertIn("struct CausalDeltaEvent", subsystem(25))
        self.assertIn("8 B` `CausalDeltaEvent`", subsystem(25))
        hook, = (s for s in subsystem(35).splitlines() if s.startswith("| `WorldHookEventRing`"))
        slots, width, bank = numbers(hook.split("Fixed-size")[0])
        saved, body = numbers(hook.split("Persist up to")[1])[:2]
        self.assertEqual((slots - saved, saved, width, bank, body), (2, 14, 32, 512, 448))
        self.assertIn("Fourteen 128 B rows", subsystem(36))
        self.assertIn("Stage up to 1,792 B", subsystem(36))
        self.assertIn("commands keep a 32-record step-wide ceiling", subsystem(35))
        self.assertIn("Retain frozen limits", subsystem(40))
        self.assertIn("2..=4` on the wire", subsystem(25))
        self.assertEqual((self.joint.causal * 8, self.joint.hooks * 128,
                          self.joint.hooks * width), (392, 1792, 448))

    def test_weakest_peer_exact_limits_and_one_over_per_dimension(self):
        for count in range(1, 5):
            for peers in product(WS1, repeat=count):
                weakest = next(t for t in ("ML", "MH", "DL", "DH") if t in peers)
                ws, events = {"ML": (32, 15), "MH": (48, 15),
                              "DL": (80, 207), "DH": (80, 207)}[weakest]
                full = FUNDED._replace(other=Load(ws, events, 0), transient=2, drained=2)
                with self.subTest(peers=peers):
                    self.assertTrue(fits(peers, 12, self.joint, full))
                    for extra in (Load(ws+1, 0, 0), Load(0, events+1, 0), Load(0, 0, 1)):
                        self.assertFalse(fits(peers, 12, self.joint, FUNDED._replace(other=extra)))

    def test_frozen_desktop_replay_and_join(self):
        desktops = ("DH", "DL")
        for frozen, ws in ((("MC", 48), 32), (("MC", 64), 48)):
            for other, expected in ((Load(ws, 15, 0), True), (Load(ws+1, 0, 0), False),
                                    (Load(0, 16, 0), False)):
                cut = FUNDED._replace(other=other)
                self.assertTrue(fits(desktops, 12, self.joint, cut))  # fresh DA session
                self.assertEqual(fits(desktops, 12, self.joint, cut, frozen=frozen), expected)
        for frozen, joiner in ((("DA", 96), "MH"), (("MC", 64), "ML"), (("DA", 128), "DL")):
            self.assertFalse(fits(("DH", "DH", joiner), 12, ZERO, FUNDED, frozen=frozen))
        for bad in (None, ("DA", 96.0), ("MC", 65), ("unknown", 48)):
            self.assertFalse(fits(desktops, 12, ZERO, FUNDED, frozen=bad))

    def test_shared_script_credits_and_commands(self):
        # Four issuers share one D35 step quota even across a serial drain.
        # Here 16 commands require two records each. The 14 credits cover
        # this group's deferred events, leaving no credit for a BT2 reserve.
        for peers in (("DH", "DL", "MH", "ML"), ("DH", "DL", "DL", "DH")):
            full = FUNDED._replace(held=14, retiring=tuple(range(14)),
                                   commands=4*4*2, transient=2, drained=2)
            self.assertTrue(fits(peers, 12, self.joint, full))
            for bad in (full._replace(commands=33), full._replace(other=Load(0, 0, 1)),
                        full._replace(retiring=tuple(range(13)))):
                self.assertFalse(fits(peers, 12, self.joint, bad))

    def test_peak_wave_and_split_bookings(self):
        runs = sum((n + 1023) // 1024 for n in (25000, 75000))
        wave = (runs + 3) // 4
        busy = FUNDED._replace(other=Load(wave + wave + 1, 0, 0))
        self.assertEqual((runs, busy.other.ws1, busy.other.ws1 + self.joint.ws1), (99, 51, 67))
        self.assertFalse(fits(("MH", "DH"), 12, self.joint, busy))
        self.assertTrue(fits(("MH",), 12, total(self.probes[i] for i in range(1, 7)), busy))
        # A due callback, expiry or split after 32 same-step ML operations.
        extra = busy._replace(other=Load(32 + 1, 0, 0))
        self.assertFalse(fits(("ML",), 12, self.joint, extra))

    def test_simultaneous_masks_and_individual_spill(self):
        # 39 masks pinned elsewhere, 25 on this wave. A second exception
        # splits the last run, spilling the smaller fragment into individuals.
        for offset, expected in ((0, 51), (4, 55), (13, 64)):
            staged, decisions, seats, operators = _wave(offset).quote(25*32)
            self.assertEqual(sum(bool(r.holes) for r in staged.runs), 64)
            self.assertEqual((len(staged.individuals), seats), (offset, 0))
            self.assertEqual(operators, expected)
            self.assertEqual(len(decisions) + 1, operators)
            busy = FUNDED._replace(other=Load(operators, 0, 0))
            campaign = total(self.probes[i] for i in range(1, 7))
            self.assertEqual(fits(("DH", "MH"), 12, campaign, busy), offset == 0)
        with self.assertRaisesRegex(ValueError, "MH split admission"):
            _wave(14).quote(25*32)

        # With 41 pinned masks, the fully masked prefix spills. Its unlink
        # consumes an operator even though it adds no booking decision.
        staged, decisions, seats, operators = _wave(1, due=23).quote(23*32)
        self.assertEqual((len(staged.individuals), seats, len(decisions)), (1, 0, 47))
        self.assertEqual(operators, 49)
        naive = FUNDED._replace(other=Load(1 + len(decisions), 0, 0))
        actual = FUNDED._replace(other=Load(operators, 0, 0))
        self.assertTrue(fits(("MH",), 12, self.joint, naive))
        self.assertFalse(fits(("MH",), 12, self.joint, actual))

    def test_cancellations_keep_ticket_order_without_consuming_seats(self):
        run = _Run(1, 8, 10, holes=5)
        first, second = _Rider(1, 10, pending=False), _Rider(3, 12, pending=False)
        for riders in ((first, second), (second, first)):
            queue = _Appointments([run], riders, 18)
            _, decisions, left = queue.book(6)
            self.assertEqual(decisions, [(first, False), (second, False), (run, True)])
            self.assertEqual(left, 0)

    def test_empty_fragment_charge_crosses_venue_and_checkpoint(self):
        opening = _wave(1, due=23)
        for count in (14, 15):
            other = [_Rider(3000+i, opening.cursor+i, 3) for i in range(count)]
            occurrence = _Occurrence(_Appointments(opening.runs, opening.riders.values(),
                                                     opening.cursor+count, individuals=other))
            self.assertEqual(len(occurrence.publish(23*32)[0]), 47)
            saved = occurrence.checkpoint()
            self.assertEqual(saved[1], ((1, 49),))  # pool + 47 decisions + one unlink
            restored = _Occurrence.restore(saved)
            if count == 14:
                self.assertEqual(restored.publish(count, 3), ([(r, True) for r in other], 0))
            else:
                with self.assertRaisesRegex(ValueError, "MH occurrence admission"):
                    restored.publish(count, 3)
                self.assertEqual(restored.checkpoint(), saved)

    def test_conditional_prior_rejoins_at_every_seat_cut(self):
        # Separate openings assume independently funded earlier joins to the
        # same descriptor, with exact schedule, residuals and full state.
        # This checks booking equivalence only. No credit on the disjoint waves.
        def rejoined(source, first_count, offset):
            runs = list(source.runs)
            riders = source.riders.copy()
            joins = [(i, 0) for i in range(first_count)]
            if offset:
                joins.append((24, offset))
            for i, d in joins:
                run = runs[i]
                self.assertEqual(riders.pop(run.first+d), _Rider(run.first+d, run.ticket+d))
                runs[i] = run._replace(holes=run.holes & ~(1 << d))
            return _Appointments(runs, riders.values(), source.cursor)

        def check_fifo(queue, seats):
            _, decisions, remaining, cost = queue.quote(seats)
            actual = []
            for part, accepted in decisions:
                if isinstance(part, _Rider):
                    actual.append((part.ticket, part.cit, part.venue, part.pending, accepted))
                else:
                    actual.extend((part.ticket+d, part.first+d, part.venue, True, accepted)
                                  for d in range(part.size) if not (part.holes >> d) & 1)
            self.assertEqual(remaining, 0)
            self.assertEqual(actual, [(i, i+1, 1, True, i < seats) for i in range(800)])
            return cost

        for offset, baseline in ((0, {51: 51, 52: 750}), (4, {54: 26, 55: 79, 56: 696})):
            source = _wave(offset)
            for count, expected in ((0, baseline), (3, {48: 48, 49: 753}), (4, {47: 47, 48: 754})):
                queue = rejoined(source, count, offset) if count else source
                with self.subTest(offset=offset, first_rejoins=count):
                    costs = [check_fifo(queue, seats) for seats in range(801)]
                    self.assertEqual(costs[-1], 51 - count if count else 51 + offset)
                    self.assertEqual(Counter(costs), expected)
                    for cost in set(costs):
                        busy = FUNDED._replace(other=Load(cost, 0, 0))
                        self.assertEqual(fits(("MH",), 12, self.joint, busy), cost <= 48)

    def test_fixed_owners_and_all_pair_cutoffs(self):
        # No rejoin. Every pending rider remains individually charged.
        # One pool + 25 nonempty spans + at least 25 pending riders already
        # exceed MH before split and spill costs when the campaign is due.
        expected = {0: Counter({51: 51, 52: 750}), 4: Counter({54: 26, 55: 79, 56: 696})}
        for offset, counts in expected.items():
            queue = _wave(offset)
            opening = queue.checkpoint()
            due = [r for r in queue.by_id if r.venue == 1]
            bindings = {r.first: (12, 8, 3) for r in due}
            minimum = 1 + sum(r.size > bin(r.holes).count("1") for r in due)
            minimum += sum(r.venue == 1 for r in queue.riders.values())
            self.assertGreater(minimum + self.joint.ws1, WS1["MH"])
            observed = Counter()
            for seats in range(801):
                legacy, ordered, left, current = queue.quote(seats)
                proposal = paired_wave(queue, seats, bindings)
                self.assertEqual((proposal.decisions, proposal.left, proposal.current),
                                 (ordered, left, current))
                self.assertEqual(proposal.staged.checkpoint(), legacy.checkpoint())
                self.assertEqual(proposal.pairs, 12)
                self.assertGreaterEqual(current, minimum)
                observed[current] += 1
                # Same 16/49/14 liabilities. Retain every split, promotion,
                # unlink and seat pool. Charge a separate guard for the wave.
                for ops, allowed in ((current, False), (proposal.trial(2, 1), False),
                                     (proposal.trial(1, 1), True)):
                    cut = FUNDED._replace(other=Load(ops, 0, 0))
                    self.assertEqual(fits(("DH", "MH"), 12, self.joint, cut), allowed)
                    self.assertFalse(fits(("ML",), 12, self.joint, cut))
            self.assertEqual(observed, counts)
            self.assertEqual(queue.checkpoint(), opening)
            worst = max(observed)
            headroom = WS1["MH"] - self.joint.ws1 - (worst - 12)
            self.assertEqual(headroom, 8 if offset == 0 else 4)

    def test_pair_guards_reload_spill_and_ticket_carry(self):
        source = _wave(4)
        base = (1 << 32) - 31
        queue = _Appointments([r._replace(ticket=base+r.ticket) for r in reversed(source.runs)],
                              [r._replace(ticket=base+r.ticket) for r in source.riders.values()],
                              base + source.cursor)
        opening = queue.checkpoint()
        queue = _Appointments.restore(opening)
        bindings = {r.first: (12, 8, 3) for r in queue.by_id if r.venue == 1}
        for seats in (0, 1, 31, 32, 33, 771, 801):
            trial = paired_wave(queue, seats, bindings)
            staged, ordered, left, cost = queue.quote(seats)
            self.assertEqual((trial.staged.checkpoint(), trial.decisions, trial.left, trial.current),
                             (staged.checkpoint(), ordered, left, cost))
            for invalid in (0, -1, True, 1.0):
                with self.assertRaises(ValueError):
                    trial.trial(invalid, 1)
                with self.assertRaises(ValueError):
                    trial.trial(1, invalid)
        for invalid in ({}, {**bindings, 33: None}, {**bindings, 33: (12, 9, 3)}):
            with self.assertRaisesRegex(ValueError, "unsupported"):
                paired_wave(queue, 31, invalid)
        rider = queue.riders[33]
        for changed in (rider._replace(pending=False), rider._replace(venue=2)):
            other = _Appointments(queue.runs, {**queue.riders, 33: changed}.values(), queue.cursor)
            with self.assertRaisesRegex(ValueError, "unsupported"):
                paired_wave(other, 31, bindings)
        # An away rider and an incoming one preserve the venue count but
        # change two owners' tickets. The count alone is never a certificate.
        moved = {**queue.riders, 33: rider._replace(venue=2),
                 801: queue.riders[801]._replace(venue=1)}
        swap = _Appointments(queue.runs, moved.values(), queue.cursor)
        with self.assertRaisesRegex(ValueError, "unsupported"):
            paired_wave(swap, 31, bindings)
        # A legal ticket permutation can reverse two runs without changing
        # their IDs, predicates, hole bits or active riders.
        def reverse_ticket(row):
            if row.ticket == base:
                return row._replace(ticket=base+32)
            if row.ticket == base+32:
                return row._replace(ticket=base)
            return row

        permuted = _Appointments(map(reverse_ticket, queue.runs),
                                 map(reverse_ticket, queue.riders.values()), queue.cursor)
        with self.assertRaisesRegex(ValueError, "unsupported"):
            paired_wave(permuted, 31, bindings)
        short = _Appointments(queue.runs, queue.riders.values(), queue.cursor, individual_limit=67)
        with self.assertRaisesRegex(ValueError, "individual backing"):
            paired_wave(short, 800, bindings)
        self.assertEqual(queue.checkpoint(), opening)
        over = paired_wave(_wave(13), 800, bindings)
        self.assertEqual(over.trial(1, 1) + self.joint.ws1, 69)
        with self.assertRaisesRegex(ValueError, "split admission"):
            paired_wave(_wave(14), 800, bindings)

    def test_pair_rejects_misdirected_owner_and_aliased_bindings(self):
        queue = _wave(4)
        bindings = {r.first: (12, 8, 3) for r in queue.runs if r.venue == 1}
        for key, alias in ((1, True), (33, 33.0)):
            bad = bindings.copy()
            bad[alias] = bad.pop(key)
            with self.assertRaisesRegex(ValueError, "unsupported"):
                paired_wave(queue, 1, bad)
        # Both rows and tickets are valid. Even the staged backing checks
        # would pass because they rebuild the rider map from its values.
        for a, b in ((1, 33), (769, 773)):
            swapped = _wave(4)
            riders = swapped.riders
            riders[a], riders[b] = riders[b], riders[a]
            opening = riders.copy()
            with self.assertRaisesRegex(ValueError, "unsupported"):
                paired_wave(swapped, a, bindings)
            self.assertEqual(riders, opening)
        cancelled = queue.riders[773]._replace(pending=False)
        blocked = _Appointments(queue.runs, {**queue.riders, 773: cancelled}.values(), queue.cursor)
        with self.assertRaisesRegex(ValueError, "unsupported"):
            paired_wave(blocked, 800, bindings)

    def test_pair_spill_tie_uses_fifo_and_grants_each_owner_once(self):
        queue = _wave(4)
        bindings = {r.first: (12, 8, 3) for r in queue.runs if r.venue == 1}
        # Two fragments each own three ordinary seats at cutoff 776.
        # Keep the older one on the tie. One seat later the newer one wins.
        for seats, first in ((776, 773), (777, 769)):
            trial = paired_wave(queue, seats, bindings)
            self.assertEqual(trial.current, 56)
            self.assertEqual(sorted(trial.staged.individuals), list(range(first, first + 4)))
            decisions = []
            for row, accepted in trial.decisions:
                if isinstance(row, _Rider):
                    decisions.append((row.cit, accepted))
                else:
                    decisions.extend((row.first + d, accepted) for d in range(row.size)
                                     if not row.holes >> d & 1)
            self.assertEqual(decisions, [(cit, cit <= seats) for cit in range(1, 801)])

    def test_adjacent_windows_and_last_reader(self):
        windows = [total(self.probes[i] for i in ids) for ids in
                   ((1, 2, 10, 11, 12), (3, 4, 6, 13), (16,), (5, 14, 15))]
        self.assertEqual(windows, [(7, 20, 5), (6, 20, 7), (2, 4, 1), (1, 5, 1)])
        self.assertEqual(total(windows), self.joint)
        # Assume no confirmed discharge across the four windows. Operators
        # reset on a new step, outstanding credits and causal entries do not.
        held = FUNDED
        for at, group in enumerate(windows, 1):
            self.assertTrue(fits(("ML",), at, group, held))
            if at == 4:
                pending = held._replace(other=Load(0, 0, 1))
                self.assertFalse(fits(("ML",), at, group, pending))
            held = held._replace(held=held.held + group.hooks,
                                 last_use=held.last_use + (13,) * group.causal)
        self.assertEqual((held.held, len(held.last_use)), (14, 49))
        # A later joint occurrence needs all 14 old credits to retire and 34
        # of the 49 prior events released strictly before reuse on MC.
        for end in (11, 12, 13):
            old = held._replace(last_use=(13,) * 15 + (end,) * 34,
                                retiring=tuple(range(held.held)))
            self.assertEqual(fits(("ML",), 12, self.joint, old), end < 12)
            fanout = old._replace(other=Load(0, 1, 0))
            self.assertFalse(fits(("ML",), 12, self.joint, fanout))
        self.assertFalse(fits(("MH",), 12, self.joint, FUNDED._replace(last_use=(11,) * 65)))

    def test_atomic_turnover_and_transient_fence(self):
        def check(**changes):
            return fits(("DH",), 12, self.joint, FUNDED._replace(**changes))

        for held in range(15):
            paid = tuple(range(held))
            self.assertTrue(check(held=held, retiring=paid, transient=2, drained=2))
            self.assertFalse(check(held=held, retiring=paid, other=Load(0, 0, 1)))
            if held:
                self.assertFalse(check(held=held, retiring=paid[:-1]))
        self.assertFalse(check(held=15, retiring=tuple(range(15))))
        self.assertFalse(check(held=2, retiring=(0, 0)))
        self.assertFalse(check(held=1, retiring=(1,)))
        self.assertFalse(check(held=14, retiring=tuple(range(14)), staging=1791))
        self.assertFalse(check(transient=3, drained=3))
        self.assertFalse(check(transient=2, drained=1))

    def test_total_checks_individual_charges_before_combining(self):
        self.assertEqual(total(iter(((16, 0, 0), [0, 49, 14]))), self.joint)
        for rows in ((), (ZERO, (0, 0, 0, 1)), (Load(49, 0, 0), Load(-1, 0, 0))):
            with self.assertRaises(ValueError):
                total(rows)

    def test_unknown_or_invalid_inputs_never_grant_capacity(self):
        class Alias(str):
            pass

        self.assertFalse(fits(("ML",), 12, self.joint, FUNDED, frozen=(Alias("MC"), 48)))
        for peers in ((), ("ML", "unknown"), None, ("DH",) * 5):
            self.assertFalse(fits(peers, 12, self.joint, FUNDED))
        for field in Cut._fields:
            self.assertFalse(fits(("ML",), 12, self.joint, FUNDED._replace(**{field: None})))
        for values in ((), FUNDED[:-1], (*FUNDED, 0)):
            self.assertFalse(fits(("ML",), 12, self.joint, tuple.__new__(Cut, values)))
        for values in (ZERO[:-1], (*ZERO, 0)):
            bad = tuple.__new__(Load, values)
            self.assertFalse(fits(("ML",), 12, bad, FUNDED))
            self.assertFalse(fits(("ML",), 12, self.joint, FUNDED._replace(other=bad)))
        for value in (None, -1, True, 0.0):
            self.assertFalse(fits(("ML",), 12, self.joint, FUNDED._replace(last_use=(value,))))
            for name in Load._fields:
                bad = ZERO._replace(**{name: value})
                with self.assertRaises(ValueError):
                    total(iter((self.joint, bad)))
                self.assertFalse(fits(("ML",), 12, self.joint, FUNDED._replace(other=bad)))
                self.assertFalse(fits(("ML",), 12, bad, FUNDED))


if __name__ == "__main__":
    unittest.main()
