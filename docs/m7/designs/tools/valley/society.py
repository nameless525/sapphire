"""A one-site Valley workshop, advanced at consecutive market closes.

This is an immutable, bounded planning model. The caller supplies one final
report per day for the same lamp-oil market and verified local occurrences.
The guild owns its own two boards and six coins. A posting offers one extra
slot *tomorrow*. The freight owner must still book, recheck and settle it.
"""
from dataclasses import dataclass, fields, replace

from . import customs, workshop

ROLES = ("packer", "carrier")
HOLDERS = ("Lise", "Bram")
FITTER = "Yuni"
LEARNER = "Nell"
LAST_DATE = 2**32 - 1


def _integer(name, value, lo, hi):
    if type(value) is not int or not lo <= value <= hi:
        raise ValueError(name)


def _vector(name, values, length, lo, hi):
    if type(values) is not tuple or len(values) != length:
        raise ValueError(name)
    for value in values:
        _integer(name, value, lo, hi)


@dataclass(frozen=True)
class Day:
    """Inputs already checked by their individual owners, never by a renderer.

    Worker bits are packer, carrier, fitter. Read-backs use A<-B, A<-C, B<-A,
    B<-C, C<-A, C<-B. A meeting only enables the authored local read-backs.
    Letters are separately delivered proofs. A delayed letter or shipment
    must name its original ticket. Empty targets mean fresh local actions.
    A withdrawal must always name its ticket.
    """
    day: int
    short: bool
    route: bool = True
    meeting: bool = True
    available: int = 7
    land: bool = True
    walkable: bool = True
    readbacks: int = 63
    willing: int = 7
    opposed: int = 0
    vote: bool = True
    clerk: bool = True
    card: bool = False
    repair: bool = True
    weaver: bool = True
    letters: int = 0
    disclosed: int = 63
    contact_grants: int = 65535
    revision: int = 1
    target: tuple = ()
    withdraw: tuple = ()
    delivery_for: tuple = ()
    outside: tuple = workshop.OUTSIDE
    adopt: tuple = customs.UNDECIDED
    # Fresh, personal decisions by adults at this bench and on this date.
    # 0 declines, 1 requests the packer's role, 2 the carrier's. A posted
    # vacancy includes the other incumbent's acceptance of this applicant.
    teach: int = 0
    study: int = 0
    demonstration: int = -1
    vacancy: int = 0
    cover: int = 0
    clearance: bool = True

    def __post_init__(self):
        for field in fields(self):
            if field.type is bool and type(getattr(self, field.name)) is not bool:
                raise ValueError(field.name)
        for name in ("day", "revision"):
            _integer(name, getattr(self, name), 1, LAST_DATE)
        for name in ("target", "withdraw", "delivery_for"):
            key = getattr(self, name)
            if key != ():
                if type(key) is not tuple or len(key) != 5:
                    raise ValueError(name)
                _integer(name, key[0], 1, 2**64 - 1)
                _vector(name, key[1:], 4, 1, 2**32 - 1)
                if key[2] + 1 != key[3]:
                    raise ValueError(name)
        for name in ("available", "willing", "opposed"):
            _integer(name, getattr(self, name), 0, 7)
        for name in ("readbacks", "letters", "disclosed"):
            _integer(name, getattr(self, name), 0, 63)
        _integer("contact_grants", self.contact_grants, 0, 65535)
        _vector("outside", self.outside, 3, 0, 14)
        _vector("adopt", self.adopt, 2, -1, 2)
        for name in ("teach", "study", "vacancy", "cover"):
            _integer(name, getattr(self, name), 0, 2)
        _integer("demonstration", self.demonstration, -1, 1)


@dataclass(frozen=True)
class Offer:
    extra_capacity: int
    events: tuple


