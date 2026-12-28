"""D30 / D37. The wrong strap. Optional --native PATH reads a trusted build."""

import argparse
from collections import Counter
from dataclasses import replace
from itertools import product
import json
from pathlib import Path
from random import Random
import subprocess
import sys
import unittest

if __package__:
    from .recollection import oracle as o, studio as s
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from recollection import oracle as o, studio as s


NATIVE = None
EARLIER, TODAY = s.Visit(5, 1), s.Visit(8, 2)
ASK, CHANGE, KEEP = TODAY.select(1, "ask.yesterday"), TODAY.select(2, "ask.change"), TODAY.select(2, "ask.keep")


def change(day, **kwargs):
    sources = list(TODAY.sources)
    sources[day - 4] = replace(sources[day - 4], **kwargs)
    return replace(TODAY, sources=tuple(sources))


def bench(last, demo, **options):
    choices = dict(teach=True, study=True, clearance=True, cover=True, carrier=1)
    choices.update(options)
    return s.workshop(last, demo, **choices)


class Workshop(unittest.TestCase):
    def test_all_private_openings(self):
        counts, slates = Counter(), []
        for first, late in product(range(8), product((0, 1), repeat=4)):
            cuts = s.history(first, late)
            self.assertEqual(cuts, s.history(first, late, reference=True))
            result = bench(cuts[-1], 1)
            self.assertEqual(result, bench(cuts[-1], 1, reference=True))
            actual = result[0].packing[0]
            y = [day.packing[0] for day in cuts]
            self.assertEqual([day.packing[1] for day in cuts], list(late))
            signs = sum(value << j for j, value in enumerate(y))
            slates.append((signs, actual))
            topic = s.opening(cuts[:2], EARLIER)
            draft = s.propose(cuts, topic, TODAY, ASK)
            self.assertIsNotNone(draft)
            reply = s.present(cuts, draft, TODAY, TODAY, acknowledge=True)
            self.assertIsNotNone(reply)
            # Copying the latest report and having a guarantee differ.
            counts["old"] += y[1] == actual
            counts["latest"] += y[3] == actual
            if o.analyze(4, 11, signs & 11, 3).basis:
                counts["certain"] += 1
                self.assertEqual(y[3], actual)
                self.assertEqual(reply.prediction(), actual)
            else:
                self.assertIsNone(reply.prediction())
        self.assertEqual(counts, dict(old=64, latest=96, certain=8))
        self.assertEqual([v for k, v in slates if k & 11 == 9], [1] * 4)
        for kept in (3, 9, 10, 8):
            self.assertEqual({v for k, v in slates if k & kept == 9 & kept}, {0, 1})

    def test_lesson_and_next_day_cover(self):
        cuts = s.history()
        self.assertEqual([day.packing for day in cuts], [(1, 0), (0, 1), (1, 1), (1, 1)])
        for demo in (0, 1):
            lesson, first, relief, second = bench(cuts[-1], demo)
            self.assertEqual((lesson.lessons, first.extra_capacity), (1, 0))
            self.assertEqual(lesson.trained_on, (8 * demo, 0))
            self.assertEqual((relief.covering, second.extra_capacity), (demo, demo))
            self.assertEqual(lesson.wages, relief.wages)
            self.assertEqual(relief.wages, (2, 2, 2))
            self.assertEqual(lesson.histories[0], relief.histories[0])
            self.assertEqual(lesson.packing, (1, 1))
        self.assertEqual(cuts, s.history())

    def test_independent_decisions(self):
        last = s.history()[-1]
        for change in (dict(teach=False), dict(study=False), dict(clearance=False), dict(carrier=0)):
            result = bench(last, 1, **change)
            self.assertEqual(result, bench(last, 1, reference=True, **change))
            lesson, first, relief, second = result
            self.assertEqual((lesson.lessons, relief.covering, second.extra_capacity), (0, 0, 0))
            self.assertEqual(first.extra_capacity, int("carrier" not in change))
        self.assertEqual(bench(last, -1)[0].lessons, 0)
        # Lise can choose a loop today even after a truthful report of a cross.
        adopted = bench(last, 1, packer=0, carrier=0)[0]
        self.assertEqual((adopted.packing, adopted.lessons, adopted.trained_on), ((0, 0), 1, (0, 0)))
        self.assertEqual(bench(last, 0, packer=0, carrier=0)[0].learned, (0, -1))
        today, _, later, offer = bench(last, 1, cover=False)
        self.assertEqual(today, bench(last, 1)[0])
        self.assertEqual((later.covering, offer.extra_capacity), (0, 0))


