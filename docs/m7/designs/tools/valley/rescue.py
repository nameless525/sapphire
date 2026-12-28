"""The Bronze Watch. A bounded, offline LC0/LC7/LC17 authoring check.

One later winter shift, two consenting carriers and a water schedule hidden
from them. The board contains only public, current offers. An assignment is
a possibility before signing, never a booking, player command or payment.
The Studio report considers all admitted tides, never a live hidden tide.
"""
from dataclasses import dataclass, field, replace
from functools import lru_cache
from itertools import product
from typing import Optional

from .fixtures import flag, integer
from .workshop import relay

if "." in __package__:
    from ..test_m7_listener_timing import Cut, bits
else:
    from test_m7_listener_timing import Cut, bits


VOLUNTEERS = ("Iva", "Kit", "Ren", "Player")
ROLES = ("bell", "winch", "shelter")
REN = 1 << VOLUNTEERS.index("Ren")
COUNT = tuple(bin(i).count("1") for i in range(256))


@dataclass(frozen=True)
class Board:
    margin: int
    duties: int             # smallest mask attaining the minimum
    neighbors: int
    critical: int           # single withdrawals breaking full coverage
    repairs: tuple          # (duty, volunteer) edges repairing the entire board
    matching: tuple         # one volunteer index per duty, -1 for unfilled


def hall(offers, present):
    """Maximum coverage, pre-signing withdrawal margin and all single repairs.

    Independent resources, one common interval. A negative minimum is minus
    the shortfall (add that many universal hands and apply Hall). One new
    edge must improve *every* deficient neighborhood and can add at most one.
    """
    integer("posted volunteers", present, 0, 255)
    if type(offers) is not tuple or not 1 <= len(offers) <= 8:
        raise ValueError("duty count")
    rows = tuple(integer("offer", row, 0, 255) & present for row in offers)
    n = bytearray(1 << len(rows))
    margin, worst, tight = 8, 0, 0
    common, outside = len(n) - 1, present
    for subset in range(1, len(n)):
        low = subset & -subset
        hands = n[subset] = n[subset ^ low] | rows[low.bit_length() - 1]
        slack = COUNT[hands] - COUNT[subset]
        if slack < margin:
            margin, worst = slack, subset
        if slack < 0:
            common &= subset
            outside &= ~hands
        elif slack == 0:
            # A single withdrawal can break only a tight neighborhood.
            tight |= hands
    repairs = tuple(product(bits(common), bits(outside))) if margin == -1 else ()

    # Reassign only these hypothetical offers. No previously won ticket moves.
    owners = [-1] * 8

    def augment(duty, seen):
        for hand in bits(rows[duty]):
            if hand in seen:
                continue
            seen.add(hand)
            if owners[hand] < 0 or augment(owners[hand], seen):
                owners[hand] = duty
                return True
        return False

    for duty in range(len(rows)):
        augment(duty, set())
    matching = [-1] * len(rows)
    for hand, duty in enumerate(owners):
        if duty >= 0:
            matching[duty] = hand
    return Board(margin, worst, n[worst], tight if margin == 0 else 0, repairs, tuple(matching))


@dataclass(frozen=True)
class Shift:
    """Owner inputs for one common interval. Bits follow VOLUNTEERS.

    Grants include current venue, travel, tool and qualification checks,
    in role order plus survey. Lesson bits mean Ren at the winch then Kit
    at the bell. Practice and renewed offer are separate owner receipts.
    """
    absent: int = 0
    grants: tuple = (15, 15, 15, 15)
    practice: int = 3
    renewed: int = 3
    epoch: int = 1          # pins the interval, identities and authority revisions

    def __post_init__(self):
        integer("absent", self.absent, 0, 15)
        if type(self.grants) is not tuple or len(self.grants) != 4:
            raise ValueError("duty grants")
        for row in self.grants:
            integer("duty grants", row, 0, 15)
        integer("practice", self.practice, 0, 3)
        integer("renewed offer", self.renewed, 0, 3)
        integer("shift epoch", self.epoch, 1, 2**64 - 1)

    def boards(self, lessons, player):
        present = (15 if flag("player", player) else 7) & ~self.absent
        trained = (1 << integer("lessons", lessons, 0, 2)) - 1
        posted = trained & self.practice & self.renewed
        rows = (1 | (posted & 2), 1 | (REN if posted & 1 else 0), 14)
        offers = tuple(row & grant for row, grant in zip(rows, self.grants))
        duty = hall(offers, present)
        survey = hall(offers, present & ~REN) if present & REN & self.grants[3] else None
        return duty, survey


