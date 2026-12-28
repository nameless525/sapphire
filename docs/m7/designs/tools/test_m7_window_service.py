"""Serial ML transfer with a resident source and real single-block Zstd frames.

Run python3 -ISB designs/tools/test_m7_window_service.py --codec to replay the
same two authenticated passes through the pinned stream_probe decoder. No
compiler is needed for the independent raw/RLE frame oracle. Test signing,
cooking, reference bytes and native probe equipment are external. All rates
are required inclusive floors under contention, never measurements.
"""
from hashlib import shake_256
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_window_queue as window
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_window_queue as window


stream = window.stream
MIB, PAGE, LEAF = window.MIB, window.PAGE, window.LEAF
# Single segment, 4-byte dictionary ID, two-byte content size biased by
# 256, no checksum. One final 3-byte block header, type raw or RLE.
FRAME = Struct("<IBIH")
HEADER = FRAME.size + 3
CUTS = (window.CUT,) * 64 + (window.GROUP % window.CUT,)


def header(n, run):
    return (FRAME.pack(0xFD2FB528, 0x63, stream.CONTENT, n - 256)
            + ((n << 3) | (3 if run else 1)).to_bytes(3, "little"))


def cook(ordinal, *, patterned=False):
    """Offline fixture. Every fourth full span optionally contains one value."""
    source = shake_256(bytes([ordinal])).digest(window.GROUP)
    body, raw, sizes = bytearray(), bytearray(), []
    for i, n in enumerate(CUTS):
        run = patterned and i % 4 == 3
        block = source[len(raw):len(raw) + (1 if run else n)]
        raw.extend(block * n if run else block)
        body.extend(header(n, run))
        body.extend(block)
        sizes.append((HEADER + len(block), n))
    leaves = tuple(stream.digest(body[i:i+LEAF]) for i in range(0, len(body), LEAF))
    packet = window.Packet(len(body), len(raw), stream.digest(body),
                           stream.digest(raw), leaves, tuple(sizes))
    return packet, bytes(body), raw


class Pin(NamedTuple):
    """Evidence that one immutable source stays resident through both reads."""
    receipt: window.Receipt
    pages: int
    through: int
    immutable: bool = True


def check(packet):
    window._check_layout(packet, HEADER)
    if tuple(n for _, n in packet.sizes) != CUTS or packet.max_window < max(CUTS):
        raise window.FullRequired("unsupported single-block schedule")


