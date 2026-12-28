"""End-to-end charges for GVP1. No physical-device admissions."""
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_grid_admission as joined
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_grid_admission as joined


grid, s, m = joined.grid, joined.s, joined.m


def _eval_3phase_packet(j, packet, frames, releases, grant, worker_mibs, k0, k1):
    """Simulate one 3-display streaming group splitting 65 leaves across phases 0/1/2.

    Every byte of `packet.stored` is reread and every byte of `4 MiB` (`w.GROUP`)
    is digested. Phase 1 verifies leaves 0..32 (>= 2 MiB) by `origin + 48,250 us`
    (matching `writer._windows` on frame `3j+1`), and phase 2 pipelines leaf-level
    staging of leaves 32..64 against decode to finish frame `3j+2` before `submitted`.
    """
    if __package__:
        from . import test_m7_grid_shaping as shaped
    else:
        import test_m7_grid_shaping as shaped
    worker_bps = worker_mibs * s.MIB
    cold_bps = grant.cold
    origin = j * shaped.w.PERIOD
    r1 = origin + shaped.RESUME
    r2 = origin + 66_667
    pinned = origin + 1_000 + s._us(packet.stored, cold_bps)
    read = decode = pinned
    free = [pinned, pinned]
    fetched = [0, 0, 0]
    digested = [0, 0, 0]
    d0_done = d1_done = half_done = pinned
    stage_t = r2 + shaped.writer.CAP.setup
    for i, (size, n) in enumerate(packet.sizes):
        leaf = min(shaped.w.LEAF, packet.stored - i * shaped.w.LEAF)
        phase = 0 if i < k0 else (1 if i < k0 + k1 else 2)
        gate = pinned if phase == 0 else (r1 if phase == 1 else r2)
        read = max(read, free[i % 2], gate)
        read += s._us(max(leaf, size), worker_bps) + grant.overhead
        decode = max(read, decode, gate)
        decode += s._us(n, worker_bps) + grant.overhead
        free[i % 2] = decode
        fetched[phase] += leaf
        digested[phase] += n
        if phase == 0:
            d0_done = max(d0_done, decode)
        if i == 32:
            half_done = decode
        if phase == 1:
            d1_done = max(d1_done, decode)
        if i >= 32:
            stage_t = max(stage_t, decode) + s._us(n, shaped.writer.CAP.stage)
    if sum(fetched) != packet.stored or sum(digested) != shaped.w.GROUP:
        raise ValueError("incomplete 3-phase packet accounting")
    if d0_done >= r1 or half_done > origin + 48_250 or d1_done >= r2:
        return None
    if read > releases[j].io or decode > releases[j].worker:
        return None
    f1 = frames[3 * j + 1]
    p1 = s.Proof(j, packet.stored_hash, packet.output_hash, pinned, read, half_done)
    shift1 = f1.proof.verified - half_done
    try:
        _, w1 = shaped.writer._windows(f1._replace(proof=p1, ready=f1.ready - shift1), grant.gather)
    except BufferError:
        return None
    f2 = frames[3 * j + 2]
    writer_t = stage_t + 33 * grant.gather
    if writer_t >= shaped.w.SUBMIT + j * shaped.w.PERIOD:
        return None
    reader_t = r2
    for slot in range(f2.first, f2.first + f2.count):
        sz = sum(length for _, _, length in shaped.writer._ranges(slot))
        reader_t += shaped.writer.CAP.setup
        ver = shaped.writer.g.WIDE if slot else 0
        acq = max(writer_t, reader_t + s._us(ver, shaped.writer.CAP.source))
        reader_t = acq + s._us(shaped.writer.g.SLOT - ver, shaped.writer.CAP.source)
        writer_t = reader_t + s._us(sz, shaped.writer.CAP.stage)
        reader_t = writer_t
    if writer_t > f2.submitted:
        return None
    loads = []
    for phase in range(3):
        row = frames[3 * j + phase]
        direct = (3 * (s.MANDATORY + row.mapping) + row.ui
                  + row.count * (shaped.writer.source.SLOT_BYTES + 32))
        again = row.count * shaped.writer.source.SLOT_BYTES
        if row.piece:
            direct += row.piece.end - row.piece.start
        if phase == 0:
            direct += packet.stored
        direct += fetched[phase]
        again += digested[phase]
        loads.append(direct + again)
    slack = min(r1 - 1 - d0_done, origin + 48_250 - half_done,
                r2 - 1 - d1_done, f1.submitted - w1, f2.submitted - writer_t)
    return tuple(loads), slack


