"""WS2 planning model for a fixed directed graph, destination 0 and up to eight closures.

Only the topology owner can supply the complete immutable superset, effective
closed roads (including denied roads), compatible clock and all policy pins.
The compiler and restore run off-step.  A probe is a fresh private query on a
single Opening.  It cannot carry over a quote, a graph revision or permission
to move.  None at the API boundary means use the reserved owner solve.
"""
from bisect import bisect_right
from collections import Counter
from dataclasses import InitVar, dataclass, field
from hashlib import sha256
from heapq import heappop, heappush
from struct import Struct
from types import MappingProxyType
from typing import NamedTuple, Optional

from .fixtures import integer, routes as market


MAX_ROM = 65_536
MAX_SOURCES = 256
MAX_BITS = 8
# Offline denial limits. Also bound the number of heap insertions by reads+1.
MAX_LABELS = 65_536
MAX_READS = 262_144
MAX_FRONTIER = 65_536
U64 = (1 << 64) - 1
EMPTY = 0xffff
TERMINAL = 0x8000
PREFIX = 0x4000
HEADER = Struct("<4s6H8H32s6Q")
LEAF = Struct("<QHHHH")
ROOT = Struct("<HH")
NODE = Struct("<HHH")
HEAD = Struct("<IHH")
WORD = Struct("<H")
ARC = Struct("<HIH")


class Capacity(ValueError):
    """Decline a family at cook. No partial graph or truncation is legal."""


@dataclass(frozen=True)
class Policy:
    """Owner identities for one static travel model. Never inferred from the pack.

    epoch pins the lineage. grants pins permission rules, endpoints pins the
    endpoint generations. All dynamic gates must already be in Opening.closed.
    Travel depending on departure time or on individual sellers is out of scope.
    """
    world: int
    epoch: int
    grants: int
    endpoints: int
    profile: int
    clock: int

    def values(self):
        return self.world, self.epoch, self.grants, self.endpoints, self.profile, self.clock

    def __post_init__(self):
        for value in self.values():
            integer("route policy", value, 1, U64)


class Work(NamedTuple):
    labels: int
    reads: int
    frontier: int
    inequalities: int
    heads: int
    nodes: int
    leaves: int
    words: int
    probes: int
    depth: int


class Route(NamedTuple):
    source: int
    key: Optional[tuple]  # None here is *proven* unreachable on the given cut.
    path: tuple
    decisions: int
    guards: int


class Ranking(NamedTuple):
    rows: tuple
    decisions: int
    witness_reads: int
    sources: int
    guards: int  # additional arc checks for an independently materialized graph


def _graph(roads):
    """Reject Python numeric aliases, mutable rows and ambiguous road IDs."""
    if type(roads) is not tuple or not 1 <= len(roads) <= 4096:
        raise ValueError("route graph")
    edges = {}
    for u, row in enumerate(roads):
        if type(row) is not tuple or len(row) + len(edges) > 16_384:
            raise ValueError("route row")
        for arc in row:
            if type(arc) is not tuple or len(arc) != 3:
                raise ValueError("route arc")
            v, weight, edge = arc
            integer("route target", v, 0, len(roads) - 1)
            integer("route weight", weight, 0, (1 << 32) - 1)
            integer("route edge", edge, 0, 16_383)
            if edge in edges:
                raise ValueError("duplicate route edge")
            edges[edge] = u, v, weight
    return edges


def _graph_id(roads):
    h = sha256(WORD.pack(len(roads)))
    for row in roads:
        h.update(WORD.pack(len(row)))
        for arc in row:
            h.update(ARC.pack(*arc))
    return h.digest()


def _ids(name, values, minimum, maximum, domain):
    if (type(values) is not tuple or not minimum <= len(values) <= maximum
            or any(type(i) is not int or i not in domain for i in values)
            or len(values) != len(set(values))):
        raise ValueError(name)
    return tuple(sorted(values))


class _Label(NamedTuple):
    source: int
    key: tuple
    cover: int
    suffix: int


def _solve(size, edges, full, opened):
    """One reverse Dijkstra shared across closure assignments.

    Bit m of a cover denotes a whole assignment m. Restricting every heap
    item to one bit gives the ordinary reverse search for that graph. Even a
    zero-cost arc adds a hop, so each winning suffix has already settled.
    """
    incoming = [[] for _ in range(size)]
    for edge, (u, v, weight) in edges.items():
        incoming[v].append((u, weight, edge, opened.get(edge, full)))
    seen = [0] * size
    labels = []
    rows = [[] for _ in range(size)]
    heap = [(0, 0, 0, 0, full, -1)]
    peak, reads = 1, 0
    while heap:
        cost, hops, first, v, cover, suffix = heappop(heap)
        cover &= ~seen[v]
        if not cover:
            continue
        if len(labels) == MAX_LABELS or reads + len(incoming[v]) > MAX_READS:
            raise Capacity("route cook work")
        seen[v] |= cover
        index = len(labels)
        rows[v].append(index)
        labels.append(_Label(v, (cost, hops, first), cover, suffix))
        reads += len(incoming[v])
        for u, weight, edge, allowed in incoming[v]:
            live = cover & allowed & ~seen[u]
            if live:
                if len(heap) == MAX_FRONTIER:
                    raise Capacity("route frontier")
                heappush(heap, (cost + weight, hops + 1, edge, u, live, index))
        peak = max(peak, len(heap))
    return labels, rows, reads, peak


