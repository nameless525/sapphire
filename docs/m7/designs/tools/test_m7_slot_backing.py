"""D24/D40 imported A1 and its first checkpoint. Synthetic JSON visibility model.

Independent reports stand in for trust and rights checks. See world_transfer/README.md.
"""
from dataclasses import replace
from hashlib import sha256
import json
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_world_transfer as transfer
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_world_transfer as transfer

encode, root, require = transfer.encode, transfer.root, transfer.require
mods, notes = transfer.mods, transfer.notes
EMPTY = 2**64 - 1
RELEASE = root("clean-ML")
DESTINATION = transfer.DESTINATION
EDITED = DESTINATION._replace(generation=DESTINATION.generation + 1)


def copy(value):
    return json.loads(encode(value))


def capture(parts, *, played=False):
    """Toy owner visitors over a pinned edit fork, before encoding the candidate."""
    cursor, energy, scene = (43, 84, 0) if played else (42, 90, 1)
    # Owner, dependent progress, mandatory exit, consumed sequence, committed result.
    disk = [9, scene, 1, 55, 3]
    pair = list(transfer.assists.NORMAL)
    saved = root(["saved", cursor, energy, disk, pair])
    reset = root(["reset", cursor, energy, [9, 0, 1, 55, 3], pair])
    probe = root(["recall", 9, "denied", 3])
    profile, base, changes, lock, _, slot = transfer.desktop()
    changes[0][2] = disk
    tick = 42 if played else EMPTY
    cut = transfer.build_cut(profile, base, changes, lock, tick, cursor, energy,
                             slot[6], slot[7], 42, slot[10])
    # Commit only the public projection before any local slot exists.
    identity = root(cut)
    return cut, ["capture-v1", identity, root(parts), ["PermissionReset", 8 if played else 7, cursor, 0],
                 saved, reset, probe]


def trial(cut, parts, expected, admission):
    state = transfer.check_cut(cut, parts, mods.ASTC, admission)
    cursor, energy = state[:2]
    owner = cut[2][0][2].copy()
    saved = root(["saved", cursor, energy, owner, state[-2]])
    owner[1] = 0
    reset = root(["reset", cursor, energy, owner, state[-2]])
    index = {owner[0]: owner[4]}
    probe = root(["recall", 9, "allowed" if owner[1] else "denied", index[9]])
    require(cursor in (42, 43), "capture cursor")
    reset_id = {42: 7, 43: 8}[cursor]  # Independent agreed reset at each named cut.
    require(transfer.same(expected, ["capture-v1", root(cut), root(parts),
                                     ["PermissionReset", reset_id, cursor, 0],
                                     saved, reset, probe]), "capture")
    return state


def fresh():
    return dict(incarnation="local-7", objects={RELEASE: "clean-ML"}, records={}, slots={},
                journal=["DONE", {}])


def destination_pin(generation, private):
    # This two-slot fixture permits one local edit or an unchanged A1 partition.
    if transfer.same(private, transfer.empty_local()):
        return DESTINATION
    require(generation == 2, "A1 must be empty")
    return EDITED


def guard_pair(store, reports, staged=None):
    previous = store["journal"][1]
    require(not previous or set(previous) == {"A"}, "two-slot prefix")
    target = "B" if previous else "A"
    slots = store["slots"]
    expected = set(previous)
    if staged is not None and target in slots:
        require(transfer.same(slots[target], staged), "slot pair")
        expected.add(target)
    require(set(slots) == expected, "slot pair")
    # In this prefix A1 is the only possible prior member. Recheck its digest and backing.
    return target, reopen(store, reports)[1] if previous else None


