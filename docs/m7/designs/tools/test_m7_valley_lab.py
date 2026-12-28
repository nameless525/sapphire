"""D41, D44. Read-only controls on all published Studio experiments."""
from contextlib import redirect_stdout
from html.parser import HTMLParser
from io import StringIO
import json
from pathlib import Path
from random import Random
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_valley as cli, valley
    from .valley import agency, kettle, review, studio
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import m7_valley as cli
    import valley
    from valley import agency, kettle, review, studio


def expected(i):
    # Direct Boolean rule on the 13 authored factors. An open workshop whose
    # first strap trial fails misses one of the four essential dates. A paid
    # porter can substitute, except for the final date at the cutoff itself.
    plant, flood, permit, ack, short, vote, staff, boards, heavy, early, porter, clash, kept = (
        bool(i & (1 << b)) for b in range(13))
    sailed = (plant and permit) or not flood
    signed = sailed and not kept and ack
    built = not sailed and short and vote and staff and boards
    delivered = early and (porter or (built and not clash) or signed)
    return (delivered, delivered and heavy, delivered and not heavy, sailed, built, signed)


class OfflinePage(unittest.TestCase):
    def test_local_assets_navigation_and_labels(self):
        class Page(HTMLParser):
            def handle_starttag(self, tag, attrs):
                elements.append((tag, dict(attrs)))

        elements = []
        design = Path(__file__).resolve().parent.parent
        source = (design / "m7-valley-lab.html").read_text(encoding="utf-8")
        page = Page()
        page.feed(source)
        page.close()
        ids = [el["id"] for _, el in elements if "id" in el]
        self.assertEqual(len(ids), len(set(ids)))
        panels = [el for tag, el in elements if tag == "section" and el.get("class") == "experiment"]
        self.assertEqual([el["id"] for el in panels if "hidden" not in el], ["winter"])
        self.assertEqual([el["id"] for el in panels],
                         ["winter", "kettle", "gangway", "alley", "trade",
                          "hook", "shade", "watch", "load", "light"])
        links = [el["href"] for tag, el in elements if tag == "a"]
        self.assertTrue(all(href.startswith("#") and href[1:] in ids for href in links))
        self.assertTrue(all("#" + el["id"] in links for el in panels))
        csp, = (el["content"] for tag, el in elements if tag == "meta"
                and el.get("http-equiv") == "Content-Security-Policy")
        for policy in ("default-src 'none'", "script-src 'self'", "style-src 'self'"):
            self.assertIn(policy, map(str.strip, csp.split(";")))
        bundle = [source]
        assets = []
        for tag, el in elements:
            if tag not in ("link", "script"):
                continue
            path = (design / el["src" if tag == "script" else "href"]).resolve()
            self.assertEqual(path.parent, studio.HERE.resolve())
            self.assertTrue(path.is_file())
            assets.append(path.name)
            if tag == "script":
                self.assertIn("defer", el)
                bundle.append(path.read_text(encoding="utf-8"))
        self.assertEqual(len(set(assets)), len(assets))
        self.assertEqual(assets[-1], "lab.js")
        for el in panels:
            target = 'id="' + el["aria-labelledby"] + '"'
            self.assertEqual(sum(text.count(target) for text in bundle), 1, target)