def _prove(labels, rows, edges, full, opened):
    """Check path attainability and Bellman inequalities without another heap.

    For each allowed edge u->v and every covered suffix at v, the prefix of
    labels at u no worse than that proposal must cover *all* those assignments.
    Starting at the empty path this also proves every unreachable answer.
    """
    if rows[0] != [0] or labels[0] != _Label(0, (0, 0, 0), full, -1):
        raise ValueError("quay label")
    prefixes = []
    for u, row in enumerate(rows):
        keys, masks = [], [0]
        for i in row:
            if not 0 <= i < len(labels):
                raise ValueError("route label index")
            source, key, cover, suffix = labels[i]
            if (source != u or not cover or cover & (~full | masks[-1])
                    or (keys and keys[-1] > key)):
                raise ValueError("route partition")
            keys.append(key)
            masks.append(masks[-1] | cover)
            if not u:
                continue
            cost, hops, edge = key
            a, b, w = edges[edge]
            if not 0 <= suffix < i:
                raise ValueError("route suffix")
            tail = labels[suffix]
            if (a != u or b != tail.source or cost != w + tail.key[0]
                    or hops != 1 + tail.key[1] or cover & ~tail.cover
                    or cover & ~opened.get(edge, full)):
                raise ValueError("route witness")
        prefixes.append((keys, masks))
    checks = 0
    for e, (u, v, weight) in edges.items():
        keys, masks = prefixes[u]
        allowed = opened.get(e, full)
        for i in rows[v]:
            checks += 1
            tail = labels[i]
            candidate = (tail.key[0] + weight, tail.key[1] + 1, e)
            if allowed & tail.cover & ~masks[bisect_right(keys, candidate)]:
                raise ValueError("better route")
    # Disjoint nonempty covers and exact source checks exclude a repeated
    # index. Account for every record, including all referenced suffixes.
    if sum(map(len, rows)) != len(labels):
        raise ValueError("unverified route label")
    return checks


def _diagram(roads, labels, rows, origins, full, opened, limit):
    """Branch on an unresolved road of the all-unknown-open winner only.

    Closing roads can never improve that key. If the witness survives, it
    still attains the bound. Empty and impossible are different terminals.
    """
    nodes, leaves, roots, plain = {}, {}, {}, {}
    heads, paths = [], []
    flags = {e: 1 << i for i, e in enumerate(opened)}
    used = HEADER.size + ROOT.size * len(origins)

    def charge(amount):
        nonlocal used
        used += amount
        if used > limit:
            raise Capacity("route ROM")

    def terminal(i):
        if i == -1:
            return EMPTY, None, ()
        label = labels[i]
        path = []
        while i:
            path.append(labels[i].key[2])
            i = labels[i].suffix
        return label.source, label.key, tuple(path)

    def build(cases, cover):
        # The smallest assignment leaves every as-yet untested road open.
        winner, support = cases[(cover & -cover).bit_length() - 1]
        if not cover & ~support:
            return winner
        for e in paths[winner ^ TERMINAL]:
            if e in opened and cover & ~opened[e]:
                on = build(cases, cover & opened[e])
                off = build(cases, cover & ~opened[e])
                if on == off:
                    return on
                node = (flags[e], on, off)
                if node not in nodes:
                    charge(NODE.size)
                    nodes[node] = len(nodes)
                return nodes[node]
        raise ValueError("unexplained route change")

    def direct(u):
        if u in plain:
            return plain[u]
        cases = [None] * full.bit_length()
        missing = full
        for i in [*rows[u], -1]:
            support = labels[i].cover if i >= 0 else missing
            if not support:
                continue
            leaf = terminal(i)
            if leaf not in leaves:
                charge(LEAF.size + WORD.size * len(leaf[2]))
                leaves[leaf] = TERMINAL | len(leaves)
                paths.append(leaf[2])
            ref = leaves[leaf]
            missing &= ~support
            bits = support
            while bits:
                bit = bits & -bits
                cases[bit.bit_length() - 1] = ref, support
                bits ^= bit
        plain[u] = build(cases, full)
        return plain[u]

    # At a source with a sole immutable exit, every reachable path starts
    # with that arc. Pay 8 B for its cost/first edge and share one decision
    # graph among converging sources. One level only, even in long chains.
    exits = {u: roads[u][0] for u in origins if u and rows[u] and len(roads[u]) == 1
             and roads[u][0][2] not in opened}
    counts = Counter(v for v, _, _ in exits.values())
    for u in origins:
        if u in exits and counts[exits[u][0]] >= 2:
            v, w, e = exits[u]
            charge(HEAD.size)
            roots[u] = PREFIX | len(heads)
            heads.append((w, e, direct(v)))
        else:
            roots[u] = direct(u)
    return roots, heads, tuple(nodes), tuple(leaves)