@dataclass(frozen=True)
class Society:
    """Private cut. Only summary() and the dated Offer belong on the board."""
    seed: int
    funds: int = 6
    materials: int = 2
    histories: tuple = (0, 0)
    contacts: tuple = workshop.CONTACTS
    run: int = 1
    branch: int = 1
    day: int = 0
    last_short: bool = False
    shortage_streak: int = 0
    revision: int = 1
    motion: int = 0
    recipients: int = 0
    votes: tuple = ()
    held: int = 0
    opened_on: int = 0
    commission: int = 0
    built_revision: int = 0
    wages: tuple = (0, 0, 0)
    decisions: tuple = customs.UNDECIDED
    packing: tuple = ()
    trials: int = 0
    mismatches: int = 0
    sample: tuple = ()
    samples: int = 0
    last_trial: int = 0
    lessons: int = 0
    learned: tuple = customs.UNDECIDED
    trained_on: tuple = (0, 0)
    covering: int = 0
    extra_capacity: int = 0
    events: tuple = ()

    def __post_init__(self):
        for field in fields(self):
            if field.type is int:
                high = 2**64 - 1 if field.name == "run" else 2**32 - 1
                _integer(field.name, getattr(self, field.name), 0, high)
            if field.type is tuple and type(getattr(self, field.name)) is not tuple:
                raise ValueError(field.name)
        _vector("histories", self.histories, 2, 0, 7)
        _vector("decisions", self.decisions, 2, -1, 1)
        _vector("wages", self.wages, 3, 0, 2)
        _vector("learned", self.learned, 2, -1, 1)
        _vector("trained_on", self.trained_on, 2, 0, self.day)
        workshop.check_contacts(self.contacts)
        if (type(self.last_short) is not bool or not self.run or not self.branch or not self.revision
                or (self.last_short and not self.day)
                or (self.shortage_streak and not self.last_short)):
            raise ValueError("report or revision")
        if (len(self.events) > 3 or any(type(row) is not str or len(row) > 128 for row in self.events)
                or self.recipients > 15):
            raise ValueError("event or referral capacity")
        if (len(self.votes) not in (0, 3) or any(v not in ("yes", "no") for v in self.votes)
                or ((self.held or self.opened_on) and self.votes.count("yes") < 2)):
            raise ValueError("ballot")
        if self.held not in (0, 6) or self.held > self.funds or self.shortage_streak > self.day:
            raise ValueError("hold or report")
        if self.motion:
            age = self.day - self.motion
            if (not 2 <= self.motion <= LAST_DATE - 5 or self.opened_on or not 0 <= age <= 3
                    or bool(self.held) != bool(age) or (age and self.recipients)):
                raise ValueError("motion")
        elif self.recipients or self.held:
            raise ValueError("orphaned booking")
        if self.opened_on:
            if (not 2 <= self.commission <= self.opened_on - 2 or self.opened_on > self.day
                    or not 1 <= self.built_revision <= self.revision
                    or self.wages != workshop.WAGES or not self.opened_on <= self.last_trial <= self.day
                    or not 1 <= self.trials <= self.last_trial - self.opened_on + 1):
                raise ValueError("commission")
            _vector("packing", self.packing, 2, 0, 1)
        elif (self.wages != (0, 0, 0) or self.trials or self.packing or self.extra_capacity
              or self.commission or self.built_revision or self.last_trial):
            raise ValueError("unearned work")
        if self.mismatches > self.trials or self.samples > min(self.mismatches, 1):
            raise ValueError("trial counts")
        if self.sample:
            _vector("sample", self.sample, 2, 0, 1)
            if self.mismatches != 1 or self.samples or self.packing[0] == self.packing[1]:
                raise ValueError("sample booking")
        if self.extra_capacity and (self.extra_capacity != 1 or self.packing[0] != self.packing[1]
                                    or self.built_revision != self.revision or self.last_trial != self.day):
            raise ValueError("slot without matching fittings")
        if (not sum(bool(t) for t in self.trained_on) <= self.lessons <= max(0, self.trials - 1)
                or (self.trained_on[0] and self.trained_on[0] == self.trained_on[1])
                or (self.extra_capacity and self.day in self.trained_on)):
            raise ValueError("lesson count")
        for stamp, pattern in zip(self.trained_on, self.learned):
            if ((pattern == -1) != (stamp == 0)
                    or (stamp and not self.opened_on < stamp <= self.last_trial)):
                raise ValueError("qualification")
        if self.covering:
            i = self.covering - 1
            if (i >= 2 or not 0 < self.trained_on[i] < self.day or self.last_trial != self.day
                    or self.learned[i] != self.packing[i]):
                raise ValueError("unqualified replacement")

    @property
    def ticket(self):
        """Exact identity within this run. The site, jobs and prices are fixed."""
        if not self.motion:
            return ()
        return self.run, self.branch, self.motion - 1, self.motion, self.revision

    @property
    def phase(self):
        if self.opened_on:
            return "open" if self.extra_capacity else "suspended"
        if self.held:
            return "booked"
        return "seeking" if self.motion else "idle"

    @property
    def paid(self):
        return sum(self.wages)

    def summary(self):
        """Detached public ridge noticeboard. Never transport it implicitly."""
        crew = list(HOLDERS) if self.last_trial and self.last_trial == self.day else []
        if self.covering:
            crew[self.covering - 1] = LEARNER
        qualified = [dict(role=ROLES[i], day=stamp, pattern=customs.PATTERNS[self.learned[i]])
                     for i, stamp in enumerate(self.trained_on) if stamp]
        return dict(day=self.day, shortage_streak=self.shortage_streak,
                    phase=self.phase, motion=self.motion, commission=self.commission,
                    votes=list(self.votes), funds=self.funds, held=self.held,
                    materials=self.materials, paid=self.paid, wages=list(self.wages),
                    installers=[*HOLDERS, FITTER] if self.opened_on else [],
                    opened_on=self.opened_on, packing=[customs.PATTERNS[i] for i in self.packing],
                    trials=self.trials, mismatches=self.mismatches, samples=self.samples,
                    last_trial=self.last_trial, crew=crew, lessons=self.lessons,
                    learner=LEARNER if self.lessons else "", qualifications=qualified,
                    covering=ROLES[self.covering - 1] if self.covering else "",
                    extra_capacity=self.extra_capacity, events=list(self.events))


