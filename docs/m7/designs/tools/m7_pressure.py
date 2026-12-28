"""Exact WU admission for the two census slices and the native-life sizing trial.

Python 3.9 design oracle, not a governor implementation. An input is a disjoint
charge AFTER the existing cook and owner-local chunking. A binding here is one
whole locator job in the paired trial only. Unproved jobs must stay live.
"""
from dataclasses import dataclass
from itertools import combinations
from struct import Struct
from types import MappingProxyType
from typing import NamedTuple
from weakref import WeakKeyDictionary


def integer(value, lower=0, upper=(1 << 64) - 1):
    if type(value) is not int or not lower <= value <= upper:
        raise ValueError("expected a bounded integer")
    return value


class Slice(NamedTuple):
    before: int       # disjoint non-cohort charges at freeze
    after: int        # disjoint non-cohort charges at publication, including yield
    together: bool    # both slices in ONE physical step


def window(limit, n, second, branches):
    """Return inclusive common x bounds or None. All branches share one frozen cut."""
    integer(limit, 1)
    integer(n, 1, 10)
    integer(second, 0, n)
    low, high = 0, second
    seen = False
    for b in branches:
        if type(b) is not Slice or len(b) != 3 or type(b.together) is not bool:
            raise ValueError("missing physical placement")
        seen = True
        integer(b.before)
        integer(b.after)
        # n preparations and n folds. Changing x cannot move work out
        # of a shared step. Keep validating subsequent rows on failure.
        if b.together:
            if b.before + b.after + 2*n > limit:
                high = -1
        else:
            low = max(low, b.after + n + second - limit)
            high = min(high, limit - b.before - n + second)
    if not seen:
        raise ValueError("no continuation evidence")
    return (low, high) if low <= high else None


# First field is a probe label. The integration ledger must identify the
# actual owner/kernel behind each group. A probe cannot serve as a kernel.
# One owner-local, already cooked group -> one typed physical extent.
# Each lookup in this trial resolves one complete group on demand.
# Keys name definitions. No mutable facts, IDs of people or live routes.
GROUPS = (
    (1, "host"), (1, "guest"), (1, "repair"),
    (2, "clinic"), (2, "ordinary"), (2, "inputs"), (2, "treatment"),
    (3, "seam"), (3, "footing"),
    (4, "maren"), (4, "kit"), (4, "subscriptions"),
    (6, "candidate_keys"), (6, "outcome_keys"), (6, "account_form"),
    (11, "loan_form"), (12, "topic_rules"),
    (13, "materials"), (13, "method"), (16, "footprint"),
)
# Positive charges remaining in the candidate, in LC order. LC5 is
# accounted for separately. No negative credit against other owners.
LIVE = MappingProxyType({1: 3, 2: 3, 3: 3, 4: 4, 6: 2, 10: 1, 11: 2, 12: 1,
                         13: 1, 14: 1, 15: 2, 16: 3})
HEADER = Struct("<32s4Q")  # resolved profile root, world, realm, generation, reader epoch
ENTRY = Struct("<4I")     # probe ordinal, group ordinal, byte start, length
STRIDE = 4                # reference payload is a vector of typed u32 ordinals


# The schema belongs to the reader implementation. Identical physical
# widths do not make clinic and ordinary terms interchangeable. A changed
# registration needs a new reader revision before any ordinal can be used.
_LAYOUT, _CHARGES = GROUPS, LIVE
_ORDINAL = MappingProxyType({key: i for i, key in enumerate(_LAYOUT)})


def _check_registration():
    if GROUPS is not _LAYOUT or LIVE is not _CHARGES:
        raise ValueError("reader registration changed")

@dataclass(frozen=True)
class Image:
    root: bytes
    world: int
    realm: int
    generation: int
    epoch: int
    directory: tuple      # (probe, group name, start, length)
    data: bytes


def _descriptor(image, key):
    # Reference name walk through an authenticated generation. Distinguish
    # an exact name and type from another span that happens to have equal bytes.
    matches = [r for r in image.directory if r[:2] == key]
    if len(matches) != 1:
        raise ValueError("missing or duplicate group")
    return _entry(image, matches[0])


def _entry(image, row):
    if (type(row) is not tuple or len(row) != 4 or type(row[0]) is not int or
            type(row[1]) is not str):
        raise ValueError("unrecognized group")
    key = row[:2]
    try:
        ordinal = _ORDINAL[key]
    except KeyError as exc:
        raise ValueError("unrecognized group") from exc
    owner, _, offset, size = row
    integer(offset, 0, 2**32 - 1)
    integer(size, STRIDE, 8 * STRIDE)
    if key in ((2, "clinic"), (2, "ordinary")) and size != 5*STRIDE:
        raise ValueError("clinic terms require five words")
    if offset % STRIDE or size % STRIDE or offset + size > min(len(image.data), 2**32):
        raise ValueError("out of bounds or unaligned")
    return owner, ordinal, offset, size


