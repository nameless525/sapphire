"""D30 control cuts and D23 journal projections. Design fixtures, no engine timing.

The enclosing manifest and local seal below stand in for the other dependencies
and SPSL framing. The nested journal bytes use the D23 layout and real BLAKE3.
"""
from dataclasses import dataclass, replace
from itertools import permutations, product
from pathlib import Path
from struct import pack
import sys
import unittest

if __package__:
    from .test_m7_handoff import short_root
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_handoff import short_root


def design(number):
    path, = Path(__file__).resolve().parents[1].glob(f"subsystems/*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8").replace("`", "")


def group_end(first, request, frozen, *, start=None, bases=(0,)):
    def cursor(value):
        if type(value) is not int or not 0 <= value < (1 << 64) - 1:
            raise ValueError("no exclusive control cursor")
        return value

    cursor(request)
    latest = max(map(cursor, frozen), default=None)
    if latest is None:  # solo
        return request
    cursor(first)
    last = max(request, latest)
    end = first-1 if last < first else cursor(first + ((last-first) | 3))
    # Omitting the epoch models the zero-priming control. With binding
    # evidence include the entire startup prefix and the tightest sender.
    origin = first if start is None else cursor(start)
    if (origin > first or (start is not None and request < origin)
            or type(bases) is not tuple or not 1 <= len(bases) <= 4
            or any(type(b) is not int or not 0 <= b < 1 << 32 for b in bases)):
        raise ValueError("epoch binding")
    if max(bases) + end - origin >= 1 << 32:
        raise ValueError("row sequence overflow")
    return end


OLD, TARGET = (10, 4), (12, 7)


def same_binding(value, expected):
    return type(value) is tuple and all(type(n) is int for n in value) and value == expected


class Transfer:
    """One owner. The wire binding survives a forced gameplay release."""

    def __init__(self, request, end, action="possess", *, expires=None):
        if (type(request) is not int or type(end) is not int
                or not 0 <= request <= end < 2**64 - 1 or action not in ("possess", "rewind")):
            raise ValueError("invalid control interval or request")
        # Exclusive absolute control deadline. The default covers this entire drain.
        self.expires = end + 1 if expires is None else expires
        if type(self.expires) is not int or not request < self.expires < 2**64:
            raise ValueError("invalid request expiry")
        self.request, self.end, self.action = request, end, action
        self.next, self.run, self.epoch = request, 9, 3
        self.recipient, self.target = OLD, TARGET
        self.withdrawn = self.exits = self.pending = self.held = False
        self.outcome = None
        self.effects, self.queued = [], []

    def execute(self, row, actor, *, forced=False, withdraw=False, carry=True):
        if (type(row) is not int or row != self.next or row > self.end or not same_binding(actor, OLD)
                or any(type(flag) is not bool for flag in (forced, withdraw, carry))):
            raise ValueError("wrong old prefix")
        self.next += 1
        self.withdrawn |= withdraw
        if withdraw or forced:
            self.exits = True  # an occupied body already spent its entry grant
        if forced:
            self.queued.clear()
            self.recipient = None
        if self.recipient:
            self.queued.append((row, actor))
            if carry:
                self.effects.extend(self.queued)
                self.queued.clear()
        if row == self.request:
            self.pending = True

    def decide(self, source, confirmed, *, restore=True):
        if (not same_binding(source, (self.run, self.epoch, self.request)) or not self.pending
                or type(confirmed) is not int or type(restore) is not bool):
            raise ValueError("stale operation")
        if self.next != self.end + 1 or confirmed != self.end:
            raise BlockingIOError
        self.pending = False
        if (confirmed >= self.expires or self.withdrawn or not same_binding(self.recipient, OLD)
                or not same_binding(self.target, TARGET) or not restore):
            self.outcome = "reject"
            return
        self.queued.clear()
        self.held = True  # suppress old presses until release
        if self.action == "rewind":
            self.run += 1
        else:
            self.epoch += 1
            self.recipient = TARGET
        self.outcome = self.action


