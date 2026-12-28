"""D37 timed neutral choice through D11 cutoffs and D40 confirmed lockstep.

One mid-run epoch t = c0 = 100. The menu opens on control and gameplay
step 100. Assume valid ownership, a direct native binding and prepaid bytes.
These traces model input opportunity. Human reaction and network service
guarantees require separate bounds.
"""
from itertools import product
import unittest

if __package__:
    from .test_m7_dialogue_normal import ASK, LIT, PENDING, Ward
    from .test_m7_runtime import Lead
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_dialogue_normal import ASK, LIT, PENDING, Ward
    from test_m7_runtime import Lead


OPEN, MINIMUM, DURATION, ALLOWANCE = 100, 6, 10, 8


def deadline(delay):
    if type(delay) is not int:
        raise ValueError("invalid delay")
    span = DURATION + delay + ALLOWANCE
    if delay < 0 or span > 65535 or OPEN + span >= 2**64:
        raise ValueError("deadline overflow")
    return OPEN + span


def admits(horizon, *, delay=1, reserve=ALLOWANCE):
    """Joint worst-case H beyond first eligible control through the last
    unavailable row. Require one fresh row and any additional promised margin.
    A missing finite proof fails admission. Never use the live local depth.
    """
    return (type(horizon) is int and horizon >= 0 and type(reserve) is int and reserve >= 0 and
            OPEN + MINIMUM + horizon + 1 + reserve <= deadline(delay))


class Menu(Ward):
    """Ward Guide ASK variant with a six-step reading minimum."""

    def __init__(self, delay):
        super().__init__()
        self.at = self.at._replace(node=ASK)
        self.first, self.control = OPEN, OPEN + 1
        self.opened = self.gameplay = OPEN
        self.deadline = deadline(delay)

    def release(self, slot):
        if self.at.node == ASK and self.gameplay - self.opened < MINIMUM:
            return ()
        return super().release(slot)


class Session:
    def __init__(self, delay=1):
        self.opening_delay = delay
        self.clock = Lead(delay)
        self.clock.captured = 0  # no neutral prefix at a mid-run cut
        self.rows, self.receipts, self.outcomes = [], [], []
        self.buttons, self.edge, self.held = (), None, False
        self.menu = Menu(delay)
        self.capture(delay, active=False)  # real samples during priming

    def propose_increase(self, delay, proven_horizon):
        # One agreed change at the next unsealed group. This fixture has
        # one possible open panel and all senders at the same group boundary.
        if type(delay) is not int or self.clock.delay >= delay or len(self.rows) % 4:
            raise ValueError("delay boundary")
        if (not admits(proven_horizon, delay=self.opening_delay)
                or proven_horizon < delay):
            return "defer"
        self.clock.delay = delay
        self.capture(max(0, self.clock.paid + delay - len(self.rows)), active=False)
        return "bound"

    def report(self, down):
        if down and not self.held and self.buttons and self.edge is None:
            self.edge = self.buttons[0]
        self.held = down

    def capture(self, periods=1, *, active=True, credit=True):
        for _ in range(periods):
            edge, self.edge = self.edge, None  # expires even on a skipped cutoff
            self.clock.sample(1, active=active, credit=credit)
            if self.clock.captured > len(self.rows):
                self.rows.append(edge if edge in self.buttons else None)

    def pump(self, *, gap=0, release=True, rates=None):
        # Prefix ACK only for complete groups. No prediction or render callback.
        agreed = max(0, len(self.rows) - gap) // 4 * 4
        first = self.clock.paid
        # Bound execution before spending debt. A stopped reader keeps all
        # earlier rows and the next unpaid command, including its edge.
        limit = min(agreed, first + 8 - len(self.receipts),
                    self.clock.captured - self.clock.delay, first + self.clock.debt, first + 4)
        for i in range(first, limit):
            if i:  # control 100 creates the menu
                assert self.menu.control == OPEN + i
                edge = self.rows[i]
                results = self.menu.step(*(() if edge is None else (edge,)),
                                         rate=(rates or {}).get(OPEN + i, 20))
                self.outcomes.extend((OPEN + i, result) for result in results)
            self.receipts.append(self.menu.release(self.menu.owner))
            # Charge only the command just accepted. A later invalid rate
            # must not retire this command's unpaid suffix.
            paid = self.clock.execute(i + 1)
            assert paid == 1
        if release:
            for buttons in self.receipts[:4]:
                self.buttons = buttons
            del self.receipts[:4]
        return self.clock.paid - first

    def through(self, control, **options):
        for _ in range(64):
            if OPEN + self.clock.paid > control:
                return
            self.capture()
            self.pump(**options)
        raise AssertionError("no progress")


