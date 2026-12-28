"""An offline M7 experiment at one ordinary workshop.

Public dry fits, a small owner journal and directed visits have different
inputs. In particular the brace comparison never receives a later choice.
Only studio() joins the private records for inspection by a developer.
"""
from dataclasses import asdict, dataclass, field, fields, replace
from hashlib import sha256
import json

from .agency import Cube
from .fixtures import flag, integer, trade
if "." in __package__:
    from ..test_m7_chronicle_soak import ColdBioChain
else:
    from test_m7_chronicle_soak import ColdBioChain


SHAPES = ("rise", "dive", "moon", "sun")
METHODS = ("short", "long")
RULES = ("Cheapest", "Repeat loop 2", "Always long", "Keep both orders", "Return a turn")
# The short and long tie move with the cut when it is mirrored.
CUTS = {
    "plain": ("Over the ovens", (3, 6, 9, 10), (4, 2)),
    "mirror": ("The far bank", (9, 12, 3, 10), (2, 4)),
    "loose": ("A hand wider", (7, 6, 9, 10), (4, 2)),
}
BITS = (1, 2, 4, 8)


def loops(mask):
    integer("mask", mask, 0, 15)
    return [i for i, bit in enumerate(BITS, 1) if bit & mask]


def _geometry(raw, occupied):
    integer("occupied", occupied, 0, 15)
    if type(raw) is not tuple or len(raw) != 4:
        raise ValueError("four tabs")
    for m in raw:
        integer("reach", m, 1, 15)


def _avoid(a, b):
    # Removing one loop can destroy only a singleton. Either empty
    # choice already defeats the guarantee before the first placement.
    if not a or not b:
        return 15
    return (0 if a & (a - 1) else a) | (0 if b & (b - 1) else b)


def safe(raw, occupied=0):
    """First knots that preserve *each* opposing option on a certified cut."""
    _geometry(raw, occupied)
    a, b, c, d = (m & ~occupied for m in raw)
    wing, sky = ~_avoid(c, d), ~_avoid(a, b)
    return a & wing, b & wing, c & sky, d & sky


def certify(raw, occupied, joint_fit):
    """Cook control. Double-check *all* pairs, even ones predicted to fail."""
    kept = safe(raw, occupied)
    for i in (0, 1):
        for j in (2, 3):
            for x in loops(raw[i] & ~occupied):
                for y in loops(raw[j] & ~occupied):
                    if joint_fit(i, x, j, y) is not (x != y):
                        raise ValueError("coupled or unknown fit")
    return kept


def scan(raw, occupied):
    """Independent scalar control. Also retain a response to every legal knot."""
    _geometry(raw, occupied)
    places = [[x for x in loops(m) if not occupied & (1 << (x - 1))] for m in raw]
    first = []
    for i, own in enumerate(places):
        other = places[2:] if i < 2 else places[:2]
        first.append([dict(loop=x, reply=[[y for y in row if y != x] for row in other])
                      for x in own])
    counts = [sum(len(move["reply"][j]) for move in option) for option in first[:2]
              for j in range(2)]
    kept = tuple(sum(1 << (move["loop"] - 1) for move in option if all(move["reply"]))
                 for option in first)
    return kept, counts, first


def observation(raw, occupied, sky_first=False):
    """Independent Studio decision table, with a literal second-knot search."""
    _geometry(raw, occupied)
    flag("sky first", sky_first)
    cube = Cube(("loop.low", "loop.high", "mine", "later"))
    if sky_first:
        raw = raw[2:] + raw[:2]
    target = 0
    for i in range(16):
        x = BITS[i & 3]
        if (x & raw[(i >> 2) & 1] & ~occupied and
                any(y & raw[2 + (i >> 3)] & ~occupied and y != x for y in BITS)):
            target |= 1 << i
    return target, cube.decision(0, target, 3, 12, range(4))


