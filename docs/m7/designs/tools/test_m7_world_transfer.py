"""MD4 offline continuation control. See world_transfer/README.md for scope.

Toy JSON projections of already resolved save data and cooked bindings.
Outer receipts stand in for independent checks. No crypto, DCC or G2 claims.
"""
from copy import deepcopy
from dataclasses import dataclass, replace
from hashlib import sha256
from itertools import product
import json
from pathlib import Path
import re
from tempfile import TemporaryDirectory
import sys
import unittest
from unittest.mock import patch

if __package__:
    from .mods import manifest as mods
    from . import test_m7_assists as assists
    from . import test_m7_map as notes
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from mods import manifest as mods
    import test_m7_assists as assists
    import test_m7_map as notes


LIMIT = 128 * 1024  # Bytes of one synthetic transfer. The shipped cap is 1 GiB (D32).
DEPTH = 8            # The image has 7 levels. The envelope of test_m7_slot_backing adds one.
TOKEN = re.compile(r'\\.|["\[\]{}]', re.S)


def encode(value):
    return json.dumps(value, separators=(",", ":"), sort_keys=True).encode()


def root(value):
    return sha256(encode(value)).hexdigest()


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def row(value, width, reason):
    require(type(value) is list and len(value) == width, reason)
    return value


def uint(n, bits=64):
    return type(n) is int and 0 <= n < 1 << bits


def binary(value, size=None):
    require(type(value) is str and (size is None or len(value) == size * 2), "hex extent")
    data = bytes.fromhex(value)
    require(value == data.hex(), "noncanonical hex")
    return data


def same(actual, expected):
    # JSON equality must distinguish true from 1 and 1.0, even in nested fields.
    if type(expected) is list:
        return (type(actual) is list and len(actual) == len(expected)
                and all(same(a, b) for a, b in zip(actual, expected)))
    return type(actual) is type(expected) and actual == expected


ML = ["MobileCompact", 25_000, 24, 8, 346, 2, 48]
TARGETS = {mods.BC7: ["desktop", "DL", 71, 17, root("clean-DL")],
           mods.ASTC: ["android", "ML", 71, 17, root("clean-ML")]}
BASE = ["world_base.swb", 1, [2, 5], "founders"]
LOCK = mods.lock_bytes(mods.fixture(mods.BC7)[2]).hex()
# Approved Day 1. Canonical solo has coop_slots = 0, one generation-bound
# slot 0, an explicit opening pair, no membership transitions and both tuning roots.
SOLO = [0, [[0, 1, list(assists.NORMAL)]], [], assists.roots().hex()]
PROFILE = [ML, 137, [root(i) for i in range(6)], root(BASE), root(LOCK), SOLO]
# One owner journal, two ordered regional edits against immutable Day 1.
EDITS = [["SO2", 1, [9, 0, 1, 55, 3]],
         ["SRDL", 1, 3, 2, 6, 11], ["SRDL", 1, 8, 4, -2, 12]]
# Domain 1 is a town, domain 2 a material referenced only by a lazy region.
SYMBOLS = {(1, 1): "bay:town/hall", (2, 11): "bay:ground/sand",
           (2, 12): "bay:ground/slate", (2, 13): "bay:ground/clay"}
# The four cooked keys in test_m7_map. Both owners' confirmed bits travel.
DIRECTORY = [[0, "discovery", 1], [1, "discovery", 2],
             [2, "annotation", 2], [65535, "annotation", 1]]
PUBLIC = sum(1 << key for key, _, _ in DIRECTORY)
LOOK = ["aya", 3, "coat", "open"]
# A small decoded W19 and town graph. Both garment switch keys must be ready.
LINKS = {"aya": ["rig", "mesh", "coat"], "mesh": ["rig", "mat"],
         "coat": ["rig", "mat", "open", "closed"], "mat": ["atlas"],
         "hall": ["mat", "collision"], "rig": [], "atlas": [],
         "open": [], "closed": [], "collision": []}


def bindings(target):
    return [[name, LINKS[name].copy(), [target, name + "-cooked"]] for name in sorted(LINKS)]


def physical(target, package):
    catalogue, backing, _ = package
    levels = [[[r.parent.hex(), r.level, r.kind, r.schema, r.length, r.digest.hex()]
               for r in backing.levels.get((m.name, m.version), ())]
              for m in map(mods.read, catalogue)]
    return [target, [blob.hex() for blob in catalogue],
            [[key.hex(), blob.hex()] for key, blob in sorted(backing.blobs.items())],
            bindings(target), TARGETS[target].copy(), levels]


def dependencies(profile, base, changes, lock, tick=41):
    return ["bay", "branch-2", tick, root(profile), root(base), root(lock),
            [[row[0], len(encode(row)), root(row)] for row in changes]]


def remap(references):
    keys = sorted(set(references))
    require(all(key in SYMBOLS for key in keys), "unknown symbol")
    return [[domain, key, SYMBOLS[domain, key]] for domain, key in keys] or None


