"""HI0 adverse controls. Run with --report to inspect the synthetic windows."""
from dataclasses import replace
from itertools import product
import json
from pathlib import Path
import subprocess
import sys
import unittest

if __package__:
    from . import m7_gpu as gpu, m7_grid_transfer as gvp, m7_split_transfer as s
    from . import m7_metal as metal, test_m7_thermal_views as views
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_gpu as gpu
    import m7_grid_transfer as gvp
    import m7_split_transfer as s
    import m7_metal as metal
    import test_m7_thermal_views as views


def period_events(group, packet, service, proof, tight):
    """Repeat the split worker timings, independently enumerating every byte.

    The tight control assumes each physical read and write stays inside its
    service interval. The loose control grants both displays to every burst.
    """
    first = 3*group
    prefix = f"packet.{group}."
    yield prefix+"cold", first, first+1, packet.stored

    def bound(key, start, end, n):
        # Exact half-open 30 Hz intervals. A burst crossing a fractional
        # boundary may be billed anywhere in the union, once.
        lo, hi = (start*30)//1_000_000, (end*30+999_999)//1_000_000
        if not first <= lo < hi <= first+2:
            raise ValueError("unexpected service interval")
        return (prefix+key, lo, hi, n) if tight else (prefix+key, first, first+2, n)

    read = write = proof.pinned
    release = [read]*2
    remaining = packet.stored
    for i, (n, decoded) in enumerate(packet.sizes):
        # The fixed body advances by exactly one fresh leaf per Zstd frame.
        size = min(remaining, s.w.LEAF)
        remaining -= size
        start = max(read, release[i % 2])
        read = start + s._us(max(size, n), 256*s.MIB)
        yield bound(f"leaf.{i}", start, read, size)
        start = max(read, write)
        write = start + s._us(decoded, service.decode)
        yield bound(f"output.{i}", start, write, decoded)
        release[i % 2] = write
    if remaining or (read, write) != (proof.reread, proof.verified):
        raise ValueError("worker boundaries changed")


def events(frames, tight):
    """Only use independently rebuilt early or fixed rows."""
    packets, _, service, _ = s.m.stream_fixture()
    for row in frames:
        i = row.frame
        group, phase = divmod(i, 3)
        if not phase and group < len(packets):
            yield from period_events(group, packets[group], service, row.proof, tight)
        piece = row.piece
        streamed = 0 if piece is None else piece.end-piece.start
        # No mesh/stream/UI overlay on top of the total mapped payload.
        directions = dict(raw_mesh=row.count*s.g.SLOT, ui_source=row.ui,
                          staging_source=streamed)
        for key in ("fill", "copy_read", "copy_write"):
            directions[key] = row.mapping+s.MANDATORY
        for key, n in directions.items():
            if n:
                yield f"{i}.{key}", i, i+1, n


def replay(name, grid):
    grant = s.permit(name)
    rows = s.plan(grant)
    if not grid:
        return rows

    # Independent GVP1 payload control. Keep the same dates, threads,
    # raw source bytes and stream pieces. Replace only the mapped mesh spans.
    def mesh(slot):
        slab = s.SLABS[slot]
        padding = 16_384-256*s.m.BATCHES[slab]
        shared = 262_144+padding if slot == grant.carriers[slab] else 0
        return 32_768+256+shared+(638_976 if slot == 0 else 0)
    packed = gvp.plan(gvp.permit(name))
    if len(rows) != len(packed):
        raise ValueError("changed grid schedule")
    for original, fresh in zip(rows, packed):
        size = sum(map(mesh, range(original.first, original.first+original.count)))
        if (fresh.ready > original.ready
                or not s._same(fresh, original._replace(mesh=size, ready=fresh.ready))):
            raise ValueError("changed grid payload or dates")
    return packed


