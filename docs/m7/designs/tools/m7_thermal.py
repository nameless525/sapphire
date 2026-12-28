"""Optional S98 phone receipt join. Python 3.9+, no external packages.

Use audit(registration, expected, capture, sensors) on one uninterrupted
hour, pair(native, adaptive) with two such argument tuples, or trio(native,
breeze, still) with all three trials of S98. Registration
and Expected are independent trusted inputs. Capture cannot declare either.
Verify outer manifests, signatures, clock fits and raw instrumentation per
Capacity §8 before projecting to this model. The result is arithmetic only.
A ValueError withholds comparison. Never remove a failed or incomplete run.
"""
from dataclasses import dataclass
from fractions import Fraction
from hashlib import sha256
from struct import Struct, pack
from typing import Optional, Tuple


NS = 10**9
HOUR = 3600*NS
CONTROLS = 216000
ZERO = bytes(32)
TRIALS = ((25, "native"), (38, "breeze"), (38, "still"))
# Capacity 8.2, integer mC. TARGET is the overall skin target and the modeled still-air
# point, 38 + 3.9 x (0.65 + 0.85). BREEZE is the modeled point with sun and moving air.
TARGET = 43850
# SD865 and A14 use the top of 0.45 to 0.75 W: 38 + 2.6 x (0.75 + 1.45).
BREEZE = {"SD865": 43720, "A14": 43720, "SD8G2": 43230, "A17P": 43230}
# Common clock of every registered panel. 60, 90, 120 and 144 Hz refresh on whole
# ticks, and so does each simulation control at 60 Hz. The rate of a frame is
# refresh_hz / stride. It need not be a whole number: 90 Hz / 4 = 22.5 fps.
LATTICE = 720
PANELS = (60, 90, 120, 144)
# Relative ns, SHA-256. Ordered index is implicit. Control digests bind
# exact input, authoritative profile and resulting state. Slot digests bind
# actual workload, effect counts, dimensions, attachments and quality path.
STAMP = Struct("<Q32s")
# Slot start, cumulative controls at slot end, displayed frame's originally
# assigned one-based slot, actual scanout ns, timestamp error bound ns and
# queue depth. A confirmed absence has zero sequence/time/error. Unknown
# feedback uses u64::MAX and cannot qualify. Repeated IDs are panel repeats.
DISPLAY = Struct("<QIQQQI")


@dataclass(frozen=True)
class Registration:
    # Hash the registered build, physical device, scene and tapes,
    # SimulationProfileRecord, dimensions, PX5 policy and display capability.
    profile: bytes
    chip: str
    refresh_hz: int            # panel mode, fixed for the whole hour
    native_stride: int         # whole refreshes per frame at the native rate
    strides: tuple             # every stride that PX5 may select here
    ambient: int
    environment: str           # "native", "breeze" (0.35 W sun) or "still"
    source: str                # "synthetic" or "device"
    clock: bytes               # calibrated per-run time origin and mapping
    run: bytes
    replay_run: bytes
    policy_run: bytes
    sensor_run: bytes


@dataclass(frozen=True)
class Change:
    at_ns: int
    refresh_hz: int            # panel mode in use, must stay the registered one
    stride: int                # whole refreshes per frame
    rung: int
    scale_bp: int
    reserve: bool
    features: bytes            # canonical pass, quality and pacing state


@dataclass(frozen=True)
class Expected:
    # Independently replay the frozen workload and the authorized arbiter
    # against THIS sensor tape. This output is not the observed transition log.
    registration: Registration
    replay_run: bytes
    policy_run: bytes
    sensor_run: bytes
    sensor_digest: bytes        # exact projection used by the policy replay
    changes: Tuple[Change, ...]
    controls: bytes
    workload: bytes


@dataclass(frozen=True)
class Capture:
    run: bytes
    clock: bytes
    profile: bytes
    changes: Tuple[Change, ...]
    controls: bytes
    workload: bytes
    displays: bytes
    # Unplanned RT allocations, recreations and late builds.
    violations: int
    dropped: int


@dataclass(frozen=True)
class Interval:
    start: int
    stop: int
    value: int
    uncertainty: int


@dataclass(frozen=True)
class Stream:
    sensor_run: bytes
    boundary: str
    calibration: bytes
    rows: Tuple[Interval, ...]


@dataclass(frozen=True)
class Sensors:
    run: bytes                 # corresponding capture
    sensor_run: bytes
    clock: bytes
    soc: Stream                # average mW
    battery: Stream            # average mW at external battery terminals
    hotspot: Stream            # max mC across each entire interval
    throttle: Stream           # direct 0/1 throttle status over each interval
    critical: bool


