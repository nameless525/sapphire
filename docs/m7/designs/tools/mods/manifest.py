"""D20 decoded Kind 73 section and D32 exact selection, using small design vectors.

D20 framing, trust receipts and kind readers are preconditions. INSPECTED models
independent typed validation, including the effective code and target class.
See README.md for the wire contract and the limits of this fixture.
"""
from dataclasses import dataclass
from functools import lru_cache
from heapq import heapify, heappop, heappush
from pathlib import Path
import re
from struct import Struct, pack
from typing import NamedTuple

if __package__ and "." in __package__:
    from ..test_m7_handoff import short_root
else:
    import sys

    _tools_dir = str(Path(__file__).resolve().parents[1])
    if _tools_dir not in sys.path:
        sys.path.append(_tools_dir)
    from test_m7_handoff import short_root


ASTC, BC7 = 1, 2
REQUIRES, BEFORE, AFTER, CONFLICT = range(4)
ASSET, GUEST = 0, 1
HEADER = Struct("<3HiQHHH")
HANDLE = Struct("<16sBBII32s")
STYLE = Struct("<16s16sBI")
LEAF = Struct("<I32s")
PIN = Struct("<3H32si")
DOMAIN = b"Sapphire/ModGameplay/1"
ID = re.compile(rb"[a-z][a-z0-9_]*:[a-z][a-z0-9_]*")
MIB = 1 << 20
# A guest handle carries the WorldHostAbi major version. The module declares the minor version.
CURRENT_ABI_MAJOR = int(re.search(r'^abi_version = "(\d+)\.', (
    Path(__file__).resolve().parents[1] / "luau_api_idl.toml").read_text(encoding="utf-8"), re.MULTILINE)[1])
COMPAT_ABI_MAJOR = 4


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def name_bytes(name):
    require(type(name) is str, "package ID")
    raw = name.encode("ascii")
    require(len(raw) <= 63 and ID.fullmatch(raw), "package ID")
    return bytes([len(raw)]) + raw


class Reader:
    def __init__(self, data):
        self.data, self.pos = data, 0

    def read(self, layout):
        require(layout.size <= len(self.data) - self.pos, "truncated")
        fields = layout.unpack_from(self.data, self.pos)
        self.pos += layout.size
        return fields

    def name(self):
        size, = self.read(Struct("<B"))
        require(0 < size <= 63 and size <= len(self.data) - self.pos, "ID length")
        raw = self.data[self.pos:self.pos + size]
        self.pos += size
        require(ID.fullmatch(raw), "package ID")
        return raw.decode("ascii")

    def end(self):
        require(self.pos == len(self.data), "trailing bytes")


def lock_bytes(lock):
    require(len(lock) <= 200, "lock IDs")
    out = bytearray(pack("<H", len(lock)))
    seen = set()
    for row in lock:
        require(type(row) is tuple and len(row) == 4, "lock row")
        name, version, root, priority = row
        require(type(name) is str and name not in seen, "lock IDs")
        seen.add(name)
        require(type(version) is tuple and len(version) == 3 and
                all(type(n) is int and 0 <= n < 65536 for n in version), "version")
        require(type(priority) is int and -(1 << 31) <= priority < 1 << 31, "priority")
        require(type(root) is bytes and len(root) == 32, "root width")
        out += name_bytes(name) + PIN.pack(*version, root, priority)
    return bytes(out)


def decode_lock(data):
    reader = Reader(data)
    count, = reader.read(Struct("<H"))
    require(count <= 200, "lock size")
    rows = []
    for _ in range(count):
        name = reader.name()
        *version, root, priority = reader.read(PIN)
        rows.append((name, tuple(version), root, priority))
    reader.end()
    require(len({row[0] for row in rows}) == count, "lock IDs")
    return tuple(rows)


class Payload(NamedTuple):
    asset: bytes
    role: int
    kind: int
    schema: int
    length: int
    digest: bytes


class Level(NamedTuple):
    parent: bytes
    level: int
    kind: int
    schema: int
    length: int
    digest: bytes


class Backing(NamedTuple):
    blobs: dict
    levels: dict  # Authenticated distribution rows by package and version.


