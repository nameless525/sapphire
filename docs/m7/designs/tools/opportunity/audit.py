"""Ward opportunity proof. Offline authoring data only, no live clocks or credentials."""
from dataclasses import dataclass
from typing import NamedTuple, Optional

from .phase import MAX_RESPONSE, Service, Phase, Unknown, bound, reachable
from .timeline import ALLOWANCE, DURATION, OPEN, Schedule, Slot, Timeline, sequence

if "." in __package__:
    from ..test_m7_dialogue_normal import LIGHT, LEAVE
else:
    from test_m7_dialogue_normal import LIGHT, LEAVE


class Caption(NamedTuple):
    text: str
    stored: int
    advance: int


# Measured with probe.rs. The 46 old lines are independent detached copies.
OLD = Caption("蒼穹の境界に響く古の詠唱、失われた星図が静かに光を放ち、旅人たちは新たな時代への扉を押し開いて歩き出した。", 155, 900)
GO = Caption("街道は通行可。灯をともしてください。", 54, 305)
STOP = Caption("街道は通行止め。ここを離れてください。", 57, 322)
BELL = Caption("［鐘の音］", 15, 84)


@dataclass(frozen=True)
class Screen:
    old_lines: int = 45
    width_px: int = 644     # single-line 200% proxy
    generic: bool = False
    decline: bool = True

    def inspect(self):
        """Both lawful public signs require distinct owner choices."""
        bound("detached overlap", self.old_lines, 0, 46)
        bound("width", self.width_px, 1, 65535)
        if type(self.decline) is not bool or type(self.generic) is not bool:
            raise Unknown("screen flags")
        problems = []
        if not self.decline:
            problems.append("no neutral Leave")
        policy = {}
        for sign, choice in ((GO, LIGHT), (STOP, LEAVE)):
            line = BELL if self.generic else sign
            if line.stored + self.old_lines * OLD.stored > 7168:
                problems.append("detached bytes")
            if 2 * line.advance > self.width_px:
                problems.append("advance")
            if policy.setdefault(line.text, choice) != choice:
                problems.append("indistinguishable signs")
        return tuple(dict.fromkeys(problems)), tuple(policy.items()) if not problems else ()


@dataclass(frozen=True)
class Offer:
    duration: Optional[int] = DURATION     # None = independently authored untimed variant
    expires: Optional[int] = None         # optional separate H12 control limit
    response: int = ALLOWANCE             # wall periods, in addition to testing first + 8 carries
    delivery: int = 0                    # additional disjoint gameplay periods

    def deadline(self, delay):
        bound("response periods", self.response, 1, MAX_RESPONSE)
        bound("delivery reserve", self.delivery, 0, ALLOWANCE)
        if self.expires is not None:
            bound("H12 expiry", self.expires, OPEN + 1, (1 << 64) - 1)
        if self.duration is None:
            return None
        return OPEN + delay + ALLOWANCE + bound(
            "authored duration", self.duration, 1, 65535 - delay - ALLOWANCE)


class Case(NamedTuple):
    slot: Slot
    service: Service
    phase: Phase
    reason: str


@dataclass(frozen=True)
class Review:
    first: tuple
    attempts: tuple
    witnesses: tuple
    screen_faults: tuple
    actions: tuple
    minimum_duration: Optional[int]
    earliest_expiry: Optional[int]

    @property
    def passes(self):
        return not self.screen_faults and not self.witnesses


def review(schedule=Schedule(), service=Service(), offer=Offer(), screen=Screen()):
    """A fixed promise. Test every fresh single activation, not only the fastest one.

    The menu never drives the H12 owner. If requested, also check whether an
    independent willing pair could settle at each of these same controls.
    """
    return _assess(schedule, offer, screen, *_projections((service,), offer))


def _projections(services, offer):
    if type(offer) is not Offer:
        raise Unknown("offer")
    # Only these two sets can affect a schedule. Never take the convex hull.
    projections = []
    for delay in (0, offer.response):
        cells = {}
        for service in services:
            for j, phase in reachable(service, delay).items():
                cells.setdefault(j, (service, phase))
        projections.append(dict(sorted(cells.items())))
    return projections


def _assess(schedule, offer, screen, first_phases, all_phases):
    if type(screen) is not Screen:
        raise Unknown("screen")
    clock = Timeline(schedule)
    deadline = offer.deadline(schedule.delay)
    faults, actions = screen.inspect()
    first = tuple(map(clock.slot, first_phases))
    attempts = tuple(map(clock.slot, all_phases))
    failures = {}
    need = expiry = 0
    for slot in first:
        if slot.row is not None:
            need = max(need, slot.gameplay + ALLOWANCE)
            if deadline is not None and slot.gameplay + ALLOWANCE > deadline:
                failures["reserve"] = Case(slot, *first_phases[slot.cut], "reserve")

    for slot in attempts:
        origin = all_phases[slot.cut]
        if slot.row is None:
            failures["capture"] = Case(slot, *origin, "capture")
            continue
        need = max(need, slot.gameplay + offer.delivery)
        expiry = max(expiry, slot.settle + 1)
        if deadline is not None and slot.gameplay > deadline:
            failures["timeout"] = Case(slot, *origin, "timeout")
        elif deadline is not None and slot.gameplay + offer.delivery > deadline:
            failures["delivery"] = Case(slot, *origin, "delivery")
        if offer.expires is not None and slot.settle >= offer.expires:
            failures["expiry"] = Case(slot, *origin, "expiry")

    # Independent lower bounds for a *new definition*. Neither bound alters a
    # grant, accepts a skipped edge, nor repairs a deficient observation.
    possible = not faults and "capture" not in failures
    duration = max(1, need - OPEN - schedule.delay - ALLOWANCE) if possible else None
    return Review(first, attempts, tuple(failures.values()), faults, actions,
                  duration, expiry if possible else None)


@dataclass(frozen=True)
class Envelope:
    scenarios: int
    passed: int
    minimum_duration: Optional[int]
    earliest_expiry: Optional[int]
    critical: Schedule
    last: Schedule
    example: Optional[tuple]

    @property
    def passes(self):
        return self.passed == self.scenarios


def envelope(schedules, services, offer=Offer(), screen=Screen()):
    """Cartesian product only. Use separate calls for correlated menus."""
    sequence("schedules", schedules, 1024)
    sequence("services", services, 768)
    if not schedules or not services:
        raise Unknown("empty envelope")
    projections = _projections(services, offer)
    duration = expiry = passed = 0
    impossible = False
    critical = last = schedules[0]
    example = None
    for schedule in schedules:
        a = _assess(schedule, offer, screen, *projections)
        passed += int(a.passes)
        if not a.passes and example is None:
            example = schedule, a
        if a.minimum_duration is None:
            impossible = True
        else:
            if a.minimum_duration > duration:
                duration, critical = a.minimum_duration, schedule
            if a.earliest_expiry > expiry:
                expiry, last = a.earliest_expiry, schedule
    return Envelope(len(schedules), passed, None if impossible else duration,
                    None if impossible else expiry, critical, last, example)
