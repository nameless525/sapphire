"""Byte oracle for the split ML upload. No timing or GPU submission evidence.

Use --codec for the pinned 1.5.7 decoder. Fixture cooking, independent readback
and reference hashes are offline equipment. The gather worker borrows out1
only after all prior users retire. Keep the original gather bank, the single
decoder, immutable input lease and one private 4 MiB output through both cuts.
"""
from hashlib import sha256
from pathlib import Path
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_transfer as m
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_transfer as m


w, codec = m.w, m.codec
LEAF = w.LEAF
HALVES = (w.GROUP//2,)*w.GROUPS
SHIFTED = (*HALVES[:3], 15*m.MIB//8, *HALVES[4:])
# SHA-256 of the ordered SHAKE-256(ordinal byte, 4 MiB) outputs, calculated
# without frame, leaf, dictionary or destination layout information.
ROSTER_HASH = "7670df243c5f82b9e33506b52573fdebe04df1675449b533a6887895c0be80dc"


class Piece(NamedTuple):
    ordinal: int
    epoch: int
    frame: int
    start: int       # absolute destination byte range, end exclusive
    end: int


class Bank(NamedTuple):
    name: str
    extent: int
    epoch: int
    available: int
    through: int
    exclusive: bool


# Independent prior-user retirement and exclusive loan, held for all 16 groups.
SCRATCH = tuple(Bank(name, LEAF, 1, 0, w.GROUPS*w.PERIOD, True) for name in ("gather", "out1"))


def pieces(first=HALVES):
    """Only C at ordinal 3 permits a different first portion."""
    if (type(first) is not tuple or any(type(n) is not int for n in first)
            or first not in (HALVES, SHIFTED)):
        raise ValueError("unapproved split")
    return tuple((Piece(d.ordinal, d.epoch, 3*d.ordinal+1, d.start, d.start+n),
                  Piece(d.ordinal, d.epoch, 3*d.ordinal+2, d.start+n, d.end))
                 for d, n in zip(m.destinations(), first))


def _preflight(first, plan, transfer, source_releases, banks):
    wanted = pieces(first)
    if plan is None:
        plan = wanted
    if (type(plan) is not tuple or len(plan) != w.GROUPS
            or any(type(pair) is not tuple or len(pair) != 2 or
                   any(type(piece) is not Piece or any(type(x) is not int for x in piece)
                       for piece in pair) for pair in plan) or plan != wanted):
        raise ValueError("changed ordered partition")
    if (type(banks) is not tuple or len(banks) != 2
            or any(type(b) is not Bank or len(b) != len(Bank._fields) or type(b.name) is not str
                   or any(type(n) is not int for n in b[1:-1]) or b.exclusive is not True
                   or w.stream.CAPS.get(b.name) != LEAF for b in banks) or banks != SCRATCH):
        raise BufferError("unfunded scratch bank")
    if transfer is not None and (type(transfer) is not tuple or len(transfer) != 4):
        raise ValueError("missing transfer evidence")
    packets, cuts, service, pins = m.stream_fixture() if transfer is None else transfer
    m.qualify_stream(packets, cuts, service, pins, releases=source_releases)
    if (service.other_leaf_jobs or service.os_pending or service.stage != m.STAGE
            or service.upload != w.GROUP or service.destination != w.LOGICAL):
        raise BufferError("busy split stream")
    for packet in packets:
        _layout(packet)
    return packets, plan


def _layout(packet):
    codec.check(packet)
    if (len(packet.leaves) != len(codec.CUTS)
            or any(z != codec.HEADER+n for z, n in packet.sizes)):
        raise ValueError("expected one raw frame per gather")


def replay(packet, body, *, native=None):
    """Gather frame i before consuming i-1. Each bank has exactly one reader.

    All dependencies are represented in order. This simulates the two bank
    handoffs without inferring concurrent execution or a throughput floor.
    """
    _layout(packet)
    if type(body) is not bytes or len(body) != packet.stored:
        raise ValueError("immutable source extent")
    source = memoryview(body)
    whole = sha256()
    for leaf in w.stream.covered(packet, source, 0, packet.stored):
        whole.update(leaf)
    if whole.digest() != packet.stored_hash:
        raise ValueError("cold stored body")

    # These are two existing, disjoint, fully drained 64 KiB host extents.
    # Decode directly into the private output, never into out1 or staging.
    if any(w.stream.CAPS.get(name) != LEAF for name in ("gather", "out1")):
        raise BufferError("missing scratch bank")
    banks = (memoryview(bytearray(LEAF)), memoryview(bytearray(LEAF)))
    live = [None, None]
    output = bytearray(packet.decoded)
    writer = memoryview(output)
    digest = sha256()
    offset = 0

    def consume(index):
        nonlocal offset
        k = index % 2
        if live[k] != index:
            raise ValueError("unready gather")
        z, n = packet.sizes[index]
        with banks[k][:z] as frame, writer[offset:offset+n] as target:
            if frame[:codec.HEADER] != codec.header(n, False):
                raise ValueError("frame header")
            if native is None:
                target[:] = frame[codec.HEADER:]
            else:
                native(frame, target)
            digest.update(target)
        offset += n
        live[k] = None

    # An immutable pin keeps the unused suffix available without a third
    # scratch bank or another I/O request. Authenticate each leaf again.
    leaves = w.stream.covered(packet, source, 0, packet.stored)
    carry = source[:0]
    for i, (stored, _) in enumerate(packet.sizes):
        k = i % 2
        if live[k] is not None:
            raise BufferError("gather still in use")
        leaf = next(leaves, None)
        need = stored-len(carry)
        if (leaf is None or len(leaf) != min(LEAF, packet.stored-i*LEAF)
                or not 0 < need <= len(leaf)):
            raise ValueError("wrong leaf span")
        banks[k][:len(carry)] = carry
        banks[k][len(carry):stored] = leaf[:need]
        carry = leaf[need:]
        live[k] = i
        if i:
            consume(i-1)
    consume(len(packet.sizes)-1)
    if (carry or any(x is not None for x in live) or next(leaves, None) is not None
            or offset != packet.decoded or digest.digest() != packet.output_hash):
        raise ValueError("decoded group")
    return output


def _readback(destination, pair, portions, total):
    """Offline check over actual ordered bytes, independent of decoder pieces."""
    if type(portions) is not tuple or len(portions) != 2:
        raise ValueError("incomplete destination")
    cursor = destination.start
    digest = sha256()
    for piece, view in zip(pair, portions):
        if (piece.ordinal != destination.ordinal or piece.epoch != destination.epoch
                or piece.start != cursor or piece.end > destination.end
                or type(view) is not memoryview or view.ndim != 1 or view.format != "B"
                or not view.c_contiguous or view.nbytes != piece.end-piece.start):
            raise ValueError("wrong destination extent")
        cursor = piece.end
        digest.update(view)
        total.update(view)
    if cursor != destination.end or digest.digest() != destination.output_hash:
        raise ValueError("destination bytes")


def verify_all(*, first=HALVES, transfer=None, native=None, plan=None, source_releases=None,
               banks=SCRATCH):
    """Validate the entire roster before decoding group zero. No partial result."""
    packets, plan = _preflight(first, plan, transfer, source_releases, banks)
    total = sha256()
    for ordinal, (packet, pair, dest) in enumerate(zip(packets, plan, m.destinations())):
        expected, body, reference = codec.cook(ordinal)
        if packet != expected:
            raise ValueError("wrong source ordinal")
        decoded = replay(packet, body, native=native)
        if decoded != reference:
            raise ValueError("different decoded payload")
        view = memoryview(decoded)
        cut = first[ordinal]
        _readback(dest, pair, (view[:cut], view[cut:]), total)
        del view, decoded, body, reference
    if total.hexdigest() != ROSTER_HASH:
        raise ValueError("ordered stream digest")
    return dict(groups=len(packets), frames=sum(len(p.sizes) for p in packets),
                stored_bytes=sum(p.stored for p in packets), decoded_bytes=w.LOGICAL,
                scratch_bytes=2*LEAF, portions=2*len(plan), sha256=total.hexdigest())


def codec_trial():
    def check(native):
        for first in (HALVES, SHIFTED):
            print("libzstd 1.5.7", "first C bytes", first[3], verify_all(first=first, native=native))
    codec.native_trial(check)


class SplitPayload(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.packet, cls.body, cls.raw = codec.cook(0)

    def test_all_bytes_on_both_approved_partitions(self):
        from hashlib import shake_256
        direct = sha256()
        for i in range(16):
            direct.update(shake_256(bytes([i])).digest(4*m.MIB))
        expected = dict(groups=16, frames=1040, stored_bytes=67123424, decoded_bytes=67108864,
                        scratch_bytes=131072, portions=32, sha256=direct.hexdigest())
        for first in (HALVES, SHIFTED):
            self.assertEqual(verify_all(first=first), expected)
            for i, (left, right) in enumerate(pieces(first)):
                start = i*4*m.MIB
                size = 1966080 if first is SHIFTED and i == 3 else 2097152
                self.assertEqual(left, Piece(i, 1, 3*i+1, start, start+size))
                self.assertEqual(right, Piece(i, 1, 3*i+2, start+size, start+4*m.MIB))

    def test_whole_leaves_twice_alternating_live_banks_and_one_decoder(self):
        reads, sources, targets = [], [], []
        covered = w.stream.covered

        def observe(*args):
            for leaf in covered(*args):
                self.assertIs(leaf.obj, self.body)
                reads.append(len(leaf))
                yield leaf

        def decoder(frame, target):
            i = len(sources)
            # Gather i+1 before handing frame i to the serial decoder.
            self.assertEqual(len(reads), 65+min(i+2, 65))
            self.assertEqual(len(frame.obj), LEAF)
            self.assertEqual(len(target.obj), w.GROUP)
            self.assertEqual(bytes(frame[codec.HEADER:]), self.raw[i*65248:(i+1)*65248])
            sources.append(id(frame.obj))
            targets.append(id(target.obj))
            target[:] = frame[codec.HEADER:]

        with patch.object(w.stream, "covered", observe):
            decoded = replay(self.packet, self.body, native=decoder)
        self.assertEqual(reads, ([65536]*64+[910])*2)
        self.assertEqual(len(set(sources)), 2)
        self.assertEqual(sources, sources[:2]*32+sources[:1])
        self.assertEqual(targets, [id(decoded)]*65)
        self.assertEqual(decoded, codec.replay(self.packet, self.body))
        self.assertEqual(decoded, self.raw)

    def test_wrong_cold_body_leaf_reread_and_resigned_headers(self):
        packet, body = self.packet, self.body
        for bad in (bytearray(body), memoryview(body), body[:-1], body+b"x",
                    body[:-1]+bytes([body[-1]^1])):
            with self.assertRaises(ValueError):
                replay(packet, bad)
        with self.assertRaisesRegex(ValueError, "cold"):
            replay(packet._replace(stored_hash=bytes(32)), body)
        # Inject altered bytes on the *second* authenticated pass alone.
        covered = w.stream.covered
        calls = []

        def changed(p, source, start, size):
            if calls:
                source = memoryview(body[:-1]+bytes([body[-1]^1]))
            calls.append(start)
            return covered(p, source, start, size)

        with patch.object(w.stream, "covered", changed):
            with self.assertRaisesRegex(ValueError, "stored leaf"):
                replay(packet, body)
        self.assertEqual(calls, [0, 0])
        at = sum(s[0] for s in packet.sizes[:-1])+5
        bad = body[:at]+bytes([body[at]^1])+body[at+1:]
        leaves = tuple(sha256(bad[i:i+LEAF]).digest() for i in range(0, len(bad), LEAF))
        with self.assertRaisesRegex(ValueError, "frame header"):
            replay(packet._replace(leaves=leaves, stored_hash=sha256(bad).digest()), bad)
        patterned, compressed, _ = codec.cook(0, patterned=True)
        with self.assertRaisesRegex(ValueError, "raw frame"):
            replay(patterned, compressed)

    def test_damage_in_every_gather_is_detected_after_leaf_checks(self):
        for damaged in range(65):
            lanes = iter(range(65))

            def broken(frame, target):
                if next(lanes) == damaged:
                    frame[-1] ^= 1
                target[:] = frame[codec.HEADER:]

            with self.assertRaisesRegex(ValueError, "decoded group"):
                replay(self.packet, self.body, native=broken)

    def test_missing_reversed_duplicate_and_truncated_writes(self):
        from hashlib import shake_256
        for dest, pair in zip(m.destinations(), pieces()):
            view = memoryview(shake_256(bytes([dest.ordinal])).digest(4*m.MIB))
            a, b = view[:2*m.MIB], view[2*m.MIB:]
            for invalid in ((a,), (b, a), (a, a), (b, b), (a[:-1], b)):
                with self.assertRaises(ValueError):
                    _readback(dest, pair, invalid, sha256())
            _readback(dest, pair, (a, b), sha256())

    def test_all_partitions_and_scratch_precede_first_decode(self):
        plan = pieces()
        a, b = plan[-1]
        invalid = (plan[::-1], plan[:-1], (*plan[:-1], (b, a)),
                   *[(*plan[:-1], (a, b._replace(**change))) for change in
                     (dict(ordinal=14), dict(epoch=True), dict(frame=46),
                      dict(start=b.start-1), dict(end=b.end+1))])
        with patch.object(codec, "cook", side_effect=AssertionError("premature decode")):
            for bad in invalid:
                with self.assertRaises(ValueError):
                    verify_all(plan=bad)
            for first in (SHIFTED, (1966080, *HALVES[1:]), (2097152.0, *HALVES[1:])):
                with self.assertRaises(ValueError):
                    verify_all(first=first, plan=plan)
            for change in (dict(name="gather"), dict(extent=LEAF-1), dict(epoch=True),
                           dict(available=1), dict(through=1599999), dict(exclusive=1)):
                with self.assertRaisesRegex(BufferError, "scratch"):
                    verify_all(banks=(SCRATCH[0], SCRATCH[1]._replace(**change)))

    def test_terminal_receipt_and_publication_fail_before_group_zero(self):
        packets, cuts, service, pins = m.stream_fixture()
        releases = m.source_examples()
        with patch.object(codec, "cook", side_effect=AssertionError("premature decode")):
            for change in (dict(success=False), dict(epoch=2), dict(publish=1600001),
                           dict(last_reader=1600000), dict(remapped=1600000)):
                late = cuts[-1]._replace(**change)
                pin = pins[-1]._replace(receipt=late, through=late.last_reader)
                with self.assertRaises(BufferError):
                    verify_all(transfer=(packets, (*cuts[:-1], late), service, (*pins[:-1], pin)))
            for change in (dict(released=1600000), dict(worker=1500000), dict(last_reader=1599001)):
                with self.assertRaises(BufferError):
                    verify_all(source_releases=(*releases[:-1], releases[-1]._replace(**change)))
            for change in (dict(other_decoders=1), dict(os_pending=1), dict(other_leaf_jobs=1)):
                with self.assertRaises(BufferError):
                    verify_all(transfer=(packets, cuts, service._replace(**change), pins))
            with self.assertRaises(BufferError):
                verify_all(transfer=(packets, cuts, service, pins[:-1]))
            with self.assertRaises((BufferError, ValueError)):
                verify_all(transfer=(packets[::-1], cuts, service, pins))


if __name__ == "__main__":
    if sys.argv[1:] == ["--codec"]:
        codec_trial()
    else:
        unittest.main()