def prepare(store, cut, receipt, parts, expected, reports, *, private=None):
    phase, previous = store["journal"]
    require(phase == "DONE", "two-slot prefix")
    _, prior = guard_pair(store, reports)
    cut = transfer.portable(cut)
    if previous:
        require(receipt == prior[2], "import lineage")
        old = store["slots"]["A"]
        if private is None:
            private = old[-1][10]
        require(cut[:2] == old[:2] and cut[3] == old[3] and cut[4][:2] == old[4][:2]
                and cut[-1][8][0] == old[-1][8][0], "changed world or lock")
        if parts is None:  # No explicit replacement. Inherit only the pinned inventory.
            parts = store["objects"][prior[3]]
    else:
        require(private is None, "A1 must be empty")
        private = transfer.empty_local()
    generation = len(previous) + 1
    pin = destination_pin(generation, private)
    local = transfer.seal_local(cut, generation, private, pin, notes.ML)
    digest = root(local[-1])
    inventory = root(parts)
    record = [store["incarnation"], digest, receipt, inventory, parts[4][-1], expected]
    redo = copy([local, record, parts])
    verify(store, *redo, reports, generation)
    store["journal"] = ["PREPARE", previous, root([previous, redo]), redo]


def verify(store, cut, record, parts, reports, generation):
    incarnation, digest, receipt, inventory, release, expected = record
    require((incarnation, digest) == (store["incarnation"], root(cut[-1])), "slot key")
    require(root(parts) == inventory and parts[4][-1] == release
            and root(store["objects"].get(release)) == release, "inventory or base")
    evidence = reports.get(inventory)
    require(evidence and evidence.allowed and evidence.verified == root([receipt, inventory]),
            "backing provenance")
    pin = destination_pin(generation, cut[-1][10])
    public = transfer.project(cut, generation, pin, notes.ML)
    return trial(public, parts, expected, evidence)


def finish(store, reports):
    phase, previous, seal, redo = store["journal"]
    require(phase == "PREPARE" and root([previous, redo]) == seal, "redo")
    cut, record, parts = redo
    name, _ = guard_pair(store, reports, cut)
    verify(store, cut, record, parts, reports, len(previous) + 1)
    store["objects"][record[3]] = parts
    store["records"][root(record[:2])] = record
    store["slots"][name] = cut
    store["journal"] = ["DONE", {**previous, name: [record[1], root(record)]}]


def read_slot(store, name, reports):
    digest, seal = store["journal"][1][name]
    cut = store["slots"][name]
    record = store["records"].get(root([store["incarnation"], digest]))
    require(root(record) == seal and record[1] == digest, "backing seal")
    parts = store["objects"].get(record[3])
    require(parts is not None, "missing inventory")
    return verify(store, cut, record, parts, reports, {"A": 1, "B": 2}[name]), record


def reopen(store, reports):
    require(store["journal"][0] in ("DONE", "PREPARE"), "journal phase")
    # Only modeled checksum damage permits fallback. Refusal is never a retry hint.
    for name in ("B", "A"):
        if name in store["journal"][1] and store["slots"][name] is not None:
            return read_slot(store, name, reports)
    raise ValueError("no intact slot")


def collect(store, reports):
    phase, pair = store["journal"][:2]
    require(phase == "DONE", "collection fenced")
    live = set()
    for name in pair:
        _, record = read_slot(store, name, reports)
        live.update(record[3:5])
    store["objects"] = {key: store["objects"][key] for key in live}


def install(store, inbox, authenticated, reports):
    # The canonical bytes are the receipt's preimage. Authenticate them before the parse.
    require(type(inbox) is bytes and len(inbox) <= transfer.LIMIT, "transfer size")
    receipt = sha256(inbox).hexdigest()
    require(receipt == authenticated, "export receipt")
    image, expected = transfer.row(transfer.parse(inbox), 2, "envelope")
    kind, cut, parts = transfer.row(image, 3, "transfer")
    require(kind == "sapphireworld-v1", "continuation")
    transfer.row(parts, 6, "inventory")
    build = transfer.row(parts[4], 5, "build")
    require(type(build[-1]) is str, "build release")  # It is a key of the object store.
    prepare(store, cut, receipt, parts, expected, reports)
    finish(store, reports)


