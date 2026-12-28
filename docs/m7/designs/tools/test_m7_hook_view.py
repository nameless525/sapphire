"""D24/D32/D35 scalar dispatch fixture. One venue, one hit crossing, one guest.

Use the district and booking oracles. Model immutable pins and observable
adapter reads. VM execution, memory ordering and save codecs are out of scope.
"""
from dataclasses import dataclass, replace
from struct import Struct
import unittest

if __package__:
    from .experiments.world import _Appointments, _Occurrence, _Rider
    from .test_m7_district_clocks import HOUR, Q, Sweep
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments.world import _Appointments, _Occurrence, _Rider
    from test_m7_district_clocks import HOUR, Q, Sweep


HOT = Struct("<QQqII4Q")
MINUTE = HOUR // 60


@dataclass(frozen=True)
class State:
    grid: Sweep
    booking: tuple
    due: int
    tick: int
    control: int
    occupants: tuple = (3,)  # two seats, public count, private occupant IDs
    health: int = 55
    board: tuple = (0,) * 6


def opening(hour=1, *, pending=True, lead=Q, rider=7):
    # The first cut can affect G2 only. G0 and G1 have identical row bytes.
    due = hour * HOUR
    grid, _ = Sweep(2).advance(due - lead, [(1, 0, 7)], private=300)
    riders = [_Rider(rider, 1, pending=pending)]
    queue = _Occurrence(_Appointments([], [], 2, individuals=riders))
    tick = grid.now // Q  # 1x prefix and four earlier no-carry controls
    return State(grid, queue.checkpoint(), due, tick, tick + 4)


def resolve(state):
    """S1. One phase crossing at 45, then a second hit in the same phase."""
    event = state.health - 10
    folded = replace(state, health=event - 5, tick=state.tick + 1,
                     control=state.control + 1)
    return event, folded


def service(state, elapsed):
    """S3. Flip before same-instant service. Keep both private until close."""
    grid, _ = state.grid.advance(state.grid.now + elapsed)
    queue = _Occurrence.restore(state.booking)
    present = state.occupants
    if state.grid.now < state.due <= grid.now:
        decisions, _ = queue.publish(2 - len(present))
        present += tuple(r.cit for r, accepted in decisions if accepted)
    return replace(state, grid=grid, booking=queue.checkpoint(), occupants=present)


@dataclass(frozen=True)
class Pin:
    branch: int
    event: int
    combat: State
    world: State
    ready: bool = False

    @property
    def generation(self):
        return self.world.grid.now // HOUR

    def complete(self, elapsed):
        if self.ready:
            raise ValueError("duplicate service")
        return replace(self, world=service(self.combat, elapsed), ready=True)

    def require_ready(self):
        if not self.ready:
            raise ValueError("ws1_ready")

    def project(self):
        # Public aggregate and an independently disclosed citizen 7.
        return Facts(self.event, self.combat.health, self.world.grid.now // MINUTE,
                     self.world.grid.visible[0], len(self.world.occupants),
                     7 in self.world.occupants)


@dataclass(frozen=True)
class Facts:
    event: int
    actor: int
    minute: int
    district: int
    count: int
    arrived: bool


# One atomic Luau group per declaration. The body only increments its
# assigned board cell. No later command validator ever sees the predicate.
RULES = (
    (("event", "actor"), lambda f: f.event == 45 and f.actor == 40),
    (("count",), lambda f: f.count < 2),
    (("count",), lambda f: f.count == 2),
    (("minute",), lambda f: f.minute >= 60),
    (("district",), lambda f: f.district == 7),
    (("event", "actor", "minute", "district", "count", "arrived"),
     lambda f: (f.event == 45 and f.actor == 40 and f.minute >= 60 and
                f.district == 0 and f.count == 2 and f.arrived)),
)


def gather(pin):
    facts = pin.project()
    return tuple(test(facts) for _, test in RULES)


# Build from the signed read sets once at bind, independent of observed matches.
SEALED = tuple(set(reads) <= {"event", "actor"} for reads, _ in RULES)


def refresh(before, guesses, acquired):
    acquired.require_ready()
    if (before.combat is not acquired.combat or before.branch != acquired.branch
            or before.event != acquired.event):
        raise ValueError("foreign S2 work")
    if len(guesses) != len(RULES) or any(type(v) is not bool for v in guesses):
        raise ValueError("incomplete S2 candidate set")
    # Proof for this fixture: only the two S1 columns survive the barrier.
    # Walk every original slot, including misses. No speculative effects.
    facts = acquired.project()
    return tuple(guesses[i] if SEALED[i] else test(facts) for i, (_, test) in enumerate(RULES))


