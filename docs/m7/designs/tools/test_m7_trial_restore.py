"""D24/D40 private restore checks on a small owner graph, not engine or timing evidence.

The slot and lazy region stand in for SPSL and SRDL. The one-memory journal,
two-row alias map, recall probe and short BLAKE3 vectors use the design fixtures.
"""
from dataclasses import dataclass, replace
from pathlib import Path
from struct import Struct, pack
import sys
import unittest

if __package__:
    from .test_m7_disclosure import A, B, EMPTY, HEADER, OWNER, ROW, Projection
    from .test_m7_peer_cut import Entry, design, framed, header, probe, short_root
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_disclosure import A, B, EMPTY, HEADER, OWNER, ROW, Projection
    from test_m7_peer_cut import Entry, design, framed, header, probe, short_root


PAGE = 16_384
TURN = Entry(7, b"text", b"private")
REGION = b"lazy-venue-7"
STATE = Struct("<QQBBQQ")  # owner, revision, dependent scene, required exit, spent, committed
CUT = (7, 21, 1, 1, 55, 3)
INTERVALS = {A: 17}
JOURNAL_HEADER = header(1)
JOURNAL = JOURNAL_HEADER + TURN.encode()


@dataclass(frozen=True)
class Lease:
    store: int = 2
    save_gen: int = 6
    session: int = 7
    run: int = 12
    branch: int = 4
    request: int = 45
    staging: int = 3
    transaction: int = 15
    pair: tuple = (b"A5", b"B6")
    owner: int = TURN.npc
    revision: int = TURN.rev
    length: int = len(JOURNAL)
    journal_root: bytes = short_root(JOURNAL)

    def __post_init__(self):
        counters = (self.store, self.save_gen, self.session, self.run, self.branch, self.request,
                    self.staging, self.transaction, self.owner, self.revision, self.length)
        if (any(type(v) is not int or not 0 <= v < 1 << 64 for v in counters)
                or type(self.pair) is not tuple or len(self.pair) != 2
                or any(type(slot) is not bytes or not slot for slot in self.pair)
                or type(self.journal_root) is not bytes or len(self.journal_root) != 32):
            raise ValueError("invalid trial lease")


def seal(state, aliases, journal=JOURNAL, lazy=REGION, kind=b"SO2"):
    manifest = (kind + pack("<HQ", 1, len(journal)) + short_root(journal)
                + b"SRDL" + pack("<Q", len(lazy)) + short_root(lazy))
    body = STATE.pack(*state) + aliases + short_root(manifest)
    return body + short_root(body), journal, lazy


def decode(image):
    """Pure validation common to both destinations. Only one owner and key in this schema."""
    if not immutable_image(image):
        raise ValueError("expected a sealed immutable image")
    slot, journal, lazy = image
    if not journal or not lazy or len(slot) != STATE.size + HEADER.size + 2 * ROW.size + 64:
        raise ValueError("missing dependency")
    state = STATE.unpack_from(slot)
    aliases = slot[STATE.size:-64]
    if seal(state, aliases, journal, lazy) != image:
        raise ValueError("seal or dependency")
    npc, rev, scene, exit_due, _, _ = state
    if scene > 1 or exit_due > 1:
        raise ValueError("state")
    view = Projection()
    view.restore(aliases, INTERVALS)
    prefix = journal[:len(JOURNAL_HEADER)]
    if (prefix != JOURNAL_HEADER or len(journal) != len(JOURNAL)
            or lazy != b"lazy-venue-" + str(npc).encode()):
        raise ValueError("owner")
    memory = replace(TURN, npc=npc, rev=rev, payload=journal[-len(TURN.payload):])
    if journal != prefix + memory.encode():
        raise ValueError("reference")
    return state, view, memory, lazy, prefix


def trial(image):
    state, view, memory, lazy, prefix = decode(image)
    owner, rev, _, exit_due, spent, committed = state
    # Direct stream over a detached view. No live owner or effect destination.
    tail = view.save(INTERVALS) + memory.encode() + lazy
    before = STATE.pack(*state) + tail
    after = STATE.pack(owner, rev, 0, exit_due, spent, committed) + tail
    return before, after, probe(memory, b"denied", prefix)