CHANNELS = ("speech", "visual", "tactile", "bell", "muffled", "private")


def hearing_witness():
    """D18 G13 junction. Decimetres, half dB, and two 0.5 m endpoint legs.

    These parallel doors suffice here. Every possible three-door detour
    already exceeds the Normal distance cap. See hearing/controls.rs.
    """
    out = {}
    for key, middle, loss in (("open", True, 26), ("closed", False, 26), ("muffled", False, 16)):
        best = []
        for i, (dm, q1) in enumerate(((80, 2), (50, 10), (30, loss))):
            q2 = 2 + (2 * dm + 4) // 5 + 2
            if (i != 1 or middle) and q2 <= 28 and q1 <= 24:
                best.append((q1 > 12, q2, q1, 4096 + i))
        if best:
            dull, distance, loss, route = min(best)
            band = "muffled" if dull else "clear"
        else:
            band, distance, loss, route = "inaudible", None, None, None
        out[key] = dict(band=band, distance_q2=distance, loss_q1=loss, route=route)
    return out


@dataclass(frozen=True)
class Notice:
    """One survey occurrence and one optional forward, in gameplay beats.

    Local slots 0..3 mean Ren, assigned keeper, Sela and Oren. Grants are
    directed 4x4 masks at receipt, relay and use. All other masks are local
    slots. Owners attest the current lifetimes, language, accepted meaning,
    root support and the revision for this shift. The latter must survive a
    recheck even when a withdrawal happens on a no-carry control.
    """
    grants: tuple = (65535, 65535, 65535)
    live: int = 15
    understood: int = 15
    readable: int = 15
    clear: int = 12         # actual Clear recipients of the keeper's forward
    frozen: tuple = (0, 0)
    epochs: tuple = (1, 1, 1)
    keeper: str = "Kit"
    root: int = 81
    parent: int = 81
    forward: int = 82
    sent: int = -1
    repeated: int = 0
    verified: bool = True
    willing: bool = True
    hatch: bool = True

    def __post_init__(self):
        for rows, size, high in ((self.grants, 3, 65535), (self.frozen, 2, 15)):
            if type(rows) is not tuple or len(rows) != size:
                raise ValueError("notice cuts")
            for row in rows:
                integer("notice mask", row, 0, high)
        for mask in (self.live, self.understood, self.readable, self.clear):
            integer("notice slots", mask, 0, 15)
        if type(self.keeper) is not str or self.keeper not in VOLUNTEERS:
            raise ValueError("keeper")
        if type(self.epochs) is not tuple or len(self.epochs) != 3:
            raise ValueError("notice epochs")
        for epoch in self.epochs:
            integer("notice epoch", epoch, 1, 2**64 - 1)
        for stamp in (self.root, self.parent, self.forward):
            integer("occurrence", stamp, 1, 2**64 - 1)
        for step in (self.sent, self.repeated):
            integer("notice beat", step, -1, 32)
        for allowed in (self.verified, self.willing, self.hatch):
            flag("notice check", allowed)

    def shared_at(self, channel, heard_at, *, epoch=1):
        """First opening with an agreed meaning, or no usable shared signal.

        S2/S3 delivery cannot affect that beat's earlier choice. A visual
        board and a raised notice each need their own readability evidence.
        The bell alone identifies no ramp. A private cue stays private.
        """
        if type(channel) is not str or channel not in CHANNELS:
            raise ValueError("channel")
        integer("heard_at", heard_at, 1, 32)
        integer("epoch", epoch, 1, 2**64 - 1)
        if (not self.verified or not self.willing or self.sent >= self.repeated
                or self.parent != self.root or self.forward == self.root
                or self.epochs != (epoch,) * 3 or channel == "bell"):
            return None
        first, second, current = self.grants
        if channel == "private":
            second &= ~(1 << (4 * 1 + 3))
        # An earlier grant cannot be borrowed at a later cut.
        graph = (2, 12, 0, 0)
        available = self.live & ~self.frozen[0]
        keeper = relay(graph, 1, available, first & second & current)
        if channel in ("visual", "tactile"):
            keeper &= self.readable & self.understood
        else:
            key = "muffled" if channel == "muffled" else "open" if self.hatch else "closed"
            band = hearing_witness()[key]["band"]
            cut = Cut(self.sent + 1, self.frozen[0], ())
            _, keeper = cut.hear(keeper if band == "clear" else 0,
                                 keeper if band == "muffled" else 0, self.understood)
        audience = relay(graph, keeper, self.live & ~self.frozen[1], second & current)
        if channel in ("visual", "tactile"):
            audience &= self.readable
        else:
            cut = Cut(self.repeated + 1, self.frozen[1], ())
            _, audience = cut.hear(audience & self.clear, 0, self.understood)
        if audience & self.understood != 12:
            return None
        return max(heard_at, self.repeated + 1)


