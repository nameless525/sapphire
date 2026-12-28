"""D40 H12 private pending-bank vectors. The independent agreed inputs are
fixtures, not credentials. No device, network or on-disk evidence is encoded.
"""
from itertools import product
from struct import Struct, pack
from typing import NamedTuple
import unittest

if __package__:
    from .test_m7_authority import A, B, LIVE, NW, SCOPE, commit
    from .test_m7_handoff import MAX64, require, short_root, sized
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_authority import A, B, LIVE, NW, SCOPE, commit
    from test_m7_handoff import MAX64, require, short_root, sized


PREFIX = Struct("<QQ")
ROW = Struct("<7QB7s32s32s")


def roots(scope, recipient):
    # Synthetic pinned schema for these two-party fixtures. Frame each UTF-8
    # field separately so concatenated clauses cannot impersonate a term.
    terms = pack("<5Q", scope.run, scope.branch, scope.revision, scope.policy,
                 scope.armed_control) + b"".join(
        sized(s.encode()) for s in (scope.mode, scope.action, *scope.terms))
    parties = pack("<5Q", scope.first, scope.first_gen, scope.second,
                   scope.second_gen, recipient)
    return short_root(b"H12/terms\0" + terms), short_root(b"H12/parties\0" + parties)


def encode(d):
    s = d.scope
    words = (d.permission_epoch, s.epoch, d.received_control, s.expires_control,
             s.proposal, d.sequence, d.modal)
    require(all(type(x) is int and 0 <= x <= MAX64 for x in words), "invalid word")
    require(type(d.slot) is int and 0 <= d.slot <= 3, "owner")
    return ROW.pack(*words, d.slot, bytes(7), *roots(s, d.recipient))