def _invite(state, obs, senders, reference):
    # The separate signed shop card permits contact only while it is live.
    present = 1 | (obs.clerk << 1) | (obs.weaver << 2) | ((obs.available & 4) << 1)
    contacts = workshop.relay(state.contacts, senders, present, obs.contact_grants,
                              reference=reference)
    if senders & 1 and obs.card and obs.contact_grants & 8:
        contacts |= present & 8
    return contacts


def _close(changes, events, reason):
    # Support is spent. A fresh proposal needs two new settled reports.
    changes.update(motion=0, recipients=0, held=0, shortage_streak=0)
    events.append(reason)


def _hearing(state, obs, changes, events, reference):
    # Revalidate both endpoints and grants. No instantaneous forwarding.
    first = state.recipients & _invite(state, obs, 1, reference)
    # A delivered request to Yuni ends the search. Otherwise only the two
    # intermediaries can forward it. No propagation through a late arrival.
    found = (first & 8) or (_invite(state, obs, first & 6, reference) & 8)
    letters = obs.letters if obs.target in ((), state.ticket) else 0
    proofs = ((obs.readbacks if obs.meeting else 0) | letters) & obs.disclosed
    applying = workshop.applications(proofs, obs.outside, reference=reference)
    signed = applying & obs.available & obs.willing
    if not obs.route or not found or signed != 7:
        _close(changes, events, "The ridge motion closed without a full crew.")
        return
    if not obs.vote or not obs.land or state.funds < workshop.PRICE:
        _close(changes, events, "The council could not admit the ridge contract.")
        return
    votes, accepted = workshop.ballot(state.materials, obs.short, obs.walkable,
                                      obs.opposed, reference=reference)
    changes.update(votes=votes, recipients=0)
    if not accepted:
        _close(changes, events, "The council rejected the ridge site. No money was spent.")
        return
    changes.update(held=workshop.PRICE)
    events.append("The council approved the site. Six coins are held for three jobs.")