# These four adult lifetimes share a home district in the S110 control census.
# Display labels never take part in the decisions.
NAMES = {1599: "Iva", 2004: "Milo", 2811: "Rin", 3759: "Sol"}
BRACER, WING, SKY, OTHER = NAMES


@dataclass(frozen=True)
class Job:
    """One dated frame lease, cloth, private cord lot, cuff and counter lot.

    All five have different types and share the (world, branch, item) key.
    Each booking supplies its own reserved materials. One frame at a time.
    """
    world: int = 1
    branch: int = 1
    item: int = 1
    day: int = 1
    crew: tuple = (BRACER, WING, SKY)
    cut: str = "plain"
    short: bool = True
    blocked: int = 0
    lengths: int = 2
    rail: int = 1

    def __post_init__(self):
        integer("world", self.world, 1, 2**64 - 1)
        integer("branch", self.branch, 1, 2**32 - 1)
        integer("item", self.item, 1, 2**32 - 1)
        integer("day", self.day, 1, 65532)
        integer("rail", self.rail, 1, 2)
        integer("blocked", self.blocked, 0, 15)
        integer("lengths", self.lengths, 0, 2)
        flag("short", self.short)
        if (type(self.crew) is not tuple or len(self.crew) != 3
                or any(type(n) is not int or n not in NAMES for n in self.crew)
                or len(set(self.crew)) != 3):
            raise ValueError("crew")
        if type(self.cut) is not str or self.cut not in CUTS:
            raise ValueError("unverified cut")

    @property
    def reach(self):
        return CUTS[self.cut][1]

    @property
    def ties(self):
        return CUTS[self.cut][2]


# Minutes at the leased rail. The cutter, two tabs and pins are independently
# supplied. The cord belongs to the bracer. Each sleeve uses one whole length.
MINUTES = dict(short=3, long=6, rise=4, dive=4, moon=4, sun=4, cuff=4, buy=2,
               retie=8, pin_moon=1, pin_sun=1, unpin=1)


def role(action):
    if action in SHAPES[:2]:
        return 1
    if action in SHAPES[2:] or action in ("pin_moon", "pin_sun", "unpin"):
        return 2
    return 0


@dataclass(frozen=True)
class Act:
    day: int
    actor: int
    action: str
    loop: int = 0

    def __post_init__(self):
        integer("date", self.day, 1, 65535)
        integer("actor", self.actor, 1, 2**32 - 1)
        if type(self.action) is not str or self.action not in MINUTES:
            raise ValueError("action")
        if self.action in SHAPES + METHODS + ("retie",):
            integer("loop", self.loop, 1, 4)
        else:
            integer("no loop", self.loop, 0, 0)


@dataclass(frozen=True)
class Entry:
    """Accepted action and evidence. A released act may inform later work here."""
    act: Act
    witnessed: int = 0   # direct recognition by wing (1) and sky (2)
    released: bool = False

    def __post_init__(self):
        integer("witness", self.witnessed, 0, 3)
        flag("release", self.released)
        if type(self.act) is not Act or self.witnessed and self.act.action not in METHODS + ("retie",):
            raise ValueError("preparation witness")


@dataclass(frozen=True)
class Cloth:
    cord: int
    stall: trade.Ledger
    brace: int = 0
    wing: int = 0
    sky: int = 0
    pose: str = ""
    disc: str = ""
    sample: str = ""
    cuff: bool = False
    scrap: int = 0
    wear: int = 0
    minutes: int = 0

    @property
    def occupied(self):
        return sum(BITS[n - 1] for n in (self.brace, self.wing, self.sky) if n)

    @property
    def payload(self):
        return bytes((self.brace, self.wing, self.sky,
                      int(self.pose == "dive") | (int(self.disc == "sun") << 1)))


def _opening(job):
    # Account 4 is the bracer in this detached ledger, 8 the stall.
    terms = trade.Terms(lot=job.item, expiry=job.day + 4, limit=1, multiplier=trade.Q)
    stall = trade.Ledger(terms=terms, stock=1, balances=((4, 1), (8, 0), (90, 0), (99, 0)))
    return Cloth(job.lengths, stall)


