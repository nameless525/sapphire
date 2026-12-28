"""D32/D40 returning peers. Synthetic typed roots, no live account or disk.

Run --bench for sender process CPU including pin creation and serialization.
The original byte comparisons still use distinct, unpinned sends.
"""
from dataclasses import FrozenInstanceError
from itertools import product
from pathlib import Path
from statistics import median
from struct import pack
import sys
from time import process_time_ns
import unittest
from unittest.mock import patch

if __package__:
    from .experiments import network as net
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import network as net


# Labels for six authored template configurations and five presentation
# choices. The resolved axes and operations remain independent of the name.
PRESETS = (b"fantasy", b"orbital", b"urban", b"evolution", b"cozy", b"academy")
STYLES = (b"watercolor", b"cel", b"chiaroscuro", b"scifi", b"manuscript")
TECHNIQUES = (b"valley:lighting", b"valley:healing", b"local:personal")
AXES = tuple(net._root(bytes([i])) for i in range(6))


def selection(values, known):
    if type(values) is not tuple or any(type(v) is not bytes or v not in known for v in values):
        raise ValueError("unresolved selection")
    if len(set(values)) != len(values):
        raise ValueError("duplicate selection")
    return bytes([len(values)]) + b"".join(bytes([len(v)]) + v for v in sorted(values))


def identity(page, *, preset=PRESETS[0], style=STYLES[0], allowed=STYLES, magic=(),
             axes=AXES, base=bytes(32), schema=2, realm=3, revision=8):
    """Stand-in for a previously admitted outer manifest, never wire data."""
    catalogue = selection(allowed, STYLES)
    if (type(preset) is not bytes or preset not in PRESETS
            or type(style) is not bytes or style not in allowed
            or type(axes) is not tuple or len(axes) != 6
            or any(type(v) is not bytes or len(v) != 32 for v in (*axes, base, page))
            or any(type(n) is not int or not 0 <= n < 1 << 32 for n in (schema, realm, revision))):
        raise ValueError("unbound generation")
    return net._root(page + base + pack("<III", schema, realm, revision)
                     + bytes([len(preset)]) + preset + b"".join(axes)
                     + catalogue + selection(magic, TECHNIQUES))


def fixture(size=64):
    chunks = tuple(bytes([i]) * size for i in range(32))
    rows = tuple((size, net._root(body)) for body in chunks)
    return chunks, rows, net._root(net._manifest(rows))


