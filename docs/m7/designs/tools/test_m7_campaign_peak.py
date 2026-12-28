"""Simultaneous M7 pressure trials. Arithmetic and allocator receipts, not phone traces."""
from dataclasses import dataclass, replace
from functools import lru_cache
from itertools import product
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import m7_metal as metal, test_m7_asset_epoch as assets, test_m7_stream_leases as stream
    from .test_m7_memory import CAPACITY, KIB, MIB, PAGE, numbers, pages, table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_metal as metal
    import test_m7_asset_epoch as assets
    import test_m7_stream_leases as stream
    from test_m7_memory import CAPACITY, KIB, MIB, PAGE, numbers, pages, table


HARD, GUARD = 1638 * MIB, 1536 * MIB
COMFORT = HARD * 17 // 20
BASE = int(numbers(table(CAPACITY, "Campaign ML textures / other")[2][2])[0])
OLD_AUX = 13_123_776
STRESS = CAPACITY.split('<a id="bounded-campaign-streaming"></a>')[1]


@dataclass(frozen=True)
class View:
    """Page-aligned backing at one instant, including all committed slack.

    The allocator supplies the physical identity and generation. A layout
    identifies the full interpretation, including stream units and indexing.
    """
    allocation: str
    generation: int
    first: int
    count: int
    layout: str = "tier1-8"