class Conversation(unittest.TestCase):
    def setUp(self):
        self.cuts = s.history()
        self.topic = s.opening(self.cuts[:2], EARLIER)
        self.draft = s.propose(self.cuts, self.topic, TODAY, ASK)
        self.reply = s.present(self.cuts, self.draft, TODAY, TODAY, acknowledge=True)

    def test_acknowledgement_is_not_direct_work(self):
        self.assertEqual(self.topic.guess, 0)
        self.assertEqual(self.topic.question(), ("Nell", "Speculate", "A loop, then? Could I try one?"))
        self.assertEqual(self.draft.plan(), (8, 11, 8))
        words = s.present(self.cuts, self.draft, TODAY, TODAY, acknowledge=False)
        self.assertEqual(words.line, ("Lise", "AssertKnown", "I made a cross yesterday."))
        self.assertEqual(words.line, self.reply.line)
        self.assertEqual(words.reading(), (0, 0, 0))
        self.assertIsNone(words.prediction())
        self.assertIsNone(s.respond(self.cuts, words, TODAY, TODAY, CHANGE))
        self.assertEqual(self.reply.reading(), (8, 11, 0))
        self.assertEqual(self.reply.prediction(), 1)
        answer = s.respond(self.cuts, self.reply, TODAY, TODAY, CHANGE)
        self.assertEqual(answer, ("Nell", "Speculate", "I might have it backwards. May I try a cross?"))
        self.assertIn("loop", s.respond(self.cuts, self.reply, TODAY, TODAY, KEEP).text)
        self.assertEqual(self.cuts, s.history())
        self.assertEqual(self.cuts[-1].learned, (-1, -1))

    def test_hidden_fitting_and_uninformed_listener(self):
        other = s.history(6)
        self.assertNotEqual(other[2].packing, self.cuts[2].packing)
        self.assertNotEqual(other[-1].histories, self.cuts[-1].histories)
        self.assertEqual(s.opening(other[:2], EARLIER), self.topic)
        self.assertEqual(s.propose(other, self.topic, TODAY, ASK), self.draft)
        hidden = change(6, direct=False, retired=8, expiry=7)
        self.assertEqual(s.present(other, self.draft, hidden, hidden, acknowledge=True), self.reply)
        self.assertEqual(o.analyze(4, 8, 8, 8), (0, 0, 0))
        self.assertIsNone(s.propose(other, None, TODAY, ASK))

    def test_words_and_their_deductions_need_scope(self):
        self.assertEqual(o.implications(2, 3, 1), ((1, 6, 8), 0))
        self.assertEqual(o.implications(4, 11, 9), ((1, 6, 8, 16, 32), 0))
        # The alternative loop answer would leave the fifth and sixth
        # presentations open. Suppressing just the cross would reveal it.
        self.assertEqual(o.implications(4, 11, 1), ((1, 6, 8, 48), 0))
        self.assertEqual(o.implications(4, 11), ((1, 6, 8, 16, 32), 0))
        # Check the compressed group test against all protected projections.
        for (n, requested), (groups, _) in s.IMPLICATIONS.items():
            words = tuple(product((0, 1), repeat=n + 3))
            outputs = [tuple(sum(w[j:j+3]) >= 2 for j in range(n) if requested & (1 << j))
                       for w in words]
            for secret in range(1, 128):
                views = [tuple(bit for j, bit in enumerate(w) if secret & (1 << j)) for w in words]
                leaked = len(set(zip(outputs, views))) < len(set(outputs)) * len(set(views))
                self.assertEqual(any(secret & g == g for g in groups), leaked)
        # Neither middle bit alone is exposed. Together they must differ.
        for group in (1, 6, 8, 70):
            self.assertIsNone(s.opening(self.cuts[:2], replace(EARLIER, protected=(group,))))
        for bit in (16, 32):
            blocked = replace(TODAY, protected=(bit,))
            for cuts in (self.cuts, s.history(5, (0, 0, 0, 0))):
                self.assertIsNone(s.propose(cuts, self.topic, blocked, ASK))
        private = replace(TODAY, speculate=False)
        self.assertEqual(s.present(self.cuts, self.draft, TODAY, private, acknowledge=True), self.reply)
        self.assertIsNone(s.respond(self.cuts, self.reply, TODAY, private, CHANGE))

    def test_recheck_both_boundaries(self):
        blocked = [
            replace(TODAY, present=s.PAIR + ("Guest",)), replace(TODAY, present=("Lise", "Guest")),
            replace(TODAY, willing=(True, False)), replace(TODAY, willing=(False, True)),
            replace(TODAY, clear=False), replace(TODAY, ordinary=11), replace(TODAY, joint=False),
            replace(TODAY, revision=2), replace(TODAY, interval=2), replace(TODAY, session=3),
        ]
        for day in (4, 5, 7):
            for edit in (dict(disclose=False), dict(direct=False), dict(live=False),
                         dict(expiry=8), dict(retired=1, paths=2), dict(paths=0), dict(revision=2)):
                blocked.append(change(day, **edit))
            extra = change(day, paths=2)
            self.assertEqual(s.present(self.cuts, self.draft, extra, extra, acknowledge=True), self.reply)
        for denied in blocked:
            for a, b in ((TODAY, denied), (denied, TODAY)):
                self.assertIsNone(s.present(self.cuts, self.draft, a, b, acknowledge=True))
                self.assertIsNone(s.respond(self.cuts, self.reply, a, b, CHANGE))
        # New direct proof after withdrawal needs fresh preparation.
        renewal = change(7, retired=1, revision=2)
        self.assertIsNone(s.present(self.cuts, self.draft, renewal, renewal, acknowledge=True))
        fresh = s.propose(self.cuts, self.topic, renewal, ASK)
        self.assertEqual(s.present(self.cuts, fresh, renewal, renewal, acknowledge=True).prediction(), 1)

    def test_complete_axis_and_eligible_rule(self):
        a, b, c, d = self.cuts
        for cuts in ((a, b, d), (a, c, b, d), (a, b, b, d), (a, b, replace(c, branch=2), d),
                     (a, b, replace(c, decisions=(1, 1)), d), (replace(a, sample=(1, 1)), b, c, d),
                     s.history(branch=2)):
            self.assertIsNone(s.propose(cuts, self.topic, TODAY, ASK))

    def test_same_dates_from_different_histories(self):
        # The same three reports would predict a cross. This other day
        # seven really leads to a loop, and cannot follow the earlier cuts.
        other = s.history(5, (1, 0, 1, 0))
        mixed = self.cuts[:3] + other[3:]
        self.assertEqual(mixed[-1].packing[0], self.cuts[-1].packing[0])
        self.assertEqual(bench(mixed[-1], 1)[0].packing[0], 0)
        self.assertIsNone(s.propose(mixed, self.topic, TODAY, ASK))
        self.assertIsNone(s.present(mixed, self.draft, TODAY, TODAY, acknowledge=True))
        self.assertIsNone(s.respond(mixed, self.reply, TODAY, TODAY, CHANGE))

    def test_interruption_and_stable_options(self):
        for choices in (s.ASK, s.TRY):
            self.assertLessEqual(len(choices), 4)
            self.assertIn("leave", choices)
        for option in ("silence", "leave"):
            self.assertIsNone(s.propose(self.cuts, self.topic, TODAY, TODAY.select(1, option)))
            self.assertIsNone(s.respond(self.cuts, self.reply, TODAY, TODAY, TODAY.select(2, option)))
        self.assertIsNone(s.propose(self.cuts, self.topic, replace(TODAY, volunteer=False), ASK))
        self.assertIsNone(s.propose(self.cuts, self.topic, TODAY, EARLIER.select(1, s.ASK[0])))
        malformed = ((True,) + ASK[0][1:], "ask.yesterday")
        self.assertIsNone(s.propose(self.cuts, self.topic, TODAY, malformed))
        alternate = s.history(branch=2)
        other = s.opening(alternate[:2], replace(EARLIER, branch=2))
        visit = replace(TODAY, branch=2)
        self.assertIsNone(s.propose(alternate, other, visit, ASK))
        self.assertIsNotNone(s.propose(alternate, other, visit, visit.select(1, s.ASK[0])))
        stale = replace(TODAY, session=1)
        self.assertIsNone(s.propose(self.cuts, self.topic, stale, stale.select(1, s.ASK[0])))
        self.assertIsNone(s.respond(self.cuts, self.reply, TODAY, TODAY, ASK))
        continuous = s.opening(self.cuts, TODAY)
        direct = s.propose(self.cuts, continuous, TODAY, ASK)
        self.assertEqual(direct.plan(), self.draft.plan())

    def test_truthful_answer_can_leave_both_defaults_open(self):
        cuts = s.history(5, (0, 0, 0, 0))
        draft = s.propose(cuts, self.topic, TODAY, ASK)
        reply = s.present(cuts, draft, TODAY, TODAY, acknowledge=True)
        self.assertEqual(reply.line.text, "I made a loop yesterday.")
        self.assertIsNone(reply.prediction())
        self.assertIsNone(s.respond(cuts, reply, TODAY, TODAY, CHANGE))
        self.assertIsNone(s.present(cuts, self.draft, TODAY, TODAY, acknowledge=True))
        self.assertIsNone(s.respond(cuts, self.reply, TODAY, TODAY, CHANGE))
        wrong_words = self.reply._replace(line=reply.line)
        self.assertIsNone(s.respond(self.cuts, wrong_words, TODAY, TODAY, CHANGE))


