"""One bounded, offline municipal hearing. Immutable cuts are private.

Only call owner transitions with already authenticated capabilities, schedules
and public disclosures. Frozen objects supply value semantics, not identity
proof. Never reconstruct a power from guest input or public event text.
"""
from dataclasses import dataclass, fields, is_dataclass, replace
from typing import Optional

from . import market
from .market import LAST, PARENT, JUN, Order, Shift, Shop
from .policy import LIMIT, integer, choose, eligible, minima


# The one municipal seat, filled by one of two adults. The independent
# public works inspector has no legislative power.
TIN, RO, INSPECTOR = 51, 52, 53
END_REVIEW = 31
REVOKED = 1 << 63


class Pending(Exception):
    """Stop before using an unresolved, required public backing record."""


def _exact(got, expected):
    """Value comparison with exact scalar types, even deep in a docket."""
    if got is expected:
        return True
    if type(got) is not type(expected):
        return False
    if is_dataclass(expected):
        return all(_exact(getattr(got, f.name), getattr(expected, f.name))
                   for f in fields(expected))
    if type(expected) is tuple:
        return len(got) == len(expected) and all(_exact(a, b) for a, b in zip(got, expected))
    return got == expected


@dataclass(frozen=True)
class Scope:
    run: int = 1
    branch: int = 1
    realm: int = 1
    district: int = 7
    polity: int = 2
    epoch: int = 1
    charter: int = 1

    def __post_init__(self):
        integer(self.run, 1, 2**64 - 1)
        integer(self.branch, 1, LAST)
        integer(self.realm, 0, 255)
        integer(self.district, 0, 255)
        integer(self.polity, 0, 65534)
        integer(self.epoch, 1, LAST)
        integer(self.charter, 1, LAST)


@dataclass(frozen=True)
class Seat:
    scope: Scope = Scope()
    holder: int = TIN
    tenure: int = 1
    competent: bool = True

    def __post_init__(self):
        if type(self.scope) is not Scope:
            raise ValueError("scope")
        integer(self.holder, TIN, RO)
        integer(self.tenure, 1, LAST)
        market.flags(self)


@dataclass(frozen=True)
class Permit:
    issuer: Seat
    day: int
    carrier: int
    order: Order


@dataclass(frozen=True)
class Visit:
    seat: Seat
    day: int
    carrier: int
    order: Order
    sale: market.Sale
    permit: Optional[Permit]
    law_id: int


@dataclass(frozen=True)
class Pin:
    """Private SO1 owner binding, distinct from a disclosed name or token."""
    act: Visit
    root_index: int
    fact: int

    def __post_init__(self):
        integer(self.root_index, 0, 511)
        integer(self.fact, 1 << 13, (1 << 48) - 1)


@dataclass(frozen=True)
class Finding:
    """A separate binding to the inspector's final public disposition."""
    inspector: int
    scope: Scope
    day: int
    pin: Pin
    available: bool = True


@dataclass(frozen=True)
class Case:
    pin: Pin
    word: Optional[int]  # live root, revoked, or temporarily unavailable
    final: Optional[Finding] = None


@dataclass(frozen=True)
class Petition:
    """One public applicant's exact available load and demand in two periods."""
    applicant: int
    load: int
    near: int
    later: int

    def __post_init__(self):
        integer(self.applicant, 100, LAST)
        integer(self.load, 0, 63)
        integer(self.near, 0, 127)
        integer(self.later, 0, 127)

    def terms(self, holder):
        # Quiet matters more to Ro. Sleepless neighbors dislike exposed
        # trays, extra parcels and closing the street after the second bell.
        disturbance = (2 * int(not self.load & market.CLOTH)
                       + 2 * int(not self.load & market.SINGLE)
                       + int(not self.load & market.EARLY))
        cost = disturbance * (1 if holder == TIN else 2)
        return self.load, self.near - cost, self.later - cost


@dataclass(frozen=True)
class Reading:
    seat: Seat
    serial: int
    day: int
    previous: int
    cases: tuple
    petitions: tuple
    legal: tuple
    recommend: tuple
    score: int


@dataclass(frozen=True)
class Signature:
    reading: Reading
    decision: str


@dataclass(frozen=True)
class Law:
    number: int
    signer: Seat
    effective: int
    end: int
    terms: tuple

    def mask(self, day):
        if day < self.effective:
            return 0
        return self.terms[0 if day < self.end else 1]


@dataclass(frozen=True)
class Street:
    seat: Seat = Seat()
    day: int = 1
    shop: Shop = Shop()
    visits: tuple = ()
    permit: Optional[Permit] = None
    cases: tuple = ()
    petitions: tuple = ()
    serial: int = 1
    pending: Optional[Signature] = None
    laws: tuple = ()
    notice: tuple = ()  # exact carrier, promulgation and validity interval


def _change(st, **fields):
    return replace(st, serial=integer(st.serial + 1, 1, LAST), pending=None, **fields)