def three_phase_schedule(frames, worker_mibs=256):
    """Exact byte-conserving 3-phase worker schedule over all 57 displays.

    Keeps the exact `633,537,472 B` reread traffic and all 57 real frame
    deadlines at the `256 MiB/s` baseline worker floor (0 MiB/s increase),
    eliminating all 16 mixed misses while lowering peak transfer bytes below
    the uniform baseline (`15,051,726 <= 15,149,454 B`).
    """
    if __package__:
        from . import test_m7_grid_shaping as shaped
    else:
        import test_m7_grid_shaping as shaped
    packets, _, _, _ = m.stream_fixture()
    releases = m.source_examples()
    grant = shaped.permit("uniform")
    all_loads = []
    splits = []
    min_slack = 10**9
    for j, packet in enumerate(packets):
        best = None
        unrel = grant.unrelated[3 * j:3 * j + 3]
        for k0 in range(0, 38):
            for k1 in range(max(0, 33 - k0), 66 - k0):
                res = _eval_3phase_packet(j, packet, frames, releases, grant, worker_mibs, k0, k1)
                if res is None:
                    continue
                loads, slack = res
                mm = sum(1 for l, o in zip(loads, unrel) if l + o > s.LIMIT)
                um = sum(1 for l in loads if l + s.HI0 > s.LIMIT)
                cand = (mm, max(loads), um, -slack, k0, k1, loads, slack)
                if best is None or cand < best:
                    best = cand
        if best is None:
            raise BufferError(f"infeasible 3-phase schedule for packet {j} at {worker_mibs} MiB/s")
        splits.append((best[4], best[5]))
        all_loads.extend(best[6])
        min_slack = min(min_slack, best[7])
    for row in frames[48:]:
        direct = (3 * (s.MANDATORY + row.mapping) + row.ui
                  + row.count * (shaped.writer.source.SLOT_BYTES + 32))
        again = row.count * shaped.writer.source.SLOT_BYTES
        all_loads.append(direct + again)
    exposure = shaped._exposure(tuple(all_loads), grant.unrelated)
    return dict(reread=exposure, worker_mibs=worker_mibs, splits=tuple(splits),
                min_slack_us=min_slack, loads=tuple(all_loads))