class NarrativeCapture(unittest.TestCase):
    def test_bad_later_rate_never_spends_the_unexecuted_suffix(self):
        s = Session()
        s.capture(7)
        with self.assertRaises(ValueError):
            s.pump(rates={102: True})
        self.assertEqual((s.clock.paid, s.clock.debt, s.menu.control, len(s.receipts)),
                         (2, 5, 102, 2))
        self.assertEqual((s.pump(), s.pump()), (4, 1))
        self.assertEqual((s.clock.paid, s.clock.debt, s.menu.control, len(s.receipts)),
                         (7, 0, 107, 0))

    def test_backpressure_preserves_debt_commands_and_original_deadline(self):
        s = Session()
        s.through(106)
        s.report(True)
        s.capture(16)
        self.assertEqual([s.pump(release=False) for _ in range(2)], [4, 4])
        frozen = s.clock.paid, s.clock.debt, s.menu.control, tuple(s.receipts)
        self.assertEqual(s.pump(release=False), 0)
        self.assertEqual((s.clock.paid, s.clock.debt, s.menu.control, tuple(s.receipts)), frozen)
        self.assertEqual((s.pump(), s.pump(), s.pump()), (0, 4, 4))
        self.assertEqual((s.clock.debt, len(s.receipts)), (0, 4))
        self.assertEqual(s.menu.events, [(108, LIT)])
        self.assertEqual(s.outcomes, [(108, "commit")])
        for invalid in (True, 0.5, -1, 65518):
            self.assertRaises(ValueError, deadline, invalid)
        for invalid in (True, 1.5, -1, None):
            self.assertFalse(admits(invalid))
            self.assertFalse(admits(0, reserve=invalid))

    def test_increase_before_first_eligible_release(self):
        s = Session()
        s.through(100)
        self.assertEqual((s.clock.paid, len(s.rows), s.menu.deadline), (3, 4, 119))
        # First unsealed group starts at 104. A profile permitting this
        # increase fails even with zero reserve. Defer before binding/sealing.
        self.assertFalse(admits(17, reserve=0))
        self.assertEqual(s.propose_increase(17, 17), "defer")
        self.assertEqual(s.propose_increase(3, None), "defer")
        self.assertTrue(admits(17, delay=17))
        self.assertEqual((s.clock.delay, s.menu.deadline, len(s.rows)), (1, 119, 4))

        # Counterfactual unsafe transition. Transport primes the higher floor
        # before the next debit. The panel keeps its opening logical delay.
        s.clock.delay = 17
        s.capture(16, active=False)
        self.assertEqual((s.pump(), s.clock.debt), (0, 0))
        s.through(105)
        self.assertFalse(s.buttons)
        s.through(106)
        self.assertEqual((s.clock.paid, len(s.rows), s.buttons[0].deadline), (7, 24, 119))
        s.report(True)
        s.capture()
        self.assertEqual([OPEN + i for i, row in enumerate(s.rows) if row], [124])
        s.through(124)
        self.assertEqual(s.menu.events, [(119, None)])
        self.assertEqual(s.outcomes, [(124, "refuse")])

    def test_compatible_cut_preserves_full_margin(self):
        s = Session()
        s.through(100)
        self.assertEqual(s.propose_increase(3, 4), "bound")
        s.through(106)
        self.assertEqual((len(s.rows), s.buttons[0].deadline), (10, 119))
        s.capture(1 + ALLOWANCE)  # one racing seal, then all eight extra rows
        s.report(True)
        s.capture()
        s.through(119)
        self.assertEqual(s.outcomes, [(119, "commit")])

    def test_capture_only_refill_stays_live(self):
        s = Session()
        s.through(106)
        self.assertEqual((len(s.rows), s.clock.paid), (8, 7))
        s.report(True)
        self.assertEqual(s.propose_increase(4, 4), "bound")
        self.assertEqual((len(s.rows), s.clock.paid, s.clock.debt), (11, 7, 0))
        self.assertEqual(s.rows[8], s.buttons[0])
        s.through(108)
        self.assertEqual(s.outcomes, [(108, "commit")])

    def test_timeout_release_before_seal_invalidates_the_edge(self):
        s = Session()
        s.through(103)
        s.capture(19)
        s.pump()
        s.report(True)
        self.assertTrue(s.edge)
        for _ in range(3):  # release 108..119 without another cutoff
            self.assertEqual(s.pump(), 4)
        self.assertEqual(s.menu.events, [(119, None)])
        s.capture()
        self.assertEqual(len(s.rows), 25)
        self.assertFalse(any(s.rows))

    def test_gap_release_burst_and_exclusive_cutoff(self):
        # Missing ACK holds execution at 103. After repair, three or four
        # controls execute together. Release can still lag behind them.
        for first_row in range(108, 125):
            for race in (0, 1):
                s = Session()
                s.through(103)
                s.capture(first_row - OPEN - len(s.rows))
                self.assertEqual(s.pump(gap=first_row - 104), 0)
                self.assertEqual(s.pump(release=False), min(4, first_row - 105))
                s.report(True)  # before release, cannot become a later edge
                self.assertFalse(s.edge)
                s.pump()
                self.assertTrue(s.buttons)
                s.report(True)  # held
                self.assertFalse(s.edge)
                s.report(False)
                s.capture(race)  # exact-cutoff report misses this interval
                s.report(True)
                s.capture()
                target = first_row + race
                self.assertEqual([OPEN + i for i, row in enumerate(s.rows) if row], [target])
                s.through(target)
                horizon = target - 1 - 106
                hit = s.menu.ward_lit
                self.assertEqual(hit, admits(horizon, reserve=0))
                self.assertEqual(s.menu.events, [(target, LIT)] if hit else [(119, None)])
        self.assertTrue(admits(12, reserve=0))
        self.assertFalse(admits(13, reserve=0))
        self.assertTrue(admits(4))
        self.assertFalse(admits(5))

    def test_stopped_capture_and_lower_lead(self):
        s = Session(17)
        s.through(106)
        s.clock.lower_delay(1)  # group starting at 124 still unsealed
        self.assertEqual(s.clock.skip, 16)
        for _ in range(16):
            s.report(True)
            s.capture()
            s.report(False)
            s.pump()
        self.assertEqual((len(s.rows), s.clock.paid, s.menu.deadline), (24, 23, 135))
        s.report(True)
        s.capture(credit=False)
        s.report(False)
        s.capture()
        self.assertFalse(any(s.rows))
        s.report(True)
        s.capture()
        s.through(125)
        self.assertEqual(s.outcomes, [(125, "commit")])

    def test_pause_does_not_spend_the_window(self):
        s = Session()
        s.through(103)
        s.capture(15)  # next unsealed row 120
        s.pump()
        s.report(True)
        s.capture()
        rates = {i: 1 for i in range(120, 140)}
        rates[108] = 0
        s.through(123, rates=rates)
        self.assertEqual(s.menu.gameplay, 118)
        self.assertEqual(PENDING.unpack(s.menu.pending[0])[0], 120)
        s.through(139, rates=rates)
        self.assertEqual(s.outcomes, [(139, "commit")])
        self.assertEqual(s.menu.gameplay, 119)

    def test_enumerate_group_phases_and_gaps(self):
        # Independent of Lead: a complete group ACK and the debit floor
        # overlap. With one sample and pump per period the later one binds.
        for delay, pauses, gap, race in product(range(18), range(4), range(9), range(2)):
            e = OPEN + MINIMUM + pauses
            tail = 3 - (e - OPEN) % 4
            horizon = max(delay, tail + gap) + race
            target = e + horizon + 1
            s = Session(delay)
            s.through(e, gap=gap, rates={OPEN + i + 1: 0 for i in range(pauses)})
            s.capture(race)
            s.report(True)
            s.capture()
            self.assertEqual(len(s.rows), target - OPEN + 1)
            self.assertTrue(s.rows[-1])
            s.through(target, gap=gap)
            self.assertEqual(s.menu.ward_lit, admits(horizon, delay=delay, reserve=0))


if __name__ == "__main__":
    unittest.main()