def reference_limits(common, leaves, levels=()):
    # These short raw vectors have identical stored and decoded extents.
    require(1 <= len(common) + len(leaves) + len(levels) <= 4096, "physical reference count")
    lengths = [p.length for p in common] + [size for size, _ in leaves] + [p.length for p in levels]
    require(all(type(n) is int and 0 < n <= 128 * MIB for n in lengths)
            and sum(lengths) <= 1024 * MIB, "payload limit")


@dataclass(frozen=True)
class Manifest:
    name: str
    version: tuple
    priority: int
    edges: tuple
    common: tuple
    styles: tuple
    target: int
    leaves: tuple

    def prefix(self):
        out = bytearray(name_bytes(self.name))
        guests = sum(p.role == GUEST for p in self.common)
        out += HEADER.pack(*self.version, self.priority, guests,
                           len(self.edges), len(self.common), len(self.styles))
        for relation, name, low, high in self.edges:
            out += bytes([relation]) + name_bytes(name) + pack("<6H", *low, *high)
        for payload in self.common:
            out += HANDLE.pack(*payload)
        for style in self.styles:
            out += STYLE.pack(*style)
        return bytes(out)

    def encode(self):
        return self.prefix() + bytes([self.target]) + b"".join(LEAF.pack(*p) for p in self.leaves)

    def root(self):
        return short_root(DOMAIN + self.prefix())


def read(data, *, allow_abi4=False):
    """The sole manifest parser. Resolve backing separately, after exact selection.

    Set allow_abi4 only when the WorldHostAbi v4 compatibility bridge is enabled.
    """
    require(type(allow_abi4) is bool, "ABI bridge")
    accepted_abi = (CURRENT_ABI_MAJOR, COMPAT_ABI_MAJOR) if allow_abi4 else (CURRENT_ABI_MAJOR,)
    require(len(data) <= MIB, "manifest limit")
    reader = Reader(data)
    name = reader.name()
    *version, priority, mask, ne, nc, ns = reader.read(HEADER)
    require(ne <= 1024 and 1 <= nc + ns <= 4096, "manifest counts")
    edges = []
    for _ in range(ne):
        relation, = reader.read(Struct("<B"))
        other = reader.name()
        bounds = reader.read(Struct("<6H"))
        require(relation <= CONFLICT and name != other and bounds[:3] <= bounds[3:], "constraint")
        require(not edges or edges[-1][:2] < (relation, other), "edge order")
        edges.append((relation, other, bounds[:3], bounds[3:]))

    common = tuple(Payload(*reader.read(HANDLE)) for _ in range(nc))
    styles = tuple(reader.read(STYLE) for _ in range(ns))
    target, = reader.read(Struct("<B"))
    leaves = tuple(reader.read(LEAF) for _ in range(ns))
    reader.end()
    require((target in (ASTC, BC7)) if ns else target == 0, "target")
    require(mask in (0, 1) and mask == sum(p.role == GUEST for p in common), "guest mask")
    ids = [p.asset for p in common]
    require(ids == sorted(ids) and styles == tuple(sorted(styles)), "handle order")
    ids += [asset for _, asset, _, _ in styles]
    require(bytes(16) not in ids and len(set(ids)) == len(ids), "duplicate or zero asset")
    for p in common:
        if p.role == GUEST:
            require(p.schema in accepted_abi, f"guest schema {p.schema}, expected {accepted_abi}")
        require((p.role == GUEST and p.kind == 0)
                or (p.role, p.kind, p.schema) == (ASSET, 80, 1), "common type")
    for style, _, kind, schema in styles:
        require(style != bytes(16) and (kind, schema) == (2, 1), "visual type")
    reference_limits(common, leaves)
    return Manifest(name, tuple(version), priority, tuple(edges), common, styles, target, leaves)


# Opaque outputs of independent, synthetic kind readers. A signed label alone
# cannot turn an executable into loot or a BC7 texture into an ASTC texture.
INSPECTED = {
    b"loot": (ASSET, 80, 1, 0),
    b"alternate": (ASSET, 80, 1, 0),
    b"guest": (GUEST, 0, CURRENT_ABI_MAJOR, 0),
    b"guest4": (GUEST, 0, COMPAT_ABI_MAJOR, 0),
    b"astc": (ASSET, 2, 1, ASTC),
    b"ast2": (ASSET, 2, 1, ASTC),
    b"bc7": (ASSET, 2, 1, BC7),
}

