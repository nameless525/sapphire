"""ML bounded campaign streaming. Logical leases, no codec or device measurements.

SHA-256 stands in for fixture authentication. Geometry uses GPU-ready raw bytes.
The ordinary non-boot part starts its body at byte 256. Per-frame digests are
oracle data only and leave EntryV7 unchanged. The signed base dictionaries stay
pinned. The pack, trusted metadata, staging and final buffers are external owners.
Python objects are test instrumentation. Native allocation needs a trace.
"""

from collections import namedtuple
from dataclasses import dataclass, replace
from hashlib import sha256
from itertools import count
from pathlib import Path
import unittest
from unittest.mock import patch


PAGE = 16_384
LEAF = 4 * PAGE
MIB = 64 * PAGE
BODY_ORIGIN = 256
CONTENT = 0x53415032
DIGEST_BYTES = sha256().digest_size
CAPS = dict(leaf0=LEAF, out0=LEAF, leaf1=LEAF, out1=LEAF, gather=LEAF,
            dctx=8*PAGE, history=LEAF, seg0=LEAF, ddict1=LEAF, ddict2=LEAF,
            proof_hash=3*PAGE, descriptors=64*256, drop_ring=PAGE, fd=32*64,
            heads=76*16, mask=16, slots=2*192, records=2*4096, controls=4528,
            stack=8*PAGE, os_io_padding=5*PAGE)
HOST = sum(CAPS.values())
# Conditional raw-only placement after all codec users drain. Keep segment 0,
# both I/O pairs and the entire existing 256 KiB slab charge. The source
# mapping remains a separate pinned owner in either profile.
RAW_CAPS = dict(CAPS, gather=0, dctx=0, history=0, ddict1=0, ddict2=0)
RAW_HOST = sum(RAW_CAPS.values())
MAX_GENERATION = (1 << 64) - 1
_reservations = count(1)  # Unique across replacement queues in the same epoch.


@dataclass(frozen=True)
class Frame:
    stored: int
    decoded: int
    digest: bytes
    window: int = 0
    dictionary: int = 0
    independent: bool = True
    prefix: int = 0

    def validate(self, *, synthetic_content=False):
        if (not all(type(n) is int for n in (self.stored, self.decoded, self.prefix,
                                              self.dictionary, self.window))
                or self.independent is not True
                or not 0 < self.stored <= LEAF or not 0 < self.decoded <= LEAF
                or self.decoded % 4 or self.prefix):
            raise ValueError("unsupported frame")
        if synthetic_content:
            if not 0 < self.window <= LEAF or self.dictionary != CONTENT:
                raise ValueError("unsupported content frame")
        elif self.window or self.dictionary or self.stored != self.decoded:
            raise ValueError("unsupported frame")


@dataclass(frozen=True)
class Entry:
    # Body-relative range under a pinned part. One complete dependent update.
    offset: int
    size: int
    digest: bytes
    leaves: tuple
    frames: tuple
    dependencies: tuple


# The input dataclasses can be reinitialized even when frozen. Verify and
# retain the same tuple records across the two passes, including each frame.
_Frame = namedtuple("_Frame", Frame.__annotations__)
_Entry = namedtuple("_Entry", Entry.__annotations__)


def snapshot(entry):
    if type(entry) is not Entry:
        raise ValueError("entry")
    row = _Entry(entry.offset, entry.size, entry.digest, entry.leaves,
                 entry.frames, entry.dependencies)
    if type(row.frames) is not tuple or not 0 < len(row.frames) <= 64:
        raise ValueError("entry")
    frames = []
    for f in row.frames:
        if type(f) is not Frame:
            raise ValueError("unsupported frame")
        frames.append(_Frame(f.stored, f.decoded, f.digest, f.window, f.dictionary,
                             f.independent, f.prefix))
    return row._replace(frames=tuple(frames))


def digest(data):
    return sha256(data).digest()


def valid_digest(value):
    return type(value) is bytes and len(value) == DIGEST_BYTES


def valid_dependencies(rows):
    return type(rows) is tuple and all(
        type(row) is tuple and len(row) == 2 and type(row[0]) is str and row[0]
        and type(row[1]) is int and 0 <= row[1] <= MAX_GENERATION for row in rows)


def byte_view(data):
    # Frame lengths and part bounds are always in bytes, even for typed views.
    if type(data) not in (bytes, bytearray, memoryview) or not memoryview(data).c_contiguous:
        raise ValueError("invalid byte extent")
    return memoryview(data).cast("B")


