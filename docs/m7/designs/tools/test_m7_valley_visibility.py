"""Offline planning checks. python3 -ISB designs/tools/test_m7_valley_visibility.py"""
from dataclasses import asdict, replace
from fractions import Fraction
from itertools import product
import json
from math import ceil
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import valley
    from .valley import visibility as v
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import valley
    from valley import visibility as v


Q, W, H = 65536, v.WIDTH, v.HEIGHT


def _snap(value):
    unit, rem = divmod(value, 2048)
    return (unit + int(rem > 1024 or rem == 1024 and unit % 2)) * 2048


def _rays(faces, camera, proxy):
    """Independent inverse pinhole test. No projected edges or painter order.

    For each sample keep the exact front-to-back intersection list. Intern
    equal lists to avoid repeating the same visibility walk 4,140 times.
    """
    twice_f = camera.focal_px * 2
    planes = []
    for index, face in enumerate(faces, 1):
        bounds = face.left, face.right, face.bottom, face.top
        if proxy:
            bounds = tuple(map(_snap, bounds))
        depth = camera.distance_m * Q + face.depth
        planes.append((depth, index, *(n * twice_f for n in bounds)))
    classes, pixels = {}, bytearray()
    for y in range(-1, H + 1):
        for x in range(-1, W + 1):
            hits = []
            for z, index, left, right, bottom, top in planes:
                x_at_z = camera.eye_q16 * twice_f + (2 * x + 1 - W) * z
                y_at_z = 3 * Q * twice_f + (H - 1 - 2 * y) * z
                if left <= x_at_z < right and bottom < y_at_z <= top:
                    hits.append((z, index))
            order = tuple(index for _, index in sorted(hits))
            pixels.append(classes.setdefault(order, len(classes)))

    def cast(mask):
        table = bytes(next((i for i in path if not faces[i-1].bit or faces[i-1].bit & mask), 0)
                      for path in classes)
        return bytes(pixels.translate(table.ljust(256, b"\0")))
    return cast


