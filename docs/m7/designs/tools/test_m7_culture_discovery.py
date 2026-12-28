"""D44 S101/S103 scalar planning fixtures. No engine or save-format claims."""

from collections import Counter
from itertools import permutations, product
import json
from typing import NamedTuple
import unittest


def cook(program, funded_matches):
    """Each rule lists the actor/occasion pairs it can match and eight SO3 weights."""
    if len(program) > 64:
        raise ValueError("SO3 program")
    matches = Counter()
    totals = [0] * 8
    for contexts, weights in program:
        matches.update(contexts)
        if len(weights) != 8 or any(type(w) is not int for w in weights):
            raise ValueError("SO3 weights")
        for channel, weight in enumerate(weights):
            totals[channel] += abs(weight)
    if max(matches.values(), default=0) > funded_matches or max(totals) > 32767:
        raise ValueError("matching rules or channel bound")


REGIONS = {"river": ("first_bowl", "offer_guest"),
           "cedar": ("first_bowl", "leave_absent"),
           "foundry": ("credit", "name_apprentices")}
SERVICES = ("healing", "lighting", "travel", "storage", "water", "enchantment",
            "flight", "divination")


def in_owner_order(events):
    """A serial ordinal identifies one committed occurrence, including on redelivery."""
    ordered = {}
    for event in events:
        ordinal, *fields = event
        if type(ordinal) is not int or ordinal < 0:
            raise ValueError("invalid occurrence")
        previous = ordered.setdefault(ordinal, fields)
        # A numeric 1 is not the same authorization as True on redelivery.
        if previous != fields or any(type(a) is not type(b) for a, b in zip(previous, fields)):
            raise ValueError("conflicting occurrence")
    return [ordered[key] for key in sorted(ordered)]


def replay(events):
    """Rebuild personal and institutional choices in SO2 commit order."""
    choices, lessons, lodging = {}, set(), set()
    for actor, verb, practice, value in in_owner_order(events):
        key = actor, practice
        if verb == "teach":
            lessons.add((key, value))
        elif verb == "grant":
            lodging.add((actor, value))
        elif verb == "reject":
            choices[key] = None  # Deliberate dissent must shadow a local suggestion.
        elif verb in ("adopt", "adapt", "vote"):
            if (verb == "vote") != (actor == "guild"):
                raise ValueError("wrong decision owner")
            if practice == "recipe" and verb != "vote" and (key, value) not in lessons:
                raise ValueError("unknown recipe")
            choices[key] = value
        else:
            raise ValueError("event")
    return choices, lodging


def suggestion(choices, actor, region):
    practice, local = REGIONS[region]
    return choices.get((actor, practice), local)


def meal_view(viewer, acts, grants):
    """Only an observed, still disclosed exchange can affect this invitation."""
    visible = [act for root, act, witnesses in acts if viewer in witnesses and (viewer, root) in grants]
    return tuple(visible), "mediate" if visible and visible[-1] == "slight" else "invite"


def sava(register, fluency, threshold, interpreter, confirmed):
    """A lesson or a disclosed translation can clarify a phrase, never confirm it."""
    if fluency < threshold and interpreter is not True:
        return "ask", False
    if register == "toast":
        return "honor", False
    if register == "quay":
        return "offer", confirmed is True
    raise ValueError("register")


def pilgrimage(enabled, *, road, waystone, lodging, lanterns, chosen):
    """One uninterrupted trip. Routes include current staffing and authorization."""
    routes = {"road"} if road else set()
    if "travel" in enabled and waystone:
        routes.add("waystone")
    if not routes or not lodging or lanterns < 1:
        return {"local_memorial"}, lanterns
    return routes, lanterns - int(chosen in routes)


