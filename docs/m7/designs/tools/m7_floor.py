"""M7 Mobile-Low 1x compatibility trials for a device without memoryless 4x.

boot_price() and boot_hour() model the profile that ships there. The adapter
test selects 1x once at boot, it holds on every rung and no 4x target exists.
Everything else models the REJECTED live switch as a control: backed 4x on the
upper rungs, one preallocated 1x bank at sustained 70% scale and 30 slots every
second. Its peaks are not peaks of the boot profile.

These are independent synthetic command, ordering and allocation tests. The
integer clock below orders GPU uses and late slot pins. It is not a timer.
No change to the memoryless 4x default, S98 measurements or release gates.
"""
from collections import Counter
import csv
from fractions import Fraction
from functools import lru_cache
from hashlib import sha256
import json
from pathlib import Path
import sys
from typing import NamedTuple

if __package__:
    from .m7_gpu import thermal_bloom
    from . import m7_transfer as m, m7_split_transfer as split
    from . import test_m7_floor_samples as image, test_m7_floor_boot as boot
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_transfer as m
    from m7_gpu import thermal_bloom
    import m7_split_transfer as split
    import test_m7_floor_samples as image
    import test_m7_floor_boot as boot


steps, views = image.steps, image.views
PAGE = m.w.PAGE
NATIVE, RESERVE = image.NATIVE, image.SCRATCH
SLOTS = 3

# Isolated M5 delta before pipeline creation, minus the sum of 15
# individually rounded texture sizes. Hold the entire unexplained difference
# even though the comparison's full-size 1x scratch does not ship here.
DEVICE_DELTA = 41_385_984 - 65_536
RAMP = (72,)*900+(75,)*900+(81,)*900+(88,)*900
SEQUENCE = ("P03", "crops", "main", "resolve", "meter", "bloom", "grade", "ui")
LOW = SEQUENCE[:3]+("edges", "weights", "neighborhood")+SEQUENCE[4:]
# The boot profile. No resolve and no switch. The main pass writes the one-sample
# scene directly and antialiasing runs inside the grade.
BOOT = SEQUENCE[:3]+SEQUENCE[4:]
_ZERO3 = (0, 0, 0)
_U64 = 1 << 64


class Command(NamedTuple):
    view: int
    rung: int
    samples: int
    world: tuple         # logical, scissor and native-output clamps
    internal: tuple      # backing and internal clamps before neighborhood
    display: tuple
    draws: tuple
    order: tuple
    bloom: tuple         # (physical mip, valid subrect) per reduction and grade


class Ticket(NamedTuple):
    frame: int
    first_control: int
    lease: int
    output: int
    version: int
    command: Command
    reset: bool         # invalidate history on change, even a reversal
    cleared: bool       # including all padded borders
    changes: tuple      # allocations, recreations, builds during operation
    queue: int
    gpu_begin: int      # conservative first write over all shared temporaries
    gpu_end: int        # includes last use by all passes of this B
    fence: int          # actual completion notice may arrive much later
    last_pin: int       # presentation, held photo and every other output use
    released: int
    success: bool


@lru_cache(maxsize=2)
def _programs_cached(samples):
    return views.programs(samples, aperture=True)


@lru_cache(maxsize=16)
def _command_template(policy, world, display, draws):
    low = policy.reserve
    if low and (policy.rung < 2 or world[:2] != (image.ACTIVE, RESERVE)):
        raise ValueError("1x requires the sustained thermal reserve")
    logical, scissor, limits = world

    def pair(x):
        return x.numerator, x.denominator

    region = (tuple(map(pair, logical)), scissor,
              tuple(tuple(map(pair, corners)) for corners in limits))
    samples = 1 if low else 4
    programs = _programs_cached(samples)
    if any(programs[role].samples != samples for role, *_ in draws):
        raise ValueError("wrong projected VX sample count")
    extent = RESERVE if low else NATIVE
    internal = (extent, tuple(((1, 2*n), pair((2*int(x)-1)*Fraction(1, 2*n)))
                              for x, n in zip(logical, extent)))
    # Keep the fractional lens for projection. Sample only fully
    # covered texels, even on the 4x rung with a partial bottom row.
    bloom = thermal_bloom(tuple(map(int, logical)))
    return policy.rung, samples, region, internal, display, draws, LOW if low else SEQUENCE, bloom