def budgets(name, grid=False):
    rows = replay(name, grid)
    result = {}
    for tight in (False, True):
        charges = tuple(events(rows, tight))
        stat = gpu.external_window_floor(len(rows), charges)
        # Opposite control. Choose one display and put every crossing burst
        # that can touch it there. Never sum these maxima across displays.
        stat["peak_if_concentrated"] = max(sum(n for _, a, b, n in charges if a <= i < b)
                                           for i in range(len(rows)))
        stat["maximum_equal_other"] = s.LIMIT-stat["peak_floor"]
        result["service" if tight else "prefix"] = stat
    return result


def necessary_peak(grid, mandatory):
    """Relax all slab order, surface, UI and index deadlines in our favor."""
    raw, group, periods = s.g.SLOT, s.w.GROUP, s.w.GROUPS
    tail = s.m.FRAMES-3*periods
    required = (len(s.SLABS)-tail*(group//raw)+periods-1)//periods
    # Portion 1 must fit the second date. The remaining stream payload
    # must fit the third. Both portions are strictly positive.
    patterns = []
    for a, b, c in product(range(group//raw+1), repeat=3):
        lo, hi = max(1, c*raw), min(group-1, group-b*raw)
        if a+b+c >= required and lo <= hi:
            patterns.append((a, b, c, lo, hi))
    if patterns != [(2, 1, 1, group//2, group//2)]:
        raise ValueError("no longer forced to split the payload equally")
    packets, _, service, _ = s.m.stream_fixture()
    # Even the cheapest possible four-slot period must pay the forced bursts.
    def second(i, packet):
        proof = s._pipeline(packet, service, i, 0)
        return sum(n for _, first, _, n in period_events(i, packet, service, proof, True)
                   if first == 3*i+1)
    worker = min(second(*entry) for entry in enumerate(packets))
    mesh = 32_768+256 if grid else s.m.STRIDE
    return worker+raw+group//2+3*(mesh+mandatory+group//2)


def pixel_cases():
    """Keep the original R11 optical stress separate from the thermal boot."""
    roles = gpu.ml_pixel_payloads()
    selected = ("resolve_write", "grade_read", "display_write")
    base = sum(roles[key] for key in selected)
    return dict(single_read=base, color_spill=base+roles["color4_write"],
                cold_portal_pair=sum(roles.values()))


def thermal_payloads(programs):
    """The full-size 4× branch of the joint aperture cook, never the 1× floor."""
    expected = views.programs(4, aperture=True)
    if (type(programs) is not dict or programs.keys() != expected.keys()
            or any(not views.fixed.identical(programs[k], p) for k, p in expected.items())):
        raise ValueError("wrong 4x aperture inventory")
    portal = [p for (stage, name), p in programs.items()
              if stage == "17A" and name.startswith("portal.")]
    bloom = [programs["17D", name] for name in ("threshold", "down", "up")]
    fmt = bloom[0].targets[0][0]
    if (not portal or fmt != "RGBA16Float"
            or any(p.samples != 1 or len(p.targets) != 1 or p.targets[0][0] != fmt
                   for p in portal + bloom)):
        raise ValueError("incompatible portal and bloom descriptors")
    return gpu.ml_pixel_payloads(optical_format=fmt)


def thermal_cases():
    roles = thermal_payloads(views.programs(4, aperture=True))
    total = sum(roles.values())
    return dict(cold_bloom=total-roles["portal_write"], cold_portal_pair=total,
                hot_prefilter=total-roles["prefilter_read"])


class TrafficTests(unittest.TestCase):
    def test_scaled_active_writes_do_not_shrink_full_stores(self):
        for source, valid, reads in (((1280, 590), 2_003_200, 1_980_160),
                                     ((1088, 501), 1_448_672, 1_431_808),
                                     ((896, 413), 983_360, 972_160)):
            levels = gpu.thermal_bloom(source)
            self.assertEqual(sum(8*w*h for (w, h), _ in levels), 2_003_200)
            self.assertEqual(sum(8*w*h for _, (w, h) in levels), valid)
            self.assertEqual(sum(8*w*h for _, (w, h) in levels[:-1]), reads)
        self.assertEqual(tuple(v for _, v in gpu.thermal_bloom((1, 1))), ((1, 1),)*4)
        for invalid in ((True, 1), (0, 1), (1281, 1), (1, 591), (1088, 501.5), (1,), [1, 2]):
            self.assertRaises(ValueError, gpu.thermal_bloom, invalid)

    def test_joint_aperture_uses_16f_for_both_writers(self):
        samples = metal.survey(metal.checked(metal.HERE / "apple_m5.csv", metal.PINS["apple_m5.csv"]))
        thermal = thermal_payloads(views.programs(4, aperture=True))
        for key, roles in (("r11", gpu.ml_pixel_payloads()), ("rgba16", thermal)):
            prefix = f"bloom_{key}_"
            mips = [samples[prefix+f"m{i}"].logical for i in range(4)]
            self.assertEqual(roles["portal_write"], mips[0])
            self.assertEqual([roles[f"m{i}_write"] for i in range(4)], mips)
            self.assertEqual([roles[f"m{i}_reduce_read"] for i in range(3)], mips[:-1])
            self.assertEqual(sum(mips), samples[prefix+"chain"].logical)
        self.assertEqual(thermal_cases(), dict(cold_bloom=61_378_560,
                                               cold_portal_pair=62_888_960,
                                               hot_prefilter=56_847_360))
        # Same date, same aperture. Keep the 4x spill and grade terms unscaled.
        for k, n in gpu.ml_pixel_payloads().items():
            self.assertEqual(thermal[k], 2*n if k.startswith(("m", "portal_")) else n)
        charges = [(key, 0, 1, n) for key, n in thermal.items() if key != "portal_write"]
        self.assertEqual(gpu.external_window_floor(1, charges)["peak_floor"]-s.LIMIT, 1_378_560)

    def test_reject_other_profiles_and_unmatched_optics(self):
        for fmt in ("R11", "", True, 8, None):
            self.assertRaises(ValueError, gpu.ml_pixel_payloads, optical_format=fmt)
        self.assertRaises(ValueError, thermal_payloads, views.programs(1, aperture=True))
        for site in (("17A", "portal.hero"), ("17D", "up"), ("17D", "down")):
            rows = views.programs(4, aperture=True)
            role = rows.pop(site)
            self.assertRaises(ValueError, thermal_payloads, rows)
            rows[site] = replace(role, targets=(("RG11B10Float", *role.targets[0][1:]),))
            self.assertRaises(ValueError, thermal_payloads, rows)

    def test_one_event_once(self):
        p = gpu.ml_pixel_payloads()
        self.assertEqual(p["portal_write"], p["m0_write"])
        self.assertEqual((p["color4_write"], p["depth4_write"]), (24_166_400, 12_083_200))
        self.assertEqual(sum(p[f"m{i}_write"] for i in range(4)), 1_001_600)
        self.assertEqual(sum(p[f"m{i}_reduce_read"] for i in range(3)), 990_080)
        self.assertEqual(pixel_cases(), dict(single_read=15_104_000, color_spill=39_270_400,
                                             cold_portal_pair=60_142_080))
        self.assertLess(sum(p.values())-p["prefilter_read"], s.LIMIT)
        self.assertGreater(sum(p.values()), s.LIMIT)

    def test_no_duplicate_legs_or_partial_dates(self):
        for bad in ([], [("x", 0, 1, 1), ("x", 1, 2, 1)], [("x", 0, 0, 1)],
                    [("x", 0, 3, 1)], [("x", False, 1, 1)], [("x", 0, 1, 1.0)],
                    [("x", 0, 1, True)], [(" x", 0, 1, 1)], [("x", 0, 1, 0)]):
            with self.assertRaises(ValueError):
                gpu.external_window_floor(2, bad)

    def test_window_against_all_one_byte_schedules(self):
        # Placing each byte anywhere in its own window is more permissive
        # than the original operations and still obeys the lower bound.
        spans = [(lo, hi) for lo in range(3) for hi in range(lo+1, 4)]
        for windows in product(spans, repeat=4):
            floor = gpu.external_window_floor(3, [(str(i), lo, hi, 1)
                                                   for i, (lo, hi) in enumerate(windows)])
            exact = min(max(slots.count(i) for i in range(3))
                        for slots in product(*(range(a, b) for a, b in windows)))
            self.assertEqual(floor["peak_floor"], exact)
            self.assertEqual(floor["forced"], sum(floor["first"] <= lo and hi <= floor["end"]
                                                 for lo, hi in windows))

    def test_verified_dates_and_output(self):
        witnesses = {("early", False): (1, 22_317_070), ("fixed", False): (10, 22_579_214),
                     ("early", True): (1, 20_744_974), ("fixed", True): (10, 21_055_502)}
        for name, grid in product(("early", "fixed"), (True, False)):
            rows = replay(name, grid)
            reference = s.disjoint_bound(rows, other=0)
            result = budgets(name, grid)
            for arm in result.values():
                self.assertEqual(arm["total"], reference["total"])
            self.assertEqual(result["prefix"]["peak_floor"], reference["pair_floor"])
            self.assertGreater(result["service"]["peak_floor"], reference["pair_floor"])
            self.assertLess(result["service"]["maximum_equal_other"], pixel_cases()["color_spill"])
            self.assertEqual(sum(row.count*s.g.SLOT for row in rows), 80*2_097_152)
            self.assertEqual(sum(row.mesh for row in rows), 4_931_584 if grid else 46_776_320)
            i, count = witnesses[name, grid]
            self.assertEqual(result["service"], dict(first=i, end=i+1, peak_floor=count,
                                                      peak_if_concentrated=count+130_784,
                                                      forced=count, maximum_equal_other=s.LIMIT-count,
                                                      total=790_821_312 if grid else 916_355_520))
            # A known high render charge on another display cannot be moved
            # onto the bottleneck. Equal total, different unavoidable peak.
            render = pixel_cases()["color_spill"]
            split = list(events(rows, True))
            same = gpu.external_window_floor(len(rows), split+[("render", i, i+1, render)])
            other = gpu.external_window_floor(len(rows), split+[("render", 56, 57, render)])
            self.assertEqual(same["total"], other["total"])
            self.assertGreater(same["peak_floor"], s.LIMIT)
            self.assertLess(other["peak_floor"], s.LIMIT)

    def test_no_better_date_shuffle(self):
        for grid in (False, True):
            best = necessary_peak(grid, s.MANDATORY)
            self.assertEqual(best, budgets("early", grid)["service"]["peak_floor"])
            self.assertLess(best, budgets("fixed", grid)["service"]["peak_floor"])
        minimal = necessary_peak(True, s.m.MANDATORY[0]+6*1024)
        self.assertEqual(minimal, 20_370_190)
        spill = pixel_cases()["color_spill"]
        self.assertLess(minimal+spill, s.LIMIT)
        self.assertEqual(minimal+spill+gpu.ml_pixel_payloads()["m0_write"]-s.LIMIT, 395_790)
        thermal = thermal_payloads(views.programs(4, aperture=True))
        self.assertEqual(minimal+spill+thermal["m0_write"]-s.LIMIT, 1_150_990)

    def test_only_work_wholly_on_second_display_is_forced(self):
        rows = replay("early", False)
        loads = list(events(rows, True))
        between = lambda prefix, start, end: sum(
            n for key, a, b, n in loads if key.startswith(prefix) and a == start and b == end)
        self.assertEqual((between("packet.0.leaf.", 0, 2), between("packet.0.output.", 0, 2)),
                         (65_536, 65_248))
        self.assertEqual(between("packet.0.leaf.", 1, 2), 4_195_214-5*65_536)
        self.assertEqual(between("packet.0.output.", 1, 2), 4_194_304-4*65_248)

    def test_ml_pixel_payloads_complete_and_include_reads(self):
        # RT-01 / RT-06: explicitly exercise include_reads=True and ml_pixel_payloads_complete()
        # across both canonical Karis R11 bloom/portal (4 B/px) and RGBA16F joint-aperture stress (8 B/px).
        for bad in (1, 0, "true", None):
            self.assertRaises(ValueError, gpu.ml_pixel_payloads, include_reads=bad)
            self.assertRaises(ValueError, gpu.ml_pixel_payloads_complete, memoryless_msaa=bad)
        for bad_dims in ((0, 704), (704, 0), (704,), [704, 704], (704, 9000)):
            self.assertRaises(ValueError, gpu.ml_pixel_payloads_complete, shadow_dims=bad_dims)
        for bad_depth in ("Depth24Plus", "", None):
            self.assertRaises(ValueError, gpu.ml_pixel_payloads_complete, p03_depth_format=bad_depth)

        expected_c6 = sum(2 * max(1, 256 >> i) * max(1, 128 >> i) * 4 for i in range(9))
        self.assertEqual(expected_c6, 349_528)
        expected_shadow = 2 * 2 * (704 * 704 * 2)  # Two atlases, write and read.
        self.assertEqual(expected_shadow, 3_964_928)

        for fmt, stride, expected_up in (("RG11B10Float", 4, 2_226_560),
                                         ("RGBA16Float", 8, 4_453_120)):
            base = gpu.ml_pixel_payloads(optical_format=fmt, include_reads=False)
            with_reads = gpu.ml_pixel_payloads(optical_format=fmt, include_reads=True)
            self.assertEqual(with_reads["portal_read"], base["portal_write"])
            self.assertEqual(with_reads["bloom_combine_read"], base["m0_write"])
            self.assertEqual(sum(with_reads.values()) - sum(base.values()),
                             2 * 640 * 295 * stride)

            backed = gpu.ml_pixel_payloads_complete(optical_format=fmt, memoryless_msaa=False)
            memless = gpu.ml_pixel_payloads_complete(optical_format=fmt, memoryless_msaa=True)
            self.assertEqual(backed["bloom_upsample"], expected_up)
            self.assertEqual(memless["bloom_upsample"], expected_up)
            self.assertEqual(backed["c6_crops"], expected_c6)
            self.assertEqual(backed["shadow_rw"], expected_shadow)
            self.assertEqual((memless["color4_write"], memless["depth4_write"]), (0, 0))
            self.assertEqual(sum(backed.values()) - sum(memless.values()),
                             backed["color4_write"] + backed["depth4_write"])
            # Memoryless TBDR ML stays below the 60 MB/fr HI0 DRAM ceiling even with full reads + geo floor.
            self.assertLess(sum(memless.values()), s.LIMIT)
            self.assertGreater(sum(backed.values()), s.LIMIT)

        # D39 quotes these totals and the headroom under the 60 MB display cap.
        total = lambda **k: sum(gpu.ml_pixel_payloads_complete(
            optical_format="RGBA16Float", memoryless_msaa=True, **k).values())
        self.assertEqual(total(), 55_878_744)
        self.assertEqual(s.LIMIT - total(), 4_121_256)
        self.assertEqual(total(p03_depth_format="Depth16Unorm"), 54_368_344)
        # Its two cuts: no M0 bloom level (four accesses) and portals at 15 Hz.
        cuts = 4*640*295*8 + 640*295*8
        self.assertEqual(total() - cuts, 48_326_744)

    def test_return_traffic_on_top_of_the_printed_peaks(self):
        capacity = (Path(__file__).resolve().parents[1] / "m7-capacity.md").read_text(encoding="utf-8")
        row, = (s for s in capacity.splitlines() if s.startswith("| **Peak External BW"))
        note, = (s for s in capacity.splitlines() if "traffic totals are not itemized yet" in s)
        # Areas of the four levels, written out: m3 + 3 x (m2 + m1) + 2 x m0.
        for tier, areas, back, total in (
                ("DH", (1280*720, 640*360, 320*180, 160*90), 10_886_400, 270_386_400),
                ("DL", (960*540, 480*270, 240*135, 120*67), 6_123_360, 165_623_360),
                ("MH", (800*370, 400*185, 200*92, 100*46), 3_495_200, 85_195_200)):
            m0, m1, m2, m3 = areas
            self.assertEqual(4*(m3 + 3*(m2 + m1) + 2*m0), back)
            self.assertEqual(gpu.bloom_upsample(gpu.bloom_levels(tier), 4), back)
            self.assertEqual(gpu.peak_with_return(tier), total)
            self.assertIn(f"`{gpu.PRINTED_PEAKS[tier]/1e6:.1f}` `[E]`", row)
            self.assertIn(f"{total//1000/1000:.3f}", note)
            # Only Desktop-High misses its cap when the return is not inside.
            self.assertEqual(total > gpu.TRAFFIC_CAPS[tier], tier == "DH")
        caps = " / ".join(f"{n//1_000_000}" for n in (*gpu.TRAFFIC_CAPS.values(), s.LIMIT))
        self.assertIn(f"peak external traffic caps `{caps} MB/frame`", capacity)

    def test_desktop_high_ledger_is_open(self):
        ledger = gpu.desktop_high_ledger()
        events, pixels = ledger["events"], 2560*1440
        # Bytes per pixel, once for each write or reading pass outside the bloom chain:
        # F4, velocity, depth, history 4+4 each, scene 8+8, display 8+8, swapchain 4,
        # three more depth reads 4 each, half-size soft color 2+2. Then linear depth and shadow pools.
        self.assertEqual(ledger["listed_without_bloom"],
                         (4*8 + 16 + 16 + 4 + 12 + 4)*pixels + 2*2_448_000 + 2*2*384*8_192)
        self.assertEqual(ledger["listed_without_bloom"], 327_136_512)
        bloom = {k: n for k, n in events.items() if k[0] == "m" or k.startswith("bloom")}
        # The full-size RGBA16F prefilter read exists only for bloom.
        self.assertEqual(bloom["bloom_prefilter_read"], 8*pixels)
        self.assertEqual(sum(bloom.values()), 8*pixels + 4_896_000 + 4_838_400 + 10_886_400 + 3_686_400)
        self.assertEqual(sum(bloom.values()) + ledger["listed_without_bloom"], ledger["listed"])
        self.assertEqual(ledger["listed"], 380_934_912)
        self.assertEqual(ledger["over_cap"], 110_934_912)
        # The surfaces match the 6.4 table, each named once.
        capacity = (Path(__file__).resolve().parents[1] / "m7-capacity.md").read_text(encoding="utf-8")
        named, = (r for r in capacity.splitlines() if r.startswith("| Named simultaneous subtotal |"))
        stored = sum(events[k] for k in ("f4_write", "velocity_write", "depth_write", "previous_depth_read",
                                         "history_write", "previous_history_read", "display_write"))
        self.assertEqual(f"{stored:,}", named.split("|")[2].strip())
        # Neither the printed estimate nor the ledger is a pass. The listed floor
        # is over the cap even without any bloom pass.
        self.assertEqual((ledger["printed"], ledger["printed_contents"]), (259_500_000, "not itemised"))
        self.assertEqual(ledger["printed_with_return"], 270_386_400)
        self.assertGreater(ledger["listed_without_bloom"], ledger["cap"])
        self.assertIn("open", ledger["verdict"])
        cmd = [sys.executable, "-ISB", gpu.__file__]
        run = subprocess.run(cmd + ["--desktop-high"], capture_output=True, check=True)
        self.assertEqual(json.loads(run.stdout), ledger)
        for bad in ([], ["one"], ["one", "two", "--desktop-high"], ["--desktop-high", "--families"]):
            run = subprocess.run(cmd + bad, capture_output=True)
            self.assertEqual((run.returncode, run.stdout), (2, b""))


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        print(json.dumps(dict(pixels=pixel_cases(), thermal_4x=thermal_cases(),
                              early=budgets("early"), fixed=budgets("fixed"),
                              grid_early=budgets("early", True), grid_fixed=budgets("fixed", True)),
                         sort_keys=True, indent=2))
    else:
        unittest.main()