class RegionalPractice(unittest.TestCase):
    def test_overlapping_cook_bounds_cover_the_whole_program(self):
        bowl = ("guest", "first_bowl")
        other = ("host", "first_bowl")
        zero = (0,) * 8
        rows = [({bowl}, zero)] * 8 + [({other}, zero)] * 8 + [(set(), zero)] * 48
        cook(rows, 8)
        with self.assertRaises(ValueError):
            cook(rows + [(set(), zero)], 8)
        ninth = rows[:-1] + [({bowl, other}, zero)]
        with self.assertRaises(ValueError):
            cook(ninth, 8)
        cook(ninth, 9)
        for invalid in (zero[:-1], (0.5,) + zero[1:], (False,) + zero[1:]):
            with self.assertRaises(ValueError):
                cook([({bowl}, invalid)], 8)
        for lane in range(8):
            unit = tuple(int(i == lane) for i in range(8))
            high = tuple(32767 * u for u in unit)
            # Cancellation in the final score cannot excuse an overflowing subset.
            cook([({bowl}, high), (set(), high[::-1])], 8)
            with self.assertRaises(ValueError):
                cook([({bowl}, high), (set(), tuple(-u for u in unit))], 8)

    def test_commit_order_migration_and_mixed_household_restore(self):
        events = [(1, "guest", "adopt", "first_bowl", "leave_absent"),
                  (2, "guest", "grant", "lodging", "inn"),
                  (3, "guest", "adapt", "first_bowl", "share_second"),
                  (4, "guest", "reject", "first_bowl", None),
                  (5, "host", "adopt", "first_bowl", "offer_guest")]
        self.assertEqual(suggestion(replay(events[:1])[0], "guest", "river"), "leave_absent")
        self.assertEqual(suggestion(replay(events[:3])[0], "guest", "cedar"), "share_second")
        for order in permutations(events):
            choices, grants = replay(json.loads(json.dumps(order)))
            self.assertEqual(grants, {("guest", "inn")})
            for region in ("river", "cedar"):
                self.assertIsNone(suggestion(choices, "guest", region))
                self.assertEqual(suggestion(choices, "host", region), "offer_guest")
            self.assertEqual(suggestion(choices, "guest", "foundry"), "name_apprentices")
            self.assertEqual(suggestion(choices, "successor", "cedar"), "leave_absent")

    def test_lesson_and_vote_cannot_enroll_an_apprentice_or_successor(self):
        lesson = [(1, "baker", "teach", "recipe", "blend"),
                  (2, "peer", "teach", "recipe", "blend")]
        self.assertFalse(replay(lesson)[0])
        events = lesson + [(3, "baker", "adapt", "recipe", "blend"),
                           (4, "peer", "reject", "recipe", None),
                           (5, "guild", "vote", "recipe", "blend")]
        expected = {("baker", "recipe"): "blend", ("peer", "recipe"): None,
                    ("guild", "recipe"): "blend"}
        for cut in range(len(events) + 1):
            restored = json.loads(json.dumps(events[:cut]))
            self.assertEqual(replay(restored + events[cut:])[0], expected)
        with self.assertRaises(ValueError):
            replay(events + [(6, "successor", "adopt", "recipe", "blend")])
        with self.assertRaises(ValueError):
            replay(events + [(6, "successor", "vote", "recipe", "blend")])
        self.assertEqual(replay(events + events)[0], expected)
        with self.assertRaises(ValueError):
            replay(events + [(4, "peer", "adopt", "recipe", "blend")])

    def test_hidden_slight_and_repair_do_not_change_bystander_reply(self):
        acts = [(1, "slight", {"host", "aunt"}), (2, "apology", {"host"})]
        grants = set(product(("host", "aunt", "neighbor"), (1, 2)))
        self.assertEqual(meal_view("host", acts, grants), (("slight", "apology"), "invite"))
        self.assertEqual(meal_view("aunt", acts, grants), (("slight",), "mediate"))
        empty = meal_view("neighbor", [], grants)
        self.assertEqual(meal_view("neighbor", acts, grants), empty)
        acts.append((3, "slight", {"aunt", "host"}))
        self.assertEqual(meal_view("host", acts, grants), meal_view("host", acts[:2], grants))
        grants.remove(("aunt", 1))
        self.assertEqual(meal_view("aunt", acts, grants), empty)

    def test_ambiguous_toast_cannot_accept_an_offer(self):
        self.assertEqual(sava("quay", 2, 3, 1, True), ("ask", False))
        self.assertEqual(sava("quay", 3, 3, True, 1), ("offer", False))
        for register, confirmed in product(("toast", "quay"), (False, True)):
            self.assertEqual(sava(register, 2, 3, False, confirmed), ("ask", False))
            expected = ("offer", confirmed) if register == "quay" else ("honor", False)
            self.assertEqual(sava(register, 2, 3, True, confirmed), expected)
            self.assertEqual(sava(register, 3, 3, False, confirmed), expected)

    def test_voluntary_practice_and_closed_pilgrimage_in_nine_worlds(self):
        profiles = {"mundane": (), "selective": ("healing", "lighting"), "widespread": SERVICES}
        for region, profile in product(REGIONS, profiles):
            with self.subTest(region=region, profile=profile):
                practice, local = REGIONS[region]
                choices, _ = replay([(1, "guest", "reject", practice, None)])
                self.assertIsNone(suggestion(choices, "guest", region))
                self.assertEqual(suggestion(choices, "host", region), local)
                enabled = profiles[profile]
                offer = dict(road=True, waystone=False, lodging=True, lanterns=1, chosen=None)
                self.assertEqual(pilgrimage(enabled, **offer), ({"road"}, 1))
                offer.update(chosen="road")
                self.assertEqual(pilgrimage(enabled, **offer), ({"road"}, 0))
                offer.update(road=False, waystone=True)
                options = {"waystone"} if profile == "widespread" else {"local_memorial"}
                self.assertEqual(pilgrimage(enabled, **offer), (options, 1))
                offer.update(chosen="waystone")
                self.assertEqual(pilgrimage(enabled, **offer), (options, int(profile != "widespread")))
                offer.update(lodging=False)
                self.assertEqual(pilgrimage(enabled, **offer), ({"local_memorial"}, 1))