def appoint(st, seat):
    """Resolved GP1/GP2 owner input. Never transfer an old holder's signature."""
    if type(seat) is not Seat or seat.tenure <= st.seat.tenure:
        raise ValueError("stale appointment")
    if seat.scope != st.seat.scope:
        src, dst = st.seat.scope, seat.scope
        if (dst.epoch <= src.epoch or
                (dst.run, dst.branch, dst.realm, dst.district) !=
                (src.run, src.branch, src.realm, src.district)):
            raise ValueError("stale or wrong district")
        return _change(st, seat=seat, permit=None, petitions=(), notice=())
    return _change(st, seat=seat, permit=None)


def _competent(st, seat):
    if type(seat) is not Seat or seat != st.seat or not seat.competent:
        raise ValueError("no municipal authority")


def issue(st, seat, order):
    """The clerk has authority to issue a single trial pass in the opening."""
    _competent(st, seat)
    if (st.day > LIMIT or st.permit or st.pending or st.laws or type(order) is not Order):
        raise ValueError("trial closed")
    return replace(st, permit=Permit(seat, st.day, st.shop.carrier, order))


def _current(st):
    if st.laws and st.laws[-1].signer.scope == st.seat.scope:
        return st.laws[-1]
    return None


def board(st):
    """Public projection. A superseded ordinance is never current again."""
    law = _current(st)
    if law is None:
        return ()
    return (minima(law.mask(st.day)), law.end if st.day < law.end else 0,
            minima(law.terms[1]))


def read(st, carrier):
    """Owner-delivered current public notice, scoped to one traveler."""
    law = _current(st)
    if integer(carrier, PARENT, JUN) != st.shop.carrier or not law:
        raise ValueError("undelivered")
    return replace(st, notice=(carrier, law, st.day < law.end))


def advance(st, day):
    """Leave a quiet interval. No unpaid jobs or outstanding votes may skip."""
    if st.pending:
        raise ValueError("resolve the pending reading")
    integer(day, st.day + 1, LAST)
    return replace(st, day=day, permit=None)


def deliver(st, order, shift=Shift()):
    """Consume one evening once. An expired or mismatched permit cannot help."""
    if st.pending or len(st.visits) >= 16:
        raise ValueError("resolve hearing or visit capacity")
    day, carrier = st.day, st.shop.carrier
    plan = market.plan(day, order, shift)
    trial = bool(st.seat.competent and not st.laws and day <= LIMIT and
                 st.permit == Permit(st.seat, day, carrier, order))
    law = _current(st)
    access = bool(law and st.notice == (carrier, law, day < law.end)
                  and law.mask(day) >> plan.safeguards & 1)
    shop, sale = market.sell(st.shop, day, order, shift, trial or access, trial)
    visit = Visit(st.seat, day, carrier, order, sale,
                  st.permit if sale.route == "trial" else None,
                  law.number if sale.route == "lane" else 0)
    return advance(replace(st, shop=shop, visits=st.visits + (visit,)), day + 1)


def observe(act):
    """Native fact owner. One direct observation slot per trial date."""
    if type(act) is not Visit or not act.permit or not act.sale.witness:
        return None
    slot = act.day - 1
    # Deliberately exercise generations beyond 16 bits. The table index
    # and the fact slot are independent in SO1.
    return Pin(act, 200 + slot, ((65537 + slot) << 13) | slot)


def _same(st, pin):
    if type(pin) is not Pin or type(pin.act) is not Visit:
        return False
    act = pin.act
    return (any(_exact(act, v) for v in st.visits) and act.seat.scope == st.seat.scope
            and act.sale.witness not in (0, act.carrier)
            and pin == observe(act))


def file(st, pin, speaker, *, public, willing, word):
    """An authenticated, voluntary delivery at the very next morning close."""
    if type(public) is not bool or type(willing) is not bool:
        raise ValueError("filing grant")
    if not willing or not public:
        return st
    if (not _same(st, pin) or pin.act.day + 1 != st.day
            or integer(speaker, 1, LAST) != pin.act.sale.witness
            or integer(word, 0, 2**64 - 1) != pin.fact
            or len(st.cases) >= LIMIT or any(c.pin == pin for c in st.cases)):
        raise ValueError("unauthorized, duplicate, stale or full filing")
    return _change(st, cases=st.cases + (Case(pin, word),))


def _replace_case(st, pin, transform):
    if not _same(st, pin) or not any(c.pin == pin for c in st.cases):
        raise ValueError("wrong record")
    cases = tuple(transform(c) if c.pin == pin else c for c in st.cases)
    return st if cases == st.cases else _change(st, cases=cases)


def retract(st, pin, speaker):
    """Resolve withdrawal before any competing vote. Preserve earlier acts."""
    if not _same(st, pin) or integer(speaker, 1, LAST) != pin.act.sale.witness:
        raise ValueError("wrong witness")
    return _replace_case(st, pin, lambda c: replace(c, word=pin.fact | REVOKED))


