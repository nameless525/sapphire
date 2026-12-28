"""D17 raster, D39 optics and primary presentation oracles. No GPU timing or scanout claims."""
from math import cos, hypot, isfinite, log2, tau
from pathlib import Path
import struct
from typing import NamedTuple, Optional
import unittest


def f32(value):
    return struct.unpack("<f", struct.pack("<f", value))[0]


def post_delta(seconds):
    if seconds is None:
        return 0.0
    try:
        dt = f32(seconds)
    except OverflowError:
        return 0.0
    return min(.25, max(0., dt)) if isfinite(dt) else 0.0


def merge(a, b):
    return f32(a[0] + b[0]), a[1] + b[1]


def sample(luma):
    if not isfinite(luma):
        return 0.0, 0
    return f32(log2(min(65504, max(1 / 65536, luma)))), 1


def partials(grid):
    lanes = []
    for y in range(8):
        for x in range(16):
            result = 0.0, 0
            for r in range(8):
                for c in range(4):
                    result = merge(result, sample(grid[(y + 8 * r) * 64 + x + 16 * c]))
            lanes.append(result)
    return lanes


def raster(grid):
    lanes = partials(grid)
    while len(lanes) > 1:
        half = len(lanes) // 2
        lanes = [merge(a, b) for a, b in zip(lanes[:half], lanes[half:])]
    return lanes[0]


def eye(offset, owed, reading, dt, settle=False):
    if not isfinite(offset) or abs(offset) > .75:
        offset = 0.0
    total, count = reading
    if not count:
        return offset, owed or settle
    # Fixture uses authored EV 0.
    exposed = total / count
    wanted = min(.75, max(-.75, min(0, -1.75 - exposed) + max(0, -4.25 - exposed)))
    if owed or settle:
        return wanted, False
    dt = post_delta(dt)
    return offset + min(dt, max(-3 * dt, wanted - offset)), False


def flare(old, measured, dt, live=True, restart=False):
    if not live:
        return 0.0
    if restart or not isfinite(old):
        return measured
    return old + (measured - old) * (1 - .05 ** (post_delta(dt) / .15))


class Knot(NamedTuple):
    # Fixture clock at 480 Hz, i.e. 16 samples per 30 Hz interval.
    tick: int
    x: float
    y: float
    height: float
    camera: int = 1
    pin: tuple = ("sea", 1)  # BI1a body and revision
    source: tuple = ("sea", 1)

    def valid(self):
        return self.pin == self.source and all(map(isfinite, (self.x, self.y, self.height)))

    def gate(self):
        # A vertical near-plane footprint extending 10 cm either side.
        if abs(self.y - self.height) <= .1:
            return 1
        return 2 if self.y < self.height else 0


class Lens(NamedTuple):
    point: Knot
    exit_tick: Optional[int] = None

    def live(self, tick):
        return self.exit_tick is not None and 0 <= tick - self.exit_tick < 1200

    def advance(self, path):
        if not 1 <= len(path) <= 64:
            raise ValueError("unqualified path length")
        old, exit_tick = self
        for p in path:
            if (p.tick != old.tick + 1 or p.camera != old.camera or not p.valid()
                    or hypot(p.x - old.x, p.y - old.y) > 5/16):
                raise ValueError("missing, discontinuous or mismatched sample")
            if p.y < p.height:
                exit_tick = None
            elif old.y < old.height:
                exit_tick = p.tick
            old = p
        return Lens(old, exit_tick)


class Center(NamedTuple):
    # The key names one immutable camera, skin, garment, patch, color and depth set.
    key: tuple  # device epoch, surface epoch, view, sequence
    px: int
    time: float
    exposure: float
    sun: float
    hit: Optional[tuple]  # enabled (target, generation, action) at one pointer
    lens: Optional[Lens] = None


def valid_attempt(key):
    return (type(key) is tuple and len(key) == 4 and type(key[2]) is str
            and all(type(n) is int and n >= 0 for n in (key[0], key[1], key[3])))