def backing(views):
    """Union whole backing intervals by physical receipt, including slack."""
    spans = []
    for v in views:
        if type(v) is not View:
            raise ValueError("unverified extent")
        owner, generation = v.allocation, v.generation
        first, count, layout = v.first, v.count, v.layout
        if (type(owner) is not str or not owner or type(layout) is not str or not layout
                or any(type(i) is not int or i < 0 for i in (generation, first, count))
                or not count or first + count > HARD // PAGE):
            raise ValueError("unverified extent")
        # Capture values before a producer can reuse the same View.
        spans.append((owner, generation, first, first + count, layout))
    spans.sort()
    total, end = 0, 0
    active = current_layout = None
    for owner, generation, first, stop, layout in spans:
        key = owner, generation
        if key == active and first < end:
            if layout != current_layout:
                raise ValueError("incompatible stream")
            if stop <= end:
                continue
            first = end
        active, end, current_layout = key, stop, layout
        total += stop - first
    return total * PAGE


class _Charges(NamedTuple):
    pair: int
    tile: int
    retired: int
    increases: tuple


def _charges():
    report = metal.verify()
    raw = metal.survey(metal.checked(metal.HERE / "apple_m5.csv", metal.PINS["apple_m5.csv"]))
    rgba = report["main"]["rgba16"]
    pair = rgba["main_msaa"]
    tile = rgba["memoryless"]
    aux = rgba["aux_with_compact_shadows"] + rgba["bloom_return"]
    portal = raw["ml_portal_depth"].allocated
    retired = pair + aux + portal
    # Named subtotal inside BASE. It has R11 bloom levels and no return targets.
    old = OLD_AUX
    increases = (
        aux - old - 1280 * 590 * 4,
        portal - 47 * PAGE,
        raw["ml_r11_resolve"].allocated + 31 * MIB // 4 + report["main"]["r11"]["bloom_chain"]
        + report["main"]["r11"]["bloom_return"],
        (pages(75_008 + 128 * 64) - pages(75_008) + pages(128 * 64) + 125 - 124) * PAGE,
        2 * 1_966_080,
        8 * MIB - stream.CAPS["seg0"],
        (12 + 32 + pages((18 * MIB + 9) // 10)) * PAGE,
    )
    return _Charges(pair, tile, retired, increases)


class Placement(NamedTuple):
    """One synthetic ML control. Textures and geometry are MiB, costs are bytes."""
    memoryless: bool
    shared: bool
    clip_copy: bool
    textures: int
    old: int
    queue: str
    geometry: int
    peak: int
    pressure: int

    @property
    def limit(self):
        return min(self.pressure, GUARD, HARD)

    @property
    def margin(self):
        return self.limit - self.peak

    @property
    def hard_margin(self):
        return HARD - self.peak

    @property
    def guard_margin(self):
        return GUARD - self.peak

    @property
    def comfort_margin(self):
        return COMFORT - self.peak

    @property
    def tier_ok(self):
        return self.textures * MIB <= assets.TIERS["ML"][0]

    @property
    def geometry_ok(self):
        # Compare physical commitment with 44 MiB live before any alias credit.
        return self.geometry * 100 < 44 * 108

    @property
    def hard_ok(self):
        return self.hard_margin >= 0

    @property
    def guard_ok(self):
        return self.guard_margin >= 0

    @property
    def pressure_ok(self):
        return self.peak <= self.pressure

    @property
    def comfort_ok(self):
        return self.comfort_margin >= 0

    @property
    def physical_ok(self):
        return self.margin >= 0

    @property
    def fits(self):
        return self.tier_ok and self.geometry_ok and self.physical_ok

    @property
    def comfortable(self):
        return self.fits and self.comfort_ok


def _view(name, size, generation=1, layout="opaque"):
    count, tail = divmod(size, PAGE)
    if tail:
        raise ValueError("non-page-aligned receipt")
    return View(name, generation, 0, count, layout)


@lru_cache(maxsize=1)
def _controls():
    """Build immutable controls from the original A peak and physical receipts."""
    charges = _charges()
    # Remove the complete variable owners before reintroducing their union.
    # The remaining baseline has byte-granular charges. The 508 extra boot
    # pages are already in increases. Pin the four Seg 0 pages in every route.
    fixed = (BASE - (400 + 603 + 54 + 64)*MIB - charges.pair + sum(charges.increases))
    mesh = _view("mesh", 32*MIB, layout="tier1-8")
    clip = _view("clip", 32*MIB)
    seg0 = _view("boot", stream.CAPS["seg0"])
    inherited = (mesh, _view("other meshes", 160*MIB), clip, _view("other assets", 379*MIB))
    bounded = (seg0, _view("host", stream.HOST - stream.CAPS["seg0"]))
    full = (_view("backlog", 64*MIB),)
    queues = {"bounded": bounded, "full": full, "both": bounded + full}
    rows = []
    cases = product((False, True), (False, True), (False, True), (400, 600),
                    range(3), queues, (45, 54))
    for memoryless, shared, clip_copy, textures, old, queue, geometry in cases:
        geom = (mesh if shared else replace(mesh, allocation="independent stream"),
                _view("geometry bucket", (geometry - 32)*MIB))
        main = charges.tile if memoryless else charges.pair
        retained = tuple(_view("old targets", charges.retired, i+1) for i in range(old))
        current = (seg0, _view("textures", textures*MIB),
                   replace(clip, generation=2) if clip_copy else clip)
        views = inherited + geom + retained + queues[queue] + current
        peak = fixed + main + backing(views)
        rows.append(Placement(memoryless, shared, clip_copy, textures, old, queue,
                              geometry, peak, GUARD))
    return tuple(rows)


def placements(*, extra=0, pressure=GUARD):
    """Return all 288 controls, including failures, in deterministic order.

    Add independent live bytes once per control and enforce the earlier OS
    pressure limit. Memoryless, shared meshes and a single clip bank each
    require separate proof. Every old set retains fully backed attachments.
    """
    if any(type(n) is not int or n < 0 for n in (extra, pressure)):
        raise ValueError("expected nonnegative byte counts")
    rows = _controls()
    if not extra and pressure == GUARD:
        return rows
    return tuple(row._replace(peak=row.peak + extra, pressure=pressure) for row in rows)


class CampaignPeak(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.pair, cls.tile, cls.retired, cls.increases = _charges()
        cls.streamed = BASE - 64 * MIB + stream.HOST
        cls.geometry = cls.streamed - (54 - 45) * MIB
        cls.loaded = cls.geometry + sum(cls.increases)

    def test_independent_owner_changes_and_margins(self):
        self.assertEqual(self.pair, 35 * MIB + MIB // 2)
        self.assertEqual(self.tile, 0)
        self.assertEqual(sum(self.increases), 30_680_896)
        # The named subtotal prices bloom at 8 B a texel with return targets. The
        # trial replaces the earlier one, at 4 B and without them.
        rows = table(CAPACITY, "ML renderer placement test")
        bloom, back, _, named, _ = (int(numbers(row[2])[0]) for row in rows[3:])
        self.assertEqual(named - back - bloom // 2, OLD_AUX)
        self.assertIn(f"Replace {OLD_AUX:,} + 3,020,800 with", STRESS)
        self.assertEqual([int(numbers(r[1])[0]) for r in table(STRESS, "Additional ML campaign owner")],
                         list(self.increases))
        expected = (BASE, self.streamed, self.geometry, self.loaded,
                    self.loaded - self.pair + self.tile, self.loaded - 32 * MIB)
        actual = table(STRESS, "ML campaign placement")
        self.assertEqual(len(actual), len(expected))
        for row, peak in zip(actual, expected):
            self.assertEqual([numbers(c) for c in row[1:]],
                             [[peak], [COMFORT-peak], [GUARD-peak], [HARD-peak]])
        self.assertLess(45 * 100, 44 * 108)
        self.assertGreater(54 * 100, 44 * 108)
        self.assertEqual((44 * MIB * 108 - 1) // (PAGE * 100), 3041)

    def test_disjoint_alias_and_boundary(self):
        # Physical identities come from the same signed allocator map. The
        # geometry also reserves 12 MiB of other payload and one MiB of overhead.
        mesh = View("final", 7, 0, 32 * 64)
        assets = [mesh, View("other", 7, 0, 160 * 64)]
        geom = [View("bucket", 8, 0, 13 * 64), mesh]
        self.assertEqual((backing(assets), backing(geom)), (192 * MIB, 45 * MIB))
        def credit(parts):
            return backing(assets) + backing(parts) - backing(assets + parts)
        self.assertEqual(credit(geom), 32 * MIB)
        self.assertEqual(credit(geom + [replace(mesh, first=4, count=7)]), 32 * MIB)
        for copy in (replace(mesh, generation=8), replace(mesh, allocation="cpu")):
            self.assertEqual(credit([copy]), 0)
        for bad in (replace(mesh, count=-1), replace(mesh, first=0.5),
                    replace(mesh, layout="tier0-12"), replace(mesh, generation=False),
                    replace(mesh, allocation=True), replace(mesh, layout=1)):
            with self.assertRaises(ValueError):
                credit([bad])
        for common, passes in ((1175, False), (1176, True)):
            # Shift exactly one edge. Remaining pages are independent backing.
            spans = [replace(mesh, first=mesh.count - common), geom[0]]
            self.assertEqual(credit(spans), common * PAGE)
            self.assertEqual(self.loaded - credit(spans) <= COMFORT, passes)
        # An independently retained clip copy by itself cancels this saving.
        self.assertGreater(self.loaded - credit(geom) + 32 * MIB, COMFORT)

    def test_interval_union_against_independent_page_map(self):
        whole = View("heap", 1, 0, HARD // PAGE)
        self.assertEqual(backing([whole] * 64), HARD)
        spans = [View("heap", 1, 2, 4), View("heap", 1, 0, 3), View("heap", 1, 4, 1),
                 View("heap", 1, 6, 1, "other"), View("heap", 1, 5, 2, "other"),
                 View("heap", 2, 0, 3, "other"), View("second", 1, 0, 3)]
        for views in product(spans, repeat=3):
            pages = {}
            for v in views:
                for i in range(v.first, v.first + v.count):
                    pages.setdefault((v.allocation, v.generation, i), set()).add(v.layout)
            if any(len(layouts) > 1 for layouts in pages.values()):
                with self.assertRaisesRegex(ValueError, "incompatible"):
                    backing(iter(views))
            else:
                self.assertEqual(backing(iter(views)), len(pages) * PAGE)

    def test_reused_receipt_keeps_old_generation_charged(self):
        def receipts():
            view = View("retiring", 7, 0, 2)
            yield view
            view.__init__("retiring", 8, 0, 2)
            yield view
            view.__init__("retiring", 8, 1, 3)
            yield view

        self.assertEqual(backing(receipts()), 6*PAGE)
        with self.assertRaises(ValueError):
            _view("unrounded", PAGE + 1)

    def test_replacement_and_guard(self):
        # A full-queue-only run must restore all boot pages, including Seg 0.
        gross = self.loaded - stream.HOST + 64 * MIB + stream.CAPS["seg0"]
        self.assertEqual((gross, self.retired), (1_545_333_018, 56_885_248))
        self.assertLess(gross + self.retired, GUARD)
        self.assertEqual(gross + 2 * self.retired - GUARD, 48_490_778)
        self.assertIn("48,490,778 B", STRESS)
        both = self.loaded + 8 * MIB + 64 * MIB + self.retired
        drained = gross + 8 * MIB + self.retired
        self.assertEqual((both - GUARD, GUARD - drained), (960_794, 5_862))
        self.assertEqual(both - drained, stream.HOST - stream.CAPS["seg0"])
        # At 54 MiB neither control fits. The shipping 45 MiB bound fits once drained.
        self.assertEqual((both + MIB - GUARD, drained + MIB - GUARD), (2_009_370, 1_042_714))
        self.assertEqual(GUARD - (gross + self.retired), 8_394_470)
        for value in (both + MIB, 2_009_370, 1_042_714, 960_794, 5_862, 8_394_470):
            self.assertIn(f"{value:,} B", STRESS)
        # Even both savings together cannot repair the wrong-tier control.
        self.assertGreater(min(self.loaded - 32*MIB, self.loaded - self.pair) + 200*MIB, GUARD)
        self.assertGreater(self.loaded - 32*MIB - self.pair + 200*MIB, GUARD)
        self.assertGreater(self.loaded - self.pair + 32*MIB, COMFORT)

    def test_crossed_proofs_at_tier_commit(self):
        # Cross the two independent optional savings with failed reclamation,
        # old render targets and the wrong-tier control. A successful process
        # check alone cannot approve geometry or certify a device.
        # Recompute every identity independently using the original deltas.
        queues = {"bounded": 0, "full": 64*MIB - stream.HOST + stream.CAPS["seg0"],
                  "both": 64*MIB}
        totals = []
        rows = placements()
        self.assertEqual(len(rows), 288)
        cases = product((False, True), (False, True), (False, True), (400, 600),
                        range(3), ("bounded", "full", "both"), (45, 54))
        for case, row in zip(cases, rows):
            self.assertEqual(row[:7], case)
            tile, shared, clip, textures, old, queue, geometry = case
            other = (self.loaded - 400*MIB - tile*self.pair + (clip - shared)*32*MIB
                     + old*self.retired + queues[queue] + (geometry - 45)*MIB)
            peak = other + textures*MIB
            self.assertEqual(row.peak, peak)
            server = assets.Server()
            # Every read, even the first, fits its logical backlog separately.
            for at in range(0, textures, 64):
                size = min(64, textures - at)*MIB
                ticket = server.apply(server.budget, assets.texture(str(at), size),
                                      tier="MH" if not at else None)
                self.assertTrue(server.event(ticket, "complete"))
            self.assertEqual(assets.account(server.leases)[2], textures*MIB)
            server.other = other
            prior = server.budget
            if textures > 400 or peak > GUARD:
                with self.assertRaisesRegex(ValueError, "pool" if textures > 400 else "physical"):
                    server.apply(prior, tier="ML")
                self.assertIs(server.budget, prior)
            else:
                server.apply(prior, tier="ML")
            ok = server.budget.tier == "ML" and geometry*100 < 44*108
            self.assertEqual((row.hard_ok, row.guard_ok, row.comfort_ok, row.fits, row.comfortable),
                             (peak <= HARD, peak <= GUARD, peak <= COMFORT, ok, ok and peak <= COMFORT))
            totals.append((peak > HARD, peak > GUARD, peak > COMFORT, ok, ok and peak <= COMFORT))
        self.assertEqual(len(totals), 288)
        self.assertEqual(tuple(map(sum, zip(*totals))), (121, 182, 280, 55, 4))

    def test_exact_physical_boundaries_and_independent_denials(self):
        rows = placements()
        for bad in (False, True, -1, 0.0, float("nan"), None):
            for field in ("extra", "pressure"):
                with self.assertRaises(ValueError):
                    placements(**{field: bad})
        # Use a fully eligible row for exact equality and one-byte failures.
        i = next(i for i, row in enumerate(rows) if row.comfortable)
        peak = rows[i].peak
        for cap, gate in ((COMFORT, "comfort_ok"), (GUARD, "guard_ok"), (HARD, "hard_ok")):
            for over in (0, 1):
                row = placements(extra=cap - peak + over, pressure=HARD + 1)[i]
                self.assertEqual(row.limit, GUARD)
                self.assertEqual(getattr(row, gate), not over)
                self.assertEqual(row.fits, cap + over <= GUARD)
        for shortage in (0, 1):
            row = placements(pressure=peak - shortage)[i]
            self.assertEqual(row.margin, -shortage)
            self.assertEqual(row.pressure_ok, not shortage)
            self.assertTrue(row.comfort_ok)
            self.assertEqual(row.comfortable, not shortage)
        self.assertEqual(placements(), rows)
        # Equal totals must retain distinct proof requirements. Shared mesh
        # backing can cancel a second clip bank without proving its absence.
        tied = [r for r in rows if r.peak == rows[0].peak]
        self.assertEqual({(r.shared, r.clip_copy) for r in tied}, {(False, False), (True, True)})
        self.assertTrue(any(r.comfort_ok and not r.geometry_ok for r in rows))

    def test_failed_remap_cannot_finance_a_queue_switch(self):
        raw = b"mesh"
        proof = stream.digest(raw)
        entry = stream.Entry(0, 4, proof, (proof,), (stream.Frame(4, 4, proof),), ())
        worker = stream.Stream()
        token = worker.admit(entry, raw, ())
        worker.complete(worker.issue(), raw)
        worker.submit(())
        worker.fence(token)
        worker.remap(token, (), success=False)
        self.assertEqual(worker.phase, "quarantined")

        # Isolate the process gate in the 53 MiB geometry failure control.
        # The old displayed texture and the incoming one each own one MiB.
        server = assets.Server()
        old = server.apply(None, assets.texture("old", MIB), tier="ML", pins=("fence",))
        self.assertTrue(server.event(old, "complete"))
        incoming = assets.texture("next", MIB)
        server.other = self.loaded + 8*MIB + 64*MIB + self.retired - 2*MIB
        self.assertEqual(server.other + 2*MIB - GUARD, 960_794)
        with self.assertRaisesRegex(ValueError, "physical"):
            server.apply(server.budget, incoming)
        self.assertIn(old, server.leases)
        worker.drained(token)
        server.other -= stream.HOST - stream.CAPS["seg0"]
        peak = server.other + 2*MIB
        self.assertEqual(GUARD - peak, 5_862)
        server.pressure = peak
        first = server.apply(server.budget, incoming, pins=("reader", "fence"))
        server.pressure -= 1
        self.assertFalse(server.event(first, "complete"))
        server.pressure = peak
        for event in ("reader", "reader"):
            server.event(first, event)
            with self.assertRaisesRegex(ValueError, "await drain"):
                server.apply(server.budget, incoming)
        server.event(first, "fence")
        retry = server.apply(server.budget, incoming)
        self.assertTrue(server.event(retry, "complete"))
        server.event(old, "retire")
        self.assertEqual(assets.account(server.leases)[2], 2*MIB)
        server.event(old, "fence")
        self.assertEqual(assets.account(server.leases)[2], MIB)

    def test_desktop_manifest_and_bank_floors(self):
        order = (1, 20, 24, 25, 13, 4, 16, 22, 2, 3, 5, 6, 7, 8, 9, 10, 11,
                 12, 14, 15, 17, 18, 19, 21, 23)
        self.assertEqual(sorted(order), list(range(1, 26)))
        sizes = table(CAPACITY, "Pool 5 canonical slice")
        cost = 2025 * 48 + 256 + 824
        self.assertEqual(cost, 98_280)
        storm_pages = pages(cost)
        self.assertEqual(storm_pages, 6)
        self.assertEqual(storm_pages * PAGE - cost, 24)
        bank = storm_pages * PAGE
        live_floor_bytes = (100 * bank + 107) // 108
        self.assertEqual(live_floor_bytes, 91_023)
        self.assertEqual((100 * bank // 108) // 48 + 1, 1897)
        for uc in (0, 1):
            cursor = 0
            starts = {}
            for s in order:
                starts[s] = cursor
                self.assertEqual(cursor % 64, 0)
                cursor += int(numbers(sizes[s-1][3])[1]) + (136 * PAGE * uc if s == 4 else 0)
            self.assertEqual([starts[k] for k in (1, 13, 4, 22)],
                             [0, 8*PAGE, 16*PAGE, (164+136*uc)*PAGE])
            self.assertEqual(cursor, (348+136*uc)*PAGE)
            self.assertEqual(cursor // PAGE + storm_pages, 354 + 136 * uc)
        storm_section = CAPACITY.split('<a id="dense-storm-placement"></a>')[1].split("\n\n")[0]
        self.assertIn("`BS2` headers remain canonical `64 B`", storm_section)
        self.assertIn("`94,208 B`", storm_section)
        self.assertIn("`98,280 B`", storm_section)
        self.assertIn("`+6` pages (`98,304 B`, `24 B` spare)", storm_section)
        self.assertIn("`348 → 354`p, `490`p with UltraCarve, strictly `0 B` when disabled", storm_section)
        self.assertIn("`91,023 B` (`1,897` full live layers)", storm_section)
        self.assertIn("Opt-In Pool 5 Slice 26 (`CustomSoaAndKernels`", CAPACITY)
        self.assertIn("Strictly **`0 B` when disabled**", CAPACITY)

    def test_guest_prefix_is_per_guest(self):
        # Two pages past the flat bitmap. The proven prefix of three guests cannot fund them.
        for pool, exact, total in ((348, 59, 61), (484, 25, 27)):
            free = 4 * KIB * 8 - (427 + pool + 13) * (PAGE // 512)
            self.assertEqual(free, exact * 128)
            self.assertEqual(free - total * 128, -256)
            for count, left in ((1, -233), (2, -210), (3, -187)):
                sizes = [total-count+1] + [1]*(count-1)
                tracked = {(g, s) for g, n in enumerate(sizes) for s in range(n * 128)
                           if s == 0x1E00 // 512 or s >= 0x3000 // 512}
                self.assertEqual(free - len(tracked), left)


if __name__ == "__main__":
    unittest.main()
