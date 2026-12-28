"""ML alternate physical backlog, one 4 MiB dependency group at a time.

Synthetic capacity and service bounds, never a measured deadline. The source,
frame and output hashes below are fixture authentication. The oracle checks
the flow using literal and repeated-byte payloads with a test-only header.
It does not change EntryV7 or establish a shipping Zstd decoder result. See
stream_probe for independent evidence on the one-shot codec and dictionary.
"""
from hashlib import sha256
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_campaign_peak as ml, test_m7_stream_leases as stream
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_campaign_peak as ml
    import test_m7_stream_leases as stream


PAGE, MIB, LEAF = stream.PAGE, stream.MIB, stream.LEAF
LOGICAL = 64 * MIB
GROUP = 4 * MIB
SOURCE = 5 * MIB
# Keep all sixteen signed descriptions resident even when one group's frame
# list alone is hot. This also holds the proof hashes and per-update receipts.
BOOKS = 20 * PAGE
# Independent host, including a private segment-zero copy. No credit against
# either the permanent boot pages or a simultaneous 63-page stream.
HOST = stream.HOST + PAGE
WINDOW = HOST + SOURCE + GROUP
SAVING = LOGICAL - WINDOW
CUT = 65_248
MAX_FRAMES = 65
HEADER = Struct("<4I")
PERIOD = 100_000  # microseconds, one update every three ML 30 Hz displays
SUBMIT = 80_000   # fixed phase of the original upload
GROUPS = LOGICAL // GROUP


class FullRequired(BufferError):
    """This placement is unavailable. The original route still needs admission."""


class Packet(NamedTuple):
    stored: int
    decoded: int
    stored_hash: bytes
    output_hash: bytes
    leaves: tuple
    sizes: tuple  # ordered (stored bytes, decoded bytes) from authenticated index
    dictionary: int = stream.CONTENT
    max_window: int = LEAF
    independent: bool = True


def check(packet):
    _check_layout(packet, HEADER.size)


def _check_layout(packet, header_bytes):
    """Descriptor bounds shared by the fixture and single-block content trial."""
    if (type(packet) is not Packet or type(packet.sizes) is not tuple
            or type(packet.stored) is not int or type(packet.decoded) is not int
            or type(packet.dictionary) is not int or type(packet.independent) is not bool
            or type(packet.max_window) is not int or packet.max_window <= 0
            or min(packet.stored, packet.decoded) <= 0 or not packet.sizes
            or not stream.valid_digest(packet.stored_hash)
            or not stream.valid_digest(packet.output_hash)
            or type(packet.leaves) is not tuple
            or len(packet.leaves) != (packet.stored + LEAF - 1) // LEAF
            or not all(map(stream.valid_digest, packet.leaves))):
        raise ValueError("invalid signed extents")
    stored = decoded = 0
    for row in packet.sizes:
        if (type(row) is not tuple or len(row) != 2
                or any(type(n) is not int or n <= 0 for n in row)):
            raise ValueError("invalid frame extent")
        if row[0] not in (header_bytes + 1, header_bytes + row[1]):
            raise ValueError("impossible fixture payload")
        stored += row[0]
        decoded += row[1]
    if (stored, decoded) != (packet.stored, packet.decoded):
        raise ValueError("invalid frame totals")
    if (len(packet.sizes) > MAX_FRAMES or decoded > GROUP
            or any(z > LEAF or n > LEAF or n % 4 for z, n in packet.sizes)):
        raise FullRequired("indivisible group or unsupported framing")
    if (packet.dictionary != stream.CONTENT or not packet.independent
            or packet.max_window > LEAF):
        raise FullRequired("unsupported dictionary, history or window")