def _apply(job, work, act):
    """Replay physical work from a confirmed occurrence. No live grants here."""
    name, x = act.action, act.loop
    if act.actor != job.crew[role(name)]:
        raise ValueError("wrong maker")
    if x and BITS[x - 1] & (job.blocked | work.occupied):
        raise ValueError("loop taken")
    updates = dict(minutes=work.minutes + MINUTES[name], wear=work.wear + 1)
    cost = 0
    if name in METHODS + ("retie",):
        if name == "retie":
            if work.brace != job.ties[0]:
                raise ValueError("no short tie")
            updates["scrap"] = 1
        elif work.brace:
            raise ValueError("already tied")
        cost = 1 if name == "short" else 2
        if job.ties[cost - 1] != x or cost == 1 and not job.short:
            raise ValueError("brace fit")
        updates["brace"] = x
    elif name == "buy":
        command = trade.quote(work.stall, actor=4, order=job.item)
        updates["stall"], _ = trade.decide(work.stall, command, act.day, (4, 8))
        updates["wear"] = work.wear
        cost = -1
    elif name == "cuff":
        if work.cuff:
            raise ValueError("already mended")
        updates["cuff"], cost = True, 1
    elif not work.brace:
        raise ValueError("loose edge")
    elif name in SHAPES:
        panel = "wing" if role(name) == 1 else "sky"
        if getattr(work, panel) or not job.reach[SHAPES.index(name)] & BITS[x - 1]:
            raise ValueError("panel fit")
        updates[panel] = x
        if panel == "wing":
            updates["pose"] = name
        else:
            updates.update(disc=name, sample="")
    else:
        mark = "" if name == "unpin" else name[4:]
        if work.sky or work.sample == mark:
            raise ValueError("sample")
        updates.update(sample=mark, wear=work.wear)
    if cost > work.cord:
        raise ValueError("cord")
    return replace(work, cord=work.cord - cost, **updates)


@dataclass(frozen=True)
class Frame:
    job: Job
    rows: tuple = ()
    work: Cloth = field(init=False)

    def __post_init__(self):
        if type(self.job) is not Job or type(self.rows) is not tuple or len(self.rows) > 12:
            raise ValueError("frame")
        date, spent, work = self.job.day, 0, _opening(self.job)
        for row in self.rows:
            if type(row) is not Entry or not date <= row.act.day <= self.job.day + 3:
                raise ValueError("lease")
            if date != row.act.day:
                date, spent = row.act.day, 0
            spent += MINUTES[row.act.action]
            if spent > 16:
                raise ValueError("closing time")
            work = _apply(self.job, work, row.act)
        object.__setattr__(self, "work", work)

    def dry(self, option, *, follow_pin=False):
        """Return fitting and protected knots separately. Inspection spends nothing."""
        flag("follow_pin", follow_pin)
        if type(option) is not str or option not in SHAPES:
            raise ValueError("option")
        job, w = self.job, self.work
        own, other = (w.wing, w.sky) if role(option) == 1 else (w.sky, w.wing)
        if own or not w.brace:
            return 0, 0
        i = SHAPES.index(option)
        taken = job.blocked | w.occupied
        possible = job.reach[i] & ~taken
        if other:
            return possible, possible
        raw = job.reach
        if follow_pin and w.sample and i < 2:
            raw = raw[:2] + (raw[SHAPES.index(w.sample)],) * 2
        return possible, safe(raw, taken)[i]

    def inspect(self, *, visible, turned=False):
        """Public geometry only. Even a guessed name or an event count can leak."""
        flag("turned", turned)
        if not flag("visible", visible):
            return {}
        w = self.work
        edge = ""
        if w.disc == "moon":
            edge = "A ring of tiny stitches." if turned else "A circle of daylight."
        return dict(loops=[w.brace, w.wing, w.sky], wing=w.pose, sky=w.disc, edge=edge,
                    pinned=w.sample, fit=[self.dry(s, follow_pin=True) for s in SHAPES])