def _pack(roads, policy, bits, roots, heads, nodes, leaves, limit):
    count = sum(len(path) for _, _, path in leaves)
    gates = bits + (EMPTY,) * (MAX_BITS - len(bits))
    out = bytearray(HEADER.pack(b"QRY1", len(bits), len(roots), len(nodes), len(leaves),
                                count, len(heads), *gates, _graph_id(roads), *policy.values()))
    offset = 0
    for u, key, path in leaves:
        out.extend(LEAF.pack(*(key or (U64, 0, EMPTY)), offset, u))
        offset += len(path)
    for u, ref in roots.items():
        out.extend(ROOT.pack(u, ref))
    for head in heads:
        out.extend(HEAD.pack(*head))
    for node in nodes:
        out.extend(NODE.pack(*node))
    for _, _, path in leaves:
        for edge in path:
            out.extend(WORD.pack(edge))
    out.extend(bytes(-len(out) % 64))
    if len(out) > limit:
        raise Capacity("aligned route ROM")
    return bytes(out)


def _decode(wire):
    """Internal. Only read fresh cook output or a byte-identical restore."""
    _, _, nr, nn, nl, nw, nh, *_ = HEADER.unpack_from(wire)
    cursor = HEADER.size

    def section(codec, count):
        nonlocal cursor
        start = cursor
        cursor += codec.size * count
        return tuple(codec.iter_unpack(wire[start:cursor]))

    records = section(LEAF, nl)
    roots = MappingProxyType(dict(section(ROOT, nr)))
    heads = section(HEAD, nh)
    nodes = section(NODE, nn)
    words = tuple(e for e, in section(WORD, nw))
    leaves = []
    for cost, hops, first, offset, source in records:
        key = None if cost == U64 else (cost, hops, first)
        leaves.append((source, key, words[offset:offset+hops]))
    return roots, heads, nodes, tuple(leaves)


def _resolve(decoded, source, mask):
    roots, heads, nodes, _ = decoded
    ref = roots[source]
    head = None
    if PREFIX <= ref < TERMINAL:
        head = heads[ref ^ PREFIX]
        ref = head[2]
    depth = 0
    while ref < PREFIX:
        gate, on, off = nodes[ref]
        ref = off if gate & mask else on
        depth += 1
    return head, ref ^ TERMINAL, depth


def _path(decoded, source, head, index):
    leaf = decoded[3][index]
    if head is not None and leaf[1] is not None:
        weight, edge, _ = head
        _, (cost, hops, _), path = leaf
        return source, (weight + cost, hops + 1, edge), (edge,) + path
    return leaf


def _verify(decoded, labels, rows, gates):
    """Exhaustively check all decoded source paths, including every suffix."""
    depth = 0
    for u in decoded[0]:
        expected = [-1] * (1 << gates)
        for i in rows[u]:
            bits = labels[i].cover
            while bits:
                bit = bits & -bits
                expected[bit.bit_length() - 1] = i
                bits ^= bit
        # A source has one fixed prefix. Check every decoded decision, but
        # walk a long immutable path only once per distinct terminal here.
        verified = {}
        for mask, i in enumerate(expected):
            head, index, n = _resolve(decoded, u, mask)
            depth = max(depth, n)
            if index in verified:
                if verified[index] != i:
                    raise ValueError("aliased route")
                continue
            verified[index] = i
            source, key, path = _path(decoded, u, head, index)
            if i == -1:
                if (source, key, path) != (EMPTY, None, ()):
                    raise ValueError("unreachable route")
                continue
            if source != u or key != labels[i].key or len(path) != key[1]:
                raise ValueError("decoded route")
            for e in path:
                if not i or e != labels[i].key[2]:
                    raise ValueError("decoded edge")
                i = labels[i].suffix
            if i:
                raise ValueError("incomplete route")
    if depth > gates:
        raise ValueError("route depth")
    return depth