class CutTests(unittest.TestCase):
    def test_complete_group_including_unequal_partially_sealed_leads(self):
        self.assertIn("J = c0 + 4g + 3", design(30))
        for delay, offset, lead in product((0, 14, 17), range(4), range(18)):
            first = 2**32 + 7 + delay
            request = first + 40 + offset
            frozen = [request, request + lead, request + lead // 2]
            end = group_end(first, request, reversed(frozen))
            self.assertEqual((end - first) % 4, 3)
            self.assertTrue(0 <= end - max(frozen) < 4)
            if offset == 0 and lead in (0, 17):
                self.assertEqual(end - request, 3 if not lead else 19)
        self.assertEqual(group_end(17, 13, (16, 16)), 16)

    def test_whole_group_and_successor_must_both_fit(self):
        maximum = (1 << 64) - 1
        self.assertEqual(group_end(maximum - 4, maximum - 4, [maximum - 2]), maximum - 1)
        self.assertRaises(ValueError, group_end, maximum - 3, maximum - 3, [maximum - 2])
        self.assertRaises(ValueError, group_end, 0, maximum, iter(()))
        self.assertRaises(ValueError, group_end, 0, 1, [None])
        self.assertRaises(ValueError, group_end, 0, 1, [-1, 2])
        self.assertEqual(group_end(0, 1, [(1 << 32) - 1]), (1 << 32) - 1)
        self.assertRaises(ValueError, group_end, 0, 1, [1 << 32])

    def test_never_redirect_sealed_controls_or_change_input_root(self):
        request = 42
        end = group_end(request, request, [request + 17, request + 3])
        sealed = [(i, OLD) for i in range(request, request + 18)]
        def root():
            return short_root(b"".join(pack("<QII", t, *a) for t, a in sealed))
        before = root()
        for action in ("possess", "rewind"):
            game = Transfer(request, end, action)
            source = (9, 3, request)
            for row in range(request, end + 1):
                self.assertRaises(BlockingIOError if game.pending else ValueError,
                                  game.decide, source, end)
                game.execute(*(sealed[row - request] if row <= sealed[-1][0] else (row, OLD)))
            self.assertRaises(BlockingIOError, game.decide, source, end - 1)
            game.decide(source, end)
            self.assertEqual(root(), before)
            self.assertEqual(game.effects, [(i, OLD) for i in range(request, end + 1)])
            self.assertEqual((game.run, game.epoch, game.recipient),
                             (9, 4, TARGET) if action == "possess" else (10, 3, OLD))
            self.assertRaises(ValueError, game.decide, source, end)

    def test_all_senders_must_fit_with_priming(self):
        start = (1 << 40)+5
        for lead in (0, 14, 17):
            first = start+lead
            for base in (0, 300, 2**32-32):
                for roster in ((base, 0), (0, 1, base, 7)):
                    group = (2**32-1-max(roster)-lead-3)//4
                    request = first + 4*group
                    self.assertEqual(group_end(first, request, [request+2], start=start,
                                               bases=roster), request+3)
                    self.assertRaises(ValueError, group_end, first, request, [request+4],
                                      start=start, bases=roster)
        for bad in ((), (0,)*5, (True,), (2**32,), (1.0,)):
            self.assertRaises(ValueError, group_end, first, first, [first], start=start, bases=bad)

    def test_recheck_after_drain_and_paused_urgent_releases(self):
        for failure in ("withdraw", "forced", "reused", "malformed", "restore", None):
            game = Transfer(17, 20, "rewind" if failure == "restore" else "possess")
            game.execute(17, OLD, carry=False)
            game.execute(18, OLD, forced=failure == "forced", carry=False)
            game.execute(19, OLD, withdraw=failure == "withdraw", carry=False)
            game.execute(20, OLD, carry=False)
            if failure == "reused":
                game.target = (TARGET[0], TARGET[1] + 1)
            if failure == "malformed":
                game.target = (TARGET[0], float(TARGET[1]))
            game.decide((9, 3, 17), 20, restore=failure != "restore")
            self.assertEqual(game.exits, failure in ("withdraw", "forced"))
            self.assertEqual(game.outcome, "reject" if failure else "possess")
            self.assertEqual(game.recipient, None if failure == "forced" else OLD if failure else TARGET)
            self.assertFalse(game.effects)
            self.assertEqual(game.held, not failure)
            self.assertEqual(len(game.queued), 0 if failure in (None, "forced") else 4)
            self.assertRaises(ValueError, game.decide, (9, 3, 17), 20)

    def test_solo_individual_control(self):
        for request in range(4):
            self.assertEqual(group_end(0, request, iter(())), request)
            game = Transfer(request, group_end(0, request, []))
            game.execute(request, OLD)
            game.decide((9, 3, request), request)
            self.assertEqual(game.recipient, TARGET)

    def test_paused_drain_obeys_the_exclusive_control_deadline(self):
        start = 2**32 - 2
        end = group_end(start, start, (start + 2,))
        for action, expiry, carry in product(("possess", "rewind"), range(start+1, end+2), (False, True)):
            game = Transfer(start, end, action, expires=expiry)
            for row in range(start, end+1):
                game.execute(row, OLD, carry=carry and row == end)
            source = 9, 3, start
            self.assertRaises(BlockingIOError, game.decide, source, end-1)
            game.decide(source, end)
            expired = expiry <= end
            self.assertEqual(game.outcome, "reject" if expired else action)
            self.assertEqual(len(game.effects), 4 if carry else 0)
            self.assertEqual(len(game.queued), 4 if expired and not carry else 0)
            self.assertRaises(ValueError, game.decide, source, end)

    def test_invalid_control_does_not_consume_a_pending_request(self):
        for expiry in (0, 1.0, True, 2**64):
            self.assertRaises(ValueError, Transfer, 0, 1, expires=expiry)
        game = Transfer(0, 1)
        game.execute(0, OLD, carry=False)
        self.assertRaises(ValueError, game.execute, True, OLD)
        self.assertRaises(ValueError, game.execute, 1, (10.0, 4))
        game.execute(1, OLD, carry=False)
        self.assertRaises(ValueError, game.decide, (9, 3, False), 1)
        self.assertRaises(ValueError, game.decide, (9, 3, 0), True)
        self.assertRaises(ValueError, game.decide, (9, 3, 0), 1, restore=1)
        self.assertEqual(len(game.queued), 2)
        game.decide((9, 3, 0), 1)
        self.assertEqual(game.outcome, "possess")


def framed(data):
    return pack("<I", len(data)) + data


@dataclass(frozen=True)
class Entry:
    npc: int
    key: bytes
    payload: bytes
    lifetime: int = 1
    kind: int = 4
    rev: int = 21
    state: int = 1

    def identity(self):
        return self.npc, self.lifetime, self.kind, self.key

    def encode(self):
        if self.state not in (0, 1) or (not self.state and self.payload):
            raise ValueError("state")
        return (pack("<QQH", self.npc, self.lifetime, self.kind) + framed(self.key)
                + pack("<QBQ", self.rev, self.state, len(self.payload)) + self.payload)


def header(count):
    return pack("<H", 1) + framed(b"world") + framed(b"branch") + pack("<I", count)


def capture(rows, generation):
    ordered = sorted(rows, key=Entry.identity)
    if len(set(r.identity() for r in ordered)) != len(ordered):
        raise ValueError("duplicate")
    data = header(len(ordered)) + b"".join(row.encode() for row in ordered)
    root = short_root(b"SO2" + pack("<HQ", 1, len(data)) + short_root(data))
    return data, root, short_root(pack("<Q", generation) + root)


def probe(entry, result, journal_header):
    """Use the verified SO2 prefix through count, even for a Section 5 inline entry."""
    return (pack("<QQQ", entry.npc, entry.lifetime, entry.rev)
            + short_root(b"Sapphire/SO2/Recall/1" + journal_header + entry.encode() + framed(result)))


class JournalTests(unittest.TestCase):
    def test_peer_only_autosaves_and_resealing(self):
        a = Entry(2, b"q", b"turn")
        b, c = replace(a, key=b"qa"), replace(a, npc=256)
        self.assertIn("39 B", design(23))
        self.assertEqual(len(a.encode()) - len(a.key) - len(a.payload), 39)
        expected, root, seal = capture([a, b, c], 1)
        self.assertEqual(expected, header(3) + a.encode() + b.encode() + c.encode())
        for new_gen, order in enumerate(permutations([a, b, c]), 2):
            # Only one peer rotates through every intermediate save.
            data, other, local = capture(order, new_gen)
            self.assertEqual((data, other), (expected, root))
            self.assertNotEqual(local, seal)
        for attr in (dict(rev=22), dict(npc=3), dict(lifetime=2), dict(payload=b"turn!")):
            self.assertNotEqual(capture([replace(a, **attr), b, c], 1)[1], root)
        self.assertRaises(ValueError, capture, [a, replace(a, rev=22)], 1)
        empty = replace(a, payload=b"")
        self.assertEqual(len({capture(rows, 1)[1] for rows in
                              ([], [empty], [replace(empty, state=0)])}), 3)

    def test_delayed_callback_and_mixed_closure(self):
        a = Entry(7, b"text", b"first")
        blob, root, _ = capture([a], 42)
        lease = dict(store=1, session=8, generation=42, slot=1, lease=3, request=4,
                     owner=a.identity(), rev=a.rev, root=root, checksum=short_root(blob))
        dirty, staged = True, []

        def stage(callback, data):
            if callback != lease or short_root(data) != lease["checksum"]:
                return None
            return callback.copy(), data

        def done(candidate):
            nonlocal dirty
            if candidate is None or candidate[0] != lease or not dirty:
                return
            staged.append(candidate[1])
            dirty = False  # matching durable DONE in this fixture

        pending = stage(lease, blob)
        self.assertIsNotNone(pending)
        lease.update(session=9, lease=4, request=5)  # same slot and save generation
        done(pending)  # reset after staging but before installation
        for field in ("session", "store", "generation", "request", "lease", "rev"):
            done(stage(dict(lease, **{field: lease[field] - 1}), blob))
        other, stale, _ = capture([replace(a, payload=b"other")], 42)
        done(stage(dict(lease, root=stale), blob))
        done(stage(lease, other))
        self.assertTrue(dirty)
        self.assertFalse(staged)
        current = stage(lease, blob)
        done(current)
        done(current)
        self.assertEqual(staged, [blob])
        self.assertFalse(dirty)

    def test_recall_uses_whole_journal_count_even_for_inline_memory(self):
        rows = [Entry(7, b"text", b"first"), Entry(8, b"text", b"second"),
                Entry(9, b"old", b"", state=0)]
        inline = Entry(20, b"turn", b"")  # Present, outside the journal closure.
        result = pack("<QQBbQ?", 4, 7, 1, -3, 9, True)
        receipts = set()
        for count in range(len(rows) + 1):
            captured = rows[:count]
            journal, _, _ = capture(captured, 42)
            prefix = journal[:len(header(count))]
            self.assertEqual(prefix, header(count))
            for entry in [inline] + [row for row in captured if row.state]:
                with self.subTest(count=count, npc=entry.npc):
                    permitted = result + entry.payload
                    receipt = probe(entry, permitted, prefix)
                    expected = (b"Sapphire/SO2/Recall/1" + header(count)
                                + entry.encode() + framed(permitted))
                    self.assertEqual(receipt, pack("<QQQ", entry.npc, entry.lifetime, entry.rev)
                                     + short_root(expected))
                    if entry == inline:
                        receipts.add(receipt)
        self.assertEqual(len(receipts), len(rows) + 1)

    def test_first_recall_revalidates_identity_and_policy(self):
        self.assertIn("Sapphire/SO2/Recall/1", design(23))
        memory = Entry(20, b"turn", b"hello")
        journal, _, _ = capture([memory], 42)
        prefix = journal[:len(header(1))]
        def recall(row, audience=4, speaker=7, privacy=1, appraisal=-3, policy=9, allowed=True):
            result = pack("<QQBbQ?", audience, speaker, privacy, appraisal, policy, allowed)
            return probe(row, result + (row.payload if allowed else b""), prefix)
        expected = recall(memory)
        self.assertEqual(len(expected), 56)
        for change in (dict(npc=21), dict(lifetime=2), dict(rev=22), dict(key=b"next")):
            self.assertNotEqual(recall(replace(memory, **change)), expected)
        for change in (dict(audience=5), dict(speaker=8), dict(privacy=0),
                       dict(appraisal=1), dict(policy=10), dict(allowed=False)):
            self.assertNotEqual(recall(memory, **change), expected)

        witnesses = {4, 5}
        warm = {viewer: recall(memory, audience=viewer) for viewer in witnesses}
        witnesses.remove(4)
        disclosed = {}
        for viewer, receipt in warm.items():
            live = recall(memory, audience=viewer, allowed=viewer in witnesses)
            if live == receipt and viewer in witnesses:
                disclosed[viewer] = memory.payload
        self.assertEqual(disclosed, {5: b"hello"})


if __name__ == "__main__":
    unittest.main()