class Primary:
    """One game view. Selection closes feedback before choosing any history."""

    def __init__(self, accepted):
        if not valid_attempt(accepted.key):
            raise ValueError("invalid accepted attempt")
        self.last_attempt = accepted.key
        self.accepted = accepted
        self.pending = None
        self.gap = False
        self.consensus = accepted.hit

    def hit(self):
        if self.pending and self.pending.hit != self.consensus:
            return None
        return self.consensus

    def select_and_present(self, key, px, time, hit, path=(), *, measured_sun=0.):
        if self.pending:
            self.consensus = self.hit()  # a closed attempt may have been visible
            self.gap = True
            self.pending = None
        old = self.accepted
        if not valid_attempt(key) or key[2] != old.key[2]:
            raise ValueError("invalid attempt for this view")
        if key <= self.last_attempt:  # fixed view, ordered device/surface epochs
            raise ValueError("stale or duplicate attempt")
        new_owner = key[:3] != old.key[:3]
        if self.gap:
            flow, exposure, sun = None, 1., 0.  # spatial, authored multiplier, neutral
        elif new_owner:
            # No retained backing or exact rebuild in this fixture. D17 start
            # policy has no prior clock, zero EV offset and first-active flare.
            flow, exposure, sun = None, 1., measured_sun
        else:
            dt = time - old.time
            offset, _ = eye(log2(old.exposure), False, (-9., 1), dt)
            flow, exposure, sun = px - old.px, 2 ** offset, flare(old.sun, measured_sun, dt)
        lens = None
        if path:
            last = path[-1]
            if last.tick / 480 != time or not last.valid():
                raise ValueError("incorrect center sample")
            if (self.gap or new_owner or old.lens is None
                    or last.camera != old.lens.point.camera):
                lens = Lens(last)
            else:
                lens = old.lens.advance(path)
        self.pending = Center(key, px, time, exposure, sun, hit, lens)
        self.last_attempt = key  # even lost and expired attempts consume a sequence
        return flow

    def receipt(self, key, outcome):
        if (not self.pending or not valid_attempt(key) or key != self.pending.key
                or type(outcome) is not str or outcome not in ("shown", "lost")):
            return False
        if outcome == "shown":
            self.accepted = self.pending
            self.consensus = self.accepted.hit
            self.gap = False
        self.pending = None
        return True