@dataclass(frozen=True)
class Family:
    roads: tuple = field(repr=False)
    origins: tuple
    bits: tuple
    policy: Policy
    limit: InitVar[int] = MAX_ROM
    restored: InitVar[Optional[bytes]] = None
    wire: bytes = field(init=False, repr=False)
    work: Work = field(init=False)
    _decoded: tuple = field(init=False, repr=False, compare=False)

    def __post_init__(self, limit, restored):
        integer("route ROM limit", limit, 0, MAX_ROM)
        if type(self.policy) is not Policy:
            raise ValueError("route policy")
        if restored is not None and (type(restored) is not bytes or len(restored) > limit):
            raise ValueError("route wire")
        edges = _graph(self.roads)
        origins = _ids("route origins", self.origins, 1, MAX_SOURCES, range(len(self.roads)))
        gates = _ids("route gates", self.bits, 0, MAX_BITS, edges)
        full = (1 << (1 << len(gates))) - 1
        opened = {e: full // (1 + (1 << (1 << j))) for j, e in enumerate(gates)}
        labels, rows, reads, peak = _solve(len(self.roads), edges, full, opened)
        checks = _prove(labels, rows, edges, full, opened)
        roots, heads, nodes, leaves = _diagram(self.roads, labels, rows, origins, full,
                                              opened, limit)
        wire = _pack(self.roads, self.policy, gates, roots, heads, nodes, leaves, limit)
        if restored is not None:
            if restored != wire:
                raise ValueError("route wire mismatch")
            wire = restored
        decoded = _decode(wire)
        depth = _verify(decoded, labels, rows, len(gates))
        work = Work(len(labels), reads, peak, checks, len(heads), len(nodes), len(leaves),
                    sum(len(r[2]) for r in leaves), len(origins) << len(gates), depth)
        object.__setattr__(self, "origins", origins)
        object.__setattr__(self, "bits", gates)
        object.__setattr__(self, "wire", wire)
        object.__setattr__(self, "_decoded", decoded)
        object.__setattr__(self, "work", work)


def compile_routes(roads, origins, bits, policy, *, rom_limit=MAX_ROM):
    return Family(roads, origins, bits, policy, rom_limit)


def restore(wire, roads, origins, bits, policy, *, rom_limit=MAX_ROM):
    """Re-prove against independent owner inputs off-step, including losing roads."""
    if type(wire) is not bytes:
        raise ValueError("route wire")
    return Family(roads, origins, bits, policy, rom_limit, wire)


def _bind(family, cut, policy):
    if (type(family) is not Family or type(cut) is not market.Opening
            or type(policy) is not Policy or type(cut.closed) is not frozenset):
        raise ValueError("route cut")
    if policy != family.policy:
        return None
    guards = 0
    if cut.roads is not family.roads:
        if cut.roads != family.roads:
            return None
        guards = len(_graph(cut.roads))
    mask = 0
    for e in cut.closed:
        integer("closed edge", e, 0, EMPTY - 1)
        if e not in family.bits:
            return None
        mask |= 1 << family.bits.index(e)
    return mask, guards


def lookup(family, cut, policy, source):
    binding = _bind(family, cut, policy)
    if binding is None:
        return None
    mask, guards = binding
    integer("route source", source, 0, len(cut.roads) - 1)
    if source not in family._decoded[0]:
        return None
    head, index, n = _resolve(family._decoded, source, mask)
    _, key, path = _path(family._decoded, source, head, index)
    if any(e in cut.closed for e in path):
        raise ValueError("closed witness")
    return Route(source, key, path, n, guards)


def rank(family, cut, policy):
    """Reconsider the entire supplied population. No ranking is memoized."""
    binding = _bind(family, cut, policy)
    if binding is None:
        return None
    mask, guards = binding
    roots = family._decoded[0]
    integer("route clock", cut.now, 0, U64)
    integer("route dusk", cut.dusk, 0, U64)
    if type(cut.sellers) is not tuple:
        raise ValueError("route population")
    if len(cut.sellers) > MAX_SOURCES:
        return None
    owners, best = set(), []
    depth = reads = 0
    for s in cut.sellers:
        if type(s) is not market.Seller:
            raise ValueError("route seller")
        integer("route owner", s.owner, 1, U64)
        integer("route source", s.node, 0, len(cut.roads) - 1)
        integer("route release", s.free_at, 0, U64)
        integer("route stock", s.stock, 0, U64)
        if s.owner in owners:
            raise ValueError("duplicate seller")
        owners.add(s.owner)
        if s.node not in roots:
            return None
        if not s.stock or s.free_at > cut.now:
            continue
        head, index, n = _resolve(family._decoded, s.node, mask)
        _, key, path = _path(family._decoded, s.node, head, index)
        depth += n
        reads += len(path)
        if any(e in cut.closed for e in path):
            raise ValueError("closed witness")
        if key is not None and key[0] < cut.dusk - cut.now:
            best.append((*key, s.owner))
            best.sort()
            del best[4:]
    return Ranking(tuple(best), depth, reads, len(cut.sellers), guards)