def isolated_restore(image):
    """Construct the fixture world, run its reset and read via reconstructed indices."""
    state, view, memory, lazy, prefix = decode(image)
    npc, rev, scene, exit_due, spent, committed = state
    memories = {(memory.npc, memory.rev): memory}
    venues = {int(lazy.split(b"-")[-1]): lazy}
    timeline = {"scene": scene, "exit": exit_due, "spent": spent, "result": committed}

    def visit():
        return (STATE.pack(npc, rev, *timeline.values()) + view.save(INTERVALS)
                + memories[npc, rev].encode() + venues[npc])

    before = visit()
    timeline["scene"] = 0
    row = memories[npc, rev]
    return before, visit(), probe(row, row.payload if timeline["scene"] else b"denied", prefix)


def commitments(parts):
    return tuple(short_root(tag + framed(data))
                 for tag, data in zip((b"saved", b"reset", b"recall"), parts))


def immutable_image(image):
    return type(image) is tuple and len(image) == 3 and all(type(part) is bytes for part in image)


def prepare(image, expected, issued, callback, current, readback):
    if type(issued) is not Lease or type(callback) is not Lease or callback != issued:
        raise ValueError("stale callback")
    if commitments(trial(image)) != expected:
        raise ValueError("wrong projection")
    # Agreement between callbacks cannot amend the originally pinned owner
    # journal, even if a different image passes both projection checks.
    if (STATE.unpack_from(image[0])[:2] != (issued.owner, issued.revision)
            or len(image[1]) != issued.length or short_root(image[1]) != issued.journal_root):
        raise ValueError("stale source")
    if type(current) is not Lease or issued != current or not immutable_image(readback) or readback != image:
        raise ValueError("stale validation")
    return "PREPARE"


def reserve(projection, outputs, touched_input, available):
    """Separate, page-aligned physical leases in this pressure case."""
    for extent in (projection, *outputs, touched_input):
        if not 0 <= extent <= available:
            raise MemoryError
        padded = (extent + PAGE - 1) // PAGE * PAGE
        if padded > available:
            raise MemoryError
        available -= padded
    return available