@dataclass(frozen=True)
class Question:
    """Private evidence of a question at opening. Hearing words never pins a sample."""
    source: Frame
    session: int
    heard: tuple = ()
    closed: bool = False

    def __post_init__(self):
        integer("session", self.session, 1, 2**32 - 1)
        flag("closed", self.closed)
        if (type(self.source) is not Frame or self.source.work.wing or self.source.work.sky
                or not self.source.work.brace or self.source.rows[-1].act.day != self.source.job.day
                or type(self.heard) is not tuple or len(self.heard) > 2
                or any(type(m) is not str or m not in ("moon", "sun", "pass") for m in self.heard)):
            raise ValueError("question")

    def interrupt(self):
        return self if self.closed else replace(self, closed=True)

    def resume(self, frame, session, day, audience, *, willing, supported, release):
        """Only a new, current, private approach can recall the interrupted question."""
        integer("session", session, 1, 2**32 - 1)
        integer("date", day, 1, 65535)
        if (not self.closed or session <= self.session or day != self.source.job.day + 3
                or type(frame) is not Frame or frame.job != self.source.job
                or frame.rows[:len(self.source.rows)] != self.source.rows
                or type(audience) is not tuple or any(type(p) is not int for p in audience)
                or audience != frame.job.crew[1:] or "pass" in self.heard
                or type(willing) is not tuple or len(willing) != 2 or any(v is not True for v in willing)
                or not flag("supported", supported) or not flag("release", release)):
            return ""
        if frame.work.sky:
            return "You finished it."
        if frame.work.wing or frame.work.sample:
            return ""
        return "Shall I leave this wing loose?"


@dataclass(frozen=True)
class Request:
    """Bound to the complete prefix, including the sample and the material lot."""
    frame: Frame
    act: Act
    session: int

    def __post_init__(self):
        integer("session", self.session, 1, 2**32 - 1)
        if type(self.frame) is not Frame or type(self.act) is not Act:
            raise ValueError("request")


@dataclass(frozen=True)
class Check:
    """Fresh decision by the actor and live predicates at this one boundary."""
    approved: Request
    willing: bool
    revoked: bool = False
    title: bool = True
    access: bool = True
    assigned: bool = True
    support: bool = True
    grip: bool = True
    adapted: bool = False
    independent: bool = True
    seller: bool = True
    release: bool = False
    seen: int = 0
    identified: int = 0
    reserve: int = 0
    minutes: int = 16
    minimum: int = 0
    spare: int = 1
    policy: str = ""

    def __post_init__(self):
        if type(self.approved) is not Request:
            raise ValueError("approval")
        for f in fields(self):
            if f.type is bool:
                flag(f.name, getattr(self, f.name))
        for name, maximum in (("seen", 3), ("identified", 3), ("reserve", 3),
                              ("minutes", 16), ("minimum", 15), ("spare", 1)):
            integer(name, getattr(self, name), 0, maximum)
        if type(self.policy) is not str or self.policy and self.policy not in RULES:
            raise ValueError("policy")