ACTORS = ("Sela", "Oren")
PLACES = ("Weigh-house", "Boathouse", "North fork", "South fork", "West", "East",
          "High stair", "Shelter")
WEST, EAST, STAIR, SHELTER = range(4, 8)
RAMPS = (WEST, EAST, STAIR)
EXITS = ((2,), (3,), RAMPS, RAMPS, (7,), (7,), (7,), (7,))
SUPPORTS = ((), (), (), (), (0,), (1,), (2,), ())


def _sequence(name, row, low, high):
    if type(row) is not tuple or not low <= len(row) <= high:
        raise ValueError(name)


@dataclass(frozen=True)
class Crossing:
    """Single-interval moves. Longer paths use forced transit vertices.

    Cargo is two immutable manifests of (lot, kg). Each body weighs 60 kg.
    A vertex's support contacts apply throughout that interval. Empty sets
    mean solid ground. The refuge must be held until the final check.
    """
    exits: tuple = EXITS
    supports: tuple = SUPPORTS
    start: tuple = (0, 1)
    shelter: int = SHELTER
    cargo: tuple = (((201, 20),), ((202, 8), (203, 12)))

    def __post_init__(self):
        _sequence("vertices", self.exits, 1, 16)
        size = len(self.exits)
        _sequence("supports", self.supports, size, size)
        _sequence("start", self.start, 2, 2)
        for row in self.exits:
            _sequence("moves", row, 0, 4)
            for v in row:
                integer("destination", v, 0, size - 1)
            if len(set(row)) != len(row):
                raise ValueError("duplicate move")
        for v in (*self.start, self.shelter):
            integer("vertex", v, 0, size - 1)
        if self.exits[self.shelter] != (self.shelter,):
            raise ValueError("shelter must hold")
        for row in self.supports:
            _sequence("support contacts", row, 0, 16)
            for tile in row:
                integer("support tile", tile, 0, 15)
        _sequence("manifests", self.cargo, 2, 2)
        seen = set()
        for row in self.cargo:
            _sequence("manifest", row, 0, 8)
            for item in row:
                _sequence("lot", item, 2, 2)
                lot, kg = item
                integer("lot", lot, 1, 2**64 - 1)
                integer("cargo kg", kg, 1, 2**32 - 1)
                if lot in seen:
                    raise ValueError("lot already carried")
                seen.add(lot)

    def loads(self, position):
        """D42 IS7. Deduplicate two feet, distribute remainders by tile key."""
        _sequence("position", position, 2, 2)
        loads = {}
        for vertex, mass in zip(position, self.masses):
            integer("position", vertex, 0, len(self.exits) - 1)
            tiles = sorted(set(self.supports[vertex]))
            if tiles:
                quotient, extra = divmod(mass, len(tiles))
                for i, tile in enumerate(tiles):
                    loads[tile] = loads.get(tile, 0) + quotient + (i < extra)
        return tuple(sorted(loads.items()))

    @property
    def masses(self):
        return tuple(60 + sum(kg for _, kg in items) for items in self.cargo)


@dataclass(frozen=True)
class Beat:
    """One immutable owner snapshot per world and beat.

    Capacity and grants cover occupancy. Blocks apply to directed arcs
    during this interval. Sweeps are conflicting (fromA,toA,fromB,toB)
    traces. Observation is a *common*, already released symbol. Empty means
    no observation. Never put a private, unauthenticated or pending cue here.
    """
    capacity: tuple = (1, 1, 1, 1, 1, 1, 1, 2)
    permits: tuple = (255, 255)
    limits: tuple = (80, 80, 80)
    blocked: tuple = ()
    sweeps: tuple = ()
    observation: str = ""

    def index(self, vertices, tiles):
        """Validate the complete snapshot before expanding a policy."""
        _sequence("capacity", self.capacity, vertices, vertices)
        _sequence("permits", self.permits, 2, 2)
        _sequence("limits", self.limits, tiles, 16)
        for seats in self.capacity:
            integer("seats", seats, 0, 2)
        for actor in self.permits:
            integer("permit", actor, 0, (1 << vertices) - 1)
        for limit in self.limits:
            integer("support kg", limit, 0, 65535)
        for rows, width, bound in ((self.blocked, 2, 64), (self.sweeps, 4, 4096)):
            _sequence("closures", rows, 0, bound)
            for arc in rows:
                _sequence("arc", arc, width, width)
                for v in arc:
                    integer("arc vertex", v, 0, vertices - 1)
        if type(self.observation) is not str or len(self.observation) > 64:
            raise ValueError("observation")
        return _Closures(frozenset(self.blocked), frozenset(self.sweeps))

    def unsafe(self, position, loads):
        for v, grants in zip(position, self.permits):
            if not grants & (1 << v):
                return "passage not permitted"
            if self.capacity[v] < position.count(v):
                return "insufficient places"
        for tile, kg in loads:
            if kg > self.limits[tile]:
                return f"tile {tile} carries {kg} kg above its {self.limits[tile]} kg limit"
        return ""