def qualify(packets, receipts, service, *, reread, pins):
    """Pay the cold read, authenticated resident read and output serially.

    The cold floor includes faults, lock/fill, whole digest and leaf checks.
    The resident floor includes reauthentication and gather. Decode includes
    verification, stage copy and writer joins. No cross-group advance.
    """
    if type(reread) is not int or reread <= 0:
        raise ValueError("invalid reread floor")
    if type(pins) is not tuple or len(pins) != window.GROUPS:
        raise window.FullRequired("missing pins")

    def cost(packet, service):
        check(packet)
        window._check_resources(packet, service)
        return (service.setup_us + window.ceil_div(packet.stored * 1_000_000, service.read)
                + window.ceil_div(packet.stored * 1_000_000, reread)
                + window.ceil_div(packet.decoded * 1_000_000, service.decode))

    times = window._check_schedule(packets, receipts, service, cost)
    for r, pin in zip(receipts, pins):
        needed = window.ceil_div(r.descriptor.stored + stream.BODY_ORIGIN, PAGE)
        if (type(pin) is not Pin or pin.receipt is not r or pin.immutable is not True
                or type(pin.through) is not int or pin.through != r.last_reader
                or type(pin.pages) is not int or not needed <= pin.pages <= service.mapped // PAGE):
            raise window.FullRequired("unproven residency")
    return times


def replay(packet, body, *, native=None):
    """One immutable source. No stage writes until all output bytes verify."""
    check(packet)
    if type(body) is not bytes or len(body) != packet.stored:
        raise ValueError("source extent or owner")

    def decode(gather, target):
        z, n = len(gather), len(target)
        run = z == HEADER + 1
        if gather[:HEADER] != header(n, run):
            raise ValueError("frame header")
        if native is not None:
            native(gather, target)
        else:
            payload = gather[HEADER:z]
            target[:] = bytes(payload) * n if run else payload

    return window._read_group(packet, body, body, decode)


def witness(patterned=False):
    packets = tuple(cook(i, patterned=patterned)[0] for i in range(window.GROUPS))
    cuts = window.schedule(packets)
    return packets, cuts, tuple(Pin(r, window.ceil_div(
        r.descriptor.stored + stream.BODY_ORIGIN, PAGE), r.last_reader) for r in cuts)


def verify_all(packets, patterned, native=None):
    total = 0
    for i, packet in enumerate(packets):
        _, body, raw = cook(i, patterned=patterned)
        output = replay(packet, body, native=native)
        if output != raw:
            raise AssertionError("decoded bytes")
        total += len(output)
        del body, output, raw
    if total != window.LOGICAL:
        raise AssertionError("wrong logical backlog")


# Only the explicit --codec trial builds the local C probe. Use its static
# context, both trained dictionaries and pinned base, with no encoder needed.
TRIAL = r"""
// The probe main is unused. Renaming it removes C's implicit return 0.
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wreturn-type"
#define main original_probe_main
#include "probe.c"
#undef main
#pragma GCC diagnostic pop
void start(void) {
    CHECK(ZSTD_VERSION_NUMBER == 10507 && ZSTD_versionNumber() == 10507);
    prepare();
}
int decode_frame(const byte *source, size_t z, byte *target, size_t n) {
    ZSTD_frameHeader h;
    return z <= CAP && n <= CAP &&
        !ZSTD_getFrameHeader(&h, source, z) && h.frameType == ZSTD_frame &&
        h.dictID == id[1] && h.windowSize == n && h.frameContentSize == n &&
        ZSTD_findFrameCompressedSize(source, z) == z &&
        ZSTD_decompress_usingDDict(decoder, target, n, source, z, dict[1]) == n &&
        ZSTD_sizeof_DCtx(decoder) == ZSTD_estimateDCtxSize();
}
"""


def native_trial(verify):
    """Run one offline verifier with the same pinned, single decoder."""
    import ctypes as c
    import os
    import subprocess
    from tempfile import TemporaryDirectory
    cargo = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    lib, = (cargo / "registry/src").glob("*/zstd-sys-2.1.2+zstd.1.5.7/zstd/lib")
    sources = sorted(p for sub in ("common", "compress", "decompress", "dictBuilder")
                     for p in (lib / sub).glob("*.c") if p.name != "xxhash.c")
    with TemporaryDirectory() as directory:
        binary = Path(directory) / "trial.so"
        subprocess.run(["cc", "-std=c11", "-O2", "-fPIC",
                        "-dynamiclib" if sys.platform == "darwin" else "-shared",
                        "-DZSTD_DISABLE_ASM", "-DXXH_PRIVATE_API", "-DZSTD_LIB_DEPRECATED=0",
                        "-I", Path(__file__).with_name("stream_probe"), "-I", lib,
                        "-I", lib / "common", "-x", "c", "-", *sources, "-o", binary],
                       input=TRIAL.encode(), check=True)
        api = c.CDLL(str(binary))
        api.start.restype = None
        api.start()
        api.decode_frame.argtypes = [c.c_void_p, c.c_size_t, c.c_void_p, c.c_size_t]

        def native(source, target):
            if api.decode_frame(c.byref(c.c_char.from_buffer(source)), len(source),
                                c.byref(c.c_char.from_buffer(target)), len(target)) != 1:
                raise AssertionError("libzstd decode")

        return verify(native)


def codec_trial():
    def verify(native):
        for patterned in (False, True):
            packets, receipts, pins = witness(patterned)
            times = qualify(packets, receipts, window.Service(), reread=256*MIB, pins=pins)
            verify_all(packets, patterned, native)
            print("libzstd 1.5.7", "patterned" if patterned else "noise",
                  "frames", sum(len(p.sizes) for p in packets), "decoded", window.LOGICAL,
                  "stored/group", packets[0].stored, "required_us/group", max(times))

    native_trial(verify)


class WindowService(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.groups, cls.cuts, cls.pins = witness()

    def noise(self, *, reread=256*MIB, **options):
        return qualify(self.groups, self.cuts, window.Service(**options),
                       reread=reread, pins=self.pins)

    def test_complete_content_and_serial_deadlines(self):
        verify_all(self.groups, False)
        self.assertEqual(len(set(p.output_hash for p in self.groups)), 16)
        self.assertEqual({p.stored for p in self.groups}, {4_195_214})
        self.assertEqual({p.pages for p in self.pins}, {257})
        self.assertEqual(self.noise(reread=128*MIB), (79_139,)*16)
        self.assertEqual(self.noise(), (63_511,)*16)
        self.assertEqual(self.noise(read=112*MIB, reread=224*MIB, decode=192*MIB),
                         (75_419,)*16)
        self.assertEqual(self.noise(setup_us=17_489), (80_000,)*16)
        for kwargs in (dict(setup_us=17_490), dict(read=112*MIB, reread=112*MIB),
                       dict(read=80*MIB), dict(decode=96*MIB)):
            with self.assertRaisesRegex(window.FullRequired, "deadline"):
                self.noise(**kwargs)
        for value in (True, 0, float("inf")):
            with self.assertRaises(ValueError):
                self.noise(reread=value)

    def test_shorter_real_frames_at_two_equal_read_floors(self):
        groups, cuts, pins = witness(patterned=True)
        verify_all(groups, True)
        self.assertEqual({p.stored for p in groups}, {3_151_262})
        self.assertEqual({p.pages for p in pins}, {193})
        self.assertEqual(qualify(groups, cuts, window.Service(), reread=256*MIB, pins=pins),
                         (51_844,)*16)
        slow = window.Service(read=112*MIB, decode=192*MIB, mapped=193*PAGE)
        self.assertEqual(qualify(groups, cuts, slow, reread=112*MIB, pins=pins),
                         (75_500,)*16)
        with self.assertRaisesRegex(window.FullRequired, "source"):
            qualify(groups, cuts, slow._replace(mapped=192*PAGE), reread=112*MIB, pins=pins)

    def test_unchanged_price_and_residency_gate(self):
        self.assertEqual((window.WINDOW, window.SAVING), (10*MIB, 54*MIB))
        self.assertEqual(self.noise(cache=42*PAGE, retained=PAGE), (63_511,)*16)
        for kwargs in (dict(cache=43*PAGE, retained=1), dict(cache=257*PAGE),
                       dict(mapped=0, cache=257*PAGE), dict(other_leaf_jobs=2),
                       dict(other_decoders=1), dict(os_pending=MIB-LEAF),
                       dict(stage=window.GROUP-4), dict(upload=window.GROUP-4),
                       dict(destination=window.LOGICAL-1)):
            with self.assertRaises(window.FullRequired):
                self.noise(**kwargs)
        first = self.pins[0]
        for bad in (None, first._replace(receipt=self.cuts[0]._replace()),
                    first._replace(immutable=1), first._replace(through=first.through-1),
                    first._replace(pages=256), first._replace(pages=258)):
            with self.assertRaisesRegex(window.FullRequired, "residency"):
                qualify(self.groups, self.cuts, window.Service(), reread=256*MIB,
                        pins=(bad,) + self.pins[1:])

    def test_original_receipts_remain_mandatory(self):
        for kwargs in (dict(success=False), dict(epoch=2), dict(first=1),
                       dict(remapped=None), dict(publish=99_999), dict(last_reader=100_001)):
            r = self.cuts[0]._replace(**kwargs)
            with self.assertRaises(window.FullRequired):
                qualify(self.groups, (r,) + self.cuts[1:], window.Service(),
                        reread=256*MIB, pins=(Pin(r, 257, r.last_reader),) + self.pins[1:])
        for groups in (self.groups[::-1], self.groups[:-1]):
            with self.assertRaises(window.FullRequired):
                qualify(groups, self.cuts, window.Service(), reread=256*MIB, pins=self.pins)

    def test_bad_source_or_authenticated_header(self):
        packet, body, _ = cook(0)
        with self.assertRaises(ValueError):
            window.check(packet)
        for damaged in (bytearray(body), body[:-1], body[:-1] + bytes([body[-1] ^ 1])):
            with self.assertRaises(ValueError):
                replay(packet, damaged)
        for at in (4, 5, 9, 11):
            damaged = body[:at] + bytes([body[at] ^ 1]) + body[at+1:]
            leaves = (stream.digest(damaged[:LEAF]),) + packet.leaves[1:]
            with self.assertRaisesRegex(ValueError, "frame header"):
                replay(packet._replace(stored_hash=stream.digest(damaged), leaves=leaves), damaged)
        with self.assertRaisesRegex(ValueError, "decoded group"):
            replay(packet._replace(output_hash=stream.digest(b"wrong")), body)


if __name__ == "__main__":
    if sys.argv[1:] == ["--codec"]:
        codec_trial()
    else:
        unittest.main()