class Presentation(unittest.TestCase):
    target = ("menu", 7, "open")
    a = Center((1, 1, "game", 1), 0, 0., 1., 1., target)
    b = (1, 1, "game", 2)
    c = (1, 1, "game", 3)

    def test_device_change_restarts_even_with_continuous_time(self):
        first, retry, following = [(2, 1, "game", i) for i in (2, 3, 4)]
        for px, ev, sun in ((-40, -.5, 0.), (80, .5, 1.)):
            with self.subTest(px=px, ev=ev, sun=sun):
                old = self.a._replace(px=px, exposure=2 ** ev, sun=sun)
                view = Primary(old)
                for key, time, outcome in ((first, .125, "lost"), (retry, .25, "shown")):
                    self.assertIsNone(view.select_and_present(key, 8, time, None, measured_sun=.625))
                    self.assertEqual(view.pending, Center(key, 8, time, 1., .625, None))
                    self.assertFalse(view.receipt((1, *key[1:]), "shown"))
                    self.assertIs(view.accepted, old)
                    self.assertTrue(view.receipt(key, outcome))
                self.assertEqual(view.accepted.key, retry)
                self.assertEqual(view.select_and_present(following, 10, .375, None), 2)
                self.assertEqual(view.pending.exposure, 2 ** .125)
                self.assertEqual(view.pending.sun, flare(.625, 0., .125))

    def test_exact_receipt_before_selection(self):
        for outcome, motion, dt in (("shown", 4, .125), ("lost", 8, .25)):
            with self.subTest(outcome=outcome):
                view = Primary(self.a)
                view.select_and_present(self.b, 4, .125, None)
                candidate = view.pending
                for foreign in ((0, 1, "game", 2), (1, 0, "game", 2),
                                (1, 1, "inset", 2), self.a.key,
                                (True, 1, "game", 2), (1, True, "game", 2),
                                (1, 1, "game", 2.0), (True, True, "game", 2.0)):
                    self.assertFalse(view.receipt(foreign, "shown"))
                for event in ("submitted", "Queue::present", "fence"):
                    self.assertFalse(view.receipt(self.b, event))
                self.assertIs(view.accepted, self.a)
                self.assertTrue(view.receipt(self.b, outcome))
                self.assertFalse(view.receipt(self.b, "shown"))
                old = candidate if outcome == "shown" else self.a
                self.assertIs(view.accepted, old)
                self.assertEqual(view.select_and_present(self.c, 8, .25, self.target), motion)
                self.assertEqual(view.pending.exposure, 2 ** .25)
                self.assertEqual(view.pending.sun, flare(old.sun, 0., dt))
                self.assertTrue(view.receipt(self.c, "shown"))
                self.assertEqual(view.accepted.key, self.c)

    def test_attempt_identity_survives_loss_and_epoch_changes(self):
        for outcome in ("shown", "lost"):
            with self.subTest(outcome=outcome):
                view = Primary(self.a)
                view.select_and_present(self.c, 4, .125, None)
                self.assertTrue(view.receipt(self.c, outcome))
                old = view.accepted
                for key in (self.c, self.b, (1, 1, "game", 4.0), (True, 1, "game", 4)):
                    with self.assertRaises(ValueError):
                        view.select_and_present(key, 8, .25, self.target)
                self.assertFalse(view.receipt(self.c, "shown"))
                self.assertIs(view.accepted, old)
                fresh = (1, 2, "game", 1)
                view.select_and_present(fresh, 8, .375, self.target)
                self.assertTrue(view.receipt(fresh, "shown"))
                with self.assertRaises(ValueError):
                    view.select_and_present(self.c, 10, .5, None)

    def test_retired_device_cannot_restart_a_surface(self):
        for outcome in ("shown", "lost"):
            view = Primary(self.a)
            for key in ((1, 2, "game", 1), (2, 1, "game", 1)):
                view.select_and_present(key, 4, .125, None)
                self.assertTrue(view.receipt(key, outcome))
                with self.assertRaises(ValueError):
                    view.select_and_present((1, 1, "game", 99), 8, .25, None)
            with self.assertRaises(ValueError):
                view.select_and_present((1, 3, "game", 1), 8, .25, None)

    def test_failed_selection_cannot_reopen_expired_attempt(self):
        view = Primary(self.a)
        view.select_and_present(self.b, 4, .125, None)
        with self.assertRaisesRegex(ValueError, "incorrect center sample"):
            view.select_and_present(self.c, 8, .25, self.target, [Knot(0, 0., 0., 0.)])
        self.assertIsNone(view.pending)
        self.assertFalse(view.receipt(self.b, "shown"))
        self.assertIs(view.accepted, self.a)
        self.assertTrue(view.gap)
        self.assertIsNone(view.hit())
        retry = (1, 1, "game", 4)
        self.assertIsNone(view.select_and_present(retry, 8, .375, self.target))
        self.assertTrue(view.receipt(retry, "shown"))
        self.assertEqual(view.accepted, Center(retry, 8, .375, 1., 0., self.target))

    def test_deadline_closes_attempt_but_keeps_possible_layouts(self):
        for hit in (self.target, None, ("other", 7, "open"), ("menu", 8, "open"),
                    ("menu", 7, "delete")):
            with self.subTest(hit=hit):
                view = Primary(self.a)
                view.select_and_present(self.b, 4, .125, hit)
                safe = self.target if hit == self.target else None
                self.assertEqual(view.hit(), safe)
                self.assertIsNone(view.select_and_present(self.c, 8, .25, self.target))
                self.assertEqual(view.pending, Center(self.c, 8, .25, 1., 0., self.target))
                self.assertFalse(view.receipt(self.b, "shown"))
                self.assertIs(view.accepted, self.a)
                self.assertEqual(view.hit(), safe)
                # Another known loss cannot repair the earlier unknown interval.
                self.assertTrue(view.receipt(self.c, "lost"))
                retry = (1, 2, "game", 2)  # sequence reused on the new surface
                self.assertIsNone(view.select_and_present(retry, 8, .375, self.target))
                self.assertFalse(view.receipt(self.b, "shown"))
                self.assertTrue(view.receipt(retry, "shown"))
                self.assertEqual(view.accepted, Center(retry, 8, .375, 1., 0., self.target))
                self.assertEqual(view.hit(), self.target)
                self.assertEqual(view.select_and_present((1, 2, "game", 3), 10, .5, None), 2)
                self.assertEqual((view.pending.exposure, view.pending.sun), (2 ** .125, 0.))