def _source(image):
    _check_registration()
    if type(image) is not Image:
        raise ValueError("reader lease changed")
    try:
        return (image, image.root, image.world, image.realm, image.generation, image.epoch,
                image.directory, image.data)
    except AttributeError as exc:
        raise ValueError("incomplete reader lease") from exc


def _check_pin(image, pin, atlas=None):
    _check_registration()
    # Identity of the wrapper alone misses in-place remaps. These are the
    # eight fixed references captured at publication, never a directory walk.
    try:
        if ((atlas is None or type(atlas) is Atlas)
                and type(image) is Image and image is pin[0] and image.root is pin[1]
                and image.world is pin[2] and image.realm is pin[3]
                and image.generation is pin[4] and image.epoch is pin[5]
                and image.directory is pin[6] and image.data is pin[7]):
            return
    except AttributeError:
        pass
    raise ValueError("reader lease changed")


def _issued_reader(cls):
    """Keep one independent immutable receipt per live handle, with no back edge.

    Neither a handle nor its caller can supply the receipt. Weak keys retire
    it automatically. A native owner can use its existing pinned reader slot.
    """
    issued = WeakKeyDictionary()
    build = cls._build

    def activate(self, image, *args, **kwargs):
        if type(self) is not cls or self in issued:
            raise ValueError("invalid or already published reader")
        source = _source(image)
        payload = build(image, *args, **kwargs)
        _check_pin(image, source)
        pin = source + (payload,)
        if issued.setdefault(self, pin) is not pin:
            raise ValueError("already published reader")

    def receipt(self):
        if type(self) is not cls:
            raise ValueError("wrong reader type")
        try:
            return issued[self]
        except KeyError as exc:
            raise ValueError("unpublished reader") from exc

    cls.__init__ = activate
    cls._receipt = receipt
    return cls


def _build(image):
    """Construct off-step inside activation, before accepting this generation."""
    _check_registration()
    if (type(image) is not Image or type(image.root) is not bytes or
            len(image.root) != 32 or not any(image.root) or
            type(image.data) is not bytes or type(image.directory) is not tuple or
            len(image.directory) != len(GROUPS)):
        raise ValueError("invalid immutable directory")
    head = HEADER.pack(image.root, integer(image.world), integer(image.realm, 0, 65534),
                       integer(image.generation), integer(image.epoch))
    # A fixed number of unique, recognized ordinals implies full coverage.
    # Validate each source row once and pack in canonical order even on remap.
    entries = [None] * len(GROUPS)
    spans = []
    for row in image.directory:
        owner, ordinal, start, size = _entry(image, row)
        if entries[ordinal] is not None:
            raise ValueError("missing or duplicate group")
        entries[ordinal] = ENTRY.pack(owner, ordinal, start, size)
        spans.append((start, start + size))
    spans.sort()
    if any(left[1] > right[0] for left, right in zip(spans, spans[1:])):
        raise ValueError("overlapping typed groups")
    return head + b"".join(entries)


@_issued_reader
class Atlas:
    """A local handle to one checked activation, never a saved table of offsets."""
    __slots__ = ("__weakref__",)
    _build = staticmethod(_build)

    @property
    def lease(self):
        pin = Atlas._receipt(self)
        _check_pin(pin[0], pin)
        return pin[0]

    @property
    def packed(self):
        pin = Atlas._receipt(self)
        _check_pin(pin[0], pin)
        return pin[-1]

    def __reduce__(self):
        raise TypeError("rebuild offsets at activation")


def _qualify(image, atlas):
    if atlas is None:
        # Model the off-step validator without crediting or keeping its result.
        _build(image)
        return None
    pin = Atlas._receipt(atlas)
    _check_pin(image, pin)
    return pin


def read(image, atlas, index):
    """Use only a privately published Atlas. Never deserialize an atlas."""
    key = _LAYOUT[integer(index, 0, len(_LAYOUT)-1)]
    pin = _qualify(image, atlas)
    if pin is None:
        _, _, start, length = _descriptor(image, key)
        return image.data[start:start+length]
    owner, ordinal, start, length = ENTRY.unpack_from(pin[-1], HEADER.size + index * ENTRY.size)
    if (owner, ordinal) != (key[0], index):
        raise ValueError("wrong owner")
    return pin[7][start:start+length]