def summary(profile, changes, fields, roster, manifest):
    """D24 portable trailer over this fixture's six projected sections."""
    sections = {1: [profile, fields[3:6], fields[8], roster], 2: fields[6],
                3: changes[0][2], 4: fields[7], 5: root(changes[0]), 10: root(manifest)}
    trailer = bytearray(16 * 1024)
    mask = 0
    for section, value in sections.items():
        start = (section - 1) * 32
        trailer[start:start + 32] = sha256(encode(value)).digest()
        mask |= 1 << (section - 1)
    trailer[320:322] = mask.to_bytes(2, "little")  # No local churn or padding data.
    return trailer.hex()


def build_cut(profile, base, changes, lock, tick, cursor, energy, look, town, first, roster):
    """Visit just the authorized fields before computing any portable roots."""
    require(same(profile, PROFILE) and same(base, BASE) and lock == LOCK, "solo ML Day 1")
    mods.decode_lock(binary(lock))
    entry, = row(roster, 1, "solo roster")
    player, generation, pair = row(entry, 3, "roster entry")
    require(same([player, generation], SOLO[1][0][:2]), "solo owner")
    require(all(uint(x) and x <= 2 for x in row(pair, 2, "assist pair")), "assist pair")
    journal, west, east, codex = row(changes, 4, "dependencies")
    tag, schema, owner = row(journal, 3, "journal")
    who, scene, exit_due, sequence, result = row(owner, 5, "owner")
    require(tag == "SO2" and same(schema, 1) and same(who, 9) and uint(scene, 1)
            and uint(exit_due, 1) and uint(sequence) and uint(result, 32), "owner")
    references = []
    for change, region in ((west, 3), (east, 8)):
        tag, schema, key, revision, delta, material = row(change, 6, "region")
        require(tag == "SRDL" and same(schema, 1) and same(key, region) and uint(revision)
                and type(delta) is int and -(1 << 31) <= delta < 1 << 31
                and uint(material, 32), "journal order")
        references.append((2, material))
    tag, schema, directory, bits = row(codex, 4, "Codex")
    require(tag == "Codex" and same(schema, 1) and directory == root([lock, DIRECTORY])
            and not int.from_bytes(binary(bits, 8192), "little") & ~PUBLIC, "Codex")
    require(all(uint(n) for n in (tick, cursor, first, energy)) and first <= cursor
            and tick == (2**64 - 1 if first == cursor else cursor - 1), "continuation")
    avatar, revision, piece, switch = row(look, 4, "look")
    require(avatar == "aya" and uint(revision) and revision > 0 and piece == "coat"
            and switch in ("open", "closed") and town == "hall", "binding")
    references.append((1, 1))  # The admitted hall binding.

    manifest = dependencies(profile, base, changes, lock, tick)
    # A fixed transport generation. Rebuild the synthetic semantic summary
    # and seal over public fields only, including the complete Section 10 root.
    fields = ["SPSL", 2, 1, tick, cursor, energy, look, town, [first, tick]]
    trailer = summary(profile, changes, fields, roster, manifest)
    slot = fields + [trailer, roster, remap(references), root(manifest)]
    return deepcopy([profile, base, changes, lock, manifest, slot])


def portable(cut):
    profile, base, changes, lock, _, slot = row(cut, 6, "cut")
    row(slot, 13, "portable slot")
    first, _ = row(slot[8], 2, "cursor")
    rebuilt = build_cut(profile, base, changes, lock, *slot[3:8], first, slot[10])
    require(same(cut, rebuilt), "portable manifest or slot")
    return rebuilt


def desktop(bits=PUBLIC, pair=assists.NORMAL):
    codex = ["Codex", 1, root([LOCK, DIRECTORY]), bits.to_bytes(8192, "little").hex()]
    return build_cut(PROFILE, BASE, EDITS + [codex], LOCK, 41, 42, 90, LOOK, "hall", 0,
                     [[0, 1, list(pair)]])


# Trusted local partition pins, independent of supplied save bytes. Model a
# single hot slab and at most one immediately preceding private spill.
WORLD = bytes.fromhex(root(["bay", "branch-2", BASE]))
SOURCE = notes.Pin(world=WORLD)
DESTINATION = notes.Pin(owner=2, world=WORLD, generation=1)


def pin_fields(pin):
    return [pin.owner, pin.world.hex(), pin.units, pin.dictionary.hex(), pin.realm, pin.generation]


def slab(record):
    pin, raw = record
    return [pin_fields(pin), raw.hex()]


def px4(hot, cold=None, album=None):
    spill = None
    if cold is not None:
        body = slab(cold)
        spill = ["private.srdelta", 1, root(body), body]
    return ["PX4", 1, slab(hot), spill, None if album is None else album.hex()]


def validate_local(private, pin, size):
    def read_slab(record, expected):
        key, data = row(record, 2, "private slab")
        require(same(key, pin_fields(expected)), "private pin")
        notes.read((expected, binary(data, size)), expected, size=size)

    tag, schema, hot, spill, album = row(private, 5, "local PX4")
    require(tag == "PX4" and same(schema, 1) and size in (notes.ML, notes.DA), "local PX4")
    read_slab(hot, pin)
    if spill is not None:
        name, version, digest, body = row(spill, 4, "private spill")
        require(name == "private.srdelta" and same(version, 1) and pin.generation > 1
                and digest == root(body), "private spill")
        read_slab(body, pin._replace(generation=pin.generation - 1))
    if album is not None:
        binary(album, 32)


