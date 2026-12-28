"""Exact display/capture phasing for a released, continuously valid Ward menu.

All public times are microseconds or whole 60 Hz periods as marked. Internally
use units of 1/(120*Hz) microseconds. This is a set of exact representatives
for continuous phases, *not* a discretization assumption. See README.md.
"""
from dataclasses import dataclass
from typing import NamedTuple


U = 1_000_000
BATCH_US = 66_667
MAX_RESPONSE = 16


class Unknown(ValueError):
    """Incomplete contract, invalid domain or insufficient proof horizon."""


def bound(name, n, lo, hi):
    if type(n) is not int or not lo <= n <= hi:
        raise Unknown(name)
    return n


@dataclass(frozen=True)
class Service:
    hz: int = 60
    noise: int = 0             # changed singleton labels between focus and decline
    caption_poll: int = 0      # first poll after release is 0
    ack_us: tuple = (0, 0)     # after all required nodes and the caption
    quiet_polls: int = 0       # empty polls just before release

    def __post_init__(self):
        bound("poll Hz", self.hz, 30, 240)
        bound("dirty labels", self.noise, 0, 46)
        bound("quiet polls", self.quiet_polls, 0, 16)
        bound("caption poll", self.caption_poll, 0, 8)
        if type(self.ack_us) is not tuple or len(self.ack_us) != 2:
            raise Unknown("finite acknowledgment required")
        lo = bound("ack minimum", self.ack_us[0], 0, 250_000)
        bound("ack maximum", self.ack_us[1], lo, 250_000)

    def polls(self, residue):
        """First changed focus and final decline. Translate both clocks together."""
        h = self.hz
        bound("residue", residue, 0, h - 1)
        last = (residue - (1 + self.quiet_polls) * U) // h
        focus = None
        for _ in range((self.noise + 1) // 16 + 1):
            # First i such that floor((q + i*U)/h) >= last + BATCH_US.
            i = max(0, ((last + BATCH_US) * h - residue + U - 1) // U)
            if focus is None:
                focus = i
            last = (residue + i * U) // h
        return focus, i


class Phase(NamedTuple):
    q120: int       # first poll after release at q120/(120*h) us
    age: int        # elapsed from last capture cutoff to release
    ack: int        # adapter, presentation and fresh activation prerequisites
    response: int   # time from usable handoff to owner's report
    clock: int = 0  # fractional local timestamp at release, in the same units

    def cut(self, service):
        """Replay a representative. A tied report goes to the *next* cutoff."""
        h = service.hz
        period = U * 2 * h
        bound("poll offset", self.q120, 0, 120 * U)
        bound("release age", self.age, 0, period - 1)
        bound("ack", self.ack, service.ack_us[0] * 120 * h, service.ack_us[1] * 120 * h)
        bound("response", self.response, 0, MAX_RESPONSE * period)
        bound("clock phase", self.clock, 0, 120 * h - 1)
        _, end = service.polls((self.q120 + self.clock) // 120 % h)
        stamp = self.q120 + 120 * U * max(end, service.caption_poll)
        return 1 + (stamp + self.age + self.ack + self.response) // period


class Band(NamedTuple):
    service: Service
    residue: int
    first: int
    limit: int   # strict upper endpoint, before the response margin

    def witness(self, cut, response):
        """Invert a reachable cutoff to exact phases, incl. interior credit holes."""
        h = self.service.hz
        period = 2 * h * U
        # Prefer the latest possible response for this cutoff.
        target = min(cut * period, self.limit + response * period) - 1
        rest = target - self.first
        lag = min(response * period, rest)
        rest -= lag
        q120 = min(rest, 120 * U)
        rest -= q120
        lo, hi = self.service.ack_us
        extra = min((hi - lo) * 120 * h, rest)
        clock = (120 * self.residue - q120) % (120 * h)
        phase = Phase(q120, rest - extra, lo * 120 * h + extra, lag, clock)
        if phase.cut(self.service) != cut:
            raise AssertionError("phase reconstruction")
        return phase


def bands(service):
    """Each residue has one connected range after adding the free capture phase."""
    if type(service) is not Service:
        raise Unknown("service")
    h = service.hz
    lo, hi = service.ack_us
    for r in range(h):
        end = max(service.polls(r)[1], service.caption_poll)
        # For any physical q, varying the timestamp origin over one
        # microsecond realizes every residue. Age contributes [0, one period).
        first = 120 * (end * U + lo * h)
        ceiling = 120 * ((end + 1) * U + hi * h) + 2 * h * U
        yield Band(service, r, first, ceiling)


def reachable(service, response):
    """All attainable cutoff numbers. One constructive witness per number."""
    bound("response periods", response, 0, MAX_RESPONSE)
    visits = {}
    for b in bands(service):
        period = 2 * service.hz * U
        for j in range(1 + b.first // period, 2 + (b.limit - 1) // period + response):
            if j not in visits:
                visits[j] = b.witness(j, response)
    return dict(sorted(visits.items()))


def acknowledgment_limit(service, last_cut):
    """Exact extra microseconds possible with a *contiguous* good capture prefix.

    Check that prefix separately. Never apply the endpoint test across a hole.
    A negative result means no finite nonnegative acknowledgment can meet it.
    """
    from fractions import Fraction

    bound("last cutoff", last_cut, 1, 160)
    end = max(b.limit for b in bands(service))
    return Fraction(last_cut * 2 * service.hz * U - end, 120 * service.hz)