TRACES = ("flood_seam", "new_footing")
ORCHARD = (7, 127)  # Recorded LC5 realm and habitat.


def approach(enabled, *, dry, legal, season, verdict, licensed, available, jammed):
    """Read the published local decision. No biomass estimate or second census."""
    paths = {"ridge"}
    if (dry is True and legal is True and type(season) is int and type(verdict) is tuple
            and verdict == (ORCHARD, season, True) and type(verdict[1]) is int
            and verdict[2] is True and all(type(n) is int for n in verdict[0])):
        paths.add("reed_bank")
    preview = ("divination" in enabled and licensed is True and available is True and jammed is False)
    return paths, preview


class Record(NamedTuple):
    root: str
    trace: str
    source: str = "inspection"
    site: str = "bell_tower"
    confirmed: bool = True
    history: str = "valley"
    branch: str = "main"


def journal(viewer, records, disclosures):
    """Rebuild after retraction. Keep attributed claims separate from observations."""
    roots, accounts = {}, set()
    for rec in records:
        if (rec.confirmed is not True or rec.site != "bell_tower" or rec.history != "valley"
                or rec.branch != "main" or type(rec.root) is not str or not rec.root
                or (viewer, rec) not in disclosures):
            continue
        if rec.source == "inspection" and rec.trace in TRACES:
            if roots.setdefault(rec.root, rec.trace) != rec.trace:
                raise ValueError("conflicting inspection root")
        elif rec.source in ("ledger", "ferrymaster"):
            accounts.add((rec.root, rec.trace))
    observed = set(roots.values())
    conclusions = {"replacement"} if observed == set(TRACES) else set()
    return observed, accounts, conclusions


class Seal(NamedTuple):
    location: str = "alcove"
    disposition: str = "open"
    archive_reader: str = ""
    salvage_open: bool = True


def settle(seal, requests):
    """One title holder and one seal. Requests carry the owner's serial order."""
    for actor, action, permit, owner, funded in in_owner_order(requests):
        if seal.disposition != "open" or funded is not True or permit is not True or owner != "guild":
            continue
        if seal.location in ("lost", "destroyed"):
            if action == "unresolved":
                seal = Seal(seal.location, action, "", False)
        elif seal.location == "alcove":
            if action == "return":
                seal = Seal("guild", action, actor, False)
            elif action == "protect":
                seal = Seal("alcove", action, "", False)
    return seal