def seal_local(cut, generation, private, pin, size):
    """Local Section 10 extension and summary belong only to this store."""
    return _seal_projected(portable(cut), generation, private, pin, size)


def _seal_projected(local, generation, private, pin, size):
    """Consume an already validated private copy, never the borrowed inbox."""
    require(uint(generation) and generation > 0, "local generation")
    validate_local(private, pin, size)
    slot = local[-1]
    slot[2] = generation
    slot[9] = ["local-summary", root([slot[9], private])]
    slot.insert(10, deepcopy(private))
    slot.append(root(["local-seal", slot]))
    return local


def project(local, generation, pin, size):
    profile, base, changes, lock, _, slot = row(local, 6, "local cut")
    row(slot, 15, "local slot")
    first, _ = row(slot[8], 2, "local cursor")
    cut = build_cut(profile, base, changes, lock, *slot[3:8], first, slot[11])
    require(same(local, seal_local(cut, generation, slot[10], pin, size)), "local seal")
    return cut


def empty_local():
    return px4(notes.fixture([], DESTINATION))


@dataclass(frozen=True)
class Preview:
    session: int
    request: int
    revision: int
    cut: str
    inventory: str


@dataclass(frozen=True)
class Admission:
    # Supplied by independent verifiers bound to this exact inventory.
    verified: str
    authorized: frozenset
    allowed: bool


def reports(image):
    """Inject successful verifier reports for the test, never read from the inbox."""
    return Admission(root(image), frozenset(LINKS) | {"packages"}, True)


def level_row(item):
    parent, level, kind, schema, length, digest = row(item, 6, "texture level row")
    require(all(type(n) is int for n in (level, kind, schema, length)), "texture level fields")
    return mods.Level(binary(parent, 16), level, kind, schema, length, binary(digest, 32))


def packages(lock, catalogue, blobs, target, levels):
    lock = mods.decode_lock(binary(lock))
    require(all(type(t) is list for t in (catalogue, blobs, levels)), "package inventory")
    require(len(catalogue) == len(lock), "package count")
    selected = tuple(mods.read(binary(section)) for section in catalogue)
    require([m.name for m in selected] == [row[0] for row in lock], "package order")
    require(len(levels) == len(selected), "texture inventories")
    inventory = {}
    for m, rows in zip(selected, levels):
        require(type(rows) is list, "texture inventory")
        require(len(m.common) + len(m.styles) + len(rows) <= 4096, "physical reference count")
        children = tuple(map(level_row, rows))
        mods.reference_limits(m.common, m.leaves, children)
        inventory[m.name, m.version] = children
    expected = {p.digest.hex() for m in selected for p in m.common}
    expected.update(digest.hex() for m in selected for _, digest in m.leaves)
    expected.update(r.digest.hex() for rows in inventory.values() for r in rows)
    require([row(item, 2, "blob")[0] for item in blobs] == sorted(expected), "inventory")
    backing = mods.Backing({binary(k, 32): binary(v) for k, v in blobs}, inventory)
    mods._restore_decoded(lock, selected, backing, target, False)


def check(image, target, admission):
    return _trial(image, target, admission)[0]


def _trial(image, target, admission):
    kind, cut, parts = row(image, 3, "transfer")
    require(kind == "sapphireworld-v1", "full continuation required")
    require(type(admission) is Admission and admission.allowed is True
            and admission.verified == root(image), "channel or provenance")
    projected = portable(cut)
    return _resume(projected, parts, target, admission), projected


def check_inventory(lock, parts, target):
    variant, catalogue, blobs, assets, build, levels = row(parts, 6, "inventory")
    require(uint(target) and target in TARGETS and same(variant, target)
            and same(build, TARGETS[target]), "target")
    packages(lock, catalogue, blobs, target, levels)
    # Independently resolved, preapproved physical rows for this fixture.
    require(same(assets, bindings(target)), "cooked closure")


def check_cut(cut, parts, target, admission):
    """Validate a cut against independently authenticated physical backing."""
    return _resume(portable(cut), parts, target, admission)


def _resume(projected, parts, target, admission):
    profile, base, changes, lock, _, slot = projected
    check_inventory(lock, parts, target)
    require(type(admission) is Admission and admission.allowed is True
            and type(admission.authorized) is frozenset
            and (set(LINKS) | {"packages"}) <= admission.authorized, "entitlement")
    heights = [h + edit[4] for h, edit in zip(base[2], changes[1:3])]
    # PermissionReset drops this fixture's dependent SO2 progress. Hash the
    # restored owners, including Codex, without changing the pinned disk image.
    tag, version, owner = changes[0]
    journal = [tag, version, [owner[0], 0, *owner[2:]]]
    reset = dependencies(profile, base, [journal, *changes[1:]], lock, slot[3])
    return slot[4], slot[5], heights, slot[6], slot[7], slot[10][0][2], root(reset)


def export(cut, parts, ticket, current, evidence):
    # current() samples (preview, durable) under the publication lock.
    def matches(pair):
        return (type(pair) is tuple and len(pair) == 2
                and all(type(p) is Preview and all(uint(v) for v in (p.session, p.request, p.revision))
                        and p == ticket for p in pair))

    require(type(ticket) is Preview and all(uint(v) for v in (ticket.session, ticket.request, ticket.revision))
            and matches(current()), "unpersisted preview")
    cut = portable(cut)
    row(parts, 6, "inventory")
    require((ticket.cut, ticket.inventory) == (root(cut), root(parts)), "wrong cook")
    image = ["sapphireworld-v1", cut, deepcopy(parts)]
    check(image, parts[0], evidence)
    encoded = encode(image)
    require(matches(current()), "superseded")
    return encoded


