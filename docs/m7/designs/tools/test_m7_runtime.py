"""Reference traces for M7 clocks and correction. No engine or wall-clock dependency."""

from fractions import Fraction
import struct
from typing import NamedTuple, Optional
import unittest


D = 10**9
ONE = 10**18
MAX_TIME = 2**64 - 1


class Row(NamedTuple):
    movement: int = 0
    vote: Optional[int] = None


class State(NamedTuple):
    rate: int = 20
    phase: int = 0
    steps: int = 0
    position: int = 0

    def apply(self, row):
        step, phase = divmod(self.phase + self.rate, 20)
        rate = self.rate if row.vote is None else row.vote
        return State(rate, phase, self.steps + step, self.position + step * row.movement)


class Pump:
    """One remote axis, one-based controls, immediate reader ACKs after release."""

    def __init__(self, opening=State()):
        self.history = [(Row(), opening)]  # test oracle keeps every predecessor
        self.balance = self.paid = self.confirmed = 0
        self.released = []

    def run(self, elapsed_ns, actual, agreed, abort=None):
        self.balance += elapsed_ns * 60
        reserved = min(4, self.balance // D)
        head = self.paid
        attempts = []
        for tick in range(self.confirmed + 1, head + reserved + 1):
            previous, state = self.history[tick - 1]
            row = actual.get(tick, Row(previous.movement))
            if tick < len(self.history):
                if self.history[tick][0] == row:
                    continue
                del self.history[tick:]  # also invalidates dependent predictions
            if tick > agreed and (row.vote is not None or state.rate != 20):
                break
            if tick - len(self.released) > 8:
                break
            if tick <= head and len(attempts) == 8 - reserved:
                break
            attempts.append(tick)
            if tick == abort:
                break
            self.history.append((row, state.apply(row)))
            if tick > self.paid:
                self.balance -= D
                self.paid = tick

        assert agreed >= self.confirmed
        self.confirmed = min(agreed, len(self.history) - 1)
        # Only immutable confirmed receipts cross the reader boundary. An
        # unfinished correction beyond this prefix cannot block its release.
        start = len(self.released) + 1
        self.released.extend(self.history[start:min(start + 4, self.confirmed + 1)])
        return attempts


class Lead:
    """Whole 60 Hz periods. Counts relative to the current epoch's first row."""

    def __init__(self, delay):
        self.delay = self.captured = delay  # agreed startup neutral prefix
        self.paid = self.debt = self.skip = 0

    def lower_delay(self, new_delay):
        assert not self.skip and 0 <= new_delay < self.delay
        self.skip = max(0, self.captured - self.paid - new_delay)
        self.delay = new_delay

    def sample(self, periods, *, active=True, credit=True):
        # Coordinated suspension closes active accounting even when a peer
        # keeps sampling to refill its own credited lead.
        if active:
            self.debt += periods
            omit = min(periods, self.skip)
            self.skip -= omit
            periods -= omit
        if credit:
            self.captured += periods

    def execute(self, agreed=None):
        funded = max(0, self.captured - self.delay - self.paid)
        if agreed is not None:
            funded = min(funded, max(0, agreed - self.paid))
        count = min(4, funded, self.debt)
        self.paid += count
        self.debt -= count
        return count


class RuntimeTests(unittest.TestCase):
    def test_capture_only_hold_rebases_device_at_first_undelivered_sample(self):
        # A stateful stand-in for the logical mixer. The device may request
        # arbitrary frame counts. Only completed quanta may enter its carry.
        def render(requests):
            generated = delivered = physical = state = 0
            pcm, events, carry = [], [], []
            for frontier, demand in requests:
                while generated + 256 <= frontier:
                    for sample in range(generated, generated + 256):
                        if sample in (767, 768, 799, 800, 1536):
                            events.append((sample, sample - generated))
                        state = (3 * state + sample + 1) % 65521
                        carry.append((sample, state))
                    generated += 256
                ready = min(demand, len(carry))
                for logical, value in carry[:ready]:
                    self.assertEqual(logical, delivered)
                    pcm.append((physical, value))
                    delivered += 1
                    physical += 1
                del carry[:ready]
                physical += demand - ready  # device silence only
                if frontier == 800:
                    self.assertEqual(generated, 768)
                    self.assertEqual(events, [(767, 255)])
            return pcm, events, state

        live, triggers, final = render([(2048, 2048)])
        lead = Lead(1)
        lead.delay = 17
        lead.sample(16, active=False)
        self.assertEqual((lead.captured, lead.debt, lead.execute()), (17, 0, 0))
        hold = 16 * (48000 // 60)
        for old_carry in (0, 128):
            stalled, late, resumed = render([(800, 768 - old_carry), (800, hold),
                                             (1600, 768), (2048, 512)])
            self.assertEqual([v for _, v in stalled], [v for _, v in live])
            self.assertEqual((late, resumed), (triggers, final))
            self.assertEqual(late, [(767, 255), (768, 0), (799, 31), (800, 32), (1536, 0)])
            self.assertEqual(stalled[768][0], 768 + hold - old_carry)
            self.assertEqual(stalled[800][0], stalled[768][0] + 32)

    def test_retirement_is_logical_across_reader_lag_and_retry(self):
        # Two slots retire together. Their logical allocation order must not
        # depend on which physical generation is available at control 10.
        def trace(pins, strategy):
            occupants = [(10, 7), (10, 2)]  # exclusive retire control, generation
            receipts = []
            for tick in range(9, 13):
                while True:
                    slot = next((i for i, (end, _) in enumerate(occupants) if end <= tick), None)
                    if slot is None:
                        receipts.append((tick, "blocked"))
                        break
                    previous = occupants[slot]
                    held = (slot, previous[1]) in pins
                    if held and strategy == "drain":
                        pins.remove((slot, previous[1]))
                        continue  # pre-entry stall, same control
                    occupants[slot] = (tick + 3, previous[1] + 1)
                    if held and strategy == "retry":
                        occupants[slot] = previous  # no publication or ID burn
                        pins.remove((slot, previous[1]))
                        continue
                    # "copy" retains the old pin on independently charged backing.
                    receipts.append((tick, slot, *occupants[slot]))
                    break
            return receipts

        expected = [(9, "blocked"), (10, 0, 13, 8), (11, 1, 14, 3), (12, "blocked")]
        for pins in (set(), {(0, 7)}, {(1, 2)}, {(0, 7), (1, 2)}):
            for strategy in ("drain", "copy", "retry"):
                self.assertEqual(trace(pins.copy(), strategy), expected)

    def test_panel_deadline_depends_on_logged_cut_only(self):
        # First fully unsealed four-row group starts at live index 24. Two
        # controls at the same paused gameplay step straddle its boundary.
        before = struct.pack("<QHH", 24, 17, 1)
        saved = struct.pack("<HB", 17, 8)
        for local_skip in (0, 16):
            delay, allowance = struct.unpack("<HB", saved)
            deadlines = []
            for control in range(22, 26):
                if local_skip:
                    local_skip -= 1
                if control == 24:
                    target, previous, delay = struct.unpack("<QHH", before)
                    self.assertEqual((control, previous), (target, 17))
                deadlines.append(100 + 10 + delay + allowance)
            self.assertEqual(deadlines, [135, 135, 119, 119])

    def test_lead_reduction_with_partial_ack_group(self):
        for delay in range(17):
            # Counts relative to the first live row (no neutral prefix here).
            clock = Lead(17)
            clock.captured, clock.paid = 21, 4
            clock.lower_delay(delay)
            skipped = 17 - delay
            for period in range(1, skipped + 32):
                clock.sample(1)
                agreed = (clock.captured // 4) * 4
                clock.execute(agreed)
                self.assertEqual(clock.captured, 21 + max(0, period - skipped))
                self.assertEqual(clock.paid + clock.debt, 4 + period)
                self.assertLessEqual(clock.paid, agreed)
                self.assertGreaterEqual(clock.captured - clock.paid, delay)
                if delay == 1 and period in (17, 18, 19):
                    self.assertEqual(clock.paid, {17: 20, 18: 20, 19: 23}[period])
            self.assertGreater(clock.paid, 32)

    def test_last_complete_group_can_drain_at_rollover(self):
        for delay in (14, 17):
            clock = Lead(delay)
            # Highest whole group after startup, all agreed but the last D
            # controls still await wall time. Sampling a successor would wrap.
            clock.captured += 4 * ((2**32 - delay) // 4)
            clock.paid = clock.captured - delay
            self.assertGreater(clock.captured + 4, 2**32)
            self.assertLessEqual(clock.captured, 2**32)
            for remaining in reversed(range(delay)):
                clock.sample(1, credit=False)
                self.assertEqual(clock.execute(), 0)  # fixed lead deadlocks
                clock.delay = remaining
                self.assertEqual(clock.execute(), 1)
            self.assertEqual((clock.paid, clock.debt), (clock.captured, 0))

    def test_rekey_credit_loss_and_delay_change(self):
        clock = Lead(14)
        clock.sample(8)
        self.assertEqual(clock.execute(), 4)
        # Rebind after the first two paid controls. Discard uncertified input
        # only. Two already-paid replacements must not be charged a second time.
        clock.paid -= 2
        clock.captured = 0
        clock.delay = 17
        for periods in (3, 7, 9):
            clock.sample(60, active=False, credit=False)
            clock.sample(periods, active=False)
            self.assertEqual(clock.execute(), 0)
            self.assertEqual(clock.debt, 4)
        self.assertEqual(clock.captured - clock.paid, 17)
        clock.sample(4, active=False)  # prefill against existing debt
        self.assertEqual(clock.execute(), 4)
        self.assertEqual((clock.paid, clock.debt), (6, 0))
        # Decrease by three without deleting rows, then sample and step at 60 Hz.
        clock.lower_delay(14)
        clock.sample(3)
        self.assertEqual(clock.execute(), 3)
        for _ in range(60):
            clock.sample(1)
            self.assertEqual(clock.execute(), 1)
            self.assertEqual(clock.captured - clock.paid, 14)
        self.assertEqual(clock.paid + 2, 8 + 3 + 60)

    def test_no_snap_no_drop(self):
        p = Pump()
        rows = dict.fromkeys(range(1, 61), Row(1))
        self.assertEqual(p.run(16_666_666, rows, 60), [])
        self.assertEqual(p.run(1, rows, 60), [1])
        self.assertEqual(p.run(100_000_000, rows, 60), [2, 3, 4, 5])
        self.assertEqual(p.balance, 2 * D + 20)
        self.assertEqual(p.run(0, rows, 60), [6, 7])
        # Drain an interval much longer than the legacy frame clamp.
        for dt in [883_333_333] + [0] * 13:
            self.assertLessEqual(len(p.run(dt, rows, 60)), 4)
            self.assertEqual(p.paid * D + p.balance, 60 * D)
        self.assertEqual(p.released[-1][1], State(20, 0, 60, 60))

    def test_same_released_history_across_stalls(self):
        votes = {4: 1, 23: 0, 31: 1, 32: 20}
        rows = {i: Row(i, votes.get(i)) for i in range(1, 61)}
        # Controls 5..23 earn 19 twentieths. Control 32 earns the last one.
        moving = [1, 2, 3, 4] + list(range(32, 61))
        expected = [sum(t for t in moving if t <= i) for i in rows]
        for frames, lag in (([10] * 100, 0), ([100] * 10, 2), ([0, 320, 0, 680], 6)):
            p = Pump()
            elapsed = 0
            for frame, ms in enumerate(frames + [0] * 32):
                elapsed += ms
                agreed = 4 * min(15, max(0, frame - lag))
                old = len(p.released)
                attempts = p.run(ms * 10**6, {i: rows[i] for i in range(1, agreed + 1)}, agreed)
                self.assertLessEqual(len(attempts), 8)
                self.assertLessEqual(len(p.released) - old, 4)
                self.assertLessEqual(len(p.released), p.confirmed)
                self.assertLessEqual(p.confirmed, agreed)
                self.assertLessEqual(p.paid - len(p.released), 8)
                self.assertEqual(p.paid + Fraction(p.balance, D), Fraction(elapsed * 60, 1000))
            self.assertEqual([s.position for _, s in p.released], expected)

    def test_paid_suffix_replaced_by_paused_controls(self):
        p = Pump()
        p.run(133_333_334, {}, 0)
        p.run(0, {}, 0)
        self.assertEqual(p.history[-1][1].steps, 8)
        rows = {i: Row(i) for i in range(1, 13)}
        rows[1], rows[8] = Row(1, 0), Row(8, 20)
        # Four new reservations leave four attempts for an eight-tick repair.
        self.assertEqual(p.run(100_000_000, rows, 4), [1, 2, 3, 4])
        for _ in range(5):
            self.assertEqual(p.run(100_000_000, rows, 4), [])  # waiting for ACK
            self.assertEqual((p.confirmed, p.paid, len(p.released)), (4, 8, 4))
            self.assertEqual(p.released, p.history[1:5])
        self.assertEqual(p.run(0, rows, 12, abort=6), [5, 6])
        self.assertEqual((p.balance, len(p.released)), (36 * D + 40, 5))
        self.assertEqual(p.run(0, rows, 12, abort=9), [6, 7, 8, 9])
        self.assertEqual((p.paid, len(p.released)), (8, 8))
        self.assertEqual(p.run(0, rows, 12), [9, 10, 11, 12])
        self.assertEqual(p.balance, 32 * D + 40)
        # Only the opening play row and the four post-resume rows move.
        self.assertEqual([r for r, _ in p.released], list(rows.values()))
        self.assertEqual([s.position for _, s in p.released], [1] * 8 + [10, 20, 31, 43])

    def test_late_neutral_restarts_partial_repair(self):
        p = Pump()
        p.run(200_000_000, {}, 0)
        p.run(0, {}, 0)
        rows = {1: Row(3)}
        self.assertEqual(p.run(0, rows, 0), [1, 2, 3, 4])
        rows[3] = Row()  # changes both a rebuilt input and the prediction base
        self.assertEqual(p.run(0, rows, 0), [3, 4, 5, 6])
        rows[8] = Row(2)  # still ahead of the cursor
        self.assertEqual(p.run(0, rows, 0), [7, 8])
        rows[2] = Row(3)
        rows.update(dict.fromkeys(range(4, 8), Row()))
        self.assertEqual(p.run(0, rows, 8), [])  # exact match, no free receipts
        self.assertEqual((p.confirmed, len(p.released), p.balance), (8, 4, 4 * D))
        self.assertEqual(p.history[-1][1].position, sum(r.movement for r in rows.values()))

    def test_last_peer_ack_releases_matching_inputs_and_opens_barrier_once(self):
        rows = {i: Row(i) for i in range(1, 4)}
        rows[4] = Row(vote=0)
        for laggard in range(3):
            with self.subTest(laggard=laggard):
                p = Pump()
                prefixes = [4, 4, 4]
                prefixes[laggard] = 0

                def pump(elapsed_ns=0):
                    # All controls are locally authenticated from the first call.
                    return p.run(elapsed_ns, rows, min(len(rows), *prefixes))

                self.assertEqual(pump(66_666_667), [1, 2, 3])
                self.assertEqual(pump(), [])
                self.assertEqual((p.confirmed, p.released, p.paid, p.balance),
                                 (0, [], 3, D + 20))
                prefixes[laggard] = 4
                self.assertEqual(pump(), [4])
                self.assertEqual(pump(), [])
                self.assertEqual((p.confirmed, p.paid, p.balance), (4, 4, 20))
                self.assertEqual([row for row, _ in p.released], list(rows.values()))
                self.assertEqual(p.released[-1][1], State(0, 0, 4, 6))

    def test_slow_motion_ack_and_checkpoint(self):
        p = Pump(State(rate=1))
        rows = {i: Row(i) for i in range(1, 25)}
        rows[19], rows[22] = Row(19, 0), Row(22, 1)
        self.assertEqual(p.run(400_000_000, rows, 0), [])
        for i in range(5):
            p.run(0, rows, 24)
            self.assertEqual(len(p.released), 4 * (i + 1))
        checkpoint = p.released[-1][1]
        self.assertEqual(checkpoint, State(0, 19, 0, 0))
        p.run(0, rows, 24)
        restored = Pump(State(*struct.unpack("<BBQq", struct.pack("<BBQq", *checkpoint))))
        restored.run(66_666_667, {i - 20: rows[i] for i in range(21, 25)}, 4)
        self.assertEqual(restored.released, p.released[20:])
        self.assertEqual([s.position for _, s in restored.released], [0, 0, 23, 23])
        self.assertEqual(p.released[-1][1].phase, 1)

    def test_display_phase_on_delayed_release(self):
        pair, phase = None, 0

        def display(ns, endpoints, paused=False):
            nonlocal pair, phase
            if pair != endpoints:
                pair, phase = endpoints, 0
            if not paused:
                hint, = struct.unpack("<f", struct.pack("<f", ns * 60 % D / D))
                phase = max(phase, min(hint, 1 - 2**-24))
            return pair[0] + phase * (pair[1] - pair[0])

        self.assertEqual(display(12_500_000, (2, 3)), 2.75)
        self.assertEqual(display(16_000_000, (2, 3), paused=True), 2.75)
        self.assertEqual(display(17_000_000, (2, 3)), 2.75)  # wrapped hint
        self.assertEqual(display(33_333_333, (2, 3)), 3 - 2**-24)
        self.assertEqual(display(37_500_000, (3, 4)), 3.25)
        self.assertEqual(display(40_000_000, (1, 1)), 1)  # cut


def advance(clock, world, local, volumes):
    now, remainder, low, hitstop = clock
    if hitstop:
        return (now, remainder, low, hitstop - int(world != 0)), 0
    factor = min(10**27, world * local // ONE)
    total = 256 * remainder + low + 1000 * factor * min(volumes, default=256)
    delta, carry = divmod(total, 256 * ONE)
    end = min(MAX_TIME, now + delta)
    return (end, *divmod(carry, 256), 0), end // 1000 - now // 1000


class ActorTests(unittest.TestCase):
    def test_counter_scale_and_crossings(self):
        start = (950, 42, 0, 0)
        slow = ONE // 5
        self.assertEqual(advance(start, slow, ONE, [512]), ((1350, 42, 0, 0), 1))
        self.assertEqual(advance(start, slow, 5 * ONE, [512]), ((2950, 42, 0, 0), 2))
        near_end = (MAX_TIME - 1, 0, 0, 0)
        self.assertEqual(advance(near_end, ONE, ONE, [512]), ((MAX_TIME, 0, 0, 0), 0))

    def test_fraction_survives_exit_save_and_freeze(self):
        # Six scales of 1001 per mille. Rates 1 and 255 sum to a full Q8 step.
        stack = 1001**3 * 10**9
        opening = (-1000 * 1001**6) % ONE
        exact = Fraction(opening, ONE)
        clock = (0, opening, 0, 0)
        for q in (1, 256, 255):
            if q == 255:
                self.assertNotEqual(clock[2], 0)
                saved = struct.pack("<QQBH", *clock)
                clock = struct.unpack("<QQBH", saved)
                stopped = (*clock[:3], 1)
                self.assertEqual(advance(stopped, 0, ONE, []), (stopped, 0))
                self.assertEqual(advance(stopped, ONE, ONE, [0]), (clock, 0))
                self.assertEqual(advance(clock, ONE, ONE, [512, 0]), (clock, 0))
            scale = ONE if q == 256 else stack
            clock, _ = advance(clock, scale, scale, [] if q == 256 else [512, q])
            exact += 1000 if q == 256 else Fraction(1001, 1000)**6 * 1000 * Fraction(q, 256)
            self.assertEqual(clock[0] + Fraction(clock[1], ONE) + Fraction(clock[2], 256 * ONE), exact)
        self.assertEqual(clock[:3], (2007, 0, 0))


if __name__ == "__main__":
    unittest.main()
