"""LC5 and LC15 scalar census fixtures. All biomass is raw Q16.16."""
from collections.abc import Mapping
from dataclasses import dataclass, replace
from fractions import Fraction
from itertools import permutations, product
import json
from pathlib import Path
from random import Random
import re
from struct import Struct
import sys
import unittest
from unittest.mock import patch

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


if __package__:
    from .m7_lc5 import LC5_COHORT44_STRUCT, MAX_HABITATS, MAX_SEASON, pack_lc5_cohort44, unpack_lc5_cohort44
else:
    from m7_lc5 import LC5_COHORT44_STRUCT, MAX_HABITATS, MAX_SEASON, pack_lc5_cohort44, unpack_lc5_cohort44

Q = 1 << 16
Q48 = 1 << 48
I32_MAX = (1 << 31) - 1
EMPTY = (0, 0, 0, 0)
# Ordinary adult, ordinary young, featured adult, featured young.
OA, OY, FA, FY = range(4)
# 64 B audit control retained for the historical campaign capacity and native fold tests.
DETAIL = Struct("<12iHBBIQ")
DETAIL_V2_SIZE = LC5_COHORT44_STRUCT.size
DETAIL_V2_PAGE_BYTES = 32 + MAX_HABITATS * 2 * DETAIL_V2_SIZE
# D44 input bank prefix. Due seconds and TimerRef16 links begin at offsets 8 and 88.
SEASONAL_PREFIX = Struct("<HH4x10Q10H")
ORCHARD_REALM = 7
CAP = 8 * Q
ZERO = (EMPTY,) * 4


def i32(n):
    if type(n) is not int or not -2**31 <= n <= I32_MAX:
        raise ValueError("Q16.16 overflow")
    return n


def habitat_ids(keys):
    """Validate before forming a set. In Python True and 1.0 alias ID 1."""
    ids = set()
    for k in keys:
        if type(k) is not int or not 0 <= k < 256 or k in ids or len(ids) == MAX_HABITATS:
            raise ValueError("invalid, duplicate or excess habitat")
        ids.add(k)
    return ids


def apportion(amount, weights):
    """Positive fractional shares receive leftovers in stable order."""
    weights = tuple(weights)
    total = sum(weights)
    if i32(amount) < 0 or any(i32(w) < 0 for w in weights) or not total:
        raise ValueError("invalid apportionment")
    shares = [divmod(amount * w, total) for w in weights]
    left = amount - sum(n for n, _ in shares)
    result = []
    for n, remainder in shares:
        if remainder and left:
            n += 1
            left -= 1
        result.append(n)
    return tuple(result)


def apportion_hamilton(amount, weights, census=0):
    """Hamilton largest remainder. Equal remainders rotate with the committed census generation (D44)."""
    weights = tuple(weights)
    total = sum(weights)
    if (type(census) is not int or not 0 <= census < 1 << 32
            or i32(amount) < 0 or any(i32(w) < 0 for w in weights) or not total):
        raise ValueError("invalid apportionment")
    shares = [divmod(amount * w, total) for w in weights]
    base = [n for n, _ in shares]
    left = amount - sum(base)
    if left:
        order = sorted(range(len(weights)), key=lambda i: (-shares[i][1], (i - census) % len(weights)))
        for idx in order[:left]:
            base[idx] += 1
    return tuple(base)


def refine(lane, survivors, census=0):
    if len(lane) != 4 or any(i32(x) < 0 for x in lane) or i32(survivors) < 0:
        raise ValueError("invalid cohort refinement")
    delta = survivors - i32(sum(lane))
    if delta < 0:
        losses = apportion_hamilton(-delta, lane, census)
        return tuple(x - loss for x, loss in zip(lane, losses))
    if not delta or not (lane[OA] or lane[FA]):
        return lane
    ordinary, featured = apportion_hamilton(delta, (lane[OA], lane[FA]), census)
    return lane[OA], lane[OY] + ordinary, lane[FA], lane[FY] + featured