def local_slot(image):
    kind, cut, parts = row(image, 3, "transfer")
    require(kind == "sapphireworld-v1", "full continuation required")
    local = seal_local(cut, 1, empty_local(), DESTINATION, notes.ML)
    check_inventory(local[3], parts, mods.ASTC)
    return encode([local[-1], root(image)])


def _admit_install(image, evidence):
    state, projected = _trial(image, mods.ASTC, evidence)
    local = _seal_projected(projected, 1, empty_local(), DESTINATION, notes.ML)
    return state, encode([local[-1], evidence.verified])


def read_limited(path):
    require(path.stat().st_size <= LIMIT, "transfer size")
    with path.open("rb") as stream:
        data = stream.read(LIMIT + 1)
    require(len(data) <= LIMIT, "transfer size")
    return data


def parse(data):
    """Check size and nesting before the JSON reader builds a value. encode() writes ASCII."""
    require(len(data) <= LIMIT, "transfer size")
    text = data.decode("ascii")
    depth, quoted = 0, False
    for token in TOKEN.finditer(text):  # An escape is one token. Brackets in a string are data.
        mark = token[0]
        if mark == '"':
            quoted = not quoted
        elif not quoted and mark in ("[", "{"):
            depth += 1
            require(depth <= DEPTH, "transfer nesting")
        elif not quoted and mark in ("]", "}"):
            depth -= 1
    value = json.loads(text)
    require(encode(value) == data, "noncanonical transfer")
    return value


def read_image(path):
    return parse(read_limited(path))


def reopen(store, evidence):
    marker = read_limited(store / "slot")
    image = read_image(store / "closure")
    state, expected = _admit_install(image, evidence)
    require(marker == expected, "local generation")
    return state


def resume_player(store, evidence, preferences):
    """Show requested and effective settings separately on Continue."""
    state = reopen(store, evidence)
    return state, dict(preferred=assists.checked(preferences), effective=bytes(state[-2]))


def install(inbox, store, evidence, stop=None):
    # File visibility model only. D40 owns the actual intent and durability protocol.
    image = read_image(inbox)
    _, marker = _admit_install(image, evidence)
    store.mkdir()
    (store / "closure").write_bytes(encode(image))
    if stop == "closure":
        return
    staged = store / "candidate"
    staged.write_bytes(marker)
    _, checked = _admit_install(read_image(store / "closure"), evidence)
    require(staged.read_bytes() == checked == marker, "readback")
    if stop == "candidate":
        return
    staged.replace(store / "slot")


def first_control(state):
    # A zero-grant step after PermissionReset. A climb costs extra energy.
    next_tick, energy, heights, look, town, pair, dependencies_root = state
    require(uint(next_tick) and next_tick < 2**64-1, "terminal cursor")
    cost = 1 + max(0, heights[0] - heights[1])
    return root([dependencies_root, next_tick, energy-cost, heights, town, pair, 0])