class Bank(NamedTuple):
    run: int = SCOPE.run
    generation: int = 1
    capacity: int = 32

    def successor(self):
        require(self.generation < MAX64, "bank generation exhausted")
        return self._replace(generation=self.generation + 1)

    def header(self, occupied):
        require(0 <= occupied < 1 << self.capacity, "occupancy")
        data = PREFIX.pack(self.run, self.generation)
        data += occupied.to_bytes((self.capacity + 7) // 8, "little")
        return data + bytes(-len(data) % 64)

    def check(self, session, d, now):
        s = d.scope
        words = (now, d.slot, d.sender, d.modal, d.recipient, d.permission_epoch, d.sequence,
                 d.received_control, s.run, s.branch, s.epoch, s.proposal, s.revision, s.policy,
                 s.first, s.first_gen, s.second, s.second_gen, s.armed_control, s.expires_control)
        require(all(type(x) is int and 0 <= x <= MAX64 for x in words),
                "identity")
        require(d.origin == "HardwareNative" and d.authenticated is True and
                d.confirmed is True and d.activated is True, "provenance")
        require(self.run == s.run and session.permission_epoch == d.permission_epoch,
                "run or permission epoch")
        require(s.armed_control <= d.received_control <= now < s.expires_control,
                "control window")
        require(d.recipient in (s.first, s.second) and d.sender == d.slot and
                (d.recipient, d.slot, d.modal) in session.bindings, "binding")
        used = dict(session.consumed)
        require(len(used) == len(session.consumed) and d.slot in used
                and d.sequence > used[d.slot], "consumed")

    def seal(self, session, entries):
        rows = [bytes(ROW.size)] * self.capacity
        occupied = 0
        seen = set()
        for index, d in entries:
            require(type(index) is int and 0 <= index < self.capacity
                    and not occupied >> index & 1, "credit")
            self.check(session, d, d.received_control)
            identity = d.slot, d.scope.epoch, d.permission_epoch, d.sequence
            require(identity not in seen, "duplicate")
            seen.add(identity)
            rows[index] = encode(d)
            occupied |= 1 << index
        return self.header(occupied) + b"".join(rows)

    def read(self, image, captured, index, agreed, session, now=90):
        """Resolve in the current bank against the original callback and
        authenticated control. A row cannot supply its own provenance.
        """
        require(type(captured) is Bank and all(type(x) is int for x in captured)
                and captured == self, "retired bank")
        start = len(self.header(0))
        require(len(image) == start + self.capacity * ROW.size, "extent")
        mask = int.from_bytes(image[PREFIX.size:start], "little")
        require(image[:start] == self.header(mask), "bank header")
        require(type(index) is int and 0 <= index < self.capacity and mask >> index & 1, "unoccupied")
        # Check the original binding before any coercion. Decoding a replacement
        # slot first would make True indistinguishable from integer slot one.
        self.check(session, agreed, now)
        offset = start + ROW.size * index
        require(image[offset:offset + ROW.size] == encode(agreed), "agreed control")
        return agreed


class PendingDecisionTests(unittest.TestCase):
    def test_d40_private_bank_layout(self):
        contract = " ".join(NW.partition("Pending decisions.")[2].partition("Peer trust.")[0].split())
        self.assertIn("(run, bank_generation)", contract)
        self.assertIn("128P + align64(16 + ceil(P/8))", contract)
        self.assertIn("permission_epoch, roster_epoch, received_control, expires_control, "
                      "proposal, decision_sequence, modal_instance", contract)

    def test_extent_sparse_occupancy_and_row_offsets(self):
        bank = Bank()
        image = bank.seal(LIVE, [(0, A), (31, B)])
        self.assertEqual((ROW.size, len(image), 16 * 64 * 8 + len(image)), (128, 4160, 12352))
        self.assertEqual(image[:64], pack("<QQI", SCOPE.run, 1, 0x80000001) + bytes(44))
        self.assertEqual(image[64:128], pack("<8Q", 7, 3, 85, 100, 110, 4, 71, 1))
        self.assertEqual(image[128:192], b"".join(roots(SCOPE, A.recipient)))
        self.assertEqual(image[192:-128], bytes(30 * 128))
        self.assertEqual(bank.read(image, bank, 31, B, LIVE), B)
        self.assertRaises(ValueError, bank.read, image, bank, 1, A, LIVE)
        for capacity, span in ((1, 64), (384, 64), (385, 128)):
            other = bank._replace(capacity=capacity)
            data = other.seal(LIVE, [(capacity-1, A)])
            self.assertEqual(len(data), span + 128 * capacity)
            self.assertEqual(other.read(data, other, capacity-1, A, LIVE), A)
        for entries in ([(32, A)], [(0, A), (0, B)], [(0, A), (1, A)]):
            self.assertRaises(ValueError, bank.seal, LIVE, entries)

    def test_reset_restore_reused_serials_and_delayed_callbacks(self):
        for epoch in (0, 7, (1 << 63) - 1, MAX64 - 1):
            bank = Bank(generation=1 << 40)
            old = tuple(d._replace(permission_epoch=epoch) for d in (A, B))
            session = LIVE._replace(permission_epoch=epoch, outcomes=(109,))
            image = bank.seal(session, enumerate(old))
            delayed = tuple(bank.read(image, bank, i, d, session) for i, d in enumerate(old))
            self.assertEqual(delayed, old)
            committed = commit(session, SCOPE, delayed)
            self.assertIsNotNone(committed)
            self.assertRaisesRegex(ValueError, "consumed", bank.read, image, bank, 0, old[0], committed)
            # Alternative path through a reset while both choices are pending.
            restored = session.reset()._replace(bindings=LIVE.bindings)
            current = bank.successor()
            fresh = tuple(d._replace(permission_epoch=epoch + 1) for d in old)
            clean = current.seal(restored, ())
            refilled = current.seal(restored, enumerate(fresh))
            for i, (stale, valid) in enumerate(zip(old, fresh)):
                self.assertEqual(encode(stale)[8:], encode(valid)[8:])
                self.assertEqual(encode(valid)[:8], pack("<Q", epoch + 1))
                self.assertNotEqual(encode(stale), encode(valid))
                self.assertRaises(ValueError, current.seal, restored, [(i, stale)])
                self.assertRaises(ValueError, current.read, clean, current, i, valid, restored)
                self.assertRaises(ValueError, current.read, refilled, bank, i, valid, restored)
                self.assertRaises(ValueError, current.read, image, current, i, valid, restored)
                # Even grafting old bytes onto a new header cannot promote them.
                graft = refilled[:64] + image[64:]
                for pin in (stale, valid):
                    self.assertRaises(ValueError, current.read, graft, current, i, pin, restored)
            decoded = tuple(current.read(refilled, current, i, d, restored)
                            for i, d in enumerate(fresh))
            self.assertEqual(decoded, fresh)
            # A callback can be delayed even after a successful read.
            for left, right in product((delayed, decoded), repeat=2):
                pair = (left[0], right[1])
                self.assertEqual(commit(restored, SCOPE, pair) is not None,
                                 left is decoded and right is decoded)
            self.assertEqual(commit(restored, SCOPE, decoded),
                             committed._replace(permission_epoch=epoch + 1))
        self.assertRaises(ValueError, bank._replace(generation=MAX64).successor)

    def test_one_bit_corruption_and_generation_only_replacement(self):
        bank = Bank(capacity=1)
        image = bank.seal(LIVE, [(0, A)])
        for bit in range(8 * len(image)):
            bad = bytearray(image)
            bad[bit // 8] ^= 1 << (bit % 8)
            self.assertRaises(ValueError, bank.read, bad, bank, 0, A, LIVE)
        for bad in (image[64:], image[:-1], image + b"\0"):
            self.assertRaises(ValueError, bank.read, bad, bank, 0, A, LIVE)
        current = bank.successor()
        copied = current.seal(LIVE, [(0, A)])
        self.assertEqual(copied[64:], image[64:])
        self.assertRaises(ValueError, current.read, copied, bank, 0, A, LIVE)
        self.assertRaises(ValueError, current.read, image, current, 0, A, LIVE)
        self.assertEqual(current.read(copied, current, 0, A, LIVE), A)

    def test_pinned_terms_recipient_and_provenance(self):
        bank = Bank()
        image = bank.seal(LIVE, [(0, A)])
        for name, value in SCOPE._asdict().items():
            other = value + 1 if type(value) is int else (
                ("uniont", "ransfer") if name == "terms" else value + "2")
            changed = A._replace(scope=SCOPE._replace(**{name: other}))
            self.assertNotEqual(encode(A), encode(changed), name)
            self.assertRaises(ValueError, bank.read, image, bank, 0, changed, LIVE)
        for pin in (A._replace(sender=3), A._replace(sender=True), A._replace(origin="Stage"),
                    A._replace(slot=True), A._replace(sequence=4.0), A._replace(received_control=85.0),
                    A._replace(activated=False),
                    A._replace(authenticated=False), A._replace(confirmed=False),
                    A._replace(recipient=B.recipient)):
            self.assertRaises(ValueError, bank.read, image, bank, 0, pin, LIVE)
        for now in (84, 100, 90.0):
            self.assertRaises(ValueError, bank.read, image, bank, 0, A, LIVE, now)
        for received in (79, 100):
            bad = A._replace(received_control=received)
            self.assertRaises(ValueError, bank.seal, LIVE, [(0, bad)])


if __name__ == "__main__":
    unittest.main()
