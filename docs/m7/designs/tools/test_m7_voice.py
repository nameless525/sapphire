"""D37 §§2, 4 voice and release models. No signing, I/O, codec or timing claims."""
import sys
import unittest
from bisect import bisect_left
from collections import namedtuple
from fractions import Fraction as F
from hashlib import sha256
from itertools import permutations, product
from pathlib import Path
from struct import Struct
from types import MappingProxyType
from typing import NamedTuple


# Synthetic short keys with explicit lengths and a record ordinal. Production
# shards with longer keys may require multiple independently verified windows.
ROW = Struct(">2p8p2pI")
LIMIT = 4096


def cook(generation, keys):
    """Directory plus simulated backing pages, consuming strictly ordered keys."""
    if type(generation) is not int:
        raise ValueError("invalid generation")
    directory, disk = [], []
    page = bytearray()
    previous = None

    def flush():
        disk.append((generation, bytes(page)))
        first = ROW.unpack_from(page)[:3]
        directory.append((previous, first, len(page) // ROW.size, sha256(page).digest()))
        page.clear()

    for ordinal, key in enumerate(keys):
        row = ROW.pack(*key, ordinal)
        # A streaming producer may refill the same key buffer on its next
        # yield. Compare and retain only the exact bytes that went to disk.
        stored = ROW.unpack(row)[:3]
        if stored != key or (previous is not None and stored <= previous):
            raise ValueError("truncated, duplicate or out-of-order key")
        previous = stored
        page.extend(row)
        if len(page) == LIMIT * ROW.size:
            flush()
    if page:
        flush()
    return (generation, tuple(directory)), disk


def lookup(root, read, key):
    # Pin the search key across the page read, including borrowed bytearrays.
    if (type(key) is not tuple or len(key) != 3
            or any(type(part) not in (bytes, bytearray) for part in key)):
        raise ValueError("invalid lookup key")
    key = tuple(map(bytes, key))
    generation, directory = root
    shard = bisect_left(directory, (key,))
    if shard == len(directory):
        return None
    _, first, count, digest = directory[shard]
    if key < first:
        return None
    version, page = read(shard)
    if (type(version) is not int or version != generation or type(page) is not bytes
            or not 0 < count <= LIMIT or len(page) != count * ROW.size
            or sha256(page).digest() != digest):
        raise ValueError("invalid shard")
    low, high = 0, count
    while low < high:
        mid = (low + high) // 2
        row = ROW.unpack_from(page, mid * ROW.size)
        if key == row[:3]:
            return row[3]
        if key < row[:3]:
            high = mid
        else:
            low = mid + 1
    return None


class Line(NamedTuple):
    # Synthetic frames and 16 kHz sample counts. Exact frozen value equality
    # stands in for a verified, immutable digest over all fields.
    data: bytes = b"\x48\x00\x01\x02\x48\x80\x01\x02"
    offsets: tuple = (0, 4, 8)
    pre_skip: int = 10
    trim: int = 30
    authored: int = 600
    profile: str = "mono-WB-20ms"


# The utterance model extends the same packet fields with the approved
# transcript identity and aligned cue, phoneme, prosody and viseme tracks.
Take = namedtuple("Take", Line._fields + ("identity", "sidecars"), defaults=(*Line(), (), ()))


def frozen_fields(value):
    return type(value) in (str, int) or (type(value) is tuple and all(map(frozen_fields, value)))


def frozen(line):
    # Check before equality. Mutable bytes and inexact numeric fields can
    # compare equal to a verified clip, even inside the sidecar identities.
    return (type(line) in (Line, Take) and type(line.data) is bytes
            and type(line.profile) is str and type(line.offsets) is tuple
            and all(type(x) is int for x in line.offsets)
            and all(type(x) is int for x in (line.pre_skip, line.trim, line.authored))
            and (type(line) is Line or all(type(v) is tuple and frozen_fields(v)
                                           for v in (line.identity, line.sidecars))))


def admitted(line, tells):
    """Inject a stateful range decoder's ec_tell per packet, None on error.

    The fixture assumes encoding with DTX disabled. Header checks alone
    cannot establish that setting or a successful SILK decode.
    """
    if not frozen(line):
        return False
    starts = line.offsets
    n = len(starts) - 1
    if (line.profile != "mono-WB-20ms" or n <= 0 or len(tells) != n
            or starts[0] != 0 or starts[-1] != len(line.data)
            or min(line.pre_skip, line.trim) < 0 or line.authored <= 0
            or line.authored + line.pre_skip + line.trim != n * 320):
        return False
    for start, stop, tell in zip(starts, starts[1:], tells):
        size = stop - start - 1
        if (not 0 <= start < stop <= len(line.data) or not 2 <= size <= 1275
                or line.data[start] != 0x48 or line.data[start + 1] & 0x40
                or type(tell) is not int or not 0 < tell <= size * 8 or size * 8 - tell >= 17):
            return False
    return True


class Turn(NamedTuple):
    run: int = 10
    epoch: int = 3
    session: int = 7
    node: int = 4
    turn: int = 9
    revision: int = 8


Occurrence = namedtuple("Occurrence", Turn._fields + ("asset", "control", "ordinal"),
                        defaults=(*Turn(), 16, 0, 0))


def valid_turn(turn):
    # The full receipt also owns the asset, absolute control and row ordinal.
    return (type(turn) in (Turn, Occurrence)
            and all(type(n) is int and 0 <= n < 2**64 for n in turn)
            and all(n < 2**32 for n in turn[2:7]))


def valid_key(key):
    # A short synthetic line name or a full install-unit/line/variant key.
    return type(key) in (str, bytes) or (type(key) is tuple and len(key) == 3
                                         and all(type(part) in (str, bytes) for part in key))


class Route:
    """One active unit, one pending slot and one reusable positive verdict.

    Records model verified lookups, with a new mount identity on each install.
    Active occurrences keep their mount alive independently until released.
    """
    def __init__(self, required):
        self.required = frozenset(required)
        if not all(map(valid_key, self.required)):
            raise ValueError("invalid required voice key")
        self.mounted = {}
        self.serial = 0
        self.revision = 1
        self.pending = self.proof = None
        self.playing = {}
        self.retiring = {}

    def install(self, locale, records):
        snapshot = dict(records)
        if (type(locale) is not str or not all(map(valid_key, snapshot))
                or (locale == "en" and not self.required <= snapshot.keys())
                or not all(map(frozen, snapshot.values()))):
            return False
        self.mounted[locale] = (object(), MappingProxyType(snapshot))
        return True

    def uninstall(self, locale):
        if locale == "en":
            raise ValueError("mandatory coverage")
        self.mounted.pop(locale, None)

    def request(self, locale, key, occurrence=Turn()):
        self.serial += 1
        self.pending = None
        if type(locale) is str and valid_key(key) and valid_turn(occurrence) and "en" in self.mounted:
            for language in (locale, "en"):
                if language in self.mounted:
                    mount, records = self.mounted[language]
                    if key in records:
                        self.pending = (self.serial, language, mount, key, records[key], occurrence)
                        break
        return self.pending

    def finish(self, ticket, revision, tells=()):
        if ticket is None or type(revision) is not int or revision != self.revision:
            return False
        serial, language, mount, key, line, _ = ticket
        if not frozen(line):
            return False
        if self.proof != (revision, line):
            if not admitted(line, tells):
                return False
            self.proof = (revision, line)
        if (ticket is not self.pending or language not in self.mounted
                or self.mounted[language][0] is not mount):
            return False
        self.pending = None
        self.playing[serial] = ticket
        return True

    def release(self, occurrence, outcome, sample):
        """Ordered confirmed receipts only. The fixture reserves one tail per live ticket."""
        if (not valid_turn(occurrence) or type(sample) is not int or sample < 0
                or outcome not in ("line_skipped", "transition", "terminal_close", "abort")):
            return
        if self.pending and self.pending[-1] == occurrence:
            self.pending = None
        for ticket in tuple(self.playing.values()):
            if ticket[-1] == occurrence:
                self.displace(ticket, sample)

    def displace(self, ticket, sample):
        """An admitted Q21 steal affects only the exact current ticket."""
        if type(sample) is not int or sample < 0 or self.playing.get(ticket[0]) is not ticket:
            return False
        self.retiring[ticket[0]] = self.playing.pop(ticket[0]), sample + 384
        return True

    def acknowledge(self, serial, sample):
        if (type(serial) is int and type(sample) is int
                and serial in self.retiring and sample >= self.retiring[serial][1]):
            return self.retiring.pop(serial)[0]
        return None


class HeldFace(NamedTuple):
    """Scalar accepted inputs, two independent axes and occurrence-bound lanes.

    Each request pins the actor and rig. Changed permission epochs invalidate
    old claims. This fixture checks exact fractions before skinning. It cannot
    establish cost or geometric safety on a rig.
    """
    speech: tuple = None
    accent: tuple = None
    opening: F = F(4, 5)
    independent: F = F(3, 5)
    silent_jaw: F = F(1, 10)
    floor: F = F(1, 5)
    velocity: F = F(1, 100)
    tick: int = 0


def claim(ticket, grant=1):
    return ticket[-1], ticket[0], grant  # exact occurrence, request serial, grant epoch


def visible_claims(route, forbidden=(), changed=None):
    epochs = changed or {}
    return frozenset(claim(t, epochs.get(t[0], 1))
                     for t in route.playing.values()).difference(forbidden)


def held_projection(faces, eligible, *, pair_limit=5):
    """Recompose the entire lock pair before exposing either member."""
    if __package__:
        from .test_m7_performance_capture import jaw
    else:
        from test_m7_performance_capture import jaw
    result = []
    for f in faces:
        speaking = f.speech in eligible
        drive = jaw(f.speech if speaking else None,
                    (f.speech, f.opening, F(1, 4)), f.floor, 10)
        if not speaking:
            drive = max(drive, f.silent_jaw)
        # Two sources saturate one destination. Re-run a product corrective
        # using the independent base and the resolved jaw after the floor.
        smile = min(1, f.independent + (F(3, 4) if f.accent in eligible else 0))
        result.append((drive, smile, smile * drive))
    if abs(result[0][0] - result[1][0]) * 10 > pair_limit:
        raise ValueError("unfit joint witness")
    return tuple(result)


def publish(faces, eligible, prepared):
    # Includes all dependencies in this fixed-rig, fixed-head fixture.
    if prepared[:2] == (faces, eligible):
        return prepared[2]
    return held_projection(faces, eligible)


def owner_step(face, eligible):
    # The released input is cleared exactly once before the subsequent
    # integration. This fixture's independent movement is constant velocity.
    remove = {name: None for name in ("speech", "accent")
              if getattr(face, name) is not None and getattr(face, name) not in eligible}
    return face._replace(**remove, tick=face.tick + 1,
                         independent=face.independent + face.velocity), len(remove)


def projection_bytes(members, dependencies):
    # Lower bound. Separate aligned temporary dense outputs and checked
    # retirement references. Full producer records and readers are extra.
    def align(n):
        return (n + 63) // 64 * 64
    return members * align(Struct("<64fQ").size) + align(dependencies * Struct("<4Q").size)


class HeldSpeechTests(unittest.TestCase):
    def setUp(self):
        self.route = Route({"line"})
        self.route.install("en", {"line": Line()})
        self.first = self.start(0)
        self.partner = self.start(1)
        a, b = claim(self.first), claim(self.partner)
        # The third actor is silent but has one reaction tied to the first.
        self.faces = (HeldFace(a, a), HeldFace(b, b),
                      HeldFace(accent=a, silent_jaw=F(3, 10)))

    def start(self, ordinal):
        ticket = self.route.request("en", "line", Occurrence(ordinal=ordinal))
        self.assertTrue(self.route.finish(ticket, 1, (8, 8)))
        return ticket

    def test_confirmation_before_next_owner_step(self):
        if __package__:
            from .test_m7_carrier import ONE, Placement, bus
        else:
            from test_m7_carrier import ONE, Placement, bus
        stage = Placement()
        for _ in range(20):
            stage.release(0, bus)
        self.assertFalse(stage.solves)
        faces = self.faces
        original = held_projection(faces, visible_claims(self.route))
        self.assertEqual(original[0], (F(3, 5), 1, F(3, 5)))
        self.route.release(self.first[-1], "vote_recorded", 0)
        self.assertEqual(held_projection(faces, visible_claims(self.route)), original)
        self.route.release(self.first[-1], "line_skipped", 0)
        self.route.release(self.first[-1], "line_skipped", 1)
        self.assertEqual(len(self.route.retiring), 1)
        clean = ((F(1, 5), F(3, 5), F(3, 25)), original[1],
                 (F(3, 10), F(3, 5), F(9, 50)))
        self.assertNotEqual(original[0][1] - F(3, 4), clean[0][1])
        before = repr(faces)
        for i in range(20):
            # The first zero-rate display and every later redraw use this
            # projection, including after the audio tail is acknowledged.
            for _ in range(2):
                self.assertEqual(held_projection(faces, visible_claims(self.route)), clean)
            if i == 0:
                self.assertIsNone(self.route.acknowledge(self.first[0], 383))
                self.assertIs(self.route.acknowledge(self.first[0], 384), self.first)
            stage.release(256, bus, factor=ONE // 20)
            self.assertEqual(len(stage.solves), int(i == 19))
        self.assertEqual(repr(faces), before)
        self.assertEqual(800 * (19 + stage.solves[0][1]) - 384, 15616)
        eligible = visible_claims(self.route)
        stepped, cleared = owner_step(faces[0], eligible)
        self.assertEqual((stepped.speech, stepped.independent, cleared), (None, F(61, 100), 2))
        self.assertEqual(owner_step(stepped, eligible)[1], 0)
        self.assertEqual(held_projection((stepped, *faces[1:]), eligible)[0][0], F(1, 5))

    def test_same_line_reacquire_and_stale_publication(self):
        old = self.faces
        previous = visible_claims(self.route)
        queued = old, previous, held_projection(old, previous)
        self.assertTrue(self.route.displace(self.first, 960))
        fresh = self.start(2)
        self.assertFalse(self.route.displace(self.first, 961))
        self.route.release(self.first[-1], "abort", 962)
        eligible = visible_claims(self.route)
        self.assertNotEqual(publish(old, eligible, queued), queued[2])
        self.assertEqual(publish(old, eligible, queued), held_projection(old, eligible))
        self.assertIn(claim(fresh), eligible)
        self.assertEqual(held_projection(old, eligible)[0][0], F(1, 5))
        rebound = (HeldFace(claim(fresh)), *old[1:])
        self.assertEqual(held_projection(rebound, eligible)[0][0], F(3, 5))
        self.assertEqual(held_projection(old, eligible)[2][1], F(3, 5))

    def test_keyed_zero_releases_to_independent_jaw(self):
        old = self.faces[0]._replace(opening=0, silent_jaw=F(1, 2))
        group = (old, *self.faces[1:])
        claims = visible_claims(self.route)
        queued = group, claims, held_projection(group, claims)
        self.assertEqual(publish(group, claims, queued)[0][0], old.floor)
        self.route.release(self.first[-1], "terminal_close", 24)
        self.assertEqual(publish(group, visible_claims(self.route), queued)[0][0], old.silent_jaw)

    def test_end_at_first_excluded_sample_and_storage(self):
        # 600 authored 16 kHz frames, of which 280 played before the cut.
        end = (self.first[4].authored - 280) * 3
        self.assertEqual(end, 960)
        opening = visible_claims(self.route)

        def exposure(sample):
            live = opening if sample < end else opening - {claim(self.first)}
            return held_projection(self.faces, live)

        self.assertEqual(exposure(959)[0][0], F(3, 5))
        self.assertEqual(exposure(960)[0][0], F(1, 5))
        self.assertEqual(exposure(960), exposure(15999))
        self.assertEqual(projection_bytes(6, 6), 2112)
        self.assertEqual(projection_bytes(6, 7), 2176)
        self.assertEqual(projection_bytes(3, 3), 1088)

    def test_seek_after_abort_or_withdrawal_and_pair_failure(self):
        saved = self.faces
        denied = visible_claims(self.route, {claim(self.first)})
        permitted = held_projection(saved, denied)
        # A new grant cannot revive an old claim. Include all partners on
        # revalidation even if only one contribution was removed.
        restored = visible_claims(self.route, changed={self.first[0]: 2})
        self.assertEqual(held_projection(saved, restored), permitted)
        with self.assertRaises(ValueError):
            held_projection(saved, denied, pair_limit=3)
        self.route.release(self.first[-1], "abort", 0)
        self.assertEqual(held_projection(saved, visible_claims(self.route)), permitted)
        self.assertEqual(held_projection(saved, visible_claims(self.route))[1],
                         (F(3, 5), 1, F(3, 5)))
        self.assertEqual(held_projection((saved[0]._replace(floor=F(2, 5)), *saved[1:]),
                                        denied)[0][0], F(2, 5))


class VoiceTests(unittest.TestCase):
    def test_reinitialization_cannot_rewrite_a_proof_playback_or_late_completion(self):
        line, subject = Line(), Turn()
        route = Route({"x"})
        route.install("en", {"x": line})
        live = route.request("en", "x", subject)
        self.assertTrue(route.finish(live, 1, (8, 8)))
        line.__init__(data=b"bad packet")
        self.assertEqual(route.playing[live[0]][4], Line())
        self.assertEqual(route.proof, (1, Line()))
        self.assertTrue(route.finish(route.request("en", "x", subject), 1))
        late = route.request("en", "x", subject)
        subject.__init__(turn=11)
        route.release(Turn(), "line_skipped", 16)
        self.assertFalse(route.finish(late, 1))
        self.assertFalse(route.playing)
        self.assertIsNone(route.acknowledge(True, 400))
        self.assertIsNone(route.acknowledge(live[0], 400.0))
        self.assertIs(route.acknowledge(live[0], 400), live)

    def test_skip_stays_bound_from_physical_input_through_seal(self):
        if __package__:
            from . import test_m7_cinema as cinema
        else:
            import test_m7_cinema as cinema
        turn = cinema.Turn()
        controls = cinema.Controls(cinema.Focus(turn))
        controls.event(1, "skip")
        turn.__init__(turn=11)
        self.assertEqual(controls.seal(), (cinema.Vote(1, cinema.Turn(), kind="LineSkip"),))

    def test_exact_turn_required_before_request_and_release(self):
        route = Route({"x"})
        route.install("en", {"x": Line()})
        for alias in (tuple(Turn()), Turn(turn=9.0), Turn(epoch=2**64), Turn(node=2**32),
                      Occurrence(ordinal=False), Occurrence(control=2**64)):
            self.assertIsNone(route.request("en", "x", alias))
            live = route.request("en", "x")
            route.release(alias, "line_skipped", 10)
            self.assertIs(route.pending, live)

    def test_failed_install_keeps_pinned_english_coverage_and_pending_request(self):
        source = {"x": Line(), "y": Line()}
        route = Route(source.keys())
        self.assertTrue(route.install("en", source))
        old = route.request("en", "y")
        del source["y"]
        self.assertFalse(route.install("en", source))
        self.assertTrue(route.finish(old, 1, (8, 8)))
        self.assertEqual(route.request("en", "y")[3], "y")
        with self.assertRaises(TypeError):
            route.mounted["en"][1]["y"] = Line(data=b"changed")

    def test_streaming_key_buffers_can_be_reused_during_cook_and_read(self):
        buffer = bytearray(b"hello")

        def keys():
            for word in (b"hello", b"world"):
                buffer[:] = word
                yield b"u", buffer, b"a"

        root, disk = cook(3, keys())
        buffer[:] = b"aaaaa"
        self.assertEqual(lookup(root, disk.__getitem__, (b"u", b"world", b"a")), 1)

        def read(index):
            buffer[:] = b"world"
            return disk[index]

        buffer[:] = b"hello"
        self.assertEqual(lookup(root, read, (b"u", buffer, b"a")), 0)
        stored = ROW.unpack_from(disk[0][1])[:3]
        route = Route([stored])
        self.assertTrue(route.install("en", {stored: Line()}))
        self.assertTrue(route.finish(route.request("en", stored), 1, (8, 8)))
        with self.assertRaises(ValueError):
            lookup(root, lambda _: (3.0, disk[0][1]), (b"u", b"world", b"a"))

    def test_end_of_turn_cancels_exact_occurrence_before_or_after_start(self):
        for outcome, playing in product(("transition", "terminal_close", "abort"), (False, True)):
            route = Route({"x"})
            route.install("en", {"x": Line()})
            ticket = route.request("en", "x")
            if playing:
                self.assertTrue(route.finish(ticket, 1, (8, 8)))
            route.release(Turn(), outcome, 10)
            route.release(Turn(), outcome, 11)
            self.assertIsNone(route.pending)
            self.assertFalse(route.playing)
            self.assertFalse(route.finish(ticket, 1, (8, 8)))
            self.assertIsNone(route.acknowledge(ticket[0], 393))
            self.assertIs(route.acknowledge(ticket[0], 394), ticket if playing else None)

    def test_cache_hit_requires_immutable_typed_fields_and_current_verifier(self):
        line = Line()
        route = Route({"x"})
        route.install("en", {"x": line})
        self.assertTrue(route.finish(route.request("en", "x"), 1, (8, 8)))
        for change in (dict(data=bytearray(line.data)), dict(offsets=(0, 4.0, 8)),
                       dict(offsets=[0, 4, 8]), dict(trim=30.0), dict(authored=600.0)):
            invalid = line._replace(**change)
            self.assertFalse(admitted(invalid, (8, 8)))
            mounted = route.mounted["en"]
            self.assertFalse(route.install("en", {"x": invalid}))
            self.assertIs(route.mounted["en"], mounted)
        for invalid in (8.0, True, None):
            self.assertFalse(admitted(line, (8, invalid)))
        route.install("en", {"x": line})
        pending = route.request("en", "x")
        for wrong in (True, 1.0, 2):
            self.assertFalse(route.finish(pending, wrong, (8, 8)))
        self.assertTrue(route.finish(pending, 1))

    def test_skip_uses_settled_turn_even_when_voice_key_repeats(self):
        for started in (False, True):
            route = Route({"x"})
            route.install("en", {"x": Line()})
            subject = Turn()
            old = route.request("en", "x", subject)
            route.release(subject, "vote_recorded", 0)
            route.release(subject, "timeline_skipped", 0)
            self.assertIs(route.pending, old)
            if started:
                self.assertTrue(route.finish(old, 1, (8, 8)))
            for field in subject._fields:
                route.release(subject._replace(**{field: 99}), "line_skipped", 16)
            self.assertIs(route.playing.get(old[0]) if started else route.pending, old)
            route.release(subject, "line_skipped", 32)
            self.assertFalse(route.playing)
            self.assertIsNone(route.pending)
            self.assertFalse(route.finish(old, 1, (8, 8)))  # late decode or duplicate completion
            fresh = route.request("en", "x", subject._replace(turn=10))
            route.release(subject, "line_skipped", 48)
            self.assertTrue(route.finish(fresh, 1))
            route.release(subject, "line_skipped", 64)
            self.assertEqual(route.playing, {fresh[0]: fresh})
            self.assertIsNone(route.acknowledge(old[0], 415))
            self.assertIs(route.acknowledge(old[0], 416), old if started else None)
            self.assertIsNone(route.acknowledge(old[0], 416))

    def test_bounded_lookup_across_shards(self):
        # Two variants of the same line straddle the first shard boundary.
        def key(i):
            return b"u", b"L%06d" % ((i + 1) // 2), b"a" if i % 2 else b"b"

        for n in (4095, 4096, 4097, 170000):
            root, disk = cook(7, map(key, range(n)))
            if n == 170000:
                self.assertEqual([entry[2] for entry in root[1]], [4096] * 41 + [2064])
            for index, (_, page) in enumerate(disk):
                self.assertLessEqual(len(page), 64 * 1024)
                for i in (index * LIMIT, min(n, (index + 1) * LIMIT) - 1):
                    reads = []

                    def read(j):
                        reads.append(j)
                        return disk[j]

                    self.assertEqual(lookup(root, read, key(i)), i)
                    self.assertEqual(reads, [index])
            for absent in (key(n), (b"u", key(1)[1], b"c"), (b"v", *key(1)[1:])):
                self.assertIsNone(lookup(root, disk.__getitem__, absent))
        with self.assertRaises(ValueError):
            cook(7, map(key, [*range(4096), 4095]))
        for bad in ((7, b""), (8, disk[1][1]), (7, disk[0][1])):
            with self.assertRaises(ValueError):
                lookup(root, lambda _: bad, key(4096))

    def test_profile_requires_every_range_result(self):
        line = Line()
        self.assertTrue(admitted(line, (8, 24)))  # 16 bits left, then zero
        for tells in ((), (8,), (None, 8), (8, None), (8, 25), (7, 24), (24, 7)):
            self.assertFalse(admitted(line, tells))
        for offsets in ((0, 4, 7), (1, 4, 8), (0, 9, 8), (0, 0, 8)):
            self.assertFalse(admitted(line._replace(offsets=offsets), (8, 8)))
        for toc, header, length, expected in (
                (0x48, 0, 2, True), (0x48, 0x80, 1275, True),
                (0x48, 0, 1276, False), (0x48, 0, 0, False), (0x48, 0, 1, False),
                (0x48, 0x40, 3, False), (0x48, 0xc0, 3, False), (0x49, 0, 3, False)):
            data = line.data[:4] + bytes([toc]) + bytes([header]) * length
            candidate = line._replace(data=data, offsets=(0, 4, len(data)))
            self.assertEqual(admitted(candidate, (8, length * 8)), expected)

    def test_only_latest_occurrence_publishes(self):
        for order in permutations(range(3)):
            route = Route({"x"})
            for locale in ("en", "ja"):
                route.install(locale, {"x": Line()})
            tickets = [route.request(language, "x") for language in ("ja", "en", "ja")]
            for i in order:
                self.assertEqual(route.finish(tickets[i], 1, (8, 8)), i == 2)
            self.assertFalse(route.finish(tickets[2], 1))
            self.assertEqual(list(route.playing.values()), [tickets[2]])

    def test_reuse_only_the_proof_after_cancellation(self):
        route = Route({"x"})
        route.install("en", {"x": Line()})
        stale = route.request("en", "x")
        fresh = route.request("en", "x")
        self.assertFalse(route.finish(stale, 1, (8, 8)))
        self.assertFalse(route.playing)
        self.assertTrue(route.finish(fresh, 1))
        self.assertEqual(list(route.playing.values()), [fresh])

    def test_uninstall_and_reinstall_do_not_revive_pending_work(self):
        route = Route({"x", "y"})
        route.install("ja", {"x": Line()})
        self.assertFalse(route.install("en", {"y": Line()}))
        self.assertIsNone(route.request("ja", "x"))
        self.assertTrue(route.install("en", {"x": Line(), "y": Line()}))
        self.assertFalse(route.install("en", {}))
        with self.assertRaises(ValueError):
            route.uninstall("en")
        self.assertEqual(route.request("ja", "y")[1], "en")
        live = route.request("ja", "x")
        self.assertTrue(route.finish(live, 1, (8, 8)))
        pending = route.request("ja", "x")
        route.uninstall("ja")
        self.assertFalse(route.finish(pending, 1))
        route.install("ja", {"x": Line()})
        self.assertFalse(route.finish(pending, 1))
        fresh = route.request("ja", "x")
        self.assertTrue(route.finish(fresh, 1))  # cache hit, no new range observations
        self.assertIs(route.playing.pop(live[0]), live)
        self.assertIsNone(route.playing.pop(live[0], None))
        self.assertEqual(list(route.playing.values()), [fresh])

    def test_positive_verdict_scope(self):
        line = Line()
        route = Route({"x"})
        route.install("en", {"x": line})
        self.assertTrue(route.finish(route.request("en", "x"), 1, (8, 8)))
        pending = route.request("en", "x")
        route.revision = 2
        self.assertFalse(route.finish(pending, 1))
        self.assertFalse(route.finish(pending, 2))
        self.assertTrue(route.finish(pending, 2, (8, 8)))
        for change in (dict(data=line.data[:-1] + b"\x03"), dict(offsets=(0, 3, 8)),
                       dict(pre_skip=11, trim=29), dict(profile="other")):
            route.install("en", {"x": line._replace(**change)})
            self.assertFalse(route.finish(route.request("en", "x"), 2))

    def test_smulwb_half_words_and_arithmetic_shift(self):
        edges = (-2**31, -65537, -65536, -32769, -32768, -1, 0, 1, 32767,
                 32768, 65535, 65536, 65537, 2**31 - 1)
        for a, b in product(edges, repeat=2):
            t = (b + 32768) % 65536 - 32768
            low_product = (a & 0xffff) * t
            self.assertTrue(-2**31 <= low_product < 2**31)
            split = (a >> 16) * t + (low_product >> 16)
            signed = int.from_bytes(b.to_bytes(4, "little", signed=True)[:2], "little", signed=True)
            self.assertEqual(split, (a * signed) // 65536)


if __name__ == "__main__":
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    unittest.main()