class Guest:
    """One host invocation. Object identity stands for a unique private lease."""

    def __init__(self, pin):
        pin.require_ready()
        self.pin = pin
        self.pending = None
        state = pin.world
        self.batch = (1, state.tick & 0xffffffff)
        self.hot = HOT.pack(state.tick, state.control, state.grid.now // MINUTE,
                            0, self.batch[1], 0, 0, 0, 0)
        self.target = pin.combat.health

    def check(self, active):
        if active is None or active is not self.pin:
            self.pin = self.pending = None
            raise ValueError("invalid lease")

    def evaluate(self, active, board):
        self.check(active)
        if len(board) != len(RULES) or self.pending is not None:
            self.pin = self.pending = None
            raise ValueError("incomplete or duplicate batch")
        # Project abi_eval_batch separately from the Luau column gather.
        state = active.world
        facts = Facts(active.event, self.target, HOT.unpack(self.hot)[2],
                      state.grid.visible[0], len(state.occupants), 7 in state.occupants)
        # Typed Save.board reads see the accepted Luau prefix. The guest
        # stages one additional increment per matching rule as a single batch.
        self.pending = tuple(value + test(facts) for value, (_, test) in zip(board, RULES))
        return facts

    def publish(self, active):
        self.check(active)
        if self.pending is None:
            self.pin = None
            raise ValueError("missing batch")
        result = self.pending
        self.pin = self.pending = None
        return result


def step(state, *, projected, elapsed=Q, branch=1):
    event, combat = resolve(state)
    before = Pin(branch, event, combat, combat)
    if projected:
        guesses = gather(before)
    acquired = before.complete(elapsed)
    acquired.require_ready()
    if projected:
        slots = refresh(before, guesses, acquired)
    else:
        slots = gather(acquired)
    # Publish S1 once. A later 4a effect changes live HP but cannot alter
    # the pinned event or Actor.health seen by either 4b adapter.
    live = replace(acquired.world, health=combat.health - 1)
    board = tuple(old + match for old, match in zip(live.board, slots))
    guest = Guest(acquired)
    facts = guest.evaluate(acquired, board)
    result = guest.publish(acquired)
    trace = (slots, board, guest.hot, guest.batch, facts)
    return replace(live, board=result), trace