class RejoinTests(unittest.TestCase):
    def test_bounded_one_shot_records_and_mutable_row_reuse(self):
        chunks, rows, page = fixture()
        self.assertEqual(net._manifest(map(iter, rows)), net._manifest(rows))

        def reused():
            item = []
            for row in rows:
                item[:] = row
                yield item

        request, hits = net._request(page, reused(), {3: chunks[3]})
        response = net._respond(page, iter(chunks), request)
        self.assertEqual(net._assemble(page, map(iter, rows), hits, response), chunks)
        oversized = iter(rows * 2)
        self.assertRaises(ValueError, net._manifest, oversized)
        self.assertEqual(len(tuple(oversized)), 31)
        self.assertRaises(ValueError, net._manifest, [iter((1, page, 3))])
        self.assertRaises(ValueError, net._respond, page, iter(chunks * 2), request)

    def test_exact_indices_and_immutable_frames(self):
        chunks, rows, page = fixture()
        for bad in ({False: chunks[0]}, {1.0: chunks[1]}, {-1: chunks[0]},
                    {32: chunks[0]}, [(0, chunks[0]), (0, chunks[0])]):
            self.assertRaises(ValueError, net._request, page, rows, bad)
            self.assertRaises(ValueError, net._assemble, page, rows, bad, b"")
        self.assertRaises(ValueError, net._request, bytearray(page), rows, {})
        self.assertRaises(ValueError, net._respond, page, chunks, bytearray(page + b"\0"))
        self.assertRaises(ValueError, net._assemble, page, rows, {}, bytearray())
        self.assertRaises(ValueError, net.PinnedRegions, identity(page), page, chunks[::-1])
        self.assertRaises(ValueError, net.PinnedRegions, identity(page), page,
                          [bytearray(chunks[0]), *chunks[1:]])

    def test_preset_and_live_content_bindings_even_with_identical_regions(self):
        chunks, rows, page = fixture()
        request, hits = net._request(page, rows, dict(enumerate(chunks)))
        for preset in PRESETS:
            current = identity(page, preset=preset)
            pin = net.PinnedRegions(current, page, chunks)
            for style in STYLES:
                other = identity(page, preset=preset, style=style, allowed=STYLES[::-1])
                self.assertEqual(pin.respond(other, request), b"")
                self.assertEqual(net._assemble(page, rows, hits, b""), chunks)
            for change in (dict(allowed=STYLES[:-1]), dict(axes=AXES[::-1]), dict(schema=3),
                           dict(magic=TECHNIQUES[:2]), dict(magic=TECHNIQUES[2:]),
                           dict(base=bytes([1])*32), dict(realm=4), dict(revision=9)):
                newer = identity(page, preset=preset, **change)
                self.assertRaises(ValueError, pin.respond, newer, request)
        self.assertEqual(len({identity(page, preset=p) for p in PRESETS}), 6)
        self.assertEqual(identity(page, magic=TECHNIQUES), identity(page, magic=TECHNIQUES[::-1]))
        for change in (dict(magic=None), dict(magic=TECHNIQUES*2), dict(magic=(b"unknown",)),
                       dict(style=STYLES[-1], allowed=STYLES[:-1]), dict(allowed=STYLES*2),
                       dict(axes=AXES[:-1]), dict(revision=8.0), dict(schema=True)):
            self.assertRaises(ValueError, identity, page, **change)

    def test_every_request_still_validates_and_rechecks_before_activation(self):
        chunks, rows, page = fixture()
        binding = identity(page)
        source = list(chunks)
        pin = net.PinnedRegions(binding, page, source)
        source.clear()
        self.assertRaises(FrozenInstanceError, setattr, pin, "chunks", ())
        self.assertRaises(ValueError, pin.respond, bytearray(binding), page + b"\0")
        for request in (page, page+b"\x01", bytes(32)+b"\x00", page+b"\x02", page+b"\1"+bytes(4)):
            self.assertRaises(ValueError, pin.respond, binding, request)
            unread = iter(chunks)
            self.assertRaises(ValueError, net._respond, page, unread, request)
            self.assertEqual(tuple(unread), chunks)
        for mask in (0, 1 << 31, 0xAAAAAAAA, 0xFFFFFFFF):
            cache = {i: data for i, data in enumerate(chunks) if mask >> i & 1}
            request, hits = net._request(page, rows, cache)
            response = pin.respond(binding, request)
            self.assertEqual(response, net._respond(page, chunks, request))
            self.assertEqual(net._assemble(page, rows, hits, response), chunks)
            self.assertRaises(ValueError, net._assemble, page, rows[::-1], hits, response)
            self.assertRaises(ValueError, net._assemble, page, rows, {**hits, 31: chunks[0]}, response)

    def test_sender_hashes_and_original_application_byte_controls(self):
        chunks, rows, page = fixture(65536)
        for misses, published in ((2, 550233), (32, 2516549)):
            cache = dict(enumerate(chunks))
            for i in range(misses):
                cache[i] = chunks[(i+1) % 32]
            request, hits = net._request(page, rows, cache)
            self.assertEqual(len(hits), 32 - misses)
            original = net._respond(page, chunks, request)
            self.assertEqual(408*1024 + 32 + len(net._manifest(rows)) + len(request)
                             + len(original), published)
            for repeat, changing, pin in product((1, 4), (False, True), (False, True)):
                roots = tuple(identity(page, revision=i if changing else 0) for i in range(repeat))
                with patch.object(net, "_root", wraps=net._root) as hashed:
                    self.assertEqual(send(roots, page, chunks, request, pin), original)
                charged = 1 if pin and not changing else repeat
                self.assertEqual(hashed.call_count, 33*charged)
                self.assertEqual(sum(len(args[0]) for args, _ in hashed.call_args_list),
                                 charged*(32*65536 + 1284))

    def test_zdict_compressed_rejoin_roundtrip_and_tamper_rejection(self):
        chunks = net._quantized_regions()
        zdict = net._rejoin_dict()
        self.assertNotIn(zdict, chunks[0])
        self.assertNotIn(zdict, net._quantized_core())
        rows = tuple((len(body), net._root(body)) for body in chunks)
        page = net._root(net._manifest(rows))
        for misses in (0, 2, 32):
            cache = {i: chunks[i] for i in range(misses, 32)}
            request, hits = net._request(page, rows, cache)
            wire = net._respond_zdict(page, chunks, request, zdict)
            self.assertEqual(net._assemble_zdict(page, rows, hits, wire, zdict), chunks)
            if misses == 32:
                self.assertLess(len(wire), 600_000)
                # Flipping a payload byte must fail decompression or SHA-256 verification.
                tampered = bytearray(wire)
                tampered[-1] ^= 0xFF
                with self.assertRaises((ValueError, Exception)):
                    net._assemble_zdict(page, rows, hits, bytes(tampered), zdict)


def send(roots, page, chunks, request, pin):
    source = None
    for root in roots:
        if pin:
            if source is None or root != source.manifest:
                source = net.PinnedRegions(root, page, chunks)
            response = source.respond(root, request)
        else:
            response = net._respond(page, chunks, request)
    return response


def benchmark():
    chunks, rows, page = fixture(65536)
    pin = net.PinnedRegions(identity(page), page, chunks)
    print(sum(sys.getsizeof(item) for item in (pin, pin.chunks, *chunks, pin.manifest, page)),
          "retained sender B including immutable bodies")
    del pin
    for misses in (2, 32):
        request, _ = net._request(page, rows, {i: chunks[i] for i in range(misses, 32)})
        expected = net._respond(page, chunks, request)
        for count, changing in ((1, False), (4, False), (4, True)):
            roots = tuple(identity(page, revision=i if changing else 0) for i in range(count))
            samples = ([], [])
            for trial in range(12):
                for arm in (trial % 2, 1-trial % 2):
                    start = process_time_ns()
                    response = send(roots, page, chunks, request, arm)
                    elapsed = process_time_ns() - start
                    if response != expected:
                        raise AssertionError("changed response")
                    if trial:
                        samples[arm].append(elapsed / 1e6)
                    del response
            print(misses, count, "changed" if changing else "same",
                  [round(median(sample), 3) for sample in samples], "ms per batch")


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        unittest.main()