class ValleyLab(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = studio.read()
        tables = [0] * len(review.GOALS)
        for i in range(8192):
            for k, value in enumerate(expected(i)):
                tables[k] |= value << i
        cls.survey = review.Survey(agency.Cube(review.NAMES), tuple(tables), False)

    def test_all_winter_inputs_and_explanations(self):
        data = self.data
        self.assertEqual(data["version"], 1)
        self.assertEqual(tuple(data["names"]), review.NAMES)
        self.assertEqual(len(data["cases"]), 8192)
        self.assertEqual(studio.render(data).encode("ascii"), (studio.HERE / "winter.js").read_bytes())
        self.assertEqual(data["summary"], dict(self.survey.summary(), checked=True))
        self.assertEqual(tuple(data["summary"]["totals"][g] for g in review.GOALS),
                         (2392, 1196, 1196, 5120, 192, 1280))
        target = self.survey.target("complete")
        cube = self.survey.cube
        for i, (story, why, edit) in enumerate(data["cases"]):
            published = studio.expand(data, i, 10)
            g = published["freight"]
            actual = (g["status"] == "complete", g["schedule"] == ["paid shift", "reduced days"],
                      g["schedule"] == ["stall", "stall"], bool(published["ferry"]["boarded"]),
                      bool(published["society"]["opened_on"]), g["acknowledged"])
            self.assertEqual(actual, expected(i), i)
            other = (cube.full ^ target) if actual[0] else target
            reasons = tuple(data["tables"]["reasons"][why])
            edits = tuple(data["tables"]["edits"][edit])
            self.assertEqual(cube.edits(i, other), edits, i)
            self.assertEqual(cube.sufficient(i, target), reasons, i)
            # The antichains are dual. Every reason blocks each reversal
            # and dropping any of its facts leaves a named reversal unblocked.
            self.assertTrue(all(f & r for f in reasons for r in edits))
            for f in reasons:
                self.assertTrue(all(any(f & r == 1 << bit for r in edits)
                                    for bit in agency.members(f)), i)

    def test_actions_after_the_last_usable_slot(self):
        exhausted = late = settled = 0
        for i in range(8192):
            frame = studio.expand(self.data, i, 9)
            g = frame["freight"]
            if g["status"] == "complete":
                settled += 1
                self.assertNotIn("Review the cutoff terms", frame["actions"])
            elif g["mode"] != "none":
                self.assertEqual(frame["actions"], ["Review the cutoff terms", "Read the delivery ledger"])
                if review.case(i).last_day == 9:
                    exhausted += 1
                else:
                    late += 1
            self.assertNotIn("Check the next booked freight date", frame["actions"])
        self.assertEqual((exhausted, late, settled), (24, 2416, 2392))
        for i in (3062, 2290):
            self.assertIn("Check the next booked freight date", studio.expand(self.data, i, 8)["actions"])

    def test_dates_are_reversible_without_replaying_ui_rules(self):
        rng = Random(0xD41)
        sample = [0, 511, 767, 1012, 1014, 1023, 2036, 3062, 5119, 8191]
        sample += rng.sample(range(8192), 30)
        for i in sample:
            runner = valley.start(review.case(i), reference=True)
            for day in range(1, 11):
                cut = runner.advance(day)
                want = cut.summary()
                if day == 10:
                    want["visits"] = [cut.visit(a).summary() for a in review.VISITS]
                result = studio.expand(self.data, i, day)
                self.assertEqual(studio.compact(result), studio.compact(want), (i, day))
                for j, row in enumerate(result["timeline"]):
                    self.assertTrue(all(0 <= p < j for p in row["parents"]))

    def test_cli_scopes_are_owner_projections_only(self):
        for i in (1012, 1014, 1023):
            for day in (1, 3, 4, 10):
                cut = valley.start(review.case(i)).advance(day)
                for name, n in review.READERS.items():
                    output = StringIO()
                    with redirect_stdout(output):
                        cli.main(["case", str(i), "--as", name, "--day", str(day)])
                    self.assertEqual(studio.compact(json.loads(output.getvalue())), studio.compact(cut.view(n)))
                    if name != "operator":
                        self.assertNotIn("Kit", output.getvalue())
                    self.assertNotIn("case", output.getvalue())
                    self.assertNotIn("parents", output.getvalue())

    def test_reasons_have_concrete_counterexamples(self):
        for i in (0, 511, 1012, 1014, 1023, 3062, 8191):
            for k, goal in enumerate(review.GOALS):
                report = self.survey.why(i, goal)
                for row in report["reasons"]:
                    for fact, witness in row["witnesses"].items():
                        changes = self.survey.cube.labels(i ^ witness)
                        self.assertEqual(set(row["facts"]).intersection(changes), {fact})
                        self.assertNotEqual(expected(i)[k], expected(witness)[k])
        frozen = self.survey.why(1012, fixed=("flood", "delivered"))
        self.assertEqual(frozen["edits"], [dict(change=("alternate",), case=2036)])
        self.assertFalse(self.survey.why(511, fixed=("last_day",))["edits"])

    def test_expired_or_unauthorized_notice_cannot_guide_delivery(self):
        aligned = review.replacement()
        self.assertEqual(aligned["table"], 0b1001)
        self.assertEqual(aligned["policy"], {0: (0,), 2: (1,)})
        self.assertIsNone(aligned["obstruction"])
        for blind in (review.replacement(in_time=False), review.replacement(readable=False)):
            self.assertEqual(blind["obstruction"], (0, {0: 2, 1: 0}))
            self.assertEqual(blind["information"], ())
        self.assertEqual(review.replacement(offers=(0,))["obstruction"], (2, {0: 2}))

    def test_no_partial_or_unconfirmed_publication(self):
        for i in (-1, True, 1.5, 8192):
            self.assertRaises(ValueError, review.case, i)
        book = studio.Book()
        self.assertRaises(ValueError, book.collect, 1, ())
        self.assertRaises(ValueError, book.publish, self.survey)
        self.assertRaises(ValueError, review.outcomes, valley.start().advance(9))
        with patch.object(review, "start", side_effect=[valley.start(review.case(0)), valley.start(review.case(1))]):
            self.assertRaisesRegex(ValueError, "replay mismatch", review.sweep, verify=True)

    def test_interactive_cases_use_the_current_owners(self):
        self.assertEqual(self.data["watch"], studio.rescue.summary())
        self.assertEqual(self.data["lessons"], studio.lessons())
        self.assertEqual(len(self.data["watch"]["cases"]), 144)
        self.assertEqual(len(self.data["lessons"]), 48)
        self.assertEqual(self.data["reply"]["timely"]["table"], 9)

    def test_complete_kettle_catalogue_against_independent_decisions(self):
        book = self.data["kettle"]
        self.assertEqual(tuple(book["axes"]), kettle.NAMES)
        self.assertEqual((len(book["nodes"]), len(book["outcomes"]), book["root"]), (81, 79, 80))
        self.assertEqual([row[1] for row in book["spans"]], [[[0, 120]], [[0, 119]]])
        for j, (axis, a, b) in enumerate(book["nodes"]):
            self.assertNotEqual(a, b)
            for ref in (a, b):
                self.assertTrue(-len(book["outcomes"]) <= ref < j)
                if ref >= 0:
                    self.assertLess(axis, book["nodes"][ref][0])
        covered = set()
        for i in range(1 << 15):
            (short, mist, reserved, cold, keep, decline, wrong, blind, off, stop, away,
             absent, quiet, save, pass_up) = (bool(i & (1 << j)) for j in range(15))
            cue = not short and not mist
            lesson = cue and not (reserved or cold or keep or decline)
            trained = lesson and not wrong
            shift = trained and not off
            missed = shift and not stop and away
            lit = shift and not stop and not away
            tea = lit and not absent
            sketch = lesson and not blind and (lit or away)
            buyer = sketch and not save
            player = not buyer and not pass_up
            result = kettle.expand(book, i)
            covered.add(id(result))
            self.assertEqual(result["quay"], "-" + ("-" if short else "+") + "++" +
                             ("?" if mist else "-") + "--", i)
            self.assertEqual(result["sketch"], "+++?+" + ("+" if not lesson else "?" if blind else "-")
                             + ("-" if lit or away else "+"), i)
            self.assertEqual((result["lise"], result["lesson"], result["trained"], result["relief"],
                              result["missing"], result["late"], result["together"], result["invite"]),
                             (6*cue, lesson, trained, shift, 7*missed, 7*lit, tea, tea and not quiet), i)
            self.assertEqual((result["yuni"], result["ochre"], result["wages"], result["charcoal"]),
                             (7*sketch, buyer, 2-2*buyer, 1-cold-lit), i)
            board = result["player"]
            self.assertEqual(board["crew"], ["Nell" if lit else "Lise", "Bram"])
            self.assertEqual(board["slots"], [5, 6, 8] if lesson else [5, 6, 7, 8])
            self.assertEqual((board["coins"], board["ochre"], board["stock"]),
                             (2-2*player, player, 1-buyer-player), i)
        self.assertEqual(len(covered), len(book["outcomes"]))

    def test_kettle_interventions_and_narrow_views(self):
        for args in ([], ["--change", "mist"], ["--change", "fit", "--change", "elsewhere"]):
            result = cli.run(cli.parse(["kettle", *args]))
            player = cli.run(cli.parse(["kettle", *args, "--as", "Player"]))
            self.assertEqual(result["player"], player)
            self.assertFalse({"memory", "missing", "errand", "invite", "quay", "sketch"} & player.keys())
        for bad in (-1, True, kettle.SIZE):
            self.assertRaises(ValueError, kettle.expand, self.data["kettle"], bad)
        self.assertRaises(ValueError, kettle.compact, [0])

    def test_rack_and_cloth_are_exact_history_exports(self):
        for key, module in (("hook", studio.baskets), ("shade", studio.shade)):
            with self.subTest(section=key):
                self.assertEqual(studio.compact(self.data[key]), studio.compact(module.studio()))

    def test_ford_pixels_and_quay_inputs_are_independent(self):
        samples = self.data["optics"]
        full = studio.visibility.ford_lab()
        self.assertEqual(studio.compact(samples), studio.compact(studio.optics()))
        for v, view in enumerate(samples["ford"]["views"]):
            for k, pair in enumerate(view["images"]):
                for h, runs in enumerate(pair):
                    flat = bytes(value for n, value in runs for _ in range(n))
                    self.assertEqual(len(flat), full["width"] * full["height"])
                    self.assertEqual(flat.hex(), "".join(full["views"][v]["images"][k][h]))
        self.assertEqual(samples["quay"]["paid_shut"]["rooms"][2], [0, 0, 0])
        self.assertGreater(samples["quay"]["paid_open"]["rooms"][2][0], 0)


if __name__ == "__main__":
    unittest.main()