class HookViewTests(unittest.TestCase):
    def compare(self, start, elapsed=Q):
        serial = step(start, projected=False, elapsed=elapsed)
        self.assertEqual(step(start, projected=True, elapsed=elapsed), serial)
        return serial

    def test_last_seat_exact_hour_and_unguarded_board_write(self):
        start = opening()
        event, combat = resolve(start)
        before = Pin(1, event, combat, combat)
        after = before.complete(Q)
        self.assertEqual((before.generation, after.generation), (0, 1))
        self.assertEqual(before.project(), Facts(45, 40, 59, 0, 1, False))
        self.assertEqual(after.project(), Facts(45, 40, 60, 0, 2, True))
        stale = gather(before)
        self.assertEqual(stale, (True, True, False, False, False, False))
        final, (slots, board, hot, batch, facts) = self.compare(start)
        self.assertEqual(final.grid.now, HOUR)
        self.assertEqual((final.health, final.occupants), (39, (3, 7)))
        self.assertEqual(slots, (True, False, True, True, False, True))
        self.assertEqual(board, (1, 0, 1, 1, 0, 1))
        self.assertEqual(final.board, (2, 0, 2, 2, 0, 2))
        self.assertEqual(facts, after.project())
        self.assertEqual((len(hot), HOT.unpack(hot)[:5], batch),
                         (64, (216000, 216004, 60, 0, 216000), (1, 216000)))
        # Negative control: a fresh guest cannot repair stale Luau writes
        # or recover slots lost by pruning only the S2 negatives.
        guest = Guest(after)
        guest.evaluate(after, tuple(map(int, stale)))
        corrupt = guest.publish(after)
        self.assertEqual(corrupt, (2, 1, 1, 1, 0, 1))
        self.assertNotEqual(corrupt, final.board)

    def test_changed_generation_and_interrupted_preview(self):
        final, trace = self.compare(opening(2))
        self.assertEqual(trace[-1], Facts(45, 40, 120, 7, 2, True))
        self.assertEqual(final.board, (2, 0, 2, 2, 2, 0))
        # Preview at 6x reaches the hour. An interrupt leaves baseline 1x.
        start = opening(lead=6 * Q)
        uninterrupted, _ = self.compare(start, 6 * Q)
        stopped, trace = self.compare(start)
        self.assertEqual(trace[-1], Facts(45, 40, 59, 0, 1, False))
        self.assertEqual(stopped.booking, start.booking)
        self.assertEqual(stopped.board, (2, 2, 0, 0, 0, 0))
        self.assertEqual(uninterrupted.occupants, (3, 7))

    def test_restore_branch_and_same_public_header(self):
        start = opening()
        saved = replace(start, booking=_Occurrence.restore(start.booking).checkpoint())
        final, trace = self.compare(start)
        self.assertEqual(step(saved, projected=True, branch=2), (final, trace))
        with self.assertRaisesRegex(ValueError, "already served"):
            _Occurrence.restore(final.booking).publish(1)
        cancelled, replay = self.compare(opening(pending=False))
        self.assertEqual(trace[2:4], replay[2:4])
        self.assertEqual(cancelled.board, (2, 2, 0, 2, 0, 0))
        # Same count and district. Only citizen 7's arrival differs publicly.
        other, moved = self.compare(opening(rider=8))
        self.assertEqual(trace[2:4], moved[2:4])
        self.assertEqual(moved[-1], replace(trace[-1], arrived=False))
        self.assertEqual(other.board, (2, 0, 2, 2, 0, 0))
        # A private-only change affects neither public adapter nor board.
        hidden, visible = self.compare(replace(start, occupants=(9,)))
        self.assertNotEqual(hidden.occupants, final.occupants)
        self.assertEqual((visible, hidden.board), (trace, final.board))

    def test_partial_projection_and_duplicate_submission_cancel_the_lease(self):
        event, combat = resolve(opening())
        before = Pin(1, event, combat, combat)
        acquired = before.complete(Q)
        guesses = gather(before)
        for bad in (guesses[:-1], guesses + (False,), (1,) + guesses[1:]):
            self.assertRaisesRegex(ValueError, "candidate", refresh, before, bad, acquired)
        for board in (combat.board[:-1], combat.board + (0,), combat.board):
            guest = Guest(acquired)
            if board == combat.board:
                guest.evaluate(acquired, board)
            self.assertRaisesRegex(ValueError, "batch", guest.evaluate, acquired, board)
            self.assertRaisesRegex(ValueError, "lease", guest.publish, acquired)
        guest = Guest(acquired)
        self.assertRaisesRegex(ValueError, "missing", guest.publish, acquired)
        self.assertRaisesRegex(ValueError, "lease", guest.evaluate, acquired, combat.board)

    def test_stale_import_and_late_submission(self):
        # Inject a wrap at the adapter boundary independently of calendar age.
        event, combat = resolve(replace(opening(), tick=2**32 - 1, control=2**32 + 3))
        before = Pin(1, event, combat, combat)
        after = before.complete(Q)
        restored = replace(after, branch=2)
        with self.assertRaisesRegex(ValueError, "ws1_ready"):
            Guest(before)
        with self.assertRaisesRegex(ValueError, "ws1_ready"):
            refresh(before, gather(before), before)
        with self.assertRaisesRegex(ValueError, "foreign"):
            refresh(before, gather(before), restored)
        for stale in (restored, replace(after)):
            guest = Guest(stale)
            self.assertEqual(guest.batch, Guest(after).batch)
            with self.assertRaisesRegex(ValueError, "lease"):
                guest.evaluate(after, combat.board)
            guest = Guest(stale)
            guest.evaluate(stale, combat.board)
            with self.assertRaisesRegex(ValueError, "lease"):
                guest.publish(after)
            self.assertIsNone(guest.pending)
        fresh = Guest(after)
        self.assertEqual((HOT.unpack(fresh.hot)[3:5], fresh.batch), ((0, 0), (1, 0)))
        fresh.evaluate(after, combat.board)
        fresh.publish(after)
        with self.assertRaisesRegex(ValueError, "lease"):
            fresh.publish(after)


if __name__ == "__main__":
    unittest.main()
