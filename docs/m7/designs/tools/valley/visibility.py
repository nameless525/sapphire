"""Offline M7 public observations and a finite ford proxy experiment.

The two owners have different clocks. A P8 edit is never a Valley date.
Only the publisher sees an owner result. Views get a frozen local observation
or nothing. No campaign writes, player permissions or device measurements.
"""
from dataclasses import dataclass
import json
from operator import sub
from pathlib import Path
from typing import Optional, Union

from . import contracts, courier, customs, event, market, society
from .fixtures import Scenario, arcs, integer, trade

_Q = 1 << 16


@dataclass(frozen=True)
class Ford:
    generation: int
    bed_q16: int
    level_q16: int
    deck_q16: int


@dataclass(frozen=True)
class Quay:
    day: int
    lamp: bool
    sailing: str


@dataclass(frozen=True)
class Ridge:
    day: int
    phase: str
    opened_on: int
    packing: tuple
    extra_capacity: int


def ford_history(raw=None):
    """Read the pinned P8 probe. An optional live --ford-history must match exactly."""
    path = Path(__file__).resolve().parents[1] / "procgen_v2" / "ford-history.json"
    try:
        with path.open("rb") as source:
            data = source.read(1025)
        if (len(data) > 1024 or raw is not None and
                (type(raw) is not bytes or len(raw) > 1024 or raw.rstrip(b"\r\n") != data.rstrip(b"\r\n"))):
            return ()
        document = json.loads(data)
        # Pin the whole tiny fixture, including edge direction and revision
        # order. Canonical bytes distinguish JSON booleans, floats and ints.
        expected = {"schema_version": 1, "edge": 1, "from": 2, "to": 0, "cost": 1,
                    "max_depth_q16": _Q // 2, "deck_q16": 3 * _Q, "history": [], "probes": []}
        for g, level in enumerate((9 * _Q // 4, 4 * _Q, 9 * _Q // 4), 1):
            expected["history"].append([g, 1, int(level - 2 * _Q <= _Q // 2)])
            expected["probes"].append(dict(generation=g, bed_q16=2 * _Q, level_q16=level,
                                           catchment=836, d8=6, sill_q16=level, bridge_clear=level < 3 * _Q))
        if json.dumps(expected, separators=(",", ":")).encode("ascii") != data.rstrip(b"\r\n"):
            return ()
        return tuple(Ford(p["generation"], p["bed_q16"], p["level_q16"], document["deck_q16"])
                     for p in document["probes"])
    except (OSError, ValueError, RecursionError):
        return ()


def _matches(actual, expected):
    """Exact typed comparison against the small known owner receipt shape."""
    if type(actual) is not type(expected):
        return False
    if isinstance(expected, tuple):  # includes the producer's named tuples
        return len(actual) == len(expected) and all(_matches(x, y) for x, y in zip(actual, expected))
    return actual == expected


def _notice(result, site):
    """Project only the local board. Trust the typed Scenario as the Studio input.

    Replay its bounded prefix before publication. Compare only permitted facts
    and lifetime keys, never a diagnostic timeline, private history or digest.
    """
    if (type(site) is not str or site not in ("quay", "ridge") or type(result) is not event.Result
            or type(result.state) is not event.State or type(result.scenario) is not Scenario):
        return None
    state, inputs = result.state, result.scenario
    if (type(state.day) is not int or not 1 <= state.day <= 10
            or site == "quay" and state.day != 3
            or type(state.agreement) is not contracts.Agreement
            or type(state.agreement.grain) is not arcs.Grain
            or type(state.agreement.grain.day) is not int or state.agreement.grain.day != state.day
            or type(state.society) is not society.Society):
        return None
    for owner in (state.agreement, state.society):
        if (type(owner.run) is not int or type(owner.branch) is not int
                or (owner.run, owner.branch) != (inputs.run, inputs.branch)):
            return None
    guild = state.society
    if type(guild.day) is not int or guild.day != state.day:
        return None
    confirmed = event.start(inputs).advance(state.day)
    if site == "quay":
        oil, boat = state.market, state.ferry
        if (type(oil) is not market.Market or type(oil.ledger) is not trade.Ledger
                or type(oil.ledger.window) is not tuple or type(boat) is not courier.Ferry
                or type(boat.seats) is not int or type(oil.topology) is not int
                or oil.topology != confirmed.state.market.topology
                or boat.seats != confirmed.state.ferry.seats
                or not _matches(oil.ledger.generation, confirmed.state.market.ledger.generation)
                or not _matches(oil.ledger.window, confirmed.state.market.ledger.window)):
            return None
        sailing = confirmed.view(25, support=False, disclose=False)["sailing"]
        return Quay(state.day, confirmed.state.market.lit, sailing)
    canonical = confirmed.state.society
    if (type(guild.opened_on) is not int or type(guild.extra_capacity) is not int
            or type(guild.packing) is not tuple or len(guild.packing) > 2
            or any(type(index) is not int for index in guild.packing)
            or type(guild.revision) is not int or guild.revision != canonical.revision
            or (guild.phase, guild.opened_on, guild.packing, guild.extra_capacity) !=
               (canonical.phase, canonical.opened_on, canonical.packing, canonical.extra_capacity)):
        return None
    return Ridge(state.day, canonical.phase, canonical.opened_on,
                 tuple(customs.PATTERNS[i] for i in canonical.packing), canonical.extra_capacity)


def local_board(result, site):
    """Detached Studio read *at* the named board. Caller supplies local audience.

    The Quay observation is for day 3 only. A Ridge posting describes
    tomorrow's offer, never an actual shipment. Never use as a remote feed.
    """
    board = _notice(result, site)
    if type(board) is Quay:
        return dict(day=board.day, lamp=board.lamp, sailing=board.sailing)
    if type(board) is Ridge:
        return dict(day=board.day, phase=board.phase, opened_on=board.opened_on,
                    packing=list(board.packing), extra_capacity=board.extra_capacity)
    return None


@dataclass(frozen=True)
class Stamp:
    """Trusted public release order within one view, including restore/seek.

    release always advances on a new cut, even for a return to identical
    geometry. It must not advance because of a private-only event. day is
    zero for the separate P8 fixture, whose revision is its edit generation.
    """
    site: str
    run: int
    branch: int
    day: int
    revision: int
    incarnation: int
    content: int
    release: int

    def __post_init__(self):
        if type(self.site) is not str or self.site not in ("ford", "quay", "ridge"):
            raise ValueError("local site")
        integer("run", self.run, 1, 2**64 - 1)
        integer("branch", self.branch, 1, 2**32 - 1)
        integer("date", self.day, 0, 10)
        if self.site == "ford":
            if (self.run, self.branch, self.day) != (1, 1, 0):
                raise ValueError("P8 fixture")
        elif self.day == 0 or self.site == "quay" and self.day != 3:
            raise ValueError("unpublished date")
        for generation in (self.revision, self.incarnation, self.content, self.release):
            integer("generation", generation, 1, 2**64 - 1)


@dataclass(frozen=True)
class Ready:
    """A resident, qualified proxy for this exact release. Near may be late."""
    stamp: Stamp
    device: int
    near: bool = False


@dataclass(frozen=True)
class Plan:
    observation: Optional[Union[Ford, Quay, Ridge]]
    layer: str
    reset: bool


def _published(stamp, source):
    if stamp.site == "ford":
        cuts = ford_history()
        if type(source) is Ford and stamp.revision <= len(cuts):
            if all(type(n) is int for n in (source.generation, source.bed_q16,
                                            source.level_q16, source.deck_q16)):
                cut = cuts[stamp.revision - 1]
                if source == cut:
                    return cut
        return None
    board = _notice(source, stamp.site)
    if board is None:
        return None
    revision = source.state.society.revision if stamp.site == "ridge" else source.state.market.topology
    if (source.scenario.run, source.scenario.branch, board.day, revision) == (
            stamp.run, stamp.branch, stamp.day, stamp.revision):
        return board
    return None


class LocalView:
    """One audience at one board. Never reuse a view between audiences.

    The presenter supplies trusted live stamps, site access and device epochs.
    Publish at the owner boundary. Afterwards only frozen allowlisted fields
    can affect draw selection. Invalid or unresolved cuts have no fallback
    to earlier observations. A reset denotes the whole affected view.
    """

    def __init__(self, site):
        if type(site) is not str or site not in ("ford", "quay", "ridge"):
            raise ValueError("local site")
        self._site = site
        self._latest = None
        self._observation = self._previous = None
        self._available = False
        self._device = 0

    def publish(self, stamp, source):
        self._available = False
        old = self._latest
        if type(stamp) is not Stamp or stamp.site != self._site:
            return
        if old is None or stamp.release > old.release:
            self._latest, self._observation = stamp, None
        elif old != stamp:
            return
        observation = _published(stamp, source)
        if observation is None or self._observation not in (None, observation):
            return
        self._observation, self._available = observation, True

    def draw(self, live, ready, *, local, device, near, camera=None):
        """One-sided cutover. Only the ford tests specific optical conditions.

        A Ready for the ford represents the resident default cook indexed by
        APPROACHES. No replay, solver or camera extrapolation occurs here.
        """
        if (type(live) is Stamp and live.site == self._site
                and (self._latest is None or live.release > self._latest.release)):
            self._latest, self._observation, self._available = live, None, False
        valid_device = type(device) is int and max(1, self._device) <= device < 2**64
        if valid_device:
            self._device = device
        valid_camera = (type(camera) is Approach and camera in APPROACHES
                        if self._site == "ford" else camera is None)
        if (valid_device and valid_camera and local is True and type(near) is bool and self._available
                and type(live) is Stamp and live == self._latest and type(ready) is Ready
                and type(ready.stamp) is Stamp and ready.stamp == live
                and type(ready.device) is int and ready.device == device and type(ready.near) is bool):
            layer = "near" if near and ready.near else "proxy"
            current = (live, device, layer, camera)
            plan = Plan(self._observation, layer, self._previous != current)
        else:
            current = None
            plan = Plan(None, "neutral", self._previous is not None)
        self._previous = current
        return plan


# A cropped pinhole view of a vertical cut through the ford. Units are Q16 m.
# Each front-facing rectangle is two triangles. The water is an opaque cut face,
# not a river surface shader. The deck and marker are hypothetical authored props.
WIDTH, HEIGHT = 88, 44
_W, _H = WIDTH + 2, HEIGHT + 2  # one real guard sample on each side
_ALL = 63


@dataclass(frozen=True)
class Approach:
    distance_m: int
    eye_q16: int
    focal_px: int
    weather: str

    def __post_init__(self):
        integer("distance", self.distance_m, 1, 2000)
        integer("eye", self.eye_q16, -3 * _Q, 3 * _Q)
        integer("focal", self.focal_px, 1, 4096)
        if type(self.weather) is not str or self.weather not in ("clear", "mist", "rain"):
            raise ValueError("weather")


APPROACHES = tuple(Approach(distance, eye * _Q // 4, 1152, weather)
                   for distance, eye in ((96, -1), (120, -1), (120, 1), (144, 1))
                   for weather in ("clear", "mist", "rain"))


@dataclass(frozen=True)
class _Face:
    left: int
    bottom: int
    right: int
    top: int
    depth: int
    light: int
    kind: str = "plain"
    bit: int = 0


def _faces(ford):
    q, bed, deck = _Q, ford.bed_q16, ford.deck_q16
    underside = deck - q // 8
    return (
        _Face(-8*q, -3*q, 8*q, bed, -2*q, 53),
        _Face(-5*q, bed, 5*q, underside, 4*q, 65),
        _Face(-3*q, bed, -19*q//8, deck, q//8, 98),
        _Face(19*q//8, bed, 3*q, deck, q//8, 98),
        _Face(-13*q//4, underside, 13*q//4, deck, 0, 87),
        _Face(-9*q//4, bed, -3*q//2, deck+3*q//2, -q, 95),
        _Face(-9*q//4, deck+19*q//16, -3*q//2, deck+21*q//16, -9*q//8, 221),
        _Face(-8*q, bed, 8*q, ford.level_q16, -2*q, 24, "water"),
        # Six optional details, each genuinely present in the full source.
        # A wide gauge plate projects over the first stone behind the opening.
        _Face(-107*q//64, bed+q//4, -11*q//64, underside, -5*q//4, 225, "gauge", 1),
        _Face(-73*q//64, bed+q//4, -23*q//64, underside, 3*q, 221, "opening", 2),
        # Two courses of facing stone visible farther along the open gap.
        _Face(23*q//64, bed+q//4, 119*q//64, bed+9*q//16, 3*q, 206, "opening", 4),
        _Face(23*q//64, bed+9*q//16, 119*q//64, underside, 3*q, 218, "opening", 8),
        # The two older, fainter divisions on the staff itself.
        _Face(-143*q//64, bed+q//4, -97*q//64, bed+9*q//16, -9*q//8, 156, "gauge", 16),
        _Face(-143*q//64, bed+9*q//16, -97*q//64, underside, -9*q//8, 161, "gauge", 32),
    )


def _edge(offset, focal, z, extent):
    # Half-open interval, sample at i+1/2. Do not round to a pixel first.
    return extent // 2 + (2 * focal * offset + z - 1) // (2 * z)


def _project(faces, camera, proxy):
    """Depth order is exact. Check each retained face's entire snapped contour.

    The maximum displacement of affine rectangles at fixed positive depth
    occurs at a corner. A single squared integer comparison bounds all four.
    """
    rows = []
    for index, face in enumerate(faces, 1):
        z = camera.distance_m * _Q + face.depth
        if z <= 0:
            raise ValueError("near plane")
        x0, x1, y0, y1 = face.left, face.right, face.bottom, face.top
        if proxy:
            # Snap on the combined common lattice, ties to even.
            step = _Q // 32
            x0, x1, y0, y1 = (round(n / step) * step for n in (x0, x1, y0, y1))
            dx = max(abs(x0 - face.left), abs(x1 - face.right))
            dy = max(abs(y0 - face.bottom), abs(y1 - face.top))
            if (x0 >= x1 or y0 >= y1
                    or 4 * camera.focal_px**2 * (dx*dx + dy*dy) >= z*z):
                raise ValueError("contour")
        left, right = (_edge(x - camera.eye_q16, camera.focal_px, z, _W) for x in (x0, x1))
        top, bottom = (_edge(3 * _Q - y, camera.focal_px, z, _H) for y in (y1, y0))
        rows.append((z, index, max(0, left), max(0, top), min(_W, right), min(_H, bottom)))
    return sorted(rows, reverse=True)


def _weather(image, weather):
    if weather == "clear":
        return image
    if weather == "mist":
        return image.translate(bytes((3 * value + 130) // 4 for value in range(256)))
    # Integer [1,2,1]^2 wet lens + half 128 veil. Process all samples in
    # 16-bit lanes. Even the largest numerator is only 6144. Border lanes
    # are discarded. Interior lanes see actual physical guard samples.
    lanes = bytearray(len(image) * 2)
    lanes[::2] = image
    pixels = int.from_bytes(lanes, "little")
    along = (pixels >> 16) + 2 * pixels + (pixels << 16)
    blur = (along >> (16 * _W)) + 2 * along + (along << (16 * _W))
    bias = int.from_bytes(b"\x10\x08" * len(image), "little")
    return ((blur + bias) >> 5).to_bytes(len(lanes) + 2 * (_W + 1), "little")[:len(lanes):2]


@dataclass(frozen=True)
class _Image:
    ids: bytes
    light: bytes
    families: tuple


def _image(faces, projected, mask, camera):
    """Paint complete overlapping sets in depth order, including the water."""
    ids = bytearray(_W * _H)
    for _, index, left, top, right, bottom in projected:
        bit = faces[index - 1].bit
        if bit and not bit & mask or left >= right or top >= bottom:
            continue
        span = bytes([index]) * (right - left)
        for offset in range(top * _W + left, bottom * _W + left, _W):
            ids[offset:offset + len(span)] = span
    key = bytes(ids)

    def crop(plane):
        return b"".join(plane[row + 1:row + 1 + WIDTH] for row in range(_W, _W * (_H - 1), _W))

    lut = bytes([178] + [f.light for f in faces]).ljust(256, b"\0")
    light = crop(_weather(key.translate(lut), camera.weather))
    ids = crop(key)
    families = []
    for kind in ("gauge", "opening", "water"):
        table = bytes([0] + [f.kind == kind for f in faces]).ljust(256, b"\0")
        families.append(int.from_bytes(ids.translate(table), "little"))
    return _Image(ids, light, tuple(families))


_BRIGHT = bytes(i >= 150 for i in range(256))
_DARK = bytes(i <= 90 for i in range(256))
_SURROUND = bytes(i <= 110 for i in range(256))
# Two zero columns prevent wraparound between rows during 3x3 erosion.
_INSIDE = int.from_bytes((b"\0" + b"\1" * (WIDTH - 2) + b"\0") * HEIGHT, "little")


def _bits(values, table):
    return int.from_bytes(values.translate(table), "little")


def _witnesses(low, high, camera):
    """Two independent shape families that submerge in the matching projection.

    Require a 2x2 core after 3x3 erosion of true source support, thresholded
    *after* filtering. Also compare each core column to actual nearby water
    below it. All thresholds are fixture controls, not perceptual findings.
    """
    y = _edge(7 * _Q // 8, camera.focal_px, (camera.distance_m - 2) * _Q, HEIGHT)
    if not 0 <= y < HEIGHT:
        return 0
    local = low.light[y * WIDTH:(y + 1) * WIDTH]
    wet = (low.families[2] >> (8 * WIDTH * y)) & ((1 << (8 * WIDTH)) - 1)
    below = (_bits(local, _SURROUND) & wet).to_bytes(WIDTH, "little")
    contrast = (_bits(low.light, _BRIGHT) & _bits(high.light, _DARK)
                & int.from_bytes(below * HEIGHT, "little"))
    passed = 0
    for i, foreground in enumerate(low.families[:2]):
        hit = foreground & high.families[2]
        hit &= (hit << 8) & (hit >> 8) & _INSIDE
        hit &= (hit << (8 * WIDTH)) & (hit >> (8 * WIDTH)) & contrast
        pair = hit & (hit >> 8)
        if pair & (pair >> (8 * WIDTH)):
            passed |= 1 << i
    return passed


@dataclass(frozen=True)
class Candidate:
    mask: int
    triangles: int
    vertices: int
    peak_vertices: int
    misses: tuple
    error: int


@dataclass(frozen=True)
class Cook:
    chosen: Optional[Candidate]
    individual: Optional[Candidate]
    failures: tuple
    joint_tests: int
    filtered_images: int


def _cost(mask):
    triangles = 16 + 2 * bin(mask).count("1")
    vertices = next(n for n in (24, 72, 144) if triangles * 3 <= n)
    # Both departing and arriving releases can have their near and proxy
    # payloads resident. Charge no alias credit even between equal states.
    return triangles, vertices, 2 * (vertices + 144)


def _exposure(faces, projected):
    """Nearest first. Keep exact coverage above all nearer mandatory faces.

    Include every guard pixel. Substituting another mask with the *same*
    visible bits is exact for these opaque, flat, fixed-depth rectangles.
    Removing a face that wins no sample cannot change any winner. Every
    optional bit has one face. Different costs still belong to each mask.
    """
    fixed, details = 0, []
    for _, index, left, top, right, bottom in reversed(projected):
        if left >= right or top >= bottom:
            continue
        columns = ((1 << (right - left)) - 1) << left
        rows = ((1 << ((bottom - top) * _W)) - 1) // ((1 << _W) - 1)
        coverage = (columns * rows) << (top * _W)
        bit = faces[index - 1].bit
        if not bit:
            fixed |= coverage
        elif coverage & ~fixed:
            details.append((bit, coverage & ~fixed))
    return details


def _visible(details, mask):
    bits = covered = 0
    for bit, area in details:
        if mask & bit and area & ~covered:
            bits |= bit
            covered |= area
    return bits


def _loss(actual, reference):
    total = 0
    if actual != reference:
        for y in range(0, WIDTH * HEIGHT, WIDTH):
            left, right = actual[y:y + WIDTH], reference[y:y + WIDTH]
            if left != right:
                total += sum(map(abs, map(sub, left, right)))
    return total


class _Pair:
    def __init__(self, faces, camera, direct=False):
        self.camera = camera
        self.faces = faces
        self.near = tuple(_project(source, camera, False) for source in faces)
        self.proxy = tuple(_project(source, camera, True) for source in faces)
        self.details = None if direct else tuple(_exposure(f, p) for f, p in zip(faces, self.proxy))
        self.fixed = ((None, None) if direct else
                      tuple(None if d else _image(f, p, 0, camera)
                            for f, p, d in zip(faces, self.proxy, self.details)))
        self.filtered = sum(image is not None for image in self.fixed)
        self.reference = self.render(_ALL, full=True)
        self.results = {}

    def render(self, mask, full=False):
        if full:
            self.filtered += 2
            return tuple(_image(f, p, mask, self.camera) for f, p in zip(self.faces, self.near))
        self.filtered += self.fixed.count(None)
        return tuple(fixed or _image(f, p, mask, self.camera)
                     for f, p, fixed in zip(self.faces, self.proxy, self.fixed))

    def evaluate(self, mask):
        if self.details is None:
            images = self.render(mask)
            error = sum(sum(map(abs, map(sub, image.light, ref.light)))
                        for image, ref in zip(images, self.reference))
            return _witnesses(*images, self.camera), error
        key = tuple(_visible(details, mask) for details in self.details)
        if key not in self.results:
            images = self.render(mask)
            error = sum(_loss(image.light, ref.light) for image, ref in zip(images, self.reference))
            self.results[key] = (_witnesses(*images, self.camera), error)
        return self.results[key]


def _misses(flags, size):
    return tuple((row, name) for row in range(size) for i, name in enumerate(("gauge", "opening"))
                 if not flags & (1 << (2 * row + i)))


def _solve(cuts, cameras, triangles, resident, direct=False):
    """Exact over six optional quads. Never prune on individual visibility."""
    if not cuts:
        return Cook(None, None, ((-1, "P8 publication"),), 0, 0)
    eligible = []
    for mask in range(_ALL + 1):
        count, _, peak = _cost(mask)
        if count <= triangles and peak <= resident:
            # Worst normalized load, multiplied by both caps for exact ties.
            eligible.append((max(count * resident, peak * triangles), mask))
    if not eligible:
        return Cook(None, None, ((-1, "budget"),), 0, 0)
    # Cuts 1 and 3 have identical physical inputs but distinct generations.
    # Stream one camera at a time. Keep only two witness bits per pair and
    # the accumulated display error per funded mask across up to 64 cameras.
    faces = tuple(_faces(cut) for cut in cuts[:2])
    flags, errors = [0] * (_ALL + 1), [0] * (_ALL + 1)
    tests, filtered, failed = 0, 0, []
    for index, camera in enumerate(cameras):
        try:
            pair = _Pair(faces, camera, direct)
        except ValueError as exc:
            failed.append((index, str(exc)))
            continue
        if _witnesses(*pair.reference, camera) != 3:
            failed.append((index, "full detail"))
        if not failed:
            for _, mask in eligible:
                bits, loss = pair.evaluate(mask)
                flags[mask] |= bits << (2 * index)
                errors[mask] += loss
                tests += 1
        filtered += pair.filtered
    if failed:
        return Cook(None, None, tuple(failed), tests, filtered)

    # The deliberately unsound control combines individually visible
    # features. Score it with the real joint renderer before reporting.
    chosen = individual = best = closest = None
    for load, mask in sorted(eligible):
        trial = Candidate(mask, *_cost(mask), _misses(flags[mask], len(cameras)), errors[mask])
        if individual is None:
            assumed = 0
            for bit in (1, 2, 4, 8, 16, 32):
                if mask & bit:
                    assumed |= flags[bit]
            if not _misses(assumed, len(cameras)):
                individual = trial
        score = load, trial.error, mask
        if not trial.misses and (best is None or score < best):
            best, chosen = score, trial
        if closest is None or len(trial.misses) < len(closest.misses):
            closest = trial
    return Cook(chosen, individual, () if chosen else closest.misses, tests, filtered)


def cook(*, cameras=APPROACHES, triangles=24, resident=576, raw=None, direct=False):
    """Test one finite camera family and all old/new state and LOD payloads.

    A refusal identifies the unqualified reference rows, lack of budget,
    or missing witnesses of the closest funded mask. No fallback is chosen.
    direct=True renders both states afresh and sums every pixel for every
    funded mask. The separate test oracle also replaces the rasterizer.
    """
    if (type(cameras) is not tuple or not 1 <= len(cameras) <= 64
            or any(type(c) is not Approach for c in cameras)):
        raise ValueError("camera family")
    integer("proxy triangles", triangles, 0, 48)
    integer("resident vertices", resident, 0, 576)
    if type(direct) is not bool:
        raise ValueError("direct")
    return _solve(ford_history(raw), cameras, triangles, resident, direct)


def ford_lab(raw=None):
    """Detached Studio images. images[variant][0=low,1=high][y] is 8-bit hex.

    The control is intentionally unqualified. Only the selected proxy is a
    finite cook result. A missing source or rejected cook publishes nothing.
    """
    cuts = ford_history(raw)
    report = _solve(cuts, APPROACHES, 24, 576)
    if report.chosen is None or report.individual is None:
        return None
    faces = tuple(_faces(cut) for cut in cuts[:2])
    views = []
    full = Candidate(_ALL, *_cost(_ALL), (), 0)
    variants = [dict(name=name, mask=candidate.mask, triangles=candidate.triangles,
                     vertices=candidate.vertices, qualified=not candidate.misses)
                for name, candidate in (("full", full), ("individual", report.individual),
                                        ("joint", report.chosen))]
    for camera in APPROACHES:
        pair = _Pair(faces, camera)
        images = []
        for variant in variants:
            frames = pair.render(variant["mask"], full=variant["name"] == "full")
            images.append([[image.light[row:row + WIDTH].hex()
                            for row in range(0, WIDTH * HEIGHT, WIDTH)] for image in frames])
        views.append(dict(distance_m=camera.distance_m, eye_q16=camera.eye_q16,
                          focal_px=camera.focal_px, weather=camera.weather, images=images))
    return dict(width=WIDTH, height=HEIGHT, levels_q16=[cut.level_q16 for cut in cuts],
                deck_q16=cuts[0].deck_q16, bed_q16=cuts[0].bed_q16, variants=variants, views=views)
