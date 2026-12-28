"""D37/D19/D41 turn-to-media reference. Synthetic selectors and signed take
identities are inputs. No Fluent, recording quality, codec or residency proof.
"""
from copy import deepcopy
from itertools import permutations
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_dialogue_normal as dialogue
    from . import test_m7_voice as voice
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_dialogue_normal as dialogue
    import test_m7_voice as voice


EVENT = Struct("<5I2H5I4H8BI")
PRIVATE = Struct("<II3Q")
Occurrence, Take = voice.Occurrence, voice.Take
ASSET, SCHEMA = Occurrence().asset, 71
UNIT, LINE = "harbor", "lamps"


def operands(revision, count):
    # One unsigned integer and two unused slots for this schema.
    if type(count) is not int or count not in (1, 2, 3):
        raise ValueError("outside cooked domain")
    return PRIVATE.pack(revision, SCHEMA, count, 0, 0)


class Receipt(NamedTuple):
    run: int
    epoch: int
    control: int
    row: bytes

    def read(self):
        # One row, ordinal zero. No handle into live world state.
        if (type(self.row) is not bytes or len(self.row) != EVENT.size + PRIVATE.size
                or any(type(n) is not int or not 0 <= n < 2**64
                       for n in (self.run, self.epoch, self.control))):
            raise ValueError("invalid receipt framing")
        e = EVENT.unpack(self.row[:EVENT.size])
        revision, schema, count, _, _ = PRIVATE.unpack(self.row[EVENT.size:])
        if (e[1:5] != (ASSET, dialogue.LIT, 11, 22) or any(e[5:10]) or any(e[12:-1])
                or (e[-1] << 32 | e[11]) != self.control or schema != SCHEMA
                or self.row[EVENT.size:] != operands(revision, count)):
            raise ValueError("unbound turn or malformed operands")
        return Occurrence(self.run, self.epoch, e[0], e[2], e[10], revision, e[1], self.control, 0), count


class Guide(dialogue.Ward):
    def __init__(self):
        super().__init__()
        self.lamps = 1
        self.step()
        self.step()
        self.step(*self.release(self.owner))

    def light(self, available):
        # Preflight the entire LIGHT -> LIT path before spending the edge.
        if available < EVENT.size + PRIVATE.size:
            raise OverflowError("receipt credit")
        edge, _ = self.release(self.owner)
        next_count = self.lamps + 1
        values = operands(edge.target.revision, next_count)
        control = self.control
        if edge.choice != dialogue.LIGHT or self.step(edge) != ["commit"]:
            raise ValueError("not settled")
        self.lamps = next_count
        t = self.at
        event = EVENT.pack(t.session, ASSET, t.node, 11, 22, *([0] * 5),
                           t.turn, control & 0xffffffff, *([0] * 12), control >> 32)
        return Receipt(t.run, t.epoch, control, event + values)


# Fixture leaves. Two and three resolve to the SAME English branch but
# different approved recordings. Variant IDs are opaque and locale-local.
BRANCH = {"ar": ("one", "two", "few"), "en": ("one", "other", "other"),
          "ja": ("other", "other", "other")}
TEXT_BANKS = {"ar", "en"}
SCRIPT = {"en": (("e4", "One lamp"), ("e8", "Two lamps"), ("e3", "Three lamps")),
          "ja": (("j9", "一灯"), ("j1", "二灯"), ("j5", "三灯"))}


def approved(locale, count):
    variant, transcript = SCRIPT[locale][count - 1]
    key = UNIT, LINE, variant
    identity = (locale, key, transcript, BRANCH[locale][count - 1], ASSET, SCHEMA)
    # Stand-ins for the release root's exact cue, trim, phoneme and track digests.
    tracks = tuple((identity, role, 600) for role in ("cue", "phonemes", "A24", "AK4"))
    return key, Take(identity=identity, sidecars=tracks)


ENGLISH = dict(approved("en", i) for i in (1, 2, 3))


class Grant(NamedTuple):
    occurrence: Occurrence
    recipient: int
    interval: int


class Lookup(NamedTuple):
    # Share the existing pending slot. Route.release cancels either stage
    # by the occurrence in its final field, before or after key selection.
    serial: object
    occurrence: Occurrence