# Typed tail verdicts: capped top, resident side, SapphireLevelsAbove.
TAILS = {b"astc": (528, 132, 2), b"ast2": (528, 132, 2), b"bc7": (1024, 128, 3)}


def mip_vector(parent, level, tail):
    """Short stand-in for the trusted cook's exact level, including generation."""
    top, resident, above = TAILS[tail]
    require(top == resident << above and 0 <= level < above, "tail split")
    side = top >> level
    target = INSPECTED[tail][-1]
    block = 6 if target == ASTC else 4
    return pack("<16sIBII", parent, level, target, side, (side // block)**2 * 16) + tail


def resolve(blobs, p, name, hash_body=short_root):
    require(type(p.digest) is bytes and len(p.digest) == 32, "payload digest")
    body = blobs.get(p.digest)
    require(body is not None, f"missing payload {name} {p.digest.hex()}")
    require(type(body) is bytes and len(body) == p.length and hash_body(body) == p.digest,
            "payload integrity")
    return body


def _check_inventory_keys(backing):
    # A tuple containing True or 1.0 compares equal to one containing 1.
    # Check the actual index once per open, before any versioned lookup.
    for key in backing.levels:
        require(type(key) is tuple and len(key) == 2 and type(key[0]) is str
                and type(key[1]) is tuple and len(key[1]) == 3
                and all(type(n) is int and 0 <= n <= 65535 for n in key[1]),
                "texture inventory ID")
        name_bytes(key[0])


def verify_backing(mod, backing, target):
    _check_inventory_keys(backing)
    _verify_backing(mod, backing, target, short_root)


def _verify_backing(mod, backing, target, hash_body):
    require(type(target) is int and target in (ASTC, BC7), "wrong target")
    require(type(mod.target) is int and mod.target == (target if mod.styles else 0), "wrong target")
    require(len(mod.styles) == len(mod.leaves), "physical root count")
    levels = backing.levels.get((mod.name, mod.version), ())
    require(type(levels) is tuple and all(type(c) is Level for c in levels), "texture inventory")
    reference_limits(mod.common, mod.leaves, levels)
    for p in mod.common:
        body = resolve(backing.blobs, p, mod.name, hash_body)
        require(INSPECTED.get(body) == (p.role, p.kind, p.schema, 0), "decoded type")
    cursor = 0
    for (_, asset, kind, schema), leaf in zip(mod.styles, mod.leaves):
        p = Payload(asset, ASSET, kind, schema, *leaf)
        body = resolve(backing.blobs, p, mod.name, hash_body)
        require(INSPECTED.get(body) == (ASSET, kind, schema, target), "decoded type")
        for level in range(TAILS[body][2]):
            require(cursor < len(levels), "missing texture level")
            child = levels[cursor]
            require(type(child.parent) is bytes and all(type(n) is int for n in child[1:4])
                    and child[:4] == (asset, level, 26, 2), "texture level binding")
            require(resolve(backing.blobs, child, mod.name, hash_body) == mip_vector(asset, level, body),
                    "decoded texture level")
            cursor += 1
    require(cursor == len(levels), "extra texture level")


def compose(selected, backing, target, *, priorities=None, allow_guest=False):
    """Given read() results after selection, validate dependencies and MC guest count."""
    return _compose(selected, backing, target, priorities or {}, allow_guest, {})


def _compose(selected, backing, target, priorities, allow_guest, roots):
    require(type(target) is int and target in (ASTC, BC7) and len(selected) <= 200, "profile")
    mods = {m.name: m for m in selected}
    require(len(mods) == len(selected), "duplicate selection")
    guests = sum(p.role == GUEST for m in selected for p in m.common)
    require(type(allow_guest) is bool and guests <= (8 if allow_guest else 0), "guest channel or slot limit")
    _check_inventory_keys(backing)
    # Scope reuse to this open and key on the complete immutable fixture
    # bytes. Fetch and check length, type and binding at every reference.
    hash_body = lru_cache(maxsize=8)(short_root)
    successors = {name: set() for name in mods}
    incoming = dict.fromkeys(mods, 0)
    ready_key = {}
    for m in selected:
        _verify_backing(m, backing, target, hash_body)
        priority = priorities.get(m.name, m.priority)
        require(type(priority) is int and -(1 << 31) <= priority < 1 << 31, "priority")
        ready_key[m.name] = (priority, short_root(m.name.encode("ascii")), m.name)
        for relation, name, low, high in m.edges:
            applies = name in mods and low <= mods[name].version <= high
            require(relation != REQUIRES or applies, f"dependency {name}")
            if applies:
                require(relation != CONFLICT, f"conflict {name}")
                src, dst = (m.name, name) if relation == BEFORE else (name, m.name)
                if dst not in successors[src]:
                    successors[src].add(dst)
                    incoming[dst] += 1
    ready = [ready_key[name] for name, count in incoming.items() if not count]
    heapify(ready)
    rows = []
    while ready:
        priority, _, name = heappop(ready)
        mod = mods[name]
        digest = roots[name] if name in roots else mod.root()
        rows.append((name, mod.version, digest, priority))
        for child in successors[name]:
            incoming[child] -= 1
            if not incoming[child]:
                heappush(ready, ready_key[child])
    require(len(rows) == len(mods), "order cycle")
    return tuple(rows)


def restore(lock, catalogue, backing, target, *, allow_guest=False, allow_abi4=False):
    """Open a target-filtered catalogue. Never run version selection on Continue."""
    lock_bytes(lock)
    require(len(catalogue) <= 200 * 64, "catalogue size")
    return _restore_decoded(lock, (read(data, allow_abi4=allow_abi4) for data in catalogue), backing, target, allow_guest)


def _restore_decoded(lock, manifests, backing, target, allow_guest):
    """Only for this reader's results and an already decoded, bounded lock."""
    requested = {name: version for name, version, _, _ in lock}
    by_name = {}
    for mod in manifests:
        versions = by_name.setdefault(mod.name, {})
        require(mod.version not in versions, f"ambiguous version {mod.name}")
        require(len(versions) < 64, "version count")
        # Every section is parsed. Only the requested exact versions retain
        # handles, edges and styles. Keep all IDs for ambiguity/count checks.
        versions[mod.version] = mod if requested.get(mod.name) == mod.version else None
    selected, priorities, roots = [], {}, {}
    for name, version, root, priority in lock:
        mod = by_name.get(name, {}).get(version)
        label = f"{name} {'.'.join(map(str, version))}"
        require(mod is not None, f"missing {label}")
        roots[name] = mod.root()
        require(roots[name] == root, f"content drift {label}")
        selected.append(mod)
        priorities[name] = priority
    result = _compose(selected, backing, target, priorities, allow_guest, roots)
    require(result == lock, "lock order")
    return result


def migrate(lock, proposed, catalogue, backing, target, *, receipt, allow_guest=False):
    """Stage a new lock given a trusted, explicit old→new migration receipt."""
    require(receipt == (lock_bytes(lock), lock_bytes(proposed)), "migration receipt")
    previous = {(name, version): root for name, version, root, _ in lock}
    for name, version, root, _ in proposed:
        require(previous.get((name, version), root) == root, f"content drift {name}")
    return restore(proposed, catalogue, backing, target, allow_guest=allow_guest)


def fixture(target, *, guest=False, patch=7, recook=False):
    """Core dependency plus the pilot's ^0.2.0 consumer. Guest on core if requested."""
    texture = {ASTC: b"ast2" if recook else b"astc", BC7: b"bc7"}[target]
    backing = Backing({}, {})

    def store(body):
        digest = short_root(body)
        backing.blobs[digest] = body
        return len(body), digest

    common = [Payload(b"a"*16, ASSET, 80, 1, *store(b"loot"))]
    if guest:
        common.append(Payload(b"g"*16, GUEST, 0, CURRENT_ABI_MAJOR, *store(b"guest")))
    core = Manifest("sapphire:core_world", (0, 2, patch), 1, (), tuple(common), (), 0, ())
    requires = (REQUIRES, core.name, (0, 2, 0), (0, 2, 65535))
    mod = Manifest("aurelia:isekai", (1, 4, 0), 0, (requires,), (),
                   ((b"s"*16, b"t"*16, 2, 1),), target, (store(texture),))
    parent = mod.styles[0][1]
    backing.levels[mod.name, mod.version] = tuple(
        Level(parent, i, 26, 2, *store(mip_vector(parent, i, texture)))
        for i in range(TAILS[texture][2]))
    catalogue = (core.encode(), mod.encode())
    lock = compose(tuple(map(read, catalogue)), backing, target, allow_guest=guest)
    return catalogue, backing, lock