class WorldTransfer(unittest.TestCase):
    def setUp(self):
        self.cut = desktop()
        self.parts = physical(mods.ASTC, mods.fixture(mods.ASTC))
        self.ticket = Preview(1, 7, 4, root(self.cut), root(self.parts))
        self.evidence = reports(["sapphireworld-v1", self.cut, self.parts])
        self.image = json.loads(export(self.cut, self.parts, self.ticket,
                                       lambda: (self.ticket, self.ticket), self.evidence))
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.store = Path(folder.name) / "new"
        self.inbox = Path(folder.name) / "edited.sapphireworld"
        self.inbox.write_bytes(encode(self.image))

    def test_source_private_generations_produce_identical_files_and_fresh_a1(self):
        album = bytes(range(32))
        baseline = first_control(check(self.image, mods.ASTC, self.evidence))
        generations = (17, 18)
        for size in (notes.ML, notes.DA):
            hot = notes.fixture([(notes.ICON, b"\0\1")], SOURCE, size, first=2)
            cold = notes.fixture([(0, b"\2")], SOURCE._replace(generation=6), size)
            self.assertEqual(notes.read(hot, SOURCE, size=size)[0][-1], "trail north")
            seals = set()
            partitions = (px4(notes.fixture([], SOURCE, size)), px4(hot),
                          px4(hot, cold), px4(hot, cold, album))
            for generation, private in product(generations, partitions):
                source = seal_local(self.cut, generation, private, SOURCE, size)
                self.assertEqual(source[-1][2], generation)
                before = encode(source)
                seals.add(source[-1][-1])
                cut = project(source, generation, SOURCE, size)
                # Use the original ticket and reports. Private-only data must
                # change neither the approved cut nor a single encoded byte.
                data = export(cut, self.parts, self.ticket,
                              lambda: (self.ticket, self.ticket), self.evidence)
                self.assertEqual(data, self.inbox.read_bytes())
                restored = check(json.loads(data), mods.ASTC, self.evidence)
                self.assertEqual(first_control(restored), baseline)
                self.assertEqual(encode(source), before)
                self.assertNotIn(source[-1][9][1].encode(), data)
                self.assertNotIn(hot[1].hex().encode(), data)
                self.assertNotIn(album.hex().encode(), data)
                if private[3]:
                    self.assertNotIn(private[3][2].encode(), data)
            self.assertEqual(len(seals), len(generations) * len(partitions))
            self.assertRaises(ValueError, portable, source)

        install(self.inbox, self.store, self.evidence)
        slot, receipt = json.loads((self.store / "slot").read_bytes())
        self.assertEqual(receipt, root(self.image))
        self.assertEqual(slot[10], empty_local())
        self.assertNotEqual(slot[9], self.cut[-1][9])
        self.assertEqual(project([*self.cut[:5], slot], 1, DESTINATION, notes.ML), self.cut)
        self.assertRaises(ValueError, project, [*self.cut[:5], slot], 1, SOURCE, notes.ML)

    def test_private_pins_and_spill_are_local_seal_inputs(self):
        hot = notes.fixture([(notes.ICON, b"\0\1")], SOURCE, first=2)
        cold = notes.fixture([(0, b"\2")], SOURCE._replace(generation=6))
        private = px4(hot, cold, bytes(32))
        local = seal_local(self.cut, 17, private, SOURCE, notes.ML)
        for key, value in dict(owner=3, world=b"x"*32, units=1, dictionary=b"x"*32,
                               realm=1, generation=8).items():
            self.assertRaises(ValueError, project, local, 17, SOURCE._replace(**{key: value}),
                              notes.ML)
        self.assertRaises(ValueError, project, local, 18, SOURCE, notes.ML)
        self.assertRaises(ValueError, project, local, 17, SOURCE, notes.DA)
        for bad in (px4(hot, hot), px4(hot, cold, bytes(31)), [*private, "unknown"],
                    px4(hot, (cold[0]._replace(owner=2), cold[1]))):
            self.assertRaises(ValueError, seal_local, self.cut, 17, bad, SOURCE, notes.ML)
        private[3][2] = root("different spill")
        self.assertRaises(ValueError, seal_local, self.cut, 17, private, SOURCE, notes.ML)
        local[-1][10][4] = bytes(range(32)).hex()
        self.assertRaisesRegex(ValueError, "local seal", project, local, 17, SOURCE, notes.ML)

    def test_public_codex_changes_survive_restart(self):
        peer = dict(bits=6)
        initial = check(self.image, mods.ASTC, self.evidence)
        for command in (("discover", 0), ("add", 65535), ("remove", 65535)):
            _, digest, _ = notes.confirmed_trace(peer, [command])
            cut = desktop(peer["bits"])
            image = ["sapphireworld-v1", cut, self.parts]
            ticket = replace(self.ticket, cut=root(cut))
            evidence = reports(image)
            self.inbox.write_bytes(export(cut, self.parts, ticket, lambda: (ticket, ticket),
                                          evidence))
            store = self.store.with_name(command[0])
            install(self.inbox, store, evidence)
            self.inbox.unlink()
            restored = reopen(store, evidence)
            codex = read_image(store / "closure")[1][2][3]
            self.assertEqual(sha256(binary(codex[3], 8192)).digest(), digest)
            self.assertEqual(first_control(restored) == first_control(initial),
                             peer["bits"] == PUBLIC)

    def test_solo_effective_assists_survive_conflicting_preferences(self):
        controls = []
        for pair in (assists.NORMAL, assists.STRONG):
            cut = desktop(pair=pair)
            self.assertEqual(cut[:5], self.cut[:5])  # Same opening profile and dependencies.
            ticket = replace(self.ticket, cut=root(cut))
            evidence = reports(["sapphireworld-v1", cut, self.parts])
            self.inbox.write_bytes(export(cut, self.parts, ticket, lambda: (ticket, ticket),
                                          evidence))
            directory = self.store.with_name(pair.hex())
            install(self.inbox, directory, evidence)
            self.inbox.unlink()
            results = set()
            for local in (assists.WEAK, assists.STRONG):
                state, settings = resume_player(directory, evidence, local)
                self.assertEqual(settings, dict(preferred=local, effective=pair))
                results.add(first_control(state))
            self.assertEqual(len(results), 1)
            controls.append(results.pop())
        self.assertNotEqual(*controls)

    def assert_refused(self, cut):
        # Fresh publication ticket and outer reports cannot bless invalid projections.
        ticket = replace(self.ticket, cut=root(cut))
        image = ["sapphireworld-v1", cut, self.parts]
        evidence = reports(image)
        self.assertRaises(ValueError, export, cut, self.parts, ticket,
                          lambda: (ticket, ticket), evidence)
        self.assertRaises(ValueError, check, image, mods.ASTC, evidence)
        self.assertRaises(ValueError, local_slot, image)
        self.inbox.write_bytes(encode(image))
        self.assertRaises(ValueError, install, self.inbox, self.store, evidence)
        self.assertFalse(self.store.exists())

    def test_portable_summary_has_exact_presence_without_history(self):
        raw = binary(self.cut[-1][9], 16 * 1024)
        self.assertEqual(int.from_bytes(raw[320:322], "little"), 0x21f)
        self.assertEqual(raw[322:], bytes(len(raw) - 322))
        for section in range(10):
            digest = raw[32 * section:32 * (section + 1)]
            self.assertEqual(digest != bytes(32), section in (0, 1, 2, 3, 4, 9))
        # Present and absent digests, missing and surplus mask bits, churn, slack.
        for offset, bit in ((0, 1), (160, 1), (320, 1), (320, 32), (322, 1), (-1, 1)):
            with self.subTest(offset=offset, bit=bit):
                altered = bytearray(raw)
                altered[offset] ^= bit
                cut = desktop()
                cut[-1][9] = altered.hex()
                self.assert_refused(cut)

    def test_exact_symbol_reachability_including_lazy_regions(self):
        rows = self.cut[-1][11]
        self.assertEqual(rows, [[1, 1, "bay:town/hall"], [2, 11, "bay:ground/sand"],
                                [2, 12, "bay:ground/slate"]])
        self.assertIsNone(remap([]))
        altered = desktop()
        altered[2][2][5] = 11  # Both lazy regions now need the same material.
        rebuilt = build_cut(*altered[:4], 41, 42, 90, LOOK, "hall", 0, altered[-1][10])
        self.assertEqual(portable(rebuilt)[-1][11], rows[:2])
        for wrong in (None, rows[1:], rows[:-1], rows[::-1], rows + [rows[-1]],
                      rows + [[2, 13, "bay:ground/clay"]], rows + [[3, 1, "local:note/home"]]):
            cut = desktop()
            cut[-1][11] = wrong
            self.assert_refused(cut)

    def test_resealed_private_or_unknown_fields_refused_at_both_ends(self):
        hot = notes.fixture([(notes.ICON, b"\0\1")])[1]
        extra = ["PX4", hot.hex(), bytes(32).hex()]

        def coop(cut):
            opening = cut[0][5]
            opening[0] = 2
            opening[1].append([1, 1, list(assists.WEAK)])
            cut[-1][10] = deepcopy(opening[1])

        mutations = (
            coop,
            lambda c: c[-1].insert(-1, extra),
            lambda c: c[-1].append(["unknown", 1]),
            lambda c: c[-1][6].append(extra),
            lambda c: c[-1][8].append(extra),
            lambda c: c[-1].__setitem__(2, 17),
            lambda c: c[-1].__setitem__(5, True),
            lambda c: c[0].__setitem__(1, extra),
            lambda c: c[0].__setitem__(1, 138),
            lambda c: c[0][5].__setitem__(0, 1),
            lambda c: c[0][5].__setitem__(0, 2),
            lambda c: c[0][5][2].append(["leave", 1]),
            lambda c: c[0][5].__setitem__(3, "00" * 64),
            lambda c: c[-1][10].append([1, 1, [1, 0]]),
            lambda c: c[-1][10][0].__setitem__(1, 2),
            lambda c: c[-1][10][0].__setitem__(2, [True, 0]),
            lambda c: c[-1][10][0].__setitem__(2, [0, 3]),
            lambda c: c[-1][10][0].__setitem__(2, [1]),
            lambda c: c[0][2].__setitem__(2, root(extra)),
            lambda c: c[1][2].append(extra),
            lambda c: c[2].append(["private.srdelta", 1, root(extra)]),
            lambda c: c[2][0][2].append(extra),
            lambda c: c[2][0][2].__setitem__(3, extra),
            lambda c: c[2][0].append(extra),
            lambda c: c[2][1].append(extra),
            lambda c: c[2][2].__setitem__(3, extra),
            lambda c: c[2][2].__setitem__(1, True),
            lambda c: c[2][3].append(extra),
            lambda c: c[2][3].__setitem__(0, "unknown"),
            lambda c: c[2][3].__setitem__(2, root(extra)),
            lambda c: c[2][3].__setitem__(3, hot.hex()),
            lambda c: c[2][3].__setitem__(3, "ff"*8192),
        )
        for index, mutate in enumerate(mutations):
            with self.subTest(index=index):
                cut = desktop()
                mutate(cut)
                # Simulate a permissive writer with valid dependencies, summary,
                # preview, publication ticket and freshly issued outer evidence.
                cut[0][3] = root(cut[1])
                cut[4] = dependencies(*cut[:4])
                slot = cut[-1]
                slot[9] = summary(cut[0], cut[2], slot, slot[10], cut[4])
                slot[slot.index(self.cut[-1][-1])] = root(cut[4])
                self.assert_refused(cut)

    def test_fresh_offline_restart(self):
        bc = physical(mods.BC7, mods.fixture(mods.BC7))
        ticket = replace(self.ticket, inventory=root(bc))
        reports_bc = reports(["sapphireworld-v1", self.cut, bc])
        desktop_image = json.loads(export(self.cut, bc, ticket, lambda: (ticket, ticket), reports_bc))
        reference = check(desktop_image, mods.BC7, reports_bc)
        self.assertEqual(self.image[1], desktop_image[1])
        self.assertNotEqual(root(self.parts), root(bc))
        self.assertFalse(self.store.exists())
        install(self.inbox, self.store, self.evidence)
        self.inbox.unlink()
        resumed = reopen(self.store, self.evidence)
        self.assertEqual(resumed, reference)
        self.assertEqual(resumed[:5], (42, 90, [8, 3], ["aya", 3, "coat", "open"], "hall"))
        self.assertEqual(first_control(resumed), first_control(reference))
        self.assertEqual(first_control(resumed),
                         root([root(self.cut[4]), 42, 84, [8, 3], "hall", [1, 0], 0]))
        self.assertEqual(json.loads((self.store / "slot").read_bytes())[0][2], 1)
        # A different valid coat switch can pass the gameplay comparison alone.
        other = json.loads(encode(self.image))
        other[1] = build_cut(*other[1][:4], 41, 42, 90, [*LOOK[:3], "closed"], "hall", 0,
                             other[1][-1][10])
        alternate = check(other, mods.ASTC, reports(other))
        self.assertEqual(first_control(alternate), first_control(resumed))
        self.assertNotEqual(alternate[3], resumed[3])
        self.assertRaises(ValueError, check, other, mods.ASTC, self.evidence)

    def test_preview_and_publication_must_match(self):
        ticket = self.ticket
        for stale in (replace(ticket, revision=1), replace(ticket, request=6),
                      replace(ticket, session=2), replace(ticket, cut=root("new"))):
            for snapshots in (((ticket, stale),), ((ticket, ticket), (stale, stale))):
                with self.assertRaises(ValueError):
                    export(self.cut, self.parts, ticket, iter(snapshots).__next__, self.evidence)
        other = physical(mods.BC7, mods.fixture(mods.BC7))
        self.assertRaises(ValueError, export, self.cut, other, ticket,
                          lambda: (ticket, ticket), self.evidence)

    def test_typed_evidence_and_terminal_cursor(self):
        for k, value in (("session", True), ("request", 7.0), ("revision", 4.0)):
            substituted = replace(self.ticket, **{k: value})
            for start in (self.ticket, substituted):
                with self.assertRaises(ValueError):
                    export(self.cut, self.parts, start, lambda: (substituted, self.ticket), self.evidence)
        for allowed in (1, "yes", None):
            with self.assertRaises(ValueError):
                install(self.inbox, self.store, replace(self.evidence, allowed=allowed))
            self.assertFalse(self.store.exists())
        maximum = 2**64-1
        terminal = build_cut(*self.cut[:4], maximum-1, maximum, 90, LOOK, "hall", 0,
                             self.cut[-1][10])
        image = ["sapphireworld-v1", terminal, self.parts]
        state = check(image, mods.ASTC, reports(image))
        self.assertEqual(state[0], maximum)
        self.assertRaisesRegex(ValueError, "terminal", first_control, state)

    def test_each_open_reads_manifest_once_per_independent_copy(self):
        with patch.object(mods, "read", wraps=mods.read) as read:
            install(self.inbox, self.store, self.evidence)
            self.assertEqual(read.call_count, 4)  # two manifests, inbox and disk
            read.reset_mock()
            reopen(self.store, self.evidence)
            self.assertEqual(read.call_count, 2)
        self.assertEqual((self.store / "slot").read_bytes(), local_slot(self.image))

    def test_reopen_rechecks_local_approval_and_bytes(self):
        failures = (replace(self.evidence, authorized=self.evidence.authorized-{"coat"}),
                    replace(self.evidence, authorized=frozenset(LINKS)),
                    replace(self.evidence, allowed=False), replace(self.evidence, verified=""))
        for denied in failures:
            self.assertRaises(ValueError, install, self.inbox, self.store, denied)
            self.assertFalse(self.store.exists())
        install(self.inbox, self.store, self.evidence)
        for denied in failures:
            self.assertRaises(ValueError, reopen, self.store, denied)
        self.image[1][2][1][4] += 1
        (self.store / "closure").write_bytes(encode(self.image))
        self.assertRaises(ValueError, reopen, self.store, self.evidence)

    def test_install_and_reopen_reject_invalid_texture_subtrees(self):
        install(self.inbox, self.store, self.evidence)
        first, last = self.parts[5][1]
        recook = physical(mods.ASTC, mods.fixture(mods.ASTC, recook=True))
        stale = recook[5][1][0]
        bodies = dict(self.parts[2] + recook[2])
        for reason, rows in (
            ("texture level binding", [last]),
            ("missing texture level", [first]),
            ("texture level fields", [[first[0], False, *first[2:]], last]),
            ("texture level binding", [["aa"*16, *first[1:]], last]),
            ("extra texture level", [first, last, [last[0], 2, *last[2:]]]),
            ("decoded texture level", [stale, last]),
        ):
            with self.subTest(reason=reason, rows=rows):
                image = json.loads(encode(self.image))
                parts = image[2]
                # Keep the blob set exact and refresh the outer receipts so
                # only the typed traversal can catch the malformed subtree.
                keys = set(dict(parts[2])) - {first[-1], last[-1]}
                keys.update(row[-1] for row in rows)
                parts[2] = [[key, bodies[key]] for key in sorted(keys)]
                parts[5][1] = rows
                evidence = reports(image)
                self.inbox.write_bytes(encode(image))
                refused = self.store.with_name("refused")
                self.assertRaisesRegex(ValueError, reason, install, self.inbox, refused, evidence)
                self.assertFalse(refused.exists())
                (self.store / "closure").write_bytes(encode(image))
                marker = json.loads(local_slot(self.image))
                (self.store / "slot").write_bytes(encode([marker[0], root(image)]))
                self.assertRaisesRegex(ValueError, reason, reopen, self.store, evidence)

    def test_size_and_nesting_are_checked_before_the_parse(self):
        def refused(data, reason):
            self.inbox.write_bytes(data)
            with patch.object(json, "loads", side_effect=AssertionError("parsed")):
                self.assertRaisesRegex(ValueError, reason, install, self.inbox, self.store, self.evidence)
            self.assertFalse(self.store.exists())

        refused(encode(self.image).ljust(LIMIT + 1), "transfer size")
        refused(b"[" * 200_000, "transfer size")
        refused(b"[" * (DEPTH + 1), "transfer nesting")
        refused(b"[" * LIMIT, "transfer nesting")
        refused(b'{"a":' * (DEPTH + 1), "transfer nesting")
        refused(b'["\\"",' + b"[" * DEPTH, "transfer nesting")
        refused("[]".encode("utf-16"), "ascii")
        deepest = b"[" * DEPTH + b"]" * DEPTH
        text = encode(["[" * 99 + '"' + "{" * 99])
        for data in (deepest, text, encode(["a" * (LIMIT - 4)])):
            self.assertEqual(encode(parse(data)), data)
        self.assertRaises(ValueError, parse, encode(["a" * (LIMIT - 3)]))
        # A file that grows after the size check is still read only up to the cap.
        self.inbox.write_bytes(bytes(LIMIT + 9))
        with patch.object(Path, "stat", return_value=type("Stat", (), dict(st_size=1))):
            self.assertRaisesRegex(ValueError, "transfer size", read_limited, self.inbox)
        # The local marker has the same limit.
        self.inbox.write_bytes(encode(self.image))
        install(self.inbox, self.store, self.evidence)
        with (self.store / "slot").open("ab") as stream:
            stream.write(bytes(LIMIT))
        self.assertRaisesRegex(ValueError, "transfer size", reopen, self.store, self.evidence)

    def test_no_partial_generation(self):
        for stage in ("closure", "candidate"):
            isolated = self.store.with_name(stage)
            install(self.inbox, isolated, self.evidence, stop=stage)
            self.assertRaises(FileNotFoundError, reopen, isolated, self.evidence)
        self.assertEqual(self.inbox.read_bytes(), encode(self.image))
        for damaged in (encode(self.image)[:-1], encode(self.image)+b" "):
            self.inbox.write_bytes(damaged)
            self.assertRaises(ValueError, install, self.inbox, self.store, self.evidence)
            self.assertFalse(self.store.exists())

    def test_mixed_members_missing_keys_and_lossy_substitutions(self):
        def corrupted():
            # Issue a fresh outer report to reach the independent inner checks.
            actions = (
                lambda x: x.append(["unknown", 1]),
                lambda x: x.__setitem__(0, "Kind82-recipe"),
                lambda x: x[1][0][0].__setitem__(0, "DesktopAAA"),
                lambda x: x[1][0][0].__setitem__(4, 347),
                lambda x: x[1][1][2].__setitem__(0, 8),
                lambda x: x[1][2].pop(0),
                lambda x: x[1][2].reverse(),
                lambda x: x[1][2][2].__setitem__(4, 0),
                lambda x: x[1][-1].__setitem__(4, 44),
                lambda x: x[1][-1][6].__setitem__(3, "default"),
                lambda x: x[1][-1].__setitem__(9, x[1][-1][9] + "00"),
                lambda x: x[1][4][-1][0].append("local"),
                lambda x: x[2].__setitem__(0, True),
                lambda x: x[2][1].pop(),
                lambda x: x[2][1].reverse(),
                lambda x: x[2][1].__setitem__(0, x[2][1][0] + " "),
                lambda x: x[2][2].pop(),
                lambda x: x[2][2][0].append("local"),
                lambda x: x[2][2].append(["ff"*32, "00"]),
                lambda x: x[2][3][0][2].__setitem__(0, True),
                lambda x: x[2][3].append(["raw", [], "source.vrm"]),
                lambda x: x[2][3].append(["cache", [], "local.simport"]),
                lambda x: x[2][4].__setitem__(4, root("other release")),
                lambda x: x[2][4].__setitem__(2, 71.0),
                lambda x: x[2][5][1][0].append("local"),
            )
            for mutate in actions:
                image = json.loads(encode(self.image))
                mutate(image)
                yield image
            for target, patch in ((mods.BC7, 7), (mods.ASTC, 10)):
                other = physical(target, mods.fixture(target, patch=patch))
                other[0] = mods.ASTC
                other[3] = self.parts[3]
                other[4] = self.parts[4]
                yield [*self.image[:2], other]
            for name in LINKS:
                image = json.loads(encode(self.image))
                image[2][3] = [row for row in image[2][3] if row[0] != name]
                yield image

        for index, image in enumerate(corrupted()):
            with self.subTest(index=index):
                self.inbox.write_bytes(encode(image))
                self.assertRaises(ValueError, install, self.inbox, self.store, reports(image))
                self.assertFalse(self.store.exists())


if __name__ == "__main__":
    unittest.main()