def sustain(st, pin, inspector, scope):
    """Authenticated final public-works disposition on a witnessed loss.

    This owner event presupposes completed independent review. No accusation
    or automatic consequence can produce an adverse finding.
    """
    def review(case):
        if (integer(inspector, 1, LAST) != INSPECTOR or not _exact(scope, st.seat.scope)
                or case.final or not pin.act.sale.damage or not _exact(case.word, pin.fact)):
            raise ValueError("unproved or unauthorized finding")
        return replace(case, final=Finding(inspector, scope, st.day, pin))
    return _replace_case(st, pin, review)


def docket(st):
    """Required missing backing halts the hearing. A rumor contributes nothing."""
    positive, adverse = [], []
    for c in st.cases:
        pin = c.pin
        if pin.act.seat.scope != st.seat.scope:
            continue
        if not _same(st, pin):
            raise Pending("unresolved case")
        sale = pin.act.sale
        if c.final is not None:
            finding = c.final
            if (not sale.damage or type(finding) is not Finding or finding.available is not True
                    or not _exact(finding.inspector, INSPECTOR) or not _exact(finding.pin, pin)
                    or type(finding.day) is not int or not pin.act.day < finding.day <= st.day
                    or not _exact(finding.scope, st.seat.scope)):
                raise Pending("unresolved disposition")
            adverse.append(sale.profile)
        elif sale.damage or _exact(c.word, pin.fact | REVOKED):
            continue
        elif type(c.word) is not int or c.word != pin.fact:
            raise Pending("unresolved direct proof")
        else:
            positive.append((sale.witness, pin.act.order.frontage, sale.profile))
    return tuple(sorted(positive)), tuple(adverse)


def register(st, petitions):
    """Replace the complete public demand slate, including withdrawals."""
    if (type(petitions) is not tuple or len(petitions) > LIMIT
            or any(type(p) is not Petition for p in petitions)
            or len({p.applicant for p in petitions}) != len(petitions)):
        raise ValueError("petition slate")
    slate = tuple(sorted(petitions, key=lambda p: p.applicant))
    return st if slate == st.petitions else _change(st, petitions=slate)


def consider(st):
    if st.day >= END_REVIEW or st.permit:
        raise ValueError("review closed or trial in progress")
    legal = eligible(*docket(st))
    weights = tuple(p.terms(st.seat.holder) for p in st.petitions)
    masks, score = choose(legal, weights)
    return Reading(st.seat, st.serial, st.day, len(st.laws), st.cases,
                   st.petitions, legal, masks, score)


def sign(st, seat, reading, decision):
    """One-seat public PolicyChange. Arithmetic cannot supply this decision."""
    _competent(st, seat)
    current = consider(st)
    if (st.pending or st.serial == LAST or not _exact(reading, current)
            or type(decision) is not str or decision not in ("both", "season", "repeal", "refuse")):
        raise ValueError("invalid reading")
    if decision == "refuse":
        return _change(st)
    if len(st.laws) >= 3:
        raise ValueError("full register")
    if decision == "repeal" and not _current(st):
        raise ValueError("no ordinance")
    if decision != "repeal" and not reading.recommend[0]:
        raise ValueError("empty proposal")
    return replace(st, pending=Signature(current, decision))


def enact(st, signed):
    _competent(st, st.seat)
    if (st.pending is None or not _exact(signed, st.pending)
            or not _exact(st.pending.reading, consider(st)) or len(st.laws) >= 3):
        raise ValueError("stale approval or full register")
    signed = st.pending
    masks = signed.reading.recommend
    if signed.decision == "season":
        masks = (masks[0], 0)
    elif signed.decision == "repeal":
        masks = (0, 0)
    law = Law(len(st.laws) + 1, st.seat, st.day, st.day + 90, masks)
    return _change(st, laws=st.laws + (law,), notice=())


def employ(st, *, willing, appointed, retained=18, current=18):
    """A job offer to the first courier's child. No inherited credentials."""
    age = 7 + (st.day - 1) // 365
    if (type(willing) is not bool or type(appointed) is not bool
            or age < max(18, integer(retained, 1, 255), integer(current, 1, 255))
            or not willing or not appointed or st.shop.carrier != PARENT
            or st.pending or st.permit):
        raise ValueError("no independent adult appointment")
    return replace(st, shop=replace(st.shop, carrier=JUN), notice=())


def lesson(st, *, teach, study, present, correct):
    """A private wrapping lesson costs a full shift and one piece of cloth."""
    if any(type(x) is not bool for x in (teach, study, present, correct)):
        raise ValueError("lesson")
    if (st.shop.carrier != JUN or st.shop.learned or not st.shop.cloth
            or st.pending or st.permit):
        raise ValueError("no lesson slot")
    if not (teach and study and present):
        return st
    return advance(replace(st, shop=replace(st.shop, learned=correct,
                                            cloth=st.shop.cloth - 1)), st.day + 1)