def _commands(readings):
    """Hold each arbiter decision for the next 30 slots. No load-only reserve."""
    if type(readings) is not tuple or not 1 <= len(readings) <= 3600:
        raise ValueError("missing forecast interval")
    governor = steps.Governor()
    previous = None
    last_cmd = None
    for value in readings:
        if value is not None and (type(value) is not int or not 0 <= value < 2**32):
            raise ValueError("forecast must be integer hundredths or missing")
        policy = governor.step(None if value is None else value/100)
        if previous is not None and previous.policy == policy:
            # Same policy as previous second: view_epoch unchanged, refresh=False.
            if previous.refresh:
                previous = steps.Frame(policy, previous.world, steps.NATIVE, steps.PROFILE,
                                       False, previous.view_epoch, previous.draws, 1)
            yield last_cmd, False
            continue
        fixed = steps.frame(policy, previous)
        changed = previous is None or fixed.view_epoch != previous.view_epoch
        if fixed.refresh != changed:
            raise ValueError("missing invalidation")
        previous = fixed
        tmpl = _command_template(policy, fixed.world, fixed.display, fixed.draws)
        last_cmd = Command(fixed.view_epoch, *tmpl)
        yield last_cmd, changed


class _ExampleStream:
    """Single-use iterator of example tickets supporting verified RLE replay."""

    __slots__ = ("readings", "_it", "_exhausted")

    def __init__(self, readings):
        self.readings = readings
        self._it = None
        self._exhausted = False

    def _gen(self):
        Ticket_cls = Ticket
        zero3 = _ZERO3
        for sec, (command, refresh) in enumerate(_commands(self.readings)):
            base = 30 * sec
            for tick in range(30):
                n = base + tick
                t = 20 * n
                yield Ticket_cls(n, 2 * n, 1, n % SLOTS, 1 + n // SLOTS, command,
                                 refresh and not tick, True, zero3, 1,
                                 t + 1, t + 19, t + 45, t + 51, t + 53, True)

    def __iter__(self):
        return self

    def __next__(self):
        if self._exhausted:
            raise StopIteration
        if self._it is None:
            self._it = self._gen()
        try:
            return next(self._it)
        except StopIteration:
            self._exhausted = True
            raise


def example(readings=RAMP):
    """Exhibit three simultaneous output holds, single-queue ordered scratch.

    The shared GPU intervals are disjoint. The last reader and host-visible
    fence may cross two later submissions. No fence wait or extra submit.
    """
    return _ExampleStream(readings)


def _replay_rle(readings):
    """Run-length collapsed exact replay for verified _ExampleStream traces.

    Evaluates every second's Command via _commands(), verifies the boundary
    ticket invariants for each constant run, and aggregates exact slot counts.
    """
    h0 = h1 = h2 = 0
    prior_end = maximum = count = low = changes = covered = 0
    hist = [0, 0, 0, 0]
    u64 = _U64
    for command, refresh in _commands(readings):
        covered += 30 * sum(w * h for _, _, w, h in command.draws)
        # Validate the first and last tick of this 30-slot second directly:
        # for t = 20*n, gpu_begin=20n+1, gpu_end=20n+19, fence=20n+45,
        # last_pin=20n+51, released=20n+53. Slot output=n%3 was last released
        # at 20*(n-3)+53 = 20n-7 < 20n+1 (for n>=3), and 3 outputs are live
        # simultaneously once n >= 2.
        n0 = count
        n_last = count + 29
        t0, t_last = 20 * n0, 20 * n_last
        if not (prior_end < t0 + 1 and t_last + 53 < u64):
            raise BufferError("unretired GPU use or output")
        # For n = n0..n_last, check held[n%3] < 20*n + 1 on first 3 ticks.
        for tick in range(3):
            n = n0 + tick
            gbeg = 20 * n + 1
            rel = 20 * n + 53
            out = n % 3
            slot_held = h0 if out == 0 else (h1 if out == 1 else h2)
            if slot_held >= gbeg:
                raise BufferError("unretired GPU use or output")
            if out == 0:
                h0 = rel
            elif out == 1:
                h1 = rel
            else:
                h2 = rel
            cur = (h0 >= gbeg) + (h1 >= gbeg) + (h2 >= gbeg)
            if cur > maximum:
                maximum = cur
        # Advance final 3 slot release timestamps for the end of this 30-slot block.
        for tick in (27, 28, 29):
            n = n0 + tick
            out = n % 3
            rel = 20 * n + 53
            if out == 0:
                h0 = rel
            elif out == 1:
                h1 = rel
            else:
                h2 = rel
        prior_end = t_last + 19
        hist[command.rung] += 30
        if command.samples == 1:
            low += 30
        if refresh:
            changes += 1
        count += 30
    return dict(slots=count, controls=2*count, rungs=tuple(hist),
                fixed=count-low, floor=low, resets=changes, max_output_holds=maximum,
                last_release=max(h0, h1, h2), covered=covered)