class Recognition(unittest.TestCase):
    def test_older_evidence_can_save_one_new_clause(self):
        signs = 0b1001100  # oldest first as written 0011001
        self.assertEqual(o.analyze(7, 127, signs, 0).basis, 0b1011000)
        result = o.analyze(7, 127, signs, 0b0110111)
        self.assertEqual((result.basis, result.needed), (0b1010110, 0b1000000))
        for lost, expected in ((2, 0b1011000), (8, 0b1010110), (10, 0)):
            keep = 127 ^ lost
            self.assertEqual(o.analyze(7, keep, signs & keep, 0).basis, expected)

    def test_reject_invalid_values(self):
        for args in ((True, 0, 0, 0), (3, True, 0, 0), (3, 0, -1, 0), (3, 5, 2, 0),
                     (2, 0, 0, 1), (64, 1 << 64, 0, 0), (65, 0, 0, 0), (4, 2, 2, 2.0),
                     (5, 27, 9, 3)):
            self.assertRaises(ValueError, o.analyze, *args)
        for kwargs in (dict(session=True), dict(day=6), dict(session=1 << 32), dict(willing=(1, 1)),
                       dict(ordinary=16), dict(protected=(128,)), dict(volunteer=1), dict(present=iter(s.PAIR))):
            self.assertRaises(ValueError, replace, TODAY, **kwargs)
        self.assertRaises(ValueError, s.Source, revision=1 << 64)
        self.assertRaises(ValueError, s.history, bram=(0, 1, 1, True))
        self.assertRaises(ValueError, TODAY.select, 1, "ask.change")

    def test_recollection_readback(self):
        rng = Random(7)
        cases = [(0, 0, 0, 0), (5, 27, 9, 3), (7, 127, 76, 55)]
        for a in range(16):
            cases.extend((4, a, c, h) for c, h in product(range(16), repeat=2) if not (c | h) & ~a)
        for n in range(1, 65):
            a = rng.getrandbits(n)
            cases.append((n, a, rng.getrandbits(n) & a, rng.getrandbits(n) & a))
        cases.append((64, 0xAAAAAAAAAAAAAAAB, 0x8888888888888889, 0))
        expected = []
        for args in cases:
            try:
                row = o.analyze(*args)
            except ValueError as exc:
                self.assertEqual(str(exc), "contradictory reports")
                expected.append(None)
            else:
                expected.append({name: f"{mask:016x}" for name, mask in row._asdict().items()})
        self.assertEqual(len(cases), 693)
        self.assertIsNone(expected[1])
        self.assertEqual(expected[-1]["needed"], "aaaaaaaaaaaaaaab")
        if NATIVE:
            cmd = [NATIVE, "--json"]
            data = "".join("%d %d %d %d\n" % case for case in cases).encode("ascii")
            self.assertEqual(json.loads(subprocess.check_output(cmd, input=data)), expected)
            for bad in (b"65 0 0 0", b"1 0 1 0", b"4 11 9 3\n1 0 0 1", b"1 -1 0 0",
                        b"64 18446744073709551616 0 0", b"1 1 0 0 0", b"1 0 0 0\n" * 8193):
                result = subprocess.run(cmd, input=bad, capture_output=True)
                self.assertEqual((result.returncode, result.stdout), (2, b""))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--native", type=Path)
    options, rest = parser.parse_known_args()
    if options.native:
        NATIVE = str(options.native.resolve(strict=True))
    unittest.main(argv=[sys.argv[0], *rest])