def settle(frame, request, check, lives, journal=None):
    """Publish all or none. A retry only acknowledges the identical occurrence."""
    if (type(request) is not Request or type(check) is not Check or check.approved != request
            or type(frame) is not Frame or frame.job != request.frame.job
            or type(lives) is not ColdBioChain or lives.world_seed != 7):
        raise ValueError("foreign request")
    act = request.act
    if check.revoked or not (check.willing and check.title and check.access and check.assigned):
        raise ValueError("authority")
    actor = lives.resolve(act.actor, act.day)
    if not actor.alive or actor.home_district != 7:
        raise ValueError("absent")
    if not (check.support and (check.grip or check.adapted) and check.independent):
        raise ValueError("support")
    if act.action == "buy" and not check.seller:
        raise ValueError("stall closed")
    if check.minutes < MINUTES[act.action]:
        raise ValueError("shift")
    direct = check.seen & check.identified
    for i, person in enumerate(frame.job.crew[1:]):
        if direct & (1 << i):
            witness = lives.resolve(person, act.day)
            if not witness.alive or witness.home_district != 7:
                raise ValueError("absent witness")
    event = Entry(act, direct, check.release)
    prefix = request.frame.rows + (event,)
    if frame.rows != request.frame.rows:
        if frame.rows[:len(prefix)] == prefix:
            return frame
        raise ValueError("changed prefix")
    if check.policy:
        if type(journal) is not Journal:
            raise ValueError("missing history")
        current, _ = choose(frame, journal, check.policy, spare=check.spare, reserve=check.reserve,
                            minutes=check.minutes, minimum=check.minimum)
        if act.action != current:
            raise ValueError("changed choice")
    after = Frame(frame.job, prefix)
    if after.work.cord < check.reserve:
        raise ValueError("reserved cord")
    if check.minimum:
        for i, name in enumerate(SHAPES):
            if check.minimum & (1 << i) and not after.dry(name)[1]:
                raise ValueError("protected turn")
    return after


@dataclass(frozen=True)
class Journal:
    """Archive of accepted prefixes. No live session or grant survives."""
    visits: tuple = ()
    retired: tuple = ()  # (item, one-based occurrence) in this world and branch
    topics: tuple = ()

    def __post_init__(self):
        if (type(self.visits) is not tuple or len(self.visits) > 12
                or any(type(frame) is not Frame for frame in self.visits)
                or type(self.retired) is not tuple):
            raise ValueError("archive")
        items = {f.job.item: len(f.rows) for f in self.visits}
        for earlier, later in zip(self.visits, self.visits[1:]):
            a, b = earlier.job, later.job
            if (a.world, a.branch) != (b.world, b.branch) or a.day + 3 >= b.day:
                raise ValueError("overlap or mixed histories")
        if len(items) != len(self.visits):
            raise ValueError("reused lot")
        for key in self.retired:
            if (type(key) is not tuple or len(key) != 2 or any(type(n) is not int for n in key)
                    or not 1 <= key[1] <= items.get(key[0], 0)):
                raise ValueError("withdrawal")
        if self.retired != tuple(sorted(set(self.retired))):
            raise ValueError("duplicate withdrawal")
        if type(self.topics) is not tuple or len(self.topics) > len(NAMES):
            raise ValueError("topic capacity")
        owners = set()
        for topic in self.topics:
            if type(topic) is not Question or not topic.closed:
                raise ValueError("open session")
            source = topic.source
            if (source.job.crew[1] in owners
                    or not any(f.job == source.job and f.rows[:len(source.rows)] == source.rows
                               for f in self.visits)):
                raise ValueError("unsupported topic")
            owners.add(source.job.crew[1])

    def retire(self, source, revision):
        if type(source) is not Frame or source not in self.visits:
            raise ValueError("unmatched source")
        key = (source.job.item, integer("revision", revision, 1, len(source.rows)))
        return replace(self, retired=tuple(sorted(set(self.retired) | {key})))

    def check_next(self, job):
        if type(job) is not Job or len(self.visits) == 12:
            raise ValueError("appointment")
        if self.visits:
            last = self.visits[-1].job
            if ((last.world, last.branch) != (job.world, job.branch) or last.day + 3 >= job.day
                    or any(f.job.item == job.item for f in self.visits)):
                raise ValueError("unrelated appointment")

    def remember(self, job):
        """Last two personal folds, before filtering. One credit per exercised shape."""
        self.check_next(job)
        owner = job.crew[0]
        held, turns = {}, 0
        for frame in reversed(self.visits):
            positions = [(i, e) for i, e in enumerate(frame.rows, 1) if e.act.action in SHAPES]
            for i, row in positions:
                act = row.act
                if act.actor != owner:
                    continue
                turns += 1
                j = next(k for k in range(i - 1, 0, -1)
                         if frame.rows[k - 1].act.action in METHODS + ("retie",))
                brace = frame.rows[j - 1]
                side = role(act.action)
                if (i == positions[0][0] and brace.act.actor == job.crew[side]
                        and brace.witnessed & side and row.released and brace.released
                        and (frame.job.item, i) not in self.retired
                        and (frame.job.item, j) not in self.retired):
                    before = frame.job.blocked | BITS[brace.act.loop - 1]
                    if safe(frame.job.reach, before)[SHAPES.index(act.action)] & BITS[act.loop - 1]:
                        held.setdefault(act.action, act.day)
                if turns == 2:
                    return held
        return held

    def save(self):
        # Include all derived state so a replay also checks the local payload,
        # paid work, wear and exact OB4 posting. This is a diagnostic encoding.
        topics = [(q.source.job.item, len(q.source.rows), q.session, q.heard) for q in self.topics]
        body = [[(asdict(f.job), [asdict(e) for e in f.rows], asdict(f.work),
                  f.work.payload.hex()) for f in self.visits], self.retired, topics]
        return json.dumps(body, separators=(",", ":"), sort_keys=True).encode("ascii")

    @classmethod
    def load(cls, raw, root):
        if (type(raw) is not bytes or len(raw) > 65536 or type(root) is not bytes
                or sha256(raw).digest() != root):
            raise ValueError("untrusted cut")
        try:
            visits, retired, topics = json.loads(raw)
            frames = []
            for job, rows, _, _ in visits:
                job["crew"] = tuple(job["crew"])
                entries = tuple(Entry(Act(**r["act"]), r["witnessed"], r["released"]) for r in rows)
                frames.append(Frame(Job(**job), entries))
            by_item = {f.job.item: f for f in frames}
            closed = []
            for item, n, session, words in topics:
                frame = by_item[integer("item", item, 1, 2**32 - 1)]
                prefix = frame.rows[:integer("topic", n, 1, len(frame.rows))]
                closed.append(Question(Frame(frame.job, prefix), session, tuple(words), True))
            rebuilt = cls(tuple(frames), tuple(tuple(p) for p in retired), tuple(closed))
        except (TypeError, ValueError, KeyError, RecursionError) as exc:
            raise ValueError("malformed cut") from exc
        if rebuilt.save() != raw:
            raise ValueError("replay mismatch")
        return rebuilt


