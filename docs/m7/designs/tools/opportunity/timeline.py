"""Command-independent projection of one D40 G=4 mid-run Ward trace."""
from dataclasses import dataclass
from typing import NamedTuple, Optional

from .phase import Unknown, bound

if "." in __package__:
    from ..test_m7_narrative_capture import OPEN, MINIMUM, ALLOWANCE, DURATION
else:
    from test_m7_narrative_capture import OPEN, MINIMUM, ALLOWANCE, DURATION


HORIZON = 160


def sequence(name, values, count):
    if type(values) is not tuple or len(values) > count:
        raise Unknown(name)


@dataclass(frozen=True)
class Schedule:
    delay: int = 1
    gap: int = 0             # C - gap rounded down to whole, fully agreed groups
    rates: tuple = ()        # controls from 101, then unit rate
    hold: tuple = ()         # disabled publication pumps, 1-based
    stopped: tuple = ()      # cutoffs without capture credit, 1-based
    change: tuple = ()       # (first unsealed control, new lead)
    correction: bool = False

    def __post_init__(self):
        bound("opening lead", self.delay, 0, 17)
        bound("agreement gap", self.gap, 0, 12)
        sequence("rates", self.rates, HORIZON)
        if any(type(r) is not int or r not in (0, 1, 20) for r in self.rates):
            raise Unknown("rate")
        for periods in (self.hold, self.stopped):
            sequence("blocked periods", periods, 24)
            for p in periods:
                bound("pump", p, 1, HORIZON)
            if tuple(sorted(set(periods))) != periods:
                raise Unknown("pump order")
        sequence("lead change", self.change, 2)
        if self.change:
            if len(self.change) != 2:
                raise Unknown("lead change")
            c = bound("change cut", self.change[0], OPEN + max(4, self.delay), OPEN + 64)
            d = bound("new lead", self.change[1], 0, 17)
            if (c - OPEN) % 4 or d == self.delay:
                raise Unknown("change boundary")
        if type(self.correction) is not bool or (self.correction and (
                self.delay != 1 or self.gap or self.rates or self.hold or self.stopped or self.change)):
            raise Unknown("correction fixture")

    def rate(self, control):
        if self.correction and control == 104:
            return 0    # unpredicted pause, same movement
        i = control - OPEN - 1
        return self.rates[i] if 0 <= i < len(self.rates) else 20


class Pump(NamedTuple):
    captured: int
    paid: int
    released: int
    attempts: int


class Slot(NamedTuple):
    cut: int             # relative to release
    row: Optional[int]   # absent on a stopped/skipped interval
    settle: Optional[int]
    gameplay: Optional[int]


class Timeline:
    def __init__(self, schedule):
        if type(schedule) is not Schedule:
            raise Unknown("schedule")
        self.schedule = schedule
        self.pumps = []
        self.eligible = self.release = None
        self.carries = []
        # One row/control per index. Capture is independent of execution.
        delay = captured = schedule.delay
        paid = active = released = skip = 0
        hold, stopped = set(schedule.hold), set(schedule.stopped)
        change = schedule.change
        phase = 0
        for p in range(1, HORIZON + 1):
            carry, phase = divmod(phase + schedule.rate(OPEN + p), 20)
            if carry:
                self.carries.append(OPEN + p)
                if len(self.carries) == MINIMUM:
                    self.eligible = OPEN + p

            if change and captured + OPEN == change[0]:
                delay = change[1]
                if delay < schedule.delay:
                    skip = max(0, captured - paid - delay)
                elif active != paid:
                    raise Unknown("refill with existing debt")
                change = ()
            refill = captured < paid + delay
            active += int(not refill)
            if skip:
                skip -= 1
            elif p not in stopped:
                captured += 1
            if (captured + 3) // 4 - released // 4 > 8:
                raise Unknown("row horizon")

            # Normally lockstep. In the correction cut six private controls
            # consume debit once. No private tick can issue a label or vote.
            agreed = max(0, captured - schedule.gap) // 4 * 4
            private = schedule.correction and 6 <= captured < 12
            replay = 0
            if private:
                agreed = 4
            elif schedule.correction and captured == 12:
                replay = paid - 4
            funded = min(active, captured - delay)
            if not private:
                funded = min(funded, agreed)
            fresh = min(4, 8 - replay, 8 - (paid - released), max(0, funded - paid))
            if replay < 0 or fresh < 0:
                raise Unknown("invalid debit")
            paid += fresh
            if p not in hold:
                released = min(paid, agreed, released + 4)
            self.pumps.append(Pump(captured, paid, released, fresh + replay))
            if self.release is None and self.eligible is not None and OPEN + released > self.eligible:
                self.release = p

        if self.release is None or change:
            raise Unknown("release or lead outside horizon")

    @property
    def unsealed(self):
        return OPEN + self.pumps[self.release - 1].captured

    def slot(self, cut):
        """Before any owner press. Continue the counterfactual clock past timeout."""
        from bisect import bisect_left

        bound("capture horizon", cut, 1, HORIZON - self.release)
        i = self.release - 1 + cut
        before = self.pumps[i - 1].captured
        if self.pumps[i].captured == before:
            return Slot(cut, None, None, None)
        row = OPEN + before
        j = bisect_left(self.carries, row)
        if j == len(self.carries) or self.carries[j] >= OPEN + self.pumps[-1].released:
            raise Unknown("unproved settlement")
        return Slot(cut, row, self.carries[j], OPEN + 1 + j)