class Viewer:
    """Trusted dispatcher for one recipient. Only authorized jobs escape."""
    def __init__(self, receipt, issued, current, recipient, *, confirmed=True):
        self.issued, self.current = issued, current
        self.recipient, self.confirmed = recipient, confirmed
        self.turn, count = receipt.read()
        self._count = count if self.allowed() else None
        self.text_job = self.caption = None
        self.audio = voice.Route(ENGLISH.keys())
        self.audio.install("en", ENGLISH)

    def allowed(self):
        def matches(grant):
            return (type(grant) is Grant and type(grant.recipient) is int
                    and type(grant.interval) is int and grant.interval > 0
                    and type(grant.occurrence) is Occurrence
                    and voice.valid_turn(grant.occurrence)
                    and grant.recipient == self.recipient and grant.occurrence == self.turn)
        return (self.confirmed is True and type(self.recipient) is int and matches(self.issued)
                and matches(self.current) and self.issued.interval == self.current.interval)

    def text(self, locale):
        if self._count is None or not self.allowed():
            return None
        supplier = locale if locale in TEXT_BANKS else "en"
        self.text_job = (object(), supplier, BRANCH[supplier][self._count - 1], self._count)
        return self.text_job

    def show(self, job):
        if job is None or job is not self.text_job or not self.allowed():
            return False
        self.caption, self.text_job = job[1:], None
        return True

    def request(self, locale, unreadable=()):
        if type(locale) is not str or self._count is None or not self.allowed():
            return None
        route = self.audio
        lookup = Lookup(object(), self.turn)
        route.pending = lookup
        mounts = {lang: route.mounted.get(lang) for lang in (locale, "en")}
        # Test both possible recordings against the same fault stream. A
        # failed search for the optional key can consume an English failure.
        candidates = {language: approved(language, self._count)
                      for language, mount in mounts.items() if language in SCRIPT and mount}
        try:
            for language, key in unreadable:
                if language in candidates and key == candidates[language][0]:
                    del candidates[language]
            # Even the terminal next() may supersede, release or replace a mount.
            if (self.audio is not route or route.pending is not lookup or not self.allowed()
                    or self.turn != lookup.occurrence or any(
                        route.mounted.get(lang) is not mount for lang, mount in mounts.items())):
                return None
            for language, (key, take) in candidates.items():
                if mounts[language][1].get(key) == take:
                    # Recompute the English variant from the same sealed operands.
                    return route.request(language, key, self.turn)
            return None
        finally:
            if route.pending is lookup:
                route.pending = None

    def play(self, job):
        return (type(job) is tuple and len(job) == 6 and self.allowed() and job[-1] == self.turn
                and self.audio.finish(job, self.audio.revision, (8, 8)))