def mul(a, b):
    return i32(i32(a) * i32(b) // Q)


def step(x, rate, capacity, interactions=EMPTY, populations=EMPTY):
    """D28, with every interaction reading the same pre-growth vector."""
    interactions, populations = tuple(interactions), tuple(populations)
    if len(interactions) != 4 or len(populations) != 4:
        raise ValueError("expected four trophic inputs")
    # Validate the entire cooked row even when zero capacity skips the math.
    i32(rate)
    for coefficient in interactions:
        i32(coefficient)
    if min(i32(x), i32(capacity), *map(i32, populations)) < 0:
        raise ValueError("negative mass or capacity")
    if not capacity:
        return 0
    inverse = Q * Q // capacity
    if not 0 < inverse <= I32_MAX:
        raise ValueError("capacity reciprocal")
    # Within capacity the scaled occupancy is in [0,Q]. Above capacity
    # the inner product can overflow even when the outer rate is zero.
    if rate:
        occupancy = mul(x, inverse) if x else 0
        u = i32(rate - mul(rate, occupancy)) if occupancy else rate
    else:
        if x > capacity:
            mul(x, inverse)
        u = 0
    for coefficient, population in zip(interactions, populations):
        if coefficient and population:
            u = i32(u + mul(coefficient, population))
    gain = mul(x, u) if x and u else 0
    return max(0, min(capacity, x + gain))


def pack_detail_v2(region, *, hhtw_slot=0):
    """The default slot is for a single-habitat page."""
    region.validate()
    detail = [lane[i] for lane in region.lanes for i in (OY, FY, FA)]
    packet = pack_lc5_cohort44(detail, region.realm, region.key, region.cover,
                               region.pollinated, region.season, 0, hhtw_slot)
    return tuple(map(sum, region.lanes)), packet


def unpack_detail_v2(key, totals, record, *, due, season, hhtw_slot=0):
    lanes, cover, pollinated = unpack_lc5_cohort44(
        record, totals, realm=ORCHARD_REALM, key=key, hhtw_slot=hhtw_slot, season=season, cap=CAP)
    row = Habitat(key, lanes, ORCHARD_REALM, cover, season, due, pollinated)
    row.validate()
    return row


def admit_v2(regions, available=DETAIL_V2_PAGE_BYTES):
    regions = tuple(regions)
    keys = sorted(habitat_ids(region.key for region in regions))
    if keys and (type(available) is not int or available < DETAIL_V2_PAGE_BYTES):
        raise ValueError("unbacked habitat")
    result = {}
    for h in regions:
        slot = keys.index(h.key)
        result[h.key] = unpack_detail_v2(h.key, *pack_detail_v2(h, hhtw_slot=slot),
                                         due=h.due, season=h.season, hhtw_slot=slot)
    return result


def step_sign_safe(x, rate, capacity, interactions=EMPTY, populations=EMPTY):
    """Sign-safe semi-implicit Beverton-Holt / Lefkovitch stage step with Q48 reciprocal.

    Eliminates:
      1. Negative-rate logistic sign inversion (drought K < x with r < 0 now monotonically
         declines instead of exploding +75%!).
      2. Q32 inv_cap = floor(2^32 / K) 32.86% carrying-capacity truncation error via Q48.
    """
    interactions, populations = tuple(interactions), tuple(populations)
    if len(interactions) != 4 or len(populations) != 4:
        raise ValueError("expected four trophic inputs")
    i32(rate)
    for coefficient in interactions:
        i32(coefficient)
    if min(i32(x), i32(capacity), *map(i32, populations)) < 0:
        raise ValueError("negative mass or capacity")
    if not capacity or not x:
        return 0
    inv48 = Q48 // capacity  # Q48 reciprocal: < 0.0016% error across all K in [1, 2^31 - 1]
    # Occupancy in Q16.16 = (x * inv48) >> 32 (exact to 1 ULP even at K = 10,000 * Q).
    occ_q16 = (x * inv48) >> 32
    inter = 0
    for coefficient, population in zip(interactions, populations):
        if coefficient and population:
            inter += (coefficient * population) // Q
    # Split positive growth from mortality/crowding so numerator & denominator stay >= 0:
    #   x_next = floor(x * (Q + growth_pos) / (Q + mort_pos + crowding_pos))
    growth_pos = max(0, rate) + max(0, inter)
    mort_pos = max(0, -rate) + max(0, -inter)
    # Crowding pressure is ALWAYS nonnegative. When rate == 0, apply baseline
    # crowding only to over-capacity excess (occ_q16 > Q) so neutral equilibrium
    # (rate == 0, inter == 0, 0 <= x <= capacity) is preserved identically.
    if rate != 0:
        crowding_pos = (abs(rate) * occ_q16) // Q
    else:
        crowding_pos = ((Q // 8) * max(0, occ_q16 - Q)) // Q
    num = x * (Q + growth_pos)
    den = Q + mort_pos + crowding_pos
    return max(0, min(capacity, num // den))


def trophic(lanes, rates, capacities, matrix=ZERO, census=0):
    if any(len(row) != 4 for row in (lanes, rates, capacities, matrix, *matrix, *lanes)):
        raise ValueError("expected four lanes and four cohorts")
    if any(i32(x) < 0 for row in lanes for x in row):
        raise ValueError("negative cohort")
    totals = tuple(map(sum, lanes))
    result = []
    for i, lane in enumerate(lanes):
        survivors = step(totals[i], rates[i], capacities[i], matrix[i], totals)
        if survivors > totals[i] and not (lane[OA] or lane[FA]):
            # A row with no breeding adults cannot gain. Retain all losses.
            survivors = totals[i]
        cohorts = refine(lane, survivors, census)
        if sum(cohorts) != survivors:
            raise ValueError("partition drift")
        result.append(cohorts)
    return tuple(result)


@dataclass(frozen=True)
class Habitat:
    key: int
    lanes: tuple = ((0, 0, CAP, 0), (0, 0, 4 * Q, 0), EMPTY, EMPTY)
    realm: int = ORCHARD_REALM
    cover: int = 1
    season: int = 0
    due: int = 100
    pollinated: bool = False

    def validate(self):
        if (len(self.lanes) != 4 or any(len(row) != 4 for row in self.lanes)
                or any(i32(x) < 0 for row in self.lanes for x in row)
                or any(sum(row) > CAP for row in self.lanes)
                or any(type(v) is not int for v in
                       (self.key, self.realm, self.cover, self.season, self.due))
                or self.cover not in range(3) or type(self.pollinated) is not bool
                or not 0 <= self.key < 256 or not 0 <= self.realm < 65535
                or not 0 <= self.season <= MAX_SEASON or not 0 < self.due < 2**64):
            raise ValueError("invalid detail")

    def save(self):
        # D28 holds the four totals separately. Its arrays are not part of this record.
        self.validate()
        detail = [lane[i] for lane in self.lanes for i in (OY, FY, FA)]
        flags = self.cover | (self.pollinated << 7)
        return (tuple(map(sum, self.lanes)),
                DETAIL.pack(*detail, self.realm, self.key, flags, self.season, self.due))


def restore(key, totals, record, *, clock=None):
    if (type(key) is not int or not isinstance(record, (bytes, bytearray, memoryview))
            or not memoryview(record).c_contiguous or memoryview(record).nbytes != DETAIL.size
            or type(totals) not in (tuple, list) or len(totals) != 4):
        raise ValueError("size")
    *raw, realm, saved, flags, season, due = DETAIL.unpack(record)
    cover = flags & 127
    if (realm, saved) != (ORCHARD_REALM, key) or cover > 2 or not due:
        raise ValueError("identity or cover")
    if clock is not None and ((season, due) != clock or any(type(v) is not int for v in clock)):
        raise ValueError("wrong season or deadline for generation")
    lanes = []
    for i, total in enumerate(totals):
        oy, fy, fa = raw[3 * i:3 * i + 3]
        oa = i32(total) - (oy + fy + fa)
        if min(oa, oy, fa, fy) < 0 or total > CAP:
            raise ValueError("invalid partition")
        lanes.append((oa, oy, fa, fy))
    return Habitat(saved, tuple(lanes), realm, cover, season, due, bool(flags & 128))


def admit(regions, available=1312):
    regions = tuple(regions)
    keys = habitat_ids(region.key for region in regions)
    page = 32 + MAX_HABITATS * 2 * DETAIL.size
    if keys and (type(available) is not int or available < page):
        raise ValueError("unbacked habitat")
    return {region.key: restore(region.key, *region.save()) for region in regions}


def validate_harvest(harvest):
    if len(harvest) > 2:
        raise ValueError("harvest admission")
    orders = set()
    for row in harvest:
        if (type(row) not in (list, tuple) or len(row) != 4
                or any(type(v) is not int for v in row)):
            raise ValueError("invalid harvest row")
        order, index, adult, amount = row
        if (order in orders or not 0 < order < 2**64 or not 0 <= index < 4
                or adult not in (OA, FA) or not 0 < amount <= I32_MAX):
            raise ValueError("harvest request")
        orders.add(order)
    return orders


def validate_stock(stock, keys):
    if not isinstance(stock, Mapping) or any(
            type(k) is not int or k not in keys or i32(n) <= 0 for k, n in stock.items()):
        raise ValueError("stocking request")


def validate_bloom(bloom):
    if bloom is not None and type(bloom) is not bool:
        raise ValueError("invalid calendar transition")


def prepare(region, bloom, harvest=(), disturbed=False, invalid=()):
    """Stage an orchard row. None is an ordinary census between boundaries."""
    validate_bloom(bloom)
    if type(disturbed) is not bool:
        raise ValueError("invalid disturbance")
    harvest = tuple(tuple(row) if type(row) is list else row for row in harvest)
    orders = validate_harvest(harvest)
    invalid = tuple(invalid)
    if any(type(order) is not int or order not in orders for order in invalid):
        raise ValueError("unbound harvest veto")
    region.validate()
    crossing = bloom is not None
    if crossing and (region.season == MAX_SEASON or region.due + 100 >= 2**64):
        raise ValueError("calendar overflow")
    lanes = [list(lane) for lane in region.lanes]
    if bloom:
        for lane in lanes:
            lane[OA] += lane[OY]
            lane[FA] += lane[FY]
            lane[OY] = lane[FY] = 0
    receipts = []
    for order, index, adult, amount in sorted(harvest, key=lambda row: row[0]):
        take = amount if order not in invalid and lanes[index][adult] >= amount else 0
        lanes[index][adult] -= take
        receipts.append((order, take))
    p, m = lanes[0][FA], lanes[1][FA]
    direction = 1 if p + lanes[0][OA] >= 4 * Q else -1
    cover = max(0, min(2, region.cover + direction)) if crossing else region.cover
    healthy = (bloom and p >= 4 * Q and m >= 3 * Q) if crossing else region.pollinated
    ceiling = (p // (2 * Q) if healthy else 0) if crossing else None
    staged = replace(region, lanes=tuple(map(tuple, lanes)), cover=0 if disturbed else cover,
                     pollinated=healthy, season=region.season + crossing,
                     due=region.due + 100 * crossing)
    return staged, tuple(receipts), ceiling


def finish(staged, bloom):
    validate_bloom(bloom)
    p, m = staged.lanes[0][FA], staged.lanes[1][FA]
    healthy = staged.pollinated
    rates = (Q if healthy else 0, -Q if p < 4 * Q else Q if m < 3 * Q else 0, 0, 0)
    # `prepare` has already counted this crossing. Ties use the generation that was committed before it.
    return replace(staged, lanes=trophic(staged.lanes, rates if bloom else EMPTY, (CAP,) * 4,
                                         census=staged.season - (bloom is not None)))


def sweep(region, bloom, harvest=(), disturbed=False, invalid=()):
    staged, receipts, ceiling = prepare(region, bloom, harvest, disturbed, invalid)
    return finish(staged, bloom), receipts, ceiling


def valid_species(value):
    return (type(value) is str and bool(value)) or (type(value) is int and value >= 0)


def pin_habitats(regions, species):
    """Keep the opening rows, including nested cohorts, across route callbacks."""
    if not isinstance(regions, Mapping):
        raise ValueError("missing habitat table")
    rows = {}
    for k, h in regions.items():
        if type(k) is not int or k in rows or len(rows) == MAX_HABITATS:
            raise ValueError("invalid, duplicate or excess habitat")
        if not isinstance(h, Habitat) or h.key != k or h.realm != ORCHARD_REALM:
            raise ValueError("missing or mismatched detailed habitat")
        rows[k] = replace(h, lanes=tuple(map(tuple, h.lanes)))
        rows[k].validate()
    if species is not None:
        if not isinstance(species, Mapping):
            raise ValueError("invalid species binding")
        species = dict(species)
        if any(type(k) is not int or not valid_species(v) for k, v in species.items()):
            raise ValueError("invalid species binding")
    return rows, species


def _validate_routes(regions, routes, species):
    """Consume a route stream once against the pinned habitat table."""
    edges, sources = set(), set()
    rows = []
    for row in routes:
        if type(row) not in (tuple, list) or len(row) != 4:
            raise ValueError("invalid route row")
        edge, src, dst, value = row
        if (any(type(v) is not int for v in (edge, src, dst))
                or edge in edges or src in sources or src == dst
                or src not in regions or dst not in regions
                or (species is not None and
                    (species.get(src) is None or species[src] != species.get(dst)))):
            raise ValueError("invalid or duplicate route")
        edges.add(edge)
        sources.add(src)
        rows.append((edge, src, dst, value))
    return sorted(rows), edges


def pin_routes(published, routes, bloom, *, species=None):
    """The cooked request can use only opening adults and young maturing now."""
    validate_bloom(bloom)
    published, species = pin_habitats(published, species)
    routes, _ = _validate_routes(published, routes, species)
    proposals = []
    for edge, src, dst, request in routes:
        if i32(request) < 0:
            raise ValueError("negative proposal")
        lane = published[src].lanes[0]
        bound = lane[FA] + (lane[FY] if bloom else 0)
        pin = (edge, src, dst, min(request, bound))
        proposals.append(pin if species is None else (*pin, species[src]))
    return tuple(proposals)


def migrate(regions, routes, stock, territory, *, frozen=None, species=None, releases=()):
    """One featured producer. D28 supplies the phase 12 edge verdicts."""
    return _migrate(regions, routes, stock, territory, frozen, species, releases)


def _migrate(regions, routes, stock, territory, frozen, species, releases, publication=None):
    regions, species = pin_habitats(regions, species)
    if not isinstance(stock, Mapping):
        raise ValueError("stocking request")
    stock = dict(stock)
    validate_stock(stock, regions)
    if publication is not None:
        clock, orders = publication
        if any((h.season, h.due) != clock for h in regions.values()):
            raise ValueError("wrong publication clock")
        if tuple(sorted(stock.items())) != orders:
            raise ValueError("changed stocking orders")
    territory = tuple(territory)
    if len(territory) != 3 or any(i32(limit) < 0 for limit in territory):
        raise ValueError("invalid territory")
    # A table of amounts alone is for callers deriving verdict endpoints directly
    # from the pins. Independent verdict rows must match the entire frozen path.
    pins = None
    if isinstance(frozen, Mapping):
        if species is not None:
            raise ValueError("species transfer requires full pins")
        frozen = dict(frozen)
    elif frozen is not None:
        def checked():
            for pin in frozen:
                if (type(pin) not in (tuple, list) or len(pin) != (4 if species is None else 5)
                        or type(pin[1]) is not int):
                    raise ValueError("changed species binding")
                if species is not None and (not valid_species(pin[4]) or species.get(pin[1]) != pin[4]):
                    raise ValueError("changed species binding")
                yield pin[:4]
        pins, _ = _validate_routes(regions, checked(), species)
        frozen = {edge: bound for edge, _, _, bound in pins}
    releases = habitat_ids(releases)
    if not releases <= stock.keys():
        raise ValueError("unbound release")
    routes, edges = _validate_routes(regions, routes, species)
    if any(type(valid) is not bool for _, _, _, valid in routes):
        raise ValueError("invalid route verdict")
    if pins is not None and [row[:3] for row in pins] != [row[:3] for row in routes]:
        raise ValueError("changed route endpoints")
    if frozen is not None and (frozen.keys() != edges or any(type(k) is not int for k in frozen)):
        raise ValueError("unbound proposal")
    adults = {k: h.lanes[0][FA] for k, h in regions.items()}
    limits = {k: territory[h.cover] for k, h in regions.items()}
    room = {k: max(0, min(limits[k] - adults[k], CAP - sum(h.lanes[0])))
            for k, h in regions.items()}
    balances = adults.copy()
    moved, paid = {}, {}
    for edge, src, dst, valid in routes:
        # The frozen adult mass is an upper bound even if a harvest is later refused.
        request = adults[src] if frozen is None else frozen[edge]
        if not 0 <= i32(request) <= CAP:
            raise ValueError("proposal exceeds possible opening mass")
        excess = max(0, adults[src] - limits[src])
        amount = min(request, excess, room[dst]) if valid else 0
        balances[src] -= amount
        balances[dst] += amount
        room[dst] -= amount
        moved[edge] = amount
    for k, request in sorted(stock.items()):
        paid[k] = 0 if k in releases and room[k] < request else min(request, room[k])
        balances[k] += paid[k]
    out = {}
    for k, region in regions.items():
        lane, *rest = region.lanes
        out[k] = replace(region, lanes=((lane[OA], lane[OY], balances[k], lane[FY]), *rest))
    return out, moved, paid


@dataclass(frozen=True)
class StockAccount:
    """One exact PR1 pool. One integer unit buys one raw unit of bellreed."""
    owner: int
    lifetime: int
    pool: int
    schema: int
    census: int
    balance: int

    def validate(self):
        if (any(type(v) is not int or not 0 < v < 2**64
                for v in (self.owner, self.lifetime, self.pool, self.schema))
                or type(self.census) is not int or not 0 <= self.census < 2**64
                or type(self.balance) is not int or not 0 <= self.balance < 2**32):
            raise ValueError("invalid stock account")


@dataclass(frozen=True)
class StockReservation:
    """Pin the publication date and per-habitat orders before the sweep."""
    account: StockAccount
    clock: tuple
    orders: tuple

    def __post_init__(self):
        self.account.validate()
        if self.account.census == 2**64 - 1:
            raise ValueError("census exhausted")
        if (type(self.clock) is not tuple or len(self.clock) != 2
                or any(type(v) is not int for v in self.clock)
                or not 0 <= self.clock[0] <= MAX_SEASON or not 0 < self.clock[1] < 2**64):
            raise ValueError("invalid reservation clock")
        if type(self.orders) is not tuple or any(type(row) is not tuple for row in self.orders):
            raise ValueError("invalid reservation orders")
        pinned = dict(self.orders)
        validate_stock(pinned, range(256))
        if self.orders != tuple(sorted(pinned.items())):
            raise ValueError("invalid reservation orders")
        if sum(pinned.values()) > self.account.balance:
            raise ValueError("unfunded stocking")


def publish_stock(regions, routes, territory, *, frozen, orders, reserved, current, clock):
    """The pinned orders and account are from one authenticated opening cut.

    The fixture holds the entire balance until this publication and has one
    clock for all rows. Return the new census and account together.
    """
    current = replace(current)
    current.validate()
    if reserved.account != current:
        raise ValueError("stale reservation")
    season, due = clock
    if type(clock) is not tuple or type(season) is not int or type(due) is not int or clock != reserved.clock:
        raise ValueError("wrong publication clock")
    out, moved, paid = _migrate(regions, routes, orders, territory, frozen, None, (),
                                publication=(clock, reserved.orders))
    account = replace(current, census=current.census + 1, balance=current.balance - sum(paid.values()))
    account.validate()
    return out, moved, paid, account


def seasonal_prefix(keys, ready, due, selected):
    """This synchronized fixture owns one isolated domain-7 bucket in ascending slot order."""
    if type(due) is not int or not 0 < due < 2**64:
        raise ValueError("invalid LC5 deadline")
    n = len(keys)
    # The early second-half set freezes at entry. A checkpoint may precede some
    # of those preparations. The complete first half belongs only to ready.
    early = [k for k in keys if k >= 128]
    done = {k for k in ready if k >= 128}
    chosen = done if selected is None else habitat_ids(selected)
    if chosen != set(early[:len(chosen)]) or not done <= chosen:
        raise ValueError("invalid LC5 selection")
    selected_mask = sum(1 << i for i, k in enumerate(keys) if k in chosen)
    ready_mask = sum(1 << i for i, k in enumerate(keys) if k in ready)
    deadlines = [due] * n + [0] * (MAX_HABITATS - n)
    links = [0x7000 | (i + 1) if i + 1 < n else 0xFFFF for i in range(n)]
    links += [0xFFFE] * (MAX_HABITATS - n)
    return SEASONAL_PREFIX.pack(selected_mask, ready_mask, *deadlines, *links)


def checkpoint(published, private, harvest, effects, pinned, pending, *,
               generation=0, crossing=True, proposals=(), selected=None):
    """Phase 4 stop. Keep the published deadline live until phase 12 commits the new cut."""
    keys = sorted(habitat_ids(published))
    if not habitat_ids(private) <= set(keys) or type(crossing) is not bool:
        raise ValueError("invalid LC5 staging")
    due = published[keys[0]].due if keys else 100
    bank = seasonal_prefix(keys, private, due, selected)

    def rows(regions, expected_due):
        for k, h in sorted(regions.items()):
            if h.key != k or h.due != expected_due:
                raise ValueError("wrong LC5 habitat or deadline")
            totals, packet = pack_detail_v2(h, hhtw_slot=keys.index(k))
            yield k, totals, packet.hex()

    return json.dumps([list(rows(published, due)), list(rows(private, due + 100 * crossing)), harvest,
                       sorted(effects.items()), sorted(pinned.items()), sorted(pending.items()),
                       [generation, crossing, proposals, bank.hex()]])


ENVELOPE_LIMIT = 64 * 1024
ENVELOPE_DEPTH = 6  # one receipt pair: envelope, effects, row, values, receipts, pair


def open_envelope(data):
    """Check size, nesting and form of a checkpoint. The bounds hold before the parser runs."""
    if type(data) is not str or len(data) > ENVELOPE_LIMIT:
        raise ValueError("oversized checkpoint")
    depth = 0
    # Brackets inside strings are data. An unclosed string runs to the end, and the parser refuses it.
    for ch in re.findall(r"[][{}]", re.sub(r'"(?:[^"\\]|\\.)*"?', "", data, flags=re.DOTALL)):
        depth += 1 if ch in "[{" else -1
        if not 0 <= depth <= ENVELOPE_DEPTH:
            raise ValueError("checkpoint nesting")
    records = json.loads(data)
    if json.dumps(records) != data:
        raise ValueError("checkpoint is not in the form that `checkpoint` writes")
    return records


def resume(data, keys, ordinal, *, staged=(), generation=0, crossing=True, routes=None, species=None,
           selected=None):
    """Check the independent calendar and BS1 generation. Route users also get their pins."""
    keys = habitat_ids(keys)
    first = {k for k in keys if k < 128}
    staged = habitat_ids(staged)
    if staged != set(sorted(keys - first)[:len(staged)]):
        raise ValueError("invalid early preparation")
    if (type(crossing) is not bool or type(ordinal) is not int
            or not 0 <= ordinal <= MAX_SEASON - crossing):
        raise ValueError("invalid census ordinal")
    bloom = ordinal % 2 == 0 if crossing else None
    ready = first | staged

    def array(values, size=None):
        if type(values) is not list or (size is not None and len(values) != size):
            raise ValueError("invalid census record")
        return values

    published, private, harvest, effects, pinned, pending, cut = array(open_envelope(data), 7)
    saved, transition, proposals, prefix = array(cut, 4)
    if (type(generation) is not int or not 0 <= generation < 2**64
            or type(saved) is not int or saved != generation or transition is not crossing):
        raise ValueError("stale census generation or transition")
    roster = sorted(keys)
    due = (ordinal + 1) * 100
    if prefix != seasonal_prefix(roster, ready, due, selected).hex():
        raise ValueError("wrong LC5 mask, deadline or wheel link")
    validate_harvest(array(harvest))
    harvest = tuple(map(tuple, harvest))
    if harvest and not keys:
        raise ValueError("unbound harvest")

    def unique(rows):
        if not habitat_ids(k for k, _ in rows) <= keys:
            raise ValueError("unbound record")
        if any(a[0] >= b[0] for a, b in zip(rows, rows[1:])):
            raise ValueError("records are not in ID order")
        return dict(rows)

    def stock(rows):
        orders = unique([array(row, 2) for row in array(rows)])
        validate_stock(orders, keys)
        return orders

    pinned, pending = stock(pinned), stock(pending)

    def habitats(rows, expected, season):
        records = []
        for row in array(rows):
            k, totals, raw = array(row, 3)
            # `fromhex` also takes capitals and spaces, which `checkpoint` never writes.
            if type(raw) is not str or (packet := bytes.fromhex(raw)).hex() != raw:
                raise ValueError("invalid habitat packet")
            records.append((k, unpack_detail_v2(k, array(totals, 4), packet, hhtw_slot=roster.index(k),
                                               season=season, due=(season + 1) * 100)))
        out = unique(records)
        if out.keys() != expected:
            raise ValueError("incomplete generation")
        return out

    published = habitats(published, keys, ordinal)
    private = habitats(private, ready, ordinal + crossing)
    width = 4 if species is None else 5
    proposals = tuple(tuple(array(row, width)) for row in array(proposals))
    if (any(type(v) is not int for row in proposals for v in row[:4])
            or (species is not None and any(not valid_species(row[4]) for row in proposals))
            or proposals != pin_routes(published, () if routes is None else routes, bloom, species=species)):
        raise ValueError("missing or changed proposal")

    def effect(row):
        k, values = array(row, 2)
        receipts, cap = array(values, 2)
        if ((type(cap) is not int if crossing else cap is not None)
                or len(array(receipts)) != len(harvest)
                or any(type(n) is not int for pair in receipts for n in array(pair, 2))):
            raise ValueError("invalid receipts")
        return k, (tuple(map(tuple, receipts)), cap)

    effects = unique([effect(row) for row in array(effects)])
    if effects.keys() != ready:
        raise ValueError("incomplete receipts")
    for k in ready:
        operation = prepare if k in staged else sweep
        if (private[k], *effects[k]) != operation(published[k], bloom, harvest):
            raise ValueError("torn snapshot")
    restored = published, private, harvest, effects, pinned, pending
    return restored if routes is None else (*restored, proposals)


def orchard(ends, keys, save=False, restock=True):
    """Synchronized fixture clock. Every other crossing is a bloom.

    Harvest at the first bloom. A stocking order arrives between the two
    half-sweeps, too late to enter the frozen first census.
    """
    keys = tuple(keys)
    if not keys:
        raise ValueError("empty orchard")
    published = admit_v2([Habitat(k) for k in keys])
    history = []
    pending = {}
    previous = 0
    for end in ends:
        if type(end) not in (int, Fraction) or not previous <= end < 100 * (MAX_SEASON + 1):
            raise ValueError("invalid orchard calendar")
        previous = end
        while published[keys[0]].due <= end:
            opening = published[keys[0]]
            bloom = opening.season % 2 == 0
            harvest = ((1, 0, FA, 6 * Q),) if opening.season == 0 else ()
            pinned, pending = pending, {}
            private, effects = {}, {}
            for phase in (4, 12):
                for k in keys:
                    if (k < 128) == (phase == 4):
                        out, receipts, ceiling = sweep(published[k], bloom, harvest)
                        private[k] = out
                        effects[k] = (receipts, ceiling)
                if phase == 4:
                    if opening.season == 0 and restock:
                        pending = {k: 2 * Q for k in keys}
                    if save:
                        data = checkpoint(published, private, harvest, effects, pinned, pending,
                                          generation=len(history))
                        published, private, harvest, effects, pinned, pending = resume(
                            data, keys, len(history), generation=len(history))
            published, _, paid = migrate(private, (), pinned, (CAP,) * 3)
            history.append((published, effects, paid))
    return history


class Orchard(unittest.TestCase):
    def test_lc5_wire_golden_and_bound_slots(self):
        # Independent literal also decoded by Rust W15. Deliberately distinct OY, FY, FA.
        golden = bytes.fromhex("010000020000452301 000000000000010000 000100030000000000 "
                               "000000000008000000 0700ff82ffff0900")
        h = Habitat(255, ((1, 1, 0x012345, 2), (0, 0, 1, 0), (1, 256, 0, 3), (0, 0, 0, CAP)),
                    cover=2, pollinated=True, season=65535, due=2**64 - 1)
        totals = (74569, 1, 260, CAP)
        self.assertEqual(pack_detail_v2(h, hhtw_slot=9), (totals, golden))
        for slot in range(10):
            raw = golden[:-2] + slot.to_bytes(2, "little")
            read = lambda **kw: unpack_detail_v2(255, totals, memoryview(raw).cast("I"), due=h.due, **kw)
            self.assertEqual(read(hhtw_slot=slot, season=65535), h)
            for wrong in ((slot + 1) % 10, 10, True, -1):
                with self.assertRaises(ValueError):
                    read(hhtw_slot=wrong, season=65535)
            with self.assertRaises(ValueError):
                read(hhtw_slot=slot, season=65534)
        self.assertEqual(admit_v2([h] + [Habitat(k) for k in reversed(range(9))], 912)[255], h)
        with self.assertRaises(ValueError):
            admit_v2([h], 911)
        for bad in (None, list(golden), memoryview(golden * 2)[::2], golden + b"x",
                    *(golden[:cut] for cut in range(44))):
            with self.assertRaises(ValueError):
                unpack_detail_v2(255, totals, bad, due=h.due, hhtw_slot=9, season=h.season)
        for bad_totals in ((74567, *totals[1:]), (CAP + 1, *totals[1:]), (74569, True, 260, CAP)):
            with self.assertRaises(ValueError):
                unpack_detail_v2(255, bad_totals, golden, due=h.due, hhtw_slot=9, season=h.season)
        for flags in range(256):
            candidate = golden[:39] + bytes([flags]) + golden[40:]
            if flags in (0, 1, 2, 128, 129, 130):
                row = unpack_detail_v2(255, totals, candidate, due=h.due, hhtw_slot=9, season=h.season)
                self.assertEqual(row, replace(h, cover=flags & 3, pollinated=flags >= 128))
            else:
                with self.assertRaises(ValueError):
                    unpack_detail_v2(255, totals, candidate, due=h.due, hhtw_slot=9, season=h.season)

    def test_lc5_wheel_and_generations_share_one_cut(self):
        # Slot 1 used to contribute 65,536 to the season of the second habitat.
        opening = orchard((500,), (128, 127), save=True)[-1][0]
        self.assertEqual(pack_detail_v2(opening[128], hhtw_slot=1)[1][36:].hex(), "0700808205000100")
        staged, receipts, cap = sweep(opening[127], False)
        image = checkpoint(opening, {127: staged}, (), {127: (receipts, cap)}, {}, {})
        saved = json.loads(image)
        self.assertEqual(len(bytes.fromhex(saved[0][1][2])), 44)
        self.assertEqual(resume(image, (127, 128), 5)[0], opening)
        bank = bytes.fromhex(saved[6][3])
        self.assertEqual(len(bank), 108)
        self.assertEqual(bank[8:24], (600).to_bytes(8, "little") * 2)
        self.assertEqual(bank[88:92], b"\x01\x70\xff\xff")
        early = checkpoint(opening, {127: staged}, (), {127: (receipts, cap)}, {}, {}, selected=(128,))
        self.assertEqual(bytes.fromhex(json.loads(early)[6][3])[:4], b"\x02\x00\x01\x00")
        self.assertEqual(resume(early, opening, 5, selected=(128,))[0], opening)
        with self.assertRaises(ValueError):
            resume(early, opening, 5)
        with self.assertRaises(ValueError):
            resume(image, opening, 5, selected=(128,))
        for i in range(len(bank)):
            saved[6][3] = (bank[:i] + bytes([bank[i] ^ 1]) + bank[i + 1:]).hex()
            with self.assertRaises(ValueError):
                resume(json.dumps(saved), opening, 5)
        saved[6][3] = bank.hex()
        saved[0][1][2] = saved[0][1][2][:-4] + "0000"
        with self.assertRaises(ValueError):
            resume(json.dumps(saved), opening, 5)

        last = Habitat(128, season=65534, due=6553500)
        final = sweep(last, True)[0]
        self.assertEqual(final.season, 65535)
        self.assertEqual(sweep(final, None)[0].season, 65535)
        with self.assertRaises(ValueError):
            sweep(final, False)
        image = checkpoint({128: final}, {}, (), {}, {}, {}, crossing=False)
        self.assertEqual(resume(image, (128,), 65535, crossing=False)[0][128], final)

    def test_ordinary_census_restores_without_advancing_the_calendar(self):
        opening = admit([Habitat(k, pollinated=True) for k in (127, 128, 255)])
        harvest = ((1, 0, FA, Q),)
        private, effects = {}, {}
        for k, operation in ((127, sweep), (128, prepare)):
            private[k], receipts, cap = operation(opening[k], None, harvest)
            effects[k] = receipts, cap
            self.assertEqual((private[k].season, private[k].due, private[k].pollinated, cap),
                             (0, 100, True, None))
        snapshot = checkpoint(opening, private, harvest, effects, {}, {}, crossing=False)
        self.assertEqual(resume(snapshot, opening, 0, staged=(128,), crossing=False),
                         (opening, private, harvest, effects, {}, {}))
        with self.assertRaises(ValueError):
            resume(snapshot, opening, 0, staged=(128,))
        for staged in ((128, 128), (128.0,), (255,)):
            with self.assertRaises(ValueError):
                resume(snapshot, opening, 0, staged=staged, crossing=False)

    def test_no_ready_rows_still_require_admitted_habitats_and_typed_inputs(self):
        opening = admit([Habitat(k) for k in range(128, 138)])
        claim = (1, 0, FA, 1)
        snapshot = checkpoint(opening, {}, (claim,), {}, {128: 1}, {128: I32_MAX})
        accepted = opening, {}, (claim,), {}, {128: 1}, {128: I32_MAX}
        self.assertEqual(resume(snapshot, opening, 0), accepted)
        excess = {**opening, 255: Habitat(255)}
        with self.assertRaises(ValueError):
            resume(checkpoint(excess, {}, (), {}, {}, {}), excess, 0)
        for keys in ((*opening, 128), (128.0, *list(opening)[1:])):
            with self.assertRaises(ValueError):
                resume(snapshot, keys, 0)
        for ordinal in (False, 0.0, -1, 2**32 - 1):
            with self.assertRaises(ValueError):
                resume(snapshot, opening, ordinal)
        for row in ((), (1, 0, FA), (True, 0, FA, 1), (1, False, FA, 1),
                    (1, 0, 2.0, 1), (1, 0, FY, 1), (1, 0, FA, True),
                    (1, 0, FA, 0), (1, 0, FA, I32_MAX + 1)):
            with self.subTest(row=row), self.assertRaises(ValueError):
                resume(checkpoint(opening, {}, (row,), {}, {}, {}), opening, 0)
        for claims in ((claim, claim), (claim, (2, 0, FA, 1), (3, 0, FA, 1))):
            with self.assertRaises(ValueError):
                resume(checkpoint(opening, {}, claims, {}, {}, {}), opening, 0)
        for index in (4, 5):
            for value in (-1, 0, True, 1.0, I32_MAX + 1, 2**33):
                records = json.loads(snapshot)
                records[index][0][1] = value
                with self.subTest(index=index, value=value), self.assertRaises(ValueError):
                    resume(json.dumps(records), opening, 0)
        self.assertEqual(resume(snapshot, opening, 0), accepted)

    def test_envelope_is_bounded_before_it_is_parsed(self):
        opening = admit([Habitat(k) for k in (127, *range(128, 137))])
        harvest = ((2**64 - 1, 0, FA, I32_MAX), (2**64 - 2, 3, OA, I32_MAX))
        h, receipts, cap = sweep(opening[127], True, harvest)
        good = checkpoint(opening, {127: h}, harvest, {127: (receipts, cap)}, {}, {k: I32_MAX for k in opening})
        want = resume(good, opening, 0)
        self.assertLess(len(good), ENVELOPE_LIMIT // 8)
        self.assertEqual(open_envelope('["[[[[[[[[", "\\\\"]'), ["[[[[[[[[", "\\"])  # brackets in strings
        self.assertEqual(open_envelope("[" * ENVELOPE_DEPTH + "]" * ENVELOPE_DEPTH), [[[[[[]]]]]])

        deep = ENVELOPE_DEPTH + 1
        with patch.object(json, "loads", side_effect=AssertionError("parsed")):
            for bad, why in (
                ("[" * 200_000, "oversized"),
                ("[" * deep + "]" * deep, "nesting"),
                ("[" * ENVELOPE_LIMIT, "nesting"),
                ('{"a":' * deep, "nesting"),
                ("]", "nesting"),
                (good.replace("[", "[" * 3, 1), "nesting"),
                (good + " " * ENVELOPE_LIMIT, "oversized"),
                (good.encode(), "oversized"),
            ):
                with self.subTest(bad=bad[:12], why=why), self.assertRaisesRegex(ValueError, why):
                    resume(bad, opening, 0)
        # Another form of the same records, trailing data, and strings that never close.
        self.assertIn('"0', good)  # the first digit of a packet
        for bad in (good + " ", good + "[]", good.replace(", ", ","), good.replace('"0', r'"\u0030', 1),
                    '"' + r'\"' * 30_000, "[" + "9" * 5_000 + "]"):
            with self.subTest(bad=bad[:12]), self.assertRaises(ValueError):
                resume(bad, opening, 0)
        # Every list has one order, and a packet has one spelling.
        early, *paid = prepare(opening[128], True, harvest)
        both = checkpoint(opening, {127: h, 128: early}, harvest, {127: (receipts, cap), 128: tuple(paid)},
                          {127: Q, 128: Q}, {127: Q, 128: Q})
        resume(both, opening, 0, staged=(128,))
        for index in (0, 1, 3, 4, 5):
            records = json.loads(both)
            records[index].reverse()
            with self.subTest(index=index), self.assertRaisesRegex(ValueError, "ID order"):
                resume(json.dumps(records), opening, 0, staged=(128,))
        for spell in (str.upper, lambda raw: raw[:2] + " " + raw[2:]):
            records = json.loads(good)
            records[0][0][2] = spell(records[0][0][2])
            with self.assertRaisesRegex(ValueError, "habitat packet"):
                resume(json.dumps(records), opening, 0)
        # A flipped bit is refused with ValueError or gives another value. A cut is always refused.
        opening = {k: opening[k] for k in (127, 128)}
        good = checkpoint(opening, {127: h}, harvest, {127: (receipts, cap)}, {}, {128: Q})
        want = resume(good, opening, 0)
        for at in range(len(good)):
            for mask in (1, 2, 4, 8, 16, 32, 64):
                bad = good[:at] + chr(ord(good[at]) ^ mask) + good[at + 1:]
                try:
                    self.assertNotEqual(resume(bad, opening, 0), want, f"byte {at} mask {mask}")
                except ValueError:
                    pass
            with self.assertRaises(ValueError, msg=f"cut to {at} B"):
                resume(good[:at], opening, 0)

    def test_numeric_aliases_cannot_replace_ids_or_receipts(self):
        opening = admit([Habitat(1)])
        harvest = ((1, 0, FA, 1),)
        h, receipts, cap = sweep(opening[1], True, harvest)
        snapshot = checkpoint(opening, {1: h}, harvest, {1: (receipts, cap)}, {1: Q}, {1: Q})
        for alias in (True, 1.0):
            with self.assertRaises(ValueError):
                admit([Habitat(alias)])
            with self.assertRaises(ValueError):
                resume(snapshot, (alias,), 0)
            for index in (0, 1, 3, 4, 5):
                records = json.loads(snapshot)
                records[index][0][0] = alias
                with self.assertRaises(ValueError):
                    resume(json.dumps(records), opening, 0)
            for field in (0, 1):
                records = json.loads(snapshot)
                records[3][0][1][0][0][field] = alias
                with self.assertRaises(ValueError):
                    resume(json.dumps(records), opening, 0)
        records = json.loads(snapshot)
        records[3][0][1][1] = float(cap)
        with self.assertRaises(ValueError):
            resume(json.dumps(records), opening, 0)

    def test_no_second_yield_or_age_step_between_boundaries(self):
        h = Habitat(128, ((0, 0, 4 * Q, 0), (0, 0, 3 * Q, 0), EMPTY, EMPTY))
        h, _, crates = sweep(h, True)
        self.assertEqual((crates, h.lanes[0][FY]), (2, 2 * Q))
        # Later cuts affect the next bloom, not the recorded fruit set.
        h, receipts, ceiling = sweep(h, None, ((2, 0, FA, 4 * Q),))
        self.assertEqual((receipts, ceiling), (((2, 4 * Q),), None))
        self.assertEqual((h.season, h.due, h.cover, h.pollinated), (1, 200, 2, True))
        self.assertEqual(h.lanes[0], (0, 0, 0, 2 * Q))
        for _ in range(3):
            self.assertEqual(sweep(restore(128, *h.save()), None), (h, (), None))
        h = sweep(h, False)[0]
        self.assertEqual((h.pollinated, h.cover, h.lanes[0][FY]), (False, 1, 2 * Q))
        h, _, crates = sweep(h, True)
        self.assertEqual((h.lanes[0][FA], h.pollinated, crates), (2 * Q, False, 0))

    def test_recheck_claims_from_frozen_input_before_award(self):
        h = Habitat(128)
        commands = ((1, 0, FA, 6 * Q), (2, 0, FA, 3 * Q))
        provisional = sweep(h, True, commands)
        self.assertEqual(provisional[1:], (((1, 6 * Q), (2, 0)), 0))
        # The first claim lost its physical reservation. The second can now win.
        confirmed = sweep(h, True, commands, invalid=(1,))
        self.assertEqual(confirmed[1:], (((1, 0), (2, 3 * Q)), 2))
        self.assertTrue(confirmed[0].pollinated)
        self.assertEqual(confirmed[0].lanes[0][FA], 5 * Q)
        self.assertEqual(sweep(restore(128, *h.save()), True, commands, invalid=(1,)), confirmed)
        denied = sweep(h, True, iter(commands), invalid=iter((2, 1)))
        self.assertEqual(denied, (sweep(h, True)[0], ((1, 0), (2, 0)), 4))
        for invalid in ((True,), (3,)):
            with self.assertRaises(ValueError):
                sweep(h, True, commands, invalid=invalid)

    def test_owner_order_matches_reload_for_mixed_harvest_rows(self):
        opening = admit([Habitat(127)])
        claims = ([2, 0, FA, 3 * Q], (1, 0, FA, 6 * Q))
        out, receipts, cap = sweep(opening[127], True, claims)
        self.assertEqual(receipts, ((1, 6 * Q), (2, 0)))
        data = checkpoint(opening, {127: out}, claims, {127: (receipts, cap)}, {}, {})
        rows, private, saved, effects, _, _ = resume(data, opening, 0)
        self.assertEqual(sweep(rows[127], True, saved), (private[127], *effects[127]))
        for alias in (0, 1.0, "bloom"):
            with self.assertRaises(ValueError):
                prepare(out, alias)
            with self.assertRaises(ValueError):
                finish(out, alias)
            with self.assertRaises(ValueError):
                pin_routes(opening, (), alias)
            with self.assertRaises(ValueError):
                sweep(out, None, disturbed=alias)

    def test_wrong_calendar_partial_generation_and_torn_receipt(self):
        keys = [127, 128]
        current = admit([Habitat(k) for k in keys])
        h, receipts, ceiling = sweep(current[127], True)
        snapshot = checkpoint(current, {127: h}, (), {127: (receipts, ceiling)}, {}, {128: Q})
        self.assertEqual(resume(snapshot, keys, 0)[1][127], h)
        with self.assertRaises(ValueError):
            resume(snapshot, keys, 1)
        for index in (0, 1, 3, 5):
            records = json.loads(snapshot)
            records[index].append(records[index][0])
            with self.assertRaises(ValueError):
                resume(json.dumps(records), keys, 0)
        for index in (0, 1, 3):
            records = json.loads(snapshot)
            records[index].pop()
            with self.assertRaises(ValueError):
                resume(json.dumps(records), keys, 0)
        records = json.loads(snapshot)
        records[3][0][1][1] -= 1
        with self.assertRaises(ValueError):
            resume(json.dumps(records), keys, 0)

    def test_pre_growth_verdict_survives_save_until_next_boundary(self):
        for p, m, crates in ((4 * Q, 3 * Q, 2), (4 * Q - 1, 3 * Q, 0),
                             (4 * Q, 3 * Q - 1, 0), (6 * Q - 1, 3 * Q, 2)):
            h = Habitat(127, ((0, 0, p, 0), (0, 0, m, 0), EMPTY, EMPTY))
            out, _, ceiling = sweep(h, True)
            self.assertEqual(ceiling, crates)
            totals, packet = out.save()
            self.assertEqual(packet[51], out.cover | (128 if crates else 0))
            restored = restore(127, totals, packet)
            self.assertEqual(restored.pollinated, bool(crates))
            self.assertFalse(sweep(restored, False)[0].pollinated)
            for bit in range(2, 7):
                wrong = bytearray(packet)
                wrong[51] |= 1 << bit
                with self.assertRaises(ValueError):
                    restore(127, totals, wrong)

    def test_feedback_baseline_harvest_paid_recovery_and_no_intervention(self):
        h = Habitat(127)
        control, receipts, ceiling = sweep(h, True)
        self.assertEqual((control.lanes, receipts, ceiling), (h.lanes, (), 4))
        history = orchard([500], [127, 128])
        self.assertEqual([events[127][1] for _, events, _ in history], [0, 0, 0, 0, 2])
        self.assertEqual([events[127][0] for _, events, _ in history],
                         [((1, 6 * Q),), (), (), (), ()])
        self.assertEqual([paid.get(127, 0) for _, _, paid in history], [0, 2 * Q, 0, 0, 0])
        expected = [(2 * Q, 0, 2 * Q, 0), (4 * Q, 0, 2 * Q, 0),
                    (4 * Q, 0, 2 * Q, 3 * Q // 2), (4 * Q, 0, 2 * Q, 3 * Q // 2),
                    (4 * Q, 2 * Q, 7 * Q // 2, 0)]
        for (states, _, _), values in zip(history, expected):
            for region in states.values():
                p, m = region.lanes[:2]
                self.assertEqual((*p[FA:], *m[FA:]), values)
        untreated = orchard([500], [127, 128], restock=False)
        self.assertTrue(all(state[127].lanes[0][FA] == 2 * Q and events[127][1] == 0
                            for state, events, _ in untreated))
        self.assertLess(untreated[-1][0][127].lanes[1][FA], Q)

    def test_late_replant_needs_pollinators_after_local_extinction(self):
        depleted = orchard([900], [128], save=True, restock=False)[-1][0]
        self.assertEqual(depleted[128].lanes[1], EMPTY)
        # Reeds can be restored with paid stock. The missing moths cannot
        # be regenerated by promoting the bank or simply waiting for bloom.
        out, _, paid = migrate(depleted, (), {128: 2 * Q}, (CAP,) * 3)
        self.assertEqual(paid, {128: 2 * Q})
        h = sweep(out[128], False)[0]
        for _ in range(4):
            h, _, crates = sweep(restore(128, *h.save()), True)
            self.assertEqual((h.lanes[0][FA], h.lanes[1], crates), (4 * Q, EMPTY, 0))
            h = sweep(h, False)[0]

    def test_exact_boundaries_repeated_ticks_restore_and_worker_order(self):
        keys = (0, 127, 128, 255)
        expected = orchard(range(501), keys)
        self.assertEqual(len(expected), 5)
        before = 500 - Fraction(1, 2**60)
        self.assertEqual(float(before), 500.0)
        self.assertEqual(orchard((before,), iter(keys)), expected[:-1])
        self.assertEqual(orchard((before, 500), keys, save=True), expected)
        for cuts in ((float(before),), (float("nan"),), (True,), (100, 99), (100 * 2**32,)):
            with self.assertRaisesRegex(ValueError, "calendar"):
                orchard(cuts, keys)
        for order in permutations(keys):
            for cuts in ((500,), (99, 100, 100, 390, 499, 500), (0, 499, 500, 500)):
                self.assertEqual(orchard(cuts, order, save=True), expected)


class Cohorts(unittest.TestCase):
    def test_route_callbacks_cannot_rebind_stock_or_publication(self):
        clock = (1, 200)
        account = StockAccount(1, 1, 1, 1, 5, 1)
        reservation = StockReservation(account, clock, ((128, 1),))
        for back in ({}, ()):
            rows = {128: Habitat(128, ZERO, season=1, due=200)}
            orders = {128: 1}

            def late():
                orders[128] = Q
                rows[128] = replace(rows[128], season=2, due=300, realm=22)
                yield from ()

            after, moved, paid, closing = publish_stock(
                rows, late(), (CAP,) * 3, frozen=back, orders=orders,
                reserved=reservation, current=account, clock=clock)
            self.assertEqual((moved, paid, closing),
                             ({}, {128: 1}, replace(account, balance=0, census=6)))
            self.assertEqual(after[128], Habitat(128, ((0, 0, 1, 0), *ZERO[1:]), season=1, due=200))

    def test_early_binding_of_lanes_species_pins_and_territory(self):
        lanes = [list(row) for row in ZERO]
        lanes[0][FA] = Q
        rows = {0: Habitat(0, lanes, cover=0), 1: Habitat(1, ZERO, cover=2)}
        species = {0: "reed", 1: "reed"}

        def requests():
            lanes[0][FA] = 0
            species[0] = species[1] = "oak"
            yield (9, 0, 1, CAP)

        self.assertEqual(pin_routes(rows, requests(), False, species=species),
                         ((9, 0, 1, Q, "reed"),))
        lanes[0][FA] = Q
        caps, frozen = [0, 0, CAP], {9: Q // 2}

        def verdicts():
            caps[2] = 0
            lanes[0][FA] = 0
            frozen[9] = CAP
            yield (9, 0, 1, True)

        out, moved, _ = migrate(rows, verdicts(), {}, caps, frozen=frozen)
        self.assertEqual((moved, out[0].lanes[0][FA], out[1].lanes[0][FA]),
                         ({9: Q // 2}, Q // 2, Q // 2))

    def test_harvest_row_cannot_change_during_veto(self):
        request = [1, 0, FA, Q]

        def veto():
            request[3] = -Q
            yield from ()

        after, receipts, _ = prepare(Habitat(1), False, (request,), invalid=veto())
        self.assertEqual((receipts, after.lanes[0][FA]), (((1, Q),), CAP - Q))

    def test_extinct_lanes_skip_products_but_not_reciprocal_or_ordered_addition(self):
        with patch(__name__ + ".mul", wraps=mul) as products:
            for rate in (Q, -Q, -2**31, I32_MAX):
                self.assertEqual(step(0, rate, CAP, (Q,)*4, EMPTY), 0)
            self.assertEqual(products.call_count, 0)
            with self.assertRaisesRegex(ValueError, "reciprocal"):
                step(0, Q, 1)
            with self.assertRaisesRegex(ValueError, "overflow"):
                step(0, I32_MAX, CAP, (1, -1, 0, 0), (Q,)*4)
            self.assertEqual(products.call_count, 1)

    def test_sparse_step_matches_checked_dense_products_and_refusals(self):
        def dense(x, rate, cap, row, pops):
            if not cap:
                return 0
            inv = i32((1 << 32) // cap)
            u = i32(rate - mul(rate, mul(x, inv)))
            for a, p in zip(row, pops):
                u = i32(u + mul(a, p))
            return min(cap, max(0, x + mul(x, u)))

        def outcome(f, *args):
            try:
                return f(*args)
            except ValueError:
                return "overflow"

        rng = Random(2801)
        masses = (0, 1, 2, 3, Q-1, Q, CAP, I32_MAX)
        rates = (0, 0, 0, -2**31, -Q, -1, 1, Q, I32_MAX)
        for _ in range(2048):
            args = (rng.choice(masses), rng.choice(rates), rng.choice(masses),
                    tuple(rng.choice(rates) for _ in range(4)),
                    tuple(rng.choice(masses) for _ in range(4)))
            self.assertEqual(outcome(step, *args), outcome(dense, *args))
        with self.assertRaisesRegex(ValueError, "overflow"):
            step(I32_MAX, 0, 3)
        with self.assertRaisesRegex(ValueError, "overflow"):
            step(0, 0, CAP, (I32_MAX, 1, -1, 0), (Q,) * 4)

        web = (EMPTY, (0, 0, -Q//2, 0), (0, Q//8, 0, 0), EMPTY)
        pops = (Q, 4*Q, Q, Q)
        for rates, matrix, expected in ((EMPTY, web, 4), (EMPTY, ZERO, 0),
                                        ((Q,)*4, ((1,)*4,)*4, 28)):
            def count_products(f):
                with patch(__name__ + ".mul", wraps=mul) as ops:
                    result = tuple(f(x, r, CAP, a, pops) for x,r,a in zip(pops, rates, matrix))
                    return result, ops.call_count
            reference, before = count_products(dense)
            actual, after = count_products(step)
            self.assertEqual((actual, before, after), (reference, 28, expected))

    def test_stocking_uses_the_pinned_pool_and_clock_once(self):
        opening = admit((Habitat(127), Habitat(128, ZERO, cover=2)))
        grant = StockAccount(31, 2, 9, 1, 6, 2 * Q)
        reservation = StockReservation(grant, (0, 100), ((128, 2 * Q),))
        requests = ((5, 127, 128, 2 * Q),)
        pins = pin_routes(opening, requests, None)
        image = checkpoint(opening, {127: opening[127]}, (), {127: ((), None)},
                           {128: 2 * Q}, {}, generation=grant.census, crossing=False, proposals=pins)
        first, ready, _, _, orders, _, pins = resume(image, opening, 0, generation=grant.census,
                                                    crossing=False, routes=requests)
        ready[128] = sweep(first[128], None)[0]

        def publish(valid, current=grant, rows=ready, clock=(0, 100)):
            return publish_stock(rows, ((5, 127, 128, valid),), (0, Q, 3 * Q), frozen=pins,
                                 orders=orders, reserved=reservation, current=current, clock=clock)

        for valid, arrival, charge in ((False, 0, 2 * Q), (True, 2 * Q, Q)):
            out, moved, paid, closing = publish(valid)
            self.assertEqual((moved, paid), ({5: arrival}, {128: charge}))
            self.assertEqual(out[128].lanes[0][FA], arrival + charge)
            self.assertEqual(closing, replace(grant, balance=2 * Q - charge, census=7))
            with self.assertRaisesRegex(ValueError, "stale"):
                publish(valid, closing)
        for field in ("owner", "lifetime", "pool", "schema", "census", "balance"):
            with self.assertRaises(ValueError):
                publish(True, replace(grant, **{field: getattr(grant, field) + 1}))
        poor = replace(grant, balance=2 * Q - 1)
        with self.assertRaisesRegex(ValueError, "unfunded"):
            replace(reservation, account=poor)
        for clock in ((False, 100), (0, 100.0), (0, 101), (1, 100)):
            with self.assertRaises(ValueError):
                publish(True, clock=clock)
        foreign = {128: replace(ready[128], realm=8)}
        with self.assertRaises(ValueError):
            migrate(foreign, (), orders, (CAP,) * 3)
        self.assertEqual(ready, opening)

    def test_stocking_without_routes_still_checks_the_original_cut(self):
        opening = admit((Habitat(127), Habitat(128, ZERO, cover=2)))
        grant = StockAccount(31, 2, 9, 1, 2**64 - 2, 2 * Q)
        reservation = StockReservation(grant, (0, 100), ((128, Q),))

        def publish(rows, clock, orders):
            return publish_stock(rows, (), (0, Q, 3 * Q), frozen=(), orders=orders,
                                 reserved=reservation, current=grant, clock=clock)

        later = {k: replace(row, season=1, due=200) for k, row in opening.items()}
        with self.assertRaisesRegex(ValueError, "publication clock"):
            publish(later, (1, 200), {128: Q})
        for changed in ({127: Q}, {128: 2 * Q}, {}):
            with self.assertRaisesRegex(ValueError, "changed stocking orders"):
                publish(opening, (0, 100), changed)
        _, _, paid, terminal = publish(opening, (0, 100), {128: Q})
        self.assertEqual((paid, terminal.census, terminal.balance), ({128: Q}, 2**64 - 1, Q))
        terminal.validate()
        with self.assertRaisesRegex(ValueError, "census exhausted"):
            replace(reservation, account=terminal)

    def test_checked_trophic_rows_and_widened_clipping(self):
        # The final addition can cross i32 before clamping. Intermediate u cannot.
        self.assertEqual(step(I32_MAX, 0, I32_MAX, (1, 0, 0, 0), (Q, 0, 0, 0)), I32_MAX)
        with self.assertRaises(ValueError):
            step(Q, 0, CAP, (I32_MAX, 1, -1, 0), (Q,) * 4)
        for capacity in (0, CAP):
            for rate, row, populations in ((False, EMPTY, EMPTY), (0, (Q,), EMPTY),
                                           (0, EMPTY, (Q,) * 3), (0, EMPTY, (-1,) * 4),
                                           (0, (I32_MAX + 1,) * 4, EMPTY)):
                with self.assertRaises(ValueError):
                    step(Q, rate, capacity, row, populations)
        for survivors in (-1, True, I32_MAX + 1):
            with self.assertRaises(ValueError):
                refine((1, 0, 0, 0), survivors)

    def test_frozen_food_web_and_nonbreeding_rows(self):
        # Owls in lane 2 feed on moths in lane 1. Sequential reads would lose
        # half the owl gain by feeding only on the reduced moth total.
        web = (EMPTY, (0, 0, -Q // 2, 0), (0, Q // 8, 0, 0), EMPTY)
        lanes = (EMPTY, (0, 0, 4 * Q, 0), (Q, 0, 0, 0), EMPTY)
        after = trophic(lanes, EMPTY, (CAP,) * 4, web)
        self.assertEqual(after, (EMPTY, (0, 0, 2 * Q, 0), (Q, Q // 2, 0, 0), EMPTY))
        young = (EMPTY, (0, 0, 0, 4 * Q), (0, Q, 0, 0), EMPTY)
        after = trophic(young, EMPTY, (CAP,) * 4, web)
        self.assertEqual(after, (EMPTY, (0, 0, 0, 2 * Q), young[2], EMPTY))
        self.assertEqual(trophic(young, EMPTY, (CAP, 3 * Q, 0, CAP))[1:3],
                         ((0, 0, 0, 3 * Q), EMPTY))
        with self.assertRaises(ValueError):
            trophic(lanes, EMPTY, (CAP,) * 4, (EMPTY, (0, I32_MAX, 0, 0), EMPTY, EMPTY))

    def test_stable_remainder_and_rounded_share_limits(self):
        # The first fractional row wins, even if the last has a larger remainder.
        self.assertEqual(apportion(2, (0, 4, 1, 3)), (0, 1, 1, 0))
        self.assertEqual(apportion(2, iter((0, 4, 1, 3))), (0, 1, 1, 0))
        self.assertEqual(apportion(I32_MAX, (1, 1)), (1 << 30, (1 << 30) - 1))
        for weights in (EMPTY, (-1, 1, 2, 3)):
            with self.assertRaises(ValueError):
                apportion(1, weights)
        for weights in product(range(4), repeat=4):
            total = sum(weights)
            if not total:
                continue
            for amount in range(total + 1):
                parts = apportion(amount, weights)
                self.assertEqual(sum(parts), amount)
                self.assertEqual(apportion(amount, [7 * x for x in weights]), parts)
                for x, w in zip(parts, weights):
                    self.assertTrue(0 <= x <= w)
                    self.assertLess(abs(total * x - amount * w), total)
        # Verify Hamilton largest-remainder apportionment invariants alongside stable-order apportion().
        self.assertEqual(apportion_hamilton(2, (0, 4, 1, 3)), (0, 1, 0, 1))
        self.assertEqual(apportion_hamilton(I32_MAX, (1, 1)), (1 << 30, (1 << 30) - 1))
        # Equal remainders rotate. A loss splits four lanes, growth splits two.
        self.assertEqual([apportion_hamilton(1, (1, 1), s) for s in range(4)], [(1, 0), (0, 1)] * 2)
        self.assertEqual([refine((9, 0, 9, 0), 17, s) for s in range(4)],
                         [(8, 0, 9, 0), (9, 0, 8, 0), (9, 0, 8, 0), (8, 0, 9, 0)])
        self.assertEqual([refine((9, 0, 9, 0), 19, s) for s in range(2)], [(9, 1, 9, 0), (9, 0, 9, 1)])
        for weights in product(range(4), repeat=4):
            total = sum(weights)
            if not total:
                continue
            for amount in range(total + 1):
                parts = apportion_hamilton(amount, weights)
                self.assertEqual(sum(parts), amount)
                self.assertEqual(apportion_hamilton(amount, [7 * x for x in weights]), parts)
                for x, w in zip(parts, weights):
                    self.assertTrue(0 <= x <= w)
                    self.assertLess(abs(total * x - amount * w), total)

    def test_births_deaths_zero_capacity_and_extinction(self):
        self.assertEqual(step(8 * Q, Q, 0), 0)
        for cap in (1, 2):
            with self.assertRaises(ValueError):
                step(1, Q, cap)
        self.assertEqual(step(1, Q, 3), 1)
        self.assertEqual(mul(1, -1), -1)
        for lane in product(range(4), repeat=4):
            for survivors in range(sum(lane) + 1):
                after = refine(lane, survivors)
                self.assertEqual(sum(after), survivors)
                self.assertTrue(all(0 <= y <= x for x, y in zip(lane, after)))
            if lane[OA] + lane[FA]:
                after = refine(lane, sum(lane) + 5)
                self.assertEqual(sum(after), sum(lane) + 5)
                self.assertEqual(after[::2], lane[::2])
                for adult, young in ((OA, OY), (FA, FY)):
                    if not lane[adult]:
                        self.assertEqual(after[young], lane[young])
            else:
                self.assertEqual(refine(lane, 1 + sum(lane)), lane)

    def test_last_slot_save_demotion_and_invalid_partitions(self):
        lanes = ((Q, 2, 3, 1), (1, 0, 0, 0), (0, 1, Q, 0), EMPTY)
        rare = Habitat(255, lanes, due=2**53 + 7)
        regions = [Habitat(k) for k in range(9)] + [rare]
        self.assertEqual(DETAIL.size, 64)
        self.assertEqual(admit(regions)[255], rare)
        for rows, backing in (([rare], 1311), (regions + [Habitat(9)], 2624), ([rare, rare], 1312)):
            with self.assertRaises(ValueError):
                admit(rows, backing)
        totals, packet = rare.save()
        self.assertEqual(DETAIL.unpack(packet)[:3], (2, 1, 3))
        self.assertEqual(restore(255, totals, memoryview(packet).cast("I")), rare)
        for invalid in (None, list(packet), memoryview(packet * 2)[::2]):
            with self.assertRaises(ValueError):
                restore(255, totals, invalid)
        with self.assertRaises(ValueError):
            restore(255, totals, packet, clock=(False, rare.due))
        for length in range(len(packet)):
            with self.assertRaises(ValueError):
                restore(255, totals, packet[:length])
        for invalid in (replace(rare, cover=3), replace(rare, realm=65535),
                        replace(rare, lanes=((Q, -1, 0, 0), *lanes[1:])),
                        replace(rare, lanes=((1, 0, CAP, 0), *lanes[1:]))):
            with self.assertRaises(ValueError):
                admit([invalid])
        for key, sums, raw in ((0, totals, packet), (255, (5, *totals[1:]), packet),
                               (255, totals, packet + bytes(1))):
            with self.assertRaises(ValueError):
                restore(key, sums, raw)

    def test_full_harvest_in_owner_order_after_maturation(self):
        h = Habitat(0, ((Q, 0, Q, Q), EMPTY, EMPTY, EMPTY))
        commands = ((2, 0, FA, Q), (1, 0, FA, Q + 1))
        for permutation in permutations(commands):
            out, receipts, _ = sweep(h, True, permutation)
            self.assertEqual(receipts, ((1, Q + 1), (2, 0)))
            self.assertEqual(out.lanes[0], (Q, 0, Q - 1, 0))
            out, receipts, _ = sweep(h, False, permutation)
            self.assertEqual(receipts, ((1, 0), (2, Q)))
            self.assertEqual(out.lanes[0], (Q, 0, 0, Q))
        for bad in ((*commands, (3, 0, FA, 1)), (commands[0],) * 2, ((1, 0, FY, 1),)):
            with self.assertRaises(ValueError):
                sweep(h, True, bad)

    def test_cover_threshold_disturbance_and_calendar_overflow(self):
        h = Habitat(255, ((Q, 0, 3 * Q, 0), EMPTY, EMPTY, EMPTY))
        self.assertEqual(sweep(h, False)[0].cover, 2)
        self.assertEqual(sweep(h, False, ((1, 0, OA, 1),))[0].cover, 0)
        for cover, disturbed, after in ((2, True, 0), (2, False, 2), (0, False, 1)):
            self.assertEqual(sweep(replace(h, cover=cover), False, disturbed=disturbed)[0].cover, after)
        for bad in (replace(h, season=2**32 - 1), replace(h, due=2**64 - 100)):
            with self.assertRaises(ValueError):
                sweep(bad, True)

    def test_migration_ties_refused_routes_and_stocking_last(self):
        # Space for 3 units in the destination territory, only 2 in its lane.
        dst = Habitat(128, ((0, Q, 5 * Q, 0), EMPTY, EMPTY, EMPTY), cover=2)
        regions = admit([Habitat(0), dst, Habitat(255)])
        territory = (0, 5 * Q, CAP)
        for valid in (True, False):
            for rows in permutations(((1, 255, 128, valid), (2, 0, 128, True))):
                out, moved, paid = migrate(regions, rows, {128: Q}, territory)
                self.assertEqual(moved, {1: 2 * Q, 2: 0} if valid else {1: 0, 2: 2 * Q})
                self.assertEqual(paid, {128: 0})
                self.assertEqual(out[128].lanes[0], (0, Q, 7 * Q, 0))
                for i in range(4):
                    self.assertEqual(sum(h.lanes[0][i] for h in regions.values()),
                                     sum(h.lanes[0][i] for h in out.values()))
        out, moved, paid = migrate(regions, (), {128: 5 * Q}, (0, 5 * Q, 6 * Q))
        self.assertEqual((moved, paid, out[128].lanes[0][FA]), ({}, {128: Q}, 6 * Q))
        for invalid in (((1, 0, 128, True), (2, 0, 255, True)), ((1, 128, 1, True),)):
            with self.assertRaises(ValueError):
                migrate(regions, invalid, {}, territory)

    def test_extinct_stays_extinct_until_accepted_arrival(self):
        h, _, _ = sweep(Habitat(0), True, ((1, 0, FA, CAP),))
        for _ in range(8):
            h = sweep(restore(0, *h.save()), True)[0]
            self.assertEqual(h.lanes[0], EMPTY)
        regions = admit([h, Habitat(255)])
        for valid in (False, True):
            out, _, _ = migrate(regions, [(1, 255, 0, valid)], {}, (CAP, CAP - 1, CAP))
            self.assertEqual(out[0].lanes[0][FA], int(valid))

    def test_frozen_route_limits_and_whole_animal_release(self):
        dst = Habitat(128, (EMPTY,) * 4, cover=2)
        opening = Habitat(0)
        source = sweep(opening, None, ((1, 0, FA, 5 * Q),))[0]
        regions = admit([source, dst])
        route = ((7, 0, 128, True),)
        limits = (0, Q, 3 * Q)
        out, moved, paid = migrate(regions, route, {128: 2 * Q}, limits,
                                   frozen={7: opening.lanes[0][FA]}, releases={128})
        self.assertEqual((moved, paid), ({7: 2 * Q}, {128: 0}))
        self.assertEqual((out[0].lanes[0][FA], out[128].lanes[0][FA]), (Q, 2 * Q))
        out, _, paid = migrate(out, (), {128: Q}, limits, releases={128})
        self.assertEqual((out[128].lanes[0][FA], paid), (3 * Q, {128: Q}))
        with self.assertRaises(ValueError):
            migrate(regions, route, {}, limits, species={0: "bellreed", 128: "cedar"})
        with self.assertRaises(ValueError):
            migrate(regions, (*route, (7, 128, 0, True)), {}, limits)

    def test_release_is_indivisible_even_when_orders_arrive_in_reverse(self):
        regions = admit([Habitat(k, ZERO) for k in (0, 1)])
        stock = {0: 2, 1: 2}
        out, _, paid = migrate(regions, (), stock, (0, 1, 2), releases=iter((1, 0)))
        self.assertEqual((out, paid), (regions, {0: 0, 1: 0}))
        for releases in ((0, 0), (True,), (2,)):
            with self.assertRaises(ValueError):
                migrate(regions, (), stock, (0, 1, 2), releases=releases)

    def test_reject_mixed_tiers_unbound_species_and_changed_endpoints(self):
        source, target, other = Habitat(0), Habitat(1, ZERO), Habitat(2, ZERO)
        rows = admit([source, target, other])
        request = ((9, 0, 1, Q),)
        verdict = ((9, 0, 1, True),)
        limits = (0, 4 * Q, CAP)
        for key, wrong in ((0, source.save()[0]), (1, target.save()[0]),
                           (1, other), (1, replace(target, realm=8))):
            mixed = {**rows, key: wrong}
            with self.assertRaises(ValueError):
                pin_routes(mixed, request, True)
            with self.assertRaises(ValueError):
                migrate(mixed, verdict, {}, limits)
        for species in ({}, {0: "reed"}, {0: None, 1: None}, {0: "reed", 1: "oak"},
                        {0: 1, 1: True}, {0: 1, 1: 1.0}):
            with self.assertRaises(ValueError):
                pin_routes(rows, request, True, species=species)
        pins = pin_routes(rows, request, True)
        for changed in ((9, 0, 2, True), (9, 2, 1, True), (10, 0, 1, True)):
            with self.assertRaises(ValueError):
                migrate(rows, (changed,), {}, limits, frozen=pins)
        # A harvest reduced the source below its pin. A negative territory
        # would allow two raw units to leave a cohort containing only one.
        rows[0] = Habitat(0, ((0, 0, 1, 0), EMPTY, EMPTY, EMPTY), cover=0)
        for bad in (-1, 0.0, False, I32_MAX + 1):
            with self.assertRaises(ValueError):
                migrate(rows, verdict, {}, (bad, 4 * Q, CAP), frozen=pins)

    def test_species_is_bound_across_publication_and_resume(self):
        rows = admit([Habitat(128), Habitat(129, ZERO)])
        proposal, verdict = ((9, 128, 129, Q),), ((9, 128, 129, True),)
        bounds = (0, 4 * Q, CAP)
        reed = {128: "reed", 129: "reed"}
        pins = pin_routes(rows, proposal, True, species=reed)
        data = checkpoint(rows, {}, (), {}, {}, {}, proposals=pins)
        saved = resume(data, rows, 0, routes=proposal, species=reed)[-1]
        self.assertEqual(saved, pins)
        self.assertEqual(migrate(rows, verdict, {}, bounds, species=reed, frozen=iter(saved))[1], {9: Q})
        for changed in (None, {128: "oak", 129: "oak"}):
            with self.assertRaises(ValueError):
                resume(data, rows, 0, routes=proposal, species=changed)
            with self.assertRaises(ValueError):
                migrate(rows, verdict, {}, bounds, species=changed, frozen=saved)
        with self.assertRaises(ValueError):
            migrate(rows, verdict, {}, bounds, species=reed, frozen={9: Q})

    def test_pins_cannot_move_to_another_realm_or_exceed_opening_capacity(self):
        rows = admit([Habitat(128), Habitat(129, ZERO, cover=2)])
        request = (9, 128, 129, I32_MAX)
        verdict = ((9, 128, 129, True),)
        bounds = (0, Q, CAP)
        pins = pin_routes(rows, [request], True)
        self.assertEqual(pins, ((9, 128, 129, CAP),))
        swapped = {k: replace(h, realm=h.realm + 1) for k, h in rows.items()}
        with self.assertRaises(ValueError):
            migrate(swapped, verdict, {}, bounds, frozen=pins)
        with self.assertRaises(ValueError):
            pin_routes(rows, [dict.fromkeys(request)], True)
        for malformed in ([request], {9: CAP + 1}, [dict.fromkeys(pins[0])], [None]):
            with self.assertRaises(ValueError):
                migrate(rows, verdict, {}, bounds, frozen=malformed)
        self.assertEqual(migrate(rows, verdict, {}, bounds, frozen=pins)[1], {9: CAP - Q})

    def test_full_page_census_reconciles_each_lane_after_restore_and_veto(self):
        keys = (0, 127, *range(128, 136))
        opening = {}
        for k in keys:
            upstream = k < 128
            p, m = (7 * Q, 2 * Q) if upstream else (3 * Q, 4 * Q)
            lanes = ((0, 0, p, 0), (0, 0, m, 0), (1, k, 1, 0), (0, 0, 0, 1))
            opening[k] = Habitat(k, lanes, cover=0 if upstream else 1)
        harvest = ((1, 0, FA, Q),)
        routes = ((2, 0, 128, 2 * Q), (1, 127, 128, 2 * Q))
        pins = pin_routes(opening, routes, True)
        private, effects = {}, {}
        for k in keys[:2]:
            private[k], receipts, cap = sweep(opening[k], True, harvest)
            effects[k] = receipts, cap
        stock = {128: Q, 129: Q}
        image = checkpoint(opening, private, harvest, effects, stock, {}, proposals=pins)
        for blocked in (False, True):
            first, ready, claims, results, orders, _, saved = resume(image, keys, 0, routes=routes)
            for k in reversed(keys[2:]):
                ready[k], receipts, cap = sweep(first[k], True, claims)
                results[k] = receipts, cap
            verdicts = [(edge, src, dst, not blocked) for edge, src, dst, _ in routes]
            # Two sources of six compete for the final spot at the bank of two.
            out, moved, paid = migrate(ready, verdicts, orders, (3 * Q, 4 * Q, CAP), frozen=saved)
            self.assertEqual(moved, {1: 0 if blocked else Q, 2: 0})
            self.assertEqual(paid, {128: Q if blocked else 0, 129: Q})
            for k in keys:
                self.assertEqual(results[k][0], ((1, Q),))
                migration = sum(moved[e] * ((dst == k) - (src == k))
                                for e, src, dst, _ in routes)
                growth = (0, 3 * Q // 2 if k < 128 else -2 * Q, 0, 0)
                for i, lane in enumerate(first[k].lanes):
                    closing = sum(lane) + growth[i]
                    if i == 0:
                        closing += migration + paid.get(k, 0) - Q
                    self.assertEqual(sum(out[k].lanes[i]), closing)
                self.assertEqual(restore(k, *out[k].save()), out[k])

    def test_sign_safe_drought_q48_reciprocal_and_44b_lc5_cohort(self):
        # Canonical 44 B Lc5Cohort44 layout & 912 B page (32 + 10 * 2 * 44).
        self.assertEqual(DETAIL_V2_SIZE, 44)
        self.assertEqual(DETAIL_V2_PAGE_BYTES, 912)
        h = Habitat(5, ((Q, Q // 2, 2 * Q, Q // 4), (0, 0, Q, 0), EMPTY, EMPTY), cover=2, season=42)
        totals, packed = pack_detail_v2(h)
        self.assertEqual(len(packed), 44)
        self.assertEqual(unpack_detail_v2(5, totals, packed, due=h.due, season=h.season), h)
        # Negative-rate drought monotonicity: herbivores (r = -Q/4) and apex (r = -Q/16)
        # MUST monotonically decline when drought drops K below x (zero sign inversion!).
        for r in (-Q // 4, -Q // 16):
            for k_drought in (Q, 2 * Q, 4 * Q):
                x = 4 * Q  # 1x..4x over drought carrying capacity
                nxt = step_sign_safe(x, r, k_drought)
                self.assertLess(nxt, x)
                self.assertGreaterEqual(nxt, 0)
        # Severe drought causes strictly steeper decline than mild crowding.
        self.assertLess(step_sign_safe(4 * Q, -Q // 4, Q), step_sign_safe(4 * Q, -Q // 4, 4 * Q))
        # Neutral equilibrium (rate == 0, inter == 0, 0 <= x <= K) must NOT decay to extinction!
        for x_eq in (0, Q, 2 * Q, 4 * Q):
            self.assertEqual(step_sign_safe(x_eq, 0, 4 * Q), x_eq)
        # Over-capacity with rate == 0 smoothly relaxes back within K.
        over = step_sign_safe(8 * Q, 0, 4 * Q)
        self.assertLess(over, 8 * Q)
        self.assertLessEqual(over, 4 * Q)
        # Q48 reciprocal accuracy even at large K = 10,000 * Q (where Q32 had 32.86% error!).
        for k_big in (1000 * Q, 10000 * Q, 20000 * Q):
            inv48 = Q48 // k_big
            occ_at_k = (k_big * inv48) >> 32
            err_pct = abs(occ_at_k - Q) / Q * 100.0
            self.assertLess(err_pct, 0.002)
            # Positive logistic growth near K stays bounded by K without overshoot.
            self.assertLessEqual(step_sign_safe(k_big, Q // 4, k_big), k_big)


if __name__ == "__main__":
    unittest.main()