@dataclass(frozen=True)
class _Closures:
    blocked: frozenset
    sweeps: frozenset

    def conflict(self, origin, dest):
        a, b = origin
        x, y = dest
        if a != b and (x, y) == (b, a):
            return "narrow crossing swap"
        if (a, x) in self.blocked or (b, y) in self.blocked:
            return "closed route"
        if (a, x, b, y) in self.sweeps:
            return "swept conflict"
        return ""


@dataclass(frozen=True)
class Loss:
    """One failed condition, or one losing continuation for each move.

    Choices share suffixes. Walk as a DAG, never expand into a JSON tree.
    """
    beat: int
    position: tuple
    worlds: tuple
    reason: str
    choices: tuple = field(default=(), repr=False)


@dataclass(frozen=True)
class Proof:
    paths: tuple            # paired positions per world, empty on failure
    failure: Optional[Loss]
    checks: int             # interval checks, excluding occupancy, setup and output


def solve(crossing, schedules):
    """Perfect recall for exogenous reports. No path-dependent scouting.

    A joint action must work for all schedules with the same observation
    history. At the next beat recurse on *each* refinement of that class.
    By induction these conditions suffice and are necessary. At most
    32 x 16² x 4² x 3 interval checks, since classes partition schedules.
    """
    if type(crossing) is not Crossing:
        raise ValueError("crossing")
    _sequence("schedules", schedules, 1, 3)
    _sequence("beats", schedules[0], 1, 33)
    length = len(schedules[0])
    tiles = max((v for row in crossing.supports for v in row), default=-1) + 1
    closures = {}
    for w, schedule in enumerate(schedules):
        _sequence("horizon", schedule, length, length)
        for t, frame in enumerate(schedule):
            if type(frame) is not Beat:
                raise ValueError("beat")
            closures[w, t] = frame.index(len(crossing.exits), tiles)

    @lru_cache(None)
    def refine(worlds, t):
        groups = {}
        for w in worlds:
            groups.setdefault(schedules[w][t].observation, []).append(w)
        return tuple(tuple(group) for group in groups.values())

    checks = 0
    policy = {}
    distribution = lru_cache(None)(crossing.loads)

    @lru_cache(None)
    def loss(t, group, pos):
        nonlocal checks
        loads = distribution(pos)
        for w in group:
            why = schedules[w][t].unsafe(pos, loads)
            if why:
                return Loss(t, pos, (w,), why)
        if t + 1 == length:
            if pos == (crossing.shelter, crossing.shelter):
                return None
            return Loss(t, pos, group, "deadline")
        children = refine(group, t + 1)
        failures = []
        for dest in product(*(crossing.exits[v] for v in pos)):
            for w in group:
                checks += 1
                why = closures[w, t].conflict(pos, dest)
                if why:
                    failures.append((dest, Loss(t, pos, (w,), why)))
                    break
            else:
                for child in children:
                    refused = loss(t + 1, child, dest)
                    if refused is not None:
                        failures.append((dest, refused))
                        break
                else:
                    for w in group:
                        policy[t, w, pos] = dest
                    return None
        return Loss(t, pos, group, "no common move", tuple(failures))

    worlds = range(len(schedules))
    for group in refine(worlds, 0):
        failed = loss(0, group, crossing.start)
        if failed is not None:
            loss.cache_clear()
            return Proof((), failed, checks)
    paths = []
    for w in worlds:
        path = [crossing.start]
        for t in range(length - 1):
            path.append(policy[t, w, path[-1]])
        paths.append(tuple(path))
    loss.cache_clear()
    return Proof(tuple(paths), None, checks)