class UtteranceBinding(unittest.TestCase):
    def setUp(self):
        self.world = Guide()
        self.receipt = self.world.light(96)
        self.turn, self.count = self.receipt.read()
        self.grant = Grant(self.turn, self.world.owner, 23)

    def viewer(self):
        return Viewer(self.receipt, self.grant, self.grant, self.world.owner)

    def test_one_pass_failures_cover_both_recordings_in_either_order(self):
        english, japanese = ((lang, approved(lang, 2)[0]) for lang in ("en", "ja"))
        v = self.viewer()
        v.audio.install("ja", dict([approved("ja", 2)]))
        for faults in permutations((english, japanese)):
            pending = v.request("en")
            self.assertIsNone(v.request("ja", iter(faults)))
            self.assertFalse(v.play(pending))
        self.assertEqual(v.request("ja", iter([japanese]))[1], "en")
        self.assertEqual(v.request("ja", iter([english]))[1], "ja")
        # The optional mount is present but lacks the selected variant.
        v.audio.install("ja", dict([approved("ja", 3)]))
        self.assertIsNone(v.request("ja", iter([english])))
        self.assertIsNone(v.audio.pending)
        self.assertTrue(v.show(v.text("ar")))

    def test_pinned_take_and_permission_survive_source_reuse(self):
        v = self.viewer()
        key, take = approved("ja", 2)
        self.assertTrue(v.audio.install("ja", {key: take}))
        job = v.request("ja")
        take.__init__(sidecars=())
        v.turn.__init__(turn=99)
        v.issued.__init__(interval=24)
        self.assertEqual(job[3:5], approved("ja", 2))
        self.assertEqual(job[-1], self.receipt.read()[0])
        self.assertEqual(v.issued.interval, 23)
        self.assertTrue(v.play(job))
        for malformed in (list(take.sidecars), (*take.sidecars[:-1], (*take.sidecars[-1][:2], 600.0))):
            self.assertFalse(v.audio.install("ja", {key: take._replace(sidecars=malformed)}))
        self.assertIs(v.audio.mounted["ja"][1][key], take)

    def test_revocation_before_fault_scan_finishes(self):
        v = self.viewer()

        def faults():
            yield "en", approved("en", 3)[0]
            v.current = None

        self.assertIsNone(v.request("en", faults()))
        self.assertIsNone(v.audio.pending)

    def test_late_lookup_cannot_replace_a_new_request_or_restart_a_skipped_turn(self):
        v = self.viewer()
        v.audio.install("ja", dict([approved("ja", 2)]))
        newer = []

        def supersede():
            yield "en", approved("en", 3)[0]
            newer.append(v.request("ja"))

        self.assertIsNone(v.request("en", supersede()))
        self.assertIs(v.audio.pending, newer[0])
        self.assertTrue(v.play(newer[0]))
        self.assertEqual(newer[0][1], "ja")
        for reason in ("line_skipped", "transition", "terminal_close", "abort"):
            v = self.viewer()

            def cancel():
                yield "en", approved("en", 3)[0]
                v.audio.release(v.turn, reason, 10)

            self.assertIsNone(v.request("en", cancel()))
            self.assertIsNone(v.audio.pending)
            self.assertFalse(v.audio.playing)

    def test_reload_during_lookup_keeps_started_voice_and_invalidates_only_old_scan(self):
        v = self.viewer()
        live = v.request("en")
        self.assertTrue(v.play(live))
        same = dict([approved("ja", 2)])
        v.audio.install("ja", same)

        def replace():
            yield "ja", approved("ja", 3)[0]
            v.audio.uninstall("ja")
            v.audio.install("ja", same)

        self.assertIsNone(v.request("ja", replace()))
        self.assertIsNone(v.audio.pending)
        self.assertIs(v.audio.playing[live[0]], live)
        self.assertTrue(v.play(v.request("ja")))

    def test_one_settlement_two_languages_and_later_write(self):
        self.assertEqual((self.receipt.control, self.count), (2**32, 2))
        self.world.lamps = 3  # a later write before release
        for language, branch in (("ar", "two"), ("en", "other"), ("de", "other")):
            v = self.viewer()
            self.assertTrue(v.show(v.text(language)))
            self.assertEqual(v.caption, ("ar" if language == "ar" else "en", branch, 2))
            job = v.request("en")
            self.assertTrue(v.play(job))
            self.assertEqual(job[3:5], approved("en", 2))
            self.assertEqual(job[4].identity[2:4], ("Two lamps", "other"))
            self.assertNotEqual(job[3], approved("en", self.world.lamps)[0])

    def test_identical_sim_through_close(self):
        traces = []
        for mode in ("playing", "pending", "captions", "denied"):
            w = Guide()
            receipt = w.light(96)
            grant = None if mode == "denied" else self.grant
            v = Viewer(receipt, grant, grant, w.owner)
            self.assertEqual(v.show(v.text("ar")), mode != "denied")
            # A failed read after successful install. Never credit this
            # degradation as English coverage at activation.
            faults = {("en", approved("en", 2)[0])} if mode == "captions" else ()
            job = v.request("ja", faults)
            self.assertEqual(job is None, mode in ("denied", "captions"))
            if mode == "playing":
                self.assertTrue(v.play(job))
            w.step()
            self.assertEqual(w.step(*w.release(w.owner)), ["commit"])
            v.current = None  # normal confirmed transition retires this turn
            self.assertFalse(v.play(job))
            self.assertEqual(w.step(*w.release(w.owner)), ["commit"])
            self.assertFalse(w.mutex)
            traces.append((receipt, vars(w)))
        for trace in traces[1:]:
            self.assertEqual(trace, traces[0])

    def test_recompute_english_key_and_pin_its_own_tracks(self):
        key, ja = approved("ja", 2)
        wrong_key, other = approved("ja", 3)
        foreign = approved("en", 2)[1].sidecars
        for optional, language in (({}, "en"), ({key: ja}, "ja"), ({wrong_key: other}, "en"),
                                   ({key: other}, "en"), ({key: ja._replace(authored=599)}, "en"),
                                   ({key: ja._replace(sidecars=foreign)}, "en")):
            v = self.viewer()
            self.assertFalse(v.audio.install("en", dict([approved("en", 2)])))
            v.audio.install("ja", optional)
            job = v.request("ja")
            self.assertTrue(v.play(job))
            self.assertEqual(job[1], language)
            self.assertEqual(job[3:5], approved(language, 2))
            v.audio.uninstall("ja")
            self.assertIs(v.audio.playing[job[0]], job)

    def test_only_current_recipient_and_occurrence(self):
        for field in self.turn._fields:
            stale = self.turn._replace(**{field: getattr(self.turn, field) + 1})
            grant = self.grant._replace(occurrence=stale)
            v = Viewer(self.receipt, grant, grant, grant.recipient)
            self.assertIsNone(v._count)
            self.assertIsNone(v.text("ar"))
            self.assertIsNone(v.request("ja"))
        for confirmed, recipient, current in ((False, self.world.owner, self.grant),
                                              (True, 99, self.grant),
                                              (True, self.world.owner, None)):
            v = Viewer(self.receipt, self.grant, current, recipient, confirmed=confirmed)
            self.assertIsNone(v._count)
            self.assertIsNone(v.text("ar"))
            self.assertIsNone(v.request("en"))
        v = self.viewer()
        text, job = v.text("ar"), v.request("en")
        v.current = v.issued._replace(interval=24)  # withdrawal then regrant
        self.assertFalse(v.show(text))
        self.assertFalse(v.play(job))
        self.assertFalse(v.caption or v.audio.playing)

    def test_independent_publication_across_aba(self):
        for texts in permutations(range(3)):
            for voices in permutations(range(3)):
                v = self.viewer()
                v.audio.install("ja", dict([approved("ja", 2)]))
                labels = [v.text(lang) for lang in ("ar", "en", "ar")]
                jobs = [v.request(lang) for lang in ("en", "ja", "en")]
                for i, j in zip(texts, voices):
                    self.assertEqual(v.show(labels[i]), i == 2)
                    self.assertEqual(v.play(jobs[j]), j == 2)
                self.assertEqual(v.caption, ("ar", "two", 2))
                self.assertEqual(list(v.audio.playing.values()), [jobs[2]])
                self.assertFalse(v.show(labels[2]))
                self.assertFalse(v.play(jobs[2]))

    def test_same_turn_in_new_control_requires_its_own_grant(self):
        fields = list(EVENT.unpack_from(self.receipt.row))
        fields[11] += 1
        moved = self.receipt._replace(control=self.receipt.control + 1,
                                      row=EVENT.pack(*fields) + self.receipt.row[EVENT.size:])
        self.assertEqual(moved.read()[0], self.turn._replace(control=moved.control))
        for receipt, recipient, confirmed in ((moved, self.world.owner, True),
                                               (self.receipt, self.world.owner, 1),
                                               (self.receipt, float(self.world.owner), True)):
            viewer = Viewer(receipt, self.grant, self.grant, recipient, confirmed=confirmed)
            self.assertIsNone(viewer.text("en"))
            self.assertIsNone(viewer.request("ja"))
        viewer = self.viewer()
        job = viewer.text("en")
        viewer.current = self.grant._replace(occurrence=self.turn._replace(ordinal=False))
        self.assertFalse(viewer.show(job))

    def test_concurrent_receipts_pay_for_each_private_companion(self):
        remaining = []
        for intents in (8, 64):
            available = min(5120, 10240 - intents * 72 - 16 * 32) - 128 - 32  # IM3 header and one BT2 result
            turns = 4 * len(self.receipt.row)
            remaining.append(available - turns)
            # A fourth scalar in every turn requires four further u64s.
            expanded = turns + 4 * Struct("<Q").size
            self.assertEqual(expanded + remaining[-1] - available, 32)
        self.assertEqual(remaining, [4576, 4576])
        spec = (Path(__file__).resolve().parents[1] / "m7-capacity.md").read_text(encoding="utf-8")
        fixture = next(line for line in spec.splitlines() if "Concurrent receipt test." in line)
        self.assertIn(f"`{remaining[0]:,} B` on both profiles", fixture)

    def test_private_span_budget_and_corruption(self):
        self.assertEqual((EVENT.size, PRIVATE.size), (64, 32))
        for sessions, intents, expected in ((4, 8, 4736), (32, 64, 2048)):
            available = min(5120, 10240 - intents * 72 - 16 * 32)
            self.assertEqual(available - sessions * len(self.receipt.row), expected)
        w = Guide()
        before = deepcopy(vars(w))
        with self.assertRaises(OverflowError):
            w.light(95)
        self.assertEqual(vars(w), before)
        for value in (0, 4, True, 2.0, "2"):
            with self.assertRaises(ValueError):
                operands(8, value)
        for raw in (self.receipt.row[:-1], self.receipt.row + b"\0", bytearray(self.receipt.row)):
            self.assertRaises(ValueError, self.receipt._replace(row=raw).read)
        for offset in (*range(4, 36), *range(40, 64), 68, 80, 88):
            corrupt = bytearray(self.receipt.row)
            corrupt[offset] ^= 1
            with self.assertRaises(ValueError):
                self.receipt._replace(row=bytes(corrupt)).read()


if __name__ == "__main__":
    unittest.main()