def replay(readings, tickets, *, hour=False):
    """Require ordered use on ONE queue even if multiple slots are unresolved.

    A previous frame is not a scratch-release signal. Actual dependency,
    usage and timing evidence must put the last access before the next write.
    More than three unresolved outputs is a refusal, never a reason to wait.
    """
    if type(hour) is not bool or hour and (type(readings) is not tuple or len(readings) != 3600):
        raise ValueError("incomplete hour")
    if (isinstance(tickets, _ExampleStream) and tickets._it is None
            and not tickets._exhausted and tickets.readings == readings):
        tickets._exhausted = True
        return _replay_rle(readings)
    it = iter(tickets)
    h0 = h1 = h2 = 0
    prior_end = maximum = count = low = changes = covered = 0
    hist0 = hist1 = hist2 = hist3 = 0
    Ticket_cls = Ticket
    Command_cls = Command
    zero3 = _ZERO3
    u64 = _U64
    next_ticket = next
    same_fn = split._same
    range30 = range(30)
    for command, refresh in _commands(readings):
        covered += 30 * sum(w * h for _, _, w, h in command.draws)
        # Validate each immutable command by value before using its result.
        last = None
        rung = command.rung
        is_low = command.samples == 1
        for tick in range30:
            q = next_ticket(it, None)
            if type(q) is not Ticket_cls or len(q) != 16:
                raise ValueError("wrong version, output, control, transition or success")
            (frame, first_ctrl, lease, output, version, cmd, reset, cleared,
             ch, queue, gbeg, gend, fence, lpin, rel, ok) = q
            if (frame != count or first_ctrl != 2 * count or lease != 1
                    or output != count % 3 or version != 1 + count // 3
                    or queue != 1 or ok is not True or cleared is not True
                    or reset is not (refresh and not tick)
                    or type(frame) is not int or type(first_ctrl) is not int
                    or type(lease) is not int or type(output) is not int
                    or type(version) is not int or type(queue) is not int
                    or type(gbeg) is not int or type(gend) is not int
                    or type(fence) is not int or type(lpin) is not int or type(rel) is not int
                    or not (0 <= gbeg < u64 and 0 <= gend < u64 and 0 <= fence < u64
                            and 0 <= lpin < u64 and 0 <= rel < u64)
                    or type(cmd) is not Command_cls):
                raise ValueError("wrong version, output, control, transition or success")
            if ch is not zero3:
                if (type(ch) is not tuple or len(ch) != 3 or ch != zero3
                        or type(ch[0]) is not int or type(ch[1]) is not int or type(ch[2]) is not int):
                    raise ValueError("wrong version, output, control, transition or success")
            if cmd is not last:
                if cmd is not command and not same_fn(cmd, command):
                    raise ValueError("wrong command, scope or projection")
                last = cmd
            min_fp = lpin if lpin < fence else fence
            max_fp = fence if fence > lpin else lpin
            slot_held = h0 if output == 0 else (h1 if output == 1 else h2)
            if not (prior_end < gbeg < gend <= min_fp) or max_fp >= rel or slot_held >= gbeg:
                raise BufferError("unretired GPU use or output")
            prior_end = gend
            if output == 0:
                h0 = rel
            elif output == 1:
                h1 = rel
            else:
                h2 = rel
            cur = (h0 >= gbeg) + (h1 >= gbeg) + (h2 >= gbeg)
            if cur > maximum:
                maximum = cur
            if reset:
                changes += 1
            count += 1
        if rung == 0:
            hist0 += 30
        elif rung == 1:
            hist1 += 30
        elif rung == 2:
            hist2 += 30
        else:
            hist3 += 30
        if is_low:
            low += 30
    stop = object()
    if next_ticket(it, stop) is not stop:
        raise ValueError("extra command")
    return dict(slots=count, controls=2*count, rungs=(hist0, hist1, hist2, hist3),
                fixed=count-low, floor=low, resets=changes, max_output_holds=maximum,
                last_release=max(h0, h1, h2), covered=covered)