def comparison_rows():
    """Paired pressure bounds. The full byte checks run in the source and ring suites."""
    if __package__:
        from . import test_m7_grid_shaping as shaped
    else:
        import test_m7_grid_shaping as shaped
    frames = joined.traffic.replay("early", True)
    legacy = s.plan(s.permit("early"))
    if (tuple((x.first, x.count, x.decoded, x.piece, x.ui, x.submitted, x.remapped)
              for x in frames) != tuple((x.first, x.count, x.decoded, x.piece, x.ui,
                                         x.submitted, x.remapped) for x in legacy)):
        raise ValueError("grid calendar altered the underlying workload")
    base, alt = s.compare()["early"], grid.quote()
    for metric, unit, scope in (
        ("copy_bytes", "destination bytes", "Includes the shared u16 image in both arms."),
        ("mapped", "mapped bytes", "57 displays including the stream and fresh screen."),
        ("asset_debit", "logical asset bytes", "Original slot debit, including the D19 screen."),
    ):
        yield "D39 static grid", unit, base[metric], alt[metric], "Early split vs GVP1. "+scope
    yield ("D39 static grid loading", "peak eligible bytes",
           base["loading"]["peak"], alt["loading"]["peak"],
           "Same old readers, six extra pages in GVP1, no thermal option or source book.")
    costs = grid.floor.charges(1)
    yield ("D17 ordered standby", "texture bytes",
           costs["three_banks"], costs["standby"],
           "Three full vs one smaller bank at 70% heat reserve. Tables included, same three output holds.")
    # Recompute the complete combined sensitivity, with no assumed refunds.
    hot = grid.floor.price()
    packed = grid.quote(floor_banks=1, extra=joined.src.ROOT_BYTES)
    if hot["source_credit"] or packed["source_credit"] or hot["loading"]["eligible"] != 72:
        raise ValueError("changed thermal price or eligibility")
    yield ("D39 hot grid", "peak eligible bytes", hot["loading"]["peak"], packed["loading"]["peak"],
           "Both keep the thermal bank and native outputs. GVP1 also pays the sidecar root.")
    yield ("D39 sidecars", "first input bytes", len(s.SLABS)*grid.g.SLOT,
           len(s.SLABS)*joined.src.SLOT_BYTES+joined.src.ROOT_BYTES,
           "Original slots vs authorized exact substitute including the book. Excludes W7, further reads and cook.")
    baseline = joined.traffic.budgets("early", True)["service"]
    for more, label in ((False, "direct"), (True, "extra reads")):
        candidate = joined._exposure(frames, more)
        yield ("D39 alternate sources "+label, "disjoint bytes",
               baseline["total"], candidate["total"],
               "GVP1 raw inputs vs sidecar and W7 views over 57 displays. Book before display zero.")
    q = shaped.report()
    x, y = q["uniform"], q["mixed"]
    if x["permit"]["unrelated"] != y["permit"]["unrelated"]:
        raise ValueError("different background assumptions")
    sched = three_phase_schedule(frames, worker_mibs=x["permit"]["worker"] // s.MIB)
    if sched["reread"]["total"] != x["reread"]["total"]:
        raise ValueError("3-phase schedule did not conserve exact reread bytes")
    for key, unit in (("mixed_misses", "mixed misses"), ("peak", "transfer peak bytes"),
                      ("misses_52_7", "uniform misses")):
        yield ("D39 early transfer dates", unit, x["reread"][key], sched["reread"][key],
               "Two extra reads. 2-phase uniform 34 leaves vs 3-phase half-piece leaf-pipelined schedule at 256 MiB/s. Exact 633,537,472 B conserved.")
    yield ("D39 early transfer dates", "required worker MiB/s",
           x["permit"]["worker"]//s.MIB, sched["worker_mibs"],
           "Simultaneous service floor on each worker. Both keep 256 MiB/s worker and 176 MiB/s cold input.")


class GridPricing(unittest.TestCase):
    def test_six_live_extents_two_calendars_no_implicit_retirement(self):
        result = grid.report()
        for kind, high, slack in (("early", 2130176, 2272), ("fixed", 2277376, 1754)):
            x = result[kind]
            self.assertEqual(sum(x["slabs"]), 4292608)
            self.assertEqual((x["copy_bytes"], x["index_bytes"]), (4931584, 638976))
            self.assertEqual((x["peak_mapping"], x["minimum_writer_slack_us"]), (high, slack))
            self.assertEqual((x["mapped"], x["asset_debit"]), (73036288, 234881024+(995840 if kind == "early" else 0)))
            self.assertEqual(x["source_credit"], 0)
            self.assertEqual(x["additional"], 98304)
            self.assertEqual(x["loading"]["peak"], 1584654618)
            self.assertEqual(x["settled"]["peak"], 1419012378)
            self.assertEqual(x["fully_disjoint"]["total"], 3794721312)
        self.assertEqual(result["hot_all_old"]["peak"], 1595025690)
        self.assertEqual(result["hot_three_banks"]["peak"], 1607018778)
        self.assertEqual(result["hot_after_both"]["peak"], 1418832154)
        self.assertEqual(result["hot"]["settled"]["peak"], 1427253530)

    def test_output_top_up_and_bank_cost_for_every_placement(self):
        def rows(k):
            with patch.object(m.r, "summary", wraps=m.r.summary) as total:
                grid.quote(floor_banks=k)
            self.assertEqual(total.call_count, 2)
            return tuple(x for call in total.call_args_list for x in call.args[0])
        old = rows(0)
        self.assertEqual(len(old), 576)
        self.assertEqual(set(x.old for x in old), {0, 1, 2})
        for k in (1, 2, 3):
            for a, b in zip(old, rows(k)):
                self.assertEqual(b._replace(peak=a.peak), a)
                self.assertEqual(b.peak-a.peak, (2-a.old)*6291456+8241152+(k-1)*7061504)
        for cost, fit in ((17716966, 72), (17716967, 68)):
            r = grid.quote(floor_banks=1, extra=cost)["loading"]
            self.assertEqual((r["controls"], r["eligible"], r["fit"]), (288, 72, fit))
            self.assertEqual(r["margin"], 17716966-cost)

    def test_strict_release_and_unapproved_paths(self):
        grant = grid.permit("early")
        rows = grid.plan(grant)
        releases = m.example_releases(m.timeline())
        t = grant.split.starts[4]
        self.assertEqual(releases[0].released, t-1)
        for time, released in ((t-1, 7), (t, 6)):
            result = grid.quote(releases=(releases[0]._replace(released=time),)+releases[1:])
            self.assertEqual(result["released"][4], released)
        proof = m.source_examples()
        for bad in (grant._replace(scratch=0), grant._replace(layout=b"GVP0"),
                    grant._replace(digest=bytearray(grant.digest)),
                    grant._replace(split=grant.split._replace(epoch=True)),
                    grant._replace(reader=False), grant._replace(matched=1),
                    grant._replace(dormant=False), grant._replace(extents=grant.extents[::-1])):
            self.assertRaises(ValueError, grid.assess, bad, rows, releases, source_releases=proof)
        self.assertRaises(BufferError, grid.assess, grant, rows, releases, source_releases=None)
        for bad in (grid.plan(grid.permit("fixed")), s.plan(grant.split),
                    (rows[0]._replace(success=1),)+rows[1:]):
            self.assertRaises(BufferError, grid.assess, grant, bad, releases, source_releases=proof)
        for bad in (dict(floor_banks=True), dict(floor_banks=4), dict(pressure=-1), dict(extra=0.)):
            self.assertRaises(ValueError, grid.quote, **bad)


class SourceJoin(unittest.TestCase):
    def test_whole_workload_and_external_ranges(self):
        x = joined.report()
        self.assertEqual(x["proof"]["written"], 4931584)
        self.assertEqual(x["proof"]["screen"]["start"], 33024)
        proof = x["proof"]

        class Alias(str):
            pass

        stale = {Alias(k): v for k, v in proof["stream"].items()}
        for bad in (dict(proof, stream=stale), dict(proof, written=4931584.), dict(proof, mappings=57.),
                    dict(proof, stream=dict(proof["stream"], copies=0)),
                    dict(proof, screen=dict(proof["screen"], start=1114112)),
                    dict(proof, sha256=""), dict(proof, surplus=True)):
            with patch.object(joined.ring, "verify", return_value=bad):
                self.assertRaises(ValueError, joined.report)
        self.assertEqual((x["guarded_slack_us"], x["root_before_display_zero"]), (2173, 16384))
        self.assertEqual(x["loading"]["margin"], 17700582)
        self.assertEqual(x["settled"]["comfort_margin"], 32662450)
        first, again = x["direct"], x["reread"]
        # Independently account for all 57 displays, including UI and lookup reads.
        y = 2*67123424 + 80*(65536+32) + 995840 + 67108864 + 3*(57*786432+73036288)
        self.assertEqual(first["total"], y)
        self.assertEqual(again["total"], y+80*65536+67108864)
        for r, low, high in ((first, 14780078, 14845614), (again, 18778926, 18909710)):
            self.assertEqual((r["first"], r["end"], r["worst_display"]), (1, 2, 1))
            self.assertEqual((r["peak_floor"], r["peak_if_concentrated"]), (low, high))
            self.assertEqual(r["hi0_min_excess"], low-7300000)
            self.assertGreater(r["color_spill_slack"], 0)
            self.assertLess(r["max_uniform_other_guaranteed"], r["max_uniform_other_possible"])

    def test_failed_evidence_never_returns_a_bound(self):
        self.assertRaises(BufferError, joined.report, gather_us=66)
        self.assertRaises(ValueError, joined.report, extra=False)
        with patch.object(joined.ring, "verify", return_value={}):
            self.assertRaisesRegex(ValueError, "incomplete", joined.report)


class Transition(unittest.TestCase):
    def test_separate_reader_inventory_and_service(self):
        x = joined.transition()
        self.assertEqual(x["qualification"], "unverified")
        self.assertEqual((x["book"], x["used"]), (32768, 30080))
        self.assertEqual(x["loading"]["margin"], 15_554_278)
        self.assertEqual((x["live_slack"], x["screen_slack"]), (482720, 891808))
        self.assertEqual((x["extra_source_read"], x["extra_breaks"], x["extra_mesh_read"]),
                         (60104032, 71191392, 63711584))
        self.assertEqual([p["remaining"] for p in x["screens"]], [95856, 0])
        self.assertEqual(len({x["controls"]["screen"], *(p["source"] for p in x["screens"])}), 3)
        for p in x["screens"]:
            self.assertEqual((p["display"], p["live_display"], p["start"], p["end"]), (72, 24, 0, 995840))
        self.assertEqual(x["programs"], dict(changed=5, coexisting=50, keys=45, sites_to_repeat=65,
                                              direct_sites=16, original_sites=296, shipping_modules_checked=False,
                                              vx_changed=4, wave_zero_changed=4))
        self.assertEqual(x["timeline"]["min_writer_us"], 5226)
        self.assertEqual(x["timeline"]["min_prefix_us"], 52)

    def test_old_offsets_or_source_digest_do_not_qualify(self):
        lead = joined.lead
        original = lead.plan(lead.permit())
        a, b = original.displays[24], original.displays[72]
        wrong = list(original.displays)
        wrong[72] = b._replace(asset=a.asset)
        self.assertRaises(BufferError, joined._screen, original._replace(displays=tuple(wrong)), False)
        self.assertRaises(ValueError, joined._screen, original, 1)
        trial = joined.strips.trial()
        with patch.object(joined.strips, "trial", return_value=trial):
            self.assertRaisesRegex(ValueError, "screen binding", joined._screen, original, True)
        with patch.object(joined.strips, "SCREEN_HASH", joined.ring.SCREEN_HASH):
            self.assertRaisesRegex(ValueError, "screen binding", joined._screen, original, False)
        for bad in (False, 0, -1, 4, 1.0):
            self.assertRaises(ValueError, joined.transition, floor_banks=bad)
        for bad in (dict(extra=True), dict(extra=-1), dict(pressure=2**64)):
            self.assertRaises(ValueError, joined.transition, **bad)

    def test_every_affected_member_requalifies(self):
        boot = grid.floor.boot
        manifest = boot.example()
        with patch.object(joined, "SITES", joined.SITES | {("17D", "missing")}):
            self.assertRaisesRegex(ValueError, "missing reader", joined._programs, manifest)
        with patch.object(joined, "SITES", joined.SITES - {("17D", "map")}):
            self.assertRaises(ValueError, joined._programs, manifest)

class ThreePhaseScheduleTests(unittest.TestCase):
    def test_three_phase_conserves_bytes_meets_deadlines_and_eliminates_regressions(self):
        if __package__:
            from . import test_m7_grid_shaping as shaped
        else:
            import test_m7_grid_shaping as shaped
        frames = joined.traffic.replay("early", True)
        q = shaped.report()
        uniform = q["uniform"]
        sched = three_phase_schedule(frames, worker_mibs=256)
        self.assertEqual(sched["reread"]["total"], uniform["reread"]["total"])
        self.assertEqual(sched["reread"]["total"], 633_537_472)
        self.assertEqual(sched["reread"]["mixed_misses"], 0)
        self.assertLessEqual(sched["reread"]["peak"], uniform["reread"]["peak"])
        self.assertEqual(sched["reread"]["misses_52_7"], 39)
        self.assertEqual(sched["worker_mibs"], 256)
        self.assertGreaterEqual(sched["min_slack_us"], 0)


if __name__ == "__main__":
    unittest.main()