def _lesson(state, obs, pattern, changes, events):
    """Spend one compatible bench window. Even a failed attempt uses the time."""
    if (not state.opened_on or not obs.meeting or not obs.clearance
            or not obs.teach or obs.teach != obs.study or obs.demonstration < 0):
        return False
    i = obs.teach - 1
    if state.trained_on[i]:
        return False
    changes.update(lessons=state.lessons + 1)
    if obs.demonstration == pattern:
        learned, dates = list(state.learned), list(state.trained_on)
        learned[i], dates[i] = pattern, obs.day
        changes.update(learned=tuple(learned), trained_on=tuple(dates))
        events.append(f"{HOLDERS[i]} taught {LEARNER} the {customs.PATTERNS[pattern]} fitting. "
                      f"{LEARNER} qualified as a {ROLES[i]}. No freight slot tomorrow.")
    else:
        events.append(f"{LEARNER}'s fitting failed {HOLDERS[i]}'s test. "
                      "The lesson used tomorrow's freight slot.")
    return True


def _trial(state, obs, changes, events, reference):
    """A and B can continue after the fitter leaves. No perpetual staff grant."""
    if obs.day == LAST_DATE:
        raise ValueError("next freight date would overflow")
    changes.update(sample=(), extra_capacity=0, covering=0)
    crew = obs.available & obs.willing & 3
    cover = 0
    if (obs.vacancy and obs.vacancy == obs.cover and obs.meeting and obs.clearance
            and not obs.available & obs.vacancy and state.trained_on[obs.vacancy - 1]):
        cover = obs.vacancy
    if (not obs.land or not obs.route or not obs.walkable
            or (state.opened_on and state.built_revision != obs.revision)
            or (crew | cover) != 3):
        events.append("The workshop has no ridge slot tomorrow.")
        return

    # A new explicit local choice persists. -1 leaves it alone, 2 rescinds it.
    decisions = tuple(old if new == -1 or i == cover else (-1 if new == 2 else new)
                      for i, (old, new) in enumerate(zip(state.decisions, obs.adopt), 1))
    sample = state.sample if obs.repair and obs.meeting else ()
    if cover:
        pair, histories = customs.relief(state.histories, decisions, cover, state.learned[cover - 1],
                                         reference=reference)
        used = False
        events.append(f"{LEARNER} took the {ROLES[cover - 1]}'s shift.")
    else:
        pair, histories, used = customs.fit(state.histories, decisions, sample, reference=reference)
    changes.update(decisions=decisions, packing=pair, histories=histories,
                   trials=state.trials + 1, samples=state.samples + used,
                   last_trial=obs.day, covering=cover)
    if used:
        sender, pattern = sample
        events.append(f"{HOLDERS[sender]} showed the paid {customs.PATTERNS[pattern]} sample "
                      f"before {HOLDERS[1 - sender]} chose a strap.")
    if pair[0] == pair[1]:
        if not cover and not state.sample and _lesson(state, obs, pair[0], changes, events):
            return
        changes.update(extra_capacity=1)
        events.append("Both straps fit the %s jig. One ridge slot tomorrow." % customs.PATTERNS[pair[0]])
    else:
        changes.update(mismatches=state.mismatches + 1)
        events.append("The loop and cross straps do not fit together. No extra slot tomorrow.")
        # Only the first mismatch can book the single prepaid demonstration.
        # Freeze the specimen now. Missing tomorrow's appointment consumes it.
        sender = state.seed & 1
        if not cover and not state.mismatches and obs.repair and decisions[1 - sender] == -1:
            pattern = customs.choose(histories[sender], decisions[sender], reference=reference)
            changes.update(sample=(sender, pattern))
            events.append("The crew booked one sample inspection for tomorrow.")