def covered(entry, body, start, size, *, retained=None):
    """Authenticate whole intersected leaves including a short final leaf."""
    end = start + size
    for i in range(start // LEAF, (end - 1) // LEAF + 1):
        base = i * LEAF
        if retained and retained[0] == i:
            # One already authenticated slice, kept by this serial worker
            # for this reservation only. A hit performs no backing reread.
            leaf = retained[1]
        else:
            leaf = body[base:base + LEAF]
            # A readonly view can still have a mutable owner. Pin a private leaf
            # before hashing if the mapping itself is not immutable.
            if type(leaf.obj) is not bytes:
                leaf = memoryview(bytes(leaf))
            if i >= len(entry.leaves) or digest(leaf) != entry.leaves[i]:
                raise ValueError("stored leaf")
            if retained is not None:
                retained[:] = i, leaf
        yield leaf[max(start - base, 0):end - base]


class _MappedSink:
    """The queue owns the mapping. Callbacks receive no public buffer export."""
    def __init__(self, backing):
        self._view = memoryview(backing)

    def __len__(self):
        return len(self._view)

    def _write(self, span, piece):
        self._view[span] = piece

    def _release(self):
        self._view.release()


class Stream:
    """One mapped buffer, two I/O slots and a serial gather/decode worker."""

    def __init__(self):
        self.epoch = self.serial = 0
        self.phase = "idle"
        self.visible = b"old"

    def admit(self, entry, body, ready, *, host=HOST, demand=..., raw_only=False,
              stage=4*MIB, upload=4*MIB, destination=4*MIB):
        if self.phase != "idle":
            raise BufferError("busy or dependencies")
        if self.epoch is None:
            raise BufferError("device generation exhausted")
        caps = RAW_CAPS if raw_only is True else CAPS
        if demand is ...:
            demand = caps
        if (type(raw_only) is not bool or any(type(x) is not int for x in (host, stage, upload, destination))
                or host < sum(caps.values()) or type(demand) is not dict or demand.keys() != caps.keys() or
                any(type(demand[k]) is not int or not 0 <= demand[k] <= n for k, n in caps.items())):
            raise BufferError("host")
        body = byte_view(body)
        if raw_only and type(body.obj) is not bytes:
            raise BufferError("immutable raw source required")
        entry = snapshot(entry)
        if (type(entry.offset) is not int or type(entry.size) is not int
                or type(entry.leaves) is not tuple or not valid_dependencies(entry.dependencies)
                or entry.offset < 0 or entry.offset % 64
                or entry.offset + entry.size > len(body) or len(body) + BODY_ORIGIN > 128*MIB
                or len(entry.leaves) != (len(body) + LEAF - 1) // LEAF
                or not valid_digest(entry.digest) or not all(map(valid_digest, entry.leaves))):
            raise ValueError("entry")
        if not valid_dependencies(ready) or ready != entry.dependencies:
            raise BufferError("busy or dependencies")
        total = 0
        offsets = []
        for f in entry.frames:
            if not valid_digest(f.digest):
                raise ValueError("unsupported frame")
            Frame.validate(f)
            offsets.append(total)
            total += f.decoded
        if total != entry.size:  # Frame.validate requires equal raw extents.
            raise ValueError("entry")
        # One mapped buffer view starting at zero. No texture pitch in this trial.
        if total > min(stage, upload, destination, 4*MIB):
            raise BufferError("external credit")
        stored = sha256()
        for piece in covered(entry, body, entry.offset, entry.size):
            stored.update(piece)
            del piece
        if stored.digest() != entry.digest:
            raise ValueError("whole blob")
        serial = next(_reservations)
        if serial > MAX_GENERATION:
            raise BufferError("reservation exhausted")
        backing = bytearray(total)
        mapping = _MappedSink(backing)
        self.serial = serial
        self.token = (self.epoch, self.serial)
        self.entry = entry
        self.raw_pin = body.obj if raw_only else None
        # Start pass two cold. Only a full contiguous view proves the same
        # origin across callbacks. Equal-length subviews may slide in one pin.
        # A shared leaf exists iff an interior frame boundary is unaligned.
        # Keep aligned reads on the independent path, even on a raw lease.
        self._retained = ([] if raw_only and len(body) == len(body.obj) and
                          any((entry.offset + off) % LEAF for off in offsets[1:]) else None)
        self.offsets = tuple(offsets)
        self.body_size = len(body)
        self.pending = set()
        self.active = None
        self.issued = self.written = 0
        self._buffer = backing
        self.stage = mapping
        self.destination = None
        self.phase = "reading"
        self.cancelled = False
        return self.token

    def owns(self, token):
        return (self.phase != "idle" and type(token) is tuple and len(token) == 2
                and all(type(i) is int for i in token) and token == self.token)

    def check(self, token, phase):
        if self.phase != phase or not self.owns(token):
            raise BufferError("stale completion")

    def issue(self):
        if (self.phase != "reading" or self.cancelled or len(self.pending) == 2
                or self.issued == len(self.entry.frames)):
            raise BufferError("backpressure")
        i = self.issued
        self.pending.add(i)
        self.issued += 1
        return self.token, i

    def complete(self, job, body, decode=bytes):
        """Terminal I/O callback, including a cancellation acknowledgement."""
        if type(job) is not tuple or len(job) != 2:
            raise BufferError("stale job")
        token, i = job
        self.check(token, "reading")
        if type(i) is not int or i not in self.pending or self.active is not None:
            raise BufferError("stale job or busy worker")
        self.active = i
        try:
            if self.cancelled:
                return
            body = byte_view(body)
            if body.obj is self._buffer:
                raise ValueError("write-only staging alias")
            if self.raw_pin is not None and (body.obj is not self.raw_pin or decode is not bytes):
                raise ValueError("raw lease requires pinned input and direct copy")
            if len(body) != self.body_size:
                raise ValueError("changed part extent")
            f = self.entry.frames[i]
            dst = self.offsets[i]
            pieces = covered(self.entry, body, self.entry.offset + dst, f.stored,
                             retained=self._retained)
            if decode is bytes and type(body.obj) is bytes:
                # At most two slices of the pinned immutable part. Authenticate
                # both before writing even the first byte to the mapped sink.
                chunks = tuple(pieces)
            else:
                # One leaf slot and one gather buffer. The callback receives
                # only the frozen frame. Never stage a mutable callback result.
                gathered = bytearray(f.stored)
                cursor = 0
                for piece in pieces:
                    memoryview(gathered)[cursor:cursor + len(piece)] = piece
                    cursor += len(piece)
                    del piece  # return this job's sole leaf before the refill
                if cursor != f.stored:
                    raise ValueError("short read")
                if decode is not bytes:
                    gathered = bytes(gathered)
                    result = byte_view(decode(memoryview(gathered)))
                    if result.obj is self._buffer:
                        raise ValueError("write-only staging alias")
                    if result != gathered:
                        raise ValueError("decoded frame")
                chunks = (gathered,)
            check = sha256()
            for piece in chunks:
                check.update(piece)
            if sum(map(len, chunks)) != f.decoded or check.digest() != f.digest:
                raise ValueError("decoded frame")
            self.check(token, "reading")
            if self.cancelled or token[0] != self.epoch:
                return
            for piece in chunks:
                self.stage._write(slice(dst, dst + len(piece)), piece)
                dst += len(piece)
            self.written += f.decoded
        except Exception:
            self.cancelled = True
            raise
        finally:
            self.active = None
            self.pending.remove(i)

    def submit(self, ready):
        if (self.phase != "reading" or self.pending or self.cancelled
                or self.written != len(self._buffer) or self.issued != len(self.entry.frames)
                or not valid_dependencies(ready) or ready != self.entry.dependencies):
            raise BufferError("incomplete update")
        self.stage._release()
        self.stage = None
        # Model the GPU copy from unmapped backing into the preflighted destination.
        try:
            self.destination = bytes(self._buffer)
        except Exception:
            # An uncertain submission cannot be retried on an unmapped view.
            self.phase = "quarantined"
            raise
        self.phase = "submitted"

    def fence(self, token):
        self.check(token, "submitted")
        self.phase = "remapping"

    def remap(self, token, ready, success=True):
        self.check(token, "remapping")
        if success is not True or self.epoch != token[0]:
            self.phase = "quarantined"
            return
        if not self.cancelled and valid_dependencies(ready) and ready == self.entry.dependencies:
            self.visible = self.destination
        self._release()

    def cancel(self, token, lost=False):
        if type(lost) is not bool or not self.owns(token):
            raise BufferError("stale cancellation")
        self.cancelled = True
        if lost and token[0] == self.epoch:
            # Retire pending callbacks at the final epoch without ever
            # handing out an alias of an earlier device generation.
            self.epoch = self.epoch + 1 if self.epoch < MAX_GENERATION else None

    def drained(self, token):
        """Explicit teardown receipt after last reader, DMA and callback."""
        if (not self.owns(token) or self.pending or
                not (self.phase == "quarantined" or
                     self.phase == "reading" and self.cancelled or token[0] != self.epoch)):
            raise BufferError("still leased")
        self._release()

    def _release(self):
        if self.stage is not None:
            self.stage._release()
        self.raw_pin = None
        self._retained = None
        self.stage = self._buffer = self.destination = self.entry = self.offsets = None
        self.phase = "idle"


def ordered_frames(size, origin):
    """64 contiguous raw frames with an independently hashed complete part."""
    parts = tuple(bytes([i]) * size for i in range(64))
    raw = b"".join(parts)
    body = bytes(origin) + raw
    leaves = tuple(digest(body[k:k+LEAF]) for k in range(0, len(body), LEAF))
    frames = tuple(Frame(size, size, digest(p)) for p in parts)
    return Entry(origin, len(raw), digest(raw), leaves, frames, ()), body


class StreamLeaseTests(unittest.TestCase):
    def setUp(self):
        self.stream = Stream()
        self.ready = (("mesh", 3), ("material", 9))
        self.parts = (bytes(range(256))*256, b"next"*64, b"tail")
        self.raw = b"".join(self.parts)
        self.body = bytes(LEAF - 64) + self.raw
        leaves = tuple(digest(self.body[i:i + LEAF]) for i in range(0, len(self.body), LEAF))
        frames = tuple(Frame(len(p), len(p), digest(p)) for p in self.parts)
        self.entry = Entry(LEAF - 64, len(self.raw), digest(self.raw), leaves, frames, self.ready)

    def begin(self, **kw):
        return self.stream.admit(self.entry, self.body, self.ready, **kw)

    def test_exhausted_device_drains_and_never_reuses_either_counter(self):
        s = self.stream
        s.epoch = MAX_GENERATION
        with patch(__name__ + "._reservations", count(MAX_GENERATION)):
            token = self.begin(raw_only=True)
            job = s.issue()
            s.cancel(token, lost=True)
            with self.assertRaises(BufferError):
                s.drained(token)
            s.complete(job, None)
            s.drained(token)
            with self.assertRaisesRegex(BufferError, "device generation"):
                self.begin()
            other = Stream()
            with self.assertRaisesRegex(BufferError, "reservation"):
                other.admit(self.entry, self.body, self.ready)
            self.assertEqual((other.phase, other.serial), ("idle", 0))
        self.assertFalse(valid_dependencies((("mesh", 1 << 64),)))

    def test_all_backing_reserved_even_at_idle(self):
        self.assertEqual(HOST, 63 * PAGE)
        self.assertEqual(HOST, 1_032_192)
        self.assertEqual(64*MIB - HOST, 66_076_672)
        self.assertLess(HOST, MIB)
        for name, n in CAPS.items():
            with self.subTest(name=name), self.assertRaises(BufferError):
                self.begin(demand={**CAPS, name: n + 1})
        for name in ("host", "stage", "upload", "destination"):
            with self.assertRaises(BufferError):
                self.begin(**{name: (HOST if name == "host" else len(self.raw)) - 1})
        self.assertEqual(self.stream.serial, 0)

    def test_raw_profile_preserves_fixed_charges_and_declines_overlap(self):
        # Only after a drain. Physical overlap with even one codec client
        # needs its backing restored before that client can be admitted.
        self.assertEqual(RAW_HOST, 39 * PAGE)
        self.assertEqual(HOST - RAW_HOST, 393_216)
        self.assertEqual(sum(RAW_CAPS[k] for k in ("leaf0", "leaf1", "out0", "out1")), 16*PAGE)
        self.assertEqual(RAW_CAPS["seg0"], LEAF)
        for options in (dict(host=RAW_HOST), dict(raw_only=1),
                        dict(raw_only=True, host=RAW_HOST-1)):
            with self.assertRaisesRegex(BufferError, "host"):
                self.begin(**options)
        for k in ("gather", "dctx", "history", "ddict1", "ddict2"):
            with self.subTest(k=k), self.assertRaisesRegex(BufferError, "host"):
                self.begin(raw_only=True, host=RAW_HOST, demand={**RAW_CAPS, k: 1})
        mutable = bytearray(self.body)
        for data in (mutable, memoryview(mutable).toreadonly()):
            with self.assertRaisesRegex(BufferError, "immutable"):
                self.stream.admit(self.entry, data, self.ready, raw_only=True, host=RAW_HOST)
        self.assertEqual(self.stream.serial, 0)

    def test_raw_pin_survives_reordered_reads_until_retirement(self):
        s = self.stream
        for success in (False, True):
            token = self.begin(raw_only=True, host=RAW_HOST)
            first, second = s.issue(), s.issue()
            s.complete(second, self.body)
            s.complete(s.issue(), self.body)
            s.complete(first, memoryview(self.body).cast("I"))
            s.submit(self.ready)
            s.fence(token)
            self.assertIs(s.raw_pin, self.body)
            s.remap(token, self.ready, success)
            if not success:
                self.assertIs(s.raw_pin, self.body)
                self.assertEqual(s.visible, b"old")
                with self.assertRaises(BufferError):
                    self.begin()
                s.drained(token)
            self.assertIsNone(s.raw_pin)
        self.assertEqual(s.visible, self.raw)

    def test_raw_profile_never_refills_from_an_unpriced_source_or_gather(self):
        s = self.stream
        for source, decode in ((bytes(bytearray(self.body)), bytes),
                               (memoryview(bytearray(self.body)).toreadonly(), bytes),
                               (self.body, lambda data: self.fail("unfunded decoder"))):
            token = self.begin(raw_only=True, host=RAW_HOST)
            a, b = s.issue(), s.issue()
            with self.assertRaisesRegex(ValueError, "raw lease"):
                s.complete(a, source, decode)
            self.assertEqual(s.written, 0)
            with self.assertRaises(BufferError):
                s.drained(token)
            s.complete(b, None)
            s.drained(token)
            self.assertIsNone(s.raw_pin)

    def test_second_pass_retains_only_the_last_verified_raw_leaf(self):
        # Two independently authenticated passes. Count leaf digest calls
        # separately from the unchanged whole-entry and frame oracles.
        for size, origin, reference, trial in ((1024, 0, 65, 2),
                                               (LEAF, 0, 128, 128),
                                               (LEAF, 64, 193, 130)):
            entry, body = ordered_frames(size, origin)
            for mode, expected in ((False, reference), (True, trial)):
                s = Stream()
                with patch(__name__ + ".digest", wraps=digest) as hashed:
                    token = s.admit(entry, body, (), raw_only=mode)
                    self.assertEqual(s._retained is not None, mode and reference > trial)
                    self.assertEqual(hashed.call_count, len(entry.leaves))
                    for i in range(64):
                        s.complete(s.issue(), memoryview(body).cast("I") if i % 2 else body)
                    self.assertEqual(hashed.call_count, expected)
                s.submit(())
                s.fence(token)
                s.remap(token, ())
                self.assertIsNone(s._retained)
                self.assertEqual(s.visible, body[origin:])

    def test_shifted_subview_and_late_bad_frame_cannot_reuse_a_leaf_proof(self):
        body = b"goodmore!"
        raw = memoryview(body)[:8]
        entry = Entry(0, 8, digest(raw), (digest(raw),),
                      (Frame(4, 4, digest(raw[:4])), Frame(4, 4, digest(raw[4:]))), ())
        s = self.stream
        token = s.admit(entry, raw, (), raw_only=True)
        s.complete(s.issue(), raw)
        with self.assertRaisesRegex(ValueError, "stored leaf"):
            s.complete(s.issue(), memoryview(body)[1:])
        s.drained(token)
        entry = replace(entry, frames=(entry.frames[0],) * 2)
        raw = bytes(raw)
        token = s.admit(entry, raw, (), raw_only=True)
        s.complete(s.issue(), raw)
        with self.assertRaisesRegex(ValueError, "decoded frame"):
            s.complete(s.issue(), raw)
        self.assertEqual(s.written, 4)
        self.assertEqual(s.visible, b"old")
        s.drained(token)
        self.assertIsNone(s._retained)

    def test_same_epoch_replacement_cannot_consume_old_callbacks(self):
        s = self.stream
        old = Stream()
        stale = old.admit(self.entry, self.body, self.ready)
        token = self.begin()
        a, b = old.issue(), s.issue()
        self.assertNotEqual(stale, token)
        with self.assertRaises(BufferError):
            s.complete(a, self.body)
        with self.assertRaises(BufferError):
            old.cancel(token)
        old.cancel(stale, lost=True)
        old.cancel(stale, lost=True)
        self.assertEqual(old.epoch, stale[0] + 1)
        old.complete(a, None)
        old.drained(stale)
        s.complete(b, self.body)
        for _ in range(2):
            s.complete(s.issue(), self.body)
        s.submit(self.ready)
        with self.assertRaises(BufferError):
            s.fence(stale)
        s.fence(token)
        with self.assertRaises(BufferError):
            s.remap(stale, self.ready)
        s.remap(token, self.ready)
        self.assertEqual(s.visible, self.raw)

    def test_staging_cannot_supply_input_even_if_zeroes_authenticate(self):
        s = self.stream
        raw = bytes(4)
        h = digest(raw)
        entry = Entry(0, 4, h, (h,), (Frame(4, 4, h),), ())
        for callback in (False, True):
            token = s.admit(entry, raw, ())
            # Simulate a bad external alias of this private allocation.
            alias = memoryview(s._buffer).cast("I").toreadonly()
            with self.assertRaisesRegex(ValueError, "write-only staging"):
                if callback:
                    s.complete(s.issue(), raw, lambda data: alias)
                else:
                    s.complete(s.issue(), alias)
            alias.release()
            self.assertEqual(s.written, 0)
            s.drained(token)

    def test_callback_cannot_overwrite_prior_verified_frame_via_mapping(self):
        s = self.stream
        token = self.begin()
        s.complete(s.issue(), self.body)

        def decode(data):
            with self.assertRaises(TypeError):
                s.stage[:4] = b"else"
            with self.assertRaises(TypeError):
                memoryview(s.stage)
            return data

        s.complete(s.issue(), self.body, decode)
        s.complete(s.issue(), self.body)
        s.submit(self.ready)
        s.fence(token)
        s.remap(token, self.ready)
        self.assertEqual(s.visible, self.raw)

    def test_uncertain_copy_quarantines_unmapped_buffer_until_teardown(self):
        s = self.stream
        token = self.begin(raw_only=True, host=RAW_HOST)
        for _ in self.parts:
            s.complete(s.issue(), self.body)
        with patch(__name__ + ".bytes", side_effect=MemoryError, create=True):
            with self.assertRaises(MemoryError):
                s.submit(self.ready)
        self.assertEqual(s.phase, "quarantined")
        self.assertIsNone(s.stage)
        self.assertIs(s.raw_pin, self.body)
        self.assertEqual(s.visible, b"old")
        with self.assertRaises(BufferError):
            s.submit(self.ready)
        with self.assertRaises(BufferError):
            self.begin()
        s.drained(token)
        with self.assertRaises(BufferError):
            s.drained(token)
        self.assertIsNone(s._buffer)
        self.assertIsNone(s.raw_pin)

    def test_synthetic_content_codec_separate_from_geometry(self):
        receipt = (Path(__file__).parent / "stream_probe" / "arm64.txt").read_text()
        self.assertIn("ddict=27352,27352  dctx=95968", receipt)
        for name, used in (("ddict1", 27_352), ("ddict2", 27_352), ("dctx", 95_968)):
            self.assertLessEqual(used, CAPS[name])
        self.assertIn("65536/65550 rejected", receipt)
        self.assertIn("65248/65262", receipt)
        control = Frame(65_262, 65_248, b"", 65_248, CONTENT)
        control.validate(synthetic_content=True)
        self.assertEqual(64 * control.decoded, 4_175_872)
        with self.assertRaises(ValueError):
            control.validate()
        for change in (dict(stored=65_550, decoded=LEAF), dict(decoded=65_250),
                       dict(dictionary=0x53415031), dict(window=0), dict(window=LEAF+1),
                       dict(window=1 << 21), dict(prefix=1), dict(independent=False)):
            with self.assertRaises(ValueError):
                replace(control, **change).validate(synthetic_content=True)

    def test_invalid_sizes_and_mutable_index_do_not_issue_a_ticket(self):
        for bad in (float("nan"), float("inf"), True, 65536.0):
            for key in ("host", "stage", "upload", "destination"):
                with self.assertRaises(BufferError):
                    self.begin(**{key: bad})
            with self.assertRaises(BufferError):
                self.begin(demand={**CAPS, "dctx": bad})
            with self.assertRaises(ValueError):
                replace(self.entry.frames[0], decoded=bad, stored=bad).validate()
        for key in ("frames", "leaves", "dependencies"):
            entry = replace(self.entry, **{key: list(getattr(self.entry, key))})
            with self.assertRaises(ValueError):
                self.stream.admit(entry, self.body, entry.dependencies)
        e = self.entry
        mutable = replace(e.frames[0], digest=bytearray(e.frames[0].digest))
        for change in (dict(digest=bytearray(e.digest)),
                       dict(frames=(mutable,) + e.frames[1:]),
                       dict(leaves=tuple(map(bytearray, e.leaves))),
                       dict(dependencies=tuple(map(list, self.ready)))):
            entry = replace(e, **change)
            with self.assertRaises(ValueError):
                self.stream.admit(entry, self.body, entry.dependencies)
        self.assertEqual(self.stream.serial, 0)

    def test_callback_and_dependency_receipts_require_exact_types(self):
        s = self.stream
        stale = (("mesh", 3.0), ("material", 9))
        with self.assertRaises(BufferError):
            s.admit(self.entry, self.body, stale)
        token = self.begin()
        first = s.issue()
        with self.assertRaises(BufferError):
            s.complete(list(first), self.body)
        with self.assertRaises(BufferError):
            s.cancel(token, lost="false")
        for alias in ((False, True), (0, 1.0)):
            with self.assertRaises(BufferError):
                s.complete((alias, first[1]), self.body)
            with self.assertRaises(BufferError):
                s.cancel(alias)
        s.complete(first, self.body)
        for _ in range(2):
            s.complete(s.issue(), self.body)
        with self.assertRaises(BufferError):
            s.submit(stale)
        s.submit(self.ready)
        with self.assertRaises(BufferError):
            s.fence((0, True))
        s.fence(token)
        with self.assertRaises(BufferError):
            s.remap((False, 1), self.ready)
        s.remap(token, stale)
        self.assertEqual(s.visible, b"old")

        token = self.submitted()
        s.fence(token)
        s.remap(token, self.ready, success="failed")
        self.assertEqual(s.phase, "quarantined")
        with self.assertRaises(BufferError):
            s.drained((False, 2))
        self.assertEqual(s.visible, b"old")
        s.drained(token)

    def test_reinitializing_entry_cannot_retarget_an_admitted_read(self):
        def entry_for(raw):
            h = digest(raw)
            return Entry(0, 4, h, (h,), (Frame(4, 4, h),), self.ready)

        s = self.stream
        entry = entry_for(b"good")
        token = s.admit(entry, b"good", self.ready)
        entry.__init__(**vars(entry_for(b"else")))
        with self.assertRaisesRegex(ValueError, "stored leaf"):
            s.complete(s.issue(), b"else")
        with self.assertRaises(BufferError):
            s.submit(self.ready)
        s.drained(token)
        self.assertEqual(s.visible, b"old")

    def test_frame_and_dependency_snapshot_survives_through_remap(self):
        s = self.stream
        token = self.begin()
        self.entry.frames[0].__init__(4, 4, digest(b"else"))
        for _ in self.parts:
            s.complete(s.issue(), self.body)
        s.submit(self.ready)
        s.fence(token)
        self.entry.__init__(**vars(replace(self.entry, dependencies=())))
        s.remap(token, self.ready)
        self.assertEqual(s.visible, self.raw)

    def test_reject_before_admission(self):
        frames = self.entry.frames
        for change in (dict(stored=65_550), dict(decoded=LEAF+4), dict(decoded=0),
                       dict(window=1 << 21), dict(window=LEAF+1), dict(prefix=1),
                       dict(independent=False), dict(dictionary=CONTENT), dict(decoded=4)):
            bad = replace(frames[1], **change)
            entry = replace(self.entry, frames=(bad,), size=bad.stored)
            with self.assertRaisesRegex(ValueError, "unsupported frame"):
                self.stream.admit(entry, self.body, self.ready)
        proofs = self.entry.leaves
        for change in (dict(frames=frames[-1:]*65, size=260), dict(size=1),
                       dict(leaves=proofs[:-1]), dict(leaves=proofs + proofs[-1:]),
                       dict(offset=1), dict(digest=digest(b"other"))):
            with self.assertRaises(ValueError):
                self.stream.admit(replace(self.entry, **change), self.body, self.ready)
        with self.assertRaises(BufferError):
            self.stream.admit(self.entry, self.body, self.ready[:1])
        self.assertEqual(self.stream.serial, 0)

    def submitted(self):
        s = self.stream
        token = self.begin()
        first, second = s.issue(), s.issue()
        with self.assertRaises(BufferError):
            s.issue()
        s.complete(second, self.body)
        with self.assertRaises(BufferError):
            s.complete(second, self.body)
        s.complete(s.issue(), self.body)
        with self.assertRaises(BufferError):
            s.submit(self.ready)
        s.complete(first, self.body)
        with self.assertRaises(BufferError):
            s.submit(self.ready[:1])
        view = s.stage
        s.submit(self.ready)
        self.assertIsNone(s.stage)
        with self.assertRaises(ValueError):
            view._write(slice(0, 4), bytes(4))
        return token

    def test_order_and_atomic_publication(self):
        s = self.stream
        token = self.submitted()
        with self.assertRaises(BufferError):
            s.remap(token, self.ready)
        s.fence(token)
        with self.assertRaises(BufferError):
            self.begin()
        self.assertEqual(s.visible, b"old")
        # A fresh write-only mapping need not preserve a single submitted byte.
        s._buffer = bytearray(len(self.raw))
        replacement = s.stage = _MappedSink(s._buffer)
        destination = s.destination
        s.remap(token, self.ready)
        with self.assertRaises(ValueError):
            len(replacement)
        self.assertIs(s.visible, destination)
        self.assertEqual(s.visible, self.raw)
        self.begin()
        job = s.issue()
        with self.assertRaises(BufferError):
            s.complete((token, 0), self.body)
        with self.assertRaises(BufferError):
            s.cancel(token)
        s.cancel(s.token)
        with self.assertRaises(BufferError):
            s.drained(s.token)
        s.complete(job, None)
        s.drained(s.token)
        self.assertEqual(s.visible, self.raw)

    def test_cancel_during_worker_retains_lease(self):
        s = self.stream
        for lost in (False, True):
            token = self.begin()
            job = s.issue()

            def cancel_inside_worker(data):
                with self.assertRaises(BufferError):
                    s.complete(job, self.body)
                s.cancel(token, lost=lost)
                with self.assertRaises(BufferError):
                    s.drained(token)
                with self.assertRaises(BufferError):
                    self.begin()
                return bytes(data)

            s.complete(job, self.body, cancel_inside_worker)
            self.assertEqual(s.written, 0)
            self.assertEqual(s.visible, b"old")
            s.drained(token)

    def test_worker_rejects_concurrent_sibling_without_losing_it(self):
        s = self.stream
        token = self.begin()
        a, b = s.issue(), s.issue()

        def nested(data):
            with self.assertRaises(BufferError):
                s.complete(b, self.body)
            with self.assertRaises(BufferError):
                s.issue()
            return bytes(data)

        s.complete(a, self.body, nested)
        s.complete(b, self.body)
        s.cancel(token)
        s.drained(token)

    def test_full_group_one_staging_view(self):
        parts = tuple(bytes([i])*LEAF for i in range(64))
        raw = b"".join(parts)
        frames = tuple(Frame(LEAF, LEAF, digest(p)) for p in parts)
        entry = Entry(0, len(raw), digest(raw), tuple(map(digest, parts)), frames, self.ready)
        s = self.stream
        for raw_only, host in ((False, HOST), (True, RAW_HOST)):
            token = s.admit(entry, raw, self.ready, raw_only=raw_only, host=host)
            for _ in range(32):
                first, second = s.issue(), s.issue()
                s.complete(second, raw)
                s.complete(first, raw)
            self.assertEqual(len(s.stage), 4*MIB)
            s.submit(self.ready)
            s.fence(token)
            s.remap(token, self.ready)
            self.assertEqual(s.visible, raw)

    def test_straddling_raw_frame_authenticates_before_first_write(self):
        class Sink:
            def __init__(self, view):
                self.view = view
                self.writes = []

            def _write(self, span, body):
                self.writes.append((span.start, span.stop))
                self.view._write(span, body)

            def _release(self):
                self.view._release()

        s = self.stream
        for mutable, damaged in ((False, True), (True, True), (False, False), (True, False)):
            token = self.begin()
            sink = Sink(s.stage)
            s.stage = sink
            source = bytearray(self.body)
            if damaged:
                source[LEAF + 1] ^= 1
            data = memoryview(source).toreadonly() if mutable else bytes(source)
            if damaged:
                with self.assertRaisesRegex(ValueError, "stored leaf"):
                    s.complete(s.issue(), data)
                self.assertFalse(sink.writes)
                self.assertEqual(s.written, 0)
            else:
                s.complete(s.issue(), data)
                self.assertEqual(sink.writes, [(0, LEAF)] if mutable else [(0, 64), (64, LEAF)])
                source[LEAF + 1] ^= 1
                for _ in range(2):
                    s.complete(s.issue(), self.body)
                s.submit(self.ready)
                s.fence(token)
                s.remap(token, self.ready)
                self.assertEqual(s.visible, self.raw)
                continue
            s.drained(token)

    def test_verified_mutable_leaf_is_stable_until_consumed(self):
        source = bytearray(self.body)
        pieces = covered(self.entry, memoryview(source).toreadonly(), self.entry.offset, LEAF)
        first = next(pieces)
        source[self.entry.offset] ^= 1
        self.assertEqual(first, self.raw[:64])
        # A change to a not-yet-read leaf must still invalidate its proof.
        source[2*LEAF - 1] ^= 1  # outside this frame but inside its second leaf
        with self.assertRaisesRegex(ValueError, "stored leaf"):
            next(pieces)

    def test_corruption_cancels_siblings(self):
        for body, decode in ((b"X" + self.body[1:], bytes), (self.body[:2*LEAF-1], bytes),
                             (self.body, lambda data: data[:-1]),
                             (self.body, lambda data: bytes(len(data)))):
            token = self.begin()
            a, b = self.stream.issue(), self.stream.issue()
            with self.assertRaises(ValueError):
                self.stream.complete(a, body, decode)
            with self.assertRaises(BufferError):
                self.begin()
            self.stream.complete(b, None)
            self.stream.drained(token)
            self.assertEqual(self.stream.visible, b"old")

    def test_raw_route_rejects_a_transformed_frame_with_a_matching_oracle(self):
        s = self.stream
        changed = bytes(LEAF)
        frame = replace(self.entry.frames[0], digest=digest(changed))
        entry = replace(self.entry, frames=(frame,) + self.entry.frames[1:])

        def transform_in_place(data):
            if isinstance(data.obj, bytearray):
                data.obj[:] = changed
            return data

        for decode in (lambda data: changed, transform_in_place):
            token = s.admit(entry, self.body, self.ready)
            with self.assertRaisesRegex(ValueError, "decoded frame"):
                s.complete(s.issue(), self.body, decode)
            self.assertEqual(s.written, 0)
            self.assertEqual(s.visible, b"old")
            s.drained(token)

    def test_typed_source_cannot_expand_a_leaf_or_resize_a_pinned_part(self):
        s = self.stream
        raw = bytes(LEAF * 4)
        wide = memoryview(raw).cast("I")
        frame = Frame(LEAF, LEAF, digest(raw[:LEAF]))
        invalid = Entry(0, LEAF, digest(raw), (digest(raw),), (frame,), ())
        with self.assertRaises(ValueError):
            s.admit(invalid, wide, ())
        entry = replace(invalid, digest=frame.digest, leaves=(frame.digest,) * 4)
        token = s.admit(entry, wide, ())
        s.complete(s.issue(), wide)
        self.assertEqual(s.written, LEAF)
        s.cancel(token)
        s.drained(token)
        token = s.admit(entry, wide, ())
        with self.assertRaisesRegex(ValueError, "changed part extent"):
            s.complete(s.issue(), raw[:LEAF])
        s.drained(token)

    def test_late_failures(self):
        s = self.stream
        for mode in ("cancel", "dependency", "loss", "map"):
            token = self.submitted()
            if mode in ("cancel", "loss"):
                s.cancel(token, lost=mode == "loss")
            s.fence(token)
            s.remap(token, () if mode == "dependency" else self.ready, mode != "map")
            if mode in ("map", "loss"):
                with self.assertRaises(BufferError):
                    self.begin()
                s.drained(token)
            self.assertEqual(s.visible, b"old")


if __name__ == "__main__":
    unittest.main()