def _charges(image, atlas):
    """Apply the same per-probe registration to totals and appointments."""
    pin = _qualify(image, atlas)
    # Retain the independent off-step comparison for every quote.
    if pin is not None and pin[-1] != _build(image):
        raise ValueError("directory differs from the activated source")
    costs = dict(LIVE)
    if atlas is None:
        for label, _ in GROUPS:
            costs[label] += 1
    return costs


def price(image, atlas, early=5, late=7, together=False, extra=0):
    """Fixed 46-job trial. Every job is counted once at activation or on use.

    The live part is a contract for the trial. It is never inferred by
    subtracting link table entries from a measured workload.
    """
    for x in (early, late, extra):
        integer(x)
    if type(together) is not bool:
        raise ValueError("expected an explicit placement")
    due = sum(_charges(image, atlas).values())
    return Slice(early, integer(late + due + 1 + extra), together)


class Offer(NamedTuple):
    label: int
    cost: int
    movable: bool              # certified whole appointment before commitment


class Path(NamedTuple):
    other: int
    slot: int
    freeze: int
    publication: int
    before: int
    after: int


def calendars(limit, n, second, offers, paths, *, image, atlas):
    """Offline two-slot search. Paths give physical step numbers and other work.

    Only an entire unissued offer certified in both windows may move.
    The prior slot must be a distinct physical step on every continuation.
    Yield all WU witnesses for independent clock/resource/causal checks.
    """
    rows = tuple(offers)
    if (len(rows) != len(LIVE) or any(type(r) is not Offer or len(r) != 3 or type(r.movable) is not bool
                                      or type(r.label) is not int or type(r.cost) is not int
                                      for r in rows)
            or {r.label for r in rows} != set(LIVE)):
        raise ValueError("bad appointment list")
    costs = _charges(image, atlas)
    pinned = _source(image) if atlas is None else Atlas._receipt(atlas)
    for r in rows:
        if r.cost != costs[r.label]:
            raise ValueError("unsupported fixture price")
    scenarios = []
    distinct = True
    for step in paths:
        if type(step) is not Path or len(step) != 6:
            raise ValueError("missing physical step identity")
        for value in step:
            integer(value)
        if not step.slot <= step.freeze <= step.publication or step.after < 1:
            raise ValueError("reversed cut or missing yield")
        other, before = step.other, step.before
        if step.slot == step.freeze:
            # The offer has no independent earlier window on this path.
            # Recheck the original calendar with every disjoint charge.
            distinct = False
            before += other
            other = 0
        scenarios.append((other, Slice(before, step.after, step.freeze == step.publication)))
    # Retain the checked masks and physical closure, never a prior decision.
    # A generator may have caused a content remap while yielding paths.
    _check_pin(image, pinned, atlas)
    empty = window(limit, n, second, (b for _, b in scenarios))
    total = sum(costs.values())
    # Every unissued subset can leave at most total on the publication.
    # Fail before the first yield on an unrepresentable input.
    for _, b in scenarios:
        integer(b.after + total)
    if empty is None:
        return
    early_room = limit - max(other for other, _ in scenarios)
    if early_room < 0:
        return
    # All paths add exactly the same remaining visits to publication.
    # A split constrains x from below, a coincidence constrains due only.
    # Compute the signed intercept before clamping it to zero.
    _, high = empty
    floor = max((b.after+n+second-limit for _, b in scenarios if not b.together),
                default=-total)
    room = min((limit-b.before-b.after-2*n for _, b in scenarios if b.together),
               default=total)
    intercept = total + floor
    must_move = max(0, total-room, intercept-high)
    if not must_move:
        # A first-witness request can finish before collecting flexible offers.
        _check_pin(image, pinned, atlas)
        yield (), (max(0, intercept), high)
    if not distinct or not early_room or must_move > early_room:
        return
    flexible = sorted(r.label for r in rows if r.movable)
    cost = costs.__getitem__
    prices = sorted(map(cost, flexible))
    if must_move > sum(prices):
        return
    # Positive prices bound every subset of this size. Only the prices
    # are ranked by cost. Keep the witness order by count, then label.
    cheapest = dearest = 0
    full_range = max(must_move, intercept)
    for count in range(1, len(flexible) + 1):
        cheapest += prices[count-1]
        dearest += prices[-count]
        if cheapest > early_room:
            break
        if dearest < must_move:
            continue
        # If even the cheapest admits x=0 and the dearest fits the prior
        # slot, every tuple has the same [0, high] range. Otherwise the
        # extrema alone cannot resolve price gaps or the exact lower bound.
        uniform = cheapest >= full_range and dearest <= early_room
        for moved in combinations(flexible, count):
            low = 0
            if not uniform:
                earlier = sum(map(cost, moved))
                if not must_move <= earlier <= early_room:
                    continue
                low = max(0, intercept-earlier)
            _check_pin(image, pinned, atlas)
            yield moved, (low, high)
