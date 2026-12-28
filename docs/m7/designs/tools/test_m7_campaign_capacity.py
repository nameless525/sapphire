"""Cross-check D44's design fixtures against the existing owners. No timing evidence."""

from dataclasses import replace
from decimal import Decimal
from itertools import product
import json
from pathlib import Path
import re
import struct
import sys
import unittest

if __package__:
    from . import test_m7_regional_ecology as eco
    from .test_m7_memory import CAPACITY, KIB, MIB, PAGE, ROOT, numbers, subsystem, table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_regional_ecology as eco
    from test_m7_memory import CAPACITY, KIB, MIB, PAGE, ROOT, numbers, subsystem, table


CAMPAIGN = CAPACITY.split('<a id="campaign-capacity"></a>', 1)[1]
HABITATS = eco.MAX_HABITATS
GENERATION = struct.calcsize("<12iHBBIQ")
PAGE_BODY = HABITATS * 2 * GENERATION
PAGE_SPAN = PAGE_BODY + 32
# Canonical D44 lossless 44 B exact-u24 cohort (12 x 3 B u24 + 8 B header = 44 B -> 912 B page).
COMPACT_GENERATION = 12 * 3 + struct.calcsize("<HBBHH")
COMPACT_PAGE_BODY = HABITATS * 2 * COMPACT_GENERATION
COMPACT_PAGE_SPAN = COMPACT_PAGE_BODY + 32


def columns(row):
    return tuple(int(n) for cell in row for n in numbers(cell))


def early_count(n, second, base4, base12, limit, shared=False):
    """WU-only admission for the six probes. None rejects the entire schedule."""
    if (any(type(v) is not int for v in (n, second, base4, base12, limit))
            or type(shared) is not bool or not 1 <= n <= HABITATS
            or not 0 <= second <= n or min(base4, base12, limit) < 0):
        raise ValueError("invalid load")
    # Background includes all ordinary service and worst-case retries. On one
    # physical step the two background sets must be disjoint and charged once.
    publication = 30 + 1 + n
    if shared:
        return 0 if base4 + base12 + n + publication <= limit else None
    minimum = max(0, base12 + publication + second - limit)
    maximum = min(second, limit - base4 - (n - second))
    return minimum if minimum <= maximum else None