class WetLens(unittest.TestCase):
    def test_near_plane_dip_reentry_and_exact_expiry(self):
        dry = Knot(0, 0., .2, 0.)
        for y, exit_tick in ((.05, None), (-.05, 2)):
            path = [Knot(1, 0., y, 0.), dry._replace(tick=2)]
            self.assertEqual([p.gate() for p in [dry, *path]], [0, 1, 0])
            self.assertEqual(Lens(dry).advance(path).exit_tick, exit_tick)
        entered = Lens(dry, 0).advance([Knot(1, 0., -.05, 0.)])
        self.assertFalse(entered.live(1))
        emerged = entered.advance([Knot(2, 0., 0., 0.), dry._replace(tick=3)])
        self.assertEqual(emerged.exit_tick, 2)
        self.assertTrue(emerged.live(2 + 75*16 - 1))
        self.assertFalse(emerged.live(2 + 75*16))

    def test_swell_receipt_cut_and_isolation(self):
        # 5 m at 150 m/s through a 3 m crest-to-trough swell. Both endpoints dry.
        path = [Knot(i, i*5/16, .25, -1.5*cos(tau*i/16)) for i in range(17)]
        start = Presentation.a._replace(lens=Lens(path[0]))
        self.assertEqual([path[i].gate() for i in (0, 8, 16)], [0, 2, 0])
        view = Primary(start)
        view.select_and_present(Presentation.b, 0, 1/30, None, path[1:])
        self.assertEqual(view.pending.lens.exit_tick, 12)
        self.assertTrue(view.receipt(Presentation.b, "lost"))
        self.assertIs(view.accepted, start)
        retry = [*path[1:], path[-1]._replace(tick=17)]
        view.select_and_present(Presentation.c, 0, 17/480, None, retry)
        self.assertFalse(view.receipt((1, 1, "inset", 3), "shown"))
        self.assertTrue(view.receipt(Presentation.c, "shown"))
        self.assertFalse(view.receipt(Presentation.c, "shown"))
        self.assertEqual(view.accepted.lens.exit_tick, 12)

        # Unknown feedback closes the pending generation. Never bridge the
        # gap from the original dry sample or promote a late wet receipt.
        gap = Primary(start)
        gap.select_and_present(Presentation.b, 0, 1/30, None, path[1:])
        gap.select_and_present(Presentation.c, 0, 17/480, None, retry)
        self.assertFalse(gap.receipt(Presentation.b, "shown"))
        self.assertTrue(gap.receipt(Presentation.c, "shown"))
        self.assertIsNone(gap.accepted.lens.exit_tick)

        for device, surface, camera in ((2, 1, 1), (1, 2, 1), (1, 1, 2)):
            cut = Primary(start)
            cut.select_and_present((device, surface, "game", 2), 0, 1/30, None,
                                   [p._replace(camera=camera) for p in path[1:]])
            self.assertIsNone(cut.pending.lens.exit_tick)
            # A discontinuity also clears a tail that was already accepted.
            cut = Primary(view.accepted)
            cut.select_and_present((device, surface, "game", 4), 0, 18/480, None,
                                   [retry[-1]._replace(tick=18, camera=camera)])
            self.assertIsNone(cut.pending.lens.exit_tick)
        inset = Primary(start._replace(key=(1, 1, "inset", 1)))
        key = (1, 1, "inset", 2)
        inset.select_and_present(key, 0, 1/30, None, [p._replace(height=-1.) for p in path[1:]])
        self.assertTrue(inset.receipt(key, "shown"))
        self.assertFalse(inset.accepted.lens.live(16))
        self.assertTrue(view.accepted.lens.live(17))

    def test_sampled_limits_and_revision(self):
        start = Lens(Knot(0, 0., .25, 0.))
        path = [start.point._replace(tick=i) for i in range(1, 66)]
        self.assertIsNone(start.advance(path[:64]).exit_tick)
        for invalid in (path, path[1:3], [path[0]._replace(x=.313)], [path[0]._replace(height=float("nan"))],
                        [path[0]._replace(source=("sea", 2)), path[1]]):
            with self.assertRaises(ValueError):
                start.advance(invalid)
        # A short crest between samples is invisible to this bounded trial.
        def height(t):
            return 1 - (2*t - 1)**2

        self.assertGreater(height(.5), start.point.y)
        self.assertIsNone(start.advance([path[0]._replace(height=height(1))]).exit_tick)


