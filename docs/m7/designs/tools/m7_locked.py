"""S105/S108 fixed-date experiment. No provider, device or release sign-off.

A legacy row costs one unit in each pass. A new isolated kernel must justify
each packet price independently. Never infer prices from lane count alone.
"""
from functools import lru_cache
from pathlib import Path
from struct import Struct
import sys
from types import MappingProxyType
from typing import Mapping, NamedTuple

if __package__:
    from . import m7_pressure as pressure
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_pressure as pressure

integer = pressure.integer
pin = pressure._source  # The same eight generation references used by incident approval.
# Physical (not save) format. 20 widths + layout tag + eight reserved zeros.
PREFIX = Struct("<4s20B8x")
SLOT = 32
EXTENT = PREFIX.size + SLOT * len(pressure.GROUPS)


def canonical(image):
    """Cook or cold-compare the ORD1 payload from the checked named directory."""
    atlas = pressure.Atlas(image)
    rows = [pressure.read(image, atlas, i) for i in range(len(pressure.GROUPS))]
    return PREFIX.pack(b"ORD1", *(len(r)//4 for r in rows)) + b"".join(
        row.ljust(SLOT, b"\0") for row in rows)


@pressure._issued_reader
class Direct:
    """Only local activation may acquire this logical reader. Never save addresses."""
    __slots__ = ("__weakref__",)

    @staticmethod
    def _build(image, payload):
        if type(payload) is not bytes or len(payload) != EXTENT or payload != canonical(image):
            raise ValueError("invalid physical layout")
        return payload

    def __reduce_ex__(self, protocol):
        raise TypeError("restore from the sealed content root")

    def _payload(self, image):
        pin = Direct._receipt(self)
        pressure._check_pin(image, pin)
        return pin[-1]

    def check(self, image):
        """Independently validate a submitted lease during off-step approval."""
        if Direct._payload(self, image) != canonical(image):
            raise ValueError("physical layout differs from the activated source")

    def get(self, image, index):
        payload = Direct._payload(self, image)
        integer(index, 0, len(pressure.GROUPS)-1)
        start = PREFIX.size + SLOT * index
        return payload[start:start + 4 * payload[4+index]]


class Tariff(NamedTuple):
    # Cost in whole WU for lengths 1..4. None means unsupported.
    prepare: tuple
    fold: tuple


class Work(NamedTuple):
    background: int
    live: int
    lookups: int
    yield_update: int
    guard: int
    prepare: int
    fold: int
    extra: int

    @property
    def total(self):
        return sum(self)


class Block(NamedTuple):
    start: int
    stop: int
    cost: int


def partition(cost, cuts, *, count=10):
    """Least-cost contiguous exact cover. A bit i forbids crossing after row i."""
    integer(count, 1, 10)
    integer(cuts, 0, (1 << (count-1))-1)
    if type(cost) is not tuple or len(cost) != 4:
        raise ValueError("four packet prices required")
    for c in cost:
        if c is not None:
            integer(c, 1)
    best = {count: (0, ())}
    for i in reversed(range(count)):
        options = []
        for j in range(i+1, min(i+4, count)+1):
            price = cost[j-i-1]
            if price is not None and j in best:
                tail, rest = best[j]
                options.append((price+tail, (Block(i, j, price),) + rest))
            if cuts & (1 << (j-1)):
                break
        if options:
            # Tie: fewer packets, then longer first. Never reorder rows.
            best[i] = min(options, key=lambda v: (v[0], len(v[1]), -v[1][0].stop))
    if 0 not in best:
        raise ValueError("unpriced tail or cut")
    integer(best[0][0])
    return best[0]


def background(widths, breaks=((), ())):
    """Injected regular two-half workload only. All native rows remain paid.

    A break ends a required dispatch after this many rows within a half.
    No shared tail across cuts, roles or phases. Each half has 128 rows.
    """
    if any(type(pair) is not tuple or len(pair) != 2 for pair in (widths, breaks)):
        raise ValueError("need both native halves")
    # Charge freeze at the first half and publication, withdrawal and fish
    # at the second. Other wakes, restarts and checks must enter as extras.
    charges = [1, 3]
    for i, (width, cuts) in enumerate(zip(widths, breaks)):
        integer(width, 1, 128)
        if type(cuts) is not tuple:
            raise ValueError("expected native cut positions")
        start = 0
        for pos in (*cuts, 128):
            integer(pos, start+1, 128)
            charges[i] += (pos-start+width-1)//width
            start = pos
    return tuple(charges)


DEFAULT_WIDTHS = (32, 32)
NO_BREAKS = ((), ())


def _lookups(image, reader):
    if reader is None:
        lookups = len(pressure.GROUPS)
        pressure.price(image, None)
    elif type(reader) is Direct:
        reader.check(image)
        lookups = 0
    elif type(reader) is pressure.Atlas:
        pressure.price(image, reader)
        lookups = 0
    else:
        raise ValueError("unrecognized reader")
    return lookups


def collision(image, reader, tariff, *, pre_cuts, fold_cuts, extra, guard,
              widths=DEFAULT_WIDTHS, breaks=NO_BREAKS):
    """Full single-step fixture only. Returns demand, never grants service.

    Price extra work explicitly (including retries, rechecks and already
    consumed credits). Mark all mandatory phase/owner/continuation cuts.
    """
    integer(extra)
    integer(guard)
    lookups = _lookups(image, reader)
    if tariff is None:
        scalar = (1, None, None, None)
        tariff = Tariff(scalar, scalar)
    elif type(tariff) is not Tariff or len(tariff) != 2 or not guard:
        raise ValueError("new kernel requires a priced guard")
    a, prep = partition(tariff.prepare, pre_cuts)
    b, fold = partition(tariff.fold, fold_cuts)
    work = Work(sum(background(widths, breaks)), sum(pressure.LIVE.values()),
                lookups, 1, guard, a, b, extra)
    integer(work.total)
    return work, prep, fold


class Path(NamedTuple):
    """One required target/continuation under a fixed column implementation.

    Each tariff entry is a previously qualified positive price or None.
    Consumed work and additional live work are distinct nonnegative charges.
    """
    target: str
    tariff: Tariff
    guard: int
    consumed: int
    extra: int
    prepare_cuts: int
    fold_cuts: int
    widths: tuple = DEFAULT_WIDTHS
    breaks: tuple = NO_BREAKS


@lru_cache(maxsize=2048)
def _shapes(count, cuts, wide=False):
    """Canonical length tuple for each histogram, longest-first on ties.

    Only the geometry is reusable. Any order-sensitive cost or permission
    must first split the run or use a different solver. No world or tariff
    lives in this bounded, offline cache.
    """
    if not count:
        return (((0,)*(5 if wide else 4), ()),)
    best = {}
    for i, width in enumerate((1, 2, 3, 4, 8) if wide else (1, 2, 3, 4)):
        # Check EVERY interior edge, including skipped widths 5, 6 and 7.
        if width > count or cuts & ((1 << (width-1)) - 1):
            break
        for histogram, tail in _shapes(count-width, cuts >> width, wide):
            counts = list(histogram)
            counts[i] += 1
            # Ascending first widths overwrite smaller widths. Each tail
            # already has the largest legal ordering for its own histogram.
            best[tuple(counts)] = (width,) + tail
    return tuple(best.items())


def _pareto_prune(entries):
    """Remove strictly dominated (cost_tuple, rank, payload) items.

    Item a strictly dominates item b when a.cost[i] <= b.cost[i] for every
    coordinate and a.rank < b.rank (which implies len(a) <= len(b) and better
    tie-break). Preserves exact optimal rank under (max, sum, total_len, rank).
    """
    if len(entries) <= 1:
        return entries
    # Sort by (sum(cost), rank) so any dominating item always precedes dominated ones.
    ordered = sorted(entries, key=lambda e: (sum(e[0]), e[1]))
    k = len(ordered[0][0])
    frontier = []
    if k == 1:
        best_c = None
        for item in ordered:
            c0 = item[0][0]
            if best_c is None or c0 < best_c:
                best_c = c0
                frontier.append(item)
            # Equal c0 with larger rank is strictly dominated because ordered is sorted by (sum, rank).
        return frontier
    if k == 2:
        # 2D skyline sweep: track minimum c1 seen so far for each c0 (sorted by c0, c1, rank).
        ordered.sort(key=lambda e: (e[0][0], e[0][1], e[1]))
        min_c1 = None
        for item in ordered:
            c1 = item[0][1]
            if min_c1 is None or c1 < min_c1:
                min_c1 = c1
                frontier.append(item)
            else:
                # Could still be undominated if its rank is strictly better than all dominators.
                r = item[1]
                dominated = False
                for fc, fr, _ in frontier:
                    if fc[1] <= c1 and fr < r:
                        dominated = True
                        break
                if not dominated:
                    frontier.append(item)
        return frontier
    for item in ordered:
        c, r, _ = item
        dominated = False
        for fc, fr, _ in frontier:
            if fr < r and all(a <= b for a, b in zip(fc, c)):
                dominated = True
                break
        if not dominated:
            frontier.append(item)
    return frontier


def _choices(cuts, tables, *, wide=False):
    # With prices indexed solely by width, equal histograms necessarily
    # have identical totals on every path (even with unavailable lengths).
    best = {}
    for histogram, lengths in _shapes(10, cuts, wide):
        active = tuple((i, n) for i, n in enumerate(histogram) if n)
        if any(t[i] is None for i, _ in active for t in tables):
            continue
        cost = tuple(sum(t[i]*n for i,n in active) for t in tables)
        rank = len(lengths), tuple(-w for w in lengths)
        if cost not in best or rank < best[cost][0]:
            best[cost] = rank, lengths
    return best


def shared_native(paths):
    """All native rows share the strictest width and every mandatory break."""
    paths = tuple(paths)
    if not paths or any(type(r) is not Path or len(r) != len(Path._fields) for r in paths):
        raise ValueError("missing native path")
    for row in paths:
        background(row.widths, row.breaks)
    widths = tuple(min(r.widths[i] for r in paths) for i in (0, 1))
    cuts = tuple(tuple(sorted({n for r in paths for n in r.breaks[i]})) for i in (0, 1))
    return widths, cuts


def _coverage(profile, expected, paths):
    """Shared strict manifest and tariff checks before either solver."""
    if type(profile) is not str or profile not in ("MC", "DA"):
        raise ValueError("unsupported frozen profile")
    limit = 48 if profile == "MC" else 56
    if (type(expected) is not tuple or not expected or
            any(type(k) is not str or not k.strip() for k in expected) or
            len(set(expected)) != len(expected)):
        raise ValueError("missing coverage manifest")
    rows = tuple(paths)
    if (len(rows) != len(expected) or any(type(r) is not Path or len(r) != len(Path._fields) or type(r.target) is not str
                                        for r in rows) or set(r.target for r in rows) != set(expected)):
        raise ValueError("missing or repeated path")
    a = b = 0
    for r in rows:
        integer(r.guard, 1)
        integer(r.consumed)
        integer(r.extra)
        a |= integer(r.prepare_cuts, 0, 511)
        b |= integer(r.fold_cuts, 0, 511)
        if type(r.tariff) is not Tariff or len(r.tariff) != 2:
            raise ValueError("expected both price tables")
        for t in r.tariff:
            if type(t) is not tuple or len(t) != 4:
                raise ValueError("need four prices per pass")
            for c in t:
                if c is not None:
                    integer(c, 1)
    return limit, rows, a, b


def common(image, reader, profile, expected, paths, *, native_known=False, octets=None):
    """Find one fixed packet shape for all supplied alternatives, or None.

    This checks WU only. Expected names come from an independent signed
    coverage manifest. Each path carries its own prices for the SAME column
    implementation. Native widths and boundaries may vary by path only if
    known before dispatch. Optional per-target 8-row prices require a
    separately qualified, indivisible kernel at all legal offsets.
    """
    if type(native_known) is not bool:
        raise ValueError("expected a native decision horizon")
    limit, rows, a, b = _coverage(profile, expected, paths)
    wide = octets is not None
    if wide:
        if (type(octets) is not dict or any(type(k) is not str for k in octets)
                or set(octets) != set(expected)):
            raise ValueError("missing or unexpected wide price")
        for prices in octets.values():
            if type(prices) is not tuple or len(prices) != 2:
                raise ValueError("provide both eight-row prices")
            for price in prices:
                if price is not None:
                    integer(price, 1)

    # Native chunks use a common schedule until the branch is known.
    # An extra hard boundary on any branch may split a previously full run.
    shared = None if native_known else sum(background(*shared_native(rows)))
    rest = sum(pressure.LIVE.values()) + _lookups(image, reader) + 1
    start = tuple(integer(rest + (sum(background(r.widths, r.breaks)) if native_known else shared)
                          + r.guard + r.consumed + r.extra) for r in rows)
    if max(start) > limit:
        return None

    def prices(i):
        return [r.tariff[i] + ((octets[r.target][i],) if wide else ()) for r in rows]

    left = _choices(a, prices(0), wide=wide)
    right = _choices(b, prices(1), wide=wide)
    if not left or not right:
        winner = None
    else:
        k = len(start)
        min_fc = tuple(min(fc[i] for fc in right) for i in range(k))
        min_pc = tuple(min(pc[i] for pc in left) for i in range(k))
        left_items = _pareto_prune([
            (pc, prank, prep) for pc, (prank, prep) in left.items()
            if all(start[i] + pc[i] + min_fc[i] <= limit for i in range(k))
        ])
        right_items = _pareto_prune([
            (fc, frank, fold) for fc, (frank, fold) in right.items()
            if all(start[i] + min_pc[i] + fc[i] <= limit for i in range(k))
        ])
        targets = tuple(r.target for r in rows)
        winner = None
        for pc, prank, prep in left_items:
            base_loads = tuple(s + x for s, x in zip(start, pc))
            lp = len(prep)
            for fc, frank, fold in right_items:
                loads = tuple(b_i + y for b_i, y in zip(base_loads, fc))
                mx = max(loads)
                if mx <= limit:
                    rank = mx, sum(loads), lp + len(fold), prank, frank
                    if winner is None or rank < winner[0]:
                        winner = rank, prep, fold, MappingProxyType(dict(zip(targets, loads)))
    if type(reader) is Direct:
        reader.check(image)
    elif type(reader) is pressure.Atlas:
        pressure.price(image, reader)
    return None if winner is None else winner[1:]


class Horizon(NamedTuple):
    """One signed cell. tag is the replicated observation at the BS1b cut."""
    target: str
    platform: str
    continuation: str
    tag: str


class Tail(NamedTuple):
    width: int
    breaks: tuple
    fold: tuple


class Policy(NamedTuple):
    width: int
    breaks: tuple
    prepare: tuple
    tails: Mapping[str, Tail]
    loads: Mapping[str, int]


def observed(image, reader, profile, manifest, paths, *, selector):
    """One prefix through preparation, one BS1b + fold per observable class.

    The independent manifest must cover the complete product. Tags represent
    an already paid-for canonical game fact known after preparation, never a
    device choice, future result or change to the appointment. Price dispatch
    separately. Model four widths only, no credit for reusing paid results.
    """
    integer(selector, 1)
    if (type(manifest) is not tuple or not manifest or
            any(type(c) is not Horizon or len(c) != 4 or
                any(type(x) is not str or not x.strip() for x in c) for c in manifest)):
        raise ValueError("missing observation evidence")
    expected = tuple(c.target for c in manifest)
    limit, paths, cuts, _ = _coverage(profile, expected, paths)
    by_name = {r.target: r for r in paths}
    rows = tuple(by_name[n] for n in expected)
    facts = {}
    groups = {}
    cells = set()
    allowed = ("DH", "DL") if profile == "DA" else ("DH", "DL", "MH", "ML")
    for i, c in enumerate(manifest):
        if c.platform not in allowed:
            raise ValueError("platform cannot join the frozen profile")
        if facts.setdefault(c.continuation, c.tag) != c.tag:
            raise ValueError("device-dependent signal")
        cells.add((c.platform, c.continuation))
        groups.setdefault(c.tag, []).append(i)
    if len(cells) != len(rows) or len(rows) != len(facts)*len({c.platform for c in manifest}):
        raise ValueError("incomplete or duplicate observation matrix")

    widths, breaks = shared_native(rows)
    base = (sum(pressure.LIVE.values()) + 1 + selector + _lookups(image, reader)
            + background(widths, breaks)[0])
    suffixes = {}
    for tag, indices in sorted(groups.items()):
        cohort = tuple(rows[i] for i in indices)
        w, b = shared_native(cohort)
        fixed = base + background(w, b)[1]
        mask = 0
        for r in cohort:
            mask |= r.fold_cuts
        start = tuple(integer(fixed + r.consumed + r.extra + r.guard) for r in cohort)
        costs = []
        for fc, (rank, fold) in _choices(mask, [r.tariff.fold for r in cohort]).items():
            total_c = tuple(s+f for s, f in zip(start, fc))
            if max(total_c) <= limit:
                costs.append((total_c, rank, Tail(w[1], b[1], fold)))
        if not costs:
            return None
        suffixes[tag] = _pareto_prune(costs)

    winner = None
    prep_choices = _pareto_prune([
        (pc, prank, prep) for pc, (prank, prep) in _choices(cuts, [r.tariff.prepare for r in rows]).items()
    ])
    for pc, prank, prep in prep_choices:
        # For fixed prefix, independent minima give an attainable worst
        # bound. Under THAT common bound minimize sum, then code size. A
        # locally minimum worst can cost more without improving the bound.
        menus = {}
        for tag, costs in suffixes.items():
            menu = []
            for cost, rank, tail in costs:
                loads = tuple(pc[i]+c for i, c in zip(groups[tag], cost))
                menu.append((max(loads), sum(loads), rank, tail, loads))
            menus[tag] = menu
        worst = max(min(x[0] for x in m) for m in menus.values())
        if worst > limit:
            continue
        chosen = {k: min((x for x in menu if x[0] <= worst), key=lambda x: x[1:3])
                  for k, menu in menus.items()}
        tails = {tag: x[3] for tag, x in chosen.items()}
        loads = {expected[i]: n for tag, x in chosen.items() for i, n in zip(groups[tag], x[4])}
        rank = (worst, sum(loads.values()), len(prep)+sum(len(t.fold) for t in tails.values()),
                prank, tuple(x[2] for x in chosen.values()))
        if winner is None or rank < winner[0]:
            winner = rank, Policy(widths[0], breaks[0], prep, MappingProxyType(tails), MappingProxyType(loads))
    _lookups(image, reader)
    return None if winner is None else winner[1]