def choose(frame, journal, rule=RULES[-1], *, spare=1, reserve=0, minutes=16, minimum=0):
    """After the work goal wins. Neither attendance nor a preferred shape is an input."""
    if (type(frame) is not Frame or type(journal) is not Journal or type(rule) is not str
            or rule not in RULES or frame.work.brace):
        raise ValueError("comparison")
    integer("discretion", spare, 0, 1)
    integer("reserve", reserve, 0, 3)
    integer("minutes", minutes, 0, 16)
    integer("minimum", minimum, 0, 15)
    job = frame.job
    if rule == RULES[-1]:
        memory = journal.remember(job)
    else:
        journal.check_next(job)
        memory = {}
    scores = []
    for cost, (name, x) in enumerate(zip(METHODS, job.ties), 1):
        if (not job.short and name == "short" or job.blocked & BITS[x - 1]
                or cost + reserve > frame.work.cord or MINUTES[name] > minutes):
            continue
        keep = safe(job.reach, job.blocked | BITS[x - 1])
        if any(minimum & (1 << i) and not mask for i, mask in enumerate(keep)):
            continue
        wanted = SHAPES if rule == RULES[3] else memory
        benefit = sum(bool(keep[SHAPES.index(t)]) for t in wanted)
        if rule == RULES[1]:
            benefit = int(x == 2)
        if rule == RULES[2]:
            benefit = int(cost == 2)
        scores.append((-benefit, cost, name))
    if not scores:
        return None, memory
    budget = min(cost for _, cost, _ in scores) + spare
    return min(score for score in scores if score[1] <= budget)[2], memory