def _deliver(state, obs, changes, events, reference):
    # The contract lists three possible delivery dates. Each needs a fresh
    # shift confirmation. One atomic installation earns the entire payroll.
    if obs.willing != 7 or not obs.land or not obs.vote:
        _close(changes, events, "The ridge contract ended. The six coins were released.")
    elif (obs.delivery_for not in ((), state.ticket) or obs.available != 7 or not obs.walkable
          or not obs.route or state.materials < workshop.BOARDS):
        if obs.day == state.motion + 4:
            _close(changes, events, "The last delivery date passed. The hold was released.")
        else:
            events.append("No installation today. The crew still has a later delivery date.")
    else:
        changes.update(held=0, funds=state.funds - state.held, wages=workshop.WAGES,
                       materials=state.materials - workshop.BOARDS, opened_on=obs.day,
                       built_revision=obs.revision, commission=state.motion, motion=0)
        events.append("The ridge shed opened. Two boards installed, three workers paid two coins each.")
        _trial(state, obs, changes, events, reference)


def step(state: Society, obs: Day, *, reference=False):
    """One dated owner transition. Restore the preceding cut for corrections."""
    if type(state) is not Society or type(obs) is not Day or type(reference) is not bool:
        raise ValueError("workshop inputs")
    if obs.day == state.day:
        # Only the final report can be replayed. The day's other windows are closed.
        if obs.short != state.last_short:
            raise ValueError("changed final report")
        return state, Offer(0, ())
    if obs.day != state.day + 1 or obs.revision < state.revision:
        raise ValueError("missing final report or stale revision")
    streak = state.shortage_streak + 1 if obs.short else 0
    changes = dict(day=obs.day, last_short=obs.short, revision=obs.revision, shortage_streak=streak)
    events = []
    if state.opened_on:
        _trial(state, obs, changes, events, reference)
    elif state.motion:
        if obs.withdraw == state.ticket or obs.revision != state.revision:
            _close(changes, events, "The ridge motion was withdrawn. No hold remains.")
        elif state.held:
            _deliver(state, obs, changes, events, reference)
        else:
            _hearing(state, obs, changes, events, reference)
    elif streak >= 2:
        # Reserve representable dates through the last delivery and its offer.
        if obs.day > LAST_DATE - 5:
            raise ValueError("workshop calendar would overflow")
        changes.update(motion=obs.day, recipients=_invite(state, obs, 1, reference), votes=())
        events.append("Two missed oil deliveries. Carriers proposed a ridge packing shed.")
    result = replace(state, events=tuple(events), **changes)
    return result, Offer(result.extra_capacity, result.events)


def succession(*, role=1, teach=True, demonstration=0, absent=1, cover=True, reference=False):
    """Studio comparison of issued slot dates through the winter cutoff.

    The lesson occupies date 6's bench. Departure is before work on date 7.
    Count only offered dates 6 through 9. No stock moves in this comparison.
    """
    _integer("role", role, 1, 2)
    _integer("absent", absent, 0, 2)
    _integer("demonstration", demonstration, 0, 1)
    if type(teach) is not bool or type(cover) is not bool:
        raise ValueError("lesson options")
    state = Society(7)
    days, slots = [], []
    for day in range(1, 10):
        if day == 6 and teach:
            action = Day(day, False, teach=role, study=role, demonstration=demonstration)
        elif day >= 7 and absent:
            action = Day(day, False, available=7 ^ absent, willing=7 ^ absent,
                         vacancy=absent, cover=absent if cover else 0)
        else:
            action = Day(day, day in (2, 3))
        state, offer = step(state, action, reference=reference)
        days.append(state.summary())
        if offer.extra_capacity and day < 9:
            slots.append(day + 1)
    return dict(days=days, slots=slots, total=len(slots), role=ROLES[role - 1],
                absent=ROLES[absent - 1] if absent else "")