def _round(n):
    return m.w.ceil_div(n, PAGE)*PAGE


def minimum():
    """One floor color, depth, edge and weight set plus two independent LUTs."""
    return (*image.planes().values(), _round(160*560*2), _round(64*16))


def _descriptors():
    for name, extent in (("full", NATIVE), ("floor", RESERVE)):
        for role, fmt in image.FORMATS:
            yield name+"_"+role, fmt, extent, "RenderTarget" if role == "depth" else image.SAMPLED
    yield "area", "RG8Unorm", (160, 560), "ShaderRead"
    yield "search", "R8Unorm", (64, 16), "ShaderRead"
    for i in range(SLOTS):
        yield f"native_{i}", "RGBA16Float", NATIVE, image.SAMPLED
    yield "msaa_color", "RGBA16Float", NATIVE, "RenderTarget"
    yield "msaa_depth", "Depth32Float", NATIVE, "RenderTarget"


def _allocations(body):
    """Read the frozen Metal trial. Never transfer a tiled credit to another device."""
    if type(body) is not bytes:
        raise ValueError("mutable footprint")
    data = list(csv.reader(body.decode("ascii").splitlines()))
    expected = list(_descriptors())
    if (len(data) != len(expected)+1 or data[0] !=
            "name format width height usage storage samples mips logical_bytes allocated_bytes pages16k device".split()):
        raise ValueError("missing thermal resources")
    physical = {}
    for row, (name, fmt, (w, h), usage) in zip(data[1:], expected):
        memoryless = name.startswith("msaa_")
        n = 4 if memoryless else 1
        logical = w*h*n*image.metal.UNITS[fmt]
        if (len(row) != 12 or row[-1] != "Apple M5" or row[:9] !=
                [name, fmt, str(w), str(h), usage, "Memoryless" if memoryless else "Private",
                 str(n), "1", str(logical)]):
            raise ValueError("unexpected thermal descriptor")
        allocated = int(row[9])
        if (str(allocated) != row[9] or allocated < 0 or allocated >= 2**64
                or memoryless and allocated or not memoryless and allocated < logical
                or row[10] != str(_round(allocated)//PAGE)):
            raise ValueError("unfunded footprint")
        physical[name] = _round(allocated)
    metal = image.metal
    pinned = metal.survey(metal.checked(metal.HERE/"apple_m5.csv", metal.PINS["apple_m5.csv"]))
    native = pinned["ml_rgba16_resolve"]
    if (native.descriptor != image.descriptor("neighborhood", "RGBA16Float")
            or any(physical[f"native_{i}"] != native.allocated for i in range(SLOTS))):
        raise ValueError("incompatible native outputs")
    return physical


@lru_cache(maxsize=1)
def _sizes_cached():
    body = (image.metal.HERE/"floor.csv").read_bytes()
    if sha256(body).hexdigest() != "ee8dbc9e530b55b61ac1dff398466a093fac8bbca48b39e1e62e4bc85d74f935":
        raise ValueError("changed thermal allocation capture")
    return _allocations(body)


def sizes():
    return dict(_sizes_cached())


@lru_cache(maxsize=1)
def _preload_cached():
    source = 160*560*2 + 64*16
    pitch = lambda n: m.w.ceil_div(n, 256)*256
    staged = pitch(320)*560 + pitch(64)*16
    c = m.Capacity()
    stream = c.setup + split._us(source, c.source)
    write = 2*c.setup + split._us(pitch(320)*560, c.stage) + split._us(pitch(64)*16, c.stage)
    return dict(source=source, mapped=staged, reserve=_round(source)+_round(staged),
                serial_us=stream+write+c.submit+c.fence+c.remap,
                distinct_traffic=source+3*staged)


def preload():
    """Separate boot source and two-row-pitched copies. Keep both allocations."""
    return dict(_preload_cached())


@lru_cache(maxsize=1)
def _early_schedule():
    original = m.timeline()
    default_releases = m.example_releases(original)
    source_releases = m.source_examples()
    grant = split.permit("early")
    frames = split.plan(grant)
    return grant, frames, default_releases, source_releases


def overlap():
    """The first 57 display intervals just after two hot seconds.

    Sensitivity only. An additional disjoint edge store might be compressed,
    tiled or already in the signed rendering load. Do not count it twice.
    """
    hot = (81,)*4
    log = tuple(example(hot))
    replay(hot, log)
    grant = split.permit("early")
    frames = split.plan(grant)
    slots = log[60:60+len(frames)]
    if len(slots) != m.FRAMES or any(t.command.samples != 1 for t in slots):
        raise ValueError("wrong preheated window")
    edge_bytes = image.ACTIVE[0]*image.ACTIVE[1]*2
    fees = preload()
    base = split.traffic(frames)["copies"]
    return dict(start=slots[0].frame, end=slots[-1].frame, residual=split.LIMIT-base["peak"],
                plus_edges=split.traffic(frames, other=split.HI0+edge_bytes)["copies"],
                plus_upload=split.traffic(frames, other=split.HI0+2*fees["mapped"])["copies"],
                late_asset_misses=sum(x.decoded+fees["source"] > m.w.GROUP for x in frames))

def charges(copies):
    """Increment for the preloaded targets, separate from native output top-ups."""
    if type(copies) is not int or not 1 <= copies <= SLOTS:
        raise ValueError("invalid bank count")
    resources = sizes()
    bank = sum(resources["floor_"+role] for role, _ in image.FORMATS)
    lut = resources["area"]+resources["search"]
    native = resources["native_0"]
    # The original thermal stress requires three *complete* new 1x sets.
    full = sum(resources["full_"+role] for role, _ in image.FORMATS)
    delta = DEVICE_DELTA - sum(resources.values())
    if delta != 376_832:
        raise ValueError("changed device accounting")
    charge = copies*bank+lut
    held = charge+delta+preload()["reserve"]
    return dict(standby=charge, bank=bank, lut=lut, additional_copies=copies-1,
                device_reserve=delta, total_addition=held, three_banks=3*full+lut,
                three_full_sets=3*(full+native)+lut, one_native_bank=full+lut,
                native_output=native, minimum=sum(minimum()))


def price(*, extra=0, pressure=m.r.ml.GUARD, copies=1, drains=(), releases=None):
    """All fixed owners survive. Each control always pays for three native outputs.

    Charge the 1x scratch bank and both lookup tables, even on a 4x frame.
    Hold the launch allocations and observed device residual too. Include all
    further excess in extra. Recheck pipeline, driver and local allowances.
    """
    if (type(copies) is not int or not 1 <= copies <= SLOTS
            or any(type(n) is not int or not 0 <= n < 2**64 for n in (extra, pressure))):
        raise ValueError("invalid standby charge")
    costs = charges(copies)
    held, native = costs["total_addition"], costs["native_output"]
    grant, frames, default_releases, source_releases = _early_schedule()
    if releases is None:
        releases = default_releases
    # Use the actual earlier allocations and original signed deadlines.
    proof = split.assess(grant, frames, releases, source_releases=source_releases,
                         drains=drains, extra=extra+held, pressure=pressure,
                         reserve_outputs=native)
    budget = {key: proof[key] for key in ("loading", "settled", "old_at_end", "source_credit",
                                        "released", "copy_bytes", "last_remap_us", "final_us")}
    return dict(budget, **costs)


def boot_targets():
    """The complete full-size 1x set as measured on the M5, 14,680,064 B.

    Smaller rungs are viewports into it. Edges and weights are an upper
    bound, because inline antialiasing needs neither.
    """
    resources = sizes()
    return {role: resources["full_"+role] for role, _ in image.FORMATS}


class BootFrame(NamedTuple):
    rung: int
    samples: int
    world: tuple         # logical, scissor and native-output clamps
    targets: tuple       # exact (role, bytes) set, never a second one
    draws: tuple
    order: tuple
    stride: int          # whole panel refreshes for each frame
    changes: tuple       # allocations, recreations, builds


def boot_commands(readings, *, refresh_hz=60):
    """One frame description for each second of a 1x-only boot."""
    if type(readings) is not tuple or not 1 <= len(readings) <= 3600:
        raise ValueError("missing forecast interval")
    programs = _programs_cached(1)
    targets = tuple(boot_targets().items())
    governor = steps.Governor()
    for value in readings:
        if value is not None and (type(value) is not int or not 0 <= value < 2**32):
            raise ValueError("forecast must be integer hundredths or missing")
        policy = governor.step(None if value is None else value/100)
        view = steps.frame(policy)
        if (any(programs[role].samples != 1 for role, *_ in view.draws)
                or any(a > b for a, b in zip(view.world[1], NATIVE))):
            raise ValueError("draw needs another program or target")
        yield BootFrame(policy.rung, 1, view.world, targets, view.draws, BOOT,
                        governor.present_stride(refresh_hz), _ZERO3)


def boot_hour(readings, frames, *, refresh_hz=60):
    """Reject any switch, second target set or allocation on every rung."""
    if refresh_hz not in (60, 120):
        raise ValueError("no whole slots in one second")
    it = iter(frames)
    rungs = [0]*4
    for want in boot_commands(readings, refresh_hz=refresh_hz):
        if not split._same(next(it, None), want):
            raise ValueError("changed sample count, target, order, rate or allocation")
        rungs[want.rung] += refresh_hz//want.stride
    if next(it, None) is not None:
        raise ValueError("extra command")
    return dict(slots=sum(rungs), controls=60*len(readings), rungs=tuple(rungs), allocations=0)


def boot_rows(switch, *, pressure=m.r.ml.GUARD):
    """All 288 placements of the 1x-only boot, from the result of price().

    Start from the rejected switch. Every backed row there keeps one 4x pair
    through ordered reuse, and so does a memoryless row with an old generation.
    Remove that pair and the 70% bank, then add the full-size 1x set. The three
    native outputs, lookup tables, upload and device residual stay charged.
    """
    pair = m.r.ml._charges().pair
    full = sum(boot_targets().values())
    small = switch["bank"]     # measured on the same device as the full set
    plan = m.r.Route("grid", (80, 80, 6), "window", "fixed", pins=2)
    rows = tuple(p._replace(peak=p.peak+(2-p.old)*switch["native_output"])
                 for p in m.priced_rows(plan, pressure=pressure, extra=0))
    start = m.r.summary(rows)["peak"]
    result = {}
    for key in ("loading", "settled"):
        shift = switch[key]["peak"]-start
        result[key] = tuple(
            p._replace(peak=p.peak+shift+full-small-(pair if p.old or not p.memoryless else 0))
            for p in rows)
    return result


def boot_price(*, extra=0, pressure=m.r.ml.GUARD, drains=(), releases=None):
    """Peak of the 1x-only boot over the same 288 placements. See boot_rows()."""
    switch = price(extra=extra, pressure=pressure, drains=drains, releases=releases)
    pair = m.r.ml._charges().pair
    full = sum(boot_targets().values())
    rows = boot_rows(switch, pressure=pressure)
    return dict(targets=full, removed_pair=pair, saved=pair+switch["bank"]-full,
                **{key: m.r.summary(rows[key]) for key in rows})


def report(*, extra=0, pressure=m.r.ml.GUARD):
    for eye in (False, True):
        graph, _ = image.chain(eye)
        image.check_chain(graph, eye=eye)
    image.check_targets(tuple(image.descriptor(*p) for p in image.FORMATS)
                        + (image.descriptor("neighborhood", "RGBA16Float"),))
    audit = boot.audit(boot.example())
    if audit["distinct"] != 45 or audit["wave0"]+audit["wave1"] != audit["distinct"]:
        raise ValueError("changed union or unsealed build")
    if boot.preload() != preload() or audit["lut_us"] != preload()["serial_us"]:
        raise ValueError("missing the lookup-table launch charge")
    options = dict(extra=extra, pressure=pressure)
    candidate = price(**options)
    return dict(boot_1x=dict(price=boot_price(**options),
                             after_receipts=boot_price(drains=m.example_drains(), **options)["settled"],
                             hour=boot_hour(RAMP, boot_commands(RAMP))),
                boot=audit, order=replay(RAMP, example(), hour=True), candidate=candidate,
                preload=preload(), preheated=overlap(),
                after_receipts=price(drains=m.example_drains(), **options)["settled"],
                second_bank=price(copies=2, **options)["loading"])


if __name__ == "__main__":
    print(json.dumps(report(), indent=2, sort_keys=True))