class BellTower(unittest.TestCase):
    def test_all_service_subsets_and_both_orders_with_and_without_optional_sources(self):
        ledger = Record("book", "rescue", "ledger")
        witness = Record("pilot", "silence", "ferrymaster")
        image = Record("preview", "new_footing", "scry")
        for mask in range(1 << len(SERVICES)):
            enabled = {name for i, name in enumerate(SERVICES) if mask & (1 << i)}
            paths, preview = approach(enabled, dry=False, legal=True, season=1,
                                      verdict=(ORCHARD, 1, True), licensed=True, available=True, jammed=False)
            self.assertEqual(paths, {"ridge"})
            self.assertEqual(preview, bool(mask & 128))
            for order, book, living in product(permutations(TRACES), (0, 1), (0, 1)):
                sources = [ledger] * book + [witness] * living
                claims = {(row.root, row.trace) for row in sources}
                rows = sources + [image] * preview + [Record(t, t) for t in order]
                grants = {("player", row) for row in rows}
                self.assertEqual(journal("player", rows[:-1], grants), ({order[0]}, claims, set()))
                self.assertEqual(journal("player", rows, grants), (set(TRACES), claims, {"replacement"}))
                self.assertEqual(journal("late_join", rows, grants), (set(), set(), set()))

    def test_no_cross_site_or_hearsay_proof_and_retraction(self):
        seam, footing = [Record(t, t) for t in TRACES]
        copy = Record("book", "replacement", "ledger")
        grants = {("reader", row) for row in (seam, footing, copy)}
        for invalid in (seam, footing._replace(site="nursery"), footing._replace(history="abandoned"),
                        footing._replace(confirmed=False), footing._replace(confirmed=1),
                        footing._replace(branch="fork"), footing._replace(root=""), copy):
            disclosed = grants | {("reader", invalid)}
            self.assertFalse(journal("reader", [seam, invalid], disclosed)[2])
        altered = footing._replace(root=seam.root)
        self.assertFalse(journal("reader", [seam, altered], grants)[2])
        with self.assertRaises(ValueError):
            journal("reader", [seam, altered], grants | {("reader", altered)})
        unsigned = copy._replace(confirmed=False)
        self.assertFalse(journal("reader", [unsigned], {("reader", unsigned)})[1])
        self.assertEqual(journal("reader", [copy, copy], grants)[1], {("book", "replacement")})
        rows = [seam, footing]
        self.assertEqual(journal("reader", rows, grants)[2], {"replacement"})
        grants.remove(("reader", footing))
        self.assertEqual(journal("reader", rows, grants), journal("reader", [seam], grants))

    def test_recheck_reed_bank_and_scry_independently_at_entry(self):
        # Recorded LC5 cut, replant, recovery, then expiry. At season 3 only two
        # of the 3.5 moth units are adult. Never reopen from a stale success.
        decisions = [(1, (ORCHARD, 1, False), False), (3, (ORCHARD, 3, False), False),
                     (1, (ORCHARD, True, True), False), (1, (ORCHARD, 1, 1), False),
                     (5, (ORCHARD, 5, True), True), (6, (ORCHARD, 5, True), False),
                     (5, ((7, 128), 5, True), False), (5, None, False)]
        for flags, (season, verdict, eligible) in product(product((False, True), repeat=5), decisions):
            dry, legal, permit, active, clear = flags
            paths, preview = approach(SERVICES, dry=dry, legal=legal, season=season, verdict=verdict,
                                      licensed=permit, available=active, jammed=not clear)
            open_bank = dry and legal and eligible
            self.assertEqual(paths, {"ridge", "reed_bank"} if open_bank else {"ridge"})
            self.assertEqual(preview, permit and active and clear)

    def test_one_disposition_across_race_restore_and_replay(self):
        initial = Seal()
        for first, second in permutations(("protect", "return")):
            requests = [(1, "rival", first, True, "guild", True), (2, "player", second, True, "guild", True)]
            expected = (Seal("guild", first, "rival", False) if first == "return"
                        else Seal("alcove", first, "", False))
            for delivery in permutations(requests):
                result = settle(initial, delivery)
                self.assertEqual(result, expected)
                restored = Seal(*json.loads(json.dumps(result)))
                self.assertEqual(settle(restored, requests), expected)
                self.assertEqual(settle(initial, requests[1:]).disposition, second)
            for checks in ((False, "guild", True), (True, "other", True), (True, "guild", False),
                           (1, "guild", True), (True, "guild", "no")):
                blocked = (1, "rival", first, *checks)
                self.assertEqual(settle(initial, [blocked]), initial)
                self.assertEqual(settle(initial, [blocked, requests[1]]).disposition, second)
            for ordinal in (True, -1, 1.0):
                with self.assertRaisesRegex(ValueError, "occurrence"):
                    settle(initial, [(ordinal, *requests[0][1:])])
        for missing in ("lost", "destroyed"):
            absent = Seal(missing)
            claims = [(1, "player", "return", True, "guild", True),
                      (2, "rival", "protect", True, "guild", True)]
            self.assertEqual(settle(absent, claims), absent)
            closed = settle(absent, [(3, "player", "unresolved", True, "guild", True)])
            self.assertEqual(settle(closed, claims), Seal(missing, "unresolved", "", False))

    def test_redelivery_requires_identical_authorizations(self):
        valid = (1, "rival", "return", True, "guild", True)
        self.assertEqual(settle(Seal(), [valid, valid]), settle(Seal(), [valid]))
        for index, value in product((3, 5), (1, 1.0)):
            invalid = (*valid[:index], value, *valid[index + 1:])
            for delivery in permutations((valid, invalid)):
                with self.assertRaisesRegex(ValueError, "conflicting occurrence"):
                    settle(Seal(), delivery)

    def test_disputed_title_and_retracted_evidence_after_a_joint_survey(self):
        seal = Seal()
        requests = [(1, "player", "return", True, "disputed", True),
                    (2, "rival", "return", True, "guild", True),
                    (3, "player", "return", True, "guild", True)]
        self.assertEqual(settle(seal, requests[:1]), seal)
        rows = [Record(t, t) for t in TRACES]
        grants = {("player", rows[0]), ("rival", rows[1])}
        for actor in ("player", "rival"):
            self.assertFalse(journal(actor, rows, grants)[2])
        grants.add(("player", rows[1]))
        self.assertEqual(journal("player", rows, grants)[2], {"replacement"})
        won = settle(seal, requests)
        self.assertEqual(won, Seal("guild", "return", "rival", False))
        restored = Seal(*json.loads(json.dumps(won)))
        grants.remove(("player", rows[1]))
        self.assertFalse(journal("player", rows, grants)[2])
        self.assertEqual(settle(restored, requests), won)


if __name__ == "__main__":
    unittest.main()