class SlotBacking(unittest.TestCase):
    def setUp(self):
        original, recook = [mods.fixture(mods.ASTC, recook=flag) for flag in (False, True)]
        self.assertEqual(mods.lock_bytes(original[2]), mods.lock_bytes(recook[2]))
        self.old, self.new = [transfer.physical(mods.ASTC, pkg) for pkg in (original, recook)]
        self.assertNotEqual(self.old[1], self.new[1])
        self.assertNotEqual(self.old[5], self.new[5])
        cut, expected = capture(self.old)
        image = ["sapphireworld-v1", cut, self.old]
        ticket = transfer.Preview(1, 7, 4, root(cut), root(self.old))
        encoded = transfer.export(cut, self.old, ticket, lambda: (ticket, ticket),
                                  transfer.reports(image))
        self.inbox = encode([json.loads(encoded), expected])
        self.receipt = root([image, expected])
        self.reports = self.approvals(self.receipt)
        self.store = fresh()

    def approvals(self, receipt):
        # External reports for both admissible inventories. Neither selects a cook.
        return {root(p): transfer.reports([receipt, root(p)]) for p in (self.old, self.new)}

    def import_world(self):
        install(self.store, self.inbox, self.receipt, self.reports)
        del self.inbox
        return reopen(copy(self.store), self.reports)

    def check_replacement(self, name, foreign, parts, *, played):
        cut, expected = capture(parts, played=played)
        args = cut, self.receipt, parts, expected, self.reports
        occupied = copy(self.store)
        occupied["slots"][name] = foreign
        before = copy(occupied)
        self.assertRaisesRegex(ValueError, "slot pair", prepare, occupied, *args)
        self.assertEqual(occupied, before)

        prepare(self.store, *args)
        interrupted = copy(self.store)
        interrupted["slots"][name] = foreign
        before = copy(interrupted)
        self.assertRaisesRegex(ValueError, "slot pair", finish, interrupted, self.reports)
        self.assertEqual(interrupted, before)

        # A crash after slot publication but before DONE leaves the exact redo visible.
        committed = copy(self.store)
        finish(committed, self.reports)
        retry = copy(committed)
        retry["journal"] = copy(self.store["journal"])
        finish(retry, self.reports)
        self.assertEqual(retry, committed)

    def test_first_import_refuses_unexpected_a1(self):
        other, _ = capture(self.new, played=True)
        foreign = transfer.seal_local(other, 1, transfer.empty_local(), DESTINATION, notes.ML)
        self.check_replacement("A", foreign, self.old, played=False)

    def test_checkpoint_refuses_foreign_b2_from_same_a1(self):
        self.import_world()
        other = copy(self.store)
        cut, expected = capture(self.old)
        prepare(other, cut, self.receipt, self.old, expected, self.reports)
        finish(other, self.reports)
        self.check_replacement("B", other["slots"]["B"], self.new, played=True)

    def test_checkpoint_and_fallback(self):
        initial, record = self.import_world()
        self.assertEqual(initial[:3], (42, 90, [8, 3]))
        slot = self.store["slots"]["A"][-1]
        self.assertEqual((slot[2:5], slot[8]), ([1, EMPTY, 42], [42, EMPTY]))
        self.assertEqual(self.store["slots"]["A"][4][2], EMPTY)
        self.assertEqual(slot[10], transfer.empty_local())
        # A1 retains the confirmed disk scene. First control uses the reset image.
        profile, base, changes, lock = copy(self.store["slots"]["A"][:4])
        self.assertEqual(changes[0][2][1], 1)
        changes[0][2][1] = 0
        self.assertEqual(initial[-1], root(transfer.dependencies(profile, base, changes, lock, EMPTY)))
        self.assertEqual(transfer.first_control(initial),
                         root([initial[-1], 42, 84, [8, 3], "hall", [1, 0], 0]))
        # Only B2 gets this local edit and separately approved replacement cook.
        cut, expected = capture(self.new, played=True)
        note = notes.fixture([(notes.ICON, b"\1")], EDITED)
        private = transfer.px4(note)
        prepare(self.store, cut, record[2], self.new, expected, self.reports, private=private)
        private[2][1] = ""  # PREPARE must already own the exact retry bytes.
        self.assertRaisesRegex(ValueError, "fenced", collect, self.store, self.reports)
        store = copy(self.store)
        self.assertEqual(reopen(store, self.reports), (initial, record))
        store["journal"][-1][1][3] = root(self.old)
        self.assertRaisesRegex(ValueError, "redo", finish, store, self.reports)
        store = copy(self.store)
        finish(store, self.reports)
        store["objects"][root("unused")] = "unused"
        collect(store, self.reports)
        self.assertEqual(set(store["objects"]), {root(self.old), root(self.new), RELEASE})
        store = copy(store)
        resumed, successor = reopen(store, self.reports)
        self.assertEqual(resumed[:2], (43, 84))
        checkpoint = store["slots"]["B"]
        self.assertEqual(checkpoint[-1][2:5], [2, 42, 43])
        self.assertEqual(checkpoint[-1][10], transfer.px4(note))
        hot = transfer.binary(checkpoint[-1][10][2][1], notes.ML)
        self.assertEqual(notes.read((EDITED, hot), EDITED), [(1, -1, 1, notes.ICON, "north")])
        public = transfer.project(checkpoint, 2, EDITED, notes.ML)
        self.assertEqual(encode(public), encode(cut))
        reference = transfer.check_cut(cut, self.new, mods.ASTC, self.reports[root(self.new)])
        self.assertEqual(transfer.first_control(resumed), transfer.first_control(reference))
        unedited = transfer.seal_local(cut, 2, slot[10], DESTINATION, notes.ML)
        self.assertNotEqual(checkpoint[-1][9], unedited[-1][9])
        self.assertNotEqual(checkpoint[-1][-1], unedited[-1][-1])
        self.assertEqual(successor[2:4], [self.receipt, root(self.new)])
        denied = self.reports.copy()
        denied[successor[3]] = replace(denied[successor[3]], authorized=frozenset())
        self.assertRaisesRegex(ValueError, "entitlement", reopen, store, denied)
        store = copy(store)
        self.assertEqual(reopen(store, self.reports), (resumed, successor))
        self.assertEqual(store["slots"]["B"][-1][10], transfer.px4(note))
        store["slots"]["B"] = None
        store = copy(store)
        self.assertEqual(reopen(store, self.reports), (initial, record))
        self.assertEqual(store["slots"]["A"][-1][10], transfer.empty_local())
        self.assertEqual(store["objects"][record[3]], self.old)
        del store["objects"][RELEASE]
        self.assertRaisesRegex(ValueError, "base", reopen, store, self.reports)

    def test_private_snapshot_requires_successor_and_valid_destination_pin(self):
        cut, expected = capture(self.old)
        entries = [(notes.ICON, b"\1")]
        self.assertRaisesRegex(ValueError, "A1 must be empty", prepare, self.store, cut,
                               self.receipt, self.old, expected, self.reports,
                               private=transfer.px4(notes.fixture(entries, DESTINATION)))
        self.assertEqual(self.store, fresh())
        _, record = self.import_world()
        before = copy(self.store)
        cut, expected = capture(self.old, played=True)
        for bad in (notes.fixture(entries, transfer.SOURCE),
                    notes.fixture(entries, EDITED._replace(owner=transfer.SOURCE.owner)),
                    notes.fixture(entries, EDITED._replace(world=b"x" * 32)),
                    notes.fixture(entries, DESTINATION),
                    notes.fixture(entries, EDITED, notes.DA),
                    notes.fixture([(0, b"")], EDITED)):
            self.assertRaises(ValueError, prepare, self.store, cut, record[2], None,
                              expected, self.reports, private=transfer.px4(bad))
            self.assertEqual(self.store, before)

    def test_inbox_is_bounded_and_authenticated_before_the_parse(self):
        def refused(data, receipt, reason):
            with patch.object(json, "loads", side_effect=AssertionError("parsed")):
                self.assertRaisesRegex(ValueError, reason, install, self.store, data, receipt, self.reports)
            self.assertEqual(self.store, fresh())

        def digest(data):
            return sha256(data).hexdigest()

        self.assertEqual(digest(self.inbox), self.receipt)
        large = self.inbox.ljust(transfer.LIMIT + 1)
        refused(large, digest(large), "transfer size")
        deep = b"[" * (transfer.DEPTH + 1)
        refused(deep, digest(deep), "transfer nesting")
        for data in (self.inbox + b" ", self.inbox[:-1], b"[" * 100_000, b""):
            refused(data, self.receipt, "export receipt")
        padded = self.inbox + b" "
        self.assertRaisesRegex(ValueError, "noncanonical", install, self.store, padded,
                               digest(padded), self.reports)
        self.assertEqual(self.store, fresh())

    def test_carry_and_refuse_substitution_or_rights_loss(self):
        _, record = self.import_world()
        cut, expected = capture(self.old, played=True)
        prepare(self.store, cut, record[2], None, expected, self.reports)
        finish(self.store, self.reports)
        _, successor = reopen(self.store, self.reports)
        self.assertEqual(self.store["slots"]["B"][-1][10], transfer.empty_local())
        self.assertEqual(successor[2:5], record[2:5])
        self.assertNotEqual(record[1], successor[1])
        for mutation in ("incarnation", "seal", "bytes", "rights"):
            store, reports = copy(self.store), self.reports.copy()
            if mutation == "incarnation":
                store["incarnation"] = "another"
            elif mutation == "seal":
                store["records"][root(successor[:2])] = record
            elif mutation == "bytes":
                store["objects"][record[3]] = self.new
            else:
                reports[record[3]] = replace(reports[record[3]], authorized=frozenset())
            self.assertRaises(ValueError, reopen, store, reports)

    def test_reopen_refuses_an_unknown_journal_phase(self):
        self.import_world()
        for phase in ("", "00", 0, None, "COMMIT"):
            store = copy(self.store)
            store["journal"][0] = phase
            self.assertRaisesRegex(ValueError, "journal phase", reopen, store, self.reports)

    def test_release_must_be_a_string(self):
        for bad in ([], {}, [RELEASE], {RELEASE: 1}, None, 1):
            image, expected = json.loads(self.inbox)
            image[2][4][-1] = bad
            expected[2] = root(image[2])
            receipt = root([image, expected])
            approvals = {root(image[2]): transfer.reports([receipt, root(image[2])])}
            self.assertRaisesRegex(ValueError, "build release", install, self.store,
                                   encode([image, expected]), receipt, approvals)
            self.assertEqual(self.store, fresh())

    def test_independent_capture_before_intent(self):
        failures = [(i, root("different")) for i in (1, 2, 4, 5, 6)]
        failures += [(3, ["PermissionReset", 8, 42, 0]), (3, ["PermissionReset", 7, 42, 1])]
        for index, bad in failures:
            image, expected = json.loads(self.inbox)
            expected[index] = bad
            # Even with newly authenticated bytes, mismatches at either projection,
            # reset identity, physical binding or first use must precede PREPARE.
            receipt = root([image, expected])
            self.assertRaisesRegex(ValueError, "capture", install, self.store,
                                   encode([image, expected]), receipt, self.approvals(receipt))
            self.assertEqual(self.store, fresh())

    def test_local_fields_cannot_enter_an_authenticated_capture(self):
        private = transfer.px4(notes.fixture([(notes.ICON, b"\0\1")], transfer.SOURCE),
                               album=bytes(range(32)))
        image, expected = json.loads(self.inbox)
        source = transfer.seal_local(image[1], 17, private, transfer.SOURCE, notes.ML)
        public = transfer.project(source, 17, transfer.SOURCE, notes.ML)
        self.assertEqual(root(public), expected[1])
        self.assertEqual(encode([[image[0], public, self.old], expected]), self.inbox)
        for mutate in (
            lambda i, e: i.append(private),
            lambda i, e: i.__setitem__(1, source),
            lambda i, e: i[1][-1].insert(-1, private),
            lambda i, e: e.append(private),
            lambda i, e: e[3].append(private),
            lambda i, e: e[3].__setitem__(3, False),
        ):
            image, expected = json.loads(self.inbox)
            mutate(image, expected)
            expected[1] = root(image[1])
            receipt = root([image, expected])
            self.assertRaises(ValueError, install, self.store, encode([image, expected]),
                              receipt, self.approvals(receipt))
            self.assertEqual(self.store, fresh())


if __name__ == "__main__":
    unittest.main()