class TrialRestoreTests(unittest.TestCase):
    def setUp(self):
        self.live = Projection()
        self.live.deliver([A, B], {A: 17, B: 18})
        # Independent capture visitor. B expired, but issuing the second token still counts.
        self.aliases = (HEADER.pack(OWNER, self.live.frontier, 4096, 2, 1, 1, bytes(8))
                        + b"".join(ROW.pack(*(row if INTERVALS.get(row[1]) == row[2] else EMPTY))
                                   for row in self.live.rows))
        self.image = seal(CUT, self.aliases)
        tail = self.aliases + TURN.encode() + REGION
        self.saved = STATE.pack(*CUT) + tail
        self.reset = STATE.pack(7, 21, 0, 1, 55, 3) + tail
        self.expected = commitments((self.saved, self.reset, probe(TURN, b"denied", JOURNAL_HEADER)))

    def test_two_projections_and_readback(self):
        lease = Lease()
        self.assertEqual(trial(self.image), isolated_restore(self.image))
        self.assertEqual(prepare(self.image, self.expected, lease, lease, lease, self.image),
                         "PREPARE")
        self.assertEqual((self.live.frontier, self.live.rows[1][1]), (2, B))
        self.assertIn("#trial-restore", design(40))
        self.assertIn("#owner-journal", design(24))

    def test_detect_normalization_reset_and_probe_errors_independently(self):
        lease = Lease()
        # A re-sealed slot with different progress has the same post-reset image.
        other = seal((7, 21, 0, 1, 55, 3), self.aliases)
        self.assertEqual(trial(other)[1:], trial(self.image)[1:])
        self.assertRaisesRegex(ValueError, "wrong projection", prepare,
                               other, self.expected, lease, lease, lease, other)
        for after, recall, prefix in ((self.saved, b"denied", JOURNAL_HEADER),
                                      (self.reset, TURN.payload, JOURNAL_HEADER),
                                      (self.reset, b"denied", header(2))):
            bad = commitments((self.saved, after, probe(TURN, recall, prefix)))
            self.assertRaisesRegex(ValueError, "wrong projection", prepare,
                                   self.image, bad, lease, lease, lease, self.image)

    def test_resealed_invalid_closures_and_post_seal_substitution(self):
        wrong = header(1) + replace(TURN, rev=22).encode()
        stale = self.aliases[:HEADER.size] + ROW.pack(8192, A, 16) + ROW.pack(*EMPTY)
        for bad in (seal(CUT, stale), seal(CUT, self.aliases, wrong),
                    seal(CUT, self.aliases, header(0)), seal(CUT, self.aliases, kind=b"SRDL"),
                    seal(CUT, self.aliases, lazy=b"lazy-venue-8"),
                    (self.image[0], JOURNAL, b""), (self.image[0], wrong, REGION)):
            for restore in (trial, isolated_restore):
                self.assertRaises(ValueError, restore, bad)

    def test_lease_and_exact_bytes_at_both_boundaries(self):
        lease = Lease()
        for field in vars(lease):
            different = {"pair": (b"A7", b"B6"), "journal_root": bytes(32)}.get(field, 100)
            new = replace(lease, **{field: different})
            for callback, install in ((new, lease), (lease, new)):
                self.assertRaisesRegex(ValueError, "stale", prepare, self.image,
                                       self.expected, lease, callback, install, self.image)
            if field in ("owner", "revision", "length", "journal_root"):
                self.assertRaisesRegex(ValueError, "stale source", prepare, self.image,
                                       self.expected, new, new, new, self.image)
        for i in range(3):
            changed = list(self.image)
            changed[i] += b"x"
            self.assertRaisesRegex(ValueError, "stale validation", prepare, self.image,
                                   self.expected, lease, lease, lease, tuple(changed))

    def test_no_absent_lease_or_mutable_substitute_even_when_equal(self):
        self.assertRaisesRegex(ValueError, "stale callback", prepare, self.image,
                               self.expected, None, None, None, self.image)
        lease = Lease()
        for value in (False, -1, 3.0, 1 << 64):
            self.assertRaises(ValueError, replace, lease, staging=value)
        self.assertRaises(ValueError, replace, lease, pair=(bytearray(b"A5"), b"B6"))
        for index in range(len(self.image)):
            changed = list(self.image)
            changed[index] = bytearray(changed[index])
            equal = tuple(changed)
            self.assertEqual(equal, self.image)
            self.assertRaisesRegex(ValueError, "immutable", prepare, equal, self.expected,
                                   lease, lease, lease, self.image)
            self.assertRaisesRegex(ValueError, "stale validation", prepare, self.image, self.expected,
                                   lease, lease, lease, equal)

    def test_parallel_buffers_and_local_failures(self):
        doc = design(24)
        self.assertEqual(65_536 - 57_344, 8192)
        for tier, pool3, pool5, cap, excess, workers in (
                ("ML", 109, 43, 144, 74, 4), ("MH", 115, 43, 144, 86, 4),
                ("DL", 427, 348, 512, 342, 4), ("DH", 427, 348, 512, 342, 8)):
            self.assertEqual(2 * pool3 - cap, excess)
            pages = pool3 + pool5 + 208 * 1024 // PAGE
            peak = pages * PAGE + workers * 65_536
            self.assertIn(f"| {tier} | {pages} | {workers} | {peak:,} |", doc)
            slot = 16 * 1024**2
            leases = (pages * PAGE, [65_536] * workers, slot)
            self.assertEqual(reserve(*leases, peak + slot), 0)
            self.assertRaises(MemoryError, reserve, *leases, peak + slot - 1)
            # A one-byte projection spill needs a full additional backing page.
            self.assertRaises(MemoryError, reserve, pages * PAGE + 1,
                              leases[1], slot, peak + slot + PAGE - 1)
        self.assertEqual(pages + 136, 924)


if __name__ == "__main__":
    unittest.main()