def _do(frame, day, name, loop=0, *, seen=0, release=True, lives=None, policy="", journal=None):
    """Directed control. Every step supplies a new personal decision."""
    act = Act(day, frame.job.crew[role(name)], name, loop)
    request = Request(frame, act, len(frame.rows) + 1)
    proof = Check(request, True, release=release, seen=seen, identified=seen, policy=policy)
    return settle(frame, request, proof, lives if lives is not None else ColdBioChain(7), journal)


def _fit(frame, date, name, lives):
    possible, protected = frame.dry(name)
    if not protected or not possible:
        raise ValueError("wait for another opening")
    return _do(frame, date, name, loops(protected)[0], lives=lives)


def prepare(job, journal, lives, *, seen, rule=RULES[-1]):
    """Directed appointment. A separate personal decision puts spare cord on a sleeve."""
    frame = Frame(job)
    method, memory = choose(frame, journal, rule)
    if method is None:
        raise ValueError("no brace")
    x = job.ties[METHODS.index(method)]
    frame = _do(frame, job.day, method, x, seen=seen, lives=lives, policy=rule, journal=journal)
    if frame.work.cord:
        frame = _do(frame, job.day, "cuff", lives=lives)
    return frame, memory


def finish(frame, bird, disc, lives):
    """Both makers eventually attend in this control. The sky maker can go first."""
    if bird not in SHAPES[:2] or disc not in SHAPES[2:]:
        raise ValueError("choices")
    day = frame.job.day
    early = bool(frame.dry(bird)[1])
    if early:
        frame = _fit(frame, day, bird, lives)
    frame = _fit(frame, day + 1, disc, lives)
    if not early:
        frame = _fit(frame, day + 2, bird, lives)
    return frame, early


def rehearsal(rule=RULES[-1], poses=(0,) * 12, *, missed=(), withdrawals=(),
              substitute=False, cut=0, sky=(0,) * 12):
    """Twelve directed bookings. Each appointment has separate tools and lots."""
    for answers in (poses, sky):
        if (type(answers) is not tuple or len(answers) != 12
                or any(type(a) is not int or a not in (0, 1) for a in answers)):
            raise ValueError("choices")
    flag("substitute", substitute)
    integer("cut", cut, 0, 11)
    if type(missed) is not tuple or type(withdrawals) is not tuple:
        raise ValueError("visits")
    for n in missed:
        integer("missed visit", n, 1, 12)
    schedule = {}
    for change in withdrawals:
        if type(change) is not tuple or len(change) != 2 or type(change[1]) is not tuple:
            raise ValueError("withdrawal schedule")
        date, sources = change
        if integer("withdrawal date", date, 2, 12) in schedule:
            raise ValueError("duplicate date")
        schedule[date] = sources
    journal, lives, rows = Journal(), ColdBioChain(7), []
    for n in range(12):
        for old in schedule.get(n + 1, ()):
            source = journal.visits[integer("source", old, 1, n) - 1]
            journal = journal.retire(source, 1)
        c, a = (BRACER, WING) if n % 2 == 0 else (WING, BRACER)
        if n == 1 and substitute:
            a = OTHER
        day = 1 + 21 * n
        job = Job(item=n + 1, day=day, crew=(c, a, SKY), cut=tuple(CUTS)[n % 3], short=n != 0)
        frame, memory = prepare(job, journal, lives, seen=int(n + 1 not in missed), rule=rule)
        frame, early = finish(frame, SHAPES[poses[n]], SHAPES[2 + sky[n]], lives)
        journal = replace(journal, visits=journal.visits + (frame,))
        if n + 1 == cut:
            saved = journal.save()
            journal = Journal.load(saved, sha256(saved).digest())
            lives = ColdBioChain.load(7, lives.save())
        w = frame.work
        rows.append(dict(day=day, fit=job.cut, bracer=NAMES[c], wing=NAMES[a], sky=NAMES[SKY],
                         pose=w.pose, disc=w.disc, method=frame.rows[0].act.action, loop=w.brace,
                         cost=job.lengths - w.cord - int(w.cuff), first="wing" if early else "sky",
                         wingLoop=w.wing, skyLoop=w.sky, credit=sorted(memory.values()),
                         cuff=w.cuff, effect=_effect(frame)))
    return rows, journal