def read_group(packet, first, second):
    """Two bounded passes from an authenticated body region at offset zero.

    One serial leaf job. Decode into readable private backing, never into the
    staging mapping. A failure discards the entire private group. The caller
    must still check eligibility, dependencies, writer joins, fence and remap.
    """
    check(packet)

    def decode(gather, target):
        stored, decoded = len(gather), len(target)
        if stored <= HEADER.size:
            raise ValueError("short block")
        dictionary, size, window, kind = HEADER.unpack_from(gather)
        if size != decoded or not window:
            raise ValueError("content length or window")
        if dictionary != packet.dictionary or window > packet.max_window or kind not in (0, 1):
            raise FullRequired("unsupported codec profile")
        if stored != HEADER.size + (1 if kind else decoded):
            raise ValueError("payload extent")
        payload = gather[HEADER.size:stored]
        target[:] = bytes(payload) * decoded if kind else payload

    return _read_group(packet, first, second, decode)


def _read_group(packet, first, second, decode):
    """Authenticate both passes, then verify the complete private output."""
    first, second = stream.byte_view(first), stream.byte_view(second)
    if len(first) != packet.stored or len(second) != packet.stored:
        raise ValueError("short or trailing read")
    # An independently retained reread is an additional physical source,
    # even when its bytes match. A short view can pin a much larger mapping.
    owners = (first.obj,) if first.obj is second.obj else (first.obj, second.obj)
    charged = sum(ceil_div(memoryview(o).nbytes + stream.BODY_ORIGIN, PAGE)*PAGE
                  for o in owners)
    if charged + BOOKS > SOURCE:
        raise FullRequired("source backing")
    whole = sha256()
    for chunk in stream.covered(packet, first, 0, packet.stored):
        whole.update(chunk)
        del chunk
    if whole.digest() != packet.stored_hash:
        raise ValueError("stored blob")
    # Reauthenticate each leaf once, carrying the unconsumed suffix to the
    # next frame. A frame crossing a leaf boundary never rereads that leaf.
    leaves = stream.covered(packet, second, 0, packet.stored)
    piece = memoryview(b"")
    gather = memoryview(bytearray(LEAF))
    output = bytearray(packet.decoded)
    writer = memoryview(output)
    offset = 0
    for stored, decoded in packet.sizes:
        cursor = 0
        while cursor < stored:
            if not piece:
                piece = next(leaves)
            take = min(len(piece), stored - cursor)
            gather[cursor:cursor+take] = piece[:take]
            piece = piece[take:]
            cursor += take
        decode(gather[:stored], writer[offset:offset+decoded])
        offset += decoded
    if piece or offset != len(output) or stream.digest(output) != packet.output_hash:
        raise ValueError("decoded group")
    return output


class Service(NamedTuple):
    # Conservative end-to-end floors, bytes/second. Both reads include proof,
    # hashing and gather. Decode includes all frame setup, verification and copy
    # into the separately funded stage. Setup also pays queue and writer joins.
    read: int = 128 * MIB
    decode: int = 256 * MIB
    setup_us: int = 1000
    submit_us: int = 400
    stage: int = GROUP
    upload: int = GROUP
    destination: int = LOGICAL
    other_leaf_jobs: int = 0
    other_decoders: int = 0
    os_pending: int = 0
    # Simultaneously resident bytes beyond those already billed elsewhere.
    # Include page tails, read-ahead, cache and any prior unretired regions.
    mapped: int = 257 * PAGE
    cache: int = 0
    retained: int = 0


class Receipt(NamedTuple):
    ordinal: int
    first: int
    submitted: int
    fence: int
    remapped: int
    last_reader: int
    publish: int
    descriptor: Packet
    epoch: int = 1  # signed fixture device and dependency generation
    success: bool = True


def schedule(original):
    """Original fixed cuts and frozen descriptors, supplied independently."""
    if type(original) is not tuple or len(original) != GROUPS:
        raise ValueError("original group count")
    return tuple(Receipt(i, t, t+SUBMIT, t+90_000, t+95_000, t+99_000, t+PERIOD, original[i])
                 for i in range(GROUPS) for t in (i*PERIOD,))