@dataclass(frozen=True)
class Energy:
    joules: Fraction
    error_j: Fraction
    watts: Fraction
    p50_w: Fraction
    p95_w: Fraction
    joules_per_display: Optional[Fraction]


@dataclass(frozen=True)
class Report:
    registration: Registration
    scheduled: int
    delivered: int
    missed: int
    repeats: int
    late: int
    peak_queue: int
    throttled_ns: int
    checkpoints_mc: tuple
    hard_limit: str
    overall_target: str
    model_target: str
    soc: Energy
    battery: Energy
    issues: tuple


def _id(value):
    return type(value) is bytes and len(value) == 32 and value != ZERO


def _ints(*values):
    return all(type(v) is int and 0 <= v < 2**64 for v in values)


def _strides(ml, refresh_hz):
    """(native choices, all choices) of one panel, in whole refreshes.

    ML shows refresh_hz // 30 and, only in its last heat step, the reserve
    stride. MH shows 60 or 40 fps and may step down to 30.
    """
    if ml:
        native = refresh_hz//30
        return (native,), (native, -(-refresh_hz//24))
    whole = tuple(refresh_hz//hz for hz in (60, 40, 30) if refresh_hz % hz == 0)
    return tuple(n for n in whole if refresh_hz//n > 30), whole


def _profile(r):
    if (type(r) is not Registration or type(r.chip) is not str
            or r.chip not in ("SD865", "A14", "SD8G2", "A17P")
            or type(r.source) is not str or r.source not in ("device", "synthetic")
            or type(r.strides) is not tuple or not _ints(r.ambient, r.refresh_hz, r.native_stride, *r.strides)
            or type(r.environment) is not str or (r.ambient, r.environment) not in TRIALS
            or r.refresh_hz not in PANELS or r.native_stride not in r.strides
            or len(set(r.strides)) != len(r.strides)
            or not all(map(_id, (r.profile, r.clock, r.run, r.replay_run, r.policy_run, r.sensor_run)))
            or len({r.run, r.replay_run, r.policy_run, r.sensor_run}) != 4):
        raise ValueError("unregistered profile or aliased provenance")
    native, allowed = _strides(r.chip in ("SD865", "A14"), r.refresh_hz)
    if r.native_stride not in native or not set(r.strides) <= set(allowed):
        raise ValueError("wrong tier cadence")


def _owed(r, c):
    """A rate below 30 exists only in the ML 70% reserve at the last rung.

    That is 20 fps on 60 Hz, 22.5 on 90 Hz and 24 on 120 and 144 Hz panels.
    """
    return c.refresh_hz >= 30*c.stride or r.chip in ("SD865", "A14") and c.reserve and c.rung == 3


def _schedule(r, changes):
    # Aligned, whole display periods only. Keep phase on the common LATTICE
    # through rate changes, rounding each timestamp once. This
    # restricted projection refuses arbitrary partial-period transitions.
    if type(changes) is not tuple or not changes:
        raise ValueError("missing initial configuration")
    segments = []
    for c in changes:
        if (type(c) is not Change or not _ints(c.at_ns, c.refresh_hz, c.stride, c.rung, c.scale_bp)
                or type(c.reserve) is not bool or not _id(c.features)
                or c.refresh_hz != r.refresh_hz or c.stride not in r.strides
                or c.stride < r.native_stride or c.rung > 3
                or not _owed(r, c)
                or not (7000 if c.reserve else 8500) <= c.scale_bp <= 10000
                or c.reserve and c.rung < 2 or c.at_ns >= HOUR
                or r.ambient == 25 and (len(changes) != 1 or c.rung or c.scale_bp != 10000
                                        or c.stride != r.native_stride)):
            raise ValueError("invalid policy change")
        tick = (c.at_ns*LATTICE + NS-1)//NS
        if tick*NS//LATTICE != c.at_ns:
            raise ValueError("unaligned transition")
        segments.append((tick, LATTICE//c.refresh_hz*c.stride))
    if segments[0][0] != 0:
        raise ValueError("uncovered start")
    result = []
    for (first, stride), (stop, _) in zip(segments, segments[1:]+[(3600*LATTICE, 0)]):
        if first >= stop or (stop-first) % stride:
            raise ValueError("overlap or partial presentation period")
        result.append((first, stop, stride))
    return result


def _channel(r, stream, name):
    if (type(stream) is not Stream or not _id(stream.sensor_run) or stream.sensor_run != r.sensor_run
            or type(stream.boundary) is not str or stream.boundary != name
            or not _id(stream.calibration) or type(stream.rows) is not tuple):
        raise ValueError("wrong sensor run, boundary or calibration")
    cursor = 0
    for row in stream.rows:
        if (type(row) is not Interval or not _ints(row.start, row.stop, row.value, row.uncertainty)
                or row.start != cursor or not row.start < row.stop <= HOUR):
            raise ValueError("malformed, missing or overlapping sensor interval")
        cursor = row.stop
    if cursor != HOUR:
        raise ValueError("incomplete hour")
    return stream.rows


def sensor_digest(r, s):
    """Pin ordered projections in the independent policy replay receipt.

    Fixed stream order. All IDs are 32 bytes. Actual OS events, governor
    inputs and calibration evidence still require outer raw-manifest checks.
    """
    if (type(s) is not Sensors or type(s.critical) is not bool
            or any(not _id(x) or x != wanted for x, wanted in
                   ((s.run, r.run), (s.sensor_run, r.sensor_run), (s.clock, r.clock)))):
        raise ValueError("unmatched sensor tape")
    h = sha256(b"S98.1"+s.run+s.sensor_run+s.clock+bytes([s.critical]))
    for name in ("soc", "battery", "hotspot", "throttle"):
        stream = getattr(s, name)
        rows = _channel(r, stream, name)
        h.update(stream.calibration + pack("<Q", len(rows)))
        for x in rows:
            h.update(pack("<4Q", x.start, x.stop, x.value, x.uncertainty))
    return h.digest()


def _energy(rows, delivered):
    total = error = 0
    histogram = {}
    for row in rows:
        length = row.stop-row.start
        total += length*row.value
        error += length*row.uncertainty
        histogram[row.value] = histogram.get(row.value, 0)+length

    def quantile(p):
        elapsed = 0
        for mw in sorted(histogram):
            elapsed += histogram[mw]
            if 100*elapsed >= p*HOUR:
                return Fraction(mw, 1000)
        raise ValueError("empty rail")

    joules = Fraction(total, 1000*NS)
    return Energy(joules, Fraction(error, 1000*NS), joules/3600,
                  quantile(50), quantile(95), joules/delivered if delivered else None)


CHECKPOINTS = (900*NS, 1800*NS, HOUR)


def _split_checkpoints(rows, cuts=CHECKPOINTS):
    """Conservatively split any sensor interval straddling a checkpoint cut.

    Each sub-interval [first, cut) and [cut, stop) inherits the full
    [value - uncertainty, value + uncertainty] envelope of the straddling sample.
    """
    cursor = 0
    for row in rows:
        if row.start != cursor or not row.start < row.stop <= HOUR:
            raise ValueError("malformed, missing or overlapping sensor interval")
        start = row.start
        for cut in cuts:
            if start < cut < row.stop:
                yield Interval(start, cut, row.value, row.uncertainty)
                start = cut
        yield Interval(start, row.stop, row.value, row.uncertainty)
        cursor = row.stop
    if cursor != HOUR:
        raise ValueError("missing checkpoint boundary")


def _temperatures(r, rows, strides):
    low = high = 0
    peaks = []
    for row in _split_checkpoints(rows):
        low = max(low, row.value-row.uncertainty)
        high = max(high, row.value+row.uncertainty)
        if row.stop in CHECKPOINTS:
            peaks.append(high)
    if len(peaks) != 3:
        raise ValueError("missing checkpoint boundary")

    def status(limit):
        return "exceeded" if low > limit else "open" if high > limit else "within"

    overall = model = "n/a"
    if r.ambient == 38:
        overall = status(TARGET)
        # The modeled ML points hold at 30 fps, so not at 36 fps on a 144 Hz panel.
        modeled = r.chip in ("SD8G2", "A17P") or r.refresh_hz == 30*r.native_stride
        if strides == {r.native_stride} and modeled:
            model = status(BREEZE[r.chip] if r.environment == "breeze" else TARGET)
    return tuple(peaks), status(45000), overall, model


def _frames(segments, workload, displays):
    n = sum((b-a)//stride for a, b, stride in segments)
    if (type(displays) is not bytes or len(displays) != n*DISPLAY.size
            or type(workload) is not bytes or len(workload) != n*STAMP.size):
        raise ValueError("missing or extra slots")
    delivered = repeats = late = last = queue = intended = 0
    slots = DISPLAY.iter_unpack(displays)
    work = STAMP.iter_unpack(workload)
    for a, b, stride in segments:
        for tick in range(a, b, stride):
            start, stop = tick*NS//LATTICE, (tick+stride)*NS//LATTICE
            due, controls, present, scan, error, depth = next(slots)
            intended += 1
            stamp, digest = next(work)
            if (due != start or stamp != start or digest == ZERO
                    or controls != (tick+stride)*60//LATTICE):
                raise ValueError("changed phase, empty workload or control debt")
            queue = max(queue, depth)
            if not present:
                if scan or error:
                    raise ValueError("missing present identity")
                continue
            if not last <= present <= intended or scan-error < start or scan+error >= stop:
                raise ValueError("reordered or ambiguous scanout")
            if present == last:
                repeats += 1
            else:
                delivered += 1
                late += present < intended
                last = present
    # A late frame spent energy but cannot repair either its own missed
    # deadline or the later slot whose intended frame was displaced.
    return n, delivered, repeats, late, queue


def audit(r, expected, capture, sensors):
    """Reconcile one registered hour. No pooling, inferred delivery or watt cap."""
    _profile(r)
    e, c, s = expected, capture, sensors
    if type(e) is not Expected or type(c) is not Capture or type(s) is not Sensors:
        raise ValueError("missing receipt")
    _profile(e.registration)
    if (e.registration != r or any(not _id(x) or x != wanted for x, wanted in (
            (e.replay_run, r.replay_run), (e.policy_run, r.policy_run), (e.sensor_run, r.sensor_run),
            (c.run, r.run), (c.clock, r.clock), (c.profile, r.profile)))
            or not _ints(c.violations, c.dropped) or c.dropped):
        raise ValueError("unmatched receipt")
    segments = _schedule(r, e.changes)
    _schedule(r, c.changes)
    if (e.changes != c.changes or any(type(tape) is not bytes for tape in
                                     (e.controls, e.workload, c.controls, c.workload))
            or len(e.controls) != CONTROLS*STAMP.size or e.controls != c.controls
            or e.workload != c.workload):
        raise ValueError("policy, replay or work mismatch")
    if not _id(e.sensor_digest) or e.sensor_digest != sensor_digest(r, s):
        raise ValueError("policy replay used different sensor samples")
    soc, battery = s.soc.rows, s.battery.rows
    hot, throttle = s.hotspot.rows, s.throttle.rows
    if any(x.value > 1 or x.uncertainty for x in throttle):
        raise ValueError("unknown throttle state")
    throttled = sum(x.stop-x.start for x in throttle if x.value)
    peaks, hard, overall, model = _temperatures(r, hot, {x.stride for x in e.changes})
    for i, (at, digest) in enumerate(STAMP.iter_unpack(e.controls)):
        if at != i*NS//60 or digest == ZERO:
            raise ValueError("incomplete unit-rate control trace")
    n, delivered, repeats, late, queue = _frames(segments, e.workload, c.displays)
    missed = n - delivered + late
    issues = tuple(reason for condition, reason in (
        (s.critical, "critical protection"), (hard != "within", "temperature "+hard),
        (c.violations, "renderer violation"),
        (r.ambient == 25 and throttled, "native throttle"),
        (missed, "missed presents")) if condition)
    return Report(r, n, delivered, missed, repeats, late, queue, throttled, peaks, hard,
                  overall, model, _energy(soc, delivered), _energy(battery, delivered), issues)


def pair(native, adaptive):
    """Return two reports. A good arm can never offset a failure in the other."""
    if any(type(x) is not tuple or len(x) != 4 for x in (native, adaptive)):
        raise ValueError("missing arm")
    a, b = native[0], adaptive[0]
    _profile(a)
    _profile(b)
    if ((a.ambient, b.ambient) != (25, 38)
            or any(getattr(a, key) != getattr(b, key) for key in
                   ("profile", "chip", "refresh_hz", "native_stride", "strides", "source"))
            or {a.run, a.sensor_run, a.replay_run, a.policy_run}
            & {b.run, b.sensor_run, b.replay_run, b.policy_run}):
        raise ValueError("unmatched treatments")
    first, second = audit(*native), audit(*adaptive)
    if native[1].controls != adaptive[1].controls:
        raise ValueError("different authoritative inputs or simulation between arms")
    return first, second


def trio(native, breeze, still):
    """All three S98 trials. Each hot arm is joined to the same native control."""
    first, second = pair(native, breeze)
    _, third = pair(native, still)
    if (breeze[0].environment, still[0].environment) != ("breeze", "still"):
        raise ValueError("missing breeze or still-air trial")
    ids = [{r.run, r.sensor_run, r.replay_run, r.policy_run} for r in (breeze[0], still[0])]
    if ids[0] & ids[1]:
        raise ValueError("reused run")
    return first, second, third