class PostRaster(unittest.TestCase):
    def test_grid_and_fixed_tree(self):
        # Traverse sample cells in image order for an independent lane assignment.
        ref = [(0.0, 0)] * 128
        grid = []
        for y in range(64):
            for x in range(64):
                tx = (2 * x + 1) * 1280 // 128
                ty = (2 * y + 1) * 590 // 128
                value = float("nan") if (x + y) % 7 == 0 else (tx * ty % 509) / 53
                lane = (y % 8) * 16 + x % 16
                ref[lane] = merge(ref[lane], sample(value))
                grid.append(value)
        self.assertEqual(partials(grid), ref)
        for stride in (64, 32, 16, 8, 4, 2, 1):
            for i in range(stride):
                ref[i] = merge(ref[i], ref[i + stride])
        self.assertEqual(raster(grid), ref[0])
        self.assertEqual(raster([0.] * 4096), (-65536., 4096))

    def test_cut_owed_and_clocks(self):
        missing = raster([float("inf")] * 4096)
        held = eye(.25, False, missing, .125, settle=True)
        self.assertEqual(held, (.25, True))
        self.assertEqual(eye(*held, (0., 1), 0.), (-.75, False))
        self.assertEqual(eye(0, False, (-9., 1), 7), (.25, False))
        self.assertEqual(eye(.25, False, (0., 1), 1), (-.5, False))
        self.assertEqual(eye(float("nan"), False, (-3., 1), .2), (0., False))
        self.assertEqual(eye(.25, False, (0., 1), -1.), (.25, False))
        self.assertAlmostEqual(flare(1., 0., .15), .05)
        self.assertEqual(flare(1., 0., 0.), 1.)
        self.assertEqual(flare(1., 0., 0., live=False), 0.)
        self.assertEqual(flare(0., .8, 0., restart=True), .8)

    def test_invalid_presentation_delta(self):
        for dt in (None, -1., float("nan"), float("-inf"), float("inf"), 2.**128):
            with self.subTest(dt=dt):
                self.assertEqual(eye(.25, False, (0., 1), dt), (.25, False))
                self.assertEqual(flare(1., 0., dt), 1.)
        self.assertEqual(post_delta(2.**127), .25)
        self.assertEqual(post_delta(.1), f32(.1))

    def test_split_display_order(self):
        # Both graph descriptions must expose the same edges as D17. Meter
        # copies affect bloom and grade, never the upstream scene resolve.
        root = Path(__file__).resolve().parents[1] / "subsystems"
        for owner in ("d12", "d39"):
            (path,) = root.glob(f"*/m7-{owner}-*")
            with self.subTest(path=path):
                doc = path.read_text(encoding="utf-8").replace("`", "")
                (chain,) = [line.strip().rstrip(".") for line in doc.splitlines()
                            if line.strip().startswith("Clean resolve →")]
                self.assertEqual(chain.split(" → "), [
                    "Clean resolve", "sharp foreground", "16×8 grid", "4×1 finish",
                    "64 B transfer", "three 4 B writes", "M0..M3 bloom", "grade", "UI"])
                self.assertIn("offsets 48 / 32 / 36", doc)
                self.assertIn("both display bloom and every active meter", doc)

    def test_same_frame_copies(self):
        (path,) = (Path(__file__).resolve().parents[1] / "subsystems").glob("*/m7-d17-*")
        doc = path.read_text(encoding="utf-8").replace(",", "")
        state = struct.pack("<3f5I4f4f", .5, -5, .75, 4, 7, 0, 0, 0,
                            .875, .125, 1., 0., 2., 0., 0., 0.)
        self.assertEqual(len(state), 64)
        self.assertIn("offsets `48 32 36`", doc)
        self.assertEqual([struct.unpack_from("<f", state, i)[0] for i in (48, 32, 36)],
                         [2., .875, .125])
        for grid, constants in ((16 * 8 * 16, 256), (0, 128)):
            self.assertIn(f"{3 * len(state) + grid + constants} B", doc)


if __name__ == "__main__":
    unittest.main()