def _reference_image(plane, faces, weather):
    stride = W + 2
    color = bytes([178] + [f.light for f in faces]).ljust(256, b"\0")
    light = plane.translate(color)
    ids, values = bytearray(), bytearray()
    for y in range(1, H + 1):
        start = y * stride + 1
        ids.extend(plane[start:start + W])
        for i in range(start, start + W):
            if weather == "clear":
                values.append(light[i])
            elif weather == "mist":
                values.append((3 * light[i] + 128 + 2) // 4)
            else:
                cardinal = light[i - 1] + light[i + 1] + light[i - stride] + light[i + stride]
                diagonal = (light[i - stride - 1] + light[i - stride + 1]
                            + light[i + stride - 1] + light[i + stride + 1])
                average = 4 * light[i] + 2 * cardinal + diagonal
                values.append((average + 16 * 128 + 16) // 32)
    return bytes(ids), bytes(values)


def _reference_cues(low, high, faces, camera):
    """Direct exhaustive square search on the two untagged and tagged images."""
    y = ceil(Fraction(7 * camera.focal_px, 8 * (camera.distance_m - 2)) + Fraction(H - 1, 2))
    low_id, dry = low
    high_id, flood = high
    kinds = ["sky"] + [face.kind for face in faces]
    starts = {}
    for i, primitive in enumerate(low_id):
        kind = kinds[primitive]
        if kind not in ("gauge", "opening") or kind in starts:
            continue
        top, left = divmod(i, W)
        if top > H - 4 or left > W - 4:
            continue
        if any(kinds[low_id[j]] != kind or kinds[high_id[j]] != "water"
               for row in range(i, i + 4*W, W) for j in range(row, row + 4)):
            continue
        if any(kinds[low_id[j]] != "water" or dry[j] > 110
               for j in (y*W + left+1, y*W + left+2)):
            continue
        if all(dry[j] >= 150 and flood[j] <= 90
               for j in (i+W+1, i+W+2, i+2*W+1, i+2*W+2)):
            starts[kind] = left
    return starts


class FordVisibility(unittest.TestCase):
    def test_all_masks_against_independent_rays_filters_and_minimum(self):
        cuts = v.ford_history()
        faces = [v._faces(cut) for cut in cuts[:2]]
        totals = {mask: 0 for mask in range(64)}
        misses = {mask: [] for mask in totals}
        rays = {}
        for row, camera in enumerate(v.APPROACHES):
            pose = camera.distance_m, camera.eye_q16, camera.focal_px
            if pose not in rays:
                rays[pose] = [tuple(_rays(f, camera, detail) for f in faces)
                              for detail in (False, True)]
            full, proxy = rays[pose]
            pair = v._Pair(faces, camera)
            reference = tuple(_reference_image(ray(63), f, camera.weather) for ray, f in zip(full, faces))
            self.assertEqual(tuple((p.ids, p.light) for p in pair.reference), reference)
            lookup = {}
            for mask in totals:
                planes = tuple(ray(mask) for ray in proxy)
                if planes not in lookup:
                    frames = tuple(_reference_image(p, f, camera.weather) for p, f in zip(planes, faces))
                    cues = _reference_cues(*frames, faces[0], camera)
                    loss = sum(abs(a - b) for i, frame in enumerate(frames)
                               for a, b in zip(frame[1], reference[i][1]))
                    lookup[planes] = frames, cues, loss
                frames, cues, loss = lookup[planes]
                observed = pair.render(mask)
                self.assertEqual(tuple((p.ids, p.light) for p in observed), frames, (row, mask))
                expected = int("gauge" in cues) + 2 * int("opening" in cues)
                self.assertEqual(pair.evaluate(mask), (expected, loss), (row, mask))
                if expected == 3:
                    self.assertGreaterEqual(abs(cues["opening"] - cues["gauge"]), 6)
                totals[mask] += loss
                for kind in ("gauge", "opening"):
                    if kind not in cues:
                        misses[mask].append((row, kind))

        for cap, resident in ((20, 576), (22, 576), (24, 576), (48, 576), (24, 432), (24, 431)):
            choices = []
            for mask, error in totals.items():
                count = 2 * sum(not f.bit or bool(mask & f.bit) for f in faces[0])
                bucket = 24 if count <= 8 else 72 if count <= 24 else 144
                peak = sum((bucket, 144, bucket, 144))
                if not misses[mask] and count <= cap and peak <= resident:
                    choices.append((max(Fraction(count, cap), Fraction(peak, resident)), error, mask))
            report = v.cook(triangles=cap, resident=resident)
            if not choices:
                self.assertIsNone(report.chosen)
                self.assertTrue(report.failures)
            else:
                self.assertEqual((report.chosen.error, report.chosen.mask), min(choices)[1:])

    def test_hidden_stone_and_joint_course(self):
        report = v.cook()
        direct = v.cook(direct=True)
        self.assertEqual(direct, replace(report, filtered_images=1392))
        self.assertEqual((report.joint_tests, report.filtered_images), (684, 621))
        self.assertEqual(report.chosen, v.Candidate(13, 22, 72, 432, (), 23412))
        self.assertEqual(report.individual.mask, 3)
        self.assertEqual(report.individual.misses, tuple((i, "opening") for i in range(12)))
        self.assertEqual(report.individual.error, 143201)
        self.assertLess(report.joint_tests, 64 * len(v.APPROACHES))
        self.assertLess(report.filtered_images, 2 * report.joint_tests)
        faces = [v._faces(cut) for cut in v.ford_history()[:2]]
        for camera in v.APPROACHES:
            pair = v._Pair(faces, camera)
            self.assertEqual([pair.evaluate(m)[0] for m in (1, 2, 3, 13)], [1, 2, 1, 3])
            if camera.distance_m == 144:
                self.assertEqual([pair.evaluate(m)[0] for m in (4, 8, 12)], [0, 0, 2])
            if camera.weather == "rain":
                self.assertEqual(pair.evaluate(50)[0], 2)
            elif camera.weather == "clear":
                self.assertEqual(pair.evaluate(50)[0], 3)
        self.assertEqual(v.cook(triangles=20).failures, tuple((i, "opening") for i in range(3, 12)))

    def test_unseen_poses_without_reselection(self):
        faces = [v._faces(cut) for cut in v.ford_history()[:2]]
        chosen = v.cook().chosen.mask
        for args in ((110, -27000, 1050), (125, 39000, 1135), (136, 1700, 1200), (148, -8700, 1140)):
            for weather in ("clear", "mist", "rain"):
                pair = v._Pair(faces, v.Approach(*args, weather))
                self.assertEqual(pair.evaluate(chosen)[0], 3)
        far = v.Approach(2000, 0, 1152, "rain")
        self.assertEqual(v.cook(cameras=(far,)).failures, ((0, "full detail"),))

    def test_bright_substitutes_and_thin_strips_are_insufficient(self):
        camera = v.APPROACHES[9]
        first, flood, last = v.ford_history()
        faces = tuple(v._faces(f) for f in (first, flood))
        self.assertEqual(faces[0], v._faces(last))
        pair = v._Pair(faces, camera)
        low, high = pair.render(13)
        blank, _ = pair.render(0)
        # Even exactly matching luma is no evidence of the source or of
        # immersion. Correct source with no visible contrast also fails.
        self.assertEqual(v._witnesses(replace(blank, light=low.light), high, camera), 0)
        self.assertEqual(v._witnesses(low, replace(low, light=high.light), camera), 0)
        self.assertEqual(v._witnesses(replace(low, light=high.light), high, camera), 0)
        thin = [tuple(replace(f, right=f.left + Q//8) if f.kind == "opening" else f for f in state)
                for state in faces]
        self.assertEqual(v._Pair(thin, camera).evaluate(13)[0], 1)
        # Near-only 20-triangle selection loses the farther aperture.
        short = v.cook(cameras=v.APPROACHES[:3]).chosen
        self.assertEqual((short.mask, short.triangles), (9, 20))
        self.assertEqual(pair.evaluate(short.mask)[0], 1)

    def test_exact_contour_near_plane_and_caps(self):
        camera = v.Approach(32, 0, 1024, "clear")
        exact_half = v._Face(Q // 64, 2*Q, Q, 3*Q, 0, 160)
        v._project([replace(exact_half, left=exact_half.left - 1)], camera, True)
        for f in (exact_half, replace(exact_half, left=0, right=4),
                  replace(exact_half, left=1000, bottom=2*Q + 1000)):
            with self.assertRaisesRegex(ValueError, "contour"):
                v._project([f], camera, True)
        behind = replace(camera, distance_m=2)
        self.assertEqual(v.cook(cameras=(behind,)).failures, ((0, "near plane"),))
        self.assertEqual(v.cook(cameras=(camera,)).failures, ((0, "contour"),))
        for kwargs in (dict(cameras=()), dict(cameras=[camera]), dict(cameras=(camera,)*65),
                       dict(cameras=(None,)), dict(triangles=True), dict(triangles=49),
                       dict(resident=577), dict(resident=-1), dict(direct=1)):
            with self.assertRaises(ValueError):
                v.cook(**kwargs)
        for kwargs in (dict(distance_m=0), dict(weather="unknown"), dict(eye_q16=True),
                       dict(focal_px=10.0)):
            with self.assertRaises(ValueError):
                replace(camera, **kwargs)

    def test_ford_fixture_and_gallery(self):
        raw = Path(__file__).resolve().parent.joinpath("procgen_v2", "ford-history.json").read_bytes()
        cuts = v.ford_history(raw)
        self.assertEqual([(p.generation, p.level_q16-p.bed_q16, p.deck_q16-p.level_q16) for p in cuts],
                         [(1, Q//4, 3*Q//4), (2, 2*Q, -Q), (3, Q//4, 3*Q//4)])
        for corrupt in (raw.replace(b'"generation":1', b'"generation":true'),
                        raw.replace(b'"generation":3', b'"generation":1'),
                        raw.replace(b'147456', b'131071'), raw.replace(b'true', b'false'),
                        raw.replace(b'196608', b'262144'), raw.replace(b'"edge":1', b'"edge":1,"edge":1'),
                        bytearray(raw), raw[:50], b"[" * 2000):
            self.assertEqual(v.ford_history(corrupt), ())
            self.assertIsNone(v.ford_lab(corrupt))
            self.assertIsNone(v.cook(raw=corrupt).chosen)
        gallery = json.loads(json.dumps(v.ford_lab(raw)))
        self.assertEqual(gallery["levels_q16"], [p.level_q16 for p in cuts])
        self.assertEqual([a["qualified"] for a in gallery["variants"]], [True, False, True])
        self.assertEqual(len(gallery["views"]), 12)
        for row in gallery["views"]:
            self.assertEqual(len(row["images"]), 3)
            for low, high in row["images"]:
                self.assertEqual(len(low), len(high))
                self.assertEqual(len(low), H)
                self.assertTrue(all(len(bytes.fromhex(s)) == W for s in low + high))
                self.assertNotEqual(low, high)


class PublicCuts(unittest.TestCase):
    def test_local_owners_without_diagnostics(self):
        def forbidden(*args, **kwargs):
            self.fail("private diagnostic or save read")

        with patch.object(valley.Result, "summary", forbidden), \
                patch.object(valley.Result, "checkpoint", forbidden), \
                patch.object(v.market.Market, "summary", forbidden), \
                patch.object(v.courier.Ferry, "summary", forbidden), \
                patch.object(v.society.Society, "summary", forbidden):
            for options, lamp in (({}, True), (dict(flood=True, permit=True), True),
                                  (dict(stale=True), False), (dict(oil_at=4), False),
                                  (dict(restock=False), False), (dict(cancelled=False), True)):
                runner = valley.start(valley.scenario(**options))
                self.assertIsNone(v.local_board(runner.advance(2), "quay"))
                result = runner.advance(3)
                self.assertEqual(v.local_board(result, "quay"),
                                 dict(day=3, lamp=lamp, sailing="departed" if lamp else "cancelled"))
                self.assertIsNone(v.local_board(result, "ford"))
                self.assertIsNone(v.local_board(runner.advance(4), "quay"))
            runner = valley.start(valley.scenario(restock=False, split_customs=True))
            boards = [v.local_board(runner.advance(day), "ridge") for day in range(2, 7)]
            self.assertEqual([b["phase"] for b in boards], ["idle", "seeking", "booked", "suspended", "open"])
            self.assertEqual([b["opened_on"] for b in boards], [0, 0, 0, 5, 5])
            self.assertEqual([b["extra_capacity"] for b in boards], [0, 0, 0, 0, 1])
            self.assertEqual([b["packing"] for b in boards], [[], [], [], ["loop", "cross"], ["cross", "cross"]])
            boards[-1]["packing"].clear()
            self.assertEqual(v.local_board(runner.result(), "ridge")["packing"], ["cross", "cross"])

    def test_mixed_or_unpublished_cuts_are_neutral(self):
        scenario = valley.scenario(run=17, branch=4)
        runner = valley.start(scenario)
        prior, result = runner.advance(2), runner.advance(3)
        bad = valley.start(replace(scenario, restock=False)).advance(3)
        state = result.state
        oil, ledger = state.market, state.market.ledger
        for source in (None, {}, result.summary(), result.view(90), prior, v.ford_history()[1],
                       replace(result, scenario=replace(scenario, branch=7)),
                       replace(result, state=replace(state, society=prior.state.society)),
                       replace(result, state=replace(state, agreement=prior.state.agreement)),
                       replace(result, state=replace(state, market=bad.state.market)),
                       replace(result, state=replace(state, ferry=bad.state.ferry)),
                       replace(result, state=replace(state, market=replace(oil, topology=True))),
                       replace(result, state=replace(state, market=replace(oil, ledger=None)))):
            self.assertIsNone(v.local_board(source, "quay"))
        receipt, = ledger.window
        for fake in (ledger._replace(window=(object(),)), ledger._replace(window=()),
                     ledger._replace(window=(receipt._replace(goods=4.0),)),
                     ledger._replace(generation=ledger.generation + 1)):
            candidate = replace(result, state=replace(state, market=replace(oil, ledger=fake)))
            self.assertIsNone(v.local_board(candidate, "quay"))
        stale = replace(result, state=replace(state, society=bad.state.society))
        self.assertIsNone(v.local_board(stale, "ridge"))
        self.assertIsNone(v.local_board(result, ["ridge"]))

    def test_private_histories_do_not_change_plans_or_resets(self):
        histories, observations, operator = set(), set(), set()
        for donor, support, disclose, cancelled in product(("Kit", "Maren"), (True, False),
                                                            (True, False), (True, False)):
            inputs = valley.scenario(donor=donor, support=support, disclose=disclose,
                                     cancelled=cancelled, run=39, branch=81)
            runner = valley.start(inputs)
            result = runner.advance(3)
            histories.add(result.checkpoint())
            operator.add(str(result.view(90)))
            observed = []
            for site in ("quay", "ridge"):
                key = v.Stamp(site, 39, 81, 3, 1, 2, 1, 7)
                local = v.LocalView(site)
                local.publish(key, result)
                for nearby, visible in ((False, True), (False, True), (True, True), (True, False),
                                        (False, False), (True, True)):
                    plan = local.draw(key, v.Ready(key, 1, True), local=visible, device=1, near=nearby)
                    observed.append(asdict(plan))
                restored = valley.start(inputs).restore(runner.checkpoint())
                local.publish(key, restored)
                retry = local.draw(key, v.Ready(key, 1, True), local=True, device=1, near=True)
                self.assertFalse(retry.reset)
                observed.append(asdict(retry))
            observations.add(json.dumps(observed, sort_keys=True))
        self.assertEqual(len(histories), 16)
        self.assertGreater(len(operator), 1)
        self.assertEqual(len(observations), 1)
        output, = observations
        for forbidden in ("Kit", "Maren", "courier", "ticket", "booking", "votes", "support"):
            self.assertNotIn(forbidden, output)

    def test_ford_generation_reuse_and_late_device(self):
        a, b, c = v.ford_history()
        first = v.Stamp("ford", 1, 1, 0, 1, 2, 7, 1)
        second = replace(first, revision=2, release=2)
        third = replace(first, revision=3, release=3)
        site = v.LocalView("ford")

        def draw(key, ready, device=1):
            return site.draw(key, ready, local=True, device=device, near=True, camera=v.APPROACHES[0])

        none, clear = v.Plan(None, "neutral", False), v.Plan(None, "neutral", True)
        site.publish(first, a)
        self.assertEqual(draw(first, v.Ready(first, 1)), v.Plan(a, "proxy", True))
        self.assertEqual(draw(first, v.Ready(first, 1, True)), v.Plan(a, "near", True))
        self.assertEqual(draw(first, v.Ready(first, 1, True)), v.Plan(a, "near", False))
        self.assertEqual(draw(second, v.Ready(first, 1)), clear)
        self.assertEqual(draw(first, v.Ready(first, 1)), none)
        site.publish(second, a)
        self.assertEqual(draw(second, v.Ready(second, 1)), none)
        site.publish(second, b)
        self.assertEqual(draw(second, v.Ready(second, 1, True)), v.Plan(b, "near", True))
        site.publish(third, c)
        self.assertEqual(draw(third, v.Ready(first, 1)), clear)
        site.publish(first, a)
        self.assertEqual(draw(first, v.Ready(first, 1)), none)
        site.publish(third, c)
        self.assertEqual(draw(third, v.Ready(third, 1)), v.Plan(c, "proxy", True))
        self.assertEqual(draw(third, v.Ready(third, 1), device=2), clear)
        self.assertEqual(draw(third, v.Ready(third, 1)), none)
        self.assertEqual(draw(third, v.Ready(third, 2), device=2), v.Plan(c, "proxy", True))
        self.assertEqual(draw(third, None, device=2), clear)

    def test_weather_cutover_and_unqualified_camera(self):
        screen = v.LocalView("ford")
        key = v.Stamp("ford", 1, 1, 0, 1, 1, 1, 1)
        first = v.ford_history()[0]
        ready = v.Ready(key, 1, True)
        clear, _, rain = v.APPROACHES[:3]

        def draw(camera, near=True):
            return screen.draw(key, ready, local=True, device=1, near=near, camera=camera)

        for source in (replace(first, generation=True), replace(first, bed_q16=2.0 * Q),
                       replace(first, level_q16=1), valley.start().advance(3)):
            screen.publish(key, source)
            self.assertEqual(draw(clear), v.Plan(None, "neutral", False))
        screen.publish(key, first)
        self.assertEqual(draw(clear), v.Plan(first, "near", True))
        self.assertEqual(draw(rain), v.Plan(first, "near", True))
        self.assertEqual(draw(rain), v.Plan(first, "near", False))
        self.assertEqual(draw(rain, near=False), v.Plan(first, "proxy", True))
        self.assertEqual(draw(replace(rain, distance_m=2000)), v.Plan(None, "neutral", True))
        self.assertEqual(draw(None), v.Plan(None, "neutral", False))

    def test_presentation_scope_no_stale_proxy(self):
        result = valley.start().advance(3)
        stamp = v.Stamp("quay", 1, 1, 3, 1, 5, 6, 7)
        resident, draw = v.Ready(stamp, 1), v.LocalView("quay")
        args = dict(local=True, device=1, near=False)
        draw.publish(stamp, result)
        self.assertEqual(draw.draw(stamp, resident, **args).observation, v.Quay(3, True, "departed"))
        private = valley.scenario(donor="Maren", cancelled=False, support=False, disclose=False)
        draw.publish(stamp, valley.start(private).advance(3))
        self.assertEqual(draw.draw(stamp, resident, **args), v.Plan(v.Quay(3, True, "departed"), "proxy", False))
        for field in ("revision", "content", "incarnation", "branch", "run", "release"):
            stale = replace(stamp, **{field: getattr(stamp, field) + 1})
            self.assertIsNone(draw.draw(stamp, v.Ready(stale, 1), **args).observation)
        for invalid in (None, {}, stamp, v.Ready(None, 1), v.Ready(stamp, True), v.Ready(stamp, 1, 1)):
            self.assertIsNone(draw.draw(stamp, invalid, **args).observation)
        for option in (dict(local=False), dict(local=1), dict(device=True), dict(near=1)):
            self.assertIsNone(draw.draw(stamp, resident, **{**args, **option}).observation)
        for field in ("revision", "run", "branch"):
            mixed = replace(stamp, **{field: 2})
            screen = v.LocalView("quay")
            screen.publish(mixed, result)
            self.assertIsNone(screen.draw(mixed, v.Ready(mixed, 1), **args).observation)
        with patch.object(v.event, "start", side_effect=AssertionError("owner replay on draw")), \
                patch.object(v, "cook", side_effect=AssertionError("solver on draw")):
            self.assertEqual(draw.draw(stamp, resident, **args).observation, v.Quay(3, True, "departed"))
        # Same stamped public posting cannot be replaced by a distinct fact.
        replacement = valley.start(valley.scenario(approved=False)).advance(3)
        draw.publish(stamp, replacement)
        self.assertEqual(draw.draw(stamp, resident, **args), v.Plan(None, "neutral", True))
        new = replace(stamp, release=8)
        draw.publish(new, replacement)
        self.assertEqual(draw.draw(new, v.Ready(new, 1), **args).observation, v.Quay(3, False, "cancelled"))
        draw.publish(new, v.ford_history()[0])
        self.assertEqual(draw.draw(new, v.Ready(new, 1), **args), v.Plan(None, "neutral", True))
        for option in (dict(day=0), dict(site="unknown"), dict(site="ford"), dict(release=True),
                       dict(content=0), dict(revision=1.0), dict(branch=2**32)):
            with self.assertRaises(ValueError):
                replace(stamp, **option)


if __name__ == "__main__":
    unittest.main()