def ceil_div(value, divisor):
    return -(-value // divisor)


def service_us(packet, service):
    check(packet)
    _check_resources(packet, service)
    return (2 * ceil_div(packet.stored * 1_000_000, service.read)
            + ceil_div(packet.decoded * 1_000_000, service.decode) + service.setup_us)


def _check_resources(packet, service):
    if type(service) is not Service or any(type(n) is not int or n < 0 for n in service):
        raise ValueError("invalid service evidence")
    if (not service.read or not service.decode or not 0 < service.submit_us <= 400
            or service.stage < packet.decoded or service.upload < packet.decoded
            or service.destination < LOGICAL or service.other_leaf_jobs >= 2
            or service.other_decoders or service.os_pending + LEAF >= MIB):
        raise FullRequired("insufficient lane or service")
    # No free cold reads. Explicitly bill at least one whole stored body,
    # including the part header. Two independently cached copies cost twice.
    extent = ceil_div(packet.stored + stream.BODY_ORIGIN, PAGE) * PAGE
    mapped, cache, retained = (ceil_div(n, PAGE) * PAGE for n in
                               (service.mapped, service.cache, service.retained))
    if max(mapped, cache) < extent or mapped + cache + retained + BOOKS > SOURCE:
        raise FullRequired("source backing")


def qualify(packets, receipts, service):
    """Prove a complete pre-priced sequence. Never insert a wait or drop a job.

    Input receipts are bounds for successful, current-generation joins only.
    A missing or failed receipt cannot release credit. Interrupted submissions
    retain their full charge through teardown under Stream's retirement rules.
    """
    return _check_schedule(packets, receipts, service, service_us)


def _check_schedule(packets, receipts, service, cost):
    if (type(packets) is not tuple or type(receipts) is not tuple
            or len(packets) != GROUPS or len(receipts) != GROUPS):
        raise FullRequired("missing work or receipt")
    durations = []
    for i, (packet, r) in enumerate(zip(packets, receipts)):
        duration = cost(packet, service)
        if packet.decoded != GROUP:
            raise FullRequired("changed logical workload")
        if (type(r) is not Receipt or any(type(n) is not int or n < 0 for n in r[:7])
                or r.descriptor is not packet or type(r.epoch) is not int
                or r.epoch != 1 or r.success is not True
                or (r.ordinal, r.first, r.submitted, r.publish) !=
                (i, i*PERIOD, i*PERIOD+SUBMIT, (i+1)*PERIOD)):
            raise FullRequired("changed schedule")
        if duration > r.submitted - r.first:
            raise FullRequired("worker deadline")
        if not (r.submitted + service.submit_us <= r.fence <= r.remapped <= r.publish
                and r.first + duration <= r.last_reader <= r.publish):
            raise FullRequired("undrained lease")
        durations.append(duration)
    return tuple(durations)


def quote(row, packets, receipts, service, *, full_resident):
    """Only a pre-allocation plan can replace the original full backing."""
    if (type(row) is not ml.Placement or type(full_resident) is not bool
            or any(type(v) is not type(expected) for v, expected in zip(row, ml.placements()[0]))
            or row not in ml.placements()):
        raise ValueError("expected original pressure control")
    if row.queue not in ("full", "both"):
        raise ValueError("no full queue here")
    qualify(packets, receipts, service)
    return row._replace(peak=row.peak + WINDOW - (0 if full_resident else LOGICAL))


def fixture(raw, *, repeat_tail=False):
    """Offline test input generation. Source, reference and archive are external."""
    body = bytearray()
    sizes = []
    for start in range(0, len(raw), CUT):
        block = raw[start:start+CUT]
        repeat = repeat_tail and len(block) < CUT
        if repeat and block != block[:1] * len(block):
            raise ValueError("fixture requires one repeated byte")
        payload = block[:1] if repeat else block
        body.extend(HEADER.pack(stream.CONTENT, len(block), len(block), repeat))
        body.extend(payload)
        sizes.append((HEADER.size + len(payload), len(block)))
    leaves = tuple(stream.digest(body[i:i+LEAF]) for i in range(0, len(body), LEAF))
    return bytes(body), Packet(len(body), len(raw), stream.digest(body),
                               stream.digest(raw), leaves, tuple(sizes))


class WindowQueue(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.raw = bytes(range(256)) * (GROUP // 256)
        cls.body, cls.packet = fixture(cls.raw)
        cls.groups = (cls.packet,) * GROUPS  # no deduction for repeated content
        cls.cuts = schedule(cls.groups)

    def test_complete_group_beyond_old_descriptor_limit(self):
        self.assertEqual((HOST, WINDOW, SAVING), (MIB, 10*MIB, 56_623_104))
        self.assertEqual((stream.CAPS["descriptors"] + PAGE) // 256, 128)
        self.assertLessEqual(GROUPS * (MAX_FRAMES*(256 + 32) + 512), BOOKS)
        self.assertEqual((len(self.packet.sizes), len(self.packet.leaves)), (65, 65))
        self.assertEqual(len(self.body), 4_195_344)
        self.assertEqual(read_group(self.packet, self.body, memoryview(self.body).cast("I")), self.raw)
        tail = GROUP % CUT
        raw = self.raw[:-tail] + b"X"*tail
        body, packet = fixture(raw, repeat_tail=True)
        self.assertLess(len(body), GROUP)
        mutable = bytearray(body)
        self.assertEqual(read_group(packet, mutable, mutable), raw)

    def test_no_partial_group_on_late_damage(self):
        # Two independent sources fit together for a smaller group.
        body, packet = fixture(self.raw[:MIB])
        bad = bytearray(body)
        bad[-1] ^= 1
        for first, second in ((body, bad), (bad, body), (body, body[:-1])):
            with self.assertRaises(ValueError):
                read_group(packet, first, second)
        with self.assertRaisesRegex(ValueError, "decoded"):
            read_group(self.packet._replace(output_hash=stream.digest(b"wrong")), self.body, self.body)
        with self.assertRaisesRegex(ValueError, "stored blob"):
            read_group(self.packet._replace(stored_hash=stream.digest(b"wrong")), self.body, self.body)

    def test_distinguish_invalid_from_unsupported(self):
        h = stream.digest(b"?")
        with self.assertRaisesRegex(ValueError, "impossible"):
            check(Packet(64, GROUP, h, h, (h,), ((1, LEAF),)*64))
        for value in (True, 0, 1.0, -1):
            with self.assertRaises(ValueError):
                check(self.packet._replace(stored=value))
        blob, packet = fixture(b"abcd")
        for fields, error in (((0, 4, 4, 0), FullRequired),
                              ((stream.CONTENT, 4, LEAF+1, 0), FullRequired),
                              ((stream.CONTENT, 8, 4, 0), ValueError),
                              ((stream.CONTENT, 4, 4, 1), ValueError)):
            alternate = HEADER.pack(*fields) + blob[HEADER.size:]
            h = stream.digest(alternate)
            with self.assertRaises(error):
                read_group(packet._replace(stored_hash=h, leaves=(h,)), alternate, alternate)
        for n in (GROUP + 4, 66*CUT):
            with self.assertRaises(FullRequired):
                check(fixture(bytes(n))[1])
        for change in (dict(dictionary=0), dict(independent=False), dict(max_window=2*MIB)):
            with self.assertRaises(FullRequired):
                qualify((self.packet._replace(**change),) + self.groups[1:], self.cuts, Service())

    def test_identical_launches_and_throughput(self):
        self.assertEqual(sum(g.decoded for g in self.groups), LOGICAL)
        self.assertEqual(qualify(self.groups, self.cuts, Service()), (79_141,)*GROUPS)
        self.assertEqual(qualify(self.groups, self.cuts, Service(setup_us=1859)), (SUBMIT,)*GROUPS)
        for options in (dict(setup_us=1860), dict(read=127*MIB, decode=250*MIB),
                        dict(read=64*MIB), dict(decode=128*MIB)):
            with self.assertRaisesRegex(FullRequired, "deadline"):
                qualify(self.groups, self.cuts, Service(**options))
        for options in (dict(submit_us=401), dict(upload=GROUP-4), dict(stage=GROUP-4),
                        dict(destination=LOGICAL-1), dict(other_leaf_jobs=2),
                        dict(other_decoders=1), dict(os_pending=MIB-LEAF)):
            with self.assertRaisesRegex(FullRequired, "lane"):
                qualify(self.groups, self.cuts, Service(**options))
        with self.assertRaises(ValueError):
            qualify(self.groups, self.cuts, Service(read=float("inf")))

    def test_source_mapping_cache_and_retiring_pages(self):
        for options in (dict(mapped=0, cache=257*PAGE), dict(retained=43*PAGE),
                        dict(other_leaf_jobs=1, os_pending=MIB-LEAF-1)):
            self.assertEqual(service_us(self.packet, Service(**options)), 79_141)
        for options in (dict(mapped=0), dict(mapped=GROUP), dict(cache=257*PAGE),
                        dict(retained=43*PAGE+1), dict(mapped=64*MIB)):
            with self.assertRaisesRegex(FullRequired, "source"):
                service_us(self.packet, Service(**options))
        with self.assertRaisesRegex(FullRequired, "source"):
            read_group(self.packet, self.body, bytearray(self.body))
        long_view = memoryview(self.body + bytes(MIB))[:len(self.body)]
        with self.assertRaisesRegex(FullRequired, "source"):
            read_group(self.packet, long_view, long_view)

    def test_no_forced_release_or_rescheduling(self):
        for r in (self.cuts[1], self.cuts[0]._replace(remapped=None),
                  self.cuts[0]._replace(epoch=2), self.cuts[0]._replace(success=False),
                  self.cuts[0]._replace(fence=79_999),
                  self.cuts[0]._replace(remapped=PERIOD+1),
                  self.cuts[0]._replace(last_reader=PERIOD+1),
                  self.cuts[0]._replace(submitted=SUBMIT+1),
                  self.cuts[0]._replace(publish=PERIOD+1)):
            with self.assertRaises(FullRequired):
                qualify(self.groups, (r,) + self.cuts[1:], Service())
        with self.assertRaises(FullRequired):
            qualify(self.groups, self.cuts[:-1], Service())

    def test_distinct_groups_replay_in_original_order(self):
        # Keep the input files and reference bytes in the test harness.
        # The runtime owns one window. The original release history is fixed
        # independently of the service quote and every descriptor is pinned.
        def source(i):
            return bytes([i])*GROUP
        original = tuple(fixture(source(i), repeat_tail=bool(i & 1))[1] for i in range(GROUPS))
        receipts = schedule(original)
        qualify(original, receipts, Service())
        with self.assertRaisesRegex(FullRequired, "changed schedule"):
            qualify(original[::-1], receipts, Service())
        with self.assertRaisesRegex(FullRequired, "changed schedule"):
            qualify((original[0]._replace(),) + original[1:], receipts, Service())
        total = 0
        for i, packet in enumerate(original):
            body, _ = fixture(source(i), repeat_tail=bool(i & 1))
            out = read_group(packet, body, body)
            self.assertEqual(out, source(i))
            total += len(out)
            del body, out
        self.assertEqual(total, LOGICAL)

    def test_original_full_and_both_backing_remain_independent(self):
        for queue in ("full", "both"):
            rows = [r for r in ml.placements() if r.queue == queue and r.tier_ok and r.geometry_ok]
            self.assertEqual(len(rows), 24)
            def peak(r, live):
                return quote(r, self.groups, self.cuts, Service(), full_resident=live)
            self.assertEqual(sum(r.comfortable for r in rows), 0)
            self.assertEqual(sum(peak(r, False).comfortable for r in rows), 4)
            for r in rows:
                self.assertEqual(peak(r, True).peak, r.peak + WINDOW)
                self.assertEqual(peak(r, False).peak, r.peak - SAVING)
        with self.assertRaises(ValueError):
            quote(ml.placements()[0], self.groups, self.cuts, Service(), full_resident=False)


if __name__ == "__main__":
    unittest.main()