def tide(stair, light, reveal=None):
    """Leave at 0, commit at 1, cross at 2, hold the shelter at 3.

    The weak ramp supports exactly Oren's body and crate without his
    12 kg kit. Left gear remains in custody at the boathouse.
    """
    flag("stair", stair)
    flag("light", light)
    if reveal is not None:
        integer("reveal", reveal, 1, 33)
    route = Crossing()
    if light:
        route = replace(route, cargo=(route.cargo[0], route.cargo[1][:1]))
    allowed = 255 if stair else 255 ^ (1 << STAIR)
    schedules = []
    for weak in (WEST, EAST):
        load = (68, 80, 80) if weak == WEST else (80, 68, 80)
        schedules.append(tuple(Beat(permits=(allowed, allowed), limits=load,
                                    observation=PLACES[weak] if t == reveal else "")
                               for t in range(4)))
    return route, tuple(schedules)


def _policy(paths, schedules):
    """Translate a winning proof into orders using only shared fork reports."""
    orders = {}
    for path, schedule in zip(paths, schedules):
        cue = schedule[1].observation
        moves = tuple(PLACES[v] for v in path[2])
        if orders.setdefault(cue, moves) != moves:
            raise ValueError("inconsistent fork directions")
    return [dict(observed=cue, **dict(zip(ACTORS, moves))) for cue, moves in orders.items()]


def watch(*, lessons=2, stair=False, light=True, player=True, channel="speech", heard_at=1,
          shift=Shift(), notice=Notice()):
    """Studio-only preview. Try preserving the surveyor's time first.

    Only jointly feasible plans get an assignment. A public hypothetical
    order can use 'orders' alone. Route by hidden tide is developer evidence.
    """
    if type(shift) is not Shift or type(notice) is not Notice:
        raise ValueError("watch inputs")
    duty, survey = shift.boards(lessons, player)
    shared = notice.shared_at(channel, heard_at, epoch=shift.epoch)
    if survey is not None and survey.matching[0] != VOLUNTEERS.index(notice.keeper):
        shared = None
    board = duty
    route, schedules = tide(stair, light)
    proof = solve(route, schedules)
    using_survey = False
    if proof.failure and survey is not None and survey.margin >= 0 and shared is not None:
        _, schedules = tide(stair, light, shared)
        proof = solve(route, schedules)
        using_survey = True
        board = survey

    assignment, routes, orders = {}, [], []
    withdrawals, critical = None, []
    won = board.margin >= 0 and proof.failure is None
    if won:
        assignment = dict(zip(ROLES, (VOLUNTEERS[i] for i in board.matching)))
        withdrawals = board.margin
        essential = board.critical
        if using_survey:
            assignment["survey"] = "Ren"
            # No report-free strategy worked. Losing the sole surveyor
            # breaks this plan even if the other duties have slack.
            withdrawals = 0
            essential |= REN
            reason = "Ren can survey. Both carriers know which ramp is weak before they commit."
        else:
            reason = "The high stair and a lighter load work on either tide without a warning."
        critical = [VOLUNTEERS[i] for i in bits(essential)]
        orders = _policy(proof.paths, schedules)
        for weak, path, schedule in zip((WEST, EAST), proof.paths, schedules):
            row = dict(weak=PLACES[weak], observed=schedule[1].observation)
            for i, actor in enumerate(ACTORS):
                row[actor] = [PLACES[position[i]] for position in path]
            routes.append(row)
    elif duty.margin < 0:
        jobs = ", ".join(ROLES[i] for i in bits(duty.duties))
        reason = f"The watch is short by {-duty.margin}. Too few volunteers cover {jobs}."
    elif not stair and not light:
        reason = "Two heavy loads need separate strong crossings. Only one is open."
    elif survey is None:
        reason = "No surveyor is available for this shift."
    elif survey.margin < 0:
        board = survey
        reason = "The watch needs Ren on duty at the same time as the survey."
    elif shared is not None and shared > 1:
        reason = "The warning arrives after both carriers must commit."
    else:
        reason = "Neither choice of ramp is safe on both tides without a shared warning."

    return dict(lessons=lessons, stair=stair, light=light, player=player,
                channel=channel, heard_at=heard_at, guaranteed=won, reason=reason,
                margin=duty.margin, survey_margin=None if survey is None else survey.margin,
                bottleneck=[ROLES[i] for i in bits(board.duties)],
                withdrawals=withdrawals, critical=critical, assignment=assignment,
                routes=routes, orders=orders, load_kg=list(route.masses))


def summary():
    """All 144 authored combinations. JSON values only, no booking side effects."""
    cases = [watch(lessons=m, stair=h, light=l, player=p, channel=c)
             for m, h, l, p, c in product(range(3), (False, True), (False, True),
                                         (False, True), CHANNELS)]
    return dict(title="The Bronze Watch", actors=list(ACTORS), cases=cases)