def legacy_bloom(region, harvest, invalid=()):
    """Unsplit orchard oracle for legal bloom inputs. Never reads the staged row."""
    q = eco.Q
    lanes = [[a + y, 0, b + z, 0] for a, y, b, z in region.lanes]
    receipts = []
    for order, index, adult, amount in sorted(harvest):
        take = amount if order not in invalid and lanes[index][adult] >= amount else 0
        lanes[index][adult] -= take
        receipts.append((order, take))
    p, m = lanes[0][eco.FA], lanes[1][eco.FA]
    direction = 1 if p + lanes[0][eco.OA] >= 4 * q else -1
    cover = max(0, min(2, region.cover + direction))
    healthy = p >= 4 * q and m >= 3 * q
    rates = (q if healthy else 0, -q if p < 4 * q else q if m < 3 * q else 0, 0, 0)
    after = tuple(eco.refine(tuple(lane), eco.step(sum(lane), rate, eco.CAP), region.season)
                  for lane, rate in zip(lanes, rates))
    return (replace(region, lanes=after, cover=cover, pollinated=healthy,
                    season=region.season + 1, due=region.due + 100),
            tuple(receipts), p // (2 * q) if healthy else 0)


MASKS = struct.Struct("<HH")


def staged_keys(keys, count, masks):
    """Check the frozen schedule at the cut between phases in stable slot order."""
    ids = sorted(eco.habitat_ids(keys))
    first = sum(k < 128 for k in ids)
    if type(count) is not int or not 0 <= count <= len(ids) - first:
        raise ValueError("invalid census cut")
    try:
        selected, ready = MASKS.unpack(masks)
    except (struct.error, TypeError, BufferError) as error:
        raise ValueError("invalid census masks") from error
    if (selected != ((1 << count) - 1) << first
            or ready != selected | ((1 << first) - 1)):
        raise ValueError("inconsistent census masks")
    return tuple(k for i, k in enumerate(ids) if selected & (1 << i))


class CampaignCapacityTests(unittest.TestCase):
    def setUp(self):
        self.work = table(CAMPAIGN, "Campaign probe")
        self.storage = table(CAMPAIGN, "Campaign records")
        keys = [f"LC{i}" for i in range(1, 7)]
        self.assertEqual([row[0] for row in self.storage], keys + ["Combined"])
        self.assertEqual([row[0] for row in self.work],
                         [f"{key} · S10{i}" for i, key in enumerate(keys, 1)] + ["Combined"])
        for rows, start in ((self.work, 2), (self.storage, 1)):
            items = [columns(row[start:]) for row in rows]
            self.assertTrue(all(len(row) == len(items[-1]) for row in items))
            self.assertEqual(tuple(map(sum, zip(*items[:-1]))), items[-1])

    def test_scheduling_and_live_credits(self):
        wu, ops, events, hooks, _, _ = columns(self.work[-1][2:])
        self.assertTrue(all(min(columns(row[2:])) > 0 for row in self.work[:-1]))
        self.assertEqual(columns(self.work[4][2:])[0], HABITATS + 1)
        self.assertEqual((48 - wu, 56 - wu, 48 - ops, 512 // 8 - events), (7, 15, 38, 31))
        # Negative control. Without advance preparation every second-half
        # habitat needs both charges at publication, even on the same wake bit.
        for second_half in range(HABITATS + 1):
            phase4, phase12 = HABITATS - second_half, wu + second_half
            self.assertEqual(phase4 + phase12, wu + HABITATS)
            self.assertEqual(phase12 <= 48, second_half <= 7)
            self.assertGreaterEqual(56 - phase12, 5)
        self.assertIn(f"{wu + HABITATS} WU", CAMPAIGN)
        # Reserve all other issuers' demand. Only a guaranteed retirement at
        # the same commit frees a credit. No transfer from the transient pair.
        def fits(held, retiring=0, due=0):
            return retiring <= held and held - retiring + due + hooks <= 14

        self.assertTrue(fits(4))
        self.assertFalse(fits(5))
        self.assertFalse(fits(4, due=1))
        self.assertTrue(fits(5, retiring=1))
        self.assertFalse(fits(5, retiring=1, due=1))

    def test_split_matches_every_legal_placement_and_preserves_legacy_fits(self):
        fixed = columns(self.work[-1][2:])[0] - HABITATS
        for limit, expected in ((48, (23376, 9428, 123261)), (56, (55190, 11330, 144665))):
            legacy = added = refused = 0
            for n in range(1, HABITATS + 1):
                for second in range(n + 1):
                    # Independently place every possible number in phase 4,
                    # counting one preparation and one fold per habitat.
                    loads = [(n - second + x, fixed + n + second - x)
                             for x in range(second + 1)]
                    for pair in loads:
                        self.assertEqual(sum(pair), fixed + 2 * n)
                    for b4, b12 in product(range(limit + 1), repeat=2):
                        first_fit = next((x for x, (a, b) in enumerate(loads)
                                          if b4 + a <= limit and b12 + b <= limit), None)
                        selected = early_count(n, second, b4, b12, limit)
                        self.assertEqual(selected, first_fit, (limit, n, second, b4, b12))
                        legacy += selected == 0
                        added += selected is not None and selected > 0
                        refused += selected is None
            self.assertEqual((legacy, added, refused), expected)

    def test_both_deadlines_retry_reserve_and_shared_step(self):
        for b4, b12, x in ((44, 1, 4), (38, 7, 10)):
            self.assertEqual(early_count(10, 10, b4, b12, 48), x)
            self.assertEqual((b4 + x, b12 + 51 - x), (48, 48))
            for extra in ((1, 0), (0, 1)):
                self.assertIsNone(early_count(10, 10, b4 + extra[0], b12 + extra[1], 48))
        # All-early would regress this legacy DA fit. Moving work can't
        # rescue a compressed step, even with no other appointments on MC.
        self.assertEqual(early_count(10, 10, 56, 5, 56), 0)
        self.assertIsNone(early_count(10, 10, 0, 0, 48, shared=True))
        self.assertEqual(early_count(10, 10, 2, 3, 56, shared=True), 0)
        self.assertIsNone(early_count(10, 10, 2, 4, 56, shared=True))
        for invalid in ((11, 10, 0, 0), (1, 2, 0, 0), (10, 1, 0, -1)):
            with self.assertRaises(ValueError):
                early_count(*invalid, 48)

    def test_authored_windows_preserve_all_incremental_work(self):
        wu = [columns(row[2:])[0] for row in self.work]
        windows = (wu[0] + wu[1], wu[2] + wu[3] + wu[5], HABITATS, wu[4])
        self.assertEqual(windows, (13, 17, 10, 11))
        self.assertEqual(sum(windows), wu[-1] + HABITATS)
        self.assertIn(f"leaves {48 - max(windows)} WU on MC", CAMPAIGN)
        # Even a configuration that fits separated windows may be rejected
        # when delayed jobs are still occupied or simultaneous actions are due.
        for base in range(49):
            self.assertEqual(all(base + n <= 48 for n in windows), base <= 31)
            self.assertEqual(base + wu[-1] <= 48, base <= 7)

    def test_combined_time_and_deck_replay(self):
        desktop, mobile = columns(self.work[-1][2:])[-2:]
        for bound in (1000 - desktop, 1500 - mobile, 4000 - 4 * mobile):
            self.assertIn(f"{bound:,} µs", CAMPAIGN)
        deck = next(row for row in table(CAPACITY, "Pure all late") if row[0].startswith("R19"))
        late = Decimal(deck[2])
        self.assertLess(late, 1000)
        self.assertGreaterEqual(late + 4 * desktop, 1000)
        self.assertIn(f"{late} to {late + 4 * desktop:,.2f} µs", CAMPAIGN)

    def test_records_and_save_companions(self):
        # Read core, extension, session, buddy-pair overlay and tag limits from D33.
        d33 = subsystem(33)
        contracts, sessions, tags = table(d33, "Remaining bytes inside slice")
        c0, c1, c, e0, e1, e = (int(n.replace(",", "")) for n in re.search(
            r"([\d,]+)/([\d,]+) × (\d+) B cores.*?([\d,]+)/([\d,]+) × (\d+) B extensions",
            contracts[1]).groups())
        s0, s1, s, o0, o1, o = (int(n.replace(",", "")) for n in re.search(
            r"([\d,]+)/([\d,]+) × (\d+) B cores.*?([\d,]+)/([\d,]+) × (\d+) B",
            sessions[1]).groups())
        t0, t1, payload, timer = columns(tags[1:2])
        tag = payload + timer
        # D33 canonical 10/80 x 64 B buddy-pair overlays (PAIRED_128B = 2 x 64 B = 128 B tabletop).
        self.assertEqual((o0, o1, o), (10, 80, 64))
        self.assertEqual((c0, c1, c, e0, e1, e), (160, 1280, 28, 128, 1024, 16))
        self.assertIn("PAIRED_128B", sessions[1])
        counts = columns(self.storage[-1][1:])[:6]
        # Each tabletop overlay in Campaign records reserves one 128 B buddy pair (2 x 64 B slots).
        for caps in ((c0, e0, s0, o0 // 2, t0, 64), (c1, e1, s1, o1 // 2, t1, 512)):
            self.assertTrue(all(request <= capacity for request, capacity in zip(counts, caps)))
        self.assertEqual(o0 - 2 * counts[3], 4)  # 4 x 64 B slots (2 buddy pairs) free on MC.
        self.assertEqual(columns(self.storage[3][1:])[5], 2)  # Maren and Kit
        # D33 mandatory u24 (3 B LE, high 19 gen bits 16..=34) FactToken64 side columns.
        self.assertEqual(((c0 + t0) * 3, (c1 + t1) * 3), (1248, 9984))
        self.assertIn("1,248", d33)
        self.assertIn("9,984", d33)
        # Canonical lossless 44 B / 912 B LC5 cohort (440 B/gen, -400 B vs legacy 1,312 B).
        self.assertEqual((COMPACT_GENERATION, COMPACT_PAGE_BODY, COMPACT_PAGE_SPAN), (44, 880, 912))
        self.assertEqual(PAGE_SPAN - COMPACT_PAGE_SPAN, 400)
        self.assertIn("912 B", subsystem(44))
        self.assertIn("440 B", subsystem(44))
        additional = (KIB + 512, 2 * KIB, 3 * 512, 3 * KIB, 2 * KIB, 2 * KIB)
        for work, row, expected in zip(self.work[:-1], self.storage[:-1], additional):
            with self.subTest(package=row[0]):
                _, _, events, hooks, _, _ = columns(work[2:])
                cores, ext, active, overlays, tags, quests, other, ram, body = columns(row[1:])
                shared = cores * c + ext * e + active * s + overlays * (2 * o) + tags * tag
                quest = quests * (40 + 16 + 2 * 6 + 4)
                self.assertEqual(other, expected)
                common = shared + quest + 8 * events + (128 + 32) * hooks + other
                # u24 generation companions and the lossless 912/880 B LC5 cohort page.
                side = (cores + tags) * 3
                self.assertEqual(ram, common + (COMPACT_PAGE_SPAN if row[0] == "LC5" else 0))
                self.assertEqual(body, common + side + (COMPACT_PAGE_BODY if row[0] == "LC5" else 0))

    def test_market_contention_and_live_payload(self):
        pages, controls, charged, minimum, _ = table(subsystem(25), "Page tail fixture")
        self.assertEqual(GENERATION, 64)
        self.assertIn(f"{PAGE_SPAN:,} B", subsystem(44))
        for tier in (1, 2):
            count, span = columns(pages[tier:tier + 1])
            self.assertEqual(span, PAGE_SPAN)
            reserved, live = numbers(charged[tier])
            self.assertEqual(count * PAGE_SPAN + sum(numbers(controls[tier])), reserved)
            self.assertEqual(count * PAGE_BODY, live)
            # Strictly less than 8% overhead including the header and client controls.
            floor = int(100 * reserved // 108) + 1
            self.assertEqual(numbers(minimum[tier]), [floor])
            if tier == 1:
                # D27 DEN1 needs 256 values and replacements for divergent clocks.
                hot = KIB - 2 * 32 - 16 - 16 * 16
                exceptions = hot // 16
                cold = (256 - 16) * 16
                self.assertEqual(exceptions, 43)
                self.assertEqual(cold + PAGE_BODY, live)
                self.assertGreater(cold + 16 + PAGE_BODY, live)
                self.assertIn(f"{floor - cold:,} B", CAMPAIGN)
                self.assertLess(live - GENERATION, floor)
            else:
                self.assertIn(f"{floor - PAGE_BODY:,} B", CAMPAIGN)

    def test_dirty_limits_use_distinct_stripes(self):
        # Exercise every possible habitat page placement in the MC tail.
        offsets = [48 * KIB - 5504 + i * PAGE_SPAN for i in range(4)]
        stripes = [set(range(p // 512, (p + PAGE_SPAN - 1) // 512 + 1)) for p in offsets]
        self.assertEqual(sorted(map(len, stripes)), [3, 3, 4, 4])
        wide = max(stripes, key=len)
        self.assertGreater(len(wide | set(range(12))), 8192 // 512 - 1)
        # Overlapping writes need a single before-image per distinct stripe.
        self.assertEqual(len(wide | set(range(11)) | {min(wide)}), 15)
        raw = 16 + (6 + 512) * len(wide | set(range(16)))
        self.assertGreater(raw, 10240)
        self.assertIn(f"{raw:,} B", CAMPAIGN)
        rewind = 16 + (6 + 512) * 64
        self.assertLess(rewind - 518, 32 * KIB)
        self.assertGreater(rewind, 32 * KIB)
        self.assertIn(f"{rewind:,} B", CAMPAIGN)
        self.assertIn(f"{rewind - 32 * KIB:,} B", CAMPAIGN)

    def test_scratch_and_receipt_overlap(self):
        probes = len(self.work) - 1
        cue_size = 32 + 192 * (16 + 16 + 40)
        aligned = (cue_size + 63) // 64 * 64
        remaining = 240 * KIB - 8 * (12 * KIB + aligned) - 14 * 128
        self.assertIn(f"{remaining - probes * 2 * KIB:,} B", CAMPAIGN)
        after = [min(5120, 10240 - n * (32 + 40) - 16 * 32) - 128 - 32 - 4 * (64 + 32) - probes * 128
                 for n in (8, 64)]
        self.assertEqual(len(set(after)), 1)
        self.assertIn(f"{after[0]:,} B on MC and DA", CAMPAIGN)

    def test_mobile_generation_pressure(self):
        extra = 2 * (2 * MIB + MIB)
        self.assertIn(f"{extra // PAGE} pages", CAMPAIGN)
        cases = table(CAPACITY, "V4 ML textures / other")
        peaks = [int(numbers(row[1])[0]) + extra for row in cases]
        guard = 1536 * MIB
        self.assertLess(peaks[0], 17 * 1638 * MIB // 20)
        self.assertLess(peaks[1], guard)
        self.assertGreater(peaks[2], guard)
        for value in (peaks[0], peaks[1], guard - peaks[1], peaks[2] - guard):
            self.assertIn(f"{value:,} B", CAMPAIGN)

    def test_production_estimates(self):
        campaign = (ROOT / "m7-campaign.md").read_text(encoding="utf-8")
        production = dict(table(campaign, "Additional work"))
        lines = int(numbers(production["Recording"])[0])
        d37 = subsystem(37)
        audio_s, prosody_s = re.search(
            r"([0-9,]+) B`\*\* audio.*?\+ `([0-9,]+) B` prosody", d37).groups()
        audio, prosody = int(audio_s.replace(",", "")), int(prosody_s.replace(",", ""))
        self.assertEqual((audio, prosody), (1_088_106_250, 142_800_000))
        self.assertIn(f"{audio + prosody:,} B", d37)
        for size, check_campaign in ((audio, False), (prosody, True)):
            scaled, remainder = divmod(size * lines, 170_000)
            self.assertEqual(remainder, 0)
            if check_campaign:
                self.assertIn(f"{scaled:,} B", CAMPAIGN)
            else:
                self.assertEqual(scaled, 7_680_750)
            for takes in (400, lines + 400):
                addition, remainder = divmod(scaled * takes, lines)
                self.assertEqual(remainder, 0)
                if check_campaign:
                    self.assertIn(f"{addition:,} B", CAMPAIGN)
        rehearsal, final, total = numbers(production["Human sessions"])[:3]
        # 4 S-rehearsal runs (with MH Android) + 24 H runs = 2,800 active player hours.
        self.assertEqual((rehearsal, final, total), (4, 8 * 3, 2800))
        self.assertEqual(100 * (rehearsal + final), total)
        self.assertIn(f"{total:,} active player hours", campaign)
        self.assertIn(f"{100 * final:,} fresh hours", CAMPAIGN)


class CensusPlacementTests(unittest.TestCase):
    harvest = ((2, 0, eco.FA, eco.Q), (1, 0, eco.FA, 5 * eco.Q))

    def run_split(self, opening, count, reload, revoked=None, route_open=True):
        """Run one bloom. The work trace excludes diagnostic checks on restore."""
        keys = tuple(opening)
        second = sorted(k for k in keys if k >= 128)
        early = second[:count]
        original = {k: h.save() for k, h in opening.items()}
        published = eco.admit(list(opening.values()))
        routes = ((9, 255, 128, 3 * eco.Q),) if 128 in opening and 255 in opening else ()
        proposals = eco.pin_routes(published, routes, True)
        private, effects = {}, {}
        preparations, service, folds = [], [], []
        harvest = self.harvest

        def prepare(k, phase, invalid=()):
            preparations.append((phase, k))
            row, receipts, ceiling = eco.prepare(published[k], True, harvest, invalid=invalid)
            private[k], effects[k] = row, (receipts, ceiling)

        # The base half-sweeps retain their original ranges. Trace every
        # ordinary appointment, using the orchard math only for detailed IDs.
        def half(phase, start):
            for k in range(start, start + 128):
                service.append((phase, k))
                if k in published:
                    if k not in private:
                        prepare(k, phase)
                    private[k] = eco.finish(private[k], True)

        half(4, 0)
        for k in early:
            prepare(k, 4)
        self.assertEqual({k: h.save() for k, h in published.items()}, original)
        self.assertEqual(private.keys(), set(keys) - set(second[count:]))
        self.assertEqual(effects.keys(), private.keys())
        self.assertEqual(len(service), 128)
        self.assertFalse(folds)

        # A later stocking order waits for the next census. Preserve both
        # generations, including the pre-growth BS1 totals for the early rows.
        pinned, pending = {}, {min(keys): eco.Q}
        if reload:
            def mask(members):
                return sum(1 << i for i, k in enumerate(sorted(keys)) if k in members)

            packet = MASKS.pack(mask(early), mask(private))
            image = eco.checkpoint(published, private, harvest, effects, pinned, pending,
                                   generation=19, proposals=proposals)
            staged = staged_keys(keys, count, packet)
            published, private, harvest, effects, pinned, pending, proposals = eco.resume(
                image, keys, 0, staged=staged, generation=19, routes=routes)
            self.assertEqual({k: h.save() for k, h in published.items()}, original)
        half(12, 128)
        self.assertEqual(service, [(4 if k < 128 else 12, k) for k in range(256)])
        self.assertEqual(sorted(preparations), sorted(
            (4 if k < 128 or k in early else 12, k) for k in keys))

        # A claim may fail after its growth step. Redo only the affected
        # preparation and base step from the opening, never the staged output.
        if revoked is not None:
            prepare(revoked, 12, (1,))
            private[revoked] = eco.finish(private[revoked], True)
        for k in sorted(keys):
            folds.append((12, k))
            invalid = (1,) if k == revoked else ()
            self.assertEqual((private[k], *effects[k]), legacy_bloom(opening[k], harvest, invalid))
        self.assertEqual(len(preparations) + len(folds), 2 * len(keys) + (revoked is not None))
        self.assertEqual(pending, {min(keys): eco.Q})
        self.assertFalse(pinned)
        # Only the pinned path is eligible, subject to its live verdict.
        verdicts = [(edge, src, dst, route_open) for edge, src, dst, _ in proposals]
        bounds = {edge: bound for edge, _, _, bound in proposals}
        result, moved, paid = eco.migrate(private, verdicts, pinned, (0, 4 * eco.Q, eco.CAP),
                                         frozen=bounds)
        self.assertFalse(paid)
        return {k: h.save() for k, h in result.items()}, effects, moved

    def test_all_splits_and_true_second_half_keys_match_unsplit_bloom(self):
        q = eco.Q
        for second in range(HABITATS + 1):
            ids = list(range(128 - HABITATS + second, 128)) + list(range(128, 128 + second))
            if second > 1:
                ids[-1] = 255
            rows = {}
            for k in ids:
                p = 4 * q if k == 255 else eco.CAP if k == 128 else 5 * q + k
                lanes = ((0, 0, p - 1, 1), (0, 0, 2 * q, 2 * q),
                         (k, 1, 2, 3), (1, k, 0, 0))
                rows[k] = eco.Habitat(k, lanes, cover=2 if k == 128 else 1)
            expected = self.run_split(rows, 0, False)
            for count in range(second + 1):
                with self.subTest(second=second, count=count):
                    self.assertEqual(self.run_split(dict(reversed(rows.items())), count, True),
                                     expected)

    def test_charging_early_and_late_owners_on_each_branch(self):
        # One choice must survive every allowed continuation of the same
        # snapshot. A clean branch alone would choose four rather than eight.
        branches = ((40, 1), (39, 5))
        b4, b12 = map(max, zip(*branches))
        count = early_count(10, 10, b4, b12, 48)
        self.assertEqual(count, 8)
        for a, b in branches:
            self.assertLessEqual(max(a + count, b + 51 - count), 48)
        # Both branches could be scheduled in isolation, but there is no
        # common frozen choice if the early appointment grows by one.
        self.assertEqual(early_count(10, 10, 41, 1, 48), 4)
        self.assertEqual(early_count(10, 10, 39, 5, 48), 8)
        self.assertIsNone(early_count(10, 10, 41, 5, 48))

    def test_live_closure_and_prepaid_harvest_retry_after_reload(self):
        q = eco.Q
        rows = {k: eco.Habitat(k) for k in (*range(128, 137), 255)}
        rows[128] = replace(rows[128], cover=2)
        rows[255] = replace(rows[255], lanes=((0, 0, 4 * q, 0), *rows[255].lanes[1:]))
        # Illustrative b12 includes one extra preparation and one BS1 retry
        # chunk. Even a branch without a revocation must reserve both.
        count = early_count(10, 10, 38, 5 + 2, 48)
        self.assertEqual(count, 10)
        self.assertIsNone(early_count(10, 10, 38, 6 + 2, 48))
        for revoked, valid in product((None, 128), (True, False)):
            actual = self.run_split(rows, count, True, revoked, valid)
            self.assertEqual(actual, self.run_split(rows, 0, False, revoked, valid))
            records, effects, moved = actual
            self.assertEqual(effects[128], (((1, 0 if revoked else 5 * q), (2, q)),
                                            3 if revoked else 0))
            if not revoked:
                self.assertEqual(moved[9], 2 * q if valid else 0)
                self.assertEqual(records[255][0][0], 3 * q - moved[9])
            if not valid:
                self.assertEqual(moved[9], 0)

    def test_stale_or_corrupt_cut_rejected_before_resuming(self):
        keys = (255, 127, 128)
        self.assertEqual(MASKS.size, 4)
        self.assertEqual(staged_keys(keys, 1, MASKS.pack(2, 3)), (128,))
        for selected, ready in ((1, 1), (2, 1), (2, 7), (4, 5), (2, 3 | (1 << 10))):
            with self.assertRaises(ValueError):
                staged_keys(keys, 1, MASKS.pack(selected, ready))
        h = eco.Habitat(128)
        before, receipts, ceiling = eco.prepare(h, True, self.harvest)
        for wrong, ordinal in ((eco.finish(before, True), 0), (before, 1)):
            image = eco.checkpoint({128: h}, {128: wrong}, self.harvest,
                                   {128: (receipts, ceiling)}, {}, {})
            with self.assertRaises(ValueError):
                eco.resume(image, (128,), ordinal, staged=(128,))

    def test_masks_require_distinct_bounded_integer_slots_and_count(self):
        empty = MASKS.pack(0, 0)
        self.assertEqual(staged_keys((), 0, empty), ())
        self.assertEqual(staged_keys((127, 128), 1, memoryview(MASKS.pack(2, 3))), (128,))
        for ids in ((128, 128), range(128, 139), (256,), (128.0,), ("128",)):
            with self.subTest(ids=ids), self.assertRaises(ValueError):
                staged_keys(ids, 0, empty)
        for k in (True, -1, 1.0):
            with self.subTest(k=k), self.assertRaises(ValueError):
                staged_keys((k,), 0, MASKS.pack(0, 1))
        for count in (False, 0.0, -1, 2, 2**64):
            with self.subTest(count=count), self.assertRaises(ValueError):
                staged_keys((255,), count, empty)
        for packet in (empty[:-1], empty + bytes(1), memoryview(empty * 2)[::2], None):
            with self.assertRaises(ValueError):
                staged_keys((255,), 0, packet)
        for i in range(5):
            values = [1, 1, 0, 0, 48]
            values[i] = float(values[i])
            with self.assertRaises(ValueError):
                early_count(*values)

    def test_missing_or_changed_frozen_route_rejected_even_before_first_ready_row(self):
        source = eco.Habitat(255, ((0, 0, eco.Q, 1), eco.EMPTY, eco.EMPTY, eco.EMPTY))
        opening = eco.admit([eco.Habitat(128), eco.Habitat(129), source])
        routes = ((9, 255, 128, 3 * eco.Q),)
        pins = eco.pin_routes(opening, routes, True)
        self.assertEqual(pins, ((9, 255, 128, eco.Q + 1),))
        self.assertEqual(eco.pin_routes(opening, routes, None), ((9, 255, 128, eco.Q),))
        image = eco.checkpoint(opening, {}, (), {}, {}, {}, generation=19, proposals=pins)

        def restore(packet):
            return eco.resume(packet, opening, 0, generation=19, routes=routes)

        expected = (opening, {}, (), {}, {}, {}, pins)
        self.assertEqual(restore(image), expected)
        for changed in ((), pins * 2, ((10, 255, 128, eco.Q + 1),),
                        ((9, 255, 129, eco.Q + 1),), ((9, 255, 128, eco.Q),),
                        ((9, 255.0, 128, eco.Q + 1),)):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                restore(eco.checkpoint(opening, {}, (), {}, {}, {},
                                       generation=19, proposals=changed))
        for generation in (18, True, 19.0):
            packet = json.loads(image)
            packet[6][0] = generation
            with self.assertRaises(ValueError):
                restore(json.dumps(packet))
        self.assertEqual(restore(image), expected)

    def test_one_shot_routes_survive_validation_reload_and_transfer(self):
        opening = eco.admit([eco.Habitat(255), eco.Habitat(128, (eco.EMPTY,) * 4, cover=2)])
        routes = ((9, 255, 128, eco.Q),)
        pins = eco.pin_routes(opening, iter(routes), True)
        self.assertEqual(pins, routes)
        missing = eco.checkpoint(opening, {}, (), {}, {}, {})
        with self.assertRaises(ValueError):
            eco.resume(missing, opening, 0, routes=iter(routes))
        packet = eco.checkpoint(opening, {}, (), {}, {}, {}, proposals=pins)
        saved = eco.resume(packet, opening, 0, routes=iter(routes))[-1]
        verdicts = ((edge, src, dst, True) for edge, src, dst, _ in saved)
        bounds = {edge: amount for edge, _, _, amount in saved}
        after, moved, paid = eco.migrate(opening, verdicts, {}, (0, eco.Q, eco.CAP),
                                         frozen=bounds)
        self.assertEqual((moved, paid), ({9: eco.Q}, {}))
        self.assertEqual(after[128].lanes[0][eco.FA], eco.Q)
        self.assertEqual(after[255].lanes[0][eco.FA], eco.CAP - eco.Q)
        with self.assertRaises(ValueError):
            eco.migrate(opening, iter(routes), {}, (0, eco.Q, eco.CAP))


if __name__ == "__main__":
    unittest.main()