def _effect(frame):
    person, day = NAMES[frame.job.crew[0]], frame.job.day
    if (frame.job.lengths != 2 or frame.work.cord or frame.work.scrap
            or not frame.work.stall.stock or not frame.work.brace):
        raise ValueError("unsupported sleeve account")
    if frame.work.cuff:
        return f"Day {day}. {person} binds a frayed cuff with the last length."
    return f"Day {day}. Both lengths hold the shade. {person} rolls the frayed cuff back."


def _repair():
    """A paid alternative to leaving the lower panel folded."""
    scenes = []
    frame = Frame(Job())

    def show(day, title, text):
        w = frame.work
        scenes.append(dict(day=day, title=title, text=text, brace=w.brace, wing=w.wing, sky=w.sky,
                           cord=w.cord, coin=dict(w.stall.balances)[4], scrap=w.scrap,
                           cuff=w.cuff, minutes=w.minutes, revision=len(frame.rows)))

    show(1, "Above the ovens", "The rail takes the weight. Two tabs hang loose.")
    frame = _do(frame, 1, "short", 4)
    # Confirm the alternative in a separate immutable branch.
    if not _do(frame, 1, "cuff").work.cuff:
        raise ValueError("no competing use")
    show(1, "One length left", "Iva ties the edge straight across. There is enough left for a cuff.")
    frame = _do(frame, 1, "rise", 1)
    if frame.dry("moon")[0] or not frame.dry("sun")[0]:
        raise ValueError("wrong blocked tab")
    show(1, "A bird before work", "Milo lifts the white wing. The last loop for the moon is taken.")
    show(2, "The flap stays folded", "Rin tries the hem against the seam and leaves it loose.")
    frame = _do(frame, 4, "buy")
    show(4, "The counter", "Iva buys the last length. The short knot still holds.")
    frame = _do(frame, 4, "retie", 2)
    if frame.work.wing != 1 or any(frame.dry(s)[0] != 8 for s in SHAPES[2:]):
        raise ValueError("failed repair")
    show(4, "Around the back", "Iva cuts the old cord and keeps the scrap. The cuff will have to wait.")
    frame = _do(frame, 4, "moon", 4)
    show(4, "Leave me the moon", "Rin turns the edge over. Tiny stitches go all the way round.")
    return scenes


def studio():
    """Detached, developer-only inspection. All usable knots come from the model."""
    fits = []
    for key, (label, raw, ties) in CUTS.items():
        methods = []
        for name, x in zip(METHODS, ties):
            placed = _do(Frame(Job(cut=key)), 1, name, x)
            cost = placed.job.lengths - placed.work.cord
            if placed.work.cord:
                placed = _do(placed, 1, "cuff")
            kept, pairs, first = scan(raw, placed.work.occupied)
            if kept != safe(raw, placed.work.occupied):
                raise ValueError("dry fit mismatch")
            methods.append(dict(id=name, loop=x, cost=cost, pairs=pairs, safe=list(map(loops, kept)),
                                first=first, effect=_effect(placed)))
        fits.append(dict(id=key, label=label, reach=list(map(loops, raw)), methods=methods))
    histories = {key: rehearsal(**options)[0] for key, options in (
        ("seen", {}), ("missed", dict(missed=(1,))),
        ("withdrawn", dict(withdrawals=((2, (1,)),))),
        ("substitute", dict(substitute=True)), ("dive", dict(poses=(1,) + (0,) * 11)))}

    def total(rule, bird):
        rows, _ = rehearsal(rule, (bird,) * 12)
        return [sum(r["first"] == "wing" for r in rows), sum(r["cost"] for r in rows)]

    trials = [dict(rule=r, rise=total(r, 0), dive=total(r, 1)) for r in RULES]
    return dict(fits=fits, histories=histories, trials=trials, repair=_repair())
